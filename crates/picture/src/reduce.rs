//! Puts the rows of a large picture together as they are decoded, so that the whole picture is
//! never in memory.

use image::{DynamicImage, RgbaImage};
use uturis_base::{Error, LimitKind, Limits, Result, Stop};

use crate::pixels::{empty, limit};

/// A wider image would need a large table of columns alone.
const MAX_WIDTH: u64 = 16 * 1024 * 1024;

/// Takes every pixel of a picture once, in any order.
pub(crate) enum Canvas {
    /// The result has the size of the picture.
    Same {
        width: u32,
        rgba: Vec<u8>,
    },
    Smaller(Reducer),
}

impl Canvas {
    /// A result of at most `side` pixels a side, never larger than the source.
    pub fn new(source: [u32; 2], side: u32, limits: &Limits, stop: &Stop) -> Result<Self> {
        let [width, height] = source;
        if side < width.max(height) {
            let side = u16::try_from(side).unwrap_or(u16::MAX);
            return Reducer::new(source, side, limits).map(Self::Smaller);
        }
        let bytes = u64::from(width) * u64::from(height) * 4;
        let rgba = empty(bytes, limits, stop)?;
        Ok(Self::Same { width, rgba })
    }

    /// Adds RGBA `pixels` of the source row `y`, the first at column `x` and each next one `step`
    /// columns on.
    pub fn add(&mut self, [x, y]: [u32; 2], step: u32, pixels: impl Iterator<Item = [u8; 4]>) {
        match self {
            Self::Same { width, rgba } => {
                let (rows, _) = rgba.as_chunks_mut::<4>();
                let width = *width as usize;
                let row = rows.chunks_exact_mut(width.max(1)).nth(y as usize);
                let row = row.and_then(|row| row.get_mut(x as usize..));
                let places = row.unwrap_or_default().iter_mut().step_by(step as usize);
                for (place, pixel) in places.zip(pixels) {
                    *place = pixel;
                }
            }
            Self::Smaller(reducer) => reducer.add([x, y], step, pixels),
        }
    }

    /// Pixels that were not added are transparent.
    pub fn finish(self) -> Result<DynamicImage> {
        let image = match self {
            Self::Same { width, rgba } => {
                let height = rgba.len() / 4 / width.max(1) as usize;
                RgbaImage::from_raw(width, height as u32, rgba)
            }
            Self::Smaller(reducer) => reducer.finish(),
        };
        image
            .map(DynamicImage::ImageRgba8)
            .ok_or_else(|| Error::damaged("its size is not possible"))
    }
}

/// Averages pixels of a `source` image into a smaller one.
#[derive(Debug)]
pub(crate) struct Reducer {
    source: [u32; 2],
    size: [u32; 2],
    /// Sums of the red, green and blue, each times alpha, and of alpha.
    sums: Vec<[u32; 4]>,
    /// The result column of each source column.
    columns: Vec<u16>,
}

impl Reducer {
    pub fn new(source: [u32; 2], side: u16, limits: &Limits) -> Result<Self> {
        let [width, height] = source.map(u64::from);
        let longest = width.max(height);
        let target = longest.min(u64::from(side));
        let scaled = |length: u64| (length * target / longest.max(1)).max(1) as u32;
        let size = [scaled(width), scaled(height)];
        // The sums of one result pixel must fit 32 bits.
        let samples = width.div_ceil(u64::from(size[0])) * height.div_ceil(u64::from(size[1]));
        if width == 0 || height == 0 {
            return Err(Error::damaged("it has no pixels"));
        }
        if width > MAX_WIDTH || samples > u64::from(u32::MAX / 255) {
            return Err(Error::not_supported(format!(
                "a picture of {width} × {height} pixels"
            )));
        }
        let count = u64::from(size[0]) * u64::from(size[1]);
        let bytes = count * size_of::<[u32; 4]>() as u64;
        if bytes > limits.decoder_bytes {
            return Err(limit(LimitKind::DecoderBytes, limits.decoder_bytes, bytes));
        }
        let mut columns = Vec::new();
        let mut sums = Vec::new();
        columns
            .try_reserve_exact(width as usize)
            .and_then(|()| sums.try_reserve_exact(count as usize))
            .map_err(|_| limit(LimitKind::DecoderBytes, limits.decoder_bytes, bytes))?;
        columns.extend((0..width).map(|x| (x * u64::from(size[0]) / width) as u16));
        sums.resize(count as usize, [0; 4]);
        Ok(Self {
            source,
            size,
            sums,
            columns,
        })
    }

    pub fn add(&mut self, [x, y]: [u32; 2], step: u32, pixels: impl Iterator<Item = [u8; 4]>) {
        let width = self.size[0] as usize;
        let row = (u64::from(y) * u64::from(self.size[1]) / u64::from(self.source[1])) as usize;
        let Some(row) = self.sums.get_mut(row * width..(row + 1) * width) else {
            return;
        };
        let columns = self.columns.get(x as usize..).unwrap_or_default();
        for (&column, pixel) in columns.iter().step_by(step as usize).zip(pixels) {
            let [red, green, blue, alpha] = pixel.map(u32::from);
            let sum = &mut row[usize::from(column)];
            let weighted = |value: u32| (value * alpha + 127) / 255;
            sum[0] += weighted(red);
            sum[1] += weighted(green);
            sum[2] += weighted(blue);
            sum[3] += alpha;
        }
    }

