//! What the crate says about each format, and the pixels it gives.

mod common;

use common::{SMALL, Sample, at, decode, encode, info, is_near, open, picture, pixel, rgba, size};
use image::{DynamicImage, ImageFormat};
use uturis_base::{Error, Limits, NotShown, Stop};
use uturis_picture::{
    Channels, Direction, Format, PictureFile, Pixels, Profile, Request, Resolution,
};

#[test]
fn every_format_gives_its_size_and_its_pixels() {
    for Sample {
        format,
        bytes,
        tolerance,
    } in common::samples()
    {
        let stop = Stop::new();
        let limits = Limits::default();
        let mut file = PictureFile::from_bytes(&bytes, Some(Format::Tga), &limits, &stop).unwrap();
        assert_eq!((file.format(), file.frames()), (format, 1));
        let info = file.info(0, &stop).unwrap();
        assert_eq!((info.format, info.frames), (format, 1));
        assert_eq!(info.channels, Channels::Rgb, "{format:?}");
        let picture = file.decode(&Request::full(), &stop).unwrap();
        assert_eq!((info.width, info.height), size(&picture), "{format:?}");
        if format == Format::Dds {
            assert_eq!(size(&picture), (64, 44));
            assert!(
                rgba(&picture)
                    .iter()
                    .all(|&pixel| pixel == [255, 0, 0, 255])
            );
            continue;
        }
        assert_eq!(size(&picture), SMALL, "{format:?}");
        for y in 0..SMALL.1 {
            for x in 0..SMALL.0 {
                let (found, wanted) = (at(&picture, x, y), pixel(x, y));
                assert!(
                    is_near(found, wanted, tolerance),
                    "{format:?} at {x} {y}: {found:?} and not {wanted:?}"
                );
            }
        }
        let bits = match format {
            Format::Farbfeld => 16,
            Format::Exr | Format::Hdr => 32,
            _ => 8,
        };
        assert_eq!(info.bits, bits, "{format:?}");
        let note = (bits > 8).then_some(NotShown::Depth { bits });
        assert_eq!(picture.not_shown, Vec::from_iter(note), "{format:?}");

        let small = file.decode(&Request::within(20), &stop).unwrap();
        assert_eq!(size(&small), (20, 14), "{format:?}");
        let same = file.decode(&Request::within(SMALL.0), &stop).unwrap();
        assert!(same == picture, "{format:?}");
        let smallest = file.decode(&Request::within(0), &stop).unwrap();
        assert_eq!(size(&smallest), (1, 1), "{format:?}");
    }
}

#[test]
fn dxt1_dds_uses_the_built_in_decoder() {
    // A 4 × 4 red swatch encoded as DXT1 without mipmaps by ImageMagick.
    let mut dds =
        b"DDS \x7c\0\0\0\x07\x10\x08\0\x04\0\0\0\x04\0\0\0\x08\0\0\0\0\0\0\0\x01\0\0\0".to_vec();
    dds.extend(b"IMAGEMAGICK\0");
    dds.resize(76, 0);
    dds.extend(b" \0\0\0\x04\0\0\0DXT1");
    dds.resize(108, 0);
    dds.extend(b"\0\x10\0\0");
    dds.resize(128, 0);
    dds.extend([0, 0xf8, 0, 0xf8, 0, 0, 0, 0]);
    for (request, side) in [(Request::within(2048), 4), (Request::within(2), 2)] {
        let picture = decode(&dds, &request).unwrap();
        assert_eq!(size(&picture), (side, side));
        assert_eq!(
            rgba(&picture),
            vec![[255, 0, 0, 255]; (side * side) as usize]
        );
    }
}

