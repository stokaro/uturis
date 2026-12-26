//! Transparent pictures that are made smaller, against averages that this file computes itself.

mod common;

use common::{decode_with, encode, noise, open, png_with_exif, rgba, size};
use image::{DynamicImage, GrayAlphaImage, ImageBuffer, ImageFormat, LumaA, Rgba, RgbaImage};
use uturis_base::{Limits, Stop};
use uturis_picture::{Direction, Request};

const SIZE: [u32; 2] = [61, 43];

/// Pixels that nobody can guess. A third of them is transparent and has a color all the same, and a
/// third is almost transparent.
fn pixel(x: u32, y: u32) -> [u8; 4] {
    let [red, green, blue, alpha] = [0, 100, 200, 300].map(|part| noise(x + part, y));
    let alpha = match noise(x, y + 100) % 3 {
        0 => 0,
        1 => alpha % 9,
        _ => alpha,
    };
    [red, green, blue, alpha]
}

/// The same with 16 bits. An alpha below 129 is 0 with 8 bits, but its color counts.
fn deep_pixel(x: u32, y: u32) -> [u16; 4] {
    let low = [400, 500, 600, 700].map(|part| u16::from(noise(x + part, y)));
    let [red, green, blue, _] = pixel(x, y).map(|high| u16::from(high) << 8);
    let alpha = match noise(x, y + 100) % 3 {
        0 => 0,
        1 => low[3] * 3,
        _ => u16::from(noise(x + 300, y)) << 8 | low[3],
    };
    [red | low[0], green | low[1], blue | low[2], alpha]
}

/// The rounded size of a smaller picture.
fn small_size([width, height]: [u32; 2], side: u32) -> [u32; 2] {
    let longest = f64::from(width.max(height));
    [width, height].map(|length| {
        let length = f64::from(length) * f64::from(side) / longest;
        (length.round() as u32).max(1)
    })
}

/// The averages of the pixels at each place, in whole numbers and rounded to the nearest one. A color
/// counts as much as its alpha. `most` is the highest number of the file.
fn averages(
    [width, height]: [u32; 2],
    side: u32,
    most: u128,
    pixel: impl Fn(u32, u32) -> [u128; 4],
) -> Vec<[u8; 4]> {
    let small = small_size([width, height], side);
    let mut sums = vec![[0_u128; 5]; (small[0] * small[1]) as usize];
    for y in 0..height {
        for x in 0..width {
            let place = y * small[1] / height * small[0] + x * small[0] / width;
            let [red, green, blue, alpha] = pixel(x, y);
            let values = [red * alpha, green * alpha, blue * alpha, alpha, 1];
            for (sum, value) in sums[place as usize].iter_mut().zip(values) {
                *sum += value;
            }
        }
    }
    let rounded = |sum: u128, count: u128| ((sum * 510 + count * most) / (count * most * 2)) as u8;
    let average = |[red, green, blue, alpha, count]: [u128; 5]| {
        let [red, green, blue] = [red, green, blue].map(|sum| rounded(sum, alpha.max(1)));
        [red, green, blue, rounded(alpha, count)]
    };
    sums.into_iter().map(average).collect()
}

/// Limits that a picture of this size is over, so that it is made smaller while it is read.
fn in_parts([width, height]: [u32; 2]) -> Limits {
    let mut limits = Limits::default();
    limits.pixels = u64::from(width * height) - 1;
    limits
}

fn rgba_picture() -> DynamicImage {
    RgbaImage::from_fn(SIZE[0], SIZE[1], |x, y| Rgba(pixel(x, y))).into()
}

/// A GIF with two frames, each with these pixels. A pixel is there or not, so it is there if its
/// alpha is more than 127.
fn gif_pixel(x: u32, y: u32) -> [u8; 4] {
    let [red, green, _, alpha] = pixel(x, y);
    if alpha > 127 {
        [red & 0xf0, green & 0xf0, 50, 255]
    } else {
        [0; 4]
    }
}

fn gif() -> Vec<u8> {
    let palette = (0..=255_u8).flat_map(|index| [index & 0xf0, index << 4, 50]);
    let palette: Vec<u8> = palette.collect();
    // No pixel that is there has this color.
    let transparent = (0..=255).find(|index| {
        (0..SIZE[0] * SIZE[1]).all(|at| {
            let [red, green, _, alpha] = gif_pixel(at % SIZE[0], at / SIZE[0]);
            alpha == 0 || red | green >> 4 != *index
        })
    });
    let transparent = transparent.unwrap();
    let pixels = (0..SIZE[0] * SIZE[1]).map(|at| {
        let [red, green, _, alpha] = gif_pixel(at % SIZE[0], at / SIZE[0]);
        if alpha == 0 {
            transparent
        } else {
            red | green >> 4
        }
    });
    let frame = gif::Frame {
        width: SIZE[0] as u16,
        height: SIZE[1] as u16,
        transparent: Some(transparent),
        dispose: gif::DisposalMethod::Background,
        buffer: pixels.collect::<Vec<_>>().into(),
        ..gif::Frame::default()
    };
    let mut bytes = Vec::new();
    let mut encoder =
        gif::Encoder::new(&mut bytes, SIZE[0] as u16, SIZE[1] as u16, &palette).unwrap();
    encoder.write_frame(&frame).unwrap();
    encoder.write_frame(&frame).unwrap();
    drop(encoder);
    bytes
}

