//! Transparent pictures that are made smaller, against averages that this file computes itself.

mod common;

use common::{
    decode_with, encode, in_parts, noise, open, png_with_exif, raw_tiff, rgba, size, small_size,
    sums, turned,
};
use image::{DynamicImage, GrayAlphaImage, ImageBuffer, ImageFormat, LumaA, Rgba, RgbaImage};
use uturis_base::{Limits, Stop};
use uturis_picture::Request;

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

/// `sum` divided by `count`, as a number of 8 bits and rounded to the nearest one. `most` is the
/// highest number of the file.
fn rounded(sum: u128, count: u128, most: u128) -> u8 {
    ((sum * 510 + count * most) / (count * most * 2)) as u8
}

/// The averages of the pixels at each place, in whole numbers. A color counts as much as its alpha.
fn averages(
    whole: [u32; 2],
    side: u32,
    most: u128,
    pixel: impl Fn(u32, u32) -> [u128; 4],
) -> Vec<[u8; 4]> {
    let sums = sums(whole, side, |x, y| {
        let [red, green, blue, alpha] = pixel(x, y);
        [red * alpha, green * alpha, blue * alpha, alpha]
    });
    let average = |([red, green, blue, alpha], count): ([u128; 4], u128)| {
        let [red, green, blue] = [red, green, blue].map(|sum| rounded(sum, alpha.max(1), most));
        [red, green, blue, rounded(alpha, count, most)]
    };
    sums.into_iter().map(average).collect()
}

/// The same for colors that are multiplied with alpha in the file. A color above its alpha is 1.
/// With the size of the picture as `side`, these are its pixels.
fn averages_of_multiplied(
    whole: [u32; 2],
    side: u32,
    most: u128,
    pixel: impl Fn(u32, u32) -> [u128; 4],
) -> Vec<[u8; 4]> {
    let sums = sums(whole, side, |x, y| {
        let [red, green, blue, alpha] = pixel(x, y);
        [red.min(alpha), green.min(alpha), blue.min(alpha), alpha]
    });
    let average = |([red, green, blue, alpha], count): ([u128; 4], u128)| {
        let [red, green, blue] = [red, green, blue].map(|sum| rounded(sum, alpha.max(1), 1));
        [red, green, blue, rounded(alpha, count, most)]
    };
    sums.into_iter().map(average).collect()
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
    let numbers = |x, y| pixel(x, y).map(|value| f32::from(value) / 255.0);
    let straight: Vec<_> = pixels(SIZE, numbers).as_flattened().to_vec();
    let multiplied = pixels(SIZE, |x, y| {
        let [red, green, blue, alpha] = numbers(x, y);
        [red * alpha, green * alpha, blue * alpha, alpha]
    });
    let multiplied = multiplied.as_flattened();
    // An OpenEXR has always colors that are multiplied, and a TIFF can say it.
    for (name, bytes) in [
        ("OpenEXR", exr(SIZE, multiplied)),
        ("TIFF", float_tiff(SIZE, 1, multiplied)),
        ("TIFF, not multiplied", float_tiff(SIZE, 2, &straight)),
    ] {
        for side in [1, 7, 33, 60] {
            let picture = decode_with(&bytes, &Request::within(side), &Limits::default()).unwrap();
            let wanted = averages(SIZE, side, 255, |x, y| pixel(x, y).map(u128::from));
            assert_near(&rgba(&picture), &wanted, 1, &format!("{name}, side {side}"));
        }
        let picture = decode_with(&bytes, &Request::full(), &Limits::default()).unwrap();
        let wanted = pixels(SIZE, |x, y| match pixel(x, y) {
            [_, _, _, 0] if !name.ends_with("not multiplied") => [0; 4],
            pixel => pixel,
        });
        assert_near(&rgba(&picture), &wanted, 0, name);
    }

    // Colors without an end are not seen behind a transparent pixel.
    let endless = [f32::INFINITY, f32::NEG_INFINITY, f32::NAN, 0.0];
    let odd = |odd: [f32; 4]| {
        pixels([8, 2], |x, _| {
            if x % 2 == 0 {
                [0.2, 0.4, 0.6, 1.0]
            } else {
                odd
            }
        })
    };
    let within = |bytes: &[u8]| {
        let picture = decode_with(bytes, &Request::within(4), &Limits::default()).unwrap();
        rgba(&picture)
    };
    let hidden = odd(endless);
    for bytes in [
        exr([8, 2], hidden.as_flattened()),
        float_tiff([8, 2], 2, hidden.as_flattened()),
    ] {
        assert_near(&within(&bytes), &[[51, 102, 153, 128]; 4], 0, "hidden");
    }
    // A color without an end that is seen is white or black, and what is not a number is 1.
    let seen = odd([f32::INFINITY, f32::NEG_INFINITY, f32::NAN, 0.5]);
    let bytes = exr([8, 2], seen.as_flattened());
    assert_near(&within(&bytes), &[[255, 0, 255, 191]; 4], 0, "seen");
}