#[test]
fn good_files_of_a_kind_that_nobody_reads_here_are_not_called_damaged() {
    // Sides that are no multiple of 4.
    let mut dds = common::dds();
    dds[12] = 43;
    dds[16] = 61;
    // A fax of white rows. Each one has one bit, and the end has twelve bits twice.
    let fax = |rows: u32| {
        let mut data = vec![0xff; rows as usize / 8];
        data.extend([0, 0x10, 0x01]);
        common::fax_tiff(8, rows, data)
    };
    assert!(decode(&fax(60_000), &Request::within(8)).is_ok());
    for (name, bytes) in [("DDS", dds), ("fax", fax(70_000))] {
        let error = decode(&bytes, &Request::within(8)).err();
        assert!(
            matches!(error, Some(Error::NotSupported { .. })),
            "{name}: {error:?}"
        );
    }
}

#[test]
fn the_content_decides_the_format_and_only_tga_needs_a_hint() {
    for sample in common::samples() {
        let head = &sample.bytes[..sample.bytes.len().min(Format::HEAD)];
        let is_tga = sample.format == Format::Tga;
        let found = Format::detect(head, None);
        assert_eq!(found, (!is_tga).then_some(sample.format));
        for hint in [Format::Tga, Format::Png, Format::Bmp] {
            let found = Format::detect(head, Some(hint));
            let wanted = (!is_tga || hint == Format::Tga).then_some(sample.format);
            assert_eq!(found, wanted, "{:?} with {hint:?}", sample.format);
        }
    }
    for bytes in [&b""[..], b"\xff", b"ordinary text\n"] {
        assert!(matches!(open(bytes), Err(Error::UnknownFormat)));
    }
    // Known, and not read. The first name can be a general one.
    for (names, format) in [
        (&b"avif\0\0\0\0avifmif1miafMA1B"[..], Some(Format::Avif)),
        (b"mif1\0\0\0\0mif1avif", Some(Format::Avif)),
        (b"heic\0\0\0\0mif1heic", Some(Format::Heic)),
        (b"mif1\0\0\0\0mif1heicmiaf", Some(Format::Heic)),
        (b"msf1\0\0\0\0msf1hevc", Some(Format::Heic)),
        // A video
        (b"isom\0\0\x02\0isomiso2avc1mp41", None),
    ] {
        let length = (names.len() as u32 + 8).to_be_bytes();
        // What comes after the list does not count.
        let file = [&length[..], b"ftyp", names, b"heicavif"].concat();
        assert_eq!(Format::detect(&file, None), format, "{names:?}");
        match open(&file) {
            Ok(_) if cfg!(feature = "heic") && format == Some(Format::Heic) => {}
            Err(Error::NotSupported { .. }) if format.is_some() => {}
            Err(Error::UnknownFormat) if format.is_none() => {}
            other => panic!("{names:?}: {other:?}"),
        }
    }
    for sample in common::samples() {
        assert!(sample.format.is_supported());
    }
    assert_eq!(Format::Heic.is_supported(), cfg!(feature = "heic"));
    assert!(!Format::Avif.is_supported());
    assert_eq!(Format::from_extension("HEIC"), Some(Format::Heic));
    assert_eq!(Format::from_extension("heif"), Some(Format::Heic));
    assert_eq!(Format::from_extension("avif"), Some(Format::Avif));
    assert_eq!(Format::from_extension("TGA"), Some(Format::Tga));
    assert_eq!(Format::from_extension("jpeg"), Some(Format::Jpeg));
    assert_eq!(Format::from_extension("dds"), Some(Format::Dds));
    for other in ["jxl", "txt", ""] {
        assert_eq!(Format::from_extension(other), None);
    }
}

#[test]
fn a_file_of_text_with_the_hint_for_tga_is_an_error_and_no_panic() {
    let text = b"The quick brown fox jumps over the lazy dog, again and again.\n".repeat(40);
    let result = decode(&text, &Request::full());
    assert!(result.is_err(), "{result:?}");
}

#[test]
fn transparent_colors_are_not_multiplied() {
    let image = image::RgbaImage::from_fn(9, 5, |x, _| image::Rgba([200, 100, 50, x as u8 * 30]));
    let image = DynamicImage::from(image);
    for format in [
        ImageFormat::Png,
        ImageFormat::WebP,
        ImageFormat::Tiff,
        ImageFormat::Qoi,
        ImageFormat::Tga,
    ] {
        let picture = decode(&encode(&image, format), &Request::full()).unwrap();
        let first_row = &rgba(&picture)[..9];
        for (x, found) in first_row.iter().enumerate() {
            assert_eq!(*found, [200, 100, 50, x as u8 * 30], "{format:?}");
        }
    }
}

