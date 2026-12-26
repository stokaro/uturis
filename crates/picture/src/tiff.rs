use std::collections::HashSet;
use std::io::{self, Read, Seek, SeekFrom};

use tiff::decoder::ifd::Value;
use tiff::decoder::{ChunkType, Decoder, DecodingResult, Limits as TiffLimits};
use tiff::tags::{PlanarConfiguration, Tag};
use tiff::{ColorType, TiffError};
use uturis_base::{Error, Instead, LimitKind, Limits, Result, Source, Stop};

use crate::info::{Channels, Direction, Info, Profile, Resolution};
use crate::pixels::{
    Decoded, Note, allow_gap, check_result, check_whole, data_error, depth, limit, rounded,
};
use crate::reduce::{Canvas, gray_alpha, same};
use crate::{Format, Size, whole};

/// The places of the pages in a file.
pub(crate) struct Pages {
    pub places: Vec<u64>,
    /// Whether the list ends early.
    pub has_gap: bool,
    /// Whether the file ends directly after the last entry of its last page. Some programs write no
    /// place of a next page there. A decoder needs one.
    pub needs_link: bool,
}

/// The place of the next page after the last one, in both sizes.
pub(crate) const NO_PAGE: &[u8] = &[0; 8];

/// Follows the list of pages without a look at what is in them.
pub(crate) fn pages(source: &mut Source<'_>, size: u64, limits: &Limits) -> Result<Pages> {
    let mut places = Vec::new();
    let mut needs_link = false;
    let result = follow(source, size, limits, &mut places, &mut needs_link);
    let mut has_gap = false;
    if let Err(error) = source.settle(result) {
        allow_gap(error, !places.is_empty())?;
        has_gap = true;
    }
    Ok(Pages {
        places,
        has_gap,
        needs_link,
    })
}

fn follow(
    source: &mut Source<'_>,
    size: u64,
    limits: &Limits,
    places: &mut Vec<u64>,
    needs_link: &mut bool,
) -> Result<()> {
    let mut head = Numbers::new(source.restart())?;
    let mut seen = HashSet::new();
    let mut place = head.first()?;
    if place == 0 {
        return Err(Error::damaged("the TIFF has no page"));
    }
    while place != 0 {
        if !seen.insert(place) {
            return Err(Error::damaged("the list of pages leads back to itself"));
        }
        if places.len() >= limits.frames as usize {
            return Err(Error::Limit {
                kind: LimitKind::Frames,
                most: limits.frames.into(),
                needed: None,
            });
        }
        places.push(place);
        let link = head.link(place)?;
        if link == size {
            *needs_link = true;
            return Ok(());
        }
        place = head.number(link, head.size())?;
    }
    Ok(())
}

/// The place in the head that leads to the first page, and the bytes that lead to the page at
/// `place` instead. The decoders look only at the first page.
pub(crate) fn pointer(source: &mut Source<'_>, place: u64) -> Result<(u64, Vec<u8>)> {
    Ok(Numbers::new(source.restart())?.pointer(place))
}

/// Whether two strips or tiles that follow each other are both behind the end of the file. One
/// wrong number cannot do that.
pub(crate) fn is_cut(source: &mut Source<'_>, size: u64, limits: &Limits) -> Result<bool> {
    let lists = decoder(source.restart(), limits).and_then(|mut decoder| {
        let (places, sizes) = match decoder.get_chunk_type() {
            ChunkType::Strip => (Tag::StripOffsets, Tag::StripByteCounts),
            ChunkType::Tile => (Tag::TileOffsets, Tag::TileByteCounts),
        };
        let mut list = |tag| {
            let list = decoder.find_tag_unsigned_vec::<u64>(tag);
            list.map_err(|error| tiff_error(error, limits))
        };
        Ok((
            list(places)?.unwrap_or_default(),
            list(sizes)?.unwrap_or_default(),
        ))
    });
    let (places, sizes) = match source.settle(lists) {
        Ok(lists) => lists,
        Err(error @ (Error::Read(_) | Error::Stopped | Error::OutOfTime)) => return Err(error),
        Err(_) => return Ok(false),
    };
    let ends = places.iter().zip(&sizes);
    let ends: Vec<u64> = ends
        .map(|(place, size)| place.saturating_add(*size))
        .collect();
    // The second one of a pair begins where the first one ends, or one byte later.
    let mut pairs = ends.windows(2).zip(places.iter().skip(1));
    Ok(pairs.any(|(ends, second)| {
        ends[0] > size && ends[1] > size && matches!(second.checked_sub(ends[0]), Some(0 | 1))
    }))
}

/// The numbers of a TIFF file outside of the pages, in both orders of bytes and both sizes.
struct Numbers<'a, 'b> {
    source: &'a mut Source<'b>,
    is_little: bool,
    is_big: bool,
}

