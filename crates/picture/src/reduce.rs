//! Puts the pixels of a picture together to a smaller one. Each pixel of the result is the average
//! of the pixels at its place.
//!
//! With alpha, a color counts as much as its alpha: the result is the sum of the colors, each times
//! its alpha, divided by the sum of alpha. So the color behind a transparent pixel is never seen.
//! [`shrink`] and [`shrink_alpha`] do this for a picture in memory, and [`Canvas`] for one that comes
//! in parts. They put the same pixels together, and round the averages in the same way.

use std::marker::PhantomData;
use std::ops::{AddAssign, Mul};

use image::{DynamicImage, GrayImage, RgbImage, RgbaImage};
use uturis_base::{Error, LimitKind, Limits, Result, Stop};

use crate::pixels::{filled, limit, rounded, small_size};

/// A wider image would need a large table of columns alone.
const MAX_WIDTH: u64 = 16 * 1024 * 1024;

/// How the colors of a picture with alpha are stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Alpha {
    /// As they are, also behind a transparent pixel.
    Straight,
    /// Each one is multiplied with its alpha already.
    ///
    /// Then a color is its number divided by alpha, and it is 0 if alpha is 0. In whole numbers, a
    /// number above alpha has no sense, and counts like alpha. In floating point, it is a light
    /// that is brighter than 1. It counts as it is, like the bright lights of a picture without
    /// alpha, and only the average or the pixel itself is cut to 1.
    Multiplied,
}

/// A number in a pixel of a file.
pub(crate) trait Channel: Copy + Into<f32> {
    /// The number that stands for 1.
    const MOST: f32;

    /// For the sums of a picture without alpha. None of them can overflow.
    type Sum: Copy + Default + AddAssign;

    /// The number of a result, with 8 bits.
    fn byte(self) -> u8;

    /// The number of a result for a color that is multiplied with alpha. It is divided by alpha.
    fn divided(self, alpha: Self) -> u8;

    /// An average in the range of these numbers, rounded to the nearest number of a result.
    fn average(average: f64) -> u8;

    /// The number for a sum of `count` pixels without alpha. The half goes up.
    fn mean(sum: Self::Sum, count: u64) -> u8;

    /// The number for a sum of pixels without alpha.
    fn part(self) -> Self::Sum;

    /// How much a color with this alpha counts.
    fn weight(self) -> f32 {
        self.into()
    }

    /// The number as a color that can be added up.
    fn color(self) -> f32 {
        self.into()
    }

    /// The number of a color that is multiplied with alpha. Times [`Channel::MOST`], it is the
    /// color times its weight.
    fn product(self, alpha: Self) -> f32;
}

/// Numbers of 16 bits are rounded before they are added. The readers that make a picture smaller
/// themselves do it too, because they need less memory then.
macro_rules! whole_number {
    ($kind:ty, $byte:expr, $average:expr) => {
        impl Channel for $kind {
            const MOST: f32 = <$kind>::MAX as f32;

            type Sum = u64;

            fn byte(self) -> u8 {
                $byte(self)
            }

            fn divided(self, alpha: Self) -> u8 {
                match alpha {
                    0 => 0,
                    <$kind>::MAX => self.byte(),
                    alpha => {
                        let alpha = u32::from(alpha);
                        ((u32::from(self) * 255 + alpha / 2) / alpha).min(255) as u8
                    }
                }
            }

            fn average(average: f64) -> u8 {
                $average(average)
            }

            fn mean(sum: u64, count: u64) -> u8 {
                nearest(sum, count)
            }

            fn part(self) -> u64 {
                self.byte().into()
            }

            fn product(self, alpha: Self) -> f32 {
                self.min(alpha).into()
            }
        }
    };
}

whole_number!(u8, |byte| byte, |average: f64| (average + 0.5) as u8);
whole_number!(u16, rounded, |average: f64| (average / 257.0 + 0.5) as u8);

/// `sum` divided by `count`. The half goes up.
fn nearest(sum: u64, count: u64) -> u8 {
    ((sum * 2 + count) / (count * 2)) as u8
}

/// From 0 to 1. What is not a number is 1, as in the crate `image`.
impl Channel for f32 {
    const MOST: f32 = 1.0;