/// From a place in the upright picture to the one in the stored picture.
type Place = fn(u32, u32) -> (u32, u32);

#[test]
fn a_result_has_the_channels_of_the_file() {
    let rgba = picture(90, 40);
    let gray_alpha = DynamicImage::from(rgba.to_luma_alpha8());
    let kinds = [
        (DynamicImage::from(rgba.to_luma8()), 1),
        (DynamicImage::from(rgba.to_luma16()), 1),
        (DynamicImage::from(rgba.to_rgb8()), 3),
        (DynamicImage::from(rgba.to_rgb16()), 3),
        (DynamicImage::from(rgba.to_rgba16()), 4),
        (gray_alpha, 4),
        (rgba, 4),
    ];
    // With these limits a picture is decoded whole, or in parts.
    let mut few = Limits::default();
    few.pixels = 90 * 40 - 1;
    for (image, channels) in kinds {
        for format in [ImageFormat::Png, ImageFormat::Tiff] {
            if format == ImageFormat::Tiff && matches!(image, DynamicImage::ImageLumaA8(_)) {
                continue;
            }
            let bytes = match format {
                ImageFormat::Png => common::png_with_exif(&image, &common::exif(6, 0)),
                _ => encode(&image, format),
            };
            for limits in [Limits::default(), few] {
                let picture = common::decode_with(&bytes, &Request::within(60), &limits).unwrap();
                let what = format!("{format:?} {:?} {limits:?}", image.color());
                assert_eq!(picture.pixels.channels(), channels, "{what}");
                let count = (picture.width * picture.height) as usize;
                assert_eq!(picture.pixels.as_bytes().len(), count * channels, "{what}");
                assert_eq!(picture.pixels.into_rgba().len(), count * 4, "{what}");
            }
        }
    }
    let gray = encode(
        &DynamicImage::from(picture(9, 9).to_luma8()),
        ImageFormat::Jpeg,
    );
    let picture = decode(&gray, &Request::full()).unwrap();
    assert!(matches!(picture.pixels, Pixels::Gray(_)));
    assert_eq!(format!("{:?}", picture.pixels), "Gray(81 bytes)");
    let scan = common::black_and_white_tiff(90, 130);
    assert_eq!(info(&scan).bits, 1);
    for limits in [Limits::default(), few] {
        let picture = common::decode_with(&scan, &Request::within(70), &limits).unwrap();
        assert!(matches!(picture.pixels, Pixels::Gray(_)), "{picture:?}");
    }
    let picture = decode(&scan, &Request::full()).unwrap();
    let wanted: Vec<u8> = (0..90 * 130)
        .map(|place| {
            if common::scan(place % 90, place / 90) > 128 {
                255
            } else {
                0
            }
        })
        .collect();
    assert_eq!(picture.pixels, Pixels::Gray(wanted));
}

/// Made by `cjpeg -lossless 1` out of 9 × 6 invented pixels.
const LOSSLESS_JPEG: &str = "\
    ffd8ffee000e41646f626500640000000000ffc30011080006000903521100471100421100ffc4001800\
    010101010100000000000000000000000005060807ffda000c03520047004200010000e7fe7ff27b85c2\
    e170b85c2e1706c970b85c2e170b85c2e0d92e170b85c2e170b85c1b25c2e170b85c2e170b8364b85c2e\
    170b85c2e1706c970b85c2e170b85c2e1fffd9";

