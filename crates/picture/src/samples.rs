//! The picture that the tests of the readers share.

use image::DynamicImage;
use uturis_base::{Limits, Stop};

use crate::reduce::Canvas;

pub(crate) const SIZE: [u32; 2] = [61, 43];

/// A gradient with a hard edge, so that a shifted, mirrored or repeated row or column shows.
pub(crate) fn pixel(x: u32, y: u32) -> [u8; 4] {
    let edge = if x > 40 && y < 10 { 200 } else { 20 };
    [(x * 4) as u8, (y * 5) as u8, edge, (255 - x * 3) as u8]
}

/// What a reader gives for a result of this size: the average of each block, or the pixels
/// themselves if they all fit.
pub(crate) fn result(side: u32) -> DynamicImage {
    average(side, pixel)
}

/// The same without alpha.
pub(crate) fn opaque_result(side: u32) -> DynamicImage {
    average(side, |x, y| {
        let [red, green, blue, _] = pixel(x, y);
        [red, green, blue]
    })
}

/// The averages of any pixels in this size.
pub(crate) fn average<const N: usize>(
    side: u32,
    pixel: impl Fn(u32, u32) -> [u8; N],
) -> DynamicImage {
    let mut canvas = Canvas::<N, u8>::new(SIZE, side, &Limits::default(), &Stop::new()).unwrap();
    for y in 0..SIZE[1] {
        canvas.add([0, y], 1, (0..SIZE[0]).map(|x| pixel(x, y)));
    }
    canvas.finish(&Stop::new()).unwrap()
}
