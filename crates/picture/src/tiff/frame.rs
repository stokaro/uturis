//! One page of a TIFF file for the crate `tiff`.
//!
//! The crate does not know all kinds of files that people have. So it never sees the file itself:
//! [`FrameFile`] is a new file with the one page, which has the same pixels in a form that the
//! crate reads. Only the list of the page is in memory. The pixels are unpacked while the crate
//! reads them, so a small file cannot fill the memory.
//!
//! It reads from the [`Source`] and does not stand behind one. A `Source` takes each error of its
//! input for a failed disk, and here most of them mean that the data is damaged.

use std::cell::{Cell, RefCell};
use std::io::{self, BufRead, BufReader, Cursor, ErrorKind, Read, Seek, SeekFrom};
use std::rc::Rc;

use flate2::read::ZlibDecoder;
#[cfg(feature = "tiff-lzma")]
use lzma_rust2::XzReader;
#[cfg(feature = "tiff-zstd")]
use ruzstd::decoding::StreamingDecoder;
#[cfg(feature = "tiff-zstd")]
use ruzstd::decoding::errors::FrameDecoderError;
use tiff::tags::{PhotometricInterpretation, Tag};
use uturis_base::{Error, LimitKind, Limits, Result, Source, Stop};
use weezl::{BitOrder, LzwStatus, decode};

use super::fax::{Damage, Fax, Lines};
use super::list::{Entry, Form, LONG8, List, SHORT};
use crate::pixels::limit;

/// The palette, the color profile and the places of the pixels in the new file.
const MOST_VALUES: u64 = 64 << 20;
/// What a strip or tile counts for the limit. Our lists and those of the crate need up to twice as
/// much for each.
const PLACE_BYTES: u64 = 64;
/// What a decoder may keep to repeat it. Zstandard needs this much at its highest level, and LZMA
/// half of it.
#[cfg(any(feature = "tiff-lzma", feature = "tiff-zstd"))]
const WINDOW: u64 = 128 << 20;
/// Four colors and some more, such as the transparency. A row of pixels has to fit into the memory.
const MOST_SAMPLES: u64 = 8;

/// The source, for the page and for the decoders of its strips.
pub(super) type Shared<'a, 's> = Rc<RefCell<&'a mut Source<'s>>>;

/// How the pixels of a page are packed.
#[derive(Clone, Copy, PartialEq)]
enum Packing {
    Fax(Lines),
    Lzw,
    Deflate,
    Lzma,
    Zstandard,
    /// The crate `tiff` unpacks it, or refuses it.
    Other,
}

/// A TIFF file with one page, in the form that the crate `tiff` reads.
pub(super) struct FrameFile<'a, 's> {
    source: Shared<'a, 's>,
    stop: &'s Stop,
    /// Everything before the pixels.
    head: Vec<u8>,
    /// The strips or tiles, behind the head.
    parts: Vec<Part>,
    pixels: PixelForm,
    open: Option<Open<'a>>,
    at: u64,
    /// What a person has to know about the page, beside the new file.
    pub facts: Facts,
}

/// What the new file does not say.
#[derive(Clone)]
pub(super) struct Facts {
    /// The numbers of the pixels are places in the palette, and the new file says that they are
    /// shades of gray.
    pub is_palette: bool,
    /// The highest value of gray is black, and the new file says the opposite. The crate `tiff` turns
    /// the values itself only if a pixel has nothing else.
    pub is_negative: bool,
    /// A line of a fax without a black pixel looks black, because the file says that the colors are
    /// the other way around.
    pub is_inverted: bool,
    /// The lines of a fax that could not be read until now.
    pub damage: Rc<Cell<Damage>>,
}

struct Part {
    /// Where the packed pixels are in the real file.
    place: u64,
    packed: u64,
    start: u64,
    size: u64,
    /// The same for a strip with all of its lines, also if the picture ends before them.
    whole: u64,
    /// The bytes in the real file, as it says.
    named: u64,
    rows: u32,
}

#[derive(Clone, Copy)]
struct PixelForm {
    packing: Packing,
    /// The first pixel is in the lowest bit of a byte.
    is_reversed: bool,
    width: u32,
    /// The most bytes for what a decoder keeps, and for a packed strip of a fax.
    most: u64,
    differences: Option<Differences>,
}

