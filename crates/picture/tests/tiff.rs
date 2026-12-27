//! Kinds of TIFF files that people have, and that few programs write today.

mod common;

use std::io::Cursor;
use std::time::Instant;

use common::{decode_with, open};
use tiff::encoder::{TiffEncoder, colortype};
use uturis_base::{Error, Gap, Instead, LimitKind, Limits, NotShown, Result, Stop};
use uturis_picture::{Channels, Picture, PictureFile, Pixels, Request, Resolution};
use weezl::BitOrder;
use weezl::encode::Encoder;

macro_rules! samples {
    ($($name:literal)*) => {
        &[$(($name, include_bytes!(concat!("files/tiff/", $name, ".tif")).as_slice())),*]
    };
}

/// The files of `tiffcp` show the same as the plain one before them.
const SAMPLES: [&[(&str, &[u8])]; 3] = [
    samples!(
        "lines" "lines-fax-1d" "lines-fax-1d-fill" "lines-fax-2d" "lines-fax-2d-reversed"
        "lines-fax-g4-reversed" "lines-zstd-reversed"
    ),
    samples!(
        "colors" "colors-lzma" "colors-zstd" "colors-planes" "colors-planes-tiles" "colors-big"
        "colors-big-end"
    ),
    samples!("gray" "gray-lzma-tiles" "gray-zstd-tiles" "gray-lzw-reversed"),
];

/// Room for large pages.
fn large() -> Limits {
    let mut limits = Limits::none();
    limits.decoder_bytes = 1 << 30;
    limits
}

/// Reads as Depaper does: with everything that is there.
fn read(bytes: &[u8]) -> Result<Picture> {
    decode_with(bytes, &Request::full().with_gaps(), &large())
}

fn sample(name: &str) -> &'static [u8] {
    let mut samples = SAMPLES.into_iter().flatten();
    samples.find(|(other, _)| *other == name).unwrap().1
}

fn gray(picture: Picture) -> Vec<u8> {
    match picture.pixels {
        Pixels::Gray(pixels) => pixels,
        pixels => panic!("{pixels:?}"),
    }
}

/// The files with these compressions.
const LZMA: [&str; 2] = ["colors-lzma", "gray-lzma-tiles"];
const ZSTANDARD: [&str; 4] = [
    "colors-planes-tiles",
    "colors-zstd",
    "gray-zstd-tiles",
    "lines-zstd-reversed",
];

/// Whether the crate is built with the decoder for this file.
fn is_built(name: &str) -> bool {
    (cfg!(feature = "tiff-lzma") || !LZMA.contains(&name))
        && (cfg!(feature = "tiff-zstd") || !ZSTANDARD.contains(&name))
}

/// Without a decoder, the file is not called damaged, and its head can be read.
#[test]
fn a_file_whose_decoder_is_left_out_is_not_supported() {
    for (name, bytes) in SAMPLES.into_iter().flatten() {
        if is_built(name) {
            continue;
        }
        for request in [Request::full(), Request::full().with_gaps()] {
            let error = common::decode(bytes, &request).unwrap_err();
            assert!(
                matches!(error, Error::NotSupported { .. }),
                "{name}: {error:?}"
            );
        }
        assert!(common::info(bytes).width > 0, "{name}");
    }
}

#[test]
fn each_kind_of_file_shows_the_same_picture() {
    for (samples, dpi) in SAMPLES
        .into_iter()
        .zip([[204.0, 196.0], [150.0; 2], [150.0; 2]])
    {
        let (_, plain) = samples[0];
        let plain = read(plain).unwrap();
        assert!(plain.pixels.as_bytes().iter().any(|value| *value != 255));
        for (name, bytes) in samples {
            if !is_built(name) {
                continue;
            }
            let picture = read(bytes).unwrap();
            assert!(picture == plain, "{name}: {picture:?}");
            assert_eq!(picture.not_shown, [], "{name}");
            let info = common::info(bytes);
            let [x, y] = dpi;
            assert_eq!(info.resolution, Some(Resolution { x, y }), "{name}");
            assert_eq!((info.width, info.height), (plain.width, plain.height));
            // A page can also become small while it is read.
            let side = plain.width.max(plain.height) / 3;
            let small = |bytes| common::decode(bytes, &Request::within(side)).unwrap();
            assert!(small(bytes) == small(samples[0].1), "{name}");
        }
    }
}

/// A little file with one strip, or one tile if there are entries for it.
fn file(width: u32, height: u32, more: &[(u16, u32)], strip: &[u8]) -> Vec<u8> {
    let mut entries = vec![(256, width), (257, height)];
    if more.iter().all(|(tag, _)| *tag != 324) {
        entries.extend([(273, 8), (279, strip.len() as u32)]);
    }
    entries.retain(|(tag, _)| more.iter().all(|(other, _)| other != tag));
    entries.extend(more);
    entries.sort_unstable();
    let mut file = b"II*\0".to_vec();
    file.extend((8 + strip.len() as u32).to_le_bytes());
    file.extend(strip);
    file.extend((entries.len() as u16).to_le_bytes());
    for (tag, value) in entries {
        file.extend(tag.to_le_bytes());
        file.extend([4, 0, 1, 0, 0, 0]);
        file.extend(value.to_le_bytes());
    }
    // There is no place for a next page.
    file
}

