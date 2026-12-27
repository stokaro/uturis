//! Files that are cut or damaged, and sources that fail.

mod common;

use std::io::{self, Cursor, Read, Seek, SeekFrom};

use common::{Large, SMALL, at, decode, encode, open, picture, samples, size};
use image::{DynamicImage, ImageFormat};
use uturis_base::{Error, Gap, Instead, Limits, NotShown, Stop};
use uturis_picture::{Format, Picture, PictureFile, Request};

fn rows(picture: &Picture) -> Option<(Option<u32>, Gap)> {
    picture.not_shown.iter().find_map(|part| match part {
        NotShown::Rows { missing, why, .. } => Some((*missing, *why)),
        _ => None,
    })
}

fn at_least(picture: &Picture) -> u32 {
    let numbers = picture.not_shown.iter().filter_map(|part| match part {
        NotShown::Rows { at_least, .. } => Some(*at_least),
        _ => None,
    });
    numbers.sum()
}

/// These formats have a sign at their end, or say how large the file is. A cut file of another one
/// looks like a file with a wrong number in its head.
fn knows_its_end(format: Format) -> bool {
    use Format::{Bmp, Dds, Gif, Jpeg, Png, Qoi, Tiff, WebP};
    matches!(format, Bmp | Dds | Gif | Jpeg | Png | Qoi | Tiff | WebP)
}

#[test]
fn a_file_that_is_cut_in_the_middle_is_an_error_in_each_format() {
    for sample in samples() {
        let (format, bytes) = (sample.format, sample.bytes);
        for part in [30, 50, 80] {
            let cut = &bytes[..bytes.len() * part / 100];
            match decode(cut, &Request::full()) {
                Err(Error::EndMissing) if knows_its_end(format) => {}
                Err(Error::Damaged { .. }) if !knows_its_end(format) => {}
                other => panic!("{format:?} at {part}%: {other:?}"),
            }
        }
    }
}

#[test]
fn a_file_that_is_cut_anywhere_makes_no_panic() {
    for sample in samples() {
        let bytes = sample.bytes;
        for length in 0..bytes.len() {
            // The head byte by byte, and then with larger steps.
            if length > 700 && !length.is_multiple_of(97) {
                continue;
            }
            let cut = &bytes[..length];
            for request in [Request::full(), Request::within(20).with_gaps()] {
                let _ = decode(cut, &request);
            }
            if let Ok(mut file) = open(cut) {
                let _ = file.info(0, &Stop::new());
            }
        }
    }
}

#[test]
fn a_complete_file_with_one_wrong_byte_is_never_called_cut() {
    // A wrong size in the head must not make this test slow.
    let mut limits = Limits::default();
    limits.pixels = 100_000;
    limits.decoder_bytes = 1 << 20;
    let (mut errors, mut gaps) = (0, 0);
    for sample in samples() {
        let (format, mut bytes) = (sample.format, sample.bytes);
        let length = bytes.len();
        for place in 0..length {
            // All of the head and of the end, and some places between them.
            if place > 400 && place + 40 < length && !place.is_multiple_of(97) {
                continue;
            }
            let right = bytes[place];
            for wrong in [0, 0xff, right ^ 1, right.wrapping_add(9)] {
                if wrong == right {
                    continue;
                }
                bytes[place] = wrong;
                let what = || format!("{format:?}: {wrong} at {place} of {length}");
                let stop = Stop::new();
                let file = PictureFile::from_bytes(&bytes, Some(Format::Tga), &limits, &stop);
                let mut file = match file {
                    Ok(file) => file,
                    Err(error) => {
                        assert!(!matches!(error, Error::EndMissing), "{}", what());
                        continue;
                    }
                };
                assert_ne!(file.frames_gap(), Some(Gap::EndMissing), "{}", what());
                let info = file.info(0, &stop);
                assert!(!matches!(info, Err(Error::EndMissing)), "{}", what());
                for request in [Request::within(20), Request::within(20).with_gaps()] {
                    match file.decode(&request, &stop) {
                        Ok(picture) => {
                            let why = rows(&picture).map(|(_, why)| why);
                            assert_ne!(why, Some(Gap::EndMissing), "{}", what());
                            gaps += usize::from(why.is_some());
                        }
                        Err(error) => {
                            assert!(!matches!(error, Error::EndMissing), "{}", what());
                            errors += 1;
                        }
                    }
                }
            }
            bytes[place] = right;
        }
    }
    assert!(errors > 1000 && gaps > 300, "{errors} {gaps}");
}

