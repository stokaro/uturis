use std::io::{BufRead, Seek};
use std::ops::Range;

use image::{DynamicImage, GrayAlphaImage, GrayImage, RgbImage, RgbaImage};
use uturis_base::{Error, Instead, LimitKind, Limits, Result, Source, Stop};
use zune_jpeg::zune_core::{colorspace::ColorSpace, options::DecoderOptions};
use zune_jpeg::{ImageInfo, JpegDecoder, JpegScale, errors::DecodeErrors};

use crate::info::{Channels, Direction, Info, JpegInfo, Profile, Resolution};
use crate::overlay::{Input, Overlay};
use crate::pixels::{Decoded, Note, allow_gap, check_result, check_whole, filled, limit};
use crate::reduce::Alpha;
use crate::{Format, Size, exif};

const WORK_OVERHEAD: u64 = 8 * 1024 * 1024;
const MCU_ALIGNMENT: u64 = 32;
/// A longer JPEG is decoded in a smaller size if the caller does not want the full one.
const MOST_WHOLE_SIDE: u32 = 16_384;
const SCALES: [JpegScale; 7] = [
    JpegScale::Eighth,
    JpegScale::Quarter,
    JpegScale::ThreeEighths,
    JpegScale::Half,
    JpegScale::FiveEighths,
    JpegScale::ThreeQuarters,
    JpegScale::SevenEighths,
];

/// No real file has bytes without a meaning at so many places.
const MOST_FILLED: usize = 1000;
/// A segment that says something about the picture is longer.
const SHORT: u64 = 5;

/// Memory for the decoder's sample planes, scan coefficients (when needed), and packed output.
fn most_work(limits: &Limits) -> u64 {
    limits.decoder_bytes.saturating_mul(2)
}

pub(crate) fn info(source: &mut Source<'_>, frames: u32, limits: &Limits) -> Result<Info> {
    let info = read_info(source, frames, limits);
    source.settle(info)
}

fn read_info(source: &mut Source<'_>, frames: u32, limits: &Limits) -> Result<Info> {
    let mut scan = Scan::default();
    scan.read(source.restart(), Until::Pixels, most_work(limits))?;
    let head = scan.head()?;
    let stop = source.stop();
    let input = Overlay::new(source, Default::default(), &[]).fill(&scan.filled);
    let mut source = Source::new(input, stop);
    let mut decoder = decoder(&mut source, false);
    decoder.decode_headers().map_err(decode_error)?;
    let exif = decoder.exif().map(Vec::as_slice);
    Ok(Info {
        format: Format::Jpeg,
        width: head.width.into(),
        height: head.height.into(),
        frames,
        direction: Direction::from_chunk(exif),
        resolution: scan.resolution.or_else(|| exif::resolution(exif?)),
        channels: match head.components {
            1 | 2 => Channels::Gray,
            4 => Channels::Cmyk,
            _ => Channels::Rgb,
        },
        bits: head.bits,
        profile: decoder.icc_profile().map(Profile::Icc),
        jpeg: Some(JpegInfo {
            components: head.components,
            is_lossless: head.marker == 0xc3,
            adobe_transform: scan.adobe_transform,
        }),
    })
}