/// [`file`] with an entry that has several numbers, or a short one. Two of them stand in the entry
/// itself, and more of them behind the strip.
fn with_numbers(mut file: Vec<u8>, tag: u16, numbers: &[u16]) -> Vec<u8> {
    let place = file.len() as u32;
    let is_entry =
        |entry: &[u8]| entry[..2] == tag.to_le_bytes() && entry[2..8] == [4, 0, 1, 0, 0, 0];
    let at = file.windows(8).rposition(is_entry).unwrap();
    file[at + 2] = 3;
    file[at + 4..at + 8].copy_from_slice(&(numbers.len() as u32).to_le_bytes());
    let numbers: Vec<_> = numbers
        .iter()
        .flat_map(|number| number.to_le_bytes())
        .collect();
    if numbers.len() <= 4 {
        file[at + 8..][..numbers.len()].copy_from_slice(&numbers);
    } else {
        file[at + 8..at + 12].copy_from_slice(&place.to_le_bytes());
        file.extend(numbers);
    }
    file
}

const GRAY: [(u16, u32); 2] = [(258, 8), (262, 1)];

#[test]
fn a_file_can_end_with_its_last_entry() {
    let whole = file(2, 1, &GRAY, &[7, 9]);
    assert_eq!(gray(read(&whole).unwrap()), [7, 9]);
    let short = &whole[..whole.len() - 24];
    let error = read(short).unwrap_err();
    assert!(matches!(error, Error::Damaged { .. }), "{error:?}");
}

#[test]
fn the_sign_of_gray_values_has_no_effect() {
    let signed = [GRAY.as_slice(), &[(339, 2)]].concat();
    let picture = read(&file(4, 1, &signed, &[0, 100, 200, 255])).unwrap();
    assert_eq!(gray(picture), [0, 100, 200, 255]);
}

/// Without the number of its bytes, a strip goes on until the end of the file.
#[test]
fn a_strip_without_a_length_can_be_read() {
    let entries = [GRAY.as_slice(), &[(279, 0)]].concat();
    let picture = read(&file(2, 1, &entries, &[7, 9])).unwrap();
    assert_eq!(gray(picture), [7, 9]);
}

/// The strip of a file that has only one.
fn strip_of(file: &[u8]) -> &[u8] {
    let mut decoder = tiff::decoder::Decoder::new(Cursor::new(file)).unwrap();
    let mut number = |tag| {
        let numbers = decoder.get_tag_u32_vec(tag).unwrap();
        assert_eq!(numbers.len(), 1);
        numbers[0] as usize
    };
    let place = number(tiff::tags::Tag::StripOffsets);
    &file[place..place + number(tiff::tags::Tag::StripByteCounts)]
}

fn deflate(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    std::io::Write::write_all(&mut encoder, bytes).unwrap();
    encoder.finish().unwrap()
}

/// The differences from pixel to pixel count for a value that is not shown too.
#[test]
fn differences_are_added_for_each_value_of_a_pixel() {
    const SIZE: [u32; 2] = [23, 9];
    // RGB with something else, RGBA with something else, and CMYK with something else.
    for (colors, samples, extra) in [
        (2, 3, &[][..]),
        (2, 4, &[0][..]),
        (2, 5, &[2, 0]),
        (5, 5, &[0]),
    ] {
        let line = SIZE[0] as usize * samples;
        let values: Vec<_> = (0..line * SIZE[1] as usize)
            .map(|at| (at * at * 31 % 65_521) as u16)
            .collect();
        for bits in [8, 16] {
            let of = |values: &[u16]| -> Vec<u8> {
                let bytes = values.iter().map(|value| value.to_le_bytes());
                match bits {
                    8 => bytes.map(|[_, high]| high).collect(),
                    _ => bytes.flatten().collect(),
                }
            };
            let short = |value: u16| if bits == 8 { value & 0xff00 } else { value };
            let differences: Vec<_> = (0..values.len())
                .map(|at| {
                    let before = match at % line >= samples {
                        true => short(values[at - samples]),
                        false => 0,
                    };
                    short(values[at]).wrapping_sub(before)
                })
                .collect();
            let entries = [(262, colors), (277, samples as u32), (258, 0), (338, 0)];
            let with = |more: &[(u16, u32)], data: &[u8]| {
                let mut entries = [entries.as_slice(), more].concat();
                entries.retain(|(tag, _)| *tag != 338 || !extra.is_empty());
                let bytes = file(SIZE[0], SIZE[1], &entries, data);
                let bytes = with_numbers(bytes, 258, &vec![bits; samples]);
                let bytes = match extra {
                    [] => bytes,
                    extra => with_numbers(bytes, 338, extra),
                };
                read(&bytes).unwrap()
            };
            let plain = with(&[], &of(&values));
            let mut lzw = Encoder::with_tiff_size_switch(BitOrder::Msb, 8);
            for (packing, data) in [
                (5, lzw.encode(&of(&differences)).unwrap()),
                (8, deflate(&of(&differences))),
                (32946, deflate(&of(&differences))),
            ] {
                let picture = with(&[(259, packing), (317, 2)], &data);
                assert!(picture == plain, "{colors} {samples} {bits} {packing}");
            }
            // Without a packing, the entry has no meaning.
            assert!(with(&[(317, 2)], &of(&values)) == plain);
        }
    }
}