#[test]
fn a_damaged_file_of_each_format_gives_a_picture_or_an_error_and_no_panic() {
    let mut random = 1_u32;
    let mut next = |below: usize| {
        random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (random >> 8) as usize % below
    };
    let (mut pictures, mut errors) = (0, 0);
    for sample in samples() {
        for round in 0..300 {
            let mut bytes = sample.bytes.clone();
            // The head has the numbers that a decoder believes.
            let reach = if round % 2 == 0 {
                bytes.len().min(300)
            } else {
                bytes.len()
            };
            for _ in 0..1 + round % 5 {
                let place = next(reach);
                bytes[place] = [0, 0xff, 0x7f, 0x80, next(256) as u8][next(5)];
            }
            for request in [Request::within(20), Request::within(20).with_gaps()] {
                match decode(&bytes, &request) {
                    Ok(picture) => {
                        assert!(picture.width.max(picture.height) <= 20);
                        pictures += 1;
                    }
                    Err(Error::Read(error)) => panic!("{:?}: {error}", sample.format),
                    Err(_) => errors += 1,
                }
            }
        }
    }
    assert!(pictures > 100 && errors > 100, "{pictures} {errors}");
}

#[test]
fn a_cut_picture_shows_its_first_rows_if_the_caller_wants_them() {
    let image = DynamicImage::from(picture(SMALL.0, 640).to_rgb8());
    let files = [
        (Format::Jpeg, encode(&image, ImageFormat::Jpeg)),
        (Format::Png, encode(&image, ImageFormat::Png)),
        (Format::Tiff, common::tiff(&image, 4, None)),
    ];
    for (format, bytes) in files {
        let cut = &bytes[..bytes.len() * 2 / 3];
        let strict = decode(cut, &Request::full()).err();
        assert!(matches!(strict, Some(Error::EndMissing)), "{format:?}");

        let whole = decode(&bytes, &Request::full()).unwrap();
        assert_eq!(whole.not_shown, []);
        let part = decode(cut, &Request::full().with_gaps()).unwrap();
        assert_eq!(size(&part), size(&whole));
        let Some((Some(missing), Gap::EndMissing)) = rows(&part) else {
            panic!("{format:?}: {:?}", part.not_shown);
        };
        assert!((150..280).contains(&missing), "{format:?}: {missing}");
        // The last row of blocks in the JPEG is there in part.
        let less = missing - at_least(&part);
        assert!(
            less == 0 || format == Format::Jpeg && less <= 16,
            "{format:?}: {less}"
        );
        for y in 0..640 - missing {
            for x in [0, 30, 60] {
                assert_eq!(at(&part, x, y), at(&whole, x, y), "{format:?} {x} {y}");
            }
        }
        let (instead, empty) = match format {
            Format::Jpeg => (Instead::Gray, [128, 128, 128, 255]),
            _ => (Instead::White, [255; 4]),
        };
        assert!(
            matches!(part.not_shown[..], [NotShown::Rows { instead: found, .. }] if found == instead),
            "{part:?}"
        );
        assert_eq!(at(&part, 30, 639), empty, "{format:?}");

        let small = decode(cut, &Request::within(160).with_gaps()).unwrap();
        assert_eq!(size(&small), (15, 160), "{format:?}");
        assert_eq!(rows(&small), Some((Some(missing), Gap::EndMissing)));
    }
}

#[test]
fn a_missing_part_is_transparent_if_the_picture_has_alpha() {
    let image = DynamicImage::from(picture(SMALL.0, 640).to_rgba8());
    let bytes = encode(&image, ImageFormat::Png);
    let part = decode(&bytes[..bytes.len() / 2], &Request::full().with_gaps()).unwrap();
    assert!(matches!(
        part.not_shown[..],
        [NotShown::Rows {
            instead: Instead::Transparent,
            ..
        }]
    ));
    assert_eq!(at(&part, 30, 639), [0; 4]);
}

#[test]
fn a_large_cut_jpeg_is_shown_too() {
    // It is over the limit for a picture that is decoded whole.
    let large = Large {
        width: 17_000,
        height: 1600,
    };
    let bytes = large.jpeg();
    let cut = &bytes[..bytes.len() / 2];
    let request = Request::within(1700);
    assert!(matches!(decode(cut, &request), Err(Error::EndMissing)));
    let picture = decode(cut, &request.with_gaps()).unwrap();
    assert_eq!(size(&picture), (1700, 160));
    assert_eq!(rows(&picture), Some((None, Gap::EndMissing)));
    assert_eq!(at_least(&picture), 0);
    assert!(at(&picture, 100, 20)[0] > 200);
    assert_eq!(at(&picture, 100, 150), [128, 128, 128, 255]);
}