/// OpenEXR can have more light than alpha, for example in a flame. In the size of the file, the color
/// is cut to 1. In a smaller picture, the light counts as it is, and only the average is cut.
#[test]
fn light_above_alpha_does_not_overflow() {
    let light = [
        [3.0, 0.5, 0.25, 0.5],
        // No color can be seen without alpha.
        [1.0, 1.0, 1.0, 0.0],
        // More than opaque is opaque, and the color belongs to that alpha.
        [1.0, 0.5, 0.0, 2.0],
        [-1.0, 0.25, 1e30, 1e-30],
    ];
    let request = |bytes: &[u8], request: &Request| {
        rgba(&decode_with(bytes, request, &Limits::default()).unwrap())
    };
    let bytes = exr([4, 1], light.as_flattened());
    let wanted = [
        [255, 255, 128, 128],
        [0; 4],
        [128, 64, 0, 255],
        [0, 255, 255, 0],
    ];
    assert_near(&request(&bytes, &Request::full()), &wanted, 0, "light");

    // The light has 1.8 times the highest color, and half the weight of the black pixel beside it.
    let pair = [[0.9, 0.0, 0.0, 0.5], [0.0, 0.0, 0.0, 1.0]];
    let bytes = exr([2, 1], pair.as_flattened());
    let found = request(&bytes, &Request::within(1));
    assert_near(&found, &[[153, 0, 0, 191]], 0, "a pair");
    // The highest numbers of all, at more places than the short sums take.
    let bright = vec![[f32::MAX, f32::MAX, 0.0, 1.0]; 100 * 100];
    let bytes = exr([100, 100], bright.as_flattened());
    for side in [1, 10] {
        let found = request(&bytes, &Request::within(side));
        let wanted = vec![[255, 255, 0, 255]; (side * side) as usize];
        assert_near(&found, &wanted, 0, "bright");
    }
}

fn pixels<T>([width, height]: [u32; 2], pixel: impl Fn(u32, u32) -> T) -> Vec<T> {
    let places = (0..height).flat_map(|y| (0..width).map(move |x| (x, y)));
    places.map(|(x, y)| pixel(x, y)).collect()
}

fn exr([width, height]: [u32; 2], numbers: &[f32]) -> Vec<u8> {
    let image = image::Rgba32FImage::from_raw(width, height, numbers.to_vec()).unwrap();
    encode(&image.into(), ImageFormat::OpenExr)
}

fn float_tiff(size: [u32; 2], extra: u32, numbers: &[f32]) -> Vec<u8> {
    let strip = numbers.iter().flat_map(|number| number.to_le_bytes());
    let entries = [
        (258, 32),
        (259, 1),
        (262, 2),
        (277, 4),
        (338, extra),
        (339, 3),
    ];
    raw_tiff(size, &entries, &[strip.collect()])
}

/// A TIFF with alpha. `photometric` is 2 for RGB, 1 for gray, and 0 for gray whose highest number is
/// black. `extra` is 1 for colors that are multiplied with alpha, and 2 for others.
fn tiff(
    size: [u32; 2],
    bits: u32,
    photometric: u32,
    extra: u32,
    is_planar: bool,
    pixel: impl Fn(u32, u32) -> [u16; 4],
) -> Vec<u8> {
    let channels: &[usize] = if photometric == 2 {
        &[0, 1, 2, 3]
    } else {
        &[0, 3]
    };
    let number = |number: u16| match bits {
        8 => vec![number as u8],
        _ => number.to_le_bytes().to_vec(),
    };
    let pixels = pixels(size, pixel);
    let strips = if is_planar {
        let of_channel =
            |channel: &usize| pixels.iter().flat_map(|p| number(p[*channel])).collect();
        channels.iter().map(of_channel).collect()
    } else {
        let numbers = pixels.iter().flat_map(|p| channels.iter().map(|c| p[*c]));
        vec![numbers.flat_map(number).collect()]
    };
    let entries = [
        (258, bits),
        (259, 1),
        (262, photometric),
        (277, channels.len() as u32),
        (284, if is_planar { 2 } else { 1 }),
        (338, extra),
    ];
    raw_tiff(size, &entries, &strips)
}

/// Numbers up to alpha, some above it, and some behind a transparent pixel.
fn multiplied_pixel(x: u32, y: u32) -> [u8; 4] {
    let [red, green, blue, alpha] = pixel(x, y);
    let up_to = |number: u8| (u16::from(number) * u16::from(alpha) / 255) as u8;
    match noise(x + 400, y) % 5 {
        0 => [red, green, blue, alpha],
        _ => [up_to(red), up_to(green), up_to(blue), alpha],
    }
}

fn deep_multiplied_pixel(x: u32, y: u32) -> [u16; 4] {
    let [red, green, blue, alpha] = deep_pixel(x, y);
    let up_to = |number: u16| (u32::from(number) * u32::from(alpha) / 65_535) as u16;
    match noise(x + 400, y) % 5 {
        0 => [red, green, blue, alpha],
        _ => [up_to(red), up_to(green), up_to(blue), alpha],
    }
}