/// Decodes the picture whole, or smaller if it is too large for that.
pub(crate) fn decode(
    input: &mut dyn Input,
    size: Size,
    limits: &Limits,
    may_have_gaps: bool,
    stop: &Stop,
) -> Result<Decoded> {
    let mut source = Source::new(&mut *input, stop);
    let mut scan = Scan::default();
    let read = scan.read(&mut source, Until::End, most_work(limits));
    let mut is_cut = false;
    if let Err(error) = source.settle(read) {
        allow_gap(error, may_have_gaps)?;
        is_cut = true;
    }
    drop(source);
    let head = scan.head()?;

    // Some programs forget the last marker. With it, the decoder can say whether all rows are there.
    let end: &[u8] = if is_cut { &[0xff, 0xd9] } else { &[] };
    let overlay = Overlay::new(&mut *input, Default::default(), end).fill(&scan.filled);
    let mut source = Source::new(overlay, stop);
    let (decoded, rest) = decode_with(&mut source, &scan, size, limits, true);
    let missing = rest.filter(|rest| rest.is_end).map(|rest| rest.rows);
    match source.settle(decoded) {
        Ok(decoded) if !is_cut && !scan.has_lost_bytes => return Ok(decoded),
        Ok(decoded) if !is_cut => {
            let error = Error::damaged("some bytes of the JPEG are at a wrong place");
            allow_gap(error, may_have_gaps)?;
            return Ok(with_note(decoded, None, 0));
        }
        Ok(decoded) if missing == Some(0) => return Ok(with_note(decoded, missing, 0)),
        // The passes that are there have a value for each pixel, but some passes can be missing.
        Ok(_) => {}
        Err(error) => allow_gap(error, may_have_gaps)?,
    }
    let nothing = || Error::damaged("no row of the JPEG can be read");
    if missing == Some(head.height.into()) {
        return Err(nothing());
    }
    drop(source);
    // The decoder now fills what it cannot read with gray.
    let overlay = Overlay::new(&mut *input, Default::default(), &[]).fill(&scan.filled);
    let mut source = Source::new(overlay, stop);
    let (decoded, empty) = decode_with(&mut source, &scan, size, limits, false);
    let decoded = source.settle(decoded)?;
    // After a mistake, all rows behind it can be right, or none is.
    let empty = empty.map_or(0, |rest| rest.rows);
    if empty == decoded.image.height() {
        return Err(nothing());
    }
    let at_least = rest.map_or(0, |rest| rest.rows.min(empty));
    Ok(with_note(decoded, missing, at_least))
}

/// The rows at the end that have only a color that the decoder gives for a part without data.
fn empty_rows(output: &[u8], row: usize, colors: &[u8]) -> u32 {
    let is_empty = |row: &&[u8]| {
        let color = row[0];
        colors.contains(&color) && row.iter().all(|&byte| byte == color)
    };
    output.rchunks_exact(row).take_while(is_empty).count() as u32
}

/// Whether all rows are there if the last two bytes are the last marker. In the middle of the data,
/// one byte of it is there by chance in one of 130 files.
pub(crate) fn has_all_rows(source: &mut Source<'_>, size: u64, limits: &Limits) -> Result<bool> {
    let stop = source.stop();
    let end = (size.saturating_sub(2), vec![0xff, 0xd9]);
    let mut whole = Source::new(Overlay::new(&mut *source, end.clone(), &[]), stop);
    let mut scan = Scan::default();
    let read = scan.read(&mut whole, Until::End, most_work(limits));
    let read = whole.settle(read);
    drop(whole);
    let decoded = read.and_then(|()| {
        let overlay = Overlay::new(&mut *source, end, &[]).fill(&scan.filled);
        let mut whole = Source::new(overlay, stop);
        let decoded = decode_with(&mut whole, &scan, Size::Within(1), limits, true).0;
        whole.settle(decoded)
    });
    // The source that failed is the one below.
    source.settle(Ok(()))?;
    match decoded {
        Err(error @ (Error::Stopped | Error::OutOfTime)) => Err(error),
        // A picture that is too large for this look is one more case of doubt.
        Err(Error::EndMissing | Error::Damaged { .. }) => Ok(false),
        _ => Ok(true),
    }
}

fn with_note(mut decoded: Decoded, missing: Option<u32>, at_least: u32) -> Decoded {
    decoded.notes.push(Note::Rows {
        missing,
        at_least,
        why: None,
        instead: Instead::Gray,
    });
    decoded
}

/// The rows at the end that are not decoded.
#[derive(Clone, Copy)]
struct Rest {
    rows: u32,
    /// Whether a strict decoder found no more data there. After another problem, one that is not
    /// strict goes on, and a part of these rows is there after all.
    is_end: bool,
}

/// `is_strict` makes an error of missing or damaged data. The rest is there if the decoder can tell.
/// Without `is_strict`, it has the rows that are empty.
fn decode_with(
    source: &mut Source<'_>,
    scan: &Scan,
    size: Size,
    limits: &Limits,
    is_strict: bool,
) -> (Result<Decoded>, Option<Rest>) {
    let mut rest = None;
    let decoded = decode_rows(source, scan, size, limits, is_strict, &mut rest);
    (decoded, rest)
}