#[test]
fn a_jpeg_without_its_last_marker_misses_no_row() {
    let bytes = encode(
        &DynamicImage::from(picture(61, 90).to_rgb8()),
        ImageFormat::Jpeg,
    );
    let cut = &bytes[..bytes.len() - 2];
    let error = decode(cut, &Request::full()).err();
    assert!(matches!(error, Some(Error::EndMissing)), "{error:?}");
    let picture = decode(cut, &Request::full().with_gaps()).unwrap();
    assert_eq!(rows(&picture), Some((Some(0), Gap::EndMissing)));
    assert!(picture.pixels == decode(&bytes, &Request::full()).unwrap().pixels);
}

/// Where each segment of a JPEG begins, without the first one. The format is known by it.
fn segments(jpeg: &[u8]) -> Vec<usize> {
    let mut place = 2;
    let mut found = Vec::new();
    while jpeg[place + 1] != 0xda {
        place += 2 + usize::from(u16::from_be_bytes([jpeg[place + 2], jpeg[place + 3]]));
        found.push(place);
    }
    found
}

#[test]
fn bytes_that_do_not_belong_into_a_jpeg_change_nothing() {
    let image = DynamicImage::from(picture(61, 90).to_rgb8());
    let bytes = encode(&image, ImageFormat::Jpeg);
    let whole = decode(&bytes, &Request::full()).unwrap();
    let places = segments(&bytes);
    // DQT, SOF, DHT and SOS.
    assert!(places.len() >= 4, "{places:?}");
    let short: [&[u8]; 8] = [
        &[0],
        &[0; 700],
        &[0x11, 0x22, 0x33],
        &[0xff; 3],
        &[0xff, 0, 0x11],
        &[0xff, 0x01],
        &[0xff, 0xd3, 0],
        &[1, 2, 3, 4, 5],
    ];
    let with = |place: usize, extra: &[u8]| [&bytes[..place], extra, &bytes[place..]].concat();
    for (index, &place) in places.iter().enumerate() {
        let before = index.checked_sub(1).map(|index| bytes[places[index] + 1]);
        let is_after_table = matches!(before, Some(0xc4 | 0xdb));
        for extra in short {
            let bytes = with(place, extra);
            let what = || format!("{extra:?} at {place}");
            let picture = decode(&bytes, &Request::full().with_gaps()).unwrap();
            assert!(picture.pixels == whole.pixels, "{}", what());
            // Behind a table, they can be its last numbers.
            let is_harmless = !is_after_table || extra.iter().all(|byte| matches!(byte, 0 | 0xff));
            assert_eq!(picture.not_shown.is_empty(), is_harmless, "{}", what());
            let strict = decode(&bytes, &Request::full());
            assert_eq!(strict.is_ok(), is_harmless, "{}", what());
            let info = open(&bytes).unwrap().info(0, &Stop::new()).unwrap();
            assert_eq!([info.width, info.height], [61, 90], "{}", what());
        }
        // Here a whole segment can have lost its marker, and with it for example the colors.
        let bytes = with(place, &[1, 2, 3, 4, 5, 6]);
        let error = decode(&bytes, &Request::full()).err();
        assert!(matches!(error, Some(Error::Damaged { .. })), "{error:?}");
        let picture = decode(&bytes, &Request::full().with_gaps()).unwrap();
        assert_eq!(rows(&picture), Some((None, Gap::Damaged)));
        assert_eq!(at_least(&picture), 0);
        assert!(picture.pixels == whole.pixels);
    }
    // All places at once, and a file that is cut as well.
    let mut many = bytes.clone();
    for &place in places.iter().rev() {
        many.splice(place..place, [0, 0]);
    }
    let picture = decode(&many, &Request::full()).unwrap();
    assert!(picture.pixels == whole.pixels && picture.not_shown.is_empty());
    let cut = &many[..many.len() - 2];
    let picture = decode(cut, &Request::full().with_gaps()).unwrap();
    assert_eq!(rows(&picture), Some((Some(0), Gap::EndMissing)));
    assert!(picture.pixels == whole.pixels);
    // One byte of the last marker is wrong.
    *many.last_mut().unwrap() = 0;
    let picture = decode(&many, &Request::full().with_gaps()).unwrap();
    assert_eq!(rows(&picture).unwrap().1, Gap::Damaged);
}

#[test]
fn a_jpeg_segment_without_its_marker_is_named() {
    let image = DynamicImage::from(picture(61, 90).to_rgb8());
    let bytes = encode(&image, ImageFormat::Jpeg);
    let whole = decode(&bytes, &Request::full()).unwrap();
    // Also the first one. It says nothing about the picture.
    let places = std::iter::once(2).chain(segments(&bytes));
    let first_bytes = segments(&bytes).into_iter().map(|place| (place, 0x7f));
    // The marker is there, but it is one that nobody uses.
    let second_bytes = places.flat_map(|place| [(place + 1, 0xa0), (place + 1, 0xf5)]);
    for (place, wrong) in first_bytes.chain(second_bytes) {
        let mut damaged = bytes.clone();
        damaged[place] = wrong;
        let strict = decode(&damaged, &Request::full()).err();
        assert!(matches!(strict, Some(Error::Damaged { .. })), "{strict:?}");
        let shown = decode(&damaged, &Request::full().with_gaps());
        assert!(shown.is_ok() || place != 3, "{shown:?}");
        if let Ok(picture) = shown {
            assert_eq!(size(&picture), size(&whole));
            assert_eq!(rows(&picture), Some((None, Gap::Damaged)), "{place}");
            assert!(place != 3 || picture.pixels == whole.pixels);
        }
    }
}

