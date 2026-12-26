//! Pictures without alpha that are made smaller, against averages that this file computes itself.
//!
//! A picture is decoded whole and then made smaller, or made smaller while it is read. The limits of
//! the caller decide it, and nobody can see it in the result.

mod common;

use common::{
    decode, decode_with, encode, in_parts, noise, png_with_exif, raw_tiff, rgba, size, small_size,
    sums, turned,
};
use image::{DynamicImage, ImageBuffer, ImageFormat, Luma, Rgb, RgbImage};
use uturis_base::Limits;
use uturis_picture::{Pixels, Request};

/// Sizes that are no multiples of the results. The last ones are narrow. A rule that calculates the
/// places with `f32` takes a wrong column for 88 pixels that become 20 or 33.
const SIZES: [[u32; 2]; 6] = [[61, 43], [88, 57], [100, 37], [90, 131], [257, 9], [3, 200]];
const SIDES: [u32; 6] = [1, 7, 20, 33, 47, 60];

/// 16 bits that nobody can guess. The high ones are those of a picture with 8 bits.
fn pixel(x: u32, y: u32) -> [u16; 3] {
    [0, 100, 200].map(|part| u16::from_be_bytes([noise(x + part, y), noise(x + part, y + 300)]))
}

fn short_pixel(x: u32, y: u32) -> [u8; 3] {
    pixel(x, y).map(|number| (number >> 8) as u8)
}

/// The averages of the pixels at each place, in whole numbers. The half goes up.
fn averages(whole: [u32; 2], side: u32, pixel: impl Fn(u32, u32) -> [u8; 3]) -> Vec<[u8; 3]> {
    let sums = sums(whole, side, |x, y| pixel(x, y).map(u128::from));
    let average =
        |(sums, count): ([u128; 3], u128)| sums.map(|sum| ((sum * 2 + count) / (count * 2)) as u8);
    sums.into_iter().map(average).collect()
}

fn rgb(picture: &uturis_picture::Picture) -> Vec<[u8; 3]> {
    let pixels = rgba(picture).into_iter();
    pixels
        .map(|[red, green, blue, _]| [red, green, blue])
        .collect()
}

#[track_caller]
fn assert_near(found: &[[u8; 3]], wanted: &[[u8; 3]], tolerance: u8, name: &str) {
    assert_eq!(found.len(), wanted.len(), "{name}");
    for (place, (found, wanted)) in found.iter().zip(wanted).enumerate() {
        let is_near = (0..3).all(|part| found[part].abs_diff(wanted[part]) <= tolerance);
        assert!(is_near, "{name} at {place}: {found:?} and not {wanted:?}");
    }
}

fn rgb_picture(size: [u32; 2]) -> DynamicImage {
    RgbImage::from_fn(size[0], size[1], |x, y| Rgb(short_pixel(x, y))).into()
}

#[test]
fn a_smaller_picture_has_the_averages_of_its_places() {
    for whole in SIZES {
        let color = rgb_picture(whole);
        let gray = ImageBuffer::from_fn(whole[0], whole[1], |x, y| Luma([short_pixel(x, y)[0]]));
        let gray = DynamicImage::ImageLuma8(gray);
        for side in SIDES {
            let colors = averages(whole, side, short_pixel);
            let grays = averages(whole, side, |x, y| [short_pixel(x, y)[0]; 3]);
            for (image, wanted, formats) in [
                (
                    &color,
                    &colors,
                    &[
                        ImageFormat::Png,
                        ImageFormat::Tiff,
                        ImageFormat::Bmp,
                        ImageFormat::Pnm,
                        ImageFormat::Qoi,
                        ImageFormat::Tga,
                        ImageFormat::WebP,
                    ][..],
                ),
                (
                    &gray,
                    &grays,
                    &[ImageFormat::Png, ImageFormat::Tiff, ImageFormat::Pnm],
                ),
            ] {
                for format in formats {
                    let bytes = encode(image, *format);
                    let mut ways = vec![Limits::default()];
                    if matches!(format, ImageFormat::Png | ImageFormat::Tiff) {
                        ways.push(in_parts(whole));
                    }
                    for (way, limits) in ways.iter().enumerate() {
                        let picture = decode_with(&bytes, &Request::within(side), limits).unwrap();
                        assert_eq!(<[u32; 2]>::from(size(&picture)), small_size(whole, side));
                        let name = format!("{format:?} {whole:?}, side {side}, way {way}");
                        assert_near(&rgb(&picture), wanted, 0, &name);
                    }
                }
            }
        }
    }
}