#[test]
fn deflate_can_pad_a_strip_but_cannot_add_more_rows() {
    let image = |rows: usize| {
        let data = deflate(&vec![72; rows * 64]);
        let strip = [(259, 8), (278, 64), (279, data.len() as u32)];
        let entries = [GRAY.as_slice(), &strip].concat();
        read(&file(64, 5, &entries, &data))
    };
    assert!(image(5).is_ok());
    assert!(image(64).is_ok());
    assert!(matches!(image(65), Err(Error::Damaged { .. })));
}

/// The checksum of Deflate stands behind all pixels, also behind those outside of the picture.
#[test]
fn a_wrong_byte_in_deflate_is_never_silent() {
    let pixels: Vec<_> = (0..64 * 64_u32)
        .map(|at| (at * at / 97 % 251) as u8)
        .collect();
    let packed = deflate(&pixels);
    let size = packed.len() as u32;
    let tile = [(259, 8), (322, 64), (323, 64), (324, 8), (325, size)];
    let strip = [(259, 8), (278, 64), (279, size)];
    for (own, height) in [(&tile[..], 5), (&strip[..], 5), (&strip[..], 64)] {
        let entries = [GRAY.as_slice(), own].concat();
        let of = |packed: &[u8]| file(64, height, &entries, packed);
        let whole = read(&of(&packed)).unwrap();
        assert_eq!(whole.pixels.as_bytes(), &pixels[..64 * height as usize]);
        let mut failures = 0;
        for at in (0..packed.len()).step_by(7) {
            let mut packed = packed.clone();
            packed[at] ^= 0x10;
            match read(&of(&packed)) {
                Err(Error::Damaged { .. }) => failures += 1,
                // A wrong byte near the end can be behind the picture.
                found => assert!(found.unwrap() == whole, "{height} {at}"),
            }
        }
        assert!(failures > packed.len() / 7 - 10, "{failures}");
    }
}

#[test]
fn few_bits_and_palettes_have_their_colors() {
    for (bits, packed, values) in [
        (1, [0b0110_0000], [0, 1, 1_u8]),
        (2, [0b0110_1100], [1, 2, 3]),
        // The third pixel is in the next byte.
        (4, [0x2f], [2, 15, 0]),
    ] {
        let step = 255 / ((1_u16 << bits) - 1) as u8;
        let strip = [packed.as_slice(), &[0]].concat();
        for (interpretation, is_inverted) in [(1, false), (0, true)] {
            let entries = [(258, bits), (262, interpretation)];
            let bytes = file(3, 1, &entries, &strip);
            let wanted = values.map(|value| match is_inverted {
                true => 255 - value * step,
                false => value * step,
            });
            assert_eq!(gray(read(&bytes).unwrap()), wanted, "{bits} bits");
        }

        // The first half of the colors only, so that a number can have none.
        let count = (1_u16 << bits).div_ceil(2);
        let color = |part: u16| (0..count).map(move |index| (index * 10 + part) << 8 | 0xff);
        let colors: Vec<u16> = (1..=3).flat_map(color).collect();
        let entries = [(258, bits), (262, 3), (320, 0)];
        let bytes = with_numbers(file(3, 1, &entries, &strip), 320, &colors);
        let wanted = values.map(|value| match u16::from(value) < count {
            true => [1, 2, 3].map(|part| value * 10 + part),
            false => [0; 3],
        });
        let picture = read(&bytes).unwrap();
        assert!(matches!(&picture.pixels, Pixels::Rgb(pixels) if *pixels == wanted.concat()));
        let info = common::info(&bytes);
        assert_eq!((info.channels, info.bits), (Channels::Rgb, 16));
    }
}

#[test]
fn brightness_and_differences_become_colors() {
    let entries = [(258, 8), (262, 6), (277, 3), (530, 0)];
    let strip = [255, 128, 128, 0, 128, 128, 76, 85, 255];
    let bytes = with_numbers(file(3, 1, &entries, &strip), 530, &[1, 1]);
    let picture = read(&bytes).unwrap();
    let Pixels::Rgb(pixels) = picture.pixels else {
        panic!("{:?}", picture.pixels);
    };
    assert_eq!(pixels, [255, 255, 255, 0, 0, 0, 254, 0, 0]);
}

