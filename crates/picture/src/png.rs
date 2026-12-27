use std::io::{self, Read, Seek, SeekFrom};

use png::{ColorType, Decoder, DecodingError, Limits as PngLimits};
use uturis_base::{Error, Instead, LimitKind, Limits, Result, Source, Stop};

use crate::info::{Channels, Direction, Info, Profile, Resolution};
use crate::pixels::{Decoded, Note, allow_gap, check_result, data_error, depth, limit, rounded};
use crate::reduce::{Alpha, Canvas, gray_alpha, same};
use crate::{Format, Size, exif};

/// The first column and row of each Adam7 pass, and the distance to the next ones.
const ADAM7: [[u32; 4]; 7] = [
    [0, 0, 8, 8],
    [4, 0, 8, 8],
    [0, 4, 4, 8],
    [2, 0, 4, 4],
    [0, 2, 2, 4],
    [1, 0, 2, 2],
    [0, 1, 1, 2],
];
const WHOLE: [[u32; 4]; 1] = [[0, 0, 1, 1]];

/// What a PNG has as an animation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Animation {
    /// The frames that are in the file.
    pub frames: u32,
    /// Whether the head names more of them.
    pub has_gap: bool,
    /// The picture that comes first is one for programs without animations, and no frame.
    pub has_own_still: bool,
}

pub(crate) fn animation(source: &mut Source<'_>, limits: &Limits) -> Result<Option<Animation>> {
    let head = head(source, limits).map(|reader| {
        let info = reader.info();
        let control = info.animation_control()?;
        Some((control.num_frames, info.frame_control().is_none()))
    });
    let Some((named, has_own_still)) = source.settle(head)? else {
        return Ok(None);
    };
    let found = count_frames(source);
    let found = source.settle_io(found)?;
    Ok(Some(Animation {
        frames: found.min(named),
        has_gap: found < named,
        has_own_still,
    }))
}

/// Goes from chunk to chunk and counts the heads of the frames.
fn count_frames(source: &mut Source<'_>) -> io::Result<u32> {
    let end = source.seek(SeekFrom::End(0))?;
    let mut frames = 0;
    // After the signature.
    let mut place = 8;
    // The length, the name and the checksum of a chunk have 12 bytes.
    while place + 12 <= end {
        let mut head = [0; 8];
        source.seek(SeekFrom::Start(place))?;
        source.read_exact(&mut head)?;
        let (length, name) = head.split_at(4);
        let length = length
            .iter()
            .fold(0, |sum, byte| sum << 8 | u64::from(*byte));
        place += 12 + length;
        match name {
            b"fcTL" if place <= end => frames += 1,
            b"IEND" => break,
            _ => {}
        }
    }
    Ok(frames)
}

pub(crate) fn info(source: &mut Source<'_>, frames: u32, limits: &Limits) -> Result<Info> {
    let info = head(source, limits).map(|reader| {
        let info = reader.info();
        let exif = info.exif_metadata.as_deref();
        let own = info.pixel_dims.and_then(|size| match size.unit {
            png::Unit::Meter => {
                Resolution::new(size.xppu as f32, size.yppu as f32, Resolution::PER_METER)
            }
            png::Unit::Unspecified => None,
        });
        let profile = if let Some(code) = info.coding_independent_code_points {
            Some(Profile::Coded {
                primaries: code.color_primaries,
                transfer: code.transfer_function,
            })
        } else if let Some(icc) = &info.icc_profile {
            Some(Profile::Icc(icc.to_vec()))
        } else {
            info.srgb.map(|_| Profile::Srgb)
        };
        let is_gray = matches!(
            info.color_type,
            ColorType::Grayscale | ColorType::GrayscaleAlpha
        );
        Info {
            format: Format::Png,
            width: info.width,
            height: info.height,
            frames,
            direction: Direction::from_chunk(exif),
            resolution: own.or_else(|| exif::resolution(exif?)),
            channels: if is_gray {
                Channels::Gray
            } else {
                Channels::Rgb
            },
            bits: match info.color_type {
                ColorType::Indexed => 8,
                _ => info.bit_depth as u8,
            },
            profile,
            jpeg: None,
        }
    });
    source.settle(info)
}

