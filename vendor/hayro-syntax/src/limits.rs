//! Uturis: limits for documents that nobody has checked.
//!
//! The sizes always apply. [`watch`] adds a way to stop the work, and ends it when a document
//! passes a limit that would otherwise cut its data short. This needs the `std` feature.

use crate::filter::Filter;
use crate::object::dict::Dict;
use crate::object::dict::keys::{
    BITS_PER_COMPONENT, BITS_PER_COORDINATE, BITS_PER_FLAG, FUNCTION_TYPE, RANGE, SHADING_TYPE,
    SIZE,
};
use crate::object::stream::{ImageData, ImageDecodeParams, Stream};
use crate::object::{Array, Object, ObjectIdentifier};
use crate::sync::FxHashSet;
use alloc::boxed::Box;
use core::cell::RefCell;
use core::sync::atomic::{AtomicBool, Ordering};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::Arc;
use std::time::Duration;

/// The pages read from a document are at most one more than this.
pub const MAX_PAGES: usize = 10_000;
/// The most bytes that a filter may produce, and the most content of a page.
pub const MAX_STREAM: usize = 64 << 20;
/// The most pixels of an image, in the document as well as decoded.
pub const MAX_IMAGE_PIXELS: u64 = 1 << 24;
/// The most pixels of a scan with one bit for each, which are 16 MiB. It is decoded to an image
/// of at most [`MAX_IMAGE_PIXELS`].
pub const MAX_SCAN_PIXELS: u64 = 1 << 27;
/// The most entries that one cross-reference table or object stream may bring.
pub(crate) const MAX_OBJECTS: usize = 1 << 22;
/// The most memory for the object streams that a document keeps until it is closed.
pub(crate) const MAX_KEPT: usize = 512 << 20;
/// The most memory for the streams that one [`watch`] decodes, such as fonts, without images.
const MAX_WATCHED: usize = 512 << 20;
/// Streams from this size count each time they are decoded, because a form that draws itself
/// holds its content once for each level.
const LARGE_STREAM: usize = 8 << 20;

/// Why [`watch`] has no result.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Ended {
    /// The caller set the stop flag.
    Stopped,
    /// The document passed a limit.
    Limit(Exceeded),
    /// The work panicked.
    Panicked,
}

/// The limit that a document passed.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Exceeded {
    /// The bytes of one stream, or of all that is kept.
    Bytes(usize),
    /// The objects in the document.
    Objects(usize),
    /// The time for work that nothing can interrupt.
    Time(Duration),
}

struct Watch {
    stop: Arc<AtomicBool>,
    decoded: FxHashSet<ObjectIdentifier>,
    bytes: usize,
}

std::thread_local! {
    static WATCH: RefCell<Option<Watch>> = const { RefCell::new(None) };
}

/// Runs `work` on this thread and ends it once `stop` is set or a limit is passed.
///
/// It unwinds from the next operator, object or stream, without a call of the panic hook.
pub fn watch<T>(stop: &Arc<AtomicBool>, work: impl FnOnce() -> T) -> Result<T, Ended> {
    let outer = WATCH.replace(Some(Watch {
        stop: stop.clone(),
        decoded: FxHashSet::default(),
        bytes: 0,
    }));
    let result = catch_unwind(AssertUnwindSafe(work));
    WATCH.set(outer);

    result.map_err(|payload| payload.downcast().map_or(Ended::Panicked, |ended| *ended))
}

/// Ends the watched work because the document passed this limit.
///
/// A caller of [`watch`] can have limits of its own. It returns when nothing is watched.
pub fn exceed(limit: Exceeded) {
    if WATCH.with_borrow(Option::is_some) {
        resume_unwind(Box::new(Ended::Limit(limit)));
    }
}

/// Ends the watched work once the caller of [`watch`] has set the stop flag.
pub fn check() {
    if stop_flag().is_some_and(|stop| stop.load(Ordering::Relaxed)) {
        resume_unwind(Box::new(Ended::Stopped));
    }
}

/// The stop flag, for a decoder that asks for it by itself.
pub(crate) fn stop_flag() -> Option<Arc<AtomicBool>> {
    WATCH.with_borrow(|watch| watch.as_ref().map(|watch| watch.stop.clone()))
}

/// Counts the data of a stream that is not an image.
pub(crate) fn charge(id: Option<ObjectIdentifier>, bytes: usize) {
    let passed = WATCH.with_borrow_mut(|watch| {
        let Some(watch) = watch else {
            return false;
        };
        if bytes < LARGE_STREAM && id.is_some_and(|id| !watch.decoded.insert(id)) {
            return false;
        }
        watch.bytes = watch.bytes.saturating_add(bytes);
        watch.bytes > MAX_WATCHED
    });
    if passed {
        exceed(Exceeded::Bytes(MAX_WATCHED));
    }
}