/// Made by ImageMagick: 8 × 8 pixels with 55 of each color and 35 of black. It has the mark of Adobe,
/// and stores 255 less the color as YCbCr, which is 55, 128 and 128, and 220 for black.
const CMYK_JPEG: &str = "\
    ffd8ffee000e41646f626500640000000002ffdb00430001010101010101010101010101010101010101\
    010101010101010101010101010101010101010101010101010101010101010101010101010101010101\
    010101ffdb00430101010101010101010101010101010101010101010101010101010101010101010101\
    010101010101010101010101010101010101010101010101010101010101ffc000140800080008040111\
    00021101031101041100ffc4001400010000000000000000000000000000000affc40014100100000000\
    000000000000000000000000ffc40014010100000000000000000000000000000000ffc4001411010000\
    0000000000000000000000000000ffda000e040100021103110400003f0036e05c0fffd9";

fn bytes_of(hex: &str) -> Vec<u8> {
    let digits: Vec<u8> = hex.bytes().filter(u8::is_ascii_hexdigit).collect();
    let pairs = digits
        .chunks(2)
        .map(|pair| std::str::from_utf8(pair).unwrap());
    pairs
        .map(|pair| u8::from_str_radix(pair, 16).unwrap())
        .collect()
}

#[test]
fn the_mark_of_adobe_says_what_the_values_of_a_cmyk_jpeg_mean() {
    let bytes = bytes_of(CMYK_JPEG);
    let mark = bytes.windows(5).position(|part| part == b"Adobe").unwrap();
    // The values are CMYK as they are.
    let mut plain = bytes.clone();
    assert_eq!(std::mem::replace(&mut plain[mark + 11], 0), 2);
    let mut unmarked = bytes.clone();
    unmarked.drain(mark - 4..mark + 12);
    for (bytes, transform, color) in [
        // 200 and 220 out of 255 are the light that is left.
        (bytes, Some(2), [173, 173, 173]),
        // The light is 55, 128, 128 and 220.
        (plain, Some(0), [47, 110, 110]),
        // The ink is 55, 128, 128 and 220.
        (unmarked, None, [27, 17, 17]),
    ] {
        let info = info(&bytes);
        assert_eq!(info.channels, Channels::Cmyk);
        assert_eq!(info.jpeg.unwrap().adobe_transform, transform);
        for request in [Request::full(), Request::within(3)] {
            let picture = decode(&bytes, &request).unwrap();
            assert!(matches!(picture.pixels, Pixels::Rgb(_)));
            for found in rgba(&picture) {
                let wanted = [color[0], color[1], color[2], 255];
                assert!(is_near(found, wanted, 3), "{transform:?}: {found:?}");
            }
        }
    }
}

#[test]
fn the_head_of_a_jpeg_says_what_a_pdf_has_to_know() {
    let jpeg = |bytes: &[u8]| {
        let info = info(bytes);
        let jpeg = info.jpeg.unwrap();
        (jpeg.components, jpeg.is_lossless, jpeg.adobe_transform)
    };
    let rgb = encode(
        &DynamicImage::from(picture(20, 9).to_rgb8()),
        ImageFormat::Jpeg,
    );
    let gray = encode(
        &DynamicImage::from(picture(20, 9).to_luma8()),
        ImageFormat::Jpeg,
    );
    assert_eq!(jpeg(&rgb), (3, false, None));
    assert_eq!(jpeg(&gray), (1, false, None));
    let marked = common::with_segment(rgb, 0xee, b"Adobe\0\x64\0\0\0\0\x01");
    assert_eq!(jpeg(&marked), (3, false, Some(1)));
    // Another program can use the same marker for something else.
    let other = common::with_segment(gray, 0xee, b"Ducky\0\x01\0\x04\0\0\0\x32");
    assert_eq!(jpeg(&other), (1, false, None));

    let bytes = bytes_of(LOSSLESS_JPEG);
    assert_eq!(jpeg(&bytes), (3, true, Some(0)));
    let picture = decode(&bytes, &Request::full()).unwrap();
    for (x, y) in [(0, 0), (8, 0), (3, 5), (8, 5)] {
        assert_eq!(at(&picture, x, y), [x as u8 * 28, y as u8 * 50, 40, 255]);
    }

    // A head with 2 and with 4 components. The pixels do not matter here.
    for components in [2, 4_u8] {
        let mut bytes = vec![
            0xff,
            0xd8,
            0xff,
            0xc0,
            0,
            8 + components * 3,
            8,
            0,
            7,
            0,
            12,
        ];
        bytes.push(components);
        bytes.extend((1..=components).flat_map(|number| [number, 0x11, 0]));
        bytes.extend([0xff, 0xda, 0, 6 + components * 2, components]);
        bytes.extend((1..=components).flat_map(|number| [number, 0]));
        bytes.extend([0, 63, 0, 0xff, 0xd9]);
        assert_eq!(jpeg(&bytes), (components, false, None));
        let channels = if components == 2 {
            Channels::Gray
        } else {
            Channels::Cmyk
        };
        assert_eq!(info(&bytes).channels, channels);
    }
    let png = encode(&common::picture(1, 1), ImageFormat::Png);
    assert_eq!(info(&png).jpeg, None);
}

