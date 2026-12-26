//! The steps after a decoder: which size is allowed, and from the pixels of a file to those of a
//! result.

use std::io;
use std::ops::Range;

use image::{DynamicImage, ImageBuffer, Pixel};
use uturis_base::{Error, Gap, Instead, LimitKind, Limits, NotShown, Result, Stop};

use crate::reduce::{self, gray_alpha, same};
use crate::{Direction, Picture, Pixels, Size};

/// What the reader of one format gives.
pub(crate) struct Decoded {
    pub image: DynamicImage,
    pub direction: Direction,
    pub notes: Vec<Note>,
}

impl Decoded {
    /// After damage, rows that were decoded before it was noticed can be wrong too. So nobody knows
    /// how many are missing. A strip or tile of a TIFF is there or not, and its rows can be counted.
    pub fn forget_counts(&mut self) {
        for note in &mut self.notes {
            if let Note::Rows { missing, .. } = note {
                *missing = None;
            }
        }
    }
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
    let (small_width, small_height) = small_size([width, height], side);
    let pixels = u64::from(small_width) * u64::from(small_height);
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

/// 16 bits as 8, rounded to the nearest value. The crate `image` does the same.
pub(crate) fn rounded(sample: u16) -> u8 {
    ((u32::from(sample) + 128) / 257) as u8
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
    let image = upright(image, direction, size.side(), stop)?;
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
/// between both.
fn upright(
    mut image: DynamicImage,
    direction: Direction,
    side: u32,
    stop: &Stop,
) -> Result<DynamicImage> {
    if let Some(small) = shrink_with_alpha(&image, side, stop)? {
        // This gives the memory of the large picture back.
        image = small;
    }
    if direction == Direction::Upright && image.width().max(image.height()) <= side {
        return Ok(image);
    }
    macro_rules! for_each_kind {
        ($($kind:ident)*) => {
            match &image {
                $(DynamicImage::$kind(stored) => {
                    draw(&View { stored, direction }, side, stop)?.into()
                })*
                _ => return Err(Error::not_supported("the colors of this picture")),
            }
        };
    }
    Ok(for_each_kind!(
        ImageLuma8 ImageLumaA8 ImageRgb8 ImageRgba8
        ImageLuma16 ImageLumaA16 ImageRgb16 ImageRgba16
        ImageRgb32F ImageRgba32F
    ))
}

/// Makes a picture with alpha smaller, if it is too large. It is not turned yet, as in the readers
/// that make a picture smaller themselves.
fn shrink_with_alpha(image: &DynamicImage, side: u32, stop: &Stop) -> Result<Option<DynamicImage>> {
    if image.width().max(image.height()) <= side {
        return Ok(None);
    }
    macro_rules! shrink {
        ($stored:expr, $pixels:expr) => {{
            let row = |y| {
                let length = $stored.sample_layout().height_stride;
                $pixels(&$stored.as_raw()[y as usize * length..][..length])
            };
            Some(reduce::shrink(
                $stored.dimensions().into(),
                side,
                stop,
                row,
            )?)
        }};
    }
    Ok(match image {
        DynamicImage::ImageLumaA8(stored) => shrink!(stored, gray_alpha),
        DynamicImage::ImageLumaA16(stored) => shrink!(stored, gray_alpha),
        DynamicImage::ImageRgba8(stored) => shrink!(stored, same::<4, _>),
        DynamicImage::ImageRgba16(stored) => shrink!(stored, same::<4, _>),
        DynamicImage::ImageRgba32F(stored) => shrink!(stored, same::<4, _>),
        _ => None,
    })
}

/// Each pixel of the result is the average of the pixels at its place. A picture with alpha is only
/// turned here.
fn draw<P: Pixel>(
    view: &View<'_, P>,
    side: u32,
    stop: &Stop,
) -> Result<ImageBuffer<P, Vec<P::Subpixel>>>
where
    P::Subpixel: Sample,
{
    let (width, height) = view.dimensions();
    let (small_width, small_height) = if width.max(height) > side {
        small_size([width, height], side)
    } else {
        (width, height)
    };
    let columns: Vec<_> = (0..small_width)
        .map(|x| places(x, small_width, width))
        .collect();
    let channels = usize::from(P::CHANNEL_COUNT);
    let mut samples = Vec::with_capacity(small_width as usize * small_height as usize * channels);
    for y in 0..small_height {
        stop.check()?;
        let rows = places(y, small_height, height);
        for columns in &columns {
            let mut sums = [0.0; 4];
            for y in rows.clone() {
                for x in columns.clone() {
                    let pixel = view.pixel(x, y);
                    for (sum, sample) in sums.iter_mut().zip(pixel.channels()) {
                        *sum += (*sample).into();
                    }
                }
            }
            let count = f64::from(columns.len() as u32) * f64::from(rows.len() as u32);
            let averages = sums[..channels].iter();
            samples.extend(averages.map(|sum| P::Subpixel::average(*sum, count)));
        }
    }
    ImageBuffer::from_raw(small_width, small_height, samples)
        .ok_or_else(|| Error::damaged("its size is not possible"))
}

/// The columns or rows that become the one at `index`. `imageops::thumbnail` of the crate `image`
/// takes the same ones. It has no way to stop, and its colors are too bright for floating point.
fn places(index: u32, small: u32, whole: u32) -> Range<u32> {
    if small == whole {
        return index..index + 1;
    }
    let ratio = whole as f32 / small as f32;
    let start = index as f32 * ratio;
    let first = (start.ceil() as u32).min(whole - 1);
    let end = ((start + ratio).ceil() as u32).clamp(first + 1, whole);
    first..end
}

/// A number in a pixel.
trait Sample: Copy + Into<f64> {
    fn average(sum: f64, count: f64) -> Self;
}

impl Sample for u8 {
    fn average(sum: f64, count: f64) -> Self {
        ((sum + (count / 2.0).floor()) / count) as Self
    }
}

impl Sample for u16 {
    fn average(sum: f64, count: f64) -> Self {
        ((sum + (count / 2.0).floor()) / count) as Self
    }
}

impl Sample for f32 {
    fn average(sum: f64, count: f64) -> Self {
        (sum / count) as Self
    }
}

/// The size within `side`, rounded to the nearest number. Each way to a small result uses it.
pub(crate) fn small_size([width, height]: [u32; 2], side: u32) -> (u32, u32) {
    let [width, height] = [f64::from(width), f64::from(height)];
    let ratio = f64::from(side) / width.max(height);
    let scaled = |length: f64| ((length * ratio).round() as u32).max(1);
    (scaled(width), scaled(height))
}

/// The upright picture, read out of the stored pixels.
struct View<'a, P: Pixel> {
    stored: &'a ImageBuffer<P, Vec<P::Subpixel>>,
    direction: Direction,
}

impl<P: Pixel> View<'_, P> {
    fn dimensions(&self) -> (u32, u32) {
        let (width, height) = self.stored.dimensions();
        if self.direction.swaps_sides() {
            (height, width)
        } else {
            (width, height)
        }
    }

    fn pixel(&self, x: u32, y: u32) -> &P {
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
        self.stored.get_pixel(x, y)
    }
}