/// The last tile of a row is wider than the picture, and its pixels have a value that nobody knows.
#[test]
fn a_fourth_value_changes_no_color() {
    let colors: Vec<u8> = (1..=18).collect();
    let mut tile = Vec::new();
    for row in colors.chunks(9) {
        tile.extend(row.chunks(3).flat_map(|color| [color, &[99]].concat()));
        tile.extend([88; 4]);
    }
    let entries = [
        (258, 8),
        (262, 2),
        (277, 4),
        (322, 4),
        (323, 2),
        (324, 8),
        (325, tile.len() as u32),
        (338, 0),
    ];
    let bytes = with_numbers(file(3, 2, &entries, &tile), 338, &[0]);
    let picture = read(&bytes).unwrap();
    assert!(matches!(&picture.pixels, Pixels::Rgb(pixels) if *pixels == colors));
}

/// Some programs write a number as bytes without a meaning, or as a text.
#[test]
fn a_number_can_have_a_rare_kind() {
    // Two strips of three rows, and the picture is upright.
    let entries = [GRAY.as_slice(), &[(273, 0), (274, 1), (278, 3), (279, 0)]].concat();
    let bytes = with_numbers(file(2, 6, &entries, &[7; 12]), 273, &[8, 14]);
    let mut bytes = with_numbers(bytes, 279, &[6, 6]);
    for (tag, kind) in [(278_u16, 7), (274, 2)] {
        let is_entry = |entry: &[u8]| entry[..2] == tag.to_le_bytes() && entry[2..4] == [4, 0];
        let at = bytes.windows(4).rposition(is_entry).unwrap();
        bytes[at + 2] = kind;
        assert_eq!(gray(read(&bytes).unwrap()), [7; 12], "{tag}");
        common::info(&bytes);
    }
}

/// The last tile of a row is wider than the picture.
#[test]
fn a_tile_with_lzw_can_have_any_width_of_the_picture() {
    const SIDE: u32 = 64;
    let mut failures = Vec::new();
    for bits in [1, 8] {
        let line = (SIDE * bits / 8) as usize;
        let mut state = 1_u32;
        let tile: Vec<_> = (0..line * SIDE as usize)
            .map(|at| {
                state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                // Some lines repeat, and some do not.
                let is_noise = at / line % 8 < 3;
                if is_noise { (state >> 16) as u8 } else { 0xf0 }
            })
            .collect();
        let mut encoder = Encoder::with_tiff_size_switch(BitOrder::Msb, 8);
        let packed = encoder.encode(&tile).unwrap();
        for width in 1..=SIDE {
            let picture = |compression, strip: &[u8]| {
                let entries = [
                    (258, bits),
                    (259, compression),
                    (262, 1),
                    (322, SIDE),
                    (323, SIDE),
                    (324, 8),
                    (325, strip.len() as u32),
                ];
                read(&file(width, SIDE, &entries, strip))
            };
            let plain = picture(1, &tile).unwrap();
            assert_eq!(plain.not_shown, []);
            if picture(5, &packed).ok() != Some(plain) {
                failures.push((bits, width));
            }
        }
    }
    assert_eq!(failures, []);
}

#[test]
fn lzw_can_have_the_lowest_bit_first() {
    let pixels: Vec<_> = (0..64 * 200_u32)
        .map(|at| (at * at / 97 % 251) as u8)
        .collect();
    let packed = Encoder::new(BitOrder::Lsb, 8).encode(&pixels).unwrap();
    let entries = [GRAY.as_slice(), &[(259, 5)]].concat();
    let picture = read(&file(64, 200, &entries, &packed)).unwrap();
    assert!(gray(picture) == pixels);
}

/// The source reads blocks of 128 KiB, and one can end after the first byte of a strip.
#[test]
fn old_lzw_is_known_at_each_place() {
    let pixels: Vec<_> = (0..64 * 20_u32)
        .map(|at| (at * at / 97 % 251) as u8)
        .collect();
    let packed = Encoder::new(BitOrder::Lsb, 8).encode(&pixels).unwrap();
    let entries = [GRAY.as_slice(), &[(259, 5), (273, 8), (278, 20), (279, 0)]].concat();
    for length in [128 * 1024 - 2, 128 * 1024 - 1, 128 * 1024] {
        // The first strip has other bytes behind its end.
        let mut data = packed.clone();
        data.resize(length, 0);
        data.extend(&packed);
        let mut bytes = file(64, 40, &entries, &data);
        for (tag, values) in [
            (273_u16, [8, 8 + length as u32]),
            (279, [length as u32, packed.len() as u32]),
        ] {
            let place = bytes.len() as u32;
            let entry = [&tag.to_le_bytes()[..], &[4, 0, 1, 0, 0, 0]].concat();
            let at = bytes.windows(8).rposition(|part| part == entry).unwrap();
            bytes[at + 4] = 2;
            bytes[at + 8..at + 12].copy_from_slice(&place.to_le_bytes());
            bytes.extend(values.into_iter().flat_map(u32::to_le_bytes));
        }
        let picture = decode_with(&bytes, &Request::full(), &large()).unwrap();
        assert!(
            gray(picture) == [pixels.as_slice(), &pixels].concat(),
            "{length}"
        );
    }
}