#[test]
fn the_direction_turns_the_picture_upright() {
    let (width, height) = (32, 16);
    let places: [Place; 8] = [
        |x, y| (x, y),
        |x, y| (31 - x, y),
        |x, y| (31 - x, 15 - y),
        |x, y| (x, 15 - y),
        |x, y| (y, x),
        |x, y| (y, 31 - x),
        |x, y| (15 - y, 31 - x),
        |x, y| (15 - y, x),
    ];
    let upright = |x: u32, y: u32| [(x * 8) as u8, (y * 16) as u8, 60, 255];
    for (number, place) in (1_u16..).zip(places) {
        let direction = Direction::from_exif(number).unwrap();
        assert_eq!(direction.exif(), number);
        let stored = if direction.swaps_sides() {
            (height, width)
        } else {
            (width, height)
        };
        let mut image = image::RgbaImage::new(stored.0, stored.1);
        for y in 0..height {
            for x in 0..width {
                let (column, row) = place(x, y);
                image.put_pixel(column, row, image::Rgba(upright(x, y)));
            }
        }
        let image = DynamicImage::from(image);
        let exif = common::exif(number, 0);
        let files = [
            (common::jpeg_with_exif(&image, &exif), 45),
            (common::png_with_exif(&image, &exif), 0),
            (common::webp_with_exif(&image, &exif), 0),
            (common::tiff(&image, 7, Some(number)), 0),
        ];
        for (bytes, tolerance) in files {
            let info = info(&bytes);
            assert_eq!(info.direction, direction, "{info:?}");
            assert_eq!((info.width, info.height), stored, "{info:?}");
            assert_eq!(info.upright_size(), (width, height), "{info:?}");
            let picture = decode(&bytes, &Request::full()).unwrap();
            assert_eq!(size(&picture), (width, height));
            for y in 0..height {
                for x in 0..width {
                    let (found, wanted) = (at(&picture, x, y), upright(x, y));
                    assert!(
                        is_near(found, wanted, tolerance),
                        "{:?} {number} at {x} {y}: {found:?} and not {wanted:?}",
                        info.format
                    );
                }
            }
            let small = decode(&bytes, &Request::within(16)).unwrap();
            assert_eq!(size(&small), (16, 8));
            // The small picture is upright too: red grows to the right, and green downwards.
            assert!(at(&small, 1, 1)[0] < 60 && at(&small, 14, 1)[0] > 180);
            assert!(at(&small, 1, 0)[1] < 60 && at(&small, 1, 7)[1] > 180);
        }
    }
    assert_eq!(Direction::from_exif(0), None);
    assert_eq!(Direction::from_exif(9), None);
}