fn decode_rows(
    source: &mut Source<'_>,
    scan: &Scan,
    size: Size,
    limits: &Limits,
    is_strict: bool,
    rest: &mut Option<Rest>,
) -> Result<Decoded> {
    let stop = source.stop().clone();
    let mut decoder = decoder(source, is_strict);
    decoder.decode_headers().map_err(decode_error)?;
    let info = decoder
        .info()
        .ok_or_else(|| Error::damaged("the JPEG has no size"))?;
    let output_color = match decoder.input_colorspace() {
        Some(color @ (ColorSpace::Luma | ColorSpace::LumaA | ColorSpace::RGBA)) => color,
        // The decoder makes RGB out of CMYK as if 255 stands for no ink. This is true only for a
        // file with the mark of Adobe. So the others come as they are.
        Some(ColorSpace::CMYK) if scan.adobe_transform.is_none() => ColorSpace::CMYK,
        _ => ColorSpace::RGB,
    };
    decoder.set_options(decoder.options().jpeg_set_out_colorspace(output_color));
    let plan = Plan::new(&mut decoder, &info, scan, size, limits)?;
    let height = u32::from(info.height);
    let components = info.components;
    drop(info);

    let mut output = filled(0, plan.packed as u64, limits, &stop)?;
    let result = match plan.scale {
        Some(scale) => decoder.decode_scaled_into(scale, &mut output),
        None => decoder.decode_into(&mut output),
    };
    // A picture in several passes gets better with each one, so no row is ready before the end.
    let has_one_pass = decoder.buffers_all_coefficients() == Some(false);
    if let Err(error) = result {
        if plan.scale.is_none() && has_one_pass {
            *rest = decoder.decoded_scanlines().map(|rows| Rest {
                rows: height.saturating_sub(rows as u32),
                is_end: matches!(error, DecodeErrors::ExhaustedData),
            });
        }
        return Err(decode_error(error));
    }
    if is_strict {
        *rest = has_one_pass.then_some(Rest {
            rows: 0,
            is_end: true,
        });
    } else {
        // Half of each color. If the decoder makes RGB out of four colors, an empty part can go
        // through that too, and half of the light with half of the black is a quarter.
        let colors: &[u8] = if components == 4 && output_color == ColorSpace::RGB {
            &[128, 64]
        } else {
            &[128]
        };
        *rest = Some(Rest {
            rows: empty_rows(&output, (output.len() / plan.height.max(1)).max(1), colors),
            is_end: false,
        });
    }
    let direction = Direction::from_chunk(decoder.exif().map(Vec::as_slice));
    drop(decoder);
    let (width, height) = (plan.width as u32, plan.height as u32);
    let image = match output_color {
        ColorSpace::Luma => {
            GrayImage::from_raw(width, height, output).map(DynamicImage::ImageLuma8)
        }
        ColorSpace::LumaA => {
            GrayAlphaImage::from_raw(width, height, output).map(DynamicImage::ImageLumaA8)
        }
        ColorSpace::RGBA => {
            RgbaImage::from_raw(width, height, output).map(DynamicImage::ImageRgba8)
        }
        ColorSpace::CMYK => {
            let output = rgb_of_inks(output, &stop)?;
            RgbImage::from_raw(width, height, output).map(DynamicImage::ImageRgb8)
        }
        _ => RgbImage::from_raw(width, height, output).map(DynamicImage::ImageRgb8),
    };
    Ok(Decoded {
        image: image.ok_or_else(|| Error::damaged("the size of the JPEG is not possible"))?,
        alpha: Alpha::Straight,
        direction,
        notes: Vec::new(),
    })
}

/// RGB for amounts of cyan, magenta, yellow and black, where 0 stands for no ink. It is the formula
/// of the decoder for the values of Adobe, which are the other way around.
fn rgb_of_inks(mut bytes: Vec<u8>, stop: &Stop) -> Result<Vec<u8>> {
    let pixels = bytes.len() / 4;
    for pixel in 0..pixels {
        if pixel.is_multiple_of(1 << 20) {
            stop.check()?;
        }
        let light = u32::from(255 - bytes[pixel * 4 + 3]);
        for channel in 0..3 {
            let product = u32::from(255 - bytes[pixel * 4 + channel]) * light + 128;
            bytes[pixel * 3 + channel] = ((product + (product >> 8)) >> 8) as u8;
        }
    }
    bytes.truncate(pixels * 3);
    Ok(bytes)
}