    type Sum = f64;

    fn byte(self) -> u8 {
        Self::average(self.into())
    }

    fn divided(self, alpha: Self) -> u8 {
        let weight = alpha.weight();
        if weight > 0.0 {
            // Without an end if alpha is very small, and then it is 1.
            (self.product(alpha) / weight).byte()
        } else {
            0
        }
    }

    fn average(average: f64) -> u8 {
        let average = if average < 1.0 { average.max(0.0) } else { 1.0 };
        (average * 255.0 + 0.5) as u8
    }

    fn mean(sum: f64, count: u64) -> u8 {
        Self::average(sum / count as f64)
    }

    fn part(self) -> f64 {
        self.color().into()
    }

    fn weight(self) -> f32 {
        if self < 1.0 { self.max(0.0) } else { 1.0 }
    }

    /// A color without an end, times an alpha of 0, would not be a number.
    fn color(self) -> f32 {
        if self.is_nan() {
            1.0
        } else {
            self.clamp(Self::MIN, Self::MAX)
        }
    }

    /// An alpha above 1 has the weight of 1, so its color has to be smaller too.
    fn product(self, alpha: Self) -> f32 {
        if alpha > 1.0 {
            self.color() / alpha
        } else if alpha <= 0.0 {
            0.0
        } else {
            self.color()
        }
    }
}

/// A number for the sums of a picture with alpha.
pub(crate) trait Number:
    Copy + Default + From<f32> + Into<f64> + AddAssign + Mul<Output = Self>
{
}

impl Number for f32 {}
impl Number for f64 {}

/// For up to so many pixels, sums of `f32` are good enough. Up to 258 pixels with 8 bits, they are
/// exact. After that, and with 16 bits, an addition is wrong by 1 in 2^24 at most, and all of them
/// together by 1 in 4096. So an average is wrong by an eighth of a step, and only a number that is
/// almost between two steps can go to the other one.
const MOST_SHORT: u64 = 4096;

/// The sums of red, green and blue, each times alpha, and of alpha.
type Weighted<F> = [F; 4];

/// `IS_MULTIPLIED` is for [`Alpha::Multiplied`]. It is known before the loop, because a look at it
/// for each pixel takes time.
fn add_weighted<const IS_MULTIPLIED: bool, F: Number, S: Channel>(
    sum: &mut Weighted<F>,
    [red, green, blue, alpha]: [S; 4],
) {
    let weight = F::from(alpha.weight());
    let [red, green, blue] = [red, green, blue].map(|color| {
        if IS_MULTIPLIED {
            F::from(color.product(alpha)) * F::from(S::MOST)
        } else {
            F::from(color.color()) * weight
        }
    });
    for (sum, value) in sum.iter_mut().zip([red, green, blue, weight]) {
        *sum += value;
    }
}

/// The color of one result pixel out of `count` source pixels. Without a visible pixel, it is 0.
fn weighted_average<F: Number, S: Channel>(sum: &Weighted<F>, count: u64) -> [u8; 4] {
    let [red, green, blue, alpha] = sum.map(Into::<f64>::into);
    if alpha <= 0.0 {
        return [0; 4];
    }
    let [red, green, blue] = [red, green, blue].map(|sum| S::average(sum / alpha));
    [red, green, blue, S::average(alpha / count as f64)]
}

/// A pixel in the size of the file, whose colors are multiplied with its last number.
pub(crate) fn divided<S: Channel, const N: usize>(pixel: [S; N]) -> [u8; N] {
    let alpha = pixel[N - 1];
    let mut bytes = pixel.map(|color| color.divided(alpha));
    bytes[N - 1] = alpha.byte();
    bytes
}

/// Makes a picture without alpha smaller that is in memory. `row` gives the pixels of one row.
pub(crate) fn shrink<const N: usize, S: Channel, R: Iterator<Item = [S; N]>>(
    source: [u32; 2],
    side: u32,
    stop: &Stop,
    row: impl Fn(u32) -> R,
) -> Result<DynamicImage> {
    let add = |sums: &mut [S::Sum; N], pixel: [S; N]| {
        for (sum, number) in sums.iter_mut().zip(pixel) {
            *sum += number.part();
        }
    };
    let average = |sums: &[S::Sum; N], count| sums.map(|sum| S::mean(sum, count));
    let zero = [S::Sum::default(); N];
    shrink_with(source, side, stop, row, zero, add, average)
}