fn head<'a, 'b>(
    source: &'a mut Source<'b>,
    limits: &Limits,
) -> Result<png::Reader<&'a mut Source<'b>>> {
    let mut decoder = Decoder::new_with_limits(source.restart(), png_limits(limits));
    decoder.set_ignore_text_chunk(true);
    decoder
        .read_info()
        .map_err(|error| png_error(error, limits))
}

fn png_limits(limits: &Limits) -> PngLimits {
    PngLimits {
        bytes: usize::try_from(limits.decoder_bytes).unwrap_or(usize::MAX),
    }
}

/// Reads the first picture row by row, for a picture that is too large for the memory or that has a
/// gap.
pub(crate) fn rows(
    source: &mut Source<'_>,
    size: Size,
    limits: &Limits,
    may_have_gaps: bool,
) -> Result<Decoded> {
    let decoded = read_rows(source, size, limits, may_have_gaps);
    source.settle(decoded)
}

fn read_rows(
    source: &mut Source<'_>,
    size: Size,
    limits: &Limits,
    may_have_gaps: bool,
) -> Result<Decoded> {
    let stop = source.stop();
    let problem = |error| png_error(error, limits);
    let mut decoder = Decoder::new_with_limits(source.restart(), png_limits(limits));
    // Colors of 16 bits stay, so that they can be rounded or weighted.
    decoder.set_transformations(png::Transformations::EXPAND);
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    let mut reader = decoder.read_info().map_err(problem)?;
    let (width, height) = reader.info().size();
    check_result([width, height], size, limits)?;
    let direction = Direction::from_chunk(reader.info().exif_metadata.as_deref());
    let mut notes = depth(reader.info().bit_depth as u8);
    // The first passes of an interlaced picture have pixels from all of its parts, with holes
    // between them.
    let may_have_gaps = may_have_gaps && !reader.info().interlaced;
    let line = reader.output_line_size(width).unwrap_or(usize::MAX) as u64;
    // The decoder keeps up to 7 rows as they are in the file, and one in its new form.
    let rows = u64::from(height.min(7)) * reader.info().raw_row_length() as u64;
    let needed = rows.saturating_add(line);
    if needed > limits.decoder_bytes {
        return Err(limit(LimitKind::DecoderBytes, limits.decoder_bytes, needed));
    }
    let (color, bits) = reader.output_color_type();
    let samples = color.samples();
    let is_deep = bits == png::BitDepth::Sixteen;
    let side = size.side();
    // With alpha, the numbers of 16 bits stay for the averages. So a color that is almost
    // transparent has its exact weight.
    let has_alpha = matches!(samples, 2 | 4);
    let is_rounded = is_deep && !has_alpha;
    // The readers of a row differ only in the form of its pixels.
    macro_rules! draw {
        ($channels:literal, $pixels:expr) => {{
            let mut canvas = Canvas::<$channels, _>::new([width, height], side, limits, stop)?;
            let mut done = 0;
            let result = each_row(&mut reader, is_rounded, limits, stop, |at, step, row| {
                canvas.add(at, step, $pixels(row));
                done += 1;
            });
            if let Err(error) = result {
                let is_end = matches!(error, Error::EndMissing);
                allow_gap(error, may_have_gaps && done > 0)?;
                notes.push(Note::Rows {
                    // The checksum of a chunk comes after its rows. If it is wrong, nobody knows
                    // which of them are right.
                    missing: is_end.then_some(height - done),
                    at_least: height - done,
                    why: None,
                    instead: match $channels {
                        4 => Instead::Transparent,
                        _ => Instead::White,
                    },
                });
            }
            canvas.finish(stop)?
        }};
    }
    let image = match samples {
        1 => draw!(1, same::<1, u8>),
        2 if is_deep => draw!(4, deep_gray_alpha),
        2 => draw!(4, gray_alpha::<u8>),
        3 => draw!(3, same::<3, u8>),
        _ if is_deep => draw!(4, deep),
        _ => draw!(4, same::<4, u8>),
    };
    Ok(Decoded {
        image,
        alpha: Alpha::Straight,
        direction,
        notes,
    })
}