impl<'a, 'b> Numbers<'a, 'b> {
    fn new(source: &'a mut Source<'b>) -> Result<Self> {
        let mut head = [0; 4];
        let result = source.read_exact(&mut head).map_err(cut);
        source.settle(result)?;
        let (is_little, is_big) = match &head {
            b"II*\0" => (true, false),
            b"MM\0*" => (false, false),
            b"II+\0" => (true, true),
            b"MM\0+" => (false, true),
            _ => return Err(Error::damaged("the head of the TIFF is not complete")),
        };
        Ok(Self {
            source,
            is_little,
            is_big,
        })
    }

    fn first(&mut self) -> Result<u64> {
        self.number(if self.is_big { 8 } else { 4 }, self.size())
    }

    /// Where the page at `place` has the place of the next one.
    fn link(&mut self, place: u64) -> Result<u64> {
        let (count, entry) = if self.is_big { (8, 20) } else { (2, 12) };
        let entries = self.number(place, count)?;
        let end = entries
            .checked_mul(entry)
            .and_then(|size| size.checked_add(place + count));
        end.ok_or_else(|| Error::damaged("a page has too many entries"))
    }

    fn size(&self) -> u64 {
        if self.is_big { 8 } else { 4 }
    }

    /// The bytes that lead to the first page, and their place.
    fn pointer(&self, place: u64) -> (u64, Vec<u8>) {
        let at = if self.is_big { 8 } else { 4 };
        let mut bytes = place.to_le_bytes()[..self.size() as usize].to_vec();
        if !self.is_little {
            bytes.reverse();
        }
        (at, bytes)
    }

    fn number(&mut self, at: u64, size: u64) -> Result<u64> {
        let mut bytes = [0; 8];
        let used = &mut bytes[..size as usize];
        let read = self
            .source
            .seek(SeekFrom::Start(at))
            .and_then(|_| self.source.read_exact(used));
        read.map_err(cut)?;
        if !self.is_little {
            used.reverse();
        }
        Ok(u64::from_le_bytes(bytes))
    }
}

fn cut(_: io::Error) -> Error {
    Error::damaged("the list of pages is not complete")
}

pub(crate) fn info(source: &mut Source<'_>, frames: u32, limits: &Limits) -> Result<Info> {
    let info = read_info(source, frames, limits);
    source.settle(info)
}

/// The number for a palette. Its colors have 16 bits.
const PALETTE: u16 = 3;

fn read_info(source: &mut Source<'_>, frames: u32, limits: &Limits) -> Result<Info> {
    let problem = |error| tiff_error(error, limits);
    let mut decoder = decoder(source.restart(), limits)?;
    let (width, height) = decoder.dimensions().map_err(problem)?;
    let photometric = decoder.find_tag_unsigned::<u16>(Tag::PhotometricInterpretation);
    let photometric = photometric.map_err(problem)?.unwrap_or(0);
    let channels = match photometric {
        0 | 1 => Channels::Gray,
        2 | PALETTE | 6 => Channels::Rgb,
        5 => Channels::Cmyk,
        _ => Channels::Other,
    };
    let bits = if photometric == PALETTE {
        16
    } else {
        most_bits(&mut decoder).map_err(problem)?
    };
    let mut number = |tag| match decoder.find_tag(tag).ok().flatten()? {
        Value::Rational(above, below) => Some(above as f32 / below as f32),
        Value::Float(value) => Some(value),
        Value::Double(value) => Some(value as f32),
        value => value.into_u32().ok().map(|value| value as f32),
    };
    let resolution = number(Tag::XResolution).zip(number(Tag::YResolution));
    let unit = decoder.find_tag_unsigned::<u16>(Tag::ResolutionUnit);
    let unit = unit.ok().flatten().unwrap_or(2);
    let icc = decoder.find_tag(Tag::IccProfile).ok().flatten();
    Ok(Info {
        format: Format::Tiff,
        width,
        height,
        frames,
        direction: direction(&mut decoder).map_err(problem)?,
        resolution: resolution.and_then(|(x, y)| Resolution::with_unit(x, y, unit)),
        channels,
        bits: u8::try_from(bits).unwrap_or(u8::MAX),
        profile: icc
            .and_then(|icc| icc.into_u8_vec().ok())
            .filter(|icc| !icc.is_empty())
            .map(Profile::Icc),
        jpeg: None,
    })
}

fn most_bits(decoder: &mut Decoder<impl Read + Seek>) -> tiff::TiffResult<u16> {
    let bits = decoder.find_tag_unsigned_vec::<u16>(Tag::BitsPerSample)?;
    Ok(bits.and_then(|bits| bits.into_iter().max()).unwrap_or(1))
}

fn direction(decoder: &mut Decoder<impl Read + Seek>) -> tiff::TiffResult<Direction> {
    let value = decoder.find_tag(Tag::Orientation)?;
    let direction = value.and_then(|value| Direction::from_exif(value.into_u16().ok()?));
    Ok(direction.unwrap_or_default())
}

fn tiff_limits(limits: &Limits) -> TiffLimits {
    let most = usize::try_from(limits.decoder_bytes).unwrap_or(usize::MAX);
    let mut own = TiffLimits::default();
    own.decoding_buffer_size = most;
    own.intermediate_buffer_size = most;
    own.ifd_value_size = most;
    own
}