/// Makes a picture with alpha smaller that is in memory. `row` gives the pixels of one row.
pub(crate) fn shrink_alpha<S: Channel, R: Iterator<Item = [S; 4]>>(
    source: [u32; 2],
    side: u32,
    alpha: Alpha,
    stop: &Stop,
    row: impl Fn(u32) -> R,
) -> Result<DynamicImage> {
    macro_rules! shrink {
        ($number:ty, $is_multiplied:literal) => {{
            let add = add_weighted::<$is_multiplied, $number, S>;
            let average = weighted_average::<$number, S>;
            shrink_with(source, side, stop, row, [0.0; 4], add, average)
        }};
    }
    let is_short = most_samples(source, small_size(source, side).into()) <= MOST_SHORT;
    match (is_short, alpha) {
        (true, Alpha::Straight) => shrink!(f32, false),
        (true, Alpha::Multiplied) => shrink!(f32, true),
        (false, Alpha::Straight) => shrink!(f64, false),
        (false, Alpha::Multiplied) => shrink!(f64, true),
    }
}

fn shrink_with<T: Copy, S, const N: usize, R: Iterator<Item = [S; N]>>(
    source: [u32; 2],
    side: u32,
    stop: &Stop,
    row: impl Fn(u32) -> R,
    zero: T,
    add: impl Fn(&mut T, [S; N]),
    average: impl Fn(&T, u64) -> [u8; N],
) -> Result<DynamicImage> {
    let (width, height) = small_size(source, side);
    let columns = samples(source[0], width);
    let mut bytes = Vec::with_capacity(width as usize * height as usize * N);
    let mut sums = vec![zero; width as usize];
    let mut next = 0;
    for rows in samples(source[1], height) {
        for y in next..next + rows {
            // Not for each row, because a picture can be one pixel wide and have millions of them.
            if y.is_multiple_of(64) {
                stop.check()?;
            }
            let mut pixels = row(y);
            for (sum, &columns) in sums.iter_mut().zip(&columns) {
                for pixel in pixels.by_ref().take(columns as usize) {
                    add(sum, pixel);
                }
            }
        }
        next += rows;
        for (sum, &columns) in sums.iter_mut().zip(&columns) {
            bytes.extend(average(sum, u64::from(columns) * u64::from(rows)));
            *sum = zero;
        }
    }
    image_of::<N>([width, height], bytes)
}

/// A picture with `N` bytes for a pixel.
fn image_of<const N: usize>([width, height]: [u32; 2], bytes: Vec<u8>) -> Result<DynamicImage> {
    let image = match N {
        1 => GrayImage::from_raw(width, height, bytes).map(DynamicImage::ImageLuma8),
        3 => RgbImage::from_raw(width, height, bytes).map(DynamicImage::ImageRgb8),
        _ => RgbaImage::from_raw(width, height, bytes).map(DynamicImage::ImageRgba8),
    };
    image.ok_or_else(|| Error::damaged("its size is not possible"))
}

/// Takes every pixel of a picture once, in any order, so that the whole picture is never in memory. A
/// pixel has `N` numbers: gray, RGB, or RGB with alpha. A pixel that never comes is white, or
/// transparent if there is alpha.
#[derive(Debug)]
pub(crate) struct Canvas<const N: usize, S> {
    source: [u32; 2],
    size: [u32; 2],
    store: Store<N>,
    /// The result column of each source column, for a smaller result.
    columns: Vec<u16>,
    alpha: Alpha,
    sample: PhantomData<S>,
}

#[derive(Debug)]
enum Store<const N: usize> {
    /// The result has the size of the picture.
    Same(Vec<u8>),
    /// Without alpha: sums of the distances to white.
    Distances(Vec<[u32; N]>),
    Weighted(Vec<Weighted<f32>>),
    /// For more than [`MOST_SHORT`] pixels at one place.
    LongWeighted(Vec<Weighted<f64>>),
}

/// How many pixels become one, at the place that has the most.
fn most_samples(source: [u32; 2], size: [u32; 2]) -> u64 {
    let [columns, rows] = [0, 1].map(|index| u64::from(source[index].div_ceil(size[index])));
    columns * rows
}

