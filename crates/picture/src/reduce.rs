//! Puts the rows of a large picture together as they are decoded, so that the whole picture is
//! never in memory.

use image::{DynamicImage, GrayImage, RgbImage, RgbaImage};
use uturis_base::{Error, LimitKind, Limits, Result, Stop};

use crate::pixels::{filled, limit, small_size};

/// A wider image would need a large table of columns alone.
const MAX_WIDTH: u64 = 16 * 1024 * 1024;

/// Takes every pixel of a picture once, in any order. A pixel has `N` bytes: gray, RGB, or RGB with
/// alpha. A pixel that never comes is white, or transparent if there is alpha.
#[derive(Debug)]
pub(crate) struct Canvas<const N: usize> {
    source: [u32; 2],
    size: [u32; 2],
    store: Store<N>,
}

#[derive(Debug)]
enum Store<const N: usize> {
    /// The result has the size of the picture.
    Same(Vec<u8>),
    Smaller {
        /// With alpha: sums of the red, green and blue, each times alpha, and of alpha. Without:
        /// sums of the distances to white.
        sums: Vec<[u32; N]>,
        /// The result column of each source column.
        columns: Vec<u16>,
    },
}

impl<const N: usize> Canvas<N> {
    /// A result of at most `side` pixels a side, never larger than the source.
    pub fn new(source: [u32; 2], side: u32, limits: &Limits, stop: &Stop) -> Result<Self> {
        let [width, height] = source.map(u64::from);
        if width == 0 || height == 0 {
            return Err(Error::damaged("it has no pixels"));
        }
        let check = |bytes: u64| {
            if bytes > limits.decoder_bytes {
                return Err(limit(LimitKind::DecoderBytes, limits.decoder_bytes, bytes));
            }
            Ok(bytes)
        };
        let longest = width.max(height);
        if u64::from(side) >= longest {
            let bytes = check(width.saturating_mul(height).saturating_mul(N as u64))?;
            let empty = if N == 4 { 0 } else { 255 };
            return Ok(Self {
                source,
                size: source,
                store: Store::Same(filled(empty, bytes, limits, stop)?),
            });
        }
        let size = small_size(source, side.min(u16::MAX.into()));
        let size = [size.0, size.1];
        // The sums of one result pixel must fit 32 bits.
        let samples = width.div_ceil(u64::from(size[0])) * height.div_ceil(u64::from(size[1]));
        if width > MAX_WIDTH || samples > u64::from(u32::MAX / 255) {
            return Err(Error::not_supported(format!(
                "a picture of {width} × {height} pixels"
            )));
        }
        let count = u64::from(size[0]) * u64::from(size[1]);
        let table = width * size_of::<u16>() as u64;
        let bytes = check(count * size_of::<[u32; N]>() as u64 + table)?;
        let mut columns = Vec::new();
        let mut sums = Vec::new();
        columns
            .try_reserve_exact(width as usize)
            .and_then(|()| sums.try_reserve_exact(count as usize))
            .map_err(|_| limit(LimitKind::DecoderBytes, limits.decoder_bytes, bytes))?;
        columns.extend((0..width).map(|x| (x * u64::from(size[0]) / width) as u16));
        sums.resize(count as usize, [0; N]);
        Ok(Self {
            source,
            size,
            store: Store::Smaller { sums, columns },
        })
    }

    /// Adds `pixels` of the source row `y`, the first at column `x` and each next one `step`
    /// columns on.
    pub fn add(&mut self, [x, y]: [u32; 2], step: u32, pixels: impl Iterator<Item = [u8; N]>) {
        let width = self.size[0] as usize;
        let (x, step) = (x as usize, step as usize);
        match &mut self.store {
            Store::Same(bytes) => {
                let (places, _) = bytes.as_chunks_mut::<N>();
                let row = places.chunks_exact_mut(width).nth(y as usize);
                let row = row.and_then(|row| row.get_mut(x..)).unwrap_or_default();
                for (place, pixel) in row.iter_mut().step_by(step).zip(pixels) {
                    *place = pixel;
                }
            }
            Store::Smaller { sums, columns } => {
                let row = u64::from(y) * u64::from(self.size[1]) / u64::from(self.source[1]);
                let Some(row) = sums.chunks_exact_mut(width).nth(row as usize) else {
                    return;
                };
                let columns = columns.get(x..).unwrap_or_default();
                for (&column, pixel) in columns.iter().step_by(step).zip(pixels) {
                    add_to(&mut row[usize::from(column)], pixel);
                }
            }
        }
    }

