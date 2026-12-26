//! Pictures inside of a page, also scans that are larger than a picture may be.

mod api {
    pub use uturis_pdf::*;
}
mod common;

use common::{
    deflated, draw, is_blank, page_with_image, page_with_operators, pdf_with_jpeg_scan, rgb, size,
    stream,
};
use uturis_base::NotShown;

#[test]
fn a_pdf_page_with_a_large_jpeg_scan_renders_visible_pixels() {
    for (width, height) in [(640_u32, 480_u32), (4608, 4096)] {
        let mut pixels = vec![255; (width * height) as usize];
        for row in pixels.chunks_exact_mut(width as usize) {
            row[..width as usize / 2].fill(32);
        }
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut jpeg)
            .encode(&pixels, width, height, image::ExtendedColorType::L8)
            .unwrap();
        let raster = draw(&pdf_with_jpeg_scan(width, height, &jpeg)).unwrap();
        assert_eq!(size(&raster), (200, 200));
        assert!(rgb(&raster)[100 * 200 + 50][0] < 64);
        assert!(rgb(&raster)[100 * 200 + 150][0] > 240);
    }
}

/// A page that is white because its picture is missing is not an empty page.
#[test]
fn a_picture_that_cannot_be_decoded_is_named() {
    let picture = draw(&pdf_with_jpeg_scan(4608, 4096, b"invalid jpeg")).unwrap();
    assert!(is_blank(&picture));
    assert_eq!(picture.not_shown, [NotShown::Images { count: 1 }]);

    // The page is interpreted twice, and each place counts once. The estimate reads masks for a
    // pattern itself if there are many of them.
    let mask = stream(
        "/Type /XObject /Subtype /Image /ImageMask true /Width 100 /Height 100 \
         /BitsPerComponent 1 /Filter /DCTDecode",
        b"invalid jpeg",
    );
    let pattern = stream(
        "/PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 9 9] /XStep 9 /YStep 9 \
         /Resources << >>",
        b"0 0 4 4 re f",
    );
    let masks = draw(&page_with_operators(
        &("/Pattern cs /P scn ".to_owned() + &"q 90 0 0 90 0 0 cm /I Do Q ".repeat(40)),
        "/XObject << /I 5 0 R >> /Pattern << /P 6 0 R >>",
        &[mask, pattern],
    ));
    assert_eq!(masks.unwrap().not_shown, [NotShown::Images { count: 40 }]);

    let empty = draw(&page_with_operators("", "", &[])).unwrap();
    assert!(is_blank(&empty));
    assert_eq!(empty.not_shown, []);
}

/// The data of a fax where the first 2432 pixels of each row are black.
fn fax(height: u32) -> Vec<u8> {
    // No white pixels, 2432 + 0 black ones, and the end of the row as in the row before it.
    let first = concat!("001", "00110101", "000000011101", "0000110111", "1");
    let bits = first.to_owned() + &"111".repeat(height as usize - 1);
    bits.as_bytes()
        .chunks(8)
        .map(|bits| {
            let bits = std::str::from_utf8(bits).unwrap();
            u8::from_str_radix(&format!("{bits:0<8}"), 2).unwrap()
        })
        .collect()
}

fn jbig2_page(width: u32, height: u32) -> Vec<u8> {
    let mut page = vec![0, 0, 0, 0, 48, 0, 1, 0, 0, 0, 19];
    for field in [width, height, 0, 0] {
        page.extend(field.to_be_bytes());
    }
    page.extend([0, 0, 0]);
    page
}

fn jbig2(width: u32, height: u32, fax: &[u8]) -> Vec<u8> {
    let mut jbig2 = jbig2_page(width, height);
    jbig2.extend([0, 0, 0, 1, 38, 0, 1]);
    jbig2.extend((fax.len() as u32 + 18).to_be_bytes());
    for field in [width, height, 0, 0] {
        jbig2.extend(field.to_be_bytes());
    }
    jbig2.extend([0, 1]);
    jbig2.extend(fax);
    jbig2
}