/// The memory for the sums of a smaller result, and for the table of columns.
fn sum_bytes<const N: usize>(source: [u32; 2], size: [u32; 2]) -> u64 {
    let sum = match N {
        4 if most_samples(source, size) > MOST_SHORT => size_of::<Weighted<f64>>(),
        4 => size_of::<Weighted<f32>>(),
        _ => size_of::<[u32; N]>(),
    };
    let table = u64::from(source[0]) * size_of::<u16>() as u64;
    u64::from(size[0]) * u64::from(size[1]) * sum as u64 + table
}

impl<const N: usize, S: Channel> Canvas<N, S> {
    /// The size of a result with at most `side` pixels a side, for a larger source. A column has a
    /// number of 16 bits.
    fn small(source: [u32; 2], side: u32) -> [u32; 2] {
        small_size(source, side.min(u16::MAX.into())).into()
    }

    /// The memory for a result that is smaller than the source.
    pub fn sum_bytes(source: [u32; 2], side: u32) -> u64 {
        sum_bytes::<N>(source, Self::small(source, side))
    }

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
                columns: Vec::new(),
                alpha: Alpha::Straight,
                sample: PhantomData,
            });
        }
        let size = Self::small(source, side);
        // The sums of one result pixel without alpha must fit 32 bits.
        let samples = most_samples(source, size);
        if width > MAX_WIDTH || samples > u64::from(u32::MAX / 255) {
            return Err(Error::not_supported(format!(
                "a picture of {width} × {height} pixels"
            )));
        }
        let bytes = check(sum_bytes::<N>(source, size))?;
        let no_memory = || limit(LimitKind::DecoderBytes, limits.decoder_bytes, bytes);
        let mut columns = zeros(0_u16, width as usize).ok_or_else(no_memory)?;
        for (column, x) in columns.iter_mut().zip(0..) {
            *column = (x * u64::from(size[0]) / width) as u16;
        }
        let count = size[0] as usize * size[1] as usize;
        let store = match N {
            4 if samples > MOST_SHORT => zeros([0.0; 4], count).map(Store::LongWeighted),
            4 => zeros([0.0; 4], count).map(Store::Weighted),
            _ => zeros([0; N], count).map(Store::Distances),
        };
        Ok(Self {
            source,
            size,
            store: store.ok_or_else(no_memory)?,
            columns,
            alpha: Alpha::Straight,
            sample: PhantomData,
        })
    }

    /// The same for pixels with this kind of alpha. The last number of a pixel has to be alpha.
    pub fn with_alpha(self, alpha: Alpha) -> Self {
        Self { alpha, ..self }
    }

    /// Adds `pixels` of the source row `y`, the first at column `x` and each next one `step`
    /// columns on.
    pub fn add(&mut self, [x, y]: [u32; 2], step: u32, pixels: impl Iterator<Item = [S; N]>) {
        let width = self.size[0] as usize;
        let (x, step) = (x as usize, step as usize);
        if let Store::Same(bytes) = &mut self.store {
            let (places, _) = bytes.as_chunks_mut::<N>();
            let row = places.chunks_exact_mut(width).nth(y as usize);
            let row = row.and_then(|row| row.get_mut(x..)).unwrap_or_default();
            let places = row.iter_mut().step_by(step).zip(pixels);
            match self.alpha {
                Alpha::Straight => places.for_each(|(place, pixel)| *place = pixel.map(S::byte)),
                Alpha::Multiplied => places.for_each(|(place, pixel)| *place = divided(pixel)),
            }
            return;
        }
        let row = u64::from(y) * u64::from(self.size[1]) / u64::from(self.source[1]);
        let row = row as usize * width..(row as usize + 1) * width;
        let columns = self.columns.get(x..).unwrap_or_default();
        let pixels = columns.iter().step_by(step).zip(pixels);
        match &mut self.store {
            Store::Same(_) => {}
            Store::Distances(sums) => {
                let Some(sums) = sums.get_mut(row) else {
                    return;
                };
                for (&column, pixel) in pixels {
                    for (sum, sample) in sums[usize::from(column)].iter_mut().zip(pixel) {
                        *sum += u32::from(255 - sample.byte());
                    }
                }
            }
            Store::Weighted(sums) => add_row(sums.get_mut(row), pixels, self.alpha),
            Store::LongWeighted(sums) => add_row(sums.get_mut(row), pixels, self.alpha),
        }
    }

    pub fn finish(self, stop: &Stop) -> Result<DynamicImage> {
        let bytes = match self.store {
            Store::Same(bytes) => bytes,
            Store::Distances(sums) => averages(self.source, self.size, &sums, stop, distance)?,
            Store::Weighted(sums) => averages(
                self.source,
                self.size,
                &sums,
                stop,
                weighted_average::<_, S>,
            )?,
            Store::LongWeighted(sums) => averages(
                self.source,
                self.size,
                &sums,
                stop,
                weighted_average::<_, S>,
            )?,
        };
        image_of::<N>(self.size, bytes)
    }
}