/// The bytes behind the new one move, and the last ones are not in the table any more.
#[test]
fn a_jpeg_table_with_a_byte_too_many_is_named() {
    let image = DynamicImage::from(picture(61, 90).to_rgb8());
    let bytes = encode(&image, ImageFormat::Jpeg);
    let whole = decode(&bytes, &Request::full()).unwrap();
    let places = segments(&bytes);
    let mut named = 0;
    for (index, &start) in places.iter().enumerate() {
        if !matches!(bytes[start + 1], 0xc4 | 0xdb) {
            continue;
        }
        for place in start + 4..places[index + 1] {
            let mut damaged = bytes.clone();
            damaged.insert(place, 9);
            if let Ok(picture) = decode(&damaged, &Request::full().with_gaps()) {
                let is_named = !picture.not_shown.is_empty();
                assert!(is_named || picture.pixels == whole.pixels, "{place}");
                named += usize::from(is_named);
            }
        }
    }
    assert!(named > 100, "{named}");
}

/// A gray JPEG with a restart after each row of blocks. Each of these rows is a JPEG of its own
/// first, because the encoder writes no restarts.
fn jpeg_with_restarts(width: u32, height: u32) -> Vec<u8> {
    let part = |top: u32| {
        let gray = |x: u32, y: u32| image::Luma([common::noise(x / 5, (top + y) / 2)]);
        let image = image::GrayImage::from_fn(width, 8, gray);
        let bytes = encode(&DynamicImage::from(image), ImageFormat::Jpeg);
        let segments = segments(&bytes);
        let scan = *segments.last().unwrap();
        (bytes, scan)
    };
    let (first, scan) = part(0);
    let mut head = first[..scan].to_vec();
    let size = segments(&head_with_scan(&head))
        .into_iter()
        .find(|&place| head[place + 1] == 0xc0)
        .unwrap();
    head[size + 5..size + 7].copy_from_slice(&(height as u16).to_be_bytes());
    let interval = (width.div_ceil(8) as u16).to_be_bytes();
    head.extend([0xff, 0xdd, 0, 4, interval[0], interval[1]]);
    let length = usize::from(u16::from_be_bytes([first[scan + 2], first[scan + 3]])) + 2;
    head.extend(&first[scan..scan + length]);
    for index in 0..height / 8 {
        let (bytes, scan) = part(index * 8);
        head.extend(&bytes[scan + length..bytes.len() - 2]);
        head.extend([0xff, 0xd0 + (index % 8) as u8]);
    }
    // The last restart becomes the end.
    *head.last_mut().unwrap() = 0xd9;
    head
}

fn head_with_scan(head: &[u8]) -> Vec<u8> {
    [head, &[0xff, 0xda]].concat()
}

/// After a mistake, the decoder goes on at the next restart, and shows the rows up to the cut.
#[test]
fn a_jpeg_that_is_damaged_and_cut_does_not_count_rows_that_are_there() {
    let (width, height) = (160, 400);
    let bytes = jpeg_with_restarts(width, height);
    let whole = decode(&bytes, &Request::full()).unwrap();
    assert_eq!(size(&whole), (width, height));
    let differ = |picture: &Picture| {
        let is_wrong = |y: &u32| (0..width).any(|x| at(picture, x, *y) != at(&whole, x, *y));
        (0..height).filter(is_wrong).count() as u32
    };
    let data = *segments(&bytes).last().unwrap() + 10;
    let (mut shown, mut goes_on) = (0, 0);
    for round in 0..400 {
        let place = data + round * 37 % ((bytes.len() - data) / 10);
        let end = bytes.len() * (40 + round % 57) / 100;
        let mut damaged = bytes[..end].to_vec();
        damaged[place] ^= 1 << (round % 8);
        let Ok(picture) = decode(&damaged, &Request::full().with_gaps()) else {
            continue;
        };
        let wrong = differ(&picture);
        let what = || format!("bit {} of {place}, cut at {end}", round % 8);
        assert!(at_least(&picture) <= wrong, "{}: {wrong}", what());
        assert_eq!(rows(&picture).unwrap().1, Gap::EndMissing, "{}", what());
        shown += 1;
        goes_on += usize::from(rows(&picture).unwrap().0.is_none() && wrong < height * 9 / 10);
    }
    assert!(shown > 300 && goes_on > 15, "{shown} {goes_on}");
    // Without the damage, there is still a number.
    let cut = decode(&bytes[..bytes.len() / 2], &Request::full().with_gaps()).unwrap();
    let missing = rows(&cut).unwrap().0.unwrap();
    assert!((missing - 8..=missing).contains(&at_least(&cut)));
    assert!((at_least(&cut)..=missing).contains(&differ(&cut)));
}