/// The part that the crate reads at the moment.
struct Open<'a> {
    part: usize,
    at: u64,
    pixels: Box<dyn Read + 'a>,
}

impl<'a, 's: 'a> FrameFile<'a, 's> {
    /// If each color is stored alone, `plane` can choose one. It is a picture in shades of gray
    /// then.
    pub fn new(
        shared: &Shared<'a, 's>,
        list: &List,
        plane: Option<u16>,
        limits: &Limits,
    ) -> Result<Self> {
        let mut source = shared.borrow_mut();
        let stop = source.stop();
        let source: &mut Source<'_> = &mut source;
        let mut first = |tag| match tag {
            Tag::SamplesPerPixel
            | Tag::PlanarConfiguration
            | Tag::TileWidth
            | Tag::TileLength
            | Tag::RowsPerStrip => list.first_of_both(source, tag),
            _ => list.first(source, tag),
        };
        let side = |side: Option<u64>| side.and_then(|side| u32::try_from(side).ok());
        let size = side(first(Tag::ImageWidth)?).zip(side(first(Tag::ImageLength)?));
        let (width, height) = size.ok_or_else(|| Error::damaged("its size is missing"))?;
        let compression = first(Tag::Compression)?.unwrap_or(1);
        let packing = match compression {
            2 => Packing::Fax(Lines::Aligned(8)),
            32771 => Packing::Fax(Lines::Aligned(16)),
            3 => Packing::Fax(Lines::Marked {
                is_two_dimensional: first(Tag::Unknown(292))?.unwrap_or(0) & 1 == 1,
            }),
            5 => Packing::Lzw,
            8 | 32946 => Packing::Deflate,
            34925 => Packing::Lzma,
            50000 => Packing::Zstandard,
            _ => Packing::Other,
        };
        let is_fax = matches!(packing, Packing::Fax(_));
        let bits = first(Tag::BitsPerSample)?.unwrap_or(1);
        let samples = first(Tag::SamplesPerPixel)?.unwrap_or(1);
        if samples > MOST_SAMPLES {
            return Err(Error::not_supported(format!(
                "a TIFF with {samples} values for each pixel"
            )));
        }
        if is_fax && (bits, samples) != (1, 1) {
            return Err(Error::not_supported("a TIFF that is a fax with colors"));
        }
        // The marks of a JPEG file have their own order.
        let is_reversed = first(Tag::FillOrder)? == Some(2) && compression != 7;
        let is_planar = first(Tag::PlanarConfiguration)? == Some(2);
        let is_tiled = first(Tag::StripOffsets)?.is_none() && first(Tag::TileOffsets)?.is_some();
        let whole = if is_tiled {
            (side(first(Tag::TileWidth)?), side(first(Tag::TileLength)?))
        } else {
            let rows = side(first(Tag::RowsPerStrip)?).unwrap_or(height);
            (Some(width), Some(rows))
        };
        let (Some(part_width), Some(most_rows)) = whole else {
            return Err(Error::damaged("the size of its parts is missing"));
        };
        let rows = if is_tiled {
            most_rows
        } else {
            most_rows.min(height)
        };
        let colors = first(Tag::PhotometricInterpretation)?;
        // The entry has a meaning only for these. In other files it can be left over.
        let predictor = match packing {
            Packing::Lzw | Packing::Deflate | Packing::Lzma | Packing::Zstandard => {
                first(Tag::Predictor)?.unwrap_or(1)
            }
            Packing::Fax(_) | Packing::Other => 1,
        };
        // The crate would take the values with a sign for another kind of colors.
        let is_signed = first(Tag::SampleFormat)? == Some(2);

        let in_line = if is_planar { 1 } else { samples };
        let line = u64::from(part_width).checked_mul(bits.saturating_mul(in_line));
        let line = line.map(|bits| bits.div_ceil(8));
        let line = line.ok_or_else(|| Error::damaged("its lines are too long"))?;
        let differences = (predictor == 2 && [8, 16, 32].contains(&bits)).then(|| Differences {
            line: usize::try_from(line).unwrap_or(usize::MAX),
            value: bits as usize / 8,
            distance: (in_line * bits / 8) as usize,
            is_little: list.form.is_little,
        });
        let (offsets, counts) = match is_tiled {
            true => (Tag::TileOffsets, Tag::TileByteCounts),
            false => (Tag::StripOffsets, Tag::StripByteCounts),
        };
        let places = Places {
            offsets,
            counts,
            needed: u64::from(height.div_ceil(rows.max(1)))
                * u64::from(width.div_ceil(part_width.max(1))),
            planes: if is_planar { samples.max(1) } else { 1 },
            plane: plane.map(u64::from),
        };
        let places = places.read(source, list, limits)?;

        let mut start = 0_u64;
        let mut parts = Vec::with_capacity(places.len());
        let mut sizes = Vec::with_capacity(places.len());
        // More is not worth the time.
        let whole = line.saturating_mul(most_rows.into());
        let whole = whole.min(limits.decoder_bytes);
        for (index, (place, length)) in places.into_iter().enumerate() {
            // The last strip of each color can have fewer lines.
            let rows = if is_tiled || rows == 0 {
                rows
            } else {
                let above = index as u64 % u64::from(height.div_ceil(rows)) * u64::from(rows);
                rows.min(height - above as u32)
            };
            let rest = list.size.saturating_sub(place);
            let named = length.filter(|length| *length > 0);
            // A strip can say that it is longer than the file.
            let length = named.unwrap_or(rest).min(rest);
            sizes.push(length);
            // Some programs write a length that is too small. It does not matter to the crate if
            // the pixels are not packed, and data in Deflate says itself where it ends.
            let mut packed = match packing {
                Packing::Other | Packing::Deflate => rest,
                _ => length,
            };
            if is_fax && packed > limits.decoder_bytes {
                // It is in memory as a whole. Without a length, only the size of the file is known.
                if named.is_some() {
                    let most = limits.decoder_bytes;
                    return Err(limit(LimitKind::DecoderBytes, most, packed));
                }
                packed = limits.decoder_bytes;
            }
            let size = match packing {
                Packing::Other => packed,
                _ => line.saturating_mul(rows.into()),
            };
            parts.push(Part {
                place,
                packed,
                start,
                size,
                whole: whole.max(size),
                named: named.unwrap_or(rest),
                rows,
            });
            // No part ends where the next one starts, so each place is clear.
            let next = size.checked_add(1).and_then(|size| start.checked_add(size));
            start = next.ok_or_else(|| Error::damaged("its parts are too large"))?;
        }

        let gray = PhotometricInterpretation::BlackIsZero.to_u16().into();
        // A fax without this entry has black letters.
        let colors = colors.or_else(|| (is_fax || compression == 4).then_some(0));
        let is_palette = colors == Some(PhotometricInterpretation::RGBPalette.to_u16().into());
        let is_negative = colors == Some(0) && samples > 1;
        // Other programs take gray values as they are, whatever the file says about their sign.
        let has_no_sign = is_signed && (bits, samples, colors) == (8, 1, Some(gray));
        let mut head = Head::new(list.form);
        for tag in [
            Tag::ImageWidth,
            Tag::ImageLength,
            Tag::Orientation,
            Tag::RowsPerStrip,
            Tag::XResolution,
            Tag::YResolution,
            Tag::ResolutionUnit,
            Tag::TileWidth,
            Tag::TileLength,
            Tag::JPEGTables,
        ] {
            head.copy(source, list, tag)?;
        }
        if predictor != 1 && differences.is_none() {
            head.add(Tag::Predictor, predictor);
        }
        let new_colors = if plane.is_some() {
            head.add(Tag::BitsPerSample, bits);
            Some(gray)
        } else {
            for tag in [
                Tag::BitsPerSample,
                Tag::SamplesPerPixel,
                Tag::PlanarConfiguration,
                Tag::ColorMap,
                Tag::ExtraSamples,
                Tag::ChromaSubsampling,
                Tag::IccProfile,
            ] {
                head.copy(source, list, tag)?;
            }
            colors
        };
        if !has_no_sign {
            head.copy(source, list, Tag::SampleFormat)?;
        }
        let is_known = packing != Packing::Other;
        head.add(Tag::Compression, if is_known { 1 } else { compression });
        if let Some(colors) = new_colors {
            let colors = if is_palette || is_negative {
                gray
            } else {
                colors
            };
            head.add(Tag::PhotometricInterpretation, colors);
        }
        if is_known {
            sizes = parts.iter().map(|part| part.size).collect();
        }
        let head = head.finish(offsets, &parts, (counts, &sizes))?;
        Ok(Self {
            source: Rc::clone(shared),
            stop,
            head,
            parts,
            pixels: PixelForm {
                packing,
                is_reversed,
                width: part_width,
                most: limits.decoder_bytes,
                differences,
            },
            open: None,
            at: 0,
            facts: Facts {
                is_palette,
                is_negative,
                is_inverted: colors == Some(gray),
                damage: Rc::default(),
            },
        })
    }

    /// Ends the part that the crate has read. A wrong byte in Deflate shows only in the checksum
    /// behind all pixels, and the crate does not read those outside of the picture. Some decoders also
    /// keep a lot to repeat it, and each color can have one of its own.
    pub fn finish(&mut self) -> io::Result<()> {
        if let Some(open) = self.open.take()
            && self.pixels.packing == Packing::Deflate
        {
            let part = &self.parts[open.part];
            let left = part.whole.saturating_sub(open.at - part.start);
            // A damaged stream can produce extra pixels before reaching the checksum.
            // Some Deflate backends report that error only on the next read. Never
            // drain an unbounded stream to find it. The full tile or strip includes padding.
            if io::copy(&mut open.pixels.take(left + 1), &mut io::sink())? > left {
                return Err(ErrorKind::InvalidData.into());
            }
        }
        Ok(())
    }

    fn open(&self, part: &Part) -> io::Result<Box<dyn Read + 'a>> {
        #[cfg_attr(
            not(any(feature = "tiff-lzma", feature = "tiff-zstd")),
            allow(unused_variables, reason = "only these two decoders ask for `most`")
        )]
        let PixelForm {
            packing,
            is_reversed,
            width,
            most,
            differences,
        } = self.pixels;
        let packed = Section {
            source: Rc::clone(&self.source),
            at: part.place,
            left: part.packed,
            is_reversed,
        };
        let pixels: Box<dyn Read> = match packing {
            Packing::Fax(lines) => {
                let mut data = Vec::new();
                BufReader::new(packed).read_to_end(&mut data)?;
                let damage = Rc::clone(&self.facts.damage);
                Box::new(Fax::new(data, lines, (width, part.rows), damage))
            }
            Packing::Lzw => {
                use decode::Configuration;
                let mut packed = packed;
                let mut first = Vec::new();
                packed.by_ref().take(2).read_to_end(&mut first)?;
                // The first code clears the table. Programs from the time before TIFF 6.0 wrote it
                // with the lowest bit first.
                let is_old = matches!(first[..], [0, second] if second & 1 == 1);
                let packed = BufReader::new(Cursor::new(first).chain(packed));
                let form = match is_old {
                    true => Configuration::new(BitOrder::Lsb, 8),
                    false => Configuration::with_tiff_size_switch(BitOrder::Msb, 8),
                };
                // Some strips have no mark at their end, and something else behind them. The size
                // of the picture says where they end.
                let decoder = form.with_yield_on_full_buffer(true).build();
                Box::new(Lzw { packed, decoder })
            }
            Packing::Deflate => Box::new(Deflate {
                decoder: ZlibDecoder::new(packed),
                whole: part.whole,
                named: part.named,
            }),
            #[cfg(feature = "tiff-lzma")]
            Packing::Lzma => {
                let most = most.min(WINDOW);
                let reader = XzReader::new_mem_limit(packed, false, (most >> 10) as u32);
                Box::new(Lzma { reader, most })
            }
            #[cfg(feature = "tiff-zstd")]
            Packing::Zstandard => {
                let most = most.min(WINDOW);
                let decoder = StreamingDecoder::new_with_max_window_size(packed, most);
                Box::new(decoder.map_err(|error| match error {
                    FrameDecoderError::WindowSizeTooBig { requested, .. } => {
                        carry(limit(LimitKind::DecoderBytes, most, requested))
                    }
                    error => io::Error::other(error.to_string()),
                })?)
            }
            #[cfg(not(feature = "tiff-lzma"))]
            Packing::Lzma => return Err(not_built("LZMA")),
            #[cfg(not(feature = "tiff-zstd"))]
            Packing::Zstandard => return Err(not_built("Zstandard")),
            // Some of them are read in very small pieces.
            Packing::Other => Box::new(BufReader::new(packed)),
        };
        Ok(match differences {
            Some(differences) => Box::new(Sums {
                packed: pixels,
                differences,
                row: Vec::new(),
                at: 0,
            }),
            None => pixels,
        })
    }
}

