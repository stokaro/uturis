//! Pictures over the limits, and those just below them.

mod common;

use common::{Large, at, black_png, decode, decode_with, encode, info, picture, size};
use image::{DynamicImage, ImageBuffer, ImageFormat, Rgba};
use uturis_base::{Error, LimitKind, Limits};
use uturis_picture::Request;

fn plain(width: u32, height: u32, format: ImageFormat) -> Vec<u8> {
    let image = image::RgbImage::from_pixel(width, height, image::Rgb([30, 120, 210]));
    encode(&DynamicImage::from(image), format)
}

#[test]
fn a_photo_becomes_a_smaller_picture() {
    let photo = plain(4032, 3024, ImageFormat::Jpeg);
    let picture = decode(&photo, &Request::within(2048)).unwrap();
    assert_eq!(size(&picture), (2048, 1536));
    assert_eq!(
        size(&decode(&photo, &Request::full()).unwrap()),
        (4032, 3024)
    );
}

#[test]
fn a_small_jpeg_with_a_large_raster_is_reduced() {
    let photo = plain(8000, 6000, ImageFormat::Jpeg);
    assert!(photo.len() < 4 * 1024 * 1024);
    let picture = decode(&photo, &Request::within(2048)).unwrap();
    assert_eq!(size(&picture), (2048, 1536));
    let error = decode(&photo, &Request::full()).err();
    assert!(
        matches!(
            error,
            Some(Error::Limit {
                kind: LimitKind::Pixels,
                most: 25_165_824,
                needed: Some(48_000_000),
            })
        ),
        "{error:?}"
    );
}

#[test]
fn a_wide_jpeg_is_reduced_and_turned() {
    let photo = image::RgbImage::from_fn(20_000, 400, |_, y| {
        if y < 200 {
            image::Rgb([220, 30, 30])
        } else {
            image::Rgb([30, 30, 220])
        }
    });
    let exif = common::exif(6, 0);
    let bytes = common::jpeg_with_exif(&DynamicImage::from(photo), &exif);
    let picture = decode(&bytes, &Request::within(2048)).unwrap();
    assert_eq!(picture.height, 2048);
    let width = picture.width;
    assert!(width.abs_diff(41) <= 1);
    let (left, right) = (at(&picture, 2, 1024), at(&picture, width - 3, 1024));
    assert!(left[2] > 200 && left[0] < 60);
    assert!(right[0] > 200 && right[2] < 60);
    // The longest side is over the limit for a result, and the pixels are not.
    let error = decode(&bytes, &Request::full()).err();
    assert!(
        matches!(
            error,
            Some(Error::Limit {
                kind: LimitKind::LongestSide,
                most: 16_384,
                needed: Some(20_000),
            })
        ),
        "{error:?}"
    );
}

#[test]
fn a_png_and_a_tiff_that_are_too_large_to_decode_whole_are_reduced() {
    // Few pixels, of 8 bytes each, keep the test fast.
    let [width, height] = [13_000, 1_000];
    let bytes = u64::from(width * height) * 8;
    assert!(bytes > Limits::default().decoder_bytes);
    let [red, blue] = [[220 * 257, 0, 0, u16::MAX], [0, 0, 220 * 257, u16::MAX]];
    let image: ImageBuffer<Rgba<u16>, _> = ImageBuffer::from_fn(width, height, |_, y| {
        Rgba(if y < height / 2 { red } else { blue })
    });

    let mut tiff = std::io::Cursor::new(Vec::new());
    tiff::encoder::TiffEncoder::new(&mut tiff)
        .unwrap()
        .with_compression(tiff::encoder::Compression::Lzw)
        .write_image::<tiff::encoder::colortype::RGBA16>(width, height, &image)
        .unwrap();
    let tiff = tiff.into_inner();
    // A TIFF is never in memory with more than 8 bits, so only a smaller limit is too small for it.
    let mut limits = Limits::default();
    limits.decoder_bytes /= 2;
    let picture = decode_with(&tiff, &Request::within(2048), &limits).unwrap();
    assert_eq!(size(&picture), (2048, 158));
    assert_eq!(at(&picture, 0, 0), [220, 0, 0, 255]);
    assert_eq!(at(&picture, 2047, 157), [0, 0, 220, 255]);
    let full = decode(&tiff, &Request::full()).unwrap();
    assert_eq!(size(&full), (width, height));
    assert_eq!(at(&full, 12_999, 499), [220, 0, 0, 255]);
    assert_eq!(at(&full, 0, 500), [0, 0, 220, 255]);

    let exif = common::exif(6, 0);
    let png = common::png_with_exif(&DynamicImage::ImageRgba16(image), &exif);
    let picture = decode(&png, &Request::within(2048)).unwrap();
    assert_eq!(size(&picture), (158, 2048), "turned as its EXIF says");
    assert_eq!(at(&picture, 2, 1024), [0, 0, 220, 255]);
    assert_eq!(at(&picture, 154, 1024), [220, 0, 0, 255]);
}

