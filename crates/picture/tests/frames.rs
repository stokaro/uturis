//! Animations, and files with several pages.

mod common;

use std::io::{self, Cursor, Read, Seek, SeekFrom};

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

/// An animation out of lossless pictures. Each frame takes the place of what was there.
fn webp() -> Vec<u8> {
    let part = |color, area| Part {
        color,
        area,
        is_mixed: false,
        is_cleared: false,
    };
    webp_of(&[
        part(RED, [0, 0, 12, 8]),
        part(GREEN, [2, 2, 4, 4]),
        part(BLUE, [0, 0, 12, 8]),
    ])
}

fn webp_of(parts: &[Part]) -> Vec<u8> {
    let chunk = |name: &[u8; 4], content: &[u8]| {
        let mut chunk = [name, &(content.len() as u32).to_le_bytes()[..], content].concat();
        chunk.resize(chunk.len().next_multiple_of(2), 0);
        chunk
    };
    let number = |value: u32| value.to_le_bytes()[..3].to_vec();
    let mut content = b"WEBP".to_vec();
    let size = [number(11), number(7)].concat();
    // An animation with alpha.
    content.extend(chunk(b"VP8X", &[&[0x12, 0, 0, 0][..], &size].concat()));
    content.extend(chunk(b"ANIM", &[0; 6]));
    for part in parts {
        let [x, y, width, height] = part.area;
        let still = DynamicImage::from(RgbaImage::from_pixel(width, height, Rgba(part.color)));
        let still = common::encode(&still, image::ImageFormat::WebP);
        let head = [x / 2, y / 2, width - 1, height - 1, 100].map(number);
        let flags = u8::from(!part.is_mixed) << 1 | u8::from(part.is_cleared);
        let frame = [&head.concat(), &[flags][..], &still[12..]].concat();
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

/// Has a limit for the bytes that it gives, and then an error of its own.
struct Tired(Cursor<Vec<u8>>, usize);

impl Read for Tired {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        let count = bytes.len().min(16).min(self.1);
        if count == 0 {
            return Err(io::Error::other("the archive is closed"));
        }
        self.1 -= count;
        self.0.read(&mut bytes[..count])
    }
}

impl Seek for Tired {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.0.seek(to)
    }
}

#[test]
fn a_read_that_fails_in_a_later_frame_comes_back_unchanged() {
    for bytes in [gif(), apng(false), webp(), pages(&[(9, 9, 1, 1); 3])] {
        let mut failures = 0;
        for reads in (32..bytes.len() * 8).step_by(48) {
            let input = Tired(Cursor::new(bytes.clone()), reads);
            let stop = Stop::new();
            let picture = PictureFile::open(input, None, &Limits::default(), &stop)
                .and_then(|mut file| file.decode(&Request::full().of_frame(2), &stop));
            if let Err(error) = picture {
                let Error::Read(error) = error else {
                    panic!("{reads}: {error:?}");
                };
                assert_eq!(error.to_string(), "the archive is closed", "{reads}");
                failures += 1;
            }
        }
        assert!(failures > 5, "{failures}");
    }
}

#[test]
fn a_cut_apng_has_only_the_frames_that_are_there() {
    for has_own_still in [false, true] {
        let bytes = apng(has_own_still);
        let still = u32::from(has_own_still);
        let heads: Vec<usize> = (0..bytes.len() - 4)
            .filter(|place| &bytes[*place..place + 4] == b"fcTL")
            .collect();
        assert_eq!(heads.len(), 3);
        // Before the head of the last frame.
        let cut = &bytes[..heads[2] - 4];
        let mut file = open(cut).unwrap();
        assert_eq!(file.frames(), 2 + still);
        assert_eq!(file.frames_gap(), Some(Gap::EndMissing));
        let request = Request::full().of_frame(1 + still);
        let picture = file.decode(&request, &Stop::new()).unwrap();
        assert_eq!(at(&picture, 3, 3), GREEN);
        assert_eq!(open(&bytes).unwrap().frames_gap(), None);

        // The head names more frames than there are, and the file has its end.
        let mut wrong = bytes.clone();
        let control = wrong.windows(4).position(|name| name == b"acTL").unwrap();
        wrong[control + 7] = 9;
        let checksum = flate2::Crc::new();
        let checksum = {
            let mut sum = checksum;
            sum.update(&wrong[control..control + 12]);
            sum.sum()
        };
        wrong[control + 12..control + 16].copy_from_slice(&checksum.to_be_bytes());
        let file = open(&wrong).unwrap();
        assert_eq!(
            (file.frames(), file.frames_gap()),
            (3 + still, Some(Gap::Damaged))
        );
    }
}

/// One frame of an animated WebP: its color, its place and size, whether it is mixed with what is
/// there, and whether its place is cleared after it was shown.
#[derive(Clone, Copy, Debug)]
struct Part {
    color: [u8; 4],
    area: [u32; 4],
    is_mixed: bool,
    is_cleared: bool,
}

/// What a viewer shows after each frame.
fn shown(parts: &[Part]) -> Vec<RgbaImage> {
    let mut canvas = RgbaImage::new(12, 8);
    let mut frames = Vec::new();
    for part in parts {
        let [left, top, width, height] = part.area;
        let places = || (top..top + height).flat_map(|y| (left..left + width).map(move |x| (x, y)));
        for (x, y) in places() {
            let old = canvas.get_pixel(x, y).0.map(f64::from);
            let new = part.color.map(f64::from);
            let (over, under) = (new[3] / 255.0, old[3] / 255.0 * (1.0 - new[3] / 255.0));
            let alpha = over + under;
            let mix = |index: usize| {
                let sum = new[index] * over + old[index] * under;
                if alpha > 0.0 {
                    (sum / alpha).round() as u8
                } else {
                    0
                }
            };
            let mixed = [mix(0), mix(1), mix(2), (alpha * 255.0).round() as u8];
            let pixel = if part.is_mixed { mixed } else { part.color };
            canvas.put_pixel(x, y, Rgba(pixel));
        }
        frames.push(canvas.clone());
        if part.is_cleared {
            for (x, y) in places() {
                canvas.put_pixel(x, y, Rgba([0; 4]));
            }
        }
    }
    frames
}

#[test]
fn a_frame_of_a_webp_is_cleared_if_the_file_says_so() {
    let half = [0, 200, 100, 128];
    for flags in 0..64 {
        let part = |index: u32, color, area| Part {
            color,
            area,
            is_mixed: flags >> index & 1 == 1,
            is_cleared: flags >> (index + 3) & 1 == 1,
        };
        let parts = [
            part(0, RED, [0, 0, 6, 4]),
            part(1, half, [4, 2, 6, 4]),
            part(2, BLUE, [2, 4, 4, 4]),
        ];
        // The last frame shows what is left of the others.
        let last = Part {
            is_mixed: true,
            ..part(0, half, [0, 0, 2, 2])
        };
        let parts = [parts[0], parts[1], parts[2], last];
        let bytes = webp_of(&parts);
        let mut file = open(&bytes).unwrap();
        for (frame, wanted) in (0..).zip(shown(&parts)) {
            let request = Request::full().of_frame(frame);
            let picture = file.decode(&request, &Stop::new()).unwrap();
            for (x, y, wanted) in wanted.enumerate_pixels() {
                let found = at(&picture, x, y);
                // A pixel without alpha has no color.
                let is_same =
                    found[3] == 0 && wanted[3] == 0 || common::is_near(found, wanted.0, 2);
                assert!(
                    is_same,
                    "{flags:b}, frame {frame}, {x} {y}: {found:?} and not {wanted:?}"
                );
            }
        }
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