/// The program is built without the feature for this compression.
#[cfg(not(all(feature = "tiff-lzma", feature = "tiff-zstd")))]
fn not_built(name: &str) -> io::Error {
    carry(Error::not_supported(format!(
        "a TIFF with the compression {name} in this build"
    )))
}

/// Puts an error into one that a decoder hands on. [`carried`] takes it out again.
fn carry(error: Error) -> io::Error {
    io::Error::other(error)
}

pub(super) fn carried(error: io::Error) -> std::result::Result<Error, io::Error> {
    error.downcast()
}

impl<'a, 's: 'a> Read for FrameFile<'a, 's> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        // A decoder can give many pixels for few bytes, and needs no more of them for long. The
        // source looks at the stop itself for bytes that come from it as they are.
        if self.pixels.packing != Packing::Other && self.stop.is_stopped() {
            return Err(io::Error::other("the work was stopped"));
        }
        let head = self.head.len() as u64;
        let count = if self.at < head {
            (&self.head[self.at as usize..]).read(buffer)?
        } else {
            let at = self.at - head;
            let index = self.parts.partition_point(|part| part.start <= at);
            let Some(index) = index.checked_sub(1) else {
                return Ok(0);
            };
            let part = &self.parts[index];
            let left = (part.start + part.size).saturating_sub(at);
            let most = buffer
                .len()
                .min(usize::try_from(left).unwrap_or(usize::MAX));
            if most == 0 {
                return Ok(0);
            }
            let open = match self.open.take() {
                Some(open) if (open.part, open.at) == (index, at) => open,
                _ if at == part.start => Open {
                    part: index,
                    at,
                    pixels: self.open(part)?,
                },
                // The crate always reads a part from its start.
                _ => return Err(ErrorKind::Unsupported.into()),
            };
            let open = self.open.insert(open);
            let count = open.pixels.read(&mut buffer[..most])?;
            open.at += count as u64;
            count
        };
        self.at += count as u64;
        Ok(count)
    }
}

