mod fax;
mod frame;
mod list;

use std::cell::RefCell;
use std::collections::HashSet;
use std::io::{self, Read, Seek, SeekFrom};
use std::ops::Not;
use std::rc::Rc;

use tiff::decoder::ifd::Value;
use tiff::decoder::{Decoder, DecodingResult, Limits as TiffLimits};
use tiff::tags::{CompressionMethod, PlanarConfiguration, Tag};
use tiff::{ColorType, TiffError, TiffUnsupportedError};
use uturis_base::{Error, Gap, Instead, LimitKind, Limits, Result, Source, Stop};

use crate::info::{Channels, Direction, Info, Profile, Resolution};
use crate::pixels::{
    Decoded, Note, allow_gap, check_result, check_whole, data_error, depth, limit, rounded,
};
use crate::reduce::{Alpha, Canvas, Channel, gray_alpha, same};
use crate::{Format, Size, whole};
use fax::Damage;
use frame::{Facts, FrameFile, Shared};
use list::{Form as Numbering, List};

/// The places of the pages in a file.
pub(crate) struct Pages {
    pub places: Vec<u64>,
    /// Whether the list ends early.
    pub has_gap: bool,
}

/// Follows the list of pages without a look at what is in them.
pub(crate) fn pages(source: &mut Source<'_>, size: u64, limits: &Limits) -> Result<Pages> {
    let mut places = Vec::new();
    let result = follow(source, size, limits, &mut places);
    let mut has_gap = false;
    if let Err(error) = source.settle(result) {
        allow_gap(error, !places.is_empty())?;
        has_gap = true;
    }
    Ok(Pages { places, has_gap })
}

fn follow(
    source: &mut Source<'_>,
    size: u64,
    limits: &Limits,
    places: &mut Vec<u64>,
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
        // Some programs write no place of a next page if the last entry ends the file.
        if link == size {
            return Ok(());
        }
        place = head.number(link, head.size())?;
    }
    Ok(())
}