#[test]
fn a_format_that_cannot_be_reduced_names_the_limit_and_the_need() {
    // A Farbfeld head: 8 bytes a pixel.
    let farbfeld = |width: u32, height: u32| {
        let size = [width.to_be_bytes(), height.to_be_bytes()].concat();
        [&b"farbfeld"[..], &size, &[0; 64]].concat()
    };
    for (bytes, limit, need) in [
        (farbfeld(4096, 4096), LimitKind::DecoderBytes, 134_217_728),
        (farbfeld(8192, 4096), LimitKind::Pixels, 33_554_432),
    ] {
        let error = decode(&bytes, &Request::within(2048)).err();
        let Some(Error::Limit {
            kind,
            needed: Some(needed),
            ..
        }) = error
        else {
            panic!("{error:?}");
        };
        assert_eq!((kind, needed), (limit, need));
        assert_eq!(info(&bytes).height, 4096);
    }
}

#[test]
fn a_caller_can_turn_all_limits_off() {
    for sample in common::samples() {
        let usual = decode(&sample.bytes, &Request::within(30)).unwrap();
        let free = decode_with(&sample.bytes, &Request::within(30), &Limits::none());
        assert!(free.unwrap() == usual, "{:?}", sample.format);
    }
    let photo = plain(20_000, 1500, ImageFormat::Jpeg);
    let error = decode(&photo, &Request::full()).err();
    assert!(matches!(error, Some(Error::Limit { .. })), "{error:?}");
    let picture = decode_with(&photo, &Request::full(), &Limits::none()).unwrap();
    assert_eq!(size(&picture), (20_000, 1500));
}

#[test]
fn a_narrow_picture_of_any_length_is_shown() {
    let wide = plain(20_000, 1, ImageFormat::Png);
    let picture = decode(&wide, &Request::within(2048)).unwrap();
    assert_eq!(size(&picture), (2048, 1));
}

#[test]
fn a_file_over_the_limit_is_refused_before_it_is_read() {
    let mut bytes = plain(1, 1, ImageFormat::Png);
    bytes.resize(Limits::default().input_bytes as usize + 1, 0);
    let error = common::open(&bytes).err();
    assert!(
        matches!(
            error,
            Some(Error::Limit {
                kind: LimitKind::InputBytes,
                most: 67_108_864,
                needed: Some(67_108_865),
            })
        ),
        "{error:?}"
    );
    bytes.pop();
    assert!(decode(&bytes, &Request::full()).is_ok());
}

#[test]
fn damaged_content_is_not_the_same_as_no_picture() {
    let error = common::open(b"ordinary text\n").err();
    assert!(matches!(error, Some(Error::UnknownFormat)));
    let error = decode(b"\x89PNG\r\n\x1a\ninvalid", &Request::full()).err();
    assert!(matches!(error, Some(Error::EndMissing)), "{error:?}");
    let mut png = plain(9, 9, ImageFormat::Png);
    png[20] ^= 1;
    let error = decode(&png, &Request::full()).err();
    assert!(matches!(error, Some(Error::Damaged { .. })), "{error:?}");
}

