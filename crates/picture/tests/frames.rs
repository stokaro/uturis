//! Animations, and files with several pages.

mod common;

use std::io::Cursor;

use common::{at, open, pages, rgba, size};
use image::{DynamicImage, Rgba, RgbaImage};
use uturis_base::{Error, Gap, LimitKind, Limits, Stop};
use uturis_picture::{Direction, Format, PictureFile, Request};

const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

fn gif() -> Vec<u8> {
    let mut bytes = Vec::new();
    let palette = [RED, GREEN, BLUE].map(|color| [color[0], color[1], color[2]]);
    let mut encoder = gif::Encoder::new(&mut bytes, 12, 8, &palette.concat()).unwrap();
    // The second frame changes only a part, and the first one stays around it.
    for (color, [left, top, width, height]) in
        [(0, [0, 0, 12, 8]), (1, [2, 2, 4, 4]), (2, [0, 0, 12, 8])]
    {
        let frame = gif::Frame {
            delay: 10,
            left,
            top,
            width,
            height,
            buffer: vec![color; usize::from(width * height)].into(),
            ..gif::Frame::default()
        };
        encoder.write_frame(&frame).unwrap();
    }
    drop(encoder);
    bytes
}

fn apng(has_own_still: bool) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, 12, 8);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_animated(3, 0).unwrap();
    encoder.set_sep_def_img(has_own_still).unwrap();
    let mut writer = encoder.write_header().unwrap();
    if has_own_still {
        writer.write_image_data(&[9; 12 * 8 * 4]).unwrap();
    }
    writer.write_image_data(&RED.repeat(12 * 8)).unwrap();
    writer.set_frame_dimension(4, 4).unwrap();
    writer.set_frame_position(2, 2).unwrap();
    writer.write_image_data(&GREEN.repeat(4 * 4)).unwrap();
    writer.set_frame_position(0, 0).unwrap();
    writer.set_frame_dimension(12, 8).unwrap();
    writer.write_image_data(&BLUE.repeat(12 * 8)).unwrap();
    writer.finish().unwrap();
    bytes
}

/// An animation out of lossless pictures.
fn webp() -> Vec<u8> {
    let chunk = |name: &[u8; 4], content: &[u8]| {
        let mut chunk = [name, &(content.len() as u32).to_le_bytes()[..], content].concat();
        chunk.resize(chunk.len().next_multiple_of(2), 0);
        chunk
    };
    let number = |value: u32| value.to_le_bytes()[..3].to_vec();
    let mut content = b"WEBP".to_vec();
    let size = [number(11), number(7)].concat();
    content.extend(chunk(b"VP8X", &[&[2, 0, 0, 0][..], &size].concat()));
    content.extend(chunk(b"ANIM", &[0; 6]));
    for (color, [x, y, width, height]) in [
        (RED, [0, 0, 12, 8]),
        (GREEN, [2, 2, 4, 4]),
        (BLUE, [0, 0, 12, 8]),
    ] {
        let still = DynamicImage::from(RgbaImage::from_pixel(width, height, Rgba(color)));
        let still = common::encode(&still, image::ImageFormat::WebP);
        let head = [x / 2, y / 2, width - 1, height - 1, 100].map(number);
        // 2 stands for a frame that is not blended with the one before it.
        let frame = [&head.concat(), &[2][..], &still[12..]].concat();
        content.extend(chunk(b"ANMF", &frame));
    }
    [b"RIFF", &(content.len() as u32).to_le_bytes()[..], &content].concat()
}

#[test]
fn every_frame_of_an_animation_can_be_chosen() {
    for (format, bytes) in [
        (Format::Gif, gif()),
        (Format::Png, apng(false)),
        (Format::WebP, webp()),
    ] {
        let stop = Stop::new();
        let mut file = open(&bytes).unwrap();
        assert_eq!((file.format(), file.frames()), (format, 3));
        assert_eq!(file.frames_gap(), None);
        // In any order. Each frame is the whole picture.
        for (frame, corner, inside) in [(2, BLUE, BLUE), (0, RED, RED), (1, RED, GREEN)] {
            let info = file.info(frame, &stop).unwrap();
            assert_eq!((info.width, info.height, info.frames), (12, 8, 3));
            let request = Request::full().of_frame(frame);
            let picture = file.decode(&request, &stop).unwrap();
            assert_eq!(size(&picture), (12, 8), "{format:?} {frame}");
            assert_eq!(at(&picture, 0, 0), corner, "{format:?} {frame}");
            assert_eq!(at(&picture, 3, 3), inside, "{format:?} {frame}");
            let small = file.decode(&Request::within(6).of_frame(frame), &stop);
            assert_eq!(size(&small.unwrap()), (6, 4));
        }
        let error = file.decode(&Request::full().of_frame(3), &stop).err();
        let expected = Error::NoSuchPage { index: 3, count: 3 };
        assert_eq!(error.unwrap().to_string(), expected.to_string());
        assert!(matches!(file.info(3, &stop), Err(Error::NoSuchPage { .. })));
    }
}