/// The first mistake says nothing about the rows behind it.
#[test]
fn a_jpeg_with_damage_in_its_first_rows_shows_the_others() {
    let (width, height) = (160, 400);
    let bytes = jpeg_with_restarts(width, height);
    let whole = decode(&bytes, &Request::full()).unwrap();
    let data = *segments(&bytes).last().unwrap() + 10;
    let (mut named, mut refused) = (0, 0);
    for place in data..data + 40 {
        for bit in 0..8 {
            let mut damaged = bytes.clone();
            damaged[place] ^= 1 << bit;
            let Ok(picture) = decode(&damaged, &Request::full().with_gaps()) else {
                // The wrong byte made a marker.
                refused += 1;
                continue;
            };
            let is_right = |y: &u32| (0..width).all(|x| at(&picture, x, *y) == at(&whole, x, *y));
            let right = (0..height).filter(is_right).count() as u32;
            // A wrong byte can also end the picture.
            assert!(
                right >= height - 24 || at_least(&picture) >= height - 8,
                "bit {bit} of {place}: {right} {:?}",
                picture.not_shown
            );
            named += usize::from(rows(&picture) == Some((None, Gap::Damaged)));
        }
    }
    assert!(named > 10 && refused < 10, "{named} {refused}");
    // Here nothing is left except the first bytes.
    let head = &bytes[..data + 2];
    for rest in [&[0; 5000][..], &[]] {
        let file = [head, rest, &[0xff, 0xd9]].concat();
        match decode(&file, &Request::full().with_gaps()) {
            Ok(picture) => assert!(at_least(&picture) >= height - 16, "{picture:?}"),
            Err(error) => assert!(matches!(error, Error::Damaged { .. }), "{error:?}"),
        }
    }
}

/// A JPEG of squares with 8 x 8 pixels, each of one color, and with a restart after each row of them.
/// The encoder of `image` writes no files with four colors.
fn squares(components: u8, columns: u16, rows: u16, adobe: Option<u8>) -> Vec<u8> {
    let part = |marker: u8, content: &[u8]| {
        let length = (content.len() as u16 + 2).to_be_bytes();
        [&[0xff, marker], &length[..], content].concat()
    };
    let [high, low] = (rows * 8).to_be_bytes();
    let [left, right] = (columns * 8).to_be_bytes();
    let mut size = vec![8, high, low, left, right, components];
    size.extend((1..=components).flat_map(|index| [index, 0x11, 0]));
    let mut scan = vec![components];
    scan.extend((1..=components).flat_map(|index| [index, 0]));
    scan.extend([0, 63, 0]);
    // Twelve codes with 4 bits for the lengths of the steps, and the code 0 for "no details".
    let mut lengths = vec![0; 17];
    lengths[4] = 12;
    lengths.extend(0..12);
    let mut details = vec![0; 18];
    (details[0], details[1]) = (0x10, 1);
    let mut file = vec![0xff, 0xd8];
    if let Some(transform) = adobe {
        let mark = [b"Adobe\0\x64\0\0\0\0".as_slice(), &[transform]].concat();
        file.extend(part(0xee, &mark));
    }
    file.extend(part(0xdb, &[[0].as_slice(), &[8; 64]].concat()));
    file.extend(part(0xc0, &size));
    file.extend([part(0xc4, &lengths), part(0xc4, &details)].concat());
    file.extend(part(0xdd, &columns.to_be_bytes()));
    file.extend(part(0xda, &scan));
    for row in 0..rows {
        let mut bits = String::new();
        let mut before = vec![0_i32; components.into()];
        for column in 0..columns {
            for (index, before) in before.iter_mut().enumerate() {
                let color = i32::from(common::noise(
                    u32::from(column) * 5 + index as u32,
                    row.into(),
                ));
                // Far away from the color of an empty square.
                let color = if color < 128 {
                    color / 4
                } else {
                    255 - color / 8
                } - 128;
                let step = color - *before;
                *before = color;
                let length = (32 - step.unsigned_abs().leading_zeros()) as usize;
                let number = if step < 0 {
                    step + (1 << length) - 1
                } else {
                    step
                };
                bits += &format!("{length:04b}");
                if length > 0 {
                    bits += &format!("{number:0length$b}");
                }
                bits.push('0');
            }
        }
        bits += &"1".repeat(bits.len().next_multiple_of(8) - bits.len());
        for byte in bits.as_bytes().chunks(8) {
            let byte = byte.iter().fold(0, |byte, bit| byte << 1 | (bit - b'0'));
            file.push(byte);
            if byte == 0xff {
                file.push(0);
            }
        }
        file.extend([0xff, 0xd0 + (row % 8) as u8]);
    }
    *file.last_mut().unwrap() = 0xd9;
    file
}