impl Seek for FrameFile<'_, '_> {
    fn seek(&mut self, place: SeekFrom) -> io::Result<u64> {
        let place = match place {
            SeekFrom::Start(place) => Some(place),
            SeekFrom::Current(distance) => self.at.checked_add_signed(distance),
            SeekFrom::End(_) => None,
        };
        self.at = place.ok_or(ErrorKind::Unsupported)?;
        Ok(self.at)
    }
}

/// Where the strips or tiles of a page are.
struct Places {
    offsets: Tag,
    counts: Tag,
    /// How many a page needs for one color, or for all colors together.
    needed: u64,
    /// How many colors are stored alone.
    planes: u64,
    plane: Option<u64>,
}

impl Places {
    /// The place and the length of each part, if the file has a length.
    fn read(
        &self,
        source: &mut Source<'_>,
        list: &List,
        limits: &Limits,
    ) -> Result<Vec<(u64, Option<u64>)>> {
        for entry in [self.offsets, self.counts]
            .into_iter()
            .filter_map(|tag| list.find(tag))
        {
            let needed = entry.count.saturating_mul(PLACE_BYTES);
            if list.has_values(entry) && needed > limits.decoder_bytes {
                return Err(limit(LimitKind::DecoderBytes, limits.decoder_bytes, needed));
            }
        }
        let mut numbers = |tag| match list.find(tag) {
            Some(entry) => list.numbers(source, entry),
            None => Ok(None),
        };
        let places = numbers(self.offsets)?;
        let places =
            places.ok_or_else(|| Error::damaged("the places of its pixels are missing"))?;
        let lengths = numbers(self.counts)?.unwrap_or_default();
        let count = places.len() as u64;
        // The crate checks it too, but calculates with numbers that can be too small for this.
        if count < self.needed.saturating_mul(self.planes) {
            return Err(Error::damaged("some places of its pixels are missing"));
        }
        let (skipped, count) = match self.plane {
            Some(plane) => (count / self.planes * plane, count / self.planes),
            None => (0, count),
        };
        let lengths = lengths.into_iter().map(Some).chain(std::iter::repeat(None));
        let parts = places.into_iter().zip(lengths);
        let parts = parts.skip(skipped as usize).take(count as usize);
        Ok(parts.collect())
    }
}