/// Opens the first page that the source shows, if its lists of strips or tiles are not too long. The
/// decoder reads them at once, without a limit of ours.
fn decoder<'a, 'b>(
    source: &'a mut Source<'b>,
    limits: &Limits,
) -> Result<Decoder<&'a mut Source<'b>>> {
    match check_lists(source, limits) {
        // The decoder says it better.
        Ok(()) | Err(Error::Damaged { .. } | Error::EndMissing) => {}
        Err(error) => return Err(error),
    }
    let decoder = Decoder::new(source.restart()).map_err(|error| tiff_error(error, limits))?;
    Ok(decoder.with_limits(tiff_limits(limits)))
}

fn check_lists(source: &mut Source<'_>, limits: &Limits) -> Result<()> {
    /// The memory for one number of a list: 32 for its first form, 8 for the last one, and the same
    /// 8 twice for the list before it.
    const BYTES: u64 = 56;
    let mut head = Numbers::new(source.restart())?;
    let place = head.first()?;
    let (count, entry) = if head.is_big { (8, 20) } else { (2, 12) };
    for index in 0..head.number(place, count)?.min(u16::MAX.into()) {
        let entry = place + count + index * entry;
        let is_list = matches!(head.number(entry, 2)?, 273 | 279 | 324 | 325);
        let needed = head.number(entry + 4, head.size())?.saturating_mul(BYTES);
        if is_list && needed > limits.decoder_bytes {
            return Err(limit(LimitKind::DecoderBytes, limits.decoder_bytes, needed));
        }
    }
    Ok(())
}

/// Opens a page, and refuses it if a row of a strip or tile is over the limit. The decoder may
/// allocate one such row from the declared width alone, which a file of a few bytes can put near
/// 2^32 pixels.
fn open<'a, 'b>(
    source: &'a mut Source<'b>,
    limits: &Limits,
) -> Result<Decoder<&'a mut Source<'b>>> {
    let problem = |error| tiff_error(error, limits);
    let mut decoder = decoder(source, limits)?;
    let samples = decoder
        .find_tag_unsigned::<u16>(Tag::SamplesPerPixel)
        .map_err(problem)?
        .unwrap_or(1);
    let bits = most_bits(&mut decoder).map_err(problem)?;
    let (columns, _) = decoder.chunk_dimensions();
    let row = (u64::from(columns) * u64::from(samples) * u64::from(bits)).div_ceil(8);
    if row > limits.decoder_bytes {
        return Err(limit(LimitKind::DecoderBytes, limits.decoder_bytes, row));
    }
    Ok(decoder)
}

/// How the pixels of a page are stored, if it can be read by its strips or tiles.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Form {
    BlackAndWhite,
    Gray,
    GrayAlpha,
    Rgb,
    Rgba,
    Cmyk,
}

/// Refuses two kinds that the decoder reads wrong, or calls damaged.
fn check_packing(decoder: &mut Decoder<&mut Source<'_>>) -> tiff::TiffResult<Result<()>> {
    let packing = decoder.find_tag_unsigned::<u16>(Tag::Compression)?;
    let fill_order = decoder.find_tag_unsigned::<u16>(Tag::FillOrder)?;
    let is_fax = matches!(packing, Some(2..=4));
    if fill_order == Some(2) && (is_fax || most_bits(decoder)? < 8) {
        let what = "a TIFF with the first pixel in the lowest bit";
        return Ok(Err(Error::not_supported(what)));
    }
    if packing == Some(5) {
        let tag = match decoder.get_chunk_type() {
            ChunkType::Strip => Tag::StripOffsets,
            ChunkType::Tile => Tag::TileOffsets,
        };
        let places = decoder
            .find_tag_unsigned_vec::<u64>(tag)?
            .unwrap_or_default();
        let source = decoder.inner();
        let mut first = [0; 2];
        // The first code of the data tells both forms apart. Without data, the decoder says so.
        if let Some(&place) = places.first()
            && source.seek(SeekFrom::Start(place)).is_ok()
            && source.read_exact(&mut first).is_ok()
            && first[0] == 0
            && first[1] & 1 == 1
        {
            let what = "a TIFF with LZW in the form from before TIFF 6.0";
            return Ok(Err(Error::not_supported(what)));
        }
    }
    Ok(Ok(()))
}

struct Page {
    size: [u32; 2],
    /// `None` for a page that only the crate `image` can read, if at all.
    form: Option<Form>,
    bits: u8,
}

/// Whether the first number after the colors of a pixel is alpha.
fn has_alpha(decoder: &mut Decoder<&mut Source<'_>>) -> tiff::TiffResult<bool> {
    let extra = decoder.find_tag_unsigned_vec::<u16>(Tag::ExtraSamples)?;
    Ok(matches!(extra.unwrap_or_default().first(), Some(1 | 2)))
}