/// Numbers of 16 bits are rounded before they are added. So the averages are the same in both ways,
/// and differ from the exact ones by 1 at most.
#[test]
fn sixteen_bits_have_the_same_averages_in_both_ways() {
    let nearest = |number: u16| ((u32::from(number) * 2 + 257) / 514) as u8;
    for whole in SIZES {
        let color = ImageBuffer::from_fn(whole[0], whole[1], |x, y| Rgb(pixel(x, y)));
        let color = DynamicImage::ImageRgb16(color);
        let gray = ImageBuffer::from_fn(whole[0], whole[1], |x, y| Luma([pixel(x, y)[0]]));
        let gray = DynamicImage::ImageLuma16(gray);
        for side in SIDES {
            let colors = averages(whole, side, |x, y| pixel(x, y).map(nearest));
            let grays: Vec<_> = colors.iter().map(|[red, ..]| [*red; 3]).collect();
            let exact = sums(whole, side, |x, y| pixel(x, y).map(u128::from)).into_iter();
            let exact = exact.map(|(sums, count)| {
                sums.map(|sum| ((sum * 2 + count * 257) / (count * 514)) as u8)
            });
            assert_near(&colors, &exact.collect::<Vec<_>>(), 1, "rounded before");
            for (image, wanted) in [(&color, &colors), (&gray, &grays)] {
                for format in [ImageFormat::Png, ImageFormat::Tiff, ImageFormat::Pnm] {
                    let bytes = encode(image, format);
                    for limits in [Limits::default(), in_parts(whole)] {
                        // This format cannot be read in parts.
                        if format == ImageFormat::Pnm && limits != Limits::default() {
                            continue;
                        }
                        let picture = decode_with(&bytes, &Request::within(side), &limits).unwrap();
                        let name = format!("{format:?} {whole:?}, side {side}");
                        assert_near(&rgb(&picture), wanted, 0, &name);
                    }
                }
            }
        }
    }
}

/// The pixels are put together before the picture is turned, whichever way it is read.
#[test]
fn a_turned_picture_has_the_same_averages_in_both_ways() {
    for whole in [[88, 57], [61, 43], [90, 131]] {
        let image = rgb_picture(whole);
        for side in [7, 20, 33] {
            let [width, height] = small_size(whole, side);
            let stored = averages(whole, side, short_pixel).concat();
            let stored = RgbImage::from_raw(width, height, stored).unwrap();
            for number in 1..=8 {
                let wanted = turned(stored.clone(), number).into_rgb8();
                let wanted: Vec<_> = wanted.pixels().map(|pixel| pixel.0).collect();
                let exif = common::exif(number, 0);
                let entries = [(258, 8), (259, 1), (262, 2), (274, number.into()), (277, 3)];
                let tiff = raw_tiff(whole, &entries, &[image.as_bytes().to_vec()]);
                let [usual, few] = [Limits::default(), in_parts(whole)];
                for (name, bytes, limits) in [
                    ("PNG", &png_with_exif(&image, &exif), usual),
                    ("PNG in parts", &png_with_exif(&image, &exif), few),
                    ("TIFF", &tiff, usual),
                    ("TIFF in parts", &tiff, few),
                    ("WebP", &common::webp_with_exif(&image, &exif), usual),
                ] {
                    let picture = decode_with(bytes, &Request::within(side), &limits).unwrap();
                    let name = format!("{name} {whole:?} {number}, side {side}");
                    assert_near(&rgb(&picture), &wanted, 0, &name);
                }
            }
        }
    }
}