#[track_caller]
fn assert_near(found: &[[u8; 4]], wanted: &[[u8; 4]], tolerance: u8, name: &str) {
    assert_eq!(found.len(), wanted.len(), "{name}");
    for (place, (found, wanted)) in found.iter().zip(wanted).enumerate() {
        let is_near = common::is_near(*found, *wanted, tolerance);
        assert!(is_near, "{name} at {place}: {found:?} and not {wanted:?}");
    }
}

#[test]
fn a_color_counts_as_much_as_its_alpha() {
    let color = rgba_picture();
    let gray = GrayAlphaImage::from_fn(SIZE[0], SIZE[1], |x, y| {
        let [gray, _, _, alpha] = pixel(x, y);
        LumaA([gray, alpha])
    });
    let gray = DynamicImage::from(gray);
    let of_color = |x, y| pixel(x, y).map(u128::from);
    let of_gray = |x, y| {
        let [gray, _, _, alpha] = of_color(x, y);
        [gray, gray, gray, alpha]
    };
    for side in [1, 7, 20, 33, 60] {
        let colors = averages(SIZE, side, 255, of_color);
        let grays = averages(SIZE, side, 255, of_gray);
        let dots = averages(SIZE, side, 255, |x, y| gif_pixel(x, y).map(u128::from));
        for (name, bytes, wanted) in [
            ("PNG", encode(&color, ImageFormat::Png), &colors),
            ("gray PNG", encode(&gray, ImageFormat::Png), &grays),
            ("TIFF", encode(&color, ImageFormat::Tiff), &colors),
            ("WebP", encode(&color, ImageFormat::WebP), &colors),
            ("QOI", encode(&color, ImageFormat::Qoi), &colors),
            ("TGA", encode(&color, ImageFormat::Tga), &colors),
            ("ICO", encode(&color, ImageFormat::Ico), &colors),
            ("GIF", gif(), &dots),
        ] {
            let mut ways = vec![Limits::default()];
            if name.ends_with("PNG") || name == "TIFF" {
                ways.push(in_parts(SIZE));
            }
            for (way, limits) in ways.iter().enumerate() {
                let picture = decode_with(&bytes, &Request::within(side), limits).unwrap();
                assert_eq!(<[u32; 2]>::from(size(&picture)), small_size(SIZE, side));
                let name = format!("{name}, side {side}, way {way}");
                assert_near(&rgba(&picture), wanted, 0, &name);
            }
        }
        // A later frame has a way of its own.
        let request = Request::within(side).of_frame(1);
        let frame = open(&gif()).unwrap().decode(&request, &Stop::new());
        assert_near(
            &rgba(&frame.unwrap()),
            &dots,
            0,
            "the second frame of a GIF",
        );
    }
}

#[test]
fn a_color_with_16_bits_counts_as_much_as_its_alpha() {
    let color = ImageBuffer::from_fn(SIZE[0], SIZE[1], |x, y| Rgba(deep_pixel(x, y)));
    let color = DynamicImage::ImageRgba16(color);
    let gray = ImageBuffer::from_fn(SIZE[0], SIZE[1], |x, y| {
        let [gray, _, _, alpha] = deep_pixel(x, y);
        LumaA([gray, alpha])
    });
    let gray = DynamicImage::ImageLumaA16(gray);
    let of_color = |x, y| deep_pixel(x, y).map(u128::from);
    let of_gray = |x, y| {
        let [gray, _, _, alpha] = of_color(x, y);
        [gray, gray, gray, alpha]
    };
    for side in [1, 7, 20, 33, 60] {
        let colors = averages(SIZE, side, 65_535, of_color);
        let grays = averages(SIZE, side, 65_535, of_gray);
        for (name, bytes, wanted) in [
            ("PNG", encode(&color, ImageFormat::Png), &colors),
            ("gray PNG", encode(&gray, ImageFormat::Png), &grays),
            ("TIFF", encode(&color, ImageFormat::Tiff), &colors),
            ("Farbfeld", encode(&color, ImageFormat::Farbfeld), &colors),
        ] {
            let mut ways = vec![Limits::default()];
            if name != "Farbfeld" {
                ways.push(in_parts(SIZE));
            }
            for (way, limits) in ways.iter().enumerate() {
                let picture = decode_with(&bytes, &Request::within(side), limits).unwrap();
                let name = format!("{name}, side {side}, way {way}");
                assert_near(&rgba(&picture), wanted, 1, &name);
            }
        }
    }
}

