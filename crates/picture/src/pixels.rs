//! The steps after a decoder: which size is allowed, and from the pixels of a file to those of a
//! result.

use std::cell::Cell;
use std::io;

use image::{DynamicImage, GenericImageView, ImageBuffer, Pixel, imageops};
use uturis_base::{Error, Gap, Instead, LimitKind, Limits, NotShown, Result, Stop};

use crate::{Direction, Picture, Pixels, Size};

/// What the reader of one format gives.
pub(crate) struct Decoded {
    pub image: DynamicImage,
    pub direction: Direction,
    pub notes: Vec<Note>,
}

/// What the picture does not show, as a reader knows it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Note {
    Rows {
        missing: Option<u32>,
        /// `None` if the reader cannot tell. The end of the file says it then.
        why: Option<Gap>,
        instead: Instead,
    },
    Depth {
        bits: u8,
    },
}

impl Note {
    pub fn needs_reason(&self) -> bool {
        matches!(self, Self::Rows { why: None, .. })
    }

    fn with_reason(self, reason: Gap) -> NotShown {
        match self {
            Self::Rows {
                missing,
                why,
                instead,
            } => NotShown::Rows {
                missing,
                why: why.unwrap_or(reason),
                instead,
            },
            Self::Depth { bits } => NotShown::Depth { bits },
        }
    }
}

/// Refuses a result that is over a limit, before a pixel is decoded.
pub(crate) fn check_result([width, height]: [u32; 2], size: Size, limits: &Limits) -> Result<()> {
    let longest = width.max(height);
    if width == 0 || height == 0 {
        return Err(Error::damaged("it has no pixels"));
    }
    let side = size.side().min(longest);
    let scaled = |length: u32| (u64::from(length) * u64::from(side) / u64::from(longest)).max(1);
    let pixels = scaled(width) * scaled(height);
    if pixels > limits.pixels {
        return Err(limit(LimitKind::Pixels, limits.pixels, pixels));
    }
    if side > limits.longest_side {
        let most = limits.longest_side.into();
        return Err(limit(LimitKind::LongestSide, most, side.into()));
    }
    Ok(())
}

/// Refuses a picture that is too large to be decoded whole. Its pixels need `bytes`.
pub(crate) fn check_whole([width, height]: [u32; 2], bytes: u64, limits: &Limits) -> Result<()> {
    if width == 0 || height == 0 {
        return Err(Error::damaged("it has no pixels"));
    }
    let pixels = u64::from(width) * u64::from(height);
    if pixels > limits.pixels {
        return Err(limit(LimitKind::Pixels, limits.pixels, pixels));
    }
    if bytes > limits.decoder_bytes {
        let most = limits.decoder_bytes;
        return Err(limit(LimitKind::DecoderBytes, most, bytes));
    }
    Ok(())
}

pub(crate) fn limit(kind: LimitKind, most: u64, needed: u64) -> Error {
    Error::Limit {
        kind,
        most,
        needed: Some(needed),
    }
}

/// An `io::Error` that a decoder made. One of the source never comes here, because [`Source`] has it.
///
/// [`Source`]: uturis_base::Source
pub(crate) fn data_error(error: &io::Error) -> Error {
    match error.kind() {
        io::ErrorKind::UnexpectedEof => Error::EndMissing,
        _ => Error::damaged("its data has a wrong form"),
    }
}

/// Goes on after damage if the caller wants to see the rest of the picture.
pub(crate) fn allow_gap(error: Error, is_allowed: bool) -> Result<()> {
    match error {
        Error::EndMissing | Error::Damaged { .. } if is_allowed => Ok(()),
        error => Err(error),
    }
}

/// The note about colors with more than 8 bits.
pub(crate) fn depth(bits: u8) -> Vec<Note> {
    let is_deep = bits > 8;
    is_deep
        .then_some(Note::Depth { bits })
        .into_iter()
        .collect()
}

/// Turns the picture, makes it small enough, and gives its pixels in the form of a result. `reason`
/// is for the notes without one.
pub(crate) fn finish(decoded: Decoded, reason: Gap, size: Size, stop: &Stop) -> Result<Picture> {
    let Decoded {
        image,
        direction,
        notes,
    } = decoded;
    stop.check()?;
    let image = upright(image, direction, size.side(), stop);
    stop.check()?;
    let notes = notes.into_iter().map(|note| note.with_reason(reason));
    Ok(Picture {
        width: image.width(),
        height: image.height(),
        pixels: match image {
            DynamicImage::ImageLuma8(image) => Pixels::Gray(image.into_raw()),
            DynamicImage::ImageRgb8(image) => Pixels::Rgb(image.into_raw()),
            DynamicImage::ImageRgba8(image) => Pixels::Rgba(image.into_raw()),
            image @ DynamicImage::ImageLuma16(_) => Pixels::Gray(image.into_luma8().into_raw()),
            image if !image.color().has_alpha() => Pixels::Rgb(image.into_rgb8().into_raw()),
            image => Pixels::Rgba(image.into_rgba8().into_raw()),
        },
        not_shown: notes.collect(),
    })
}