/// Adds the pixels of a source row to the sums of a result row. Each one has the number of its
/// column.
fn add_row<'c, F: Number, S: Channel, const N: usize>(
    sums: Option<&mut [Weighted<F>]>,
    pixels: impl Iterator<Item = (&'c u16, [S; N])>,
    alpha: Alpha,
) {
    let Some(sums) = sums else {
        return;
    };
    match alpha {
        Alpha::Straight => add_pixels(sums, pixels, add_weighted::<false, F, S>),
        Alpha::Multiplied => add_pixels(sums, pixels, add_weighted::<true, F, S>),
    }
}

fn add_pixels<'c, F: Number, S: Channel, const N: usize>(
    sums: &mut [Weighted<F>],
    pixels: impl Iterator<Item = (&'c u16, [S; N])>,
    add: impl Fn(&mut Weighted<F>, [S; 4]),
) {
    // Pixels beside each other mostly have the same place. Their sum goes back when the place
    // changes, which takes half the time.
    let mut place = 0;
    let mut sum = sums[place];
    for (&column, pixel) in pixels {
        let column = usize::from(column);
        if column != place {
            sums[place] = sum;
            place = column;
            sum = sums[place];
        }
        if let Some(pixel) = pixel.first_chunk() {
            add(&mut sum, *pixel);
        }
    }
    sums[place] = sum;
}

/// The pixels of a smaller result out of their sums.
fn averages<T, const N: usize>(
    source: [u32; 2],
    [width, height]: [u32; 2],
    sums: &[T],
    stop: &Stop,
    average: impl Fn(&T, u64) -> [u8; N],
) -> Result<Vec<u8>> {
    let columns = samples(source[0], width);
    let rows = samples(source[1], height);
    let mut bytes = Vec::with_capacity(sums.len() * N);
    for (sums, &rows) in sums.chunks(width as usize).zip(&rows) {
        stop.check()?;
        for (sum, &columns) in sums.iter().zip(&columns) {
            bytes.extend(average(sum, u64::from(columns) * u64::from(rows)));
        }
    }
    Ok(bytes)
}

/// The color of one result pixel without alpha, out of the distances of `count` pixels to white.
fn distance<const N: usize>(sum: &[u32; N], count: u64) -> [u8; N] {
    sum.map(|sum| nearest(count * 255 - u64::from(sum), count))
}

/// `None` if the system has less memory than the caller allows.
fn zeros<T: Copy>(zero: T, count: usize) -> Option<Vec<T>> {
    let mut values = Vec::new();
    values.try_reserve_exact(count).ok()?;
    values.resize(count, zero);
    Some(values)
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
pub(crate) fn same<const N: usize, S: Copy>(row: &[S]) -> impl Iterator<Item = [S; N]> + '_ {
    row.as_chunks::<N>().0.iter().copied()
}