/// Black and white, few bits, and palettes have their colors before the average.
#[test]
fn rare_kinds_of_tiff_have_the_same_averages_in_both_ways() {
    let whole = [88_u32, 57];
    // Two pixels in a byte, each a number of 4 bits.
    let number = |x: u32, y: u32| noise(x, y) >> 4;
    let rows = (0..whole[1]).flat_map(|y| {
        (0..whole[0].div_ceil(2)).map(move |x| number(x * 2, y) << 4 | number(x * 2 + 1, y))
    });
    let strip: Vec<u8> = rows.collect();
    let gray = |x, y| [number(x, y) * 17; 3];
    // A black pixel is a bit with the value 1.
    let bits = |x: u32, y: u32| noise(x, y) & 0xaa;
    let rows = (0..whole[1]).flat_map(|y| (0..whole[0].div_ceil(8)).map(move |x| bits(x, y)));
    let scan: Vec<u8> = rows.collect();
    let dot = |x: u32, y: u32| {
        [if bits(x / 8, y) >> (7 - x % 8) & 1 == 1 {
            0
        } else {
            255
        }; 3]
    };
    let fours = raw_tiff(whole, &[(258, 4), (259, 1), (262, 1), (277, 1)], &[strip]);
    let ones = raw_tiff(whole, &[(258, 1), (259, 1), (262, 0), (277, 1)], &[scan]);
    for side in SIDES {
        for (bytes, wanted) in [
            (&fours, averages(whole, side, gray)),
            (&ones, averages(whole, side, dot)),
        ] {
            for limits in [Limits::default(), in_parts(whole)] {
                let picture = decode_with(bytes, &Request::within(side), &limits).unwrap();
                assert_near(&rgb(&picture), &wanted, 0, &format!("side {side}"));
            }
        }
    }
}

/// A JPEG that fits into the memory follows the same rule. Its decoder has another way to make a
/// larger one smaller.
#[test]
fn a_jpeg_has_the_averages_of_its_own_pixels() {
    for whole in SIZES {
        let bytes = encode(&rgb_picture(whole), ImageFormat::Jpeg);
        let full = rgb(&decode(&bytes, &Request::full()).unwrap());
        for side in SIDES {
            let wanted = averages(whole, side, |x, y| full[(y * whole[0] + x) as usize]);
            let picture = decode(&bytes, &Request::within(side)).unwrap();
            assert_near(
                &rgb(&picture),
                &wanted,
                0,
                &format!("{whole:?}, side {side}"),
            );
        }
    }
}

/// Bright lights count as they are, and only the average is cut to 1.
#[test]
fn floating_point_has_the_averages_of_its_places() {
    let whole = [88_u32, 57];
    let number = |x, y| short_pixel(x, y).map(|number| f32::from(number) / 255.0);
    let image = image::Rgb32FImage::from_fn(whole[0], whole[1], |x, y| Rgb(number(x, y)));
    let bytes = encode(&image.into(), ImageFormat::OpenExr);
    for side in SIDES {
        let picture = decode(&bytes, &Request::within(side)).unwrap();
        let wanted = averages(whole, side, short_pixel);
        // The numbers of the file are not exact.
        assert_near(&rgb(&picture), &wanted, 1, &format!("side {side}"));
    }
    let lights = [[1.5, -1.0, f32::MAX], [0.0, 0.5, f32::MAX]];
    let image = image::Rgb32FImage::from_raw(2, 1, lights.concat()).unwrap();
    let bytes = encode(&image.into(), ImageFormat::OpenExr);
    let picture = decode(&bytes, &Request::within(1)).unwrap();
    assert_near(&rgb(&picture), &[[191, 0, 255]], 0, "lights");
}

/// The places with the most pixels have no sum that overflows.
#[test]
fn a_large_area_without_alpha_keeps_its_color() {
    let whole = [5000, 4900];
    let white = ImageBuffer::from_pixel(whole[0], whole[1], Luma([255_u8]));
    let white = DynamicImage::ImageLuma8(white);
    for format in [ImageFormat::Png, ImageFormat::Tiff] {
        let bytes = encode(&white, format);
        let picture = decode(&bytes, &Request::within(1)).unwrap();
        assert!(picture.pixels == Pixels::Gray(vec![255]), "{format:?}");
    }
}