#[test]
fn a_floating_point_color_counts_as_much_as_its_alpha() {
    let image = image::Rgba32FImage::from_fn(SIZE[0], SIZE[1], |x, y| {
        Rgba(pixel(x, y).map(|value| f32::from(value) / 255.0))
    });
    let bytes = encode(&image.into(), ImageFormat::OpenExr);
    for side in [1, 7, 33, 60] {
        let picture = decode_with(&bytes, &Request::within(side), &Limits::default()).unwrap();
        let wanted = averages(SIZE, side, 255, |x, y| pixel(x, y).map(u128::from));
        assert_near(&rgba(&picture), &wanted, 1, &format!("side {side}"));
    }

    // Colors without an end are not seen behind a transparent pixel.
    let endless = [f32::INFINITY, f32::NEG_INFINITY, f32::NAN, 0.0];
    let image = image::Rgba32FImage::from_fn(8, 2, |x, _| {
        Rgba(if x % 2 == 0 {
            [0.2, 0.4, 0.6, 1.0]
        } else {
            endless
        })
    });
    let bytes = encode(&image.into(), ImageFormat::OpenExr);
    let picture = decode_with(&bytes, &Request::within(4), &Limits::default()).unwrap();
    assert_near(&rgba(&picture), &[[51, 102, 153, 128]; 4], 0, "endless");
}

#[test]
fn stripes_keep_their_color_and_a_hidden_color_stays_hidden() {
    let stripes = RgbaImage::from_fn(40, 40, |x, _| {
        Rgba(if x % 2 == 0 {
            [255, 0, 0, 255]
        } else {
            [0, 0, 0, 0]
        })
    });
    let hidden = RgbaImage::from_pixel(40, 40, Rgba([10, 200, 30, 0]));
    for (image, wanted) in [(stripes, [255, 0, 0, 128]), (hidden, [0; 4])] {
        let image = DynamicImage::from(image);
        let deep = DynamicImage::from(image.to_rgba16());
        for (image, format) in [
            (&image, ImageFormat::Png),
            (&image, ImageFormat::Tiff),
            (&image, ImageFormat::WebP),
            (&deep, ImageFormat::Png),
            (&deep, ImageFormat::Tiff),
        ] {
            let bytes = encode(image, format);
            let mut ways = vec![Limits::default()];
            if format != ImageFormat::WebP {
                ways.push(in_parts([40, 40]));
            }
            for limits in ways {
                let picture = decode_with(&bytes, &Request::within(20), &limits).unwrap();
                assert_eq!(rgba(&picture), [wanted; 400], "{format:?}");
            }
        }
    }
}

/// The pixels are put together before the picture is turned, whichever way it is read.
#[test]
fn a_turned_picture_has_the_same_averages_in_both_ways() {
    let image = rgba_picture();
    let deep = DynamicImage::from(image.to_rgba16());
    let request = Request::within(20);
    let [width, height] = small_size(SIZE, 20);
    let stored = averages(SIZE, 20, 255, |x, y| pixel(x, y).map(u128::from));
    let stored = RgbaImage::from_raw(width, height, stored.concat()).unwrap();
    for number in 1..=8 {
        let mut wanted = DynamicImage::from(stored.clone());
        let direction = Direction::from_exif(number).unwrap();
        wanted.apply_orientation(
            image::metadata::Orientation::from_exif(direction.exif() as u8).unwrap(),
        );
        let wanted = wanted.into_rgba8();
        let wanted: Vec<_> = wanted.pixels().map(|pixel| pixel.0).collect();
        let exif = common::exif(number, 0);
        for (image, tolerance) in [(&image, 0), (&deep, 1)] {
            let bytes = png_with_exif(image, &exif);
            for limits in [Limits::default(), in_parts(SIZE)] {
                let picture = decode_with(&bytes, &request, &limits).unwrap();
                assert_near(&rgba(&picture), &wanted, tolerance, &format!("{number}"));
            }
        }
        let bytes = common::webp_with_exif(&image, &exif);
        let picture = decode_with(&bytes, &request, &Limits::default()).unwrap();
        assert_near(&rgba(&picture), &wanted, 0, &format!("WebP {number}"));
    }
}

/// Almost four million pixels with the highest numbers become one.
#[test]
fn sums_of_a_large_area_do_not_overflow() {
    let size = [2600, 1500];
    let white = ImageBuffer::from_pixel(size[0], size[1], Rgba([u16::MAX; 4]));
    let white = DynamicImage::ImageRgba16(white);
    let dark = ImageBuffer::from_fn(size[0], size[1], |x, _| {
        Rgba(if x < size[0] / 2 {
            [u16::MAX; 4]
        } else {
            [0, 0, 0, 257]
        })
    });
    let dark = DynamicImage::ImageRgba16(dark);
    for (image, wanted) in [(white, [255; 4]), (dark, [254, 254, 254, 128])] {
        for image in [image.clone(), DynamicImage::from(image.to_rgba8())] {
            for format in [ImageFormat::Png, ImageFormat::Tiff] {
                let bytes = encode(&image, format);
                for limits in [Limits::default(), in_parts(size)] {
                    let picture = decode_with(&bytes, &Request::within(1), &limits).unwrap();
                    assert_eq!(rgba(&picture), [wanted], "{format:?}");
                }
            }
        }
    }
}