/// A part of the real file.
struct Section<'a, 's> {
    source: Shared<'a, 's>,
    at: u64,
    left: u64,
    is_reversed: bool,
}

impl Read for Section<'_, '_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let most = buffer
            .len()
            .min(usize::try_from(self.left).unwrap_or(usize::MAX));
        if most == 0 {
            return Ok(0);
        }
        let mut source = self.source.borrow_mut();
        source.seek(SeekFrom::Start(self.at))?;
        let count = source.read(&mut buffer[..most])?;
        self.at += count as u64;
        self.left -= count as u64;
        if self.is_reversed {
            for byte in &mut buffer[..count] {
                *byte = byte.reverse_bits();
            }
        }
        Ok(count)
    }
}

/// Data that says itself where it ends. The file can name a length that is too small.
struct Deflate<R> {
    decoder: ZlibDecoder<R>,
    whole: u64,
    named: u64,
}

impl<R: Read> Read for Deflate<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let count = self.decoder.read(buffer)?;
        // After a wrong byte, the end can get lost. Then the next strip looks like more pixels.
        if self.decoder.total_out() > self.whole && self.decoder.total_in() > self.named {
            return Err(ErrorKind::InvalidData.into());
        }
        Ok(count)
    }
}

/// The crate `tiff` can unpack LZW too, but it loses the last bytes of some tiles and calls the
/// file damaged.
struct Lzw<R> {
    packed: BufReader<R>,
    decoder: decode::Decoder,
}