/// Whether two strips or tiles that follow each other are both behind the end of the file. One
/// wrong number cannot do that.
pub(crate) fn is_cut(source: &mut Source<'_>, size: u64, page: Option<u64>) -> Result<bool> {
    let list = match list(source, page) {
        Ok(list) => list,
        Err(error @ (Error::Read(_) | Error::Stopped | Error::OutOfTime)) => return Err(error),
        Err(_) => return Ok(false),
    };
    let (places, sizes) = match list.find(Tag::StripOffsets) {
        Some(_) => (Tag::StripOffsets, Tag::StripByteCounts),
        None => (Tag::TileOffsets, Tag::TileByteCounts),
    };
    let mut numbers = |tag| match list.find(tag) {
        Some(entry) => list.numbers(source, entry),
        None => Ok(None),
    };
    let places = numbers(places)?.unwrap_or_default();
    let sizes = numbers(sizes)?.unwrap_or_default();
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

/// The entries of the page at this place, or of the first one.
fn list(source: &mut Source<'_>, page: Option<u64>) -> Result<List> {
    let mut numbers = Numbers::new(source.restart())?;
    let form = Numbering {
        is_little: numbers.is_little,
        is_big: numbers.is_big,
    };
    let place = match page {
        Some(page) => Ok(page),
        None => numbers.first(),
    };
    let place = source.settle(place)?;
    List::read(source, form, place)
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

pub(crate) fn info(
    source: &mut Source<'_>,
    page: Option<u64>,
    frames: u32,
    limits: &Limits,
) -> Result<Info> {
    let page = Page::new(source, page, limits)?;
    let info = read_info(&page, frames);
    page.settle(info)
}

/// A page of the file, which can be opened several times.
struct Page<'a, 's> {
    source: Shared<'a, 's>,
    list: List,
    limits: &'a Limits,
}

type PageDecoder<'a, 's> = Decoder<FrameFile<'a, 's>>;

impl<'a, 's: 'a> Page<'a, 's> {
    fn new(source: &'a mut Source<'s>, place: Option<u64>, limits: &'a Limits) -> Result<Self> {
        Ok(Self {
            list: list(source, place)?,
            source: Rc::new(RefCell::new(source)),
            limits,
        })
    }

    fn head(&self) -> Result<Head> {
        let head = read_head(self);
        self.settle(head)
    }

    fn settle<T>(&self, result: Result<T>) -> Result<T> {
        self.source.borrow_mut().settle(result)
    }

    /// The page as a new file, for a decoder. `plane` chooses one color if each is stored alone.
    fn file(&self, plane: Option<u16>) -> Result<FrameFile<'a, 's>> {
        FrameFile::new(&self.source, &self.list, plane, self.limits)
    }

    fn decoder(&self, plane: Option<u16>) -> Result<(PageDecoder<'a, 's>, Facts)> {
        let file = self.file(plane)?;
        let facts = file.facts.clone();
        let decoder = Decoder::new(file).map_err(|error| tiff_error(error, self.limits))?;
        Ok((decoder.with_limits(tiff_limits(self.limits)), facts))
    }
}

/// The number for a palette. Its colors have 16 bits.
const PALETTE: u16 = 3;

fn read_info(page: &Page<'_, '_>, frames: u32) -> Result<Info> {
    let problem = |error| tiff_error(error, page.limits);
    let (mut decoder, facts) = page.decoder(None)?;
    let (width, height) = decoder.dimensions().map_err(problem)?;
    let photometric = decoder.find_tag_unsigned::<u16>(Tag::PhotometricInterpretation);
    let photometric = match facts.is_palette {
        true => PALETTE,
        false => photometric.map_err(problem)?.unwrap_or(0),
    };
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
        direction: direction(&mut decoder),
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

/// A picture with a direction that has no sense is upright.
fn direction(decoder: &mut Decoder<impl Read + Seek>) -> Direction {
    let value = decoder.find_tag(Tag::Orientation).ok().flatten();
    let direction = value.and_then(|value| Direction::from_exif(value.into_u16().ok()?));
    direction.unwrap_or_default()
}

fn tiff_limits(limits: &Limits) -> TiffLimits {
    let most = usize::try_from(limits.decoder_bytes).unwrap_or(usize::MAX);
    let mut own = TiffLimits::default();
    own.decoding_buffer_size = most;
    own.intermediate_buffer_size = most;
    own.ifd_value_size = most;
    own
}

/// Refuses a page if a row of a strip or tile is over the limit. The decoder may allocate one such
/// row from the declared width alone, which a file of a few bytes can put near 2^32 pixels.
fn check_row(decoder: &mut PageDecoder<'_, '_>, limits: &Limits) -> Result<()> {
    let problem = |error| tiff_error(error, limits);
    let samples = decoder
        .find_tag_unsigned::<u16>(Tag::SamplesPerPixel)
        .map_err(problem)?
        .unwrap_or(1);
    let bits = most_bits(decoder).map_err(problem)?;
    let (columns, _) = decoder.chunk_dimensions();
    let row = (u64::from(columns) * u64::from(samples) * u64::from(bits)).div_ceil(8);
    if row > limits.decoder_bytes {
        return Err(limit(LimitKind::DecoderBytes, limits.decoder_bytes, row));
    }
    Ok(())
}

/// Refuses a page if a strip or tile of all colors together is over the limit, as for a file that
/// stores the colors together. The decoder sees one color at a time. Gives the bytes of such a part.
fn check_planes(decoder: &PageDecoder<'_, '_>, color: ColorType, limits: &Limits) -> Result<u64> {
    let (columns, rows) = decoder.chunk_data_dimensions(0);
    let pixels = u64::from(columns) * u64::from(rows);
    let bits = pixels.saturating_mul(u64::from(color.num_samples()) * u64::from(color.bit_depth()));
    let bytes = bits.div_ceil(8);
    if bytes > limits.decoder_bytes {
        return Err(limit(LimitKind::DecoderBytes, limits.decoder_bytes, bytes));
    }
    Ok(bytes)
}

/// How the pixels of a page are stored, if it can be read by its strips or tiles.
#[derive(Clone, Debug, PartialEq)]
enum Form {
    BlackAndWhite,
    /// Several pixels in a byte, each with so many bits.
    FewGrays(u8),
    Gray,
    GrayAlpha,
    Rgb,
    Rgba,
    Cmyk,
    /// The brightness and two differences of color.
    YCbCr,
    /// The colors, and the bits of a number for one of them.
    Palette(Vec<[u8; 3]>, u8),
}

/// The head of a page.
struct Head {
    size: [u32; 2],
    /// `None` for a page that only the crate `image` can read, if at all.
    form: Option<Form>,
    bits: u8,
    /// For a page with alpha.
    alpha: Alpha,
    /// How many colors are stored alone, each in strips or tiles of its own.
    planes: Option<u16>,
    /// The bytes of a strip or tile of all these colors together.
    plane_bytes: u64,
}

/// What the first number after the colors of a pixel is, if it is alpha.
fn alpha(decoder: &mut PageDecoder<'_, '_>) -> tiff::TiffResult<Option<Alpha>> {
    let extra = decoder.find_tag_unsigned_vec::<u16>(Tag::ExtraSamples)?;
    Ok(match extra.unwrap_or_default().first() {
        Some(1) => Some(Alpha::Multiplied),
        Some(2) => Some(Alpha::Straight),
        _ => None,
    })
}

fn read_head(page: &Page<'_, '_>) -> Result<Head> {
    let limits = page.limits;
    let problem = |error| tiff_error(error, limits);
    let (mut decoder, facts) = page.decoder(None)?;
    check_row(&mut decoder, limits)?;
    // TIFF 6.0 defaults to unsigned integers. The fallback decoder assumes floats
    // for 32-bit RGB when the tag is absent.
    if most_bits(&mut decoder).map_err(problem)? == 32
        && decoder
            .find_tag(Tag::SampleFormat)
            .map_err(problem)?
            .is_none()
    {
        return Err(rare_colors());
    }
    let (width, height) = decoder.dimensions().map_err(problem)?;
    let color = decoder.colortype().map_err(problem)?;
    let alpha = alpha(&mut decoder).map_err(problem)?;
    let form = match color {
        ColorType::Gray(bits @ (1 | 2 | 4 | 8)) if facts.is_palette => {
            Some(Form::Palette(palette(&mut decoder, limits)?, bits))
        }
        // The new file says that these numbers are shades of gray.
        _ if facts.is_palette => {
            return Err(Error::not_supported("a TIFF with this kind of palette"));
        }
        // A scan in black and white packs eight pixels in a byte.
        ColorType::Gray(1) => Some(Form::BlackAndWhite),
        ColorType::Gray(bits @ (2 | 4)) => Some(Form::FewGrays(bits)),
        ColorType::Gray(8 | 16) => Some(Form::Gray),
        // The decoder has no name of its own for gray with alpha.
        ColorType::Multiband {
            bit_depth: 8 | 16,
            num_samples: 2,
        } if alpha.is_some() => Some(Form::GrayAlpha),
        // Two values, and nobody knows what the second one is.
        ColorType::Multiband { .. } => return Err(rare_colors()),
        ColorType::RGB(8 | 16) => Some(Form::Rgb),
        ColorType::RGBA(8 | 16) => Some(Form::Rgba),
        ColorType::CMYK(8 | 16) => Some(Form::Cmyk),
        ColorType::YCbCr(8) => Some(Form::YCbCr),
        _ => None,
    };
    let planar = decoder
        .find_tag_unsigned::<u16>(Tag::PlanarConfiguration)
        .map_err(problem)?;
    let is_planar = planar == Some(PlanarConfiguration::Planar.to_u16()) && color.num_samples() > 1;
    let mut plane_bytes = 0;
    if is_planar {
        let parts = decoder.find_tag_unsigned_vec::<u16>(Tag::ChromaSubsampling);
        // Without the entry, there is one pixel of these colors for four of the brightness.
        if form == Some(Form::YCbCr) && parts.map_err(problem)?.as_deref() != Some(&[1, 1]) {
            return Err(Error::not_supported(
                "a TIFF with fewer pixels for the colors, each stored alone",
            ));
        }
        plane_bytes = check_planes(&decoder, color, limits)?;
    }
    Ok(Head {
        size: [width, height],
        form,
        bits: color.bit_depth(),
        // Without the entry, a fourth number is alpha, and nothing says that the colors are multiplied.
        alpha: alpha.unwrap_or(Alpha::Straight),
        planes: is_planar.then_some(color.num_samples()),
        plane_bytes,
    })
}

/// A palette has all values of red first, then green and blue. They have 16 bits, but some old
/// programs wrote 8 bits into them.
fn palette(decoder: &mut PageDecoder<'_, '_>, limits: &Limits) -> Result<Vec<[u8; 3]>> {
    let values = decoder
        .find_tag_unsigned_vec::<u16>(Tag::ColorMap)
        .map_err(|error| tiff_error(error, limits))?;
    let values = values.ok_or_else(|| Error::damaged("its palette is missing"))?;
    let count = values.len() / 3;
    let is_short = values.iter().all(|value| *value <= u8::MAX.into());
    let shift = if is_short { 0 } else { 8 };
    let color = |index: usize| [0, 1, 2].map(|part| (values[index + part * count] >> shift) as u8);
    Ok((0..count).map(color).collect())
}

/// Decodes one page. Its strips and tiles go into the result one after the other, so the file and
/// the result are never in memory together.
pub(crate) fn decode(
    source: &mut Source<'_>,
    page: Option<u64>,
    size: Size,
    limits: &Limits,
    may_have_gaps: bool,
) -> Result<Decoded> {
    let page = Page::new(source, page, limits)?;
    let head = page.head()?;
    check_result(head.size, size, limits)?;
    let Some(form) = &head.form else {
        // The crate `tiff` cannot read these.
        if head.planes.is_some() && page.list.find(Tag::TileOffsets).is_some() {
            return Err(rare_colors());
        }
        let stop = page.source.borrow().stop();
        let decoded = whole::decode_tiff(page.file(None)?, head.alpha, size, limits, stop);
        return match page.settle(decoded) {
            Err(Error::Limit { .. }) if !matches!(size, Size::Full) => Err(not_in_parts()),
            decoded => decoded,
        };
    };
    let [width, height] = head.size.map(u64::from);
    let bytes = width * height * form.channels();
    // A picture that is in memory as a whole gets smaller in less time. But it has 8 bits and colors
    // that are not multiplied with alpha, so they are rounded before the average.
    let size = match check_whole(head.size, bytes, limits) {
        Ok(()) if !head.is_exact_in_parts(form, size, limits) => Size::Full,
        _ => size,
    };
    let is_deep = head.keeps_deep_alpha(form, size, limits);
    let decoded = read_parts(&page, &head, form, size, is_deep, may_have_gaps);
    page.settle(decoded)
}

impl Head {
    /// Whether a page with alpha has better averages if it gets smaller while it is read, and there
    /// is enough memory for that.
    fn is_exact_in_parts(&self, form: &Form, size: Size, limits: &Limits) -> bool {
        if form.channels() != 4 || size.side() >= self.size[0].max(self.size[1]) {
            return false;
        }
        let sums = Canvas::<4, u8>::sum_bytes(self.size, size.side());
        match self.bits {
            16 => self.keeps_deep_alpha(form, size, limits),
            _ => self.alpha == Alpha::Multiplied && sums <= limits.decoder_bytes,
        }
    }

    /// Whether the numbers of 16 bits stay until they are divided by alpha or added up. A color that
    /// is almost transparent is exact only then. It needs more memory, so a picture with a large
    /// strip or a large result can lose it.
    fn keeps_deep_alpha(&self, form: &Form, size: Size, limits: &Limits) -> bool {
        if form.channels() != 4 || self.bits != 16 {
            return false;
        }
        let is_small = size.side() < self.size[0].max(self.size[1]);
        let result = match (is_small, self.alpha) {
            (true, _) => Canvas::<4, u16>::sum_bytes(self.size, size.side()),
            (false, Alpha::Multiplied) => self.size.map(u64::from).iter().product::<u64>() * 4,
            // Its numbers are only rounded.
            (false, Alpha::Straight) => return false,
        };
        // One color is in memory twice, while it goes to the others.
        let planes = self.plane_bytes + self.plane_bytes / 4;
        let most = limits.decoder_bytes;
        result <= most && result.saturating_add(planes) <= most.saturating_mul(2)
    }
}

impl Form {
    /// The bytes of a pixel in the result.
    fn channels(&self) -> u64 {
        match self {
            Self::BlackAndWhite | Self::FewGrays(_) | Self::Gray => 1,
            Self::Rgb | Self::Cmyk | Self::YCbCr | Self::Palette(..) => 3,
            Self::GrayAlpha | Self::Rgba => 4,
        }
    }

    /// The bytes of a row in a strip or tile, with at most 8 bits for each value. With 16 bits it is
    /// the number of values.
    fn row_bytes(&self, columns: u32) -> usize {
        let columns = columns as usize;
        match self {
            Self::BlackAndWhite => columns.div_ceil(8),
            Self::FewGrays(bits) | Self::Palette(_, bits) => {
                columns.div_ceil(8 / usize::from(*bits))
            }
            Self::Gray => columns,
            Self::GrayAlpha => columns * 2,
            Self::Rgb | Self::YCbCr => columns * 3,
            Self::Rgba | Self::Cmyk => columns * 4,
        }
    }
}

/// Reads one page by its strips or tiles. `is_deep` is for alpha with 16 bits that stay.
fn read_parts(
    page: &Page<'_, '_>,
    head: &Head,
    form: &Form,
    size: Size,
    is_deep: bool,
    may_have_gaps: bool,
) -> Result<Decoded> {
    let limits = page.limits;
    let stop = page.source.borrow().stop();
    let (mut decoder, facts) = page.decoder(None)?;
    let direction = direction(&mut decoder);
    let mut parts = Parts {
        page,
        decoders: match head.planes {
            None => vec![decoder],
            Some(planes) => {
                let planes = (0..planes).map(|plane| Ok(page.decoder(Some(plane))?.0));
                planes.collect::<Result<_>>()?
            }
        },
        form,
        size: head.size,
        may_have_gaps,
        stop,
        lost: Lost::default(),
    };
    // The readers of a row differ only in the form of its pixels.
    macro_rules! draw {
        ($channels:literal, $pixels:expr) => {{
            let canvas = Canvas::<$channels, _>::new(head.size, size.side(), limits, stop)?;
            let mut canvas = match $channels {
                4 => canvas.with_alpha(head.alpha),
                _ => canvas,
            };
            parts.each_row(|at, columns, row| {
                canvas.add(at, 1, $pixels(row).take(columns as usize));
            })?;
            canvas.finish(stop)?
        }};
    }
    let image = match form {
        Form::BlackAndWhite => draw!(1, bits),
        Form::FewGrays(bits) => {
            let step = 255 / ((1_u16 << bits) - 1) as u8;
            draw!(1, |row| few(row, *bits).map(|value| [value * step]))
        }
        Form::Gray => draw!(1, same::<1, u8>),
        Form::GrayAlpha if facts.is_negative && is_deep => {
            draw!(4, |row| negative_gray_alpha::<u16>(row, head.alpha))
        }
        Form::GrayAlpha if facts.is_negative => {
            draw!(4, |row| negative_gray_alpha::<u8>(row, head.alpha))
        }
        Form::GrayAlpha if is_deep => draw!(4, gray_alpha::<u16>),
        Form::GrayAlpha => draw!(4, gray_alpha::<u8>),
        Form::Rgb => draw!(3, same::<3, u8>),
        Form::Rgba if is_deep => draw!(4, same::<4, u16>),
        Form::Rgba => draw!(4, same::<4, u8>),
        Form::Cmyk => draw!(3, cmyk),
        Form::YCbCr => draw!(3, ycbcr),
        Form::Palette(colors, bits) => draw!(3, |row| {
            // A number without a color is black.
            let color = |value| colors.get(usize::from(value)).copied().unwrap_or_default();
            few(row, *bits).map(color)
        }),
    };
    let mut notes = depth(head.bits);
    notes.extend(parts.lost.note(match form.channels() {
        4 => Instead::Transparent,
        _ => Instead::White,
    })?);
    notes.extend(lost_lines(&facts, head.size[1], may_have_gaps)?);
    Ok(Decoded {
        image,
        // The canvas gives colors that are not multiplied.
        alpha: Alpha::Straight,
        direction,
        notes,
    })
}

/// What a person should know about the lines of a fax that got lost on the way.
fn lost_lines(facts: &Facts, height: u32, may_have_gaps: bool) -> Result<Vec<Note>> {
    let Damage { spoiled, missing } = facts.damage.get();
    // Half a page can still be of use. Some lines that look good are in any data.
    let good = height.saturating_sub(spoiled).saturating_sub(missing);
    if good <= height / 10 {
        return Err(Error::damaged("almost all of its lines are lost"));
    }
    let mut notes = Vec::new();
    if spoiled > 0 {
        notes.push(Note::rows(spoiled, Some(Gap::Damaged), Instead::RowAbove));
    }
    if missing > 0 {
        let instead = match facts.is_inverted {
            true => Instead::Black,
            false => Instead::White,
        };
        notes.push(Note::rows(missing, None, instead));
    }
    if !notes.is_empty() {
        allow_gap(Error::damaged("some of its lines are lost"), may_have_gaps)?;
    }
    Ok(notes)
}

/// The numbers of a strip or tile, in the form that a reader of its rows wants.
trait FromFile: Channel + Default {
    fn from_bytes(samples: Vec<u8>) -> Vec<Self>;
    fn from_deep(samples: Vec<u16>) -> Vec<Self>;
    /// How far the number is below this one, or 0 if it is not.
    fn below(self, highest: Self) -> Self;
}

impl FromFile for u8 {
    fn from_bytes(samples: Vec<u8>) -> Vec<Self> {
        samples
    }

    fn from_deep(samples: Vec<u16>) -> Vec<Self> {
        samples.iter().map(|sample| rounded(*sample)).collect()
    }

    fn below(self, highest: Self) -> Self {
        highest.saturating_sub(self)
    }
}

impl FromFile for u16 {
    fn from_bytes(samples: Vec<u8>) -> Vec<Self> {
        samples
            .iter()
            .map(|sample| Self::from(*sample) * 257)
            .collect()
    }

    fn from_deep(samples: Vec<u16>) -> Vec<Self> {
        samples
    }

    fn below(self, highest: Self) -> Self {
        highest.saturating_sub(self)
    }
}

/// The strips or tiles of a page.
struct Parts<'p, 'a, 's> {
    page: &'p Page<'a, 's>,
    /// One, or one for each color that is stored alone.
    decoders: Vec<PageDecoder<'a, 's>>,
    form: &'p Form,
    size: [u32; 2],
    may_have_gaps: bool,
    stop: &'s Stop,
    lost: Lost,
}

impl<'a, 's: 'a> Parts<'_, 'a, 's> {
    /// Gives each row of each strip or tile with its place and the number of its pixels.
    fn each_row<S: FromFile>(&mut self, mut draw: impl FnMut([u32; 2], u32, &[S])) -> Result<()> {
        let [width, height] = self.size;
        let (part_width, part_height) = self.decoders[0].chunk_dimensions();
        if part_width == 0 || part_height == 0 {
            return Err(Error::damaged("a strip or tile has no pixels"));
        }
        let across = width.div_ceil(part_width);
        for (top, left) in (0..height.div_ceil(part_height))
            .flat_map(|top| (0..across).map(move |left| (top, left)))
        {
            self.stop.check()?;
            let (x, y) = (left * part_width, top * part_height);
            let part = self.read(top * across + left);
            let (columns, samples) = match self.page.settle(part) {
                Ok(part) => part,
                Err(error) => {
                    allow_gap(error, self.may_have_gaps)?;
                    self.lost.add(y, part_height.min(height - y));
                    continue;
                }
            };
            self.lost.has_any = true;
            let row_bytes = self.form.row_bytes(columns);
            for (y, row) in (y..height).zip(samples.chunks_exact(row_bytes.max(1))) {
                self.stop.check()?;
                draw([x, y], columns, row);
            }
        }
        Ok(())
    }

    /// The columns of a strip or tile that belong to the picture, and its pixels.
    fn read<S: FromFile>(&mut self, index: u32) -> Result<(u32, Vec<S>)> {
        let limits = self.page.limits;
        let problem = |error| tiff_error(error, limits);
        let mut columns = 0;
        let count = self.decoders.len();
        let mut pixels = Vec::new();
        for (plane, decoder) in self.decoders.iter_mut().enumerate() {
            (columns, _) = decoder.chunk_data_dimensions(index);
            let samples = match decoder.read_chunk(index).map_err(problem)? {
                DecodingResult::U8(samples) => S::from_bytes(samples),
                DecodingResult::U16(samples) => S::from_deep(samples),
                _ => return Err(rare_colors()),
            };
            let end = decoder.inner().finish();
            end.map_err(|error| problem(TiffError::IoError(error)))?;
            if count == 1 {
                return Ok((columns, samples));
            }
            // One color after the other, so that they are not twice in the memory.
            pixels.resize(samples.len() * count, S::default());
            for (pixel, sample) in pixels.chunks_exact_mut(count).zip(samples) {
                pixel[plane] = sample;
            }
        }
        Ok((columns, pixels))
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
        Ok(Some(Note::rows(self.rows, None, instead)))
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

/// The numbers of a row with at most 8 bits each, the first in the highest bits.
fn few(row: &[u8], bits: u8) -> impl Iterator<Item = u8> + '_ {
    let mask = ((1_u16 << bits) - 1) as u8;
    row.iter().flat_map(move |byte| {
        let shifts = (0..8 / bits).rev().map(move |place| place * bits);
        shifts.map(move |shift| byte >> shift & mask)
    })
}

/// Gray where the highest number is black, with alpha, as RGBA. If the numbers are multiplied, alpha
/// is the highest one that a pixel can have.
fn negative_gray_alpha<S>(row: &[S], kind: Alpha) -> impl Iterator<Item = [S; 4]> + '_
where
    S: FromFile + Not<Output = S>,
{
    gray_alpha(row).map(move |[gray, _, _, alpha]| {
        let gray = match kind {
            Alpha::Straight => !gray,
            Alpha::Multiplied => gray.below(alpha),
        };
        [gray, gray, gray, alpha]
    })
}

/// The conversion the image crate uses for a TIFF it decodes whole.
fn cmyk(row: &[u8]) -> impl Iterator<Item = [u8; 3]> + '_ {
    same::<4, u8>(row).map(|[cyan, magenta, yellow, black]| {
        let key = 1.0 - f32::from(black) / 255.0;
        [cyan, magenta, yellow].map(|ink| ((255.0 - f32::from(ink)) * key) as u8)
    })
}

fn ycbcr(row: &[u8]) -> impl Iterator<Item = [u8; 3]> + '_ {
    same::<3, u8>(row).map(|color| {
        let [light, blue, red] = color.map(f32::from);
        let (blue, red) = (blue - 128.0, red - 128.0);
        let green = light - 0.344_136 * blue - 0.714_136 * red;
        [light + 1.402 * red, green, light + 1.772 * blue].map(|value| value.round() as u8)
    })
}