#[test]
fn a_png_can_have_a_picture_beside_its_animation() {
    let bytes = apng(true);
    let mut file = open(&bytes).unwrap();
    assert_eq!(file.frames(), 4);
    for (frame, inside) in [(0, [9; 4]), (1, RED), (2, GREEN), (3, BLUE)] {
        let request = Request::full().of_frame(frame);
        let picture = file.decode(&request, &Stop::new()).unwrap();
        assert_eq!(at(&picture, 3, 3), inside, "{frame}");
    }
}

#[test]
fn a_cut_animation_has_the_frames_before_the_cut() {
    let bytes = gif();
    // The extension with the time of the last frame.
    let last = bytes.windows(3).rposition(|part| part == [0x21, 0xf9, 4]);
    let cut = &bytes[..last.unwrap()];
    let mut file = open(cut).unwrap();
    assert_eq!(file.frames(), 2);
    assert_eq!(file.frames_gap(), Some(Gap::EndMissing));
    let request = Request::full().of_frame(1);
    let picture = file.decode(&request, &Stop::new()).unwrap();
    assert_eq!(at(&picture, 3, 3), GREEN);

    let bytes = webp();
    let mut file = open(&bytes[..bytes.len() - 4]).unwrap();
    assert_eq!(file.frames_gap(), Some(Gap::EndMissing));
    let picture = file.decode(&request, &Stop::new()).unwrap();
    assert_eq!(at(&picture, 3, 3), GREEN);
    // The head of the last frame can still be there.
    for frame in 2..file.frames() {
        let error = file.decode(&Request::full().of_frame(frame), &Stop::new());
        assert!(matches!(error, Err(Error::EndMissing)), "{error:?}");
    }
}

#[test]
fn a_frame_of_an_animation_has_the_limits_of_a_whole_picture() {
    let mut limits = Limits::default();
    limits.pixels = 95;
    for bytes in [gif(), apng(false), webp()] {
        let stop = Stop::new();
        let mut file = PictureFile::from_bytes(&bytes, None, &limits, &stop).unwrap();
        for frame in 0..2 {
            let error = file.decode(&Request::full().of_frame(frame), &stop).err();
            assert!(
                matches!(
                    error,
                    Some(Error::Limit {
                        kind: LimitKind::Pixels,
                        most: 95,
                        needed: Some(96),
                    })
                ),
                "{:?} {frame}: {error:?}",
                file.format()
            );
        }
    }
}

#[test]
fn every_page_of_a_tiff_has_its_own_head() {
    let list = [(30, 20, 10, 1), (8, 50, 90, 6), (5, 5, 200, 3)];
    let bytes = pages(&list);
    let stop = Stop::new();
    let mut file = open(&bytes).unwrap();
    assert_eq!(file.frames(), 3);
    for (index, (width, height, gray, direction)) in (0..).zip(list) {
        let info = file.info(index, &stop).unwrap();
        assert_eq!((info.width, info.height), (width, height));
        assert_eq!(Some(info.direction), Direction::from_exif(direction));
        assert_eq!((info.frames, info.bits), (3, 8));
        let request = Request::full().of_frame(index);
        let picture = file.decode(&request, &stop).unwrap();
        assert_eq!(size(&picture), info.upright_size());
        let wanted = [gray, gray, gray, 255];
        assert!(rgba(&picture).iter().all(|&found| found == wanted));
    }
    // A page over the limits is reduced from its strips, and not the first one.
    let mut limits = Limits::default();
    limits.pixels = 200;
    let mut file = PictureFile::from_bytes(&bytes, None, &limits, &stop).unwrap();
    let request = Request::within(25).of_frame(1);
    let picture = file.decode(&request, &stop).unwrap();
    assert_eq!(
        (size(&picture), at(&picture, 0, 0)),
        ((25, 4), [90, 90, 90, 255])
    );
}