    pub fn finish(self, stop: &Stop) -> Result<DynamicImage> {
        let [width, height] = self.size;
        let bytes = match self.store {
            Store::Same(bytes) => bytes,
            Store::Smaller { sums, .. } => {
                let columns = samples(self.source[0], width);
                let rows = samples(self.source[1], height);
                let mut bytes = Vec::with_capacity(sums.len() * N);
                for (sums, &rows) in sums.chunks(width as usize).zip(&rows) {
                    stop.check()?;
                    for (sum, &columns) in sums.iter().zip(&columns) {
                        let count = u64::from(columns) * u64::from(rows);
                        bytes.extend(average(sum, count));
                    }
                }
                bytes
            }
        };
        let image = match N {
            1 => GrayImage::from_raw(width, height, bytes).map(DynamicImage::ImageLuma8),
            3 => RgbImage::from_raw(width, height, bytes).map(DynamicImage::ImageRgb8),
            _ => RgbaImage::from_raw(width, height, bytes).map(DynamicImage::ImageRgba8),
        };
        image.ok_or_else(|| Error::damaged("its size is not possible"))
    }
}

fn add_to<const N: usize>(sum: &mut [u32; N], pixel: [u8; N]) {
    let alpha = if N == 4 { u32::from(pixel[N - 1]) } else { 0 };
    for (index, (sum, value)) in sum.iter_mut().zip(pixel).enumerate() {
        let value = u32::from(value);
        *sum += match (N, index) {
            (4, 3) => value,
            (4, _) => (value * alpha + 127) / 255,
            _ => 255 - value,
        };
    }
}

/// The color of one result pixel out of `count` source pixels, rounded to the nearest value.
fn average<const N: usize>(sum: &[u32; N], count: u64) -> [u8; N] {
    let alpha = if N == 4 { u64::from(sum[N - 1]) } else { 0 };
    let mut pixel = [0; N];
    for (index, (value, &sum)) in pixel.iter_mut().zip(sum).enumerate() {
        let sum = u64::from(sum);
        *value = match (N, index) {
            (4, 3) => ((sum + count / 2) / count) as u8,
            (4, _) => ((sum * 255 + alpha / 2) / alpha.max(1)).min(255) as u8,
            // The half goes up, also when it is counted from white.
            _ => 255 - ((sum + count.div_ceil(2) - 1) / count) as u8,
        };
    }
    pixel
}

/// How many of `source` columns or rows go into each of `size`. A wrong head can name billions of
/// rows, so this does not count them one by one.
fn samples(source: u32, size: u32) -> Vec<u32> {
    let first = |index: u32| (u64::from(index) * u64::from(source)).div_ceil(u64::from(size));
    (0..size)
        .map(|index| (first(index + 1) - first(index)) as u32)
        .collect()
}

/// The pixels of a row that has them one after the other.
pub(crate) fn same<const N: usize>(row: &[u8]) -> impl Iterator<Item = [u8; N]> + '_ {
    row.as_chunks::<N>().0.iter().copied()
}

