//! The steps after a decoder: which size is allowed, and from the pixels of a file to those of a
//! result.

use std::io;

use image::{DynamicImage, ImageBuffer, Pixel, RgbaImage};
use uturis_base::{Error, Gap, Instead, LimitKind, Limits, NotShown, Result, Stop};

use crate::reduce::{Alpha, divided, gray_alpha, same, shrink, shrink_alpha};
use crate::{Direction, Picture, Pixels, Size};

/// What the reader of one format gives.
pub(crate) struct Decoded {
    pub image: DynamicImage,
    /// For a picture with alpha. The colors of a result are never multiplied.
    pub alpha: Alpha,
    pub direction: Direction,
    pub notes: Vec<Note>,
}

impl Decoded {
    /// After damage, rows that were decoded before it was noticed can be wrong too. So nobody knows
    /// how many are missing. A strip or tile of a TIFF is there or not, and its rows can be counted.
    ///
    /// A decoder that `goes_on` after the damage shows rows behind it as well.
    pub fn forget_counts(&mut self, goes_on: bool) {
        for note in &mut self.notes {
            if let Note::Rows {
                missing, at_least, ..
            } = note
            {
                *missing = None;
                if goes_on {
                    *at_least = 0;
                }
            }
        }
    }
}

/// What the picture does not show, as a reader knows it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Note {
    Rows {
        missing: Option<u32>,
        at_least: u32,
        /// `None` if the reader cannot tell. The end of the file says it then.
        why: Option<Gap>,
        instead: Instead,
    },
    Depth {
        bits: u8,
    },
}

impl Note {
    /// For a reader that knows how many rows are missing.
    pub fn rows(missing: u32, why: Option<Gap>, instead: Instead) -> Self {
        Self::Rows {
            missing: Some(missing),
            at_least: missing,
            why,
            instead,
        }
    }

    pub fn needs_reason(&self) -> bool {
        matches!(self, Self::Rows { why: None, .. })
    }

    fn with_reason(self, reason: Gap) -> NotShown {
        match self {
            Self::Rows {
                missing,
                at_least,
                why,
                instead,
            } => NotShown::Rows {
                missing,
                at_least,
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
        alpha,
        direction,
        notes,
    } = decoded;
    stop.check()?;
    let image = turned(fitted(image, alpha, size.side(), stop)?, direction, stop)?;
    let notes = notes.into_iter().map(|note| note.with_reason(reason));
    let (width, height) = (image.width(), image.height());
    let pixels = match image {
        DynamicImage::ImageLuma8(image) => Pixels::Gray(image.into_raw()),
        DynamicImage::ImageRgb8(image) => Pixels::Rgb(image.into_raw()),
        DynamicImage::ImageRgba8(image) => Pixels::Rgba(image.into_raw()),
        image @ DynamicImage::ImageLuma16(_) => Pixels::Gray(image.into_luma8().into_raw()),
        image if !image.color().has_alpha() => Pixels::Rgb(image.into_rgb8().into_raw()),
        image => Pixels::Rgba(image.into_rgba8().into_raw()),
    };
    Ok(Picture::new(width, height, pixels).with_not_shown(notes.collect()))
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

/// Makes the picture small enough, and its colors those that are not multiplied with alpha. It is not
/// turned yet, as in the readers that make a picture smaller themselves. So each way puts the same
/// pixels together.
fn fitted(image: DynamicImage, alpha: Alpha, side: u32, stop: &Stop) -> Result<DynamicImage> {
    if image.width().max(image.height()) <= side {
        return match (&image, alpha) {
            // Only the crate `image` gives such colors, and always as floating point.
            (DynamicImage::ImageRgba32F(stored), Alpha::Multiplied) => {
                let mut bytes = Vec::with_capacity(stored.as_raw().len());
                for row in stored.as_raw().chunks((stored.width() as usize * 4).max(1)) {
                    stop.check()?;
                    bytes.extend(same::<4, _>(row).flat_map(divided));
                }
                let image = RgbaImage::from_raw(stored.width(), stored.height(), bytes);
                image
                    .map(DynamicImage::from)
                    .ok_or_else(|| Error::damaged("its size is not possible"))
            }
            _ => Ok(image),
        };
    }
    /// The rows of the pixels in memory.
    macro_rules! row {
        ($stored:expr, $pixels:expr) => {{
            let length = $stored.sample_layout().height_stride;
            move |y: u32| $pixels(&$stored.as_raw()[y as usize * length..][..length])
        }};
    }
    macro_rules! plain {
        ($stored:expr, $channels:literal) => {{
            let row = row!($stored, same::<$channels, _>);
            shrink($stored.dimensions().into(), side, stop, row)
        }};
    }
    macro_rules! clear {
        ($stored:expr, $pixels:expr) => {{
            let row = row!($stored, $pixels);
            shrink_alpha($stored.dimensions().into(), side, alpha, stop, row)
        }};
    }
    match &image {
        DynamicImage::ImageLuma8(stored) => plain!(stored, 1),
        DynamicImage::ImageLuma16(stored) => plain!(stored, 1),
        DynamicImage::ImageRgb8(stored) => plain!(stored, 3),
        DynamicImage::ImageRgb16(stored) => plain!(stored, 3),
        DynamicImage::ImageRgb32F(stored) => plain!(stored, 3),
        DynamicImage::ImageLumaA8(stored) => clear!(stored, gray_alpha),
        DynamicImage::ImageLumaA16(stored) => clear!(stored, gray_alpha),
        DynamicImage::ImageRgba8(stored) => clear!(stored, same::<4, _>),
        DynamicImage::ImageRgba16(stored) => clear!(stored, same::<4, _>),
        DynamicImage::ImageRgba32F(stored) => clear!(stored, same::<4, _>),
        _ => Err(rare_colors()),
    }
}

fn rare_colors() -> Error {
    Error::not_supported("the colors of this picture")
}

/// Turns the picture. It is there twice while this goes on.
fn turned(image: DynamicImage, direction: Direction, stop: &Stop) -> Result<DynamicImage> {
    if direction == Direction::Upright {
        return Ok(image);
    }
    macro_rules! for_each_kind {
        ($($kind:ident)*) => {
            match &image {
                $(DynamicImage::$kind(stored) => {
                    View { stored, direction }.draw(stop)?.into()
                })*
                _ => return Err(rare_colors()),
            }
        };
    }
    Ok(for_each_kind!(
        ImageLuma8 ImageLumaA8 ImageRgb8 ImageRgba8
        ImageLuma16 ImageLumaA16 ImageRgb16 ImageRgba16
        ImageRgb32F ImageRgba32F
    ))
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

    fn draw(&self, stop: &Stop) -> Result<ImageBuffer<P, Vec<P::Subpixel>>> {
        let (width, height) = self.dimensions();
        let mut samples = Vec::with_capacity(self.stored.as_raw().len());
        for y in 0..height {
            stop.check()?;
            for x in 0..width {
                samples.extend(self.pixel(x, y).channels());
            }
        }
        ImageBuffer::from_raw(width, height, samples)
            .ok_or_else(|| Error::damaged("its size is not possible"))
    }
}