fn lzw(data: &[u8]) -> Vec<u8> {
    let (mut codes, mut size) = (vec![(256_u16, 9)], 9);
    let mut table = std::collections::HashMap::new();
    let mut prefix = None;
    for &byte in data {
        let Some(code) = prefix else {
            prefix = Some(u16::from(byte));
            continue;
        };
        if let Some(&longer) = table.get(&(code, byte)) {
            prefix = Some(longer);
            continue;
        }
        codes.push((code, size));
        let next = 258 + table.len() as u16;
        table.insert((code, byte), next);
        size = 16 - (next + 1).leading_zeros();
        if next == 4093 {
            codes.push((256, size));
            table.clear();
            size = 9;
        }
        prefix = Some(u16::from(byte));
    }
    codes.push((prefix.unwrap(), size));

    let (mut bytes, mut bits, mut count) = (Vec::new(), 0_u32, 0);
    for (code, size) in codes {
        bits = bits << size | u32::from(code);
        count += size;
        while count >= 8 {
            count -= 8;
            bytes.push((bits >> count) as u8);
        }
    }
    bytes.push((bits << (8 - count)) as u8);
    bytes
}

/// The rows of a scan where the first 2432 pixels of each row are zeros and the others are
/// ones, as they are and for the predictors of TIFF and PNG.
fn rows(width: u32, height: u32) -> [(String, Vec<u8>); 3] {
    let row: Vec<u8> = (0..width.div_ceil(8))
        .map(|byte| if byte < 2432 / 8 { 0 } else { 255 })
        .collect();
    let mut change = vec![0; row.len()];
    change[2432 / 8] = 0x80;
    // The first row as it is, and the others like the row before.
    let png = [&[0][..], &row].concat();
    let up = [&[2][..], &vec![0; row.len()]].concat();
    let up = up.repeat(height as usize - 1);

    let parameters = |predictor| {
        format!("/DecodeParms << /Predictor {predictor} /Columns {width} /BitsPerComponent 1 >>")
    };
    [
        (String::new(), row.repeat(height as usize)),
        (parameters(2), change.repeat(height as usize)),
        (parameters(15), [png, up].concat()),
    ]
}

/// The same scan in the three formats that programs use for a page.
fn scans(width: u32, height: u32) -> [(String, Vec<u8>); 3] {
    let fax = fax(height);
    let [(_, rows), ..] = rows(width, height);
    [
        ("/Filter /JBIG2Decode".into(), jbig2(width, height, &fax)),
        (
            format!("/Filter /CCITTFaxDecode /DecodeParms << /K -1 /Columns {width} >>"),
            fax,
        ),
        ("/Filter /FlateDecode".into(), deflated(&rows)),
    ]
}

/// Draws a scan and checks the color of its zeros on the left and its ones on the right.
fn check_scan(size: (u32, u32), entries: &str, data: &[u8], left: u8, right: u8) {
    let (width, height) = size;
    let entries = format!("/Width {width} /Height {height} /BitsPerComponent 1 {entries}");
    let raster = draw(&page_with_image(&entries, data, 1)).unwrap();
    assert_eq!(raster.not_shown, [], "{entries}");
    let edge = (2432 * 800 / width) as usize;
    for row in [0, 400, 799] {
        let row = &rgb(&raster)[row * 800..][..800];
        assert!(
            row[..edge - 1].iter().all(|pixel| pixel[0] == left)
                && row[edge + 2..].iter().all(|pixel| pixel[0] == right),
            "{entries}"
        );
    }
}

/// A little more than an image may have.
const LARGE: (u32, u32) = (4160, 4096);

#[test]
fn a_scan_with_600_dots_per_inch_is_drawn() {
    for (width, height) in [(4960, 7016), (5100, 6600), (7016, 9921)] {
        for (filter, data) in scans(width, height) {
            let entries = format!("/ColorSpace /DeviceGray {filter}");
            check_scan((width, height), &entries, &data, 0, 255);
        }
    }
}

#[test]
fn a_large_scan_keeps_its_colors() {
    for (filter, data) in scans(LARGE.0, LARGE.1) {
        for (color, zero, one) in [
            ("/ColorSpace /DeviceGray /Decode [1 0]", 255, 0),
            ("/ImageMask true", 0, 255),
            ("/ImageMask true /Decode [1 0]", 255, 0),
            ("/ColorSpace [/Indexed /DeviceGray 1 <40FF>]", 0x40, 255),
            (
                "/ColorSpace [/Indexed /DeviceGray 1 <40FF>] /Decode [1 0]",
                255,
                0x40,
            ),
        ] {
            check_scan(LARGE, &format!("{color} {filter}"), &data, zero, one);
        }
    }
}