#[test]
fn the_head_names_the_resolution() {
    let image = picture(40, 20);
    let near = |found: Option<Resolution>, x: f32, y: f32| {
        let found = found.expect("a resolution");
        assert!(
            (found.x - x).abs() < 0.1 && (found.y - y).abs() < 0.1,
            "{found:?}"
        );
    };
    // The encoder writes a JFIF segment with a ratio and no unit.
    let plain = encode(&DynamicImage::from(image.to_rgb8()), ImageFormat::Jpeg);
    assert_eq!(info(&plain).resolution, None);
    let without_jfif = [&plain[..2], &plain[20..]].concat();
    for (unit, x, y) in [(1, 300.0, 150.0), (2, 762.0, 381.0)] {
        let jfif = [b"JFIF\0\x01\x02", &[unit, 1, 44, 0, 150, 0, 0][..]].concat();
        near(
            info(&common::with_segment(without_jfif.clone(), 0xe0, &jfif)).resolution,
            x,
            y,
        );
    }
    let exif = common::exif(6, 240);
    near(
        info(&common::jpeg_with_exif(&image, &exif)).resolution,
        240.0,
        240.0,
    );
    near(
        info(&common::png_with_exif(&image, &exif)).resolution,
        240.0,
        240.0,
    );
    near(
        info(&common::webp_with_exif(&image, &exif)).resolution,
        240.0,
        240.0,
    );

    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, 1, 1);
    encoder.set_pixel_dims(Some(png::PixelDimensions {
        xppu: 11811,
        yppu: 3937,
        unit: png::Unit::Meter,
    }));
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&[0]).unwrap();
    writer.finish().unwrap();
    near(info(&png).resolution, 300.0, 100.0);

    let mut bmp = encode(&DynamicImage::from(image.to_rgb8()), ImageFormat::Bmp);
    bmp[38..42].copy_from_slice(&11811_i32.to_le_bytes());
    bmp[42..46].copy_from_slice(&3937_i32.to_le_bytes());
    near(info(&bmp).resolution, 300.0, 100.0);
    bmp[38..42].copy_from_slice(&(-1_i32).to_le_bytes());
    assert_eq!(info(&bmp).resolution, None);

    let tiff = |unit: tiff::tags::ResolutionUnit| {
        let mut bytes = std::io::Cursor::new(Vec::new());
        let mut encoder = tiff::encoder::TiffEncoder::new(&mut bytes).unwrap();
        let mut image = encoder
            .new_image::<tiff::encoder::colortype::Gray8>(2, 1)
            .unwrap();
        image.resolution_unit(unit);
        image.x_resolution(tiff::encoder::Rational { n: 204, d: 1 });
        image.y_resolution(tiff::encoder::Rational { n: 196, d: 2 });
        image.write_data(&[0, 255]).unwrap();
        bytes.into_inner()
    };
    near(
        info(&tiff(tiff::tags::ResolutionUnit::Inch)).resolution,
        204.0,
        98.0,
    );
    let metric = info(&tiff(tiff::tags::ResolutionUnit::Centimeter));
    near(metric.resolution, 518.16, 248.92);
    assert_eq!(metric.upright_resolution(), metric.resolution);
    assert_eq!(
        info(&tiff(tiff::tags::ResolutionUnit::None)).resolution,
        None
    );

    // A turned picture has the numbers of its stored pixels.
    let jfif = b"JFIF\0\x01\x02\x01\x01\x2c\0\x96\0\0";
    let turned = common::with_segment(
        without_jfif.clone(),
        0xe1,
        &[b"Exif\0\0", &exif[..]].concat(),
    );
    let turned = info(&common::with_segment(turned, 0xe0, jfif));
    near(turned.resolution, 300.0, 150.0);
    near(turned.upright_resolution(), 150.0, 300.0);

    // Some programs write 1 x 1 with a unit when they know no resolution.
    for unit in 0..=2 {
        let jfif = [b"JFIF\0\x01\x02", &[unit, 0, 1, 0, 1, 0, 0][..]].concat();
        let alone = common::with_segment(without_jfif.clone(), 0xe0, &jfif);
        assert_eq!(info(&alone).resolution, None, "{unit}");
        let both = [b"Exif\0\0", &exif[..]].concat();
        let both = common::with_segment(without_jfif.clone(), 0xe1, &both);
        let both = info(&common::with_segment(both, 0xe0, &jfif));
        near(both.resolution, 240.0, 240.0);
    }
}