/// Gray with alpha as RGBA.
pub(crate) fn gray_alpha<S: Copy>(row: &[S]) -> impl Iterator<Item = [S; 4]> + '_ {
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
        let mut canvas = Canvas::<4, u8>::new([5, 3], 9, &limits, &Stop::new()).unwrap();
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
            let mut gray = Canvas::<1, u8>::new(source, side, &limits, &Stop::new()).unwrap();
            let mut rgba = Canvas::<4, u8>::new(source, side, &limits, &Stop::new()).unwrap();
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
            let mut gray = Canvas::<1, u8>::new([4, 4], side, &limits, &Stop::new()).unwrap();
            let mut rgba = Canvas::<4, u8>::new([4, 4], side, &limits, &Stop::new()).unwrap();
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
        let mut canvas = Canvas::<1, u8>::new([40, 40], 20, &Limits::default(), &stop).unwrap();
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
        let mut canvas = Canvas::<4, u8>::new([2, 1], 1, &Limits::default(), &Stop::new()).unwrap();
        canvas.add([0, 0], 1, [[200, 100, 50, 255], [0, 255, 0, 0]].into_iter());
        let reduced = canvas.finish(&Stop::new()).unwrap().into_rgba8();
        assert_eq!(reduced.get_pixel(0, 0).0, [200, 100, 50, 128]);
    }

    /// The color of an almost transparent pixel is the same as before, and not 0 or 255.
    #[test]
    fn a_low_alpha_keeps_its_color() {
        let limits = Limits::default();
        for alpha in [1, 2, 10, 255] {
            let mut canvas = Canvas::new([4, 4], 2, &limits, &Stop::new()).unwrap();
            for y in 0..4 {
                canvas.add([0, y], 1, [[100_u8, 150, 200, alpha]; 4].into_iter());
            }
            let reduced = canvas.finish(&Stop::new()).unwrap().into_rgba8();
            assert_eq!(reduced.into_raw(), [100, 150, 200, alpha].repeat(4));
        }
    }

    /// Both kinds of sums, below and above the number of pixels where the exact ones begin.
    #[test]
    fn large_areas_have_exact_sums() {
        let limits = Limits::default();
        let stop = Stop::new();
        for width in [40, 64, 65, 3000] {
            // The numbers of the left half are the highest ones, and the right half is dark and almost
            // transparent.
            let pixel = |x| {
                if x < width / 2 {
                    [u16::MAX; 4]
                } else {
                    [0, 0, 257, 257]
                }
            };
            let mut canvas = Canvas::new([width, 64], 1, &limits, &stop).unwrap();
            for y in 0..64 {
                canvas.add([0, y], 1, (0..width).map(pixel));
            }
            assert_eq!(
                matches!(canvas.store, Store::LongWeighted(_)),
                width * 64 > 4096
            );
            let reduced = canvas.finish(&stop).unwrap();
            let row = |_| (0..width).map(pixel);
            let whole = shrink_alpha([width, 64], 1, Alpha::Straight, &stop, row).unwrap();
            assert_eq!(reduced, whole);
            let (left, right) = (f64::from(width / 2), f64::from(width - width / 2));
            let (alpha, count) = (left * 255.0 + right, left + right);
            let red = left * 255.0 * 255.0 / alpha;
            let blue = (left * 255.0 * 255.0 + right) / alpha;
            let wanted = [red, red, blue, alpha / count].map(|value| value.round() as u8);
            assert_eq!(reduced.into_rgba8().into_raw(), wanted, "{width}");
        }
    }

    #[test]
    fn a_stop_ends_the_work_on_a_picture_in_memory() {
        let stop = Stop::new();
        let row = |y| {
            if y == 100 {
                stop.stop();
            }
            assert!(y < 200, "the stop came at row 100");
            [[9_u8; 4]; 2].into_iter()
        };
        assert!(matches!(
            shrink([2, 1000], 5, &stop, row),
            Err(Error::Stopped)
        ));
    }

    #[test]
    fn impossible_dimensions_are_refused_before_anything_is_allocated() {
        let limits = Limits::default();
        let new = |source, side| Canvas::<4, u8>::new(source, side, &limits, &Stop::new());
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
        // More than 4096 pixels at one place need sums of twice the size.
        let bytes = Canvas::<4, u8>::sum_bytes;
        assert_eq!(bytes([6400, 6400], 100), 100 * 100 * 16 + 6400 * 2);
        assert_eq!(bytes([6401, 6400], 100), 100 * 100 * 32 + 6401 * 2);
        // The same picture in gray needs a quarter.
        assert!(Canvas::<1, u8>::new([6000, 6000], 6000, &limits, &Stop::new()).is_ok());
    }
}