fn rare_colors() -> Error {
    Error::not_supported("a TIFF with this kind of colors")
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
        TiffError::UnsupportedError(TiffUnsupportedError::UnsupportedCompressionMethod(method)) => {
            Error::not_supported(compression(method))
        }
        TiffError::UnsupportedError(error) => Error::not_supported(error.to_string()),
        // It says this for a fax with more than 65,535 rows in one strip.
        TiffError::IntSizeError => Error::not_supported("a TIFF with a strip of this size"),
        TiffError::IoError(error) => match frame::carried(error) {
            Ok(error) => error,
            Err(error) => data_error(&error),
        },
        error => Error::damaged(error.to_string()),
    }
}

/// The numbers are those of libtiff, which most programs use for TIFF files.
fn compression(method: CompressionMethod) -> String {
    let name = match method.to_u16() {
        6 => "an old kind of JPEG",
        34661 => "JBIG",
        34712 => "JPEG 2000",
        34887 => "LERC",
        50001 => "WebP",
        number => return format!("a TIFF whose compression has the number {number}"),
    };
    format!("a TIFF with the compression {name}")
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;
    use crate::pixels;
    use crate::samples::{SIZE, average, opaque_result, pixel, result};
    use image::{DynamicImage, GenericImageView as _, ImageFormat, RgbImage};

    fn reduced(bytes: &[u8], side: u32, may_have_gaps: bool, stop: &Stop) -> Result<Decoded> {
        let mut input = Cursor::new(bytes);
        let mut source = Source::new(&mut input, stop);
        let limits = Limits::default();
        let page = Page::new(&mut source, None, &limits)?;
        let head = page.head()?;
        let decoded = read_parts(
            &page,
            &head,
            head.form.as_ref().unwrap(),
            Size::Within(side),
            false,
            may_have_gaps,
        );
        page.settle(decoded)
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
            decode(
                &mut source,
                None,
                Size::Within(20),
                &Limits::default(),
                false,
            )
            .err(),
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
                    at_least,
                    why: None,
                    instead: Instead::White,
                },
            ] if missing == Some(at_least) => missing,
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
                decode(&mut source, None, Size::Full, &Limits::default(), false)
            };
            let decoded = tiff(&entries).unwrap();
            assert_eq!(decoded.notes, depth(bits as u8));
            let DynamicImage::ImageRgba8(image) = decoded.image else {
                panic!("{:?}", decoded.image.color());
            };
            for (found, [gray, _, _, opacity]) in image.pixels().zip(pixels()) {
                let gray = match (alpha, opacity) {
                    (1, 0) => 0,
                    // The number of the file is the color times alpha.
                    (1, _) => (f32::from(gray) * 255.0 / f32::from(opacity))
                        .round()
                        .min(255.0) as u8,
                    _ => gray,
                };
                assert_eq!(found.0, [gray, gray, gray, opacity]);
            }
            // The second number can be something else.
            let error = tiff(&entries[..7]).err();
            assert!(
                matches!(error, Some(Error::NotSupported { .. })),
                "{error:?}"
            );
        }
    }

    /// Both ways to a small result, each with gray that counts from black and from white.
    #[test]
    fn gray_with_alpha_can_be_made_smaller() {
        let mut few = Limits::default();
        few.pixels = u64::from(SIZE[0] * SIZE[1]) - 1;
        // Too few bytes for the sums, but enough for the picture.
        let mut narrow = Limits::default();
        narrow.decoder_bytes = u64::from(SIZE[0] * SIZE[1]) * 4;
        for (bits, photometric) in [(8, 1), (8, 0), (16, 1), (16, 0)] {
            let turned = |gray: u8| if photometric == 0 { !gray } else { gray };
            let mut data = Vec::new();
            for (y, x) in (0..SIZE[1]).flat_map(|y| (0..SIZE[0]).map(move |x| (y, x))) {
                let [gray, _, _, alpha] = pixel(x, y);
                for sample in [turned(gray), alpha] {
                    data.extend(std::iter::repeat_n(sample, bits as usize / 8));
                }
            }
            let entries = [
                (256, SIZE[0]),
                (257, SIZE[1]),
                (258, bits),
                (259, 1),
                (262, photometric),
                (277, 2),
                (278, SIZE[1]),
                (338, 2),
            ];
            let bytes = raw_tiff(&entries, &[data], false);
            for (side, limits) in [
                (20, Limits::default()),
                (20, few),
                (7, Limits::default()),
                (7, few),
                (60, narrow),
            ] {
                let stop = Stop::new();
                let mut source = Source::new(Cursor::new(&bytes), &stop);
                let size = Size::Within(side);
                let decoded = decode(&mut source, None, size, &limits, false).unwrap();
                let picture = pixels::finish(decoded, Gap::Damaged, size, &stop).unwrap();
                let wanted = average(side, |x, y| {
                    let [gray, _, _, alpha] = pixel(x, y);
                    [gray, gray, gray, alpha]
                });
                assert_eq!((picture.width, picture.height), wanted.dimensions());
                let numbers = picture.pixels.as_bytes().iter().zip(wanted.as_bytes());
                for (found, wanted) in numbers {
                    let tolerance = if bits == 16 { 1 } else { 0 };
                    assert!(
                        found.abs_diff(*wanted) <= tolerance,
                        "{bits} bits, from {photometric}, side {side}: {found} and not {wanted}"
                    );
                }
            }
        }
    }

    /// Colors that are stored alone, with 16 bits and an alpha that is 0 with 8 bits.
    #[test]
    fn a_low_alpha_of_16_bits_counts_if_there_is_enough_memory() {
        let planes = [40_000_u16, 257, 65_535, 100].map(|sample| {
            let odd = if sample == 100 { 100 } else { 0 };
            let pixels = (0..SIZE[0] * SIZE[1]).flat_map(|at| {
                let sample = if at % 2 == 0 { sample } else { odd };
                sample.to_le_bytes()
            });
            pixels.collect::<Vec<u8>>()
        });
        let entries = [
            (256, SIZE[0]),
            (257, SIZE[1]),
            (258, 16),
            (259, 1),
            (262, 2),
            (277, 4),
            (278, SIZE[1]),
            (284, 2),
            (338, 2),
        ];
        let bytes = raw_tiff(&entries, &planes, false);
        let stop = Stop::new();
        let mut source = Source::new(Cursor::new(&bytes), &stop);
        let size = Size::Within(1);
        let decoded = decode(&mut source, None, size, &Limits::default(), false).unwrap();
        let picture = pixels::finish(decoded, Gap::Damaged, size, &stop).unwrap();
        // One pixel more has the color than not.
        assert_eq!(picture.pixels.as_bytes(), [78, 1, 128, 0]);

        let limits = Limits::default();
        let head = |bits, alpha, planes: Option<u16>| Head {
            size: [3540, 3540],
            form: Some(Form::Rgba),
            bits,
            alpha,
            planes,
            plane_bytes: planes.map_or(0, |_| 3540 * 3540 * u64::from(bits / 2)),
        };
        use Alpha::{Multiplied, Straight};
        // Whether 16 bits stay, and whether the picture gets smaller while it is read.
        for (head, form, side, wanted) in [
            (head(16, Straight, None), Form::Rgba, 2500, [true; 2]),
            (head(16, Straight, None), Form::Rgba, 2600, [false; 2]),
            (head(16, Straight, Some(4)), Form::Rgba, 2048, [true; 2]),
            (head(16, Straight, Some(4)), Form::Rgba, 2500, [false; 2]),
            (head(16, Straight, None), Form::Rgba, 3540, [false; 2]),
            (head(8, Straight, None), Form::Rgba, 2048, [false; 2]),
            (head(16, Straight, None), Form::Rgb, 2048, [false; 2]),
            (head(16, Multiplied, None), Form::Rgba, 2048, [true; 2]),
            (head(16, Multiplied, None), Form::Rgba, 3540, [true, false]),
            (
                head(16, Multiplied, Some(4)),
                Form::Rgba,
                3540,
                [true, false],
            ),
            (head(8, Multiplied, None), Form::Rgba, 2500, [false, true]),
            (head(8, Multiplied, None), Form::Rgba, 2600, [false; 2]),
            (head(8, Multiplied, None), Form::Rgba, 3540, [false; 2]),
        ] {
            let size = Size::Within(side);
            let found = [
                head.keeps_deep_alpha(&form, size, &limits),
                head.is_exact_in_parts(&form, size, &limits),
            ];
            let Head { bits, alpha, .. } = head;
            assert_eq!(found, wanted, "{form:?} {bits} {alpha:?} within {side}");
        }
    }

    #[test]
    fn a_stop_ends_the_rows_of_a_strip() {
        let bytes = strips(SIZE[1]);
        let stop = Stop::new();
        let mut source = Source::new(Cursor::new(bytes), &stop);
        let limits = Limits::default();
        let page = Page::new(&mut source, None, &limits).unwrap();
        let mut parts = Parts {
            decoders: vec![page.decoder(None).unwrap().0],
            page: &page,
            form: &Form::Rgb,
            size: SIZE,
            may_have_gaps: false,
            stop: &stop,
            lost: Lost::default(),
        };
        let mut rows = 0;
        let result = parts.each_row(|_, _, _: &[u8]| {
            rows += 1;
            if rows == 5 {
                stop.stop();
            }
        });
        assert!(matches!(result, Err(Error::Stopped)), "{result:?}");
        assert_eq!(rows, 5);
    }
}