fn page(decoder: &mut Decoder<&mut Source<'_>>, limits: &Limits) -> Result<Page> {
    let problem = |error| tiff_error(error, limits);
    check_packing(decoder).map_err(problem)??;
    let (width, height) = decoder.dimensions().map_err(problem)?;
    let color = decoder.colortype().map_err(problem)?;
    let form = match color {
        // A scan in black and white packs eight pixels in a byte.
        ColorType::Gray(1) => Some(Form::BlackAndWhite),
        ColorType::Gray(8 | 16) => Some(Form::Gray),
        // The decoder has no name of its own for gray with alpha.
        ColorType::Multiband {
            bit_depth: 8 | 16,
            num_samples: 2,
        } if has_alpha(decoder).map_err(problem)? => Some(Form::GrayAlpha),
        ColorType::RGB(8 | 16) => Some(Form::Rgb),
        ColorType::RGBA(8 | 16) => Some(Form::Rgba),
        ColorType::CMYK(8 | 16) => Some(Form::Cmyk),
        _ => None,
    };
    let planar = decoder
        .find_tag_unsigned::<u16>(Tag::PlanarConfiguration)
        .map_err(problem)?;
    // Each plane would be a pass of its own over the image.
    let is_planar = planar == Some(PlanarConfiguration::Planar.to_u16()) && color.num_samples() > 1;
    Ok(Page {
        size: [width, height],
        form: form.filter(|_| !is_planar),
        bits: color.bit_depth(),
    })
}

/// Decodes one page. Its strips and tiles go into the result one after the other, so the file and
/// the result are never in memory together.
pub(crate) fn decode(
    source: &mut Source<'_>,
    size: Size,
    limits: &Limits,
    may_have_gaps: bool,
) -> Result<Decoded> {
    let page = open(source.restart(), limits).and_then(|mut decoder| page(&mut decoder, limits));
    let page = source.settle(page)?;
    check_result(page.size, size, limits)?;
    let is_deep = page.bits > 8;
    // `image` does not know gray with alpha.
    if let Some(form) = page.form
        && (!is_deep || form == Form::GrayAlpha)
    {
        let [width, height] = page.size.map(u64::from);
        let bytes = width * height * form.channels();
        // Two steps are better than one if there is enough memory: the average of a small result is
        // the same as that of the other formats.
        let side = match check_whole(page.size, bytes, limits) {
            Ok(()) => Size::Full,
            Err(_) => size,
        };
        return parts(source, side, limits, may_have_gaps);
    }
    match whole::decode(source, Format::Tiff, size, limits) {
        Err(Error::Limit { .. }) if page.form.is_some() => {}
        Err(Error::EndMissing | Error::Damaged { .. }) if page.form.is_some() && may_have_gaps => {}
        Err(error @ Error::Limit { .. }) if !matches!(size, Size::Full) => {
            return Err(match page.form {
                None => not_in_parts(),
                Some(_) => error,
            });
        }
        decoded => return decoded,
    }
    parts(source, size, limits, may_have_gaps)
}

impl Form {
    /// The bytes of a pixel in the result.
    fn channels(self) -> u64 {
        match self {
            Self::BlackAndWhite | Self::Gray => 1,
            Self::Rgb | Self::Cmyk => 3,
            Self::GrayAlpha | Self::Rgba => 4,
        }
    }
}

/// Reads one page by its strips or tiles.
fn parts(
    source: &mut Source<'_>,
    size: Size,
    limits: &Limits,
    may_have_gaps: bool,
) -> Result<Decoded> {
    let parts = read_parts(source, size, limits, may_have_gaps);
    source.settle(parts)
}

fn read_parts(
    source: &mut Source<'_>,
    size: Size,
    limits: &Limits,
    may_have_gaps: bool,
) -> Result<Decoded> {
    let stop = source.stop();
    let mut decoder = open(source.restart(), limits)?;
    let Page {
        size: whole,
        form,
        bits: depth_of_file,
    } = page(&mut decoder, limits)?;
    let direction = direction(&mut decoder).map_err(|error| tiff_error(error, limits))?;
    let form = form.ok_or_else(not_in_parts)?;
    let mut lost = Lost::default();
    // The readers of a row differ only in the form of its pixels.
    macro_rules! draw {
        ($channels:literal, $pixels:expr) => {{
            let mut canvas = Canvas::<$channels>::new(whole, size.side(), limits, stop)?;
            let part = Part {
                form,
                limits,
                may_have_gaps,
                stop,
            };
            part.each_row(&mut decoder, whole, &mut lost, |at, columns, row| {
                canvas.add(at, 1, $pixels(row).take(columns as usize));
            })?;
            canvas.finish(stop)?
        }};
    }
    let image = match form {
        Form::BlackAndWhite => draw!(1, bits),
        Form::Gray => draw!(1, same::<1>),
        Form::GrayAlpha => draw!(4, gray_alpha),
        Form::Rgb => draw!(3, same::<3>),
        Form::Rgba => draw!(4, same::<4>),
        Form::Cmyk => draw!(3, cmyk),
    };
    let mut notes = depth(depth_of_file);
    notes.extend(lost.note(match form.channels() {
        4 => Instead::Transparent,
        _ => Instead::White,
    })?);
    Ok(Decoded {
        image,
        direction,
        notes,
    })
}