#[test]
fn a_strip_with_lzw_needs_no_mark_at_its_end() {
    let pixels: Vec<_> = (0..200).map(|at| (at % 7 * 30) as u8).collect();
    let mut encoder = Encoder::with_tiff_size_switch(BitOrder::Msb, 8);
    let mut packed = encoder.encode(&pixels).unwrap();
    // The mark is in the last two bytes.
    packed.truncate(packed.len() - 2);
    packed.extend([0xff; 40]);
    let entries = [GRAY.as_slice(), &[(259, 5)]].concat();
    let read = |height| read(&file(20, height, &entries, &packed));
    // The end of the last line can be in the bytes that are gone.
    assert_eq!(gray(read(9).unwrap()), pixels[..180]);
    // The strip has fewer lines than the picture.
    assert!(read(500).is_err());
}

/// Lines of a fax with marks between them. Each is black from 8 to 16 pixels.
fn fax(lines: impl IntoIterator<Item = bool>) -> Vec<u8> {
    let mut bits = String::new();
    for is_good in lines {
        bits += "000000000001";
        // 8 white, 8 black and 16 white pixels, or something that is no code.
        bits += if is_good {
            "10011000101101010"
        } else {
            "0000000011"
        };
    }
    while !bits.len().is_multiple_of(8) {
        bits.push('0');
    }
    let bytes = bits.as_bytes().chunks(8);
    let byte = |bits: &[u8]| u8::from_str_radix(str::from_utf8(bits).unwrap(), 2).unwrap();
    bytes.map(byte).collect()
}

#[test]
fn the_lost_lines_of_a_fax_are_counted_with_their_reasons() {
    let line = |ends: [u8; 2]| [[ends[0]; 8], [ends[1]; 8], [ends[0]; 8], [ends[0]; 8]].concat();
    // Line 3 and 4 are damaged, and the last three of 20 are missing.
    let packed = fax((0..17).map(|index| ![3, 4].contains(&index)));
    for (interpretation, colors, instead) in [
        (Some(0), [255, 0], Instead::White),
        (None, [255, 0], Instead::White),
        (Some(1), [0, 255], Instead::Black),
    ] {
        let mut entries = vec![(259, 3)];
        entries.extend(interpretation.map(|number| (262, number)));
        let bytes = file(32, 20, &entries, &packed);
        // The count begins again each time.
        let limits = Limits::default();
        let mut opened = open(&bytes).unwrap();
        for _ in 0..2 {
            let picture = opened
                .decode(&Request::full().with_gaps(), &Stop::new())
                .unwrap();
            let lost = |missing, why, instead| NotShown::Rows {
                missing: Some(missing),
                at_least: missing,
                why,
                instead,
            };
            let wanted = [
                lost(2, Gap::Damaged, Instead::RowAbove),
                lost(3, Gap::Damaged, instead),
            ];
            assert_eq!(picture.not_shown, wanted);
            let good = line(colors).repeat(17);
            let missing = [colors[0]; 32 * 3];
            assert!(gray(picture) == [good.as_slice(), &missing].concat());
        }
        // Whoever does not ask for a picture with gaps gets none.
        let error = decode_with(&bytes, &Request::full(), &limits).unwrap_err();
        assert!(matches!(error, Error::Damaged { .. }), "{error:?}");
    }

    // Some lines that look good are in any data.
    for good in [2, 3] {
        let bytes = file(32, 20, &[(259, 3)], &fax((0..20).map(|index| index < good)));
        assert_eq!(read(&bytes).is_ok(), good == 3, "{good} of 20");
    }
}