/// The decoder leaves another color in an empty part of each of these.
#[test]
fn the_empty_rows_of_a_jpeg_are_known_in_all_colors() {
    let kinds = [
        ("gray", 1, None),
        ("YCbCr", 3, None),
        ("RGB", 3, Some(0)),
        ("CMYK", 4, None),
        ("CMYK of Adobe", 4, Some(0)),
        ("YCCK of Adobe", 4, Some(2)),
    ];
    for (name, components, adobe) in kinds {
        let height = 320;
        let bytes = squares(components, 6, 40, adobe);
        let whole = decode(&bytes, &Request::full()).unwrap();
        assert_eq!(
            (size(&whole), &whole.not_shown[..]),
            ((48, height), &[][..]),
            "{name}"
        );
        let differ = |picture: &Picture| {
            let is_wrong = |y: &u32| (0..48).any(|x| at(picture, x, *y) != at(&whole, x, *y));
            (0..height).filter(is_wrong).count() as u32
        };
        let data = *segments(&bytes).last().unwrap() + 8 + 2 * usize::from(components);
        for part in [30, 50, 90] {
            let cut = &bytes[..data + (bytes.len() - data) * part / 100];
            let picture = decode(cut, &Request::full().with_gaps()).unwrap();
            let missing = rows(&picture).unwrap().0.unwrap();
            let wrong = differ(&picture);
            let what = format!("{name} at {part}%: {wrong} {:?}", picture.not_shown);
            assert!(
                (missing - 8..=missing).contains(&at_least(&picture)),
                "{what}"
            );
            // If only the last bits of a row are lost, the decoder does not see it.
            assert!(
                (at_least(&picture)..=missing + 8).contains(&wrong),
                "{what}"
            );
        }
        // Nothing is left behind the first bytes, or only the first rows are wrong.
        let empty = [&bytes[..data + 3], &[0xff, 0xd9]].concat();
        match decode(&empty, &Request::full().with_gaps()) {
            Ok(picture) => assert!(at_least(&picture) >= height - 8, "{name}: {picture:?}"),
            Err(error) => assert!(matches!(error, Error::Damaged { .. }), "{name}: {error:?}"),
        }
        let mut others_are_right = 0;
        for bit in 0..64 {
            let mut damaged = bytes.clone();
            damaged[data + bit / 8] ^= 1 << (bit % 8);
            if let Ok(picture) = decode(&damaged, &Request::full().with_gaps()) {
                let wrong = differ(&picture);
                assert!(at_least(&picture) <= wrong, "{name}: bit {bit}: {wrong}");
                others_are_right += usize::from(wrong <= 24);
            }
        }
        assert!(others_are_right > 32, "{name}: {others_are_right}");
    }
}

/// The mark of Adobe says whether 0 is no ink or all of it.
#[test]
fn four_colors_with_a_lost_segment_are_an_error() {
    let gaps = Request::full().with_gaps();
    let bytes = squares(4, 6, 4, Some(0));
    assert_eq!(&bytes[2..4], [0xff, 0xee]);
    for (place, wrong) in [(2, 0x7f), (3, 0xae)] {
        let mut damaged = bytes.clone();
        damaged[place] = wrong;
        // The format is known by the first three bytes, so another segment comes first.
        let damaged = common::with_segment(damaged, 0xfe, b"a comment");
        let error = decode(&damaged, &gaps).err();
        assert!(matches!(error, Some(Error::Damaged { .. })), "{error:?}");
        let info = open(&damaged).unwrap().info(0, &Stop::new());
        assert!(matches!(info, Err(Error::Damaged { .. })), "{info:?}");
    }
    // The mark is there, and something else is lost.
    let whole = decode(&bytes, &gaps).unwrap();
    let mut other = bytes.clone();
    other.splice(18..18, [1, 2, 3, 4, 5, 6]);
    let picture = decode(&other, &gaps).unwrap();
    assert_eq!(rows(&picture), Some((None, Gap::Damaged)));
    assert!(picture.pixels == whole.pixels);
}