type Jpeg<'a, 'b> = JpegDecoder<&'a mut Source<'b>>;

fn decoder<'a, 'b>(source: &'a mut Source<'b>, is_strict: bool) -> Jpeg<'a, 'b> {
    let options = DecoderOptions::default()
        .jpeg_set_out_colorspace(ColorSpace::RGB)
        .set_max_width(usize::from(u16::MAX))
        .set_max_height(usize::from(u16::MAX))
        .set_strict_mode(is_strict);
    let stop = source.stop().callback();
    let mut decoder = JpegDecoder::new_with_options(source.restart(), options);
    decoder.set_cancel(stop);
    decoder
}

/// In which size the decoder works.
struct Plan {
    scale: Option<JpegScale>,
    width: usize,
    height: usize,
    /// The bytes of the output.
    packed: usize,
}

impl Plan {
    fn new(
        decoder: &mut Jpeg<'_, '_>,
        info: &ImageInfo,
        scan: &Scan,
        size: Size,
        limits: &Limits,
    ) -> Result<Self> {
        let [width, height] = [info.width, info.height].map(u32::from);
        check_result([width, height], size, limits)?;
        let not_possible = || Error::damaged("the size of the JPEG is not possible");
        let components = u64::from(info.components);
        // Component rows, upsampling buffers, and padded color conversion rows.
        let row_scratch = (u64::from(width) + MCU_ALIGNMENT) * (components + 1) * 96;
        let fixed = scan.bytes + coefficients(decoder, info, scan)? + row_scratch + WORK_OVERHEAD;
        let most = most_work(limits);

        let packed = decoder.output_buffer_size().ok_or_else(not_possible)?;
        let is_whole = check_whole([width, height], packed as u64, limits).and_then(|()| {
            let needed = fixed + packed as u64;
            if width.max(height) > MOST_WHOLE_SIDE && size != Size::Full {
                let needed = width.max(height).into();
                Err(limit(
                    LimitKind::LongestSide,
                    MOST_WHOLE_SIDE.into(),
                    needed,
                ))
            } else if needed > most {
                Err(limit(LimitKind::DecoderBytes, most, needed))
            } else {
                Ok(())
            }
        });
        let too_large = match (is_whole, size) {
            (Ok(()), _) => {
                return Ok(Self {
                    scale: None,
                    width: width as usize,
                    height: height as usize,
                    packed,
                });
            }
            (Err(error), Size::Full) => return Err(error),
            (Err(error), Size::Within(_)) => error,
        };
        if info.sof.is_lossless() {
            return Err(too_large);
        }
        let mut plan = None;
        for scale in SCALES {
            let (width, height) = decoder.scaled_dimensions(scale).ok_or_else(not_possible)?;
            let packed = decoder
                .scaled_output_buffer_size(scale)
                .ok_or_else(not_possible)?;
            // At most one sample per component and pixel, plus padding for a partial MCU at each
            // edge.
            let samples = (width as u64 + MCU_ALIGNMENT)
                * (height as u64 + MCU_ALIGNMENT)
                * components
                * size_of::<i16>() as u64;
            let needed = fixed + packed as u64 + samples;
            if needed > most {
                return plan.ok_or(limit(LimitKind::DecoderBytes, most, needed));
            }
            plan = Some(Self {
                scale: Some(scale),
                width,
                height,
                packed,
            });
            if width.max(height) as u64 >= u64::from(size.side()) {
                break;
            }
        }
        plan.ok_or(too_large)
    }
}