/// The places of the numbers that lead from each page of a small TIFF to the next one.
fn links(bytes: &[u8]) -> Vec<usize> {
    let number = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
    let mut links = vec![4];
    loop {
        let page = number(*links.last().unwrap());
        if page == 0 {
            return links;
        }
        let entries = u16::from_le_bytes([bytes[page], bytes[page + 1]]);
        links.push(page + 2 + usize::from(entries) * 12);
    }
}

#[test]
fn a_list_of_pages_that_goes_wrong_ends_there() {
    let bytes = pages(&[(3, 2, 10, 1), (3, 2, 20, 1), (3, 2, 30, 1)]);
    let links = links(&bytes);
    let with_link = |place: u32| {
        let mut bytes = bytes.clone();
        bytes[links[2]..links[2] + 4].copy_from_slice(&place.to_le_bytes());
        bytes
    };
    let first = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
    for (place, pages, gap) in [
        (first, 2, Gap::Damaged),
        // It could also be the place of a page in a part that is missing.
        (bytes.len() as u32 + 9, 3, Gap::Damaged),
    ] {
        let bytes = with_link(place);
        let mut file = open(&bytes).unwrap();
        assert_eq!((file.frames(), file.frames_gap()), (pages, Some(gap)));
        let request = Request::full().of_frame(1);
        let picture = file.decode(&request, &Stop::new()).unwrap();
        assert_eq!(at(&picture, 0, 0), [20, 20, 20, 255]);
    }
    let mut empty = bytes.clone();
    empty[4..8].fill(0);
    assert!(matches!(open(&empty), Err(Error::Damaged { .. })));
}

/// Some programs write no place of a next page, if the entries of the last page end the file.
#[test]
fn a_tiff_can_end_after_the_last_entry_of_its_last_page() {
    let small = pages(&[(3, 2, 10, 1), (3, 2, 20, 1), (3, 2, 30, 1)]);
    let mut big = Cursor::new(Vec::new());
    let mut encoder = tiff::encoder::TiffEncoder::new_big(&mut big).unwrap();
    encoder
        .write_image::<tiff::encoder::colortype::Gray8>(3, 2, &[30; 6])
        .unwrap();
    for (bytes, frames, size) in [(small, 3, 4), (big.into_inner(), 1, 8)] {
        // The encoder puts the entries of the last page at the end, and zeros after them.
        let end = bytes.len() - size;
        assert_eq!(bytes[end..], vec![0; size]);
        let mut file = open(&bytes[..end]).unwrap();
        assert_eq!((file.frames(), file.frames_gap()), (frames, None));
        for frame in 0..frames {
            let info = file.info(frame, &Stop::new()).unwrap();
            assert_eq!((info.width, info.height), (3, 2));
            let request = Request::full().of_frame(frame);
            let picture = file.decode(&request, &Stop::new()).unwrap();
            assert_eq!(picture.not_shown, []);
            let gray = if frames == 1 {
                30
            } else {
                10 + frame as u8 * 10
            };
            assert_eq!(rgba(&picture), [[gray, gray, gray, 255]; 6]);
        }
        // One byte less is a cut file.
        let cut = open(&bytes[..end - 1]);
        let is_whole = cut.is_ok_and(|file| file.frames_gap().is_none());
        assert!(!is_whole);
    }
}

#[test]
fn a_file_with_too_many_pages_is_refused_quickly() {
    // Pages without an entry, one after the other.
    let tiff = |count: u32| {
        let mut bytes = b"II*\0\x08\0\0\0".to_vec();
        for page in 1..=count {
            let next = if page < count { 8 + page * 6 } else { 0 };
            bytes.extend([0, 0]);
            bytes.extend(next.to_le_bytes());
        }
        bytes
    };
    let file = |bytes: &[u8], limits: &Limits| {
        let input = Cursor::new(bytes.to_vec());
        PictureFile::open(input, None, limits, &Stop::new())
    };
    let usual = Limits::default();
    assert_eq!(file(&tiff(10_000), &usual).unwrap().frames(), 10_000);
    let refused = file(&tiff(10_001), &usual).err();
    let kind = LimitKind::Frames;
    assert!(
        matches!(refused, Some(Error::Limit { kind: found, most: 10_000, .. }) if found == kind),
        "{refused:?}"
    );
    let none = Limits::none();
    assert_eq!(file(&tiff(10_001), &none).unwrap().frames(), 10_001);
    let mut two = usual;
    two.frames = 2;
    for bytes in [gif(), apng(false), webp(), tiff(3)] {
        let refused = file(&bytes, &two).err();
        assert!(
            matches!(refused, Some(Error::Limit { kind: found, most: 2, .. }) if found == kind),
            "{refused:?}"
        );
    }
}