/// The strips are the last thing in the file, and the end of it is gone.
#[test]
fn a_cut_fax_says_that_its_end_is_missing() {
    let strip = fax([true; 10]);
    // The list stands before the strips, and two strips are behind the end.
    let mut bytes = b"II*\0\x08\0\0\0".to_vec();
    let entries: [(u16, u32, u32); 6] = [
        (256, 1, 32),
        (257, 1, 40),
        (259, 1, 3),
        (273, 4, 86),
        (278, 1, 10),
        (279, 4, 102),
    ];
    bytes.extend((entries.len() as u16).to_le_bytes());
    for (tag, count, value) in entries {
        bytes.extend(tag.to_le_bytes());
        bytes.extend([4, 0]);
        bytes.extend(count.to_le_bytes());
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend([0; 4]);
    assert_eq!(bytes.len(), 86);
    let size = strip.len() as u32;
    bytes.extend((0..4).flat_map(|index| (118 + index * size).to_le_bytes()));
    bytes.extend([size; 4].into_iter().flat_map(u32::to_le_bytes));
    bytes.extend(strip.repeat(4));
    assert_eq!(read(&bytes).unwrap().not_shown, []);
    // The first strip is whole, and the second one has 5 of its lines.
    let cut = &bytes[..118 + strip.len() + strip.len() / 2];
    let picture = read(cut).unwrap();
    let [
        NotShown::Rows {
            missing: Some(missing),
            at_least,
            why: Gap::EndMissing,
            instead: Instead::White,
        },
    ] = picture.not_shown[..]
    else {
        panic!("{:?}", picture.not_shown);
    };
    // The cut is between two lines.
    assert_eq!((missing, at_least), (25, 25));
    let error = common::decode(cut, &Request::full()).unwrap_err();
    assert!(matches!(error, Error::EndMissing), "{error:?}");
}

/// Each line that differs from the whole fax has a note, wherever the data ends.
#[test]
fn a_fax_that_is_cut_anywhere_names_all_lost_lines() {
    let whole = read(sample("lines-fax-1d")).unwrap();
    let width = whole.width as usize;
    let rows = |picture: &Picture| {
        let rows = picture.pixels.as_bytes().chunks(width);
        rows.map(<[u8]>::to_vec).collect::<Vec<_>>()
    };
    let packed = strip_of(sample("lines-fax-1d"));
    let entries = [(259, 3), (262, 1), (278, whole.height)];
    let of = |packed: &[u8]| file(whole.width, whole.height, &entries, packed);
    let wanted = rows(&whole);
    assert!(rows(&read(&of(packed)).unwrap()) == wanted);
    let mut shown = 0;
    for length in 0..packed.len() {
        let bytes = of(&packed[..length]);
        let Ok(picture) = read(&bytes) else {
            continue;
        };
        shown += 1;
        let found = rows(&picture);
        let differ = found.iter().zip(&wanted);
        let differ = differ.filter(|(found, wanted)| found != wanted).count();
        let named = picture.not_shown.iter().map(|note| match note {
            NotShown::Rows { missing, .. } => missing.unwrap() as usize,
            _ => 0,
        });
        assert!(named.sum::<usize>() >= differ, "{length}: {differ} lines");
        let without_gaps = decode_with(&bytes, &Request::full(), &large());
        assert_eq!(without_gaps.is_ok(), picture.not_shown.is_empty());
    }
    assert!(shown > packed.len() / 2, "{shown}");
}

/// A program can try it again with a larger limit.
#[test]
fn a_fax_that_is_too_large_for_the_limit_says_what_it_needs() {
    let packed = fax((0..200).map(|_| true));
    let bytes = file(32, 200, &[(259, 3)], &packed);
    let mut limits = Limits::none();
    limits.decoder_bytes = packed.len() as u64 - 1;
    let error = decode_with(&bytes, &Request::within(4), &limits).unwrap_err();
    let Error::Limit {
        kind: LimitKind::DecoderBytes,
        most,
        needed: Some(needed),
    } = error
    else {
        panic!("{error:?}");
    };
    assert_eq!((most, needed), (limits.decoder_bytes, packed.len() as u64));
    limits.decoder_bytes = 32 * 200;
    decode_with(&bytes, &Request::full(), &limits).unwrap();
}

/// They are in the memory together, as if the file had one strip for all of them.
#[test]
fn the_strips_of_all_colors_count_for_the_limit() {
    let bytes = sample("colors-planes");
    let info = common::info(bytes);
    let rows = {
        let mut decoder = tiff::decoder::Decoder::new(Cursor::new(bytes)).unwrap();
        decoder
            .get_tag_u32(tiff::tags::Tag::RowsPerStrip)
            .unwrap()
            .min(info.height)
    };
    let needed = u64::from(info.width * rows * 3);
    let mut limits = Limits::none();
    limits.decoder_bytes = needed - 1;
    let error = decode_with(bytes, &Request::within(1), &limits).unwrap_err();
    assert!(
        matches!(
            error,
            Error::Limit { kind: LimitKind::DecoderBytes, needed: Some(found), .. } if found == needed
        ),
        "{error:?}"
    );
    limits.decoder_bytes = needed;
    decode_with(bytes, &Request::within(1), &limits).unwrap();
}

/// In most of these files, one value of the two colors stands for four pixels.
#[test]
fn colors_with_fewer_pixels_that_are_stored_alone_are_not_supported() {
    let entries = [(258, 0), (262, 6), (277, 3), (284, 2), (273, 0), (279, 0)];
    let of = |parts: Option<[u16; 2]>| {
        let data = [vec![100; 16], vec![128; 16], vec![128; 16], vec![9; 100]].concat();
        let mut entries = entries.to_vec();
        entries.extend(parts.map(|_| (530, 0)));
        let bytes = with_numbers(file(4, 4, &entries, &data), 258, &[8; 3]);
        let bytes = with_numbers(bytes, 273, &[8, 24, 40]);
        let bytes = with_numbers(bytes, 279, &[16; 3]);
        read(&match parts {
            Some(parts) => with_numbers(bytes, 530, &parts),
            None => bytes,
        })
    };
    let picture = of(Some([1, 1])).unwrap();
    assert_eq!(picture.pixels.as_bytes(), [100; 48]);
    for parts in [None, Some([2, 1]), Some([2, 2])] {
        let error = of(parts).unwrap_err();
        assert!(matches!(error, Error::NotSupported { .. }), "{error:?}");
    }
}

/// Some old programs wrote 8 bits into the 16 of each color.
#[test]
fn a_palette_can_have_small_values() {
    let palette = [255, 0, 10, 0, 255, 20, 0, 0, 250, 7, 8, 9];
    for factor in [1, 257] {
        let palette = palette.map(|value| value * factor);
        let entries = [(258, 2), (262, 3), (320, 0)];
        let bytes = with_numbers(file(4, 1, &entries, &[0b00_01_10_11]), 320, &palette);
        let picture = read(&bytes).unwrap();
        // All red values come first.
        let wanted = [255, 255, 250, 0, 20, 7, 10, 0, 8, 0, 0, 9];
        assert_eq!(picture.pixels.as_bytes(), wanted);
    }
}

#[test]
fn a_fax_of_group_4_needs_no_colors_too() {
    let packed = strip_of(sample("lines-fax-g4-reversed"));
    let plain = read(sample("lines")).unwrap();
    let entries = [(259, 4), (266, 2), (278, plain.height)];
    let bytes = file(plain.width, plain.height, &entries, packed);
    // The sample says that its colors are the other way around.
    let negative: Vec<_> = gray(plain).iter().map(|value| !value).collect();
    assert!(gray(read(&bytes).unwrap()) == negative);
}

#[test]
fn gray_with_alpha_can_have_black_as_its_highest_value() {
    let entries = [(258, 0), (262, 0), (277, 2), (338, 2)];
    let data = [0, 255, 200, 100, 255, 7, 55, 0];
    let bytes = with_numbers(file(4, 1, &entries, &data), 258, &[8; 2]);
    let picture = read(&with_numbers(bytes, 338, &[2])).unwrap();
    let wanted = [[255, 255], [55, 100], [0, 7], [200, 0]];
    let wanted = wanted.map(|[gray, alpha]| [gray, gray, gray, alpha]);
    assert_eq!(picture.pixels.as_bytes(), wanted.concat());
}

#[test]
fn a_kind_that_is_not_supported_is_not_called_damaged() {
    let entries = |compression, colors, samples| {
        [(258, 8), (259, compression), (262, colors), (277, samples)]
    };
    for (entries, part) in [
        (entries(3, 2, 3), "a fax with colors"),
        (entries(6, 2, 3), "an old kind of JPEG"),
        (entries(34661, 2, 3), "JBIG"),
        (entries(34712, 2, 3), "JPEG 2000"),
        (entries(34887, 2, 3), "LERC"),
        (entries(50001, 2, 3), "WebP"),
        (entries(60000, 2, 3), "the number 60000"),
        (entries(1, 8, 3), "CIELab"),
        (entries(1, 2, 50_000), "50000 values for each pixel"),
        (entries(1, 3, 2), "palette"),
    ] {
        let mut bytes = file(2, 3, &entries, &[255; 18]);
        if part == "palette" {
            bytes = file(
                2,
                3,
                &[entries.as_slice(), &[(320, 0)]].concat(),
                &[255; 18],
            );
        }
        match read(&bytes) {
            Err(Error::NotSupported { what }) => assert!(what.contains(part), "{part}: {what}"),
            other => panic!("{part}: {other:?}"),
        }
    }
}

#[test]
fn a_small_file_that_says_that_it_is_large_is_an_error() {
    let start = Instant::now();
    for compression in [1, 2, 3, 4, 5, 8, 32771, 32773, 34925, 50000] {
        for strip in [&[][..], &[0; 900], &[0xff; 900], b"\xfd7zXZ\0\0\x04"] {
            let bytes = file(5_000, 8_000, &[(259, compression), (262, 0)], strip);
            assert!(read(&bytes).is_err(), "{compression}: {strip:?}");
        }
    }
    assert!(start.elapsed().as_secs() < 60, "{:?}", start.elapsed());
}

#[test]
fn sizes_that_do_not_fit_are_errors() {
    const MOST: u32 = u32::MAX;
    for (width, height, more) in [
        (MOST, MOST, vec![]),
        (MOST, 1, vec![(258, MOST)]),
        (1, 1, vec![(277, MOST), (258, MOST)]),
        (0, 0, vec![]),
        (8, 8, vec![(278, 0)]),
        (8, 8, vec![(322, MOST), (323, MOST), (324, 8), (325, 1)]),
        (8, 8, vec![(284, 2), (277, 3)]),
    ] {
        for compression in [1, 3, 5, 34925, 50000] {
            let mut more = more.clone();
            more.extend([(259, compression), (262, 1)]);
            let bytes = file(width, height, &more, &[0x55; 40]);
            for limits in [Limits::default(), large()] {
                let picture = decode_with(&bytes, &Request::full().with_gaps(), &limits);
                assert!(
                    picture.is_err(),
                    "{width} x {height}, {more:?}: {picture:?}"
                );
            }
        }
    }
}

/// No change of a file makes the program stop or run for a long time.
#[test]
fn changed_files_end_with_a_picture_or_an_error() {
    let mut state = 1_u32;
    let mut random = move |below: usize| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state as usize % below
    };
    let mut limits = Limits::none();
    limits.pixels = 1 << 21;
    limits.decoder_bytes = 1 << 28;
    for name in [
        "lines-fax-1d",
        "lines-fax-2d-reversed",
        "colors-lzma",
        "colors-zstd",
        "colors-planes-tiles",
        "colors-big",
    ] {
        for _ in 0..200 {
            let mut bytes = sample(name).to_vec();
            for _ in 0..=random(4) {
                let at = random(bytes.len());
                bytes[at] = random(256) as u8;
            }
            if random(4) == 0 {
                bytes.truncate(random(bytes.len()));
            }
            let stop = Stop::new();
            let Ok(mut file) = PictureFile::from_bytes(&bytes, None, &limits, &stop) else {
                continue;
            };
            let last = Request::full().of_frame(file.frames() - 1);
            for request in [last, last.with_gaps()] {
                let _ = file.info(request.frame, &stop);
                let _ = file.decode(&request, &stop);
            }
        }
    }
}

