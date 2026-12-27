//! Invented pictures for the tests.
#![allow(dead_code, reason = "each test file uses a part of it")]

use std::io::{Cursor, Write};

use flate2::write::ZlibEncoder;
use image::{DynamicImage, ImageEncoder, ImageFormat, Rgba, RgbaImage};
use tiff::encoder::{TiffEncoder, colortype};
use tiff::tags::Tag;
use uturis_base::{Limits, Result, Stop};
use uturis_picture::{Format, Info, Picture, PictureFile, Request};

#[cfg(feature = "svg")]
pub mod svg;

pub const SMALL: (u32, u32) = (61, 43);

/// A gradient with a hard edge, so that a mirrored or turned picture shows.
pub fn pixel(x: u32, y: u32) -> [u8; 4] {
    let edge = if x > 40 && y < 10 { 200 } else { 20 };
    [(x * 4) as u8, (y * 5) as u8, edge, 255]
}

pub fn picture(width: u32, height: u32) -> DynamicImage {
    DynamicImage::from(RgbaImage::from_fn(width, height, |x, y| Rgba(pixel(x, y))))
}

pub fn encode(image: &DynamicImage, format: ImageFormat) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    image.write_to(&mut bytes, format).unwrap();
    bytes.into_inner()
}

pub struct Sample {
    pub format: Format,
    pub bytes: Vec<u8>,
    /// How far a color can be from the one that was encoded.
    pub tolerance: u8,
}

/// The same picture in every format of the crate.
pub fn samples() -> Vec<Sample> {
    let image = picture(SMALL.0, SMALL.1);
    let rgb = DynamicImage::from(image.to_rgb8());
    let deep = DynamicImage::from(image.to_rgba16());
    let float = DynamicImage::from(image.to_rgb32f());
    let sample = |format, bytes, tolerance| Sample {
        format,
        bytes,
        tolerance,
    };
    let encoded = |format, of: &DynamicImage, tolerance| {
        let own = Format::from_extension(format_extension(format)).unwrap();
        sample(own, encode(of, format), tolerance)
    };
    vec![
        encoded(ImageFormat::Bmp, &rgb, 0),
        sample(Format::Dds, dds(), 0),
        encoded(ImageFormat::OpenExr, &float, 1),
        encoded(ImageFormat::Farbfeld, &deep, 0),
        encoded(ImageFormat::Gif, &rgb, 40),
        encoded(ImageFormat::Hdr, &float, 3),
        encoded(ImageFormat::Ico, &image, 0),
        encoded(ImageFormat::Jpeg, &rgb, 80),
        encoded(ImageFormat::Png, &rgb, 0),
        encoded(ImageFormat::Pnm, &rgb, 0),
        encoded(ImageFormat::Qoi, &rgb, 0),
        encoded(ImageFormat::Tga, &rgb, 0),
        sample(Format::Tiff, tiff(&rgb, 5, None), 0),
        encoded(ImageFormat::WebP, &rgb, 0),
    ]
}

fn format_extension(format: ImageFormat) -> &'static str {
    format.extensions_str()[0]
}

/// The picture of [`pixel`] cannot be a DDS without a loss, so this one is red: 64 × 44 pixels as
/// DXT1, which stores 4 × 4 pixels in 8 bytes.
pub fn dds() -> Vec<u8> {
    let mut bytes = b"DDS ".to_vec();
    let numbers = [124_u32, 0x81007, 44, 64, 16 * 11 * 8, 0, 0];
    bytes.extend(numbers.iter().flat_map(|number| number.to_le_bytes()));
    bytes.resize(76, 0);
    bytes.extend([32_u32, 4].iter().flat_map(|number| number.to_le_bytes()));
    bytes.extend(b"DXT1");
    bytes.resize(108, 0);
    bytes.extend(0x1000_u32.to_le_bytes());
    bytes.resize(128, 0);
    for _ in 0..16 * 11 {
        bytes.extend([0, 0xf8, 0, 0xf8, 0, 0, 0, 0]);
    }
    bytes
}