/// Otherwise the places could fill the memory.
#[test]
fn a_jpeg_with_bytes_at_too_many_places_is_refused() {
    let image = DynamicImage::from(picture(61, 90).to_rgb8());
    let bytes = encode(&image, ImageFormat::Jpeg);
    let place = segments(&bytes)[0];
    for (count, is_shown) in [(999, true), (1002, false)] {
        let extra = [0xff, 0xfe, 0, 2, 0].repeat(count);
        let bytes = [&bytes[..place], &extra, &bytes[place..]].concat();
        let found = decode(&bytes, &Request::full().with_gaps());
        assert_eq!(found.is_ok(), is_shown, "{count}: {found:?}");
    }
}

#[test]
fn damage_is_not_called_a_missing_end() {
    let image = DynamicImage::from(picture(SMALL.0, 640).to_rgb8());
    for format in [ImageFormat::Jpeg, ImageFormat::Png] {
        let mut bytes = encode(&image, format);
        let middle = bytes.len() / 2;
        for byte in &mut bytes[middle..middle + 40] {
            *byte ^= 0x5a;
        }
        let error = decode(&bytes, &Request::full()).err();
        assert!(
            matches!(error, Some(Error::Damaged { .. })),
            "{format:?}: {error:?}"
        );
        let picture = decode(&bytes, &Request::full().with_gaps()).unwrap();
        // Rows before the damage can be wrong too, so nobody can count them.
        assert_eq!(rows(&picture), Some((None, Gap::Damaged)), "{format:?}");
        // Behind the damage, a PNG has nothing more. Its decoder also keeps some rows before it.
        let lost = at_least(&picture);
        let is_named = (300..600).contains(&lost);
        assert_eq!(is_named, format == ImageFormat::Png, "{format:?}: {lost}");
        let whole = decode(&encode(&image, format), &Request::full()).unwrap();
        assert_eq!(at(&picture, 30, 0), at(&whole, 30, 0), "{format:?}");
    }
}

#[test]
fn a_number_of_missing_rows_is_never_too_small() {
    let (width, height) = (40, 300);
    let gray = |x, y| common::noise(x / 5, y);
    let png = |most| {
        let mut info = png::Info::with_size(width, height);
        info.color_type = png::ColorType::Grayscale;
        let rows = (0..height).map(|y| {
            let row = (0..width).map(|x| gray(x, y));
            std::iter::once(0).chain(row).collect()
        });
        common::png_in_chunks(info, flate2::Compression::fast(), rows, most)
    };
    let image = image::GrayImage::from_fn(width, height, |x, y| image::Luma([gray(x, y)]));
    let image = DynamicImage::from(image);
    let files = [
        ("PNG in one chunk", png(usize::MAX)),
        ("PNG in many chunks", png(300)),
        ("JPEG", encode(&image, ImageFormat::Jpeg)),
        ("TIFF", common::packed_tiff(&image, 11)),
    ];
    for (name, bytes) in files {
        let whole = decode(&bytes, &Request::full()).unwrap();
        let (mut shown, mut numbers, mut most) = (0, 0, 0);
        for place in (60..bytes.len()).step_by(bytes.len() / 400 + 1) {
            let mut damaged = bytes.clone();
            damaged[place] ^= 0x24;
            let Ok(picture) = decode(&damaged, &Request::full().with_gaps()) else {
                continue;
            };
            let Some((missing, why)) = rows(&picture) else {
                continue;
            };
            assert_eq!(why, Gap::Damaged, "{name}: {place}");
            shown += 1;
            // The other number is never too large.
            let lost = at_least(&picture);
            most = most.max(lost);
            let empty = match name {
                "TIFF" => None,
                "JPEG" => Some([128, 128, 128, 255]),
                _ => Some([255; 4]),
            };
            if let Some(empty) = empty {
                let mut rows =
                    (height - lost..height).flat_map(|y| (0..width).map(move |x| (x, y)));
                assert!(
                    rows.all(|(x, y)| at(&picture, x, y) == empty),
                    "{name}: {place}"
                );
            }
            let Some(missing) = missing else {
                continue;
            };
            numbers += 1;
            let is_wrong = |y: &u32| (0..width).any(|x| at(&picture, x, *y) != at(&whole, x, *y));
            let wrong = (0..height).filter(is_wrong).count() as u32;
            assert!(
                wrong <= missing,
                "{name}: {place}: {wrong} rows are wrong, and not {missing}"
            );
        }
        assert!(shown > 10, "{name}: {shown}");
        assert_eq!(numbers > 0, name == "TIFF", "{name}: {numbers}");
        assert!(most > 0, "{name}");
    }
}