#[test]
fn each_page_of_a_large_kind_of_file_is_a_picture_of_its_own() {
    let mut bytes = Cursor::new(Vec::new());
    let mut encoder = TiffEncoder::new_big(&mut bytes).unwrap();
    for gray in [10, 20, 30] {
        encoder
            .write_image::<colortype::Gray8>(1, 1, &[gray])
            .unwrap();
    }
    let bytes = bytes.into_inner();
    let mut file = open(&bytes).unwrap();
    assert_eq!(file.frames(), 3);
    for (index, value) in [10, 20, 30].into_iter().enumerate() {
        let request = Request::full().of_frame(index as u32);
        let picture = file.decode(&request, &Stop::new()).unwrap();
        assert_eq!(gray(picture), [value]);
    }
}

/// The number of the strips is known, so the picture must not hide that some have no place.
#[test]
fn strips_without_a_place_are_an_error() {
    let entries = |rows| [GRAY.as_slice(), &[(278, rows)]].concat();
    let error = read(&file(4, 6, &entries(2), &[9; 24])).unwrap_err();
    assert!(matches!(error, Error::Damaged { .. }), "{error:?}");
}

#[test]
fn a_strip_that_names_4_gigabytes_has_the_bytes_that_are_there() {
    let entries = [GRAY.as_slice(), &[(279, u32::MAX)]].concat();
    let picture = common::decode(&file(2, 1, &entries, &[7, 9]), &Request::full());
    assert_eq!(gray(picture.unwrap()), [7, 9]);
    let entries = [entries.as_slice(), &[(259, 5)]].concat();
    let error = read(&file(5_000, 8_000, &entries, &[0x55; 40])).unwrap_err();
    assert!(matches!(error, Error::Damaged { .. }), "{error:?}");
}