/// A TIFF whose lists are before the pixels, as many programs write it. A cut one keeps its head.
pub fn tiff(image: &DynamicImage, rows_per_strip: u32, direction: Option<u16>) -> Vec<u8> {
    let pixels = image.to_rgb8().into_raw();
    let strip = image.width() * 3 * rows_per_strip;
    let strips: Vec<_> = pixels.chunks(strip as usize).map(<[u8]>::to_vec).collect();
    let size = [image.width(), image.height()];
    tiff_of_strips(size, rows_per_strip, direction, 1, &strips)
}

/// A gray TIFF with Deflate, which has a checksum for each strip.
pub fn packed_tiff(image: &DynamicImage, rows_per_strip: u32) -> Vec<u8> {
    let pixels = image.to_rgb8().into_raw();
    let strips = pixels.chunks((image.width() * 3 * rows_per_strip) as usize);
    let strips = strips.map(|strip| {
        let mut stream = ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        stream.write_all(strip).unwrap();
        stream.finish().unwrap()
    });
    let size = [image.width(), image.height()];
    tiff_of_strips(size, rows_per_strip, None, 8, &strips.collect::<Vec<_>>())
}

/// `compression` is 1 for none, and 8 for Deflate.
fn tiff_of_strips(
    [width, height]: [u32; 2],
    rows_per_strip: u32,
    direction: Option<u16>,
    compression: u32,
    strips: &[Vec<u8>],
) -> Vec<u8> {
    let count = strips.len() as u32;
    let mut entries = vec![
        (256, 1, width),
        (257, 1, height),
        (258, 1, 8),
        (259, 1, compression),
        (262, 1, 2),
        (273, count, 0),
        (274, 1, direction.unwrap_or(1).into()),
        (277, 1, 3),
        (278, 1, rows_per_strip),
        (279, count, 0),
    ];
    let lists = 8 + 2 + entries.len() as u32 * 12 + 4;
    let data = lists + count * 8;
    if count > 1 {
        entries[5].2 = lists;
        entries[9].2 = lists + count * 4;
    } else {
        entries[5].2 = data;
        entries[9].2 = strips[0].len() as u32;
    }
    let mut bytes = b"II*\0\x08\0\0\0".to_vec();
    bytes.extend((entries.len() as u16).to_le_bytes());
    for (tag, count, value) in entries {
        bytes.extend((tag as u16).to_le_bytes());
        bytes.extend(4_u16.to_le_bytes());
        bytes.extend(u32::to_le_bytes(count));
        bytes.extend(u32::to_le_bytes(value));
    }
    bytes.extend([0; 4]);
    let mut place = data;
    for strip in strips {
        bytes.extend(place.to_le_bytes());
        place += strip.len() as u32;
    }
    for strip in strips {
        bytes.extend((strip.len() as u32).to_le_bytes());
    }
    bytes.extend(strips.concat());
    bytes
}

/// EXIF data with a direction and, if `dpi` is not 0, a resolution.
pub fn exif(direction: u16, dpi: u32) -> Vec<u8> {
    let mut bytes = b"MM\0*\0\0\0\x08".to_vec();
    let count = if dpi > 0 { 4_u16 } else { 1 };
    let after = 8 + 2 + u32::from(count) * 12 + 4;
    let mut entry = |tag: u16, kind: u16, value: [u8; 4]| {
        if bytes.len() == 8 {
            bytes.extend(count.to_be_bytes());
        }
        bytes.extend(tag.to_be_bytes());
        bytes.extend(kind.to_be_bytes());
        bytes.extend(1_u32.to_be_bytes());
        bytes.extend(value);
    };
    let short = |value: u16| [value.to_be_bytes(), [0, 0]].concat().try_into().unwrap();
    entry(0x112, 3, short(direction));
    if dpi > 0 {
        entry(282, 5, after.to_be_bytes());
        entry(283, 5, after.to_be_bytes());
        entry(296, 3, short(2));
    }
    bytes.extend([0; 4]);
    bytes.extend((dpi * 10).to_be_bytes());
    bytes.extend(10_u32.to_be_bytes());
    bytes
}

