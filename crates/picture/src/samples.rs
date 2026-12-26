//! The picture that the tests of the readers share.

use image::RgbaImage;
use uturis_base::Limits;

use crate::reduce::Reducer;

pub(crate) const SIZE: [u32; 2] = [61, 43];

/// A gradient with a hard edge, so that a shifted, mirrored or repeated row or column shows.
pub(crate) fn pixel(x: u32, y: u32) -> [u8; 4] {
    let edge = if x > 40 && y < 10 { 200 } else { 20 };
    [(x * 4) as u8, (y * 5) as u8, edge, (255 - x * 3) as u8]
}

/// The picture in the size of a result: the pixels themselves, or the average of each block.
pub(crate) fn expected(side: u16, opaque: bool) -> RgbaImage {
    let mut reducer = Reducer::new(SIZE, side, &Limits::default()).unwrap();
    for y in 0..SIZE[1] {
        let row = (0..SIZE[0]).map(|x| sample(x, y, opaque));
        reducer.add([0, y], 1, row);
    }
    reducer.finish().unwrap()
}

/// What a reader gives for a result of this size. The pixels stay the same if they all fit.
pub(crate) fn result(side: u32, opaque: bool) -> RgbaImage {
    if side >= SIZE[0].max(SIZE[1]) {
        return RgbaImage::from_fn(SIZE[0], SIZE[1], |x, y| image::Rgba(sample(x, y, opaque)));
    }
    expected(side as u16, opaque)
}

fn sample(x: u32, y: u32, opaque: bool) -> [u8; 4] {
    let [red, green, blue, alpha] = pixel(x, y);
    [red, green, blue, if opaque { 255 } else { alpha }]
}