/// How the strips or tiles of a page are read.
struct Part<'a> {
    form: Form,
    limits: &'a Limits,
    may_have_gaps: bool,
    stop: &'a Stop,
}

impl Part<'_> {
    /// Gives each row of each strip or tile with its place and the number of its pixels.
    fn each_row(
        &self,
        decoder: &mut Decoder<&mut Source<'_>>,
        [width, height]: [u32; 2],
        lost: &mut Lost,
        mut draw: impl FnMut([u32; 2], u32, &[u8]),
    ) -> Result<()> {
        let problem = |error| tiff_error(error, self.limits);
        let count = match decoder.get_chunk_type() {
            ChunkType::Strip => decoder.strip_count(),
            ChunkType::Tile => decoder.tile_count(),
        }
        .map_err(problem)?;
        let (part_width, part_height) = decoder.chunk_dimensions();
        if part_width == 0 || part_height == 0 {
            return Err(Error::damaged("a strip or tile has no pixels"));
        }
        let across = width.div_ceil(part_width);
        for index in 0..count {
            self.stop.check()?;
            let (x, y) = (
                index % across * part_width,
                u64::from(index / across) * u64::from(part_height),
            );
            let Some(y) = u32::try_from(y).ok().filter(|&y| y < height) else {
                return Err(Error::damaged(
                    "the TIFF has more strips or tiles than rows",
                ));
            };
            let (columns, _) = decoder.chunk_data_dimensions(index);
            let part = decoder.read_chunk(index).map_err(problem);
            let part = match decoder.inner().settle(part) {
                Ok(part) => part,
                Err(error) => {
                    allow_gap(error, self.may_have_gaps)?;
                    lost.add(y, part_height.min(height - y));
                    continue;
                }
            };
            lost.has_any = true;
            let row_bytes = match self.form {
                Form::BlackAndWhite => columns.div_ceil(8) as usize,
                Form::Gray => columns as usize,
                Form::GrayAlpha => columns as usize * 2,
                Form::Rgb => columns as usize * 3,
                Form::Rgba | Form::Cmyk => columns as usize * 4,
            };
            let row_bytes = row_bytes.max(1);
            match part {
                DecodingResult::U8(samples) => {
                    for (y, row) in (y..height).zip(samples.chunks_exact(row_bytes)) {
                        self.stop.check()?;
                        draw([x, y], columns, row);
                    }
                }
                DecodingResult::U16(samples) => {
                    let mut short = Vec::new();
                    for (y, row) in (y..height).zip(samples.chunks_exact(row_bytes)) {
                        self.stop.check()?;
                        short.clear();
                        short.extend(row.iter().map(|sample| rounded(*sample)));
                        draw([x, y], columns, &short);
                    }
                }
                _ => return Err(not_in_parts()),
            }
        }
        Ok(())
    }
}

/// The rows of strips and tiles that could not be read.
#[derive(Default)]
struct Lost {
    rows: u32,
    /// The first row of the last lost part. Tiles beside each other share their rows.
    last: Option<u32>,
    has_any: bool,
}

impl Lost {
    fn add(&mut self, row: u32, rows: u32) {
        if self.last != Some(row) {
            self.last = Some(row);
            self.rows += rows;
        }
    }

    fn note(self, instead: Instead) -> Result<Option<Note>> {
        if self.last.is_none() {
            return Ok(None);
        }
        if !self.has_any {
            return Err(Error::damaged("no strip or tile of the TIFF can be read"));
        }
        Ok(Some(Note::Rows {
            missing: Some(self.rows),
            why: None,
            instead,
        }))
    }
}

/// The pixels of a row in black and white, the first in the highest bit.
fn bits(row: &[u8]) -> impl Iterator<Item = [u8; 1]> + '_ {
    row.iter().flat_map(|byte| {
        (0..8)
            .rev()
            .map(move |bit| [if byte >> bit & 1 == 1 { 255 } else { 0 }])
    })
}

/// The conversion the image crate uses for a TIFF it decodes whole.
fn cmyk(row: &[u8]) -> impl Iterator<Item = [u8; 3]> + '_ {
    same::<4>(row).map(|[cyan, magenta, yellow, black]| {
        let key = 1.0 - f32::from(black) / 255.0;
        [cyan, magenta, yellow].map(|ink| ((255.0 - f32::from(ink)) * key) as u8)
    })
}

fn not_in_parts() -> Error {
    Error::not_supported("a TIFF with these colors that is too large to be decoded whole")
}