#[test]
fn a_large_scan_can_have_any_filter() {
    for (parameters, rows) in rows(LARGE.0, LARGE.1) {
        let color = format!("/ColorSpace /DeviceGray {parameters}");
        let flate = format!("{color} /Filter /FlateDecode");
        check_scan(LARGE, &flate, &deflated(&rows), 0, 255);
        check_scan(
            LARGE,
            &format!("{color} /Filter /LZWDecode"),
            &lzw(&rows),
            0,
            255,
        );
        if parameters.is_empty() {
            check_scan(LARGE, &color, &rows, 0, 255);
        }
    }
}

#[test]
fn a_color_key_hides_the_same_pixels_of_a_large_scan() {
    let [.., (filter, data)] = scans(LARGE.0, LARGE.1);
    let entries = format!(
        "/Type /XObject /Subtype /Image /ColorSpace /DeviceGray /Width {} /Height {} \
         /BitsPerComponent 1 /Mask [1 1] {filter}",
        LARGE.0, LARGE.1
    );
    let raster = draw(&page_with_operators(
        "0.5 g 0 0 400 400 re f 400 0 0 400 0 0 cm /I Do",
        "/XObject << /I 5 0 R >>",
        &[stream(&entries, &data)],
    ))
    .unwrap();
    let row = &rgb(&raster)[400 * 800..][..800];
    assert_eq!((row[100][0], row[700][0]), (0, 128));
}

#[test]
fn a_picture_that_is_too_large_is_left_out() {
    let zeros = deflated(&vec![0; 4 << 20]);
    // The size in the data is larger than the one in the PDF.
    let (jbig2, wide_jbig2) = (jbig2_page(100_000, 100_000), jbig2_page(4000, 100));
    // A header for 4096 x 4096 pixels, in tiles of one pixel.
    let mut jpeg_2000 = vec![0xFF, 0x4F, 0xFF, 0x51, 0, 41, 0, 0];
    for field in [4096_u32, 4096, 0, 0, 1, 1, 0, 0] {
        jpeg_2000.extend(field.to_be_bytes());
    }
    jpeg_2000.extend([0, 1, 7, 1, 1]);
    jpeg_2000.extend([0xFF, 0x52, 0, 12, 0, 0, 0, 1, 0, 0, 4, 4, 0, 1]);
    jpeg_2000.extend([0xFF, 0x5C, 0, 4, 0x40, 0x40]);
    jpeg_2000.extend([0xFF, 0x90, 0, 10, 0, 0, 0, 0, 0, 0, 0, 1, 0xFF, 0x93]);
    for (entries, data) in [
        (
            "/Width 5000 /Height 5000 /BitsPerComponent 2 /Filter /FlateDecode",
            &zeros,
        ),
        (
            "/Width 16384 /Height 8193 /BitsPerComponent 1 /Filter /FlateDecode",
            &zeros,
        ),
        (
            "/Width 16384 /Height 8192 /BitsPerComponent 1 /Filter /FlateDecode",
            &vec![],
        ),
        (
            "/Width 4000000000 /Height 4000000000 /BitsPerComponent 8 /Filter /FlateDecode",
            &zeros,
        ),
        (
            "/Width 4096 /Height 4096 /BitsPerComponent 1 /Filter /CCITTFaxDecode \
             /DecodeParms << /K -1 /Columns 4294967295 >>",
            &zeros,
        ),
        (
            "/Width 16384 /Height 8193 /BitsPerComponent 1 /Filter /CCITTFaxDecode \
             /DecodeParms << /K -1 /Columns 16384 >>",
            &fax(8193),
        ),
        (
            "/Width 100 /Height 100 /BitsPerComponent 1 /Filter /JBIG2Decode",
            &jbig2,
        ),
        (
            "/Width 100 /Height 100 /BitsPerComponent 1 /Filter /JBIG2Decode",
            &wide_jbig2,
        ),
        (
            "/Width 4096 /Height 4096 /BitsPerComponent 8 /Filter /JPXDecode",
            &jpeg_2000,
        ),
    ] {
        let entries = format!("{entries} /ColorSpace /DeviceGray");
        let picture = draw(&page_with_image(&entries, data, 1)).unwrap();
        assert!(is_blank(&picture), "{entries}");
        assert_eq!(
            picture.not_shown,
            [NotShown::Images { count: 1 }],
            "{entries}"
        );
    }
}