/// Puts a segment behind the first marker of a JPEG.
pub fn with_segment(mut jpeg: Vec<u8>, marker: u8, content: &[u8]) -> Vec<u8> {
    let length = u16::try_from(content.len() + 2).unwrap().to_be_bytes();
    let head = [0xff, marker, length[0], length[1]];
    jpeg.splice(2..2, head.into_iter().chain(content.iter().copied()));
    jpeg
}

pub fn jpeg_with_exif(image: &DynamicImage, exif: &[u8]) -> Vec<u8> {
    let jpeg = encode(&DynamicImage::from(image.to_rgb8()), ImageFormat::Jpeg);
    with_segment(jpeg, 0xe1, &[b"Exif\0\0", exif].concat())
}

pub fn png_with_exif(image: &DynamicImage, exif: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut encoder = image::codecs::png::PngEncoder::new(&mut bytes);
    encoder.set_exif_metadata(exif.to_vec()).unwrap();
    image.write_with_encoder(encoder).unwrap();
    bytes
}

/// A lossless WebP with a chunk for EXIF data.
pub fn webp_with_exif(image: &DynamicImage, exif: &[u8]) -> Vec<u8> {
    let simple = encode(image, ImageFormat::WebP);
    let mut content = b"WEBPVP8X\x0a\0\0\0\x18\0\0\0".to_vec();
    content.extend(&(image.width() - 1).to_le_bytes()[..3]);
    content.extend(&(image.height() - 1).to_le_bytes()[..3]);
    content.extend(&simple[12..]);
    content.extend(b"EXIF");
    content.extend((exif.len() as u32).to_le_bytes());
    content.extend(exif);
    content.resize(content.len().next_multiple_of(2), 0);
    [b"RIFF", &(content.len() as u32).to_le_bytes()[..], &content].concat()
}

/// A large picture that needs little memory to be made: two halves, with noise in some places.
pub struct Large {
    pub width: u32,
    pub height: u32,
}

impl Large {
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 3] {
        let noise = (x.wrapping_mul(0x9e37_79b1) ^ y.wrapping_mul(0x85eb_ca6b)).rotate_left(13);
        let is_noisy = (x / 16 + y / 16).is_multiple_of(16);
        let noise = if is_noisy { (noise >> 29) as u8 } else { 3 };
        if x < self.width / 2 {
            [220 + noise, 80 + noise, 30]
        } else {
            [30, 80 + noise, 220 + noise]
        }
    }

    fn row(&self, y: u32) -> Vec<u8> {
        (0..self.width).flat_map(|x| self.pixel(x, y)).collect()
    }

    pub fn jpeg(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 90)
            .encode_image(self)
            .unwrap();
        bytes
    }

    pub fn png(&self) -> Vec<u8> {
        let mut info = png::Info::with_size(self.width, self.height);
        info.color_type = png::ColorType::Rgb;
        let rows = (0..self.height).map(|y| {
            // Each byte is the distance to the pixel before it.
            let row = self.row(y);
            let mut filtered = vec![1];
            filtered.extend(&row[..3]);
            let distances = row[3..].iter().zip(&row);
            filtered.extend(distances.map(|(byte, before)| byte.wrapping_sub(*before)));
            filtered
        });
        png_of_rows(info, flate2::Compression::fast(), rows)
    }

    pub fn tiff(&self) -> Vec<u8> {
        let strips = (0..self.height).step_by(16).map(|y| {
            let mut stream = ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
            for y in y..self.height.min(y + 16) {
                stream.write_all(&self.row(y)).unwrap();
            }
            stream.finish().unwrap()
        });
        let strips: Vec<_> = strips.collect();
        tiff_of_strips([self.width, self.height], 16, None, 8, &strips)
    }
}

impl image::GenericImageView for Large {
    type Pixel = image::Rgb<u8>;

    fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    fn get_pixel(&self, x: u32, y: u32) -> Self::Pixel {
        image::Rgb(Large::pixel(self, x, y))
    }
}

/// A gray scan of a page: white with dark lines.
pub fn scan(x: u32, y: u32) -> u8 {
    if (y / 60).is_multiple_of(3) && !(x / 9).is_multiple_of(5) {
        30
    } else {
        250
    }
}

/// The scan with 8 bits for each pixel.
pub fn gray_png(width: u32, height: u32) -> Vec<u8> {
    let mut info = png::Info::with_size(width, height);
    info.color_type = png::ColorType::Grayscale;
    let rows = (0..height).map(|y| {
        let row = (0..width).map(|x| scan(x, y));
        std::iter::once(0).chain(row).collect()
    });
    png_of_rows(info, flate2::Compression::fast(), rows)
}

/// The scan in black and white, eight pixels in a byte, in strips of 64 rows.
pub fn black_and_white_tiff(width: u32, height: u32) -> Vec<u8> {
    let row = |y| {
        (0..width.div_ceil(8)).map(move |byte| {
            (0..8).fold(0, |bits, bit| {
                bits << 1 | u8::from(scan(byte * 8 + bit, y) > 128)
            })
        })
    };
    let strips = (0..height).step_by(64).map(|y| {
        let mut stream = ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        for y in y..height.min(y + 64) {
            stream.write_all(&row(y).collect::<Vec<u8>>()).unwrap();
        }
        stream.finish().unwrap()
    });
    let mut tiff = tiff_of_strips([width, height], 64, None, 8, &strips.collect::<Vec<_>>());
    // One sample of one bit, and 1 for white.
    for (tag, value) in [(258_u16, 1_u8), (262, 1), (277, 1)] {
        let entry = [&tag.to_le_bytes()[..], &[4, 0, 1, 0, 0, 0]].concat();
        let place = tiff.windows(8).position(|part| part == entry).unwrap() + 8;
        tiff[place] = value;
    }
    tiff
}

/// A PNG in black with one bit for each pixel.
pub fn black_png(side: u32) -> Vec<u8> {
    let mut info = png::Info::with_size(side, side);
    info.color_type = png::ColorType::Grayscale;
    info.bit_depth = png::BitDepth::One;
    let row = vec![0; 1 + side.div_ceil(8) as usize];
    let rows = (0..side).map(|_| row.clone());
    png_of_rows(info, flate2::Compression::best(), rows)
}

/// A PNG with 16 bits and alpha, half transparent in one color.
pub fn clear_png(side: u32) -> Vec<u8> {
    let mut info = png::Info::with_size(side, side);
    info.color_type = png::ColorType::Rgba;
    info.bit_depth = png::BitDepth::Sixteen;
    let mut row = vec![0];
    row.extend([200, 0, 90, 0, 30, 0, 128, 0].repeat(side as usize));
    let rows = (0..side).map(|_| row.clone());
    png_of_rows(info, flate2::Compression::fast(), rows)
}

/// The rows begin with the byte for their filter.
fn png_of_rows(
    info: png::Info<'_>,
    compression: flate2::Compression,
    rows: impl Iterator<Item = Vec<u8>>,
) -> Vec<u8> {
    png_in_chunks(info, compression, rows, usize::MAX)
}

/// A chunk of data has at most `most` bytes, and each one has its own checksum.
pub fn png_in_chunks(
    info: png::Info<'_>,
    compression: flate2::Compression,
    rows: impl Iterator<Item = Vec<u8>>,
    most: usize,
) -> Vec<u8> {
    let mut stream = ZlibEncoder::new(Vec::new(), compression);
    for row in rows {
        stream.write_all(&row).unwrap();
    }
    let mut bytes = Vec::new();
    let encoder = png::Encoder::with_info(&mut bytes, info).unwrap();
    let mut writer = encoder.write_header().unwrap();
    for part in stream.finish().unwrap().chunks(most) {
        writer.write_chunk(png::chunk::IDAT, part).unwrap();
    }
    writer.finish().unwrap();
    bytes
}