/// The bytes for the coefficients of the whole picture, if the decoder has to keep them.
fn coefficients(decoder: &mut Jpeg<'_, '_>, info: &ImageInfo, scan: &Scan) -> Result<u64> {
    // When the first sequential scan contains every component, Zune decodes an MCU row at a time
    // without retaining frame coefficients.
    let is_simple = info.sof.is_sequential_dct() && scan.initial_scan == Some(info.components);
    if is_simple || info.sof.is_lossless() {
        return Ok(0);
    }
    let bytes_per_coefficient = if info.sof.is_progressive() {
        size_of::<i16>()
    } else {
        size_of::<i32>()
    } as u64;
    let layout = decoder.raw_output().layout();
    let planes = layout
        .as_ref()
        .and_then(|planes| planes.get(..usize::from(info.components)))
        .ok_or_else(|| Error::not_supported("a JPEG whose need for memory is not known"))?;
    let bytes = planes.iter().map(|plane| {
        (plane.stride as u64 + MCU_ALIGNMENT)
            * (plane.allocated_height as u64 + MCU_ALIGNMENT)
            * bytes_per_coefficient
    });
    Ok(bytes.sum())
}

fn decode_error(error: DecodeErrors) -> Error {
    let what = match error {
        DecodeErrors::Cancelled => return Error::Stopped,
        DecodeErrors::Unsupported(kind) => {
            return Error::not_supported(format!("a JPEG with {kind:?}"));
        }
        DecodeErrors::ExhaustedData | DecodeErrors::IoErrors(_) => {
            "the pixels of the JPEG end too early".to_owned()
        }
        // The text has quotation marks around it.
        error => error.to_string().trim_matches('"').to_owned(),
    };
    Error::damaged(what)
}

/// How far a scan reads.
#[derive(Clone, Copy, PartialEq)]
enum Until {
    Pixels,
    End,
}

/// What the markers of a JPEG say.
#[derive(Debug, Default, PartialEq)]
struct Scan {
    /// The memory for APP segments that the decoder keeps: their copies, the extended XMP that it
    /// puts together, and the metadata that it clones.
    bytes: u64,
    /// The number of components in the first scan.
    initial_scan: Option<u8>,
    head: Option<Head>,
    resolution: Option<Resolution>,
    /// The last byte of the mark of Adobe.
    adobe_transform: Option<u8>,
    /// Where the file has bytes in front of a marker that do not belong to anything. The decoder
    /// gets 0xff there, which a JPEG may have in front of each marker.
    filled: Vec<Range<u64>>,
    /// Whether such bytes can be a segment whose marker is damaged, or the end of a table that got
    /// too long. Or the marker is still there, but of a kind that nobody uses.
    has_lost_bytes: bool,
}

/// The size and the kind of the picture.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Head {
    marker: u8,
    bits: u8,
    width: u16,
    height: u16,
    components: u8,
}

impl Scan {
    /// The head, if the picture is of a kind that the decoder can read.
    fn head(&self) -> Result<Head> {
        let head = self
            .head
            .ok_or_else(|| Error::damaged("the JPEG has no size"))?;
        match head {
            Head {
                marker: 0xc5..=0xc7 | 0xcd..=0xcf,
                ..
            } => Err(Error::not_supported("a JPEG with several sizes")),
            Head {
                marker: 0xc0..=0xc2 | 0xc9 | 0xca,
                bits,
                ..
            } if bits != 8 => Err(Error::not_supported(format!(
                "a JPEG with {bits} bits for each color"
            ))),
            Head { height: 0, .. } => Err(Error::not_supported(
                "a JPEG with its height after the pixels",
            )),
            Head { width: 0, .. } => Err(Error::damaged("it has no pixels")),
            // The mark of Adobe says which way around the values are. Without it, light can be dark.
            Head { components: 4, .. } if self.has_lost_bytes && self.adobe_transform.is_none() => {
                Err(Error::damaged(
                    "nobody knows what the colors of the JPEG mean",
                ))
            }
            head => Ok(head),
        }
    }