/// Whether the data of an image fits the limits, by what its dictionary says.
pub(crate) fn image_fits(params: &ImageDecodeParams) -> bool {
    let components = params.num_components.unwrap_or(1);
    let bits = u64::from(params.width) * u64::from(components) * u64::from(params.bpc.unwrap_or(1));
    size_fits(params.width, params.height, components)
        && bits.div_ceil(8).saturating_mul(u64::from(params.height)) <= MAX_STREAM as u64
}

/// Whether an image with one bit for each pixel can have the size in its dictionary.
pub(crate) fn scan_fits(params: &ImageDecodeParams) -> bool {
    params.num_components.is_none_or(|count| count == 1)
        && u64::from(params.width) * u64::from(params.height) <= MAX_SCAN_PIXELS
}

/// Whether an image of this size may be decoded to one byte for each component.
pub(crate) fn size_fits(width: u32, height: u32, components: u8) -> bool {
    let pixels = u64::from(width) * u64::from(height);
    pixels <= MAX_IMAGE_PIXELS && pixels.saturating_mul(u64::from(components)) <= MAX_STREAM as u64
}

/// The most pixels per side that the data of an image can have when its dictionary says `size`.
///
/// Some formats have the size in the data as well, and it can be a little larger.
pub fn data_size(image: &Stream<'_>, size: (u32, u32)) -> (u32, u32) {
    let has_size = matches!(
        image.filters().last(),
        Some(Filter::CcittFaxDecode | Filter::DctDecode | Filter::Jbig2Decode | Filter::JpxDecode)
    );
    if has_size {
        (largest_side(size.0), largest_side(size.1))
    } else {
        size
    }
}

fn largest_side(side: u32) -> u32 {
    side.saturating_add(side / 8).saturating_add(16)
}

/// Whether the size in the data is one that [`data_size`] expects.
pub(crate) fn is_expected_size(params: &ImageDecodeParams, data: &ImageData) -> bool {
    data.width <= largest_side(params.width) && data.height <= largest_side(params.height)
}

/// The memory that the reader of a decoded stream needs for it. A function or a mesh has a limit of
/// its own, because functions are evaluated for each pixel, and nothing stops that.
pub(crate) fn memory_for(dict: &Dict<'_>, bytes: usize) -> Result<usize, Exceeded> {
    const MAX_CALCULATOR: usize = 64 << 10;
    const MAX_SAMPLES: usize = 1 << 23;
    const MAX_VARYING_INPUTS: usize = 10;
    const MAX_VERTICES: usize = 1 << 20;
    const MAX_PATCHES: usize = 1 << 16;

    match dict.get::<u8>(FUNCTION_TYPE) {
        Some(0) => {
            let too_large = Exceeded::Bytes(MAX_SAMPLES * size_of::<f32>());
            let sizes = dict.get::<Array<'_>>(SIZE).ok_or(too_large)?;
            let outputs = dict.get::<Array<'_>>(RANGE).ok_or(too_large)?;
            let outputs = outputs.iter::<Object<'_>>().count() / 2;
            let varying = sizes.iter::<usize>().filter(|size| *size > 1).count();
            let samples = sizes.iter::<usize>().fold(outputs, usize::saturating_mul);
            return (varying <= MAX_VARYING_INPUTS && samples <= MAX_SAMPLES)
                .then(|| bytes.max(samples * size_of::<f32>()))
                .ok_or(too_large);
        }
        Some(4) if bytes > MAX_CALCULATOR => return Err(Exceeded::Bytes(MAX_CALCULATOR)),
        Some(4) => return Ok(bytes),
        _ => {}
    }

    // The fewest bits that a vertex or patch can have, and what hayro-interpret keeps for it.
    let bits = |key| dict.get::<usize>(key).unwrap_or(0).min(32);
    let (coordinate, component) = (bits(BITS_PER_COORDINATE), bits(BITS_PER_COMPONENT));
    let (size, most, kept) = match dict.get::<u8>(SHADING_TYPE) {
        Some(4) => (
            bits(BITS_PER_FLAG) + 2 * coordinate + component,
            MAX_VERTICES,
            256,
        ),
        Some(5) => (2 * coordinate + component, MAX_VERTICES, 256),
        Some(6 | 7) => (
            bits(BITS_PER_FLAG) + 16 * coordinate + 2 * component,
            MAX_PATCHES,
            1024,
        ),
        _ => return Ok(bytes),
    };
    let count = bytes / size.div_ceil(8).max(1);
    if count > most {
        return Err(Exceeded::Bytes(most * kept));
    }
    Ok(bytes.max(count * kept))
}