#[test]
fn colors_that_are_multiplied_with_alpha_are_divided_by_it() {
    let longest = SIZE[0].max(SIZE[1]);
    // The picture fits into the memory, and its sums do not. Then it is divided before the average.
    let mut few = Limits::default();
    few.decoder_bytes = u64::from(SIZE[0] * SIZE[1] * 4);
    for bits in [8, 16] {
        let stored = |x, y| match bits {
            8 => multiplied_pixel(x, y).map(u16::from),
            _ => deep_multiplied_pixel(x, y),
        };
        let most = if bits == 8 { 255 } else { 65_535 };
        for photometric in [0, 1, 2] {
            let numbers = |x, y| {
                let [red, green, blue, alpha] = stored(x, y).map(u128::from);
                match photometric {
                    2 => [red, green, blue, alpha],
                    1 => [red, red, red, alpha],
                    // Alpha is the number of black.
                    _ => {
                        let gray = alpha.saturating_sub(red);
                        [gray, gray, gray, alpha]
                    }
                }
            };
            for is_planar in [false, true] {
                let bytes = tiff(SIZE, bits, photometric, 1, is_planar, stored);
                let name = format!("{bits} bits, kind {photometric}, alone {is_planar}");
                for side in [1, 7, 20, 33, 60, longest] {
                    let wanted = averages_of_multiplied(SIZE, side, most, numbers);
                    // The sums of 16 bits are not exact.
                    let tolerance = if bits == 16 && side < longest { 1 } else { 0 };
                    let mut ways = vec![(Limits::default(), tolerance)];
                    if side < longest {
                        ways.push((in_parts(SIZE), tolerance));
                    }
                    if side == 60 && bits == 8 {
                        ways.push((few, 1));
                    }
                    for (limits, tolerance) in ways {
                        let picture = decode_with(&bytes, &Request::within(side), &limits).unwrap();
                        assert_near(
                            &rgba(&picture),
                            &wanted,
                            tolerance,
                            &format!("{name}, {side}"),
                        );
                    }
                }
            }
        }
    }
}

/// Multiples of 5 and of 51, so that each product is a whole number.
#[test]
fn the_same_picture_in_both_forms_gives_the_same_result() {
    let straight = |x, y| {
        let [red, green, blue, alpha] = pixel(x, y).map(|number| u16::from(number) / 51);
        let low = u16::from(noise(x, y + 500)) % 10 * 5;
        match alpha {
            0 => [0; 4],
            _ => [red * 50 + low.min(5), green * 50, blue * 50 + 5, alpha * 51],
        }
    };
    let multiplied = |x, y| {
        let [red, green, blue, alpha] = straight(x, y);
        let product = |number: u16| {
            assert_eq!(number * (alpha / 51) % 5, 0);
            number * (alpha / 51) / 5
        };
        [product(red), product(green), product(blue), alpha]
    };
    let deep =
        |[red, green, blue, alpha]: [u16; 4]| [red * 257, green * 257, blue * 257, alpha * 257];
    let numbers = |[red, green, blue, alpha]: [u16; 4]| {
        [red, green, blue, alpha].map(|number| f32::from(number) / 255.0)
    };
    let floats = pixels(SIZE, |x, y| numbers(multiplied(x, y)));
    let files = [
        ("8 bits", tiff(SIZE, 8, 2, 1, false, multiplied), 0),
        ("8 bits alone", tiff(SIZE, 8, 2, 1, true, multiplied), 0),
        (
            "16 bits",
            tiff(SIZE, 16, 2, 1, false, |x, y| deep(multiplied(x, y))),
            1,
        ),
        ("OpenEXR", exr(SIZE, floats.as_flattened()), 1),
    ];
    let other = tiff(SIZE, 8, 2, 2, false, straight);
    for request in [1, 7, 20, 33, 60]
        .map(Request::within)
        .into_iter()
        .chain([Request::full()])
    {
        let wanted = rgba(&decode_with(&other, &request, &Limits::default()).unwrap());
        for (name, bytes, tolerance) in &files {
            let tolerance = if request == Request::full() {
                0
            } else {
                *tolerance
            };
            let picture = decode_with(bytes, &request, &Limits::default()).unwrap();
            assert_near(
                &rgba(&picture),
                &wanted,
                tolerance,
                &format!("{name}, {request:?}"),
            );
        }
    }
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
        let wanted = turned(stored.clone(), number).into_rgba8();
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

/// More pixels at one place have longer sums.
#[test]
fn a_large_area_of_multiplied_colors_keeps_its_color() {
    let size = [100, 100];
    let floats = vec![[0.25_f32, 0.1, 0.0, 0.5]; 100 * 100];
    let files = [
        exr(size, floats.as_flattened()),
        tiff(size, 8, 2, 1, false, |_, _| [64, 26, 0, 128]),
        tiff(size, 16, 2, 1, false, |_, _| {
            [64, 26, 0, 128].map(|n| n * 257)
        }),
    ];
    for bytes in files {
        for side in [1, 2] {
            let picture = decode_with(&bytes, &Request::within(side), &Limits::default()).unwrap();
            let wanted = vec![[128, 51, 0, 128]; (side * side) as usize];
            assert_near(&rgba(&picture), &wanted, 1, &format!("side {side}"));
        }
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