    /// Looks at each marker, and between the markers for the next one. `most` is the limit for the
    /// memory. The decoder still checks the picture itself.
    fn read(&mut self, reader: &mut (impl BufRead + Seek), until: Until, most: u64) -> Result<()> {
        read_start(reader)?;
        let mut saw_scan = false;
        let mut in_scan = false;
        let mut is_after_table = false;
        loop {
            let marker = if in_scan {
                next_matching_byte(reader, |byte| byte == 0xff)?;
                next_matching_byte(reader, |byte| byte != 0xff)?
            } else {
                self.next_marker(reader, is_after_table)?
            };
            is_after_table = matches!(marker, 0xc4 | 0xcc | 0xdb);
            let mut length = segment_length(reader, marker)?;
            match marker {
                0x00 | 0xd0..=0xd7 if in_scan => {}
                0xd9 if saw_scan => return Ok(()),
                0xda => {
                    if until == Until::Pixels {
                        return Ok(());
                    }
                    if !saw_scan && length != 0 {
                        let [components] = read_exact(reader)?;
                        length -= 1;
                        if length == 3 + 2 * u16::from(components) {
                            self.initial_scan = Some(components);
                        }
                    }
                    saw_scan = true;
                    in_scan = true;
                }
                0xe0..=0xef => {
                    in_scan = false;
                    self.bytes += 3 * u64::from(length) + 256;
                    let needed = self.bytes + WORK_OVERHEAD;
                    if needed > most {
                        return Err(limit(LimitKind::DecoderBytes, most, needed));
                    }
                    if marker == 0xe0 && length >= 12 && self.resolution.is_none() {
                        self.resolution = jfif_resolution(read_exact(reader)?);
                        length -= 12;
                    }
                    if marker == 0xee && length >= 12 {
                        let mark: [u8; 12] = read_exact(reader)?;
                        length -= 12;
                        if mark.starts_with(b"Adobe") {
                            self.adobe_transform = Some(mark[11]);
                        }
                    }
                }
                // DHT, DAC, DQT, DNL, DRI and COM may sit between scans as well.
                0xc4 | 0xcc | 0xdb..=0xdd | 0xfe => in_scan = false,
                code if is_frame_marker(code) && !saw_scan => {
                    if length < 6 {
                        return Err(Error::damaged("the size of the JPEG is not complete"));
                    }
                    let [bits, h1, h2, w1, w2, components] = read_exact(reader)?;
                    length -= 6;
                    self.head = Some(Head {
                        marker,
                        bits,
                        width: u16::from_be_bytes([w1, w2]),
                        height: u16::from_be_bytes([h1, h2]),
                        components,
                    });
                }
                // Nobody uses these. The decoder goes over one, and it was another one before a byte
                // of it got wrong.
                0x02..=0xbf | 0xf0..=0xfd if !in_scan => self.has_lost_bytes = true,
                _ => return Err(Error::damaged("a marker of the JPEG is at a wrong place")),
            }
            skip(reader, length.into())?;
        }
    }

    /// Finds the next marker outside of the pixels. Some programs write bytes in front of one that
    /// do not belong there. libjpeg goes over them, and also over markers that say nothing here:
    /// TEM, and those of a restart.
    fn next_marker(
        &mut self,
        reader: &mut (impl BufRead + Seek),
        is_after_table: bool,
    ) -> Result<u8> {
        let start = reader.stream_position().map_err(|_| cut())?;
        let mut has_only_zeros = true;
        let mut is_filling = true;
        let marker = loop {
            next_matching_byte(reader, |byte| {
                has_only_zeros &= matches!(byte, 0 | 0xff);
                is_filling &= byte == 0xff;
                byte == 0xff
            })?;
            match next_matching_byte(reader, |byte| byte != 0xff)? {
                0 => is_filling = false,
                0x01 | 0xd0..=0xd7 => (is_filling, has_only_zeros) = (false, false),
                marker => break marker,
            }
        };
        if !is_filling {
            if self.filled.len() == MOST_FILLED {
                return Err(Error::damaged(
                    "the JPEG has too many bytes between its markers",
                ));
            }
            let end = reader.stream_position().map_err(|_| cut())? - 1;
            let can_belong = is_after_table || end - start > SHORT + 1;
            self.has_lost_bytes |= can_belong && !has_only_zeros;
            self.filled.push(start..end);
        }
        Ok(marker)
    }
}

fn is_frame_marker(marker: u8) -> bool {
    matches!(marker, 0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf)
}

/// The numbers of the units are one less than in EXIF.
fn jfif_resolution(segment: [u8; 12]) -> Option<Resolution> {
    let [b'J', b'F', b'I', b'F', 0, _, _, unit, x1, x2, y1, y2] = segment else {
        return None;
    };
    let x = u16::from_be_bytes([x1, x2]);
    let y = u16::from_be_bytes([y1, y2]);
    // Programs that know no resolution write this, some of them with a unit.
    if (x, y) == (1, 1) {
        return None;
    }
    Resolution::with_unit(x.into(), y.into(), u16::from(unit) + 1)
}