/// Gray values that nobody can guess, for files whose data has no pattern.
pub fn noise(x: u32, y: u32) -> u8 {
    let mixed =
        (x.wrapping_mul(0x9e37_79b1) ^ y.wrapping_mul(0x85eb_ca6b)).wrapping_mul(0xc2b2_ae35);
    (mixed >> 24) as u8
}

/// A TIFF that is not packed, with these entries and one strip for all rows. If each color is stored
/// alone, there is a strip for each of them.
pub fn raw_tiff([width, height]: [u32; 2], entries: &[(u16, u32)], strips: &[Vec<u8>]) -> Vec<u8> {
    let count = strips.len() as u32;
    let mut entries: Vec<(u16, u32, u32)> = entries
        .iter()
        .map(|(tag, value)| (*tag, 1, *value))
        .collect();
    entries.extend([(256, 1, width), (257, 1, height), (278, 1, height)]);
    // Head, list, places and lengths of the strips, and then the strips.
    let lists = 8 + 2 + (entries.len() as u32 + 2) * 12 + 4;
    let mut place = lists + count * 8;
    let mut numbers = Vec::new();
    for strip in strips {
        numbers.push(place);
        place += strip.len() as u32;
    }
    numbers.extend(strips.iter().map(|strip| strip.len() as u32));
    let (places, lengths) = match count {
        1 => (numbers[0], numbers[1]),
        _ => (lists, lists + count * 4),
    };
    entries.extend([(273, count, places), (279, count, lengths)]);
    entries.sort_unstable();
    let mut bytes = b"II*\0\x08\0\0\0".to_vec();
    bytes.extend((entries.len() as u16).to_le_bytes());
    for (tag, count, value) in entries {
        bytes.extend(tag.to_le_bytes());
        // The decoder wants a short number for the kind of a number that is no color.
        bytes.extend([if tag == 338 { 3 } else { 4 }, 0]);
        bytes.extend(count.to_le_bytes());
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend([0; 4]);
    bytes.extend(numbers.into_iter().flat_map(u32::to_le_bytes));
    bytes.extend(strips.concat());
    bytes
}

/// The rounded size of a smaller picture.
pub fn small_size([width, height]: [u32; 2], side: u32) -> [u32; 2] {
    let longest = f64::from(width.max(height));
    [width, height].map(|length| {
        let length = f64::from(length) * f64::from(side) / longest;
        (length.round() as u32).max(1)
    })
}

/// The sums of the numbers at each place of a smaller picture. The last sum is that of the pixels.
pub fn sums<const N: usize>(
    [width, height]: [u32; 2],
    side: u32,
    numbers: impl Fn(u32, u32) -> [u128; N],
) -> Vec<([u128; N], u128)> {
    let small = small_size([width, height], side);
    let mut sums = vec![([0; N], 0); (small[0] * small[1]) as usize];
    for y in 0..height {
        for x in 0..width {
            let place = y * small[1] / height * small[0] + x * small[0] / width;
            let (sums, count) = &mut sums[place as usize];
            for (sum, number) in sums.iter_mut().zip(numbers(x, y)) {
                *sum += number;
            }
            *count += 1;
        }
    }
    sums
}

/// Limits that a picture of this size is over, so that it is made smaller while it is read.
pub fn in_parts([width, height]: [u32; 2]) -> Limits {
    let mut limits = Limits::default();
    limits.pixels = u64::from(width * height) - 1;
    limits
}

/// A picture that is stored like this, after a program turned it.
pub fn turned(stored: impl Into<DynamicImage>, number: u16) -> DynamicImage {
    let mut image = stored.into();
    image.apply_orientation(image::metadata::Orientation::from_exif(number as u8).unwrap());
    image
}

/// A TIFF in RGB whose one strip has all rows.
pub fn one_strip_tiff(width: u32, height: u32) -> Vec<u8> {
    let mut stream = ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    let row = vec![90; width as usize * 3];
    for _ in 0..height {
        stream.write_all(&row).unwrap();
    }
    tiff_of_strips(
        [width, height],
        height,
        None,
        8,
        &[stream.finish().unwrap()],
    )
}

/// A fax of group 4 with one strip.
pub fn fax_tiff(width: u32, height: u32, data: Vec<u8>) -> Vec<u8> {
    let mut tiff = tiff_of_strips([width, height], height, None, 4, &[data]);
    for (tag, value) in [(258_u16, 1_u8), (262, 0), (277, 1)] {
        let entry = [&tag.to_le_bytes()[..], &[4, 0, 1, 0, 0, 0]].concat();
        let place = tiff.windows(8).position(|part| part == entry).unwrap() + 8;
        tiff[place] = value;
    }
    tiff
}

/// A PNG in RGB with rows that hold nothing.
pub fn long_png(width: u32, height: u32) -> Vec<u8> {
    let mut info = png::Info::with_size(width, height);
    info.color_type = png::ColorType::Rgb;
    let row = vec![0; 1 + width as usize * 3];
    let rows = (0..height).map(|_| row.clone());
    png_of_rows(info, flate2::Compression::fast(), rows)
}

/// A gray TIFF with one pixel in each row, and one row in each strip.
pub fn tiff_with_strips(count: u32) -> Vec<u8> {
    let strips = vec![vec![7]; count as usize];
    let mut tiff = tiff_of_strips([1, count], 1, None, 1, &strips);
    for (tag, value) in [(262_u16, 1_u8), (277, 1)] {
        let entry = [&tag.to_le_bytes()[..], &[4, 0, 1, 0, 0, 0]].concat();
        let place = tiff.windows(8).position(|part| part == entry).unwrap() + 8;
        tiff[place] = value;
    }
    tiff
}

/// A TIFF whose pages have different sizes, all in one color.
pub fn pages(pages: &[(u32, u32, u8, u16)]) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    let mut encoder = TiffEncoder::new(&mut bytes).unwrap();
    for &(width, height, gray, direction) in pages {
        let mut image = encoder
            .new_image::<colortype::Gray8>(width, height)
            .unwrap();
        image
            .encoder()
            .write_tag(Tag::Orientation, direction)
            .unwrap();
        image
            .write_data(&vec![gray; (width * height) as usize])
            .unwrap();
    }
    bytes.into_inner()
}