#[test]
fn a_small_file_with_900_megapixels_is_refused_at_once() {
    let bytes = black_png(30_000);
    // Deflate makes at most 1032 bytes out of one, so no complete file is smaller.
    assert!(bytes.len() < 115_000, "{}", bytes.len());
    // One with a few KB has the same head.
    for bytes in [&bytes[..], &bytes[..4000]] {
        assert_eq!((info(bytes).width, info(bytes).height), (30_000, 30_000));
        let mut limits = Limits::default();
        limits.pixels = 100_000_000;
        let started = std::time::Instant::now();
        let error = decode_with(bytes, &Request::full(), &limits).err();
        assert!(started.elapsed().as_millis() < 500);
        assert!(
            matches!(
                error,
                Some(Error::Limit {
                    kind: LimitKind::Pixels,
                    most: 100_000_000,
                    needed: Some(900_000_000),
                })
            ),
            "{error:?}"
        );
    }
}

#[test]
fn a_picture_at_its_own_size_is_never_made_larger() {
    let bytes = encode(&picture(30, 20), ImageFormat::Png);
    let picture = decode(&bytes, &Request::within(2048)).unwrap();
    assert_eq!(size(&picture), (30, 20));
}

/// Two ways lead to a small result, and the caller does not see which one it was.
#[test]
fn both_ways_to_a_small_result_have_one_rule_for_sizes_and_deep_colors() {
    let mut few = Limits::default();
    few.pixels = 91 * 60 - 1;
    let flat = |width, height, value: u16| {
        let image = ImageBuffer::from_pixel(width, height, image::Luma([value]));
        DynamicImage::ImageLuma16(image)
    };
    for (width, height, side) in [(91, 60, 10), (60, 91, 10), (91, 61, 33), (91, 60, 45)] {
        for value in [0, 127, 129, 385, 0x7fff, 0xfe80, 0xffff] {
            let image = flat(width, height, value);
            let eight = (f64::from(value) / 257.0).round() as u8;
            for format in [ImageFormat::Png, ImageFormat::Tiff] {
                let bytes = encode(&image, format);
                for limits in [Limits::default(), few] {
                    let request = Request::within(side);
                    let picture = decode_with(&bytes, &request, &limits).unwrap();
                    let longest = f64::from(width.max(height));
                    let nearest = |length: u32| {
                        (f64::from(length) * f64::from(side) / longest).round() as u32
                    };
                    assert_eq!(size(&picture), (nearest(width), nearest(height)));
                    assert_eq!(at(&picture, 0, 0), [eight, eight, eight, 255], "{value}");
                }
            }
        }
    }
}

#[test]
fn a_file_with_very_long_rows_or_lists_is_refused() {
    let long = common::long_png(6_000_000, 40);
    let error = decode(&long, &Request::within(2048)).err();
    let Some(Error::Limit {
        kind: LimitKind::DecoderBytes,
        needed: Some(needed),
        ..
    }) = error
    else {
        panic!("{error:?}");
    };
    // Seven rows as they are in the file, and one more.
    assert_eq!(needed, 7 * (6_000_000 * 3 + 1) + 6_000_000 * 3);

    // A list needs much more memory than it has bytes in the file.
    let strips = common::tiff_with_strips(2_000_000);
    let stop = uturis_base::Stop::new();
    let mut file = common::open(&strips).unwrap();
    for error in [
        file.info(0, &stop).err(),
        file.decode(&Request::within(8), &stop).err(),
    ] {
        assert!(
            matches!(
                error,
                Some(Error::Limit {
                    kind: LimitKind::DecoderBytes,
                    needed: Some(128_000_000),
                    ..
                })
            ),
            "{error:?}"
        );
    }
    let fewer = common::tiff_with_strips(100_000);
    assert_eq!(info(&fewer).height, 100_000);
}

#[test]
fn all_three_formats_give_the_same_reduced_picture() {
    let large = Large {
        width: 7000,
        height: 4000,
    };
    let request = Request::within(700);
    for bytes in [large.jpeg(), large.png(), large.tiff()] {
        let picture = decode(&bytes, &request).unwrap();
        assert_eq!(size(&picture), (700, 400));
        for (x, y) in [(5, 5), (340, 200), (360, 200), (695, 395)] {
            let wanted = if x < 350 {
                [223, 83, 30]
            } else {
                [30, 83, 223]
            };
            let found = at(&picture, x, y);
            let is_near = (0..3).all(|index| found[index].abs_diff(wanted[index]) < 25);
            assert!(is_near, "{:?} at {x} {y}: {found:?}", info(&bytes).format);
        }
    }
}