/// RGBA with 16 bits, as it is in the file.
fn deep(row: &[u8]) -> impl Iterator<Item = [u16; 4]> + '_ {
    let pixels = row.as_chunks::<8>().0.iter();
    pixels.map(|bytes| [0, 2, 4, 6].map(|at| u16::from_be_bytes([bytes[at], bytes[at + 1]])))
}

/// Gray with alpha of 16 bits as RGBA.
fn deep_gray_alpha(row: &[u8]) -> impl Iterator<Item = [u16; 4]> + '_ {
    let pixels = row.as_chunks::<4>().0.iter();
    pixels.map(|&[high, low, alpha_high, alpha_low]| {
        let gray = u16::from_be_bytes([high, low]);
        let alpha = u16::from_be_bytes([alpha_high, alpha_low]);
        [gray, gray, gray, alpha]
    })
}

/// Gives each row with the place of its first pixel, and the distance to the next one.
fn each_row(
    reader: &mut png::Reader<&mut Source<'_>>,
    is_rounded: bool,
    limits: &Limits,
    stop: &Stop,
    mut draw: impl FnMut([u32; 2], u32, &[u8]),
) -> Result<()> {
    let problem = |error| png_error(error, limits);
    let (width, height) = reader.info().size();
    let passes: &[[u32; 4]] = if reader.info().interlaced {
        &ADAM7
    } else {
        &WHOLE
    };
    // A row of 16 bits, rounded to 8.
    let mut short = Vec::new();
    for &[x, y, across, down] in passes {
        // A pass without a column has no rows either.
        if x >= width {
            continue;
        }
        for y in (y..height).step_by(down as usize) {
            stop.check()?;
            let row = reader
                .next_row()
                .map_err(problem)?
                .ok_or_else(|| Error::damaged("a row of the PNG is missing"))?;
            if is_rounded {
                let samples = row.data().as_chunks::<2>().0.iter();
                short.clear();
                short.extend(samples.map(|bytes| rounded(u16::from_be_bytes(*bytes))));
                draw([x, y], across, &short);
            } else {
                draw([x, y], across, row.data());
            }
        }
    }
    // The checksum after the last row counts too.
    if reader.next_row().map_err(problem)?.is_some() {
        return Err(Error::damaged("the PNG has more rows than it says"));
    }
    Ok(())
}