    pub fn finish(self) -> Option<RgbaImage> {
        let columns = samples(self.source[0], self.size[0]);
        let rows = samples(self.source[1], self.size[1]);
        let mut pixels = Vec::with_capacity(self.sums.len() * 4);
        for (sums, &rows) in self.sums.chunks(self.size[0] as usize).zip(&rows) {
            for (&[red, green, blue, alpha], &columns) in sums.iter().zip(&columns) {
                let color = |sum: u32| {
                    let sum = u64::from(sum) * 255 + u64::from(alpha / 2);
                    (sum / u64::from(alpha.max(1))).min(255) as u8
                };
                let count = u64::from(columns) * u64::from(rows);
                let alpha = ((u64::from(alpha) + count / 2) / count) as u8;
                pixels.extend([color(red), color(green), color(blue), alpha]);
            }
        }
        let [width, height] = self.size;
        RgbaImage::from_raw(width, height, pixels)
    }
}

/// How many of `source` columns or rows go into each of `size`. A wrong head can name billions of
/// rows, so this does not count them one by one.
fn samples(source: u32, size: u32) -> Vec<u32> {
    let first = |index: u32| (u64::from(index) * u64::from(source)).div_ceil(u64::from(size));
    (0..size)
        .map(|index| (first(index + 1) - first(index)) as u32)
        .collect()
}

/// `bytes` of 1 to 4 samples a pixel as RGBA: gray, gray with alpha, RGB or RGBA.
pub(crate) fn rgba(bytes: &[u8], samples: usize) -> impl Iterator<Item = [u8; 4]> + '_ {
    bytes.chunks_exact(samples).map(move |pixel| match *pixel {
        [gray] => [gray, gray, gray, 255],
        [gray, alpha] => [gray, gray, gray, alpha],
        [red, green, blue] => [red, green, blue, 255],
        [red, green, blue, alpha, ..] => [red, green, blue, alpha],
        [] => [0; 4],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::samples::{SIZE, expected, pixel};

    #[test]
    fn an_image_that_fits_keeps_its_pixels() {
        let source = |x, y| [x, y, 0, 0].map(|part: u32| part as u8);
        let mut canvas = Canvas::new([5, 3], 9, &Limits::default(), &Stop::new()).unwrap();
        for y in 0..3 {
            // Every second pixel of a row, then the others.
            for first in [0, 1] {
                let row = (first..5).step_by(2).map(|x| source(x, y));
                canvas.add([first, y], 2, row);
            }
        }
        let image = canvas.finish().unwrap().into_rgba8();
        assert_eq!(image.dimensions(), (5, 3));
        for (x, y, found) in image.enumerate_pixels() {
            assert_eq!(found.0, source(x, y), "{x} {y}");
        }

        let reduced = expected(SIZE[0] as u16, false);
        assert_eq!(reduced.dimensions(), (SIZE[0], SIZE[1]));
        for (x, y, found) in reduced.enumerate_pixels() {
            let wanted = pixel(x, y);
            for (found, wanted) in found.0.into_iter().zip(wanted) {
                // Low alpha loses precision in the multiplied sums.
                assert!(found.abs_diff(wanted) <= 2, "{x} {y}");
            }
        }
    }

    #[test]
    fn every_row_counts_once() {
        for (source, size) in [(1, 1), (43, 7), (61, 61), (4096, 2048), (12_345, 678)] {
            let mut counts = vec![0; size as usize];
            for index in 0..u64::from(source) {
                counts[(index * u64::from(size) / u64::from(source)) as usize] += 1;
            }
            assert_eq!(samples(source, size), counts, "{source} {size}");
        }
        let billions = samples(u32::MAX, 3);
        assert_eq!(billions, [u32::MAX / 3; 3]);
    }

    #[test]
    fn a_transparent_pixel_gives_no_color() {
        let mut reducer = Reducer::new([2, 1], 1, &Limits::default()).unwrap();
        reducer.add([0, 0], 1, [[200, 100, 50, 255], [0, 255, 0, 0]].into_iter());
        let reduced = reducer.finish().unwrap();
        assert_eq!(reduced.get_pixel(0, 0).0, [200, 100, 50, 128]);
    }

    #[test]
    fn impossible_dimensions_are_refused_before_anything_is_allocated() {
        let limits = Limits::default();
        for source in [[0, 5], [5, 0], [u32::MAX, 1], [u32::MAX, u32::MAX]] {
            assert!(Reducer::new(source, 2048, &limits).is_err(), "{source:?}");
        }
        let reducer = Reducer::new([40_000, 3], 2048, &limits).unwrap();
        assert_eq!(reducer.size, [2048, 1]);
        // 2600 × 2600 sums of 16 bytes.
        let error = Reducer::new([40_000, 40_000], 2600, &limits).unwrap_err();
        assert!(
            matches!(
                error,
                Error::Limit {
                    kind: LimitKind::DecoderBytes,
                    needed: Some(108_160_000),
                    ..
                }
            ),
            "{error}"
        );
    }
}