/// How many bytes of a large picture are written before the next look for a stop.
const STEP: usize = 16 * 1024 * 1024;

/// Memory for pixels, each byte with the same value. The system can have less of it than the caller
/// allows.
pub(crate) fn filled(value: u8, count: u64, limits: &Limits, stop: &Stop) -> Result<Vec<u8>> {
    let no_memory = || limit(LimitKind::DecoderBytes, limits.decoder_bytes, count);
    let count = usize::try_from(count).map_err(|_| no_memory())?;
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(count).map_err(|_| no_memory())?;
    while bytes.len() < count {
        stop.check()?;
        bytes.resize(count.min(bytes.len() + STEP), value);
    }
    Ok(bytes)
}

/// Turns the picture and makes it small enough, in one step and without a copy of the full size
/// between both. After a stop it ends soon, with pixels that are of no use.
fn upright(image: DynamicImage, direction: Direction, side: u32, stop: &Stop) -> DynamicImage {
    macro_rules! for_each_kind {
        ($($kind:ident)*) => {
            match &image {
                $(DynamicImage::$kind(stored) => {
                    let view = View::new(stored, direction, stop);
                    let (width, height) = view.dimensions();
                    if width.max(height) > side {
                        let (width, height) = small_size([width, height], side);
                        imageops::thumbnail(&view, width, height).into()
                    } else if direction == Direction::Upright {
                        image
                    } else {
                        ImageBuffer::from_fn(width, height, |x, y| view.get_pixel(x, y)).into()
                    }
                })*
                _ => image,
            }
        };
    }
    for_each_kind!(
        ImageLuma8 ImageLumaA8 ImageRgb8 ImageRgba8
        ImageLuma16 ImageLumaA16 ImageRgb16 ImageRgba16
        ImageRgb32F ImageRgba32F
    )
}

/// The size within `side` that `DynamicImage::thumbnail` gives too.
fn small_size([width, height]: [u32; 2], side: u32) -> (u32, u32) {
    let [width, height] = [f64::from(width), f64::from(height)];
    let ratio = f64::from(side) / width.max(height);
    let scaled = |length: f64| ((length * ratio).round() as u32).max(1);
    (scaled(width), scaled(height))
}

/// The upright picture, read out of the stored pixels.
struct View<'a, P: Pixel> {
    stored: &'a ImageBuffer<P, Vec<P::Subpixel>>,
    direction: Direction,
    stop: &'a Stop,
    /// How many pixels are left before the next look for a stop.
    left: Cell<u32>,
    is_ended: Cell<bool>,
}

impl<'a, P: Pixel> View<'a, P> {
    const STEP: u32 = 64 * 1024;

    fn new(
        stored: &'a ImageBuffer<P, Vec<P::Subpixel>>,
        direction: Direction,
        stop: &'a Stop,
    ) -> Self {
        Self {
            stored,
            direction,
            stop,
            left: Cell::new(Self::STEP),
            is_ended: Cell::new(false),
        }
    }

    fn look_for_stop(&self) {
        self.left.set(Self::STEP);
        self.is_ended.set(self.stop.is_stopped());
    }
}

impl<P: Pixel> GenericImageView for View<'_, P> {
    type Pixel = P;

    fn dimensions(&self) -> (u32, u32) {
        let (width, height) = self.stored.dimensions();
        if self.direction.swaps_sides() {
            (height, width)
        } else {
            (width, height)
        }
    }

    fn get_pixel(&self, x: u32, y: u32) -> P {
        match self.left.get() {
            0 => self.look_for_stop(),
            left => self.left.set(left - 1),
        }
        if self.is_ended.get() {
            return *self.stored.get_pixel(0, 0);
        }
        let (width, height) = self.stored.dimensions();
        let (x, y) = match self.direction {
            Direction::Upright => (x, y),
            Direction::Mirror => (width - 1 - x, y),
            Direction::Turn180 => (width - 1 - x, height - 1 - y),
            Direction::Flip => (x, height - 1 - y),
            Direction::Turn90Mirror => (y, x),
            Direction::Turn90 => (y, height - 1 - x),
            Direction::Turn270Mirror => (width - 1 - y, height - 1 - x),
            Direction::Turn270 => (width - 1 - y, x),
        };
        *self.stored.get_pixel(x, y)
    }
}