#[test]
fn the_head_names_the_colors() {
    let image = picture(12, 7);
    let rgb = DynamicImage::from(image.to_rgb8());
    let icc = b"not a real profile, only its bytes".to_vec();

    // A profile of a JPEG can have several parts.
    let mut jpeg = encode(&rgb, ImageFormat::Jpeg);
    let (first, second) = icc.split_at(20);
    for (number, part) in [(2, second), (1, first)] {
        let content = [b"ICC_PROFILE\0", &[number, 2][..], part].concat();
        jpeg = common::with_segment(jpeg, 0xe2, &content);
    }
    let with_icc = |format| {
        let mut bytes = Vec::new();
        match format {
            Format::Png => {
                let mut encoder = image::codecs::png::PngEncoder::new(&mut bytes);
                image::ImageEncoder::set_icc_profile(&mut encoder, icc.clone()).unwrap();
                rgb.write_with_encoder(encoder).unwrap();
            }
            _ => {
                let mut encoder = image::codecs::webp::WebPEncoder::new_lossless(&mut bytes);
                image::ImageEncoder::set_icc_profile(&mut encoder, icc.clone()).unwrap();
                rgb.write_with_encoder(encoder).unwrap();
            }
        }
        bytes
    };
    let mut tiff = std::io::Cursor::new(Vec::new());
    let mut encoder = tiff::encoder::TiffEncoder::new(&mut tiff).unwrap();
    let mut page = encoder
        .new_image::<tiff::encoder::colortype::CMYK8>(1, 1)
        .unwrap();
    let tag = tiff::tags::Tag::IccProfile;
    page.encoder().write_tag(tag, &icc[..]).unwrap();
    page.write_data(&[0, 0, 0, 0]).unwrap();
    let tiff = tiff.into_inner();
    for bytes in [
        &jpeg,
        &with_icc(Format::Png),
        &with_icc(Format::WebP),
        &tiff,
    ] {
        let info = info(bytes);
        assert_eq!(info.profile, Some(Profile::Icc(icc.clone())), "{info:?}");
        let is_tiff = info.format == Format::Tiff;
        let channels = if is_tiff {
            Channels::Cmyk
        } else {
            Channels::Rgb
        };
        assert_eq!(info.channels, channels, "{info:?}");
    }

    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, 1, 1);
    encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&[0]).unwrap();
    writer.finish().unwrap();
    let found = info(&png);
    assert_eq!(found.profile, Some(Profile::Srgb));
    assert_eq!(found.channels, Channels::Gray);
    // The same file with the colors of a screen for HDR.
    let at = png.windows(4).position(|name| name == b"IDAT").unwrap() - 4;
    let mut chunk = b"cICP\x09\x10\0\x01".to_vec();
    chunk.extend(crc(&chunk).to_be_bytes());
    png.splice(at..at, [0, 0, 0, 4].into_iter().chain(chunk));
    let coded = Profile::Coded {
        primaries: 9,
        transfer: 16,
    };
    assert_eq!(info(&png).profile, Some(coded));

    for sample in common::samples() {
        if matches!(sample.format, Format::Exr | Format::Hdr) {
            assert_eq!(info(&sample.bytes).profile, Some(Profile::LinearSrgb));
        }
    }
    let debug = format!("{:?}", Profile::Icc(vec![0; 500]));
    assert_eq!(debug, "Icc(500 bytes)");
}

/// The checksum of a PNG chunk.
fn crc(bytes: &[u8]) -> u32 {
    let mut crc = flate2::Crc::new();
    crc.update(bytes);
    crc.sum()
}

/// The average of one color is that color.
#[test]
fn a_smaller_picture_keeps_its_colors_in_each_kind_of_number() {
    let flat = image::Rgba32FImage::from_pixel(90, 60, image::Rgba([0.2, 0.4, 0.6, 1.0]));
    let flat = DynamicImage::from(flat);
    let files = [
        (ImageFormat::OpenExr, flat.clone()),
        (ImageFormat::Hdr, DynamicImage::from(flat.to_rgb32f())),
        (ImageFormat::Farbfeld, DynamicImage::from(flat.to_rgba16())),
        (ImageFormat::Png, DynamicImage::from(flat.to_rgb16())),
        (ImageFormat::Bmp, DynamicImage::from(flat.to_rgb8())),
    ];
    for (format, image) in files {
        for side in [90, 40, 7] {
            let picture = decode(&encode(&image, format), &Request::within(side)).unwrap();
            for found in rgba(&picture) {
                assert!(
                    is_near(found, [51, 102, 153, 255], 2),
                    "{format:?} {side}: {found:?}"
                );
            }
        }
    }
}