fn cut() -> Error {
    Error::damaged("the JPEG ends between its markers")
}

fn read_exact<const SIZE: usize>(reader: &mut impl BufRead) -> Result<[u8; SIZE]> {
    let mut bytes = [0; SIZE];
    reader.read_exact(&mut bytes).map_err(|_| cut())?;
    Ok(bytes)
}

/// A seek would go beyond the end of a cut file without a word.
fn skip(reader: &mut impl BufRead, mut count: usize) -> Result<()> {
    while count > 0 {
        let ready = reader.fill_buf().map_err(|_| cut())?.len().min(count);
        if ready == 0 {
            return Err(cut());
        }
        reader.consume(ready);
        count -= ready;
    }
    Ok(())
}

fn read_start(reader: &mut impl BufRead) -> Result<()> {
    if read_exact(reader)? != [0xff, 0xd8] {
        return Err(Error::damaged("the JPEG does not begin with its marker"));
    }
    Ok(())
}

fn next_matching_byte(
    reader: &mut impl BufRead,
    mut matches: impl FnMut(u8) -> bool,
) -> Result<u8> {
    loop {
        let bytes = reader.fill_buf().map_err(|_| cut())?;
        if bytes.is_empty() {
            return Err(cut());
        }
        if let Some(index) = bytes.iter().copied().position(&mut matches) {
            let byte = bytes[index];
            reader.consume(index + 1);
            return Ok(byte);
        }
        let length = bytes.len();
        reader.consume(length);
    }
}

/// The length of what comes behind a marker.
fn segment_length(reader: &mut impl BufRead, marker: u8) -> Result<u16> {
    // Byte stuffing, TEM, restart markers, SOI and EOI carry no payload.
    if matches!(marker, 0x00 | 0x01 | 0xd0..=0xd9) {
        return Ok(0);
    }
    u16::from_be_bytes(read_exact(reader)?)
        .checked_sub(2)
        .ok_or_else(|| Error::damaged("a segment of the JPEG has no length"))
}

#[cfg(test)]
mod tests {
    use std::io::{BufReader, Cursor, Read, Seek, SeekFrom};

    use super::*;

    const MOST: u64 = 192 * 1024 * 1024;

    #[test]
    fn a_decoder_that_goes_back_by_a_few_bytes_reads_nothing_twice() {
        struct Counted<'a> {
            bytes: usize,
            reader: Cursor<&'a [u8]>,
        }