impl<R: Read> Read for Lzw<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let mut had_no_progress = false;
        loop {
            let step = self.decoder.decode_bytes(self.packed.fill_buf()?, buffer);
            self.packed.consume(step.consumed_in);
            let status = step
                .status
                .map_err(|error| io::Error::new(ErrorKind::InvalidData, error))?;
            // The decoder also says `NoProgress` when it gives its last bytes, and when it keeps a
            // word for the next call because the buffer is too small. Only the second time in a row
            // is the end.
            let is_end = match status {
                LzwStatus::Ok => false,
                LzwStatus::NoProgress => had_no_progress,
                LzwStatus::Done => true,
            };
            if step.consumed_out > 0 || is_end {
                return Ok(step.consumed_out);
            }
            had_no_progress = matches!(status, LzwStatus::NoProgress);
        }
    }
}

/// In each row, a value can be stored as the difference to the one of the pixel before it. The crate
/// `tiff` can add them again, but not if a pixel has a value that it does not show.
#[derive(Clone, Copy)]
struct Differences {
    /// The bytes of a row.
    line: usize,
    /// The bytes of a value.
    value: usize,
    /// The bytes from a value to the same one of the next pixel.
    distance: usize,
    is_little: bool,
}

impl Differences {
    fn add(self, row: &mut [u8]) {
        if self.value == 1 {
            for at in self.distance..row.len() {
                row[at] = row[at].wrapping_add(row[at - self.distance]);
            }
            return;
        }
        // The lowest byte comes first or last.
        let last = self.value - 1;
        for start in (self.distance..row.len()).step_by(self.value) {
            let mut carry = 0;
            for index in 0..self.value.min(row.len() - start) {
                let index = if self.is_little { index } else { last - index };
                let Some(&byte) = row.get(start + index) else {
                    continue;
                };
                let sum = u16::from(byte) + u16::from(row[start + index - self.distance]) + carry;
                row[start + index] = sum as u8;
                carry = sum >> 8;
            }
        }
    }
}

/// The values themselves, for data that has only their differences.
struct Sums<'a> {
    packed: Box<dyn Read + 'a>,
    differences: Differences,
    row: Vec<u8>,
    at: usize,
}

impl Read for Sums<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.at == self.row.len() {
            self.at = 0;
            self.row.clear();
            let line = self.differences.line as u64;
            self.packed.by_ref().take(line).read_to_end(&mut self.row)?;
            self.differences.add(&mut self.row);
        }
        let count = (&self.row[self.at..]).read(buffer)?;
        self.at += count;
        Ok(count)
    }
}