#[test]
fn more_than_eight_bits_are_cut_and_the_result_says_so() {
    let image = image::ImageBuffer::from_fn(300, 1, |x, _| image::Luma([x as u16 * 218]));
    let image = DynamicImage::ImageLuma16(image);
    for format in [ImageFormat::Png, ImageFormat::Tiff, ImageFormat::Pnm] {
        let bytes = encode(&image, format);
        assert_eq!(info(&bytes).bits, 16);
        assert_eq!(info(&bytes).channels, Channels::Gray);
        let picture = decode(&bytes, &Request::full()).unwrap();
        assert_eq!(picture.not_shown, [NotShown::Depth { bits: 16 }]);
        for x in 0..300 {
            let value = (f64::from(x * 218) / 257.0).round() as u8;
            assert_eq!(at(&picture, x, 0), [value, value, value, 255]);
        }
    }
}

#[test]
fn a_kind_of_tiff_that_nobody_reads_here_has_a_head_and_no_picture() {
    let image = picture(12, 7);
    let tiff = common::tiff(&image, 7, None);
    // The number for the kind of the colors, and the one for the compression.
    let changed = |tag: u16, value: u16| {
        let entry = [&tag.to_le_bytes()[..], &[4, 0, 1, 0, 0, 0]].concat();
        let at = tiff.windows(8).position(|part| part == entry).unwrap() + 8;
        let mut tiff = tiff.clone();
        tiff[at..at + 2].copy_from_slice(&value.to_le_bytes());
        tiff
    };
    for (bytes, channels) in [
        (changed(262, 8), Channels::Other),
        (changed(259, 34661), Channels::Rgb),
    ] {
        assert_eq!(info(&bytes).channels, channels);
        assert_eq!((info(&bytes).width, info(&bytes).height), (12, 7));
        let error = decode(&bytes, &Request::full()).err();
        assert!(
            matches!(error, Some(Error::NotSupported { .. })),
            "{error:?}"
        );
    }
}

#[test]
fn a_big_tiff_is_a_tiff() {
    let mut bytes = std::io::Cursor::new(Vec::new());
    let mut encoder = tiff::encoder::TiffEncoder::new_big(&mut bytes).unwrap();
    for gray in [10, 20, 30] {
        encoder
            .write_image::<tiff::encoder::colortype::Gray8>(3, 2, &[gray; 6])
            .unwrap();
    }
    let bytes = bytes.into_inner();
    assert_eq!(&bytes[..4], b"II+\0");
    let mut file = open(&bytes).unwrap();
    assert_eq!((file.format(), file.frames()), (Format::Tiff, 3));
    for (frame, gray) in [(2, 30), (0, 10), (1, 20)] {
        let request = Request::full().of_frame(frame);
        let picture = file.decode(&request, &Stop::new()).unwrap();
        assert_eq!(at(&picture, 2, 1), [gray, gray, gray, 255]);
    }
}

#[cfg(not(feature = "svg"))]
#[test]
fn a_program_without_drawings_still_knows_an_svg() {
    use uturis_picture::{Drawing, Fonts};

    let open =
        |file: &[u8]| Drawing::open(file, |_| Fonts::new(), &Limits::default(), &Stop::new()).err();
    let svg = b"<svg xmlns='http://www.w3.org/2000/svg'></svg>";
    assert_eq!(Format::detect(svg, None), Some(Format::Svg));
    assert!(matches!(open(svg), Some(Error::NotSupported { .. })));
    assert!(matches!(open(b"<rss></rss>"), Some(Error::UnknownFormat)));
}