        impl Read for Counted<'_> {
            fn read(&mut self, output: &mut [u8]) -> std::io::Result<usize> {
                let count = self.reader.read(output)?;
                self.bytes += count;
                Ok(count)
            }
        }

        impl Seek for Counted<'_> {
            fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
                self.reader.seek(to)
            }
        }

        let mut random = 1_u32;
        let raster = image::RgbImage::from_fn(768, 384, |_, _| {
            random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let [_, red, green, blue] = random.to_be_bytes();
            image::Rgb([red, green, blue])
        });
        let mut bytes = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut bytes)
            .encode_image(&raster)
            .unwrap();
        assert!(bytes.windows(2).any(|pair| pair == [0xff, 0x00]));
        let mut input = Counted {
            reader: Cursor::new(bytes.as_slice()),
            bytes: 0,
        };
        let stop = Stop::new();
        let decoded = decode(&mut input, Size::Full, &Limits::default(), false, &stop).unwrap();
        let image = decoded.image;
        assert_eq!((image.width(), image.height()), raster.dimensions());
        // Allow the metadata scan, decoding pass and boundary refills.
        assert!(
            input.bytes <= 3 * bytes.len(),
            "{} bytes read for a {}-byte JPEG",
            input.bytes,
            bytes.len(),
        );
    }

    #[test]
    fn budgets_app_segments_across_scans_without_counting_stuffed_bytes() {
        let bytes = [
            0xff, 0xd8, // SOI
            0xff, 0xe1, 0, 3, 0, // One APP byte
            0xff, 0xda, 0, 2, // Scan header
            0xff, 0x00, 0xe1, 0xff, 0xd0, // Stuffed data and restart
            0xff, 0xe2, 0, 4, 0, 0, // Two APP bytes after a scan
            0xff, 0xd9, // EOI
        ];
        let scan = |bytes: &[u8]| {
            let mut scan = Scan::default();
            let mut reader = BufReader::new(Cursor::new(bytes));
            scan.read(&mut reader, Until::End, MOST).map(|()| scan)
        };
        assert_eq!(
            scan(&bytes).unwrap(),
            Scan {
                bytes: 2 * 256 + 3 * 3,
                ..Scan::default()
            }
        );
        for wrong in [
            &bytes[..bytes.len() - 3],
            // A second beginning.
            &[0xff, 0xd8, 0xff, 0xd8, 0xff, 0xda, 0, 2, 0xff, 0xd9],
        ] {
            assert!(matches!(scan(wrong), Err(Error::Damaged { .. })));
        }

        let stop = Stop::new();
        stop.stop();
        let mut input = Cursor::new(bytes);
        let mut source = Source::new(&mut input, &stop);
        let stopped = Scan::default().read(&mut source, Until::End, MOST);
        assert!(matches!(source.settle(stopped), Err(Error::Stopped)));
    }

    #[test]
    fn metadata_that_would_fill_the_memory_is_refused() {
        // A segment can have 64 KB, and a decoder keeps up to three copies.
        let mut bytes = vec![0xff, 0xd8];
        for _ in 0..100 {
            bytes.extend([0xff, 0xe1, 0xff, 0xff]);
            bytes.resize(bytes.len() + 0xfffd, 0);
        }
        bytes.extend([0xff, 0xda, 0, 2, 0xff, 0xd9]);
        let stop = Stop::new();
        let mut input = Cursor::new(bytes);
        let mut limits = Limits::default();
        limits.decoder_bytes = 8 * 1024 * 1024;
        let error = decode(&mut input, Size::Within(8), &limits, true, &stop).err();
        assert!(
            matches!(
                error,
                Some(Error::Limit {
                    kind: LimitKind::DecoderBytes,
                    most: 16_777_216,
                    needed: Some(16_777_217..),
                })
            ),
            "{error:?}"
        );
    }
    /// The head of a JPEG in 4:4:4 whose pixels are missing.
    fn head(marker: u8, side: u16) -> Vec<u8> {
        let [high, low] = side.to_be_bytes();
        let mut bytes = vec![0xff, 0xd8, 0xff, marker, 0, 17, 8, high, low, high, low, 3];
        bytes.extend([1, 0x11, 0, 2, 0x11, 0, 3, 0x11, 0]);
        // A first pass of a progressive picture has only the first number of each block.
        let last = if marker == 0xc2 { 0 } else { 63 };
        bytes.extend([
            0xff, 0xda, 0, 12, 3, 1, 0, 2, 0, 3, 0, 0, last, 0, 0xff, 0xd9,
        ]);
        bytes
    }

    #[test]
    fn the_passes_of_a_progressive_picture_count_for_the_memory() {
        let limits = Limits::default();
        let stop = Stop::new();
        let refusal = |bytes: Vec<u8>, size| {
            decode(&mut Cursor::new(bytes), size, &limits, false, &stop).err()
        };
        // 25 megapixels need 72 MiB, and the passes twice as much beside them.
        let error = refusal(head(0xc2, 5000), Size::Full);
        let Some(Error::Limit {
            kind: LimitKind::DecoderBytes,
            most: 201_326_592,
            needed: Some(needed),
        }) = error
        else {
            panic!("{error:?}");
        };
        assert!((225_000_000..245_000_000).contains(&needed), "{needed}");
        // A smaller result does not help if the passes alone are too large.
        let error = refusal(head(0xc2, 8000), Size::Within(500));
        assert!(matches!(error, Some(Error::Limit { .. })), "{error:?}");
        // The same picture in one pass is within the memory, and has only no pixels.
        for size in [Size::Full, Size::Within(500)] {
            let error = refusal(head(0xc0, 5000), size);
            assert!(
                matches!(error, Some(Error::Damaged { .. } | Error::EndMissing)),
                "{error:?}"
            );
        }
    }
}