/// Gray with alpha as RGBA.
pub(crate) fn gray_alpha(row: &[u8]) -> impl Iterator<Item = [u8; 4]> + '_ {
    let pixels = row.as_chunks::<2>().0.iter();
    pixels.map(|&[gray, alpha]| [gray, gray, gray, alpha])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_image_that_fits_keeps_its_pixels() {
        let source = |x, y| [x, y, 0, 0].map(|part: u32| part as u8);
        let limits = Limits::default();
        let mut canvas = Canvas::<4>::new([5, 3], 9, &limits, &Stop::new()).unwrap();
        for y in 0..3 {
            // Every second pixel of a row, then the others.
            for first in [0, 1] {
                let row = (first..5).step_by(2).map(|x| source(x, y));
                canvas.add([first, y], 2, row);
            }
        }
        let image = canvas.finish(&Stop::new()).unwrap().into_rgba8();
        assert_eq!(image.dimensions(), (5, 3));
        for (x, y, found) in image.enumerate_pixels() {
            assert_eq!(found.0, source(x, y), "{x} {y}");
        }
    }

    /// The average as the code in ArcForge calculates it, for a picture without alpha.
    #[test]
    fn a_result_without_alpha_has_the_colors_of_one_with_it() {
        let limits = Limits::default();
        let value = |x: u32, y: u32| (x * 37 + y * 101 + x * y) as u8;
        for (source, side) in [
            ([61, 43], 7),
            ([100, 90], 33),
            ([9, 200], 50),
            ([64, 64], 63),
        ] {
            let mut gray = Canvas::<1>::new(source, side, &limits, &Stop::new()).unwrap();
            let mut rgba = Canvas::<4>::new(source, side, &limits, &Stop::new()).unwrap();
            for y in 0..source[1] {
                let row = (0..source[0]).map(|x| value(x, y));
                gray.add([0, y], 1, row.clone().map(|value| [value]));
                rgba.add([0, y], 1, row.map(|value| [value, value, value, 255]));
            }
            let gray = gray.finish(&Stop::new()).unwrap();
            assert!(matches!(gray, DynamicImage::ImageLuma8(_)));
            assert_eq!(
                gray.into_rgba8(),
                rgba.finish(&Stop::new()).unwrap().into_rgba8()
            );
        }
    }

    #[test]
    fn a_pixel_that_never_comes_is_white_or_transparent() {
        for side in [2, 4] {
            let limits = Limits::default();
            let mut gray = Canvas::<1>::new([4, 4], side, &limits, &Stop::new()).unwrap();
            let mut rgba = Canvas::<4>::new([4, 4], side, &limits, &Stop::new()).unwrap();
            for y in 0..2 {
                gray.add([0, y], 1, [[10]; 4].into_iter());
                rgba.add([0, y], 1, [[10, 10, 10, 255]; 4].into_iter());
            }
            let (gray, rgba) = (
                gray.finish(&Stop::new()).unwrap(),
                rgba.finish(&Stop::new()).unwrap(),
            );
            let (gray, rgba) = (gray.into_luma8(), rgba.into_rgba8());
            assert_eq!((gray[(0, 0)].0, gray[(0, side - 1)].0), ([10], [255]));
            assert_eq!(rgba[(0, 0)].0, [10, 10, 10, 255]);
            assert_eq!(rgba[(0, side - 1)].0, [0; 4]);
        }
    }

    /// The averages of four million pixels take time after the last row too.
    #[test]
    fn a_stop_ends_the_averages() {
        let stop = Stop::new();
        let mut canvas = Canvas::<1>::new([40, 40], 20, &Limits::default(), &stop).unwrap();
        canvas.add([0, 0], 1, [[10]; 40].into_iter());
        stop.stop();
        assert!(matches!(canvas.finish(&stop), Err(Error::Stopped)));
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
        let mut canvas = Canvas::<4>::new([2, 1], 1, &Limits::default(), &Stop::new()).unwrap();
        canvas.add([0, 0], 1, [[200, 100, 50, 255], [0, 255, 0, 0]].into_iter());
        let reduced = canvas.finish(&Stop::new()).unwrap().into_rgba8();
        assert_eq!(reduced.get_pixel(0, 0).0, [200, 100, 50, 128]);
    }

    #[test]
    fn impossible_dimensions_are_refused_before_anything_is_allocated() {
        let limits = Limits::default();
        let new = |source, side| Canvas::<4>::new(source, side, &limits, &Stop::new());
        for source in [[0, 5], [5, 0], [u32::MAX, 1], [u32::MAX, u32::MAX]] {
            assert!(new(source, 2048).is_err(), "{source:?}");
        }
        assert_eq!(new([40_000, 3], 2048).unwrap().size, [2048, 1]);
        // 2600 × 2600 sums of 16 bytes with 2 for each column, and 6000 × 6000 pixels of 4 bytes.
        for (source, side, bytes) in [
            ([40_000, 40_000], 2600, 108_240_000),
            ([6000, 6000], 6000, 144_000_000),
        ] {
            let error = new(source, side).unwrap_err();
            assert!(
                matches!(
                    error,
                    Error::Limit {
                        kind: LimitKind::DecoderBytes,
                        needed: Some(needed),
                        ..
                    } if needed == bytes
                ),
                "{error}"
            );
        }
        // The same picture in gray needs a quarter.
        assert!(Canvas::<1>::new([6000, 6000], 6000, &limits, &Stop::new()).is_ok());
    }
}