fn tiff_error(error: TiffError, limits: &Limits) -> Error {
    match error {
        TiffError::LimitsExceeded => Error::Limit {
            kind: LimitKind::DecoderBytes,
            most: limits.decoder_bytes,
            needed: None,
        },
        TiffError::UnsupportedError(error) => Error::not_supported(error.to_string()),
        // It says this for a fax with more than 65,535 rows in one strip.
        TiffError::IntSizeError => Error::not_supported("a TIFF with a strip of this size"),
        TiffError::IoError(error) => data_error(&error),
        error => Error::damaged(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;
    use crate::samples::{SIZE, opaque_result, pixel, result};
    use image::{DynamicImage, GenericImageView as _, ImageFormat, RgbImage};

    fn reduced(bytes: &[u8], side: u32, may_have_gaps: bool, stop: &Stop) -> Result<Decoded> {
        let mut input = Cursor::new(bytes);
        let mut source = Source::new(&mut input, stop);
        parts(
            &mut source,
            Size::Within(side),
            &Limits::default(),
            may_have_gaps,
        )
    }

    fn image(bytes: &[u8], side: u32) -> DynamicImage {
        reduced(bytes, side, false, &Stop::new()).unwrap().image
    }

    fn tiff_of(
        write: impl FnOnce(&mut tiff::encoder::TiffEncoder<Cursor<&mut Vec<u8>>>),
    ) -> Vec<u8> {
        let mut bytes = Vec::new();
        write(&mut tiff::encoder::TiffEncoder::new(Cursor::new(&mut bytes)).unwrap());
        bytes
    }

    fn rgb() -> Vec<u8> {
        let pixels = (0..SIZE[1]).flat_map(|y| (0..SIZE[0]).map(move |x| pixel(x, y)));
        pixels.flat_map(|[r, g, b, _]| [r, g, b]).collect()
    }

    fn strips(rows: u32) -> Vec<u8> {
        tiff_of(|encoder| {
            let mut image = encoder
                .new_image::<tiff::encoder::colortype::RGB8>(SIZE[0], SIZE[1])
                .unwrap();
            image.rows_per_strip(rows).unwrap();
            image.write_data(&rgb()).unwrap();
        })
    }

    #[test]
    fn a_tiff_is_the_average_of_its_blocks() {
        use tiff::encoder::colortype::{CMYK8, Gray8, RGB16, RGBA8};
        let pixels = || (0..SIZE[1]).flat_map(|y| (0..SIZE[0]).map(move |x| pixel(x, y)));
        let rgba: Vec<u8> = pixels().flatten().collect();
        let wide: Vec<u16> = rgb()
            .iter()
            .map(|&sample| u16::from(sample) * 257)
            .collect();
        let sixteen = tiff_of(|encoder| {
            let mut image = encoder.new_image::<RGB16>(SIZE[0], SIZE[1]).unwrap();
            image.rows_per_strip(5).unwrap();
            image.write_data(&wide).unwrap();
        });
        for side in [7, 20, 2048] {
            for (bytes, layout) in [
                (strips(1), "1 row a strip"),
                (strips(5), "5 rows a strip"),
                (strips(43), "43 rows a strip"),
                (sixteen.clone(), "16 bits"),
            ] {
                assert_eq!(
                    image(&bytes, side),
                    opaque_result(side),
                    "side {side}, {layout}"
                );
            }
            let alpha = tiff_of(|encoder| {
                encoder
                    .write_image::<RGBA8>(SIZE[0], SIZE[1], &rgba)
                    .unwrap();
            });
            assert_eq!(image(&alpha, side), result(side), "RGBA, side {side}");
        }

        // Gray and CMYK against the whole decode of the image crate.
        let gray: Vec<u8> = rgb().chunks(3).map(|pixel| pixel[0]).collect();
        let encoded = [
            tiff_of(|encoder| {
                encoder
                    .write_image::<Gray8>(SIZE[0], SIZE[1], &gray)
                    .unwrap()
            }),
            tiff_of(|encoder| {
                encoder
                    .write_image::<CMYK8>(SIZE[0], SIZE[1], &rgba)
                    .unwrap()
            }),
        ];
        for bytes in encoded {
            let whole = image::load_from_memory_with_format(&bytes, ImageFormat::Tiff).unwrap();
            let reduced = image(&bytes, 2048);
            for (x, y, pixel) in whole.pixels() {
                assert_eq!(reduced.get_pixel(x, y), pixel, "{x} {y}");
            }
        }
    }

    /// An uncompressed TIFF with `entries` and its one strip or its tiles after them, for the
    /// layouts the encoder does not write.
    fn raw_tiff(entries: &[(u16, u32)], parts: &[Vec<u8>], tiles: bool) -> Vec<u8> {
        let (offsets, counts) = if tiles { (324, 325) } else { (273, 279) };
        let mut tags: Vec<(u16, u32, Vec<u32>)> = entries
            .iter()
            .map(|&(tag, value)| (tag, 1, vec![value]))
            .collect();
        let lengths: Vec<u32> = parts.iter().map(|part| part.len() as u32).collect();
        tags.push((offsets, lengths.len() as u32, Vec::new()));
        tags.push((counts, lengths.len() as u32, lengths.clone()));
        tags.sort_by_key(|(tag, ..)| *tag);
        // Header, directory, then the two lists, then the parts.
        let lists = 8 + 2 + tags.len() as u32 * 12 + 4;
        let data = lists + lengths.len() as u32 * 8;
        let mut starts = Vec::new();
        let mut next = data;
        for length in &lengths {
            starts.push(next);
            next += length;
        }
        let mut bytes = b"II*\0\x08\0\0\0".to_vec();
        bytes.extend((tags.len() as u16).to_le_bytes());
        for (tag, count, values) in &tags {
            bytes.extend(tag.to_le_bytes());
            // The decoder wants short numbers for the kind of a number that is no color.
            let kind = if *tag == 338 { 3u16 } else { 4 };
            bytes.extend(kind.to_le_bytes());
            bytes.extend(count.to_le_bytes());
            let value = if *count > 1 {
                lists + if *tag == offsets { 0 } else { *count * 4 }
            } else if *tag == offsets {
                starts[0]
            } else {
                values[0]
            };
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend([0; 4]);
        for value in starts.iter().chain(&lengths) {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend(parts.concat());
        bytes
    }

    const BLACK_AND_WHITE: [(u16, u32); 5] =
        [(256, SIZE[0]), (257, SIZE[1]), (258, 1), (259, 1), (277, 1)];

    fn white(x: u32, y: u32) -> bool {
        (x / 3 + y / 5).is_multiple_of(2) || x == y
    }

    /// `rows` of `columns` pixels packed into bytes, from the corner `at`.
    fn packed(at: [u32; 2], [columns, rows]: [u32; 2]) -> Vec<u8> {
        (at[1]..at[1] + rows)
            .flat_map(|y| {
                (0..columns.div_ceil(8)).map(move |byte| {
                    (0..8).fold(0, |bits, bit| {
                        bits << 1 | u8::from(white(at[0] + byte * 8 + bit, y))
                    })
                })
            })
            .collect()
    }

    #[test]
    fn a_scan_in_black_and_white_keeps_every_pixel() {
        let strip = packed([0, 0], SIZE);
        for white_is_zero in [false, true] {
            let mut entries = BLACK_AND_WHITE.to_vec();
            entries.push((262, u32::from(!white_is_zero)));
            entries.push((278, SIZE[1]));
            let bytes = raw_tiff(&entries, std::slice::from_ref(&strip), false);
            let whole = image::load_from_memory_with_format(&bytes, ImageFormat::Tiff).unwrap();
            for (x, y, found) in image(&bytes, 2048).into_rgba8().enumerate_pixels() {
                let gray = if white(x, y) != white_is_zero { 255 } else { 0 };
                assert_eq!(found.0, [gray, gray, gray, 255], "{x} {y}");
                assert_eq!(whole.get_pixel(x, y), *found, "{x} {y}");
            }
        }
        for (x, y, found) in image(&tiles(), 2048).into_rgba8().enumerate_pixels() {
            let gray = if white(x, y) { 255 } else { 0 };
            assert_eq!(found.0, [gray, gray, gray, 255], "{x} {y}");
        }
    }

    /// Tiles of 16 pixels a side, the last ones wider than the picture.
    fn tiles() -> Vec<u8> {
        let mut entries = BLACK_AND_WHITE.to_vec();
        entries.extend([(262, 1), (322, 16), (323, 16)]);
        let tiles: Vec<Vec<u8>> = (0..SIZE[1].div_ceil(16))
            .flat_map(|y| {
                (0..SIZE[0].div_ceil(16)).map(move |x| packed([x * 16, y * 16], [16, 16]))
            })
            .collect();
        raw_tiff(&entries, &tiles, true)
    }

    #[test]
    fn a_tile_of_billions_of_columns_is_refused_before_decoding() {
        let entries = [
            (256, 8),
            (257, 8),
            (258, 8),
            (259, 1),
            (262, 2),
            (277, 4),
            (322, 0xffff_fff0),
            (323, 16),
        ];
        let bytes = raw_tiff(&entries, &[vec![0; 64]], true);
        let stop = Stop::new();
        let mut input = Cursor::new(&bytes);
        let mut source = Source::new(&mut input, &stop);
        let refusals = [
            decode(&mut source, Size::Within(20), &Limits::default(), false).err(),
            reduced(&bytes, 20, false, &stop).err(),
        ];
        for refusal in refusals {
            assert!(
                matches!(
                    refusal,
                    Some(Error::Limit {
                        kind: LimitKind::DecoderBytes,
                        most: 100_663_296,
                        // One row would take 16 GiB.
                        needed: Some(17_179_869_120),
                    })
                ),
                "{refusal:?}"
            );
        }
    }

    #[test]
    fn cut_short_or_canceled_data_is_an_error() {
        let picture = RgbImage::from_fn(SIZE[0], SIZE[1], |x, y| {
            let [red, green, blue, _] = pixel(x, y);
            image::Rgb([red, green, blue])
        });
        let mut bytes = Cursor::new(Vec::new());
        picture.write_to(&mut bytes, ImageFormat::Tiff).unwrap();
        let bytes = bytes.into_inner();
        let error = |bytes, stop: &Stop| reduced(bytes, 20, false, stop).err();
        for cut in [&bytes[..bytes.len() / 2], b"II*\0"] {
            let error = error(cut, &Stop::new());
            assert!(
                matches!(error, Some(Error::EndMissing | Error::Damaged { .. })),
                "{error:?}"
            );
        }
        let stop = Stop::new();
        stop.stop();
        assert!(matches!(error(&bytes, &stop), Some(Error::Stopped)));
    }

    #[test]
    fn the_strips_and_tiles_before_the_cut_are_shown_if_the_caller_wants_them() {
        // The encoder puts the list of entries at the end, so a cut file needs one that is before
        // the pixels.
        let mut entries = vec![(256, SIZE[0]), (257, SIZE[1]), (258, 8), (259, 1), (262, 2)];
        entries.extend([(277, 3), (278, 5)]);
        let row = SIZE[0] as usize * 3;
        let parts: Vec<Vec<u8>> = rgb().chunks(row * 5).map(<[u8]>::to_vec).collect();
        let bytes = raw_tiff(&entries, &parts, false);
        // The last strip has 3 rows. This takes a part of the one before it too.
        let cut = &bytes[..bytes.len() - row * 3 - 1];
        let decoded = reduced(cut, 2048, true, &Stop::new()).unwrap();
        let rows = |decoded: &Decoded| match decoded.notes[..] {
            [
                Note::Rows {
                    missing,
                    why: None,
                    instead: Instead::White,
                },
            ] => missing,
            _ => panic!("{:?}", decoded.notes),
        };
        assert_eq!(rows(&decoded), Some(8));
        let full = opaque_result(2048).into_rgba8();
        for (x, y, found) in decoded.image.into_rgba8().enumerate_pixels() {
            let wanted = if y < 35 {
                full.get_pixel(x, y).0
            } else {
                [255; 4]
            };
            assert_eq!(found.0, wanted, "{x} {y}");
        }

        // The last two tiles of the last row are lost, and with them parts of 11 rows.
        let bytes = tiles();
        let decoded = reduced(&bytes[..bytes.len() - 40], 2048, true, &Stop::new()).unwrap();
        assert_eq!(rows(&decoded), Some(11));

        let error = reduced(&bytes[..bytes.len() - 32 * 12], 2048, true, &Stop::new());
        assert!(matches!(error.err(), Some(Error::Damaged { .. })));
    }
    #[test]
    fn gray_with_alpha_becomes_rgba() {
        let pixels = || (0..SIZE[1]).flat_map(|y| (0..SIZE[0]).map(move |x| pixel(x, y)));
        for (bits, alpha) in [(8, 2), (16, 2), (8, 1)] {
            let samples = pixels().flat_map(|[gray, _, _, alpha]| [gray, alpha]);
            let data = match bits {
                8 => samples.collect(),
                _ => samples.flat_map(|sample| [sample, sample]).collect(),
            };
            let entries = [
                (256, SIZE[0]),
                (257, SIZE[1]),
                (258, bits),
                (259, 1),
                (262, 1),
                (277, 2),
                (278, SIZE[1]),
                (338, alpha),
            ];
            let tiff = |entries: &[(u16, u32)]| {
                let data: Vec<u8> = Vec::clone(&data);
                let bytes = raw_tiff(entries, &[data], false);
                let stop = Stop::new();
                let mut source = Source::new(Cursor::new(bytes), &stop);
                decode(&mut source, Size::Full, &Limits::default(), false)
            };
            let decoded = tiff(&entries).unwrap();
            assert_eq!(decoded.notes, depth(bits as u8));
            let DynamicImage::ImageRgba8(image) = decoded.image else {
                panic!("{:?}", decoded.image.color());
            };
            for (found, [gray, _, _, alpha]) in image.pixels().zip(pixels()) {
                assert_eq!(found.0, [gray, gray, gray, alpha]);
            }
            // The second number can be something else.
            let error = tiff(&entries[..7]).err();
            assert!(
                matches!(error, Some(Error::NotSupported { .. })),
                "{error:?}"
            );
        }
    }

    #[test]
    fn a_stop_ends_the_rows_of_a_strip() {
        let bytes = strips(SIZE[1]);
        let stop = Stop::new();
        let mut source = Source::new(Cursor::new(bytes), &stop);
        let limits = Limits::default();
        let mut decoder = open(&mut source, &limits).unwrap();
        let part = Part {
            form: Form::Rgb,
            limits: &limits,
            may_have_gaps: false,
            stop: &stop,
        };
        let mut rows = 0;
        let result = part.each_row(&mut decoder, SIZE, &mut Lost::default(), |_, _, _| {
            rows += 1;
            if rows == 5 {
                stop.stop();
            }
        });
        assert!(matches!(result, Err(Error::Stopped)), "{result:?}");
        assert_eq!(rows, 5);
    }
}