#[test]
fn missing_sample_format_means_unsigned_even_for_32_bit_rgb() {
    for format in [None, Some(1), Some(3)] {
        let mut tags = vec![(258, 32), (262, 2), (277, 3)];
        if let Some(value) = format {
            tags.push((339, value));
        }
        let value = if format == Some(3) {
            0.5_f32.to_bits()
        } else {
            0x80000000
        };
        let bytes = file(1, 1, &tags, &value.to_le_bytes().repeat(3));
        let bytes = with_numbers(bytes, 258, &[32; 3]);
        let bytes = match format {
            Some(value) => with_numbers(bytes, 339, &[value as u16; 3]),
            None => bytes,
        };
        let result = read(&bytes);
        if format == Some(3) {
            assert!(result.is_ok(), "{result:?}");
        } else {
            assert!(
                matches!(result, Err(Error::NotSupported { .. })),
                "{result:?}"
            );
        }
    }
}

#[test]
fn a_tiny_fax_cannot_reserve_a_huge_tile_row() {
    let mut limits = Limits::default();
    limits.decoder_bytes = 2 << 20;
    for compression in [2, 3, 4, 32771] {
        let tags = [
            (259, compression),
            (262, 0),
            (322, 1 << 31),
            (323, 16),
            (324, 8),
            (325, 128),
        ];
        let bytes = file(16, 16, &tags, &[0; 128]);
        let result = decode_with(&bytes, &Request::within(8), &limits);
        assert!(
            matches!(
                result,
                Err(Error::Limit {
                    kind: LimitKind::DecoderBytes,
                    ..
                })
            ),
            "{result:?}"
        );
    }
}