pub fn open(bytes: &[u8]) -> Result<PictureFile<Cursor<&[u8]>>> {
    PictureFile::from_bytes(bytes, None, &Limits::default(), &Stop::new())
}

pub fn info(bytes: &[u8]) -> Info {
    open(bytes).unwrap().info(0, &Stop::new()).unwrap()
}

pub fn decode(bytes: &[u8], request: &Request) -> Result<Picture> {
    decode_with(bytes, request, &Limits::default())
}

pub fn decode_with(bytes: &[u8], request: &Request, limits: &Limits) -> Result<Picture> {
    let stop = Stop::new();
    // The hint does nothing for the other formats.
    PictureFile::from_bytes(bytes, Some(Format::Tga), limits, &stop)?.decode(request, &stop)
}

pub fn size(picture: &Picture) -> (u32, u32) {
    (picture.width, picture.height)
}

pub fn at(picture: &Picture, x: u32, y: u32) -> [u8; 4] {
    let at = (y * picture.width + x) as usize * picture.pixels.channels();
    match picture.pixels.as_bytes()[at..][..picture.pixels.channels()] {
        [gray] => [gray, gray, gray, 255],
        [red, green, blue] => [red, green, blue, 255],
        [red, green, blue, alpha] => [red, green, blue, alpha],
        _ => panic!("{picture:?}"),
    }
}

pub fn rgba(picture: &Picture) -> Vec<[u8; 4]> {
    picture.pixels.clone().into_rgba().as_chunks().0.to_vec()
}

pub fn is_near(one: [u8; 4], other: [u8; 4], tolerance: u8) -> bool {
    one.into_iter()
        .zip(other)
        .all(|(one, other)| one.abs_diff(other) <= tolerance)
}