/// The mark at the end has two bytes. One of them stands before a cut in every 130th file.
#[test]
fn no_cut_of_a_jpeg_or_gif_is_called_damaged() {
    let image = image::RgbImage::from_fn(160, 120, |x, y| {
        image::Rgb([common::noise(x, y), common::noise(y, x), (x * y) as u8])
    });
    let image = DynamicImage::from(image);
    for format in [ImageFormat::Jpeg, ImageFormat::Gif] {
        let bytes = encode(&image, format);
        let mark = if format == ImageFormat::Jpeg {
            [0xff, 0xd9]
        } else {
            [0, 0x3b]
        };
        let mut looks = 0;
        // The data begins after the head.
        for length in 1200..bytes.len() - 2 {
            let last = &bytes[length - 2..length];
            let is_half = last[0] == mark[0] || last[1] == mark[1];
            // Both bytes are there by chance in one of 65,536 files.
            if last == mark || !is_half && !length.is_multiple_of(199) {
                continue;
            }
            looks += usize::from(is_half);
            let error = decode(&bytes[..length], &Request::full()).err();
            assert!(
                matches!(error, Some(Error::EndMissing)),
                "{format:?} at {length}: {error:?}"
            );
        }
        assert!(looks > 30, "{format:?}: {looks}");
    }
}

#[test]
fn kinds_of_jpeg_that_no_decoder_here_reads_are_not_called_damaged() {
    let bytes = encode(
        &DynamicImage::from(picture(16, 16).to_rgb8()),
        ImageFormat::Jpeg,
    );
    let head = [0xff, 0xc0, 0, 17, 8];
    let place = bytes.windows(5).position(|part| part == head).unwrap();
    let changed = |offset: usize, value: u8| {
        let mut bytes = bytes.clone();
        bytes[place + offset] = value;
        bytes
    };
    for (what, bytes) in [
        ("12 bits", changed(4, 12)),
        ("several sizes", changed(1, 0xc5)),
        ("arithmetic coding", changed(1, 0xc9)),
        // The height, which then has to come after the pixels.
        ("height", changed(6, 0)),
    ] {
        let error = decode(&bytes, &Request::full().with_gaps()).err();
        assert!(
            matches!(error, Some(Error::NotSupported { .. })),
            "{what}: {error:?}"
        );
    }
}

/// Fails at the first read or seek that touches a byte behind `good`.
struct Failing {
    bytes: Cursor<Vec<u8>>,
    good: u64,
    failures: u32,
}

#[derive(Debug, PartialEq)]
struct ArchiveChanged(u32);

impl std::fmt::Display for ArchiveChanged {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "the archive changed")
    }
}

impl std::error::Error for ArchiveChanged {}

impl Read for Failing {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        if self.bytes.position() >= self.good {
            self.failures += 1;
            return Err(io::Error::other(ArchiveChanged(self.failures)));
        }
        let most = (self.good - self.bytes.position()) as usize;
        let count = bytes.len().min(most);
        self.bytes.read(&mut bytes[..count])
    }
}

impl Seek for Failing {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.bytes.seek(to)
    }
}

#[test]
fn a_failed_read_comes_back_unchanged_from_every_reader() {
    for sample in samples() {
        for part in [0, 1, 2] {
            let length = sample.bytes.len() as u64;
            let mut input = Failing {
                bytes: Cursor::new(sample.bytes.clone()),
                good: length * part / 3,
                failures: 0,
            };
            let stop = Stop::new();
            let result =
                PictureFile::open(&mut input, Some(Format::Tga), &Limits::default(), &stop)
                    .and_then(|mut file| file.decode(&Request::within(20).with_gaps(), &stop));
            let Err(Error::Read(error)) = result else {
                panic!("{:?} {part}: {result:?}", sample.format);
            };
            // It is the first one, and nothing was read after it.
            let error = error.into_inner().unwrap().downcast::<ArchiveChanged>();
            assert_eq!(*error.unwrap(), ArchiveChanged(1), "{:?}", sample.format);
            assert_eq!(input.failures, 1, "{:?}", sample.format);
        }
    }
}

#[test]
fn a_read_that_was_interrupted_is_tried_again() {
    struct Interrupted<'a>(Cursor<&'a [u8]>, bool);
    impl Read for Interrupted<'_> {
        fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
            self.1 = !self.1;
            if self.1 {
                return Err(io::ErrorKind::Interrupted.into());
            }
            // A source can also give less than it was asked for.
            let count = bytes.len().min(7);
            self.0.read(&mut bytes[..count])
        }
    }
    impl Seek for Interrupted<'_> {
        fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
            self.0.seek(to)
        }
    }
    for sample in samples() {
        let stop = Stop::new();
        let input = Interrupted(Cursor::new(&sample.bytes), false);
        let hint = Some(Format::Tga);
        let mut file = PictureFile::open(input, hint, &Limits::default(), &stop).unwrap();
        let picture = file.decode(&Request::full(), &stop).unwrap();
        let wanted = decode(&sample.bytes, &Request::full()).unwrap();
        assert!(picture == wanted, "{:?}", sample.format);
        file.into_inner().0.rewind().unwrap();
    }
}