/// Says when a file needs more memory than the caller allows. It is not damaged then.
#[cfg(feature = "tiff-lzma")]
struct Lzma<R: Read> {
    reader: XzReader<R>,
    most: u64,
}

#[cfg(feature = "tiff-lzma")]
impl<R: Read> Read for Lzma<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.reader
            .read(buffer)
            .map_err(|error| match error.kind() {
                ErrorKind::OutOfMemory => carry(Error::Limit {
                    kind: LimitKind::DecoderBytes,
                    most: self.most,
                    needed: None,
                }),
                _ => error,
            })
    }
}

/// The beginning of a BigTIFF file: its one list, and the values behind it.
struct Head {
    form: Form,
    entries: Vec<(u16, u16, u64, Vec<u8>)>,
    size: u64,
}

impl Head {
    fn new(form: Form) -> Self {
        Self {
            form,
            entries: Vec::new(),
            size: 0,
        }
    }

    fn copy(&mut self, source: &mut Source<'_>, list: &List, tag: Tag) -> Result<()> {
        let Some(entry) = list.find(tag).filter(|entry| list.has_values(*entry)) else {
            return Ok(());
        };
        self.reserve(entry.size().unwrap_or(u64::MAX))?;
        // An entry whose values are missing is as good as no entry.
        if let Some(values) = list.values(source, entry)? {
            let Entry {
                tag, kind, count, ..
            } = entry;
            self.entries.push((tag, kind, count, values));
        }
        Ok(())
    }

    fn reserve(&mut self, size: u64) -> Result<()> {
        self.size = self.size.saturating_add(size);
        if self.size > MOST_VALUES {
            return Err(Error::damaged("the description of its pixels is too large"));
        }
        Ok(())
    }

    fn add(&mut self, tag: Tag, number: u64) {
        let mut value = Vec::new();
        self.form.put(&mut value, number, 2);
        self.entries.push((tag.to_u16(), SHORT, 1, value));
    }

    /// The bytes of the head, with the places of the parts behind it.
    fn finish(
        mut self,
        offsets: Tag,
        parts: &[Part],
        (counts, sizes): (Tag, &[u64]),
    ) -> Result<Vec<u8>> {
        let form = self.form;
        self.reserve((parts.len() as u64).saturating_mul(16))?;
        let list = |tag: Tag, numbers: &mut dyn Iterator<Item = u64>| {
            let mut values = Vec::with_capacity(parts.len() * 8);
            for number in numbers {
                form.put(&mut values, number, 8);
            }
            (tag.to_u16(), LONG8, values.len() as u64 / 8, values)
        };
        self.entries.push(list(counts, &mut sizes.iter().copied()));
        // The start of the pixels depends on the size of this list too.
        let is_behind = |length: usize| length > 8;
        let own = parts.len() * 8;
        let behind = self.entries.iter().map(|(.., values)| values.len());
        let behind: usize = behind
            .chain([own])
            .filter(|length| is_behind(*length))
            .sum();
        let mut place = 16 + 8 + (self.entries.len() + 1) * 20 + 8;
        let start = place + behind;
        let mut places = parts.iter().map(|part| start as u64 + part.start);
        self.entries.push(list(offsets, &mut places));
        self.entries.sort_by_key(|(tag, ..)| *tag);

        let mut head = Vec::with_capacity(start);
        head.extend(if form.is_little { b"II+\0" } else { b"MM\0+" });
        for (number, size) in [(8, 2), (0, 2), (16, 8), (self.entries.len() as u64, 8)] {
            form.put(&mut head, number, size);
        }
        for (tag, kind, count, values) in &self.entries {
            form.put(&mut head, u64::from(*tag), 2);
            form.put(&mut head, u64::from(*kind), 2);
            form.put(&mut head, *count, 8);
            if is_behind(values.len()) {
                form.put(&mut head, place as u64, 8);
                place += values.len();
            } else {
                head.extend(values);
                head.resize(head.len() + 8 - values.len(), 0);
            }
        }
        form.put(&mut head, 0, 8);
        let behind = self.entries.iter().map(|(.., values)| values);
        for values in behind.filter(|values| is_behind(values.len())) {
            head.extend(values);
        }
        Ok(head)
    }
}