fn png_error(error: DecodingError, limits: &Limits) -> Error {
    match error {
        DecodingError::LimitsExceeded => Error::Limit {
            kind: LimitKind::DecoderBytes,
            most: limits.decoder_bytes,
            needed: None,
        },
        DecodingError::IoError(error) => data_error(&error),
        error => Error::damaged(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;
    use crate::samples::{SIZE, pixel, result};

    fn encoded(interlaced: bool, sixteen: bool) -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut info = png::Info::with_size(SIZE[0], SIZE[1]);
        info.color_type = png::ColorType::Rgba;
        info.bit_depth = if sixteen {
            png::BitDepth::Sixteen
        } else {
            png::BitDepth::Eight
        };
        info.interlaced = interlaced;
        let mut writer = png::Encoder::with_info(&mut bytes, info)
            .unwrap()
            .write_header()
            .unwrap();
        let passes: &[[u32; 4]] = if interlaced { &ADAM7 } else { &WHOLE };
        let mut raw = Vec::new();
        for &[x, y, across, down] in passes {
            for y in (y..SIZE[1]).step_by(down as usize) {
                // The encoder takes an interlaced image's rows with their filter bytes already in
                // place.
                raw.push(0);
                for x in (x..SIZE[0]).step_by(across as usize) {
                    for sample in pixel(x, y) {
                        raw.push(sample);
                        if sixteen {
                            raw.push(sample);
                        }
                    }
                }
            }
        }
        let mut stream = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        std::io::Write::write_all(&mut stream, &raw).unwrap();
        writer
            .write_chunk(png::chunk::IDAT, &stream.finish().unwrap())
            .unwrap();
        writer.finish().unwrap();
        bytes
    }

    fn reduced(bytes: &[u8], side: u32, may_have_gaps: bool, stop: &Stop) -> Result<Decoded> {
        let mut input = Cursor::new(bytes);
        let mut source = Source::new(&mut input, stop);
        rows(
            &mut source,
            Size::Within(side),
            &Limits::default(),
            may_have_gaps,
        )
    }

    #[test]
    fn a_png_is_the_average_of_its_blocks_in_every_layout() {
        for side in [7, 20, 61, 2048] {
            for (interlaced, sixteen) in
                [(false, false), (true, false), (false, true), (true, true)]
            {
                let bytes = encoded(interlaced, sixteen);
                let decoded = reduced(&bytes, side, false, &Stop::new()).unwrap();
                let layout = format!("side {side}, interlaced {interlaced}, 16 bits {sixteen}");
                // The sums of 16 bits are not exact, so a half can go down.
                let tolerance = if sixteen { 1 } else { 0 };
                let (found, wanted) = (decoded.image.into_rgba8(), result(side).into_rgba8());
                assert_eq!(found.dimensions(), wanted.dimensions(), "{layout}");
                let numbers = found.iter().zip(wanted.iter());
                for (found, wanted) in numbers {
                    assert!(found.abs_diff(*wanted) <= tolerance, "{layout}");
                }
                let note = sixteen.then_some(Note::Depth { bits: 16 });
                assert_eq!(decoded.notes.first(), note.as_ref(), "{layout}");
            }
        }
    }

    #[test]
    fn cut_short_or_canceled_data_is_an_error() {
        let bytes = encoded(false, false);
        let half = &bytes[..bytes.len() / 2];
        let error = |bytes, stop: &Stop| reduced(bytes, 20, false, stop).err();
        assert!(matches!(error(half, &Stop::new()), Some(Error::EndMissing)));
        let stop = Stop::new();
        stop.stop();
        assert!(matches!(error(&bytes, &stop), Some(Error::Stopped)));
    }

    #[test]
    fn the_rows_before_the_cut_are_shown_if_the_caller_wants_them() {
        let bytes = encoded(false, false);
        for (part, side) in [(0.5, 2048), (0.8, 2048), (0.6, 20)] {
            let cut = &bytes[..(bytes.len() as f32 * part) as usize];
            let decoded = reduced(cut, side, true, &Stop::new()).unwrap();
            let [
                Note::Rows {
                    missing: Some(missing),
                    at_least,
                    why: None,
                    instead: Instead::Transparent,
                },
            ] = decoded.notes[..]
            else {
                panic!("{:?}", decoded.notes);
            };
            assert!((1..SIZE[1]).contains(&missing), "{missing}");
            assert_eq!(at_least, missing);
            let (image, full) = (decoded.image.into_rgba8(), result(side).into_rgba8());
            assert_eq!(image.dimensions(), full.dimensions());
            let done = (SIZE[1] - missing) * image.height() / SIZE[1];
            for (x, y, found) in image.enumerate_pixels() {
                if y < done {
                    assert_eq!(found, full.get_pixel(x, y), "{x} {y}");
                } else if y > done {
                    assert_eq!(found.0, [0; 4], "{x} {y}");
                }
            }
        }
        // The passes of an interlaced picture leave holes.
        let interlaced = encoded(true, false);
        let error = reduced(&interlaced[..interlaced.len() / 2], 20, true, &Stop::new());
        assert!(matches!(error.err(), Some(Error::EndMissing)));
    }
}
