//! Whether the end of a file is missing, or something in it is wrong.
//!
//! A decoder that comes to the end too early cannot tell a cut file from one with a wrong number in
//! its head. So this looks for what each format has at its end, or says about its size. One wrong
//! byte in a complete file never looks like a missing end. Without a sure sign the file is damaged.

use std::io::{BufRead, Read, Seek, SeekFrom};

use uturis_base::{Gap, Limits, Result, Source};

use crate::{Format, tiff};

/// The last chunk of a PNG. It is always the same.
const PNG_END: &[u8] = b"\0\0\0\0IEND\xae\x42\x60\x82";
/// A block without content, and the trailer.
const GIF_END: &[u8] = b"\0\x3b";
const QOI_END: &[u8] = b"\0\0\0\0\0\0\0\x01";
const JPEG_SCAN: &[u8] = b"\xff\xda";
const JPEG_END: &[u8] = b"\xff\xd9";

/// Why a decoder had a problem with this file.
pub(crate) fn reason(source: &mut Source<'_>, format: Format, limits: &Limits) -> Result<Gap> {
    Ok(if is_missing(source, format, limits)? {
        Gap::EndMissing
    } else {
        Gap::Damaged
    })
}

fn is_missing(source: &mut Source<'_>, format: Format, limits: &Limits) -> Result<bool> {
    let end = source.seek(SeekFrom::End(0));
    let size = source.settle_io(end)?;
    let head = source.head(Format::HEAD)?;
    let number = |at: usize| {
        let bytes = head.get(at..at + 4).and_then(|bytes| bytes.try_into().ok());
        bytes.map_or(0, u32::from_le_bytes)
    };
    Ok(match format {
        // Some programs put other data behind the end.
        Format::Png => !ends_with(source, size, PNG_END)? && last_place(source, PNG_END)?.is_none(),
        // A picture for a preview in the head of a JPEG has the same markers.
        Format::Jpeg => {
            !ends_with(source, size, JPEG_END)?
                && last_place(source, JPEG_END)? <= last_place(source, JPEG_SCAN)?
        }
        Format::Gif => !ends_with(source, size, GIF_END)?,
        Format::Qoi => !ends_with(source, size, QOI_END)?,
        Format::WebP => u64::from(number(4)) + 8 > size && !is_full_of_chunks(source, size)?,
        Format::Bmp => u64::from(number(2)) > size,
        Format::Dds => {
            let has_size = number(8) & 0x8_0000 != 0;
            has_size && u64::from(number(20)) + 128 > size
        }
        Format::Tiff => tiff::is_cut(source, size, limits)?,
        // An ICO has places too, but a wrong one looks like a cut file.
        Format::Avif
        | Format::Exr
        | Format::Farbfeld
        | Format::Hdr
        | Format::Heic
        | Format::Ico
        | Format::Pnm
        | Format::Tga => false,
    })
}

/// Whether the last bytes are these, or all of them except one.
fn ends_with(source: &mut Source<'_>, size: u64, end: &[u8]) -> Result<bool> {
    let Some(place) = size.checked_sub(end.len() as u64) else {
        return Ok(false);
    };
    let mut found = vec![0; end.len()];
    let read = source
        .seek(SeekFrom::Start(place))
        .and_then(|_| source.read_exact(&mut found));
    source.settle_io(read)?;
    let wrong = found.iter().zip(end).filter(|(found, end)| found != end);
    Ok(wrong.count() <= 1)
}

/// Where these bytes are for the last time.
fn last_place(source: &mut Source<'_>, bytes: &[u8]) -> Result<Option<u64>> {
    let mut last = None;
    let mut window: Vec<u8> = Vec::new();
    // The place of the window in the file.
    let mut place = 0;
    source.restart();
    loop {
        let ready = source.fill_buf().map(|ready| {
            window.extend_from_slice(ready);
            ready.len()
        });
        let count = source.settle_io(ready)?;
        if count == 0 {
            return Ok(last);
        }
        source.consume(count);
        let found = window.windows(bytes.len()).rposition(|part| part == bytes);
        last = found.map(|index| place + index as u64).or(last);
        // The bytes can begin in this part and end in the next one.
        let done = window.len().saturating_sub(bytes.len() - 1);
        window.drain(..done);
        place += done as u64;
    }
}

/// Whether the parts of a WebP file end where the file ends.
fn is_full_of_chunks(source: &mut Source<'_>, size: u64) -> Result<bool> {
    let mut place = 12;
    while place + 8 <= size {
        let mut length = [0; 4];
        let read = source
            .seek(SeekFrom::Start(place + 4))
            .and_then(|_| source.read_exact(&mut length));
        source.settle_io(read)?;
        place += 8 + u64::from(u32::from_le_bytes(length)).next_multiple_of(2);
    }
    // The last part can have no byte to fill it up.
    Ok(place == size || place == size + 1)
}
