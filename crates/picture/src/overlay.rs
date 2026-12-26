//! A file with a few other bytes, for a decoder that cannot be told what it should read.

use std::io::{self, Read, Seek, SeekFrom};

pub(crate) trait Input: Read + Seek {}

impl<R: Read + Seek> Input for R {}

/// The input itself, with some bytes replaced, or with more bytes after its end.
pub(crate) struct Overlay<'a> {
    input: &'a mut dyn Input,
    place: u64,
    replaced: (u64, Vec<u8>),
    added: &'static [u8],
}

impl<'a> Overlay<'a> {
    pub fn replacing(input: &'a mut dyn Input, place: u64, bytes: Vec<u8>) -> Self {
        Self {
            input,
            place: 0,
            replaced: (place, bytes),
            added: &[],
        }
    }

    pub fn adding(input: &'a mut dyn Input, bytes: &'static [u8]) -> Self {
        Self {
            input,
            place: 0,
            replaced: (0, Vec::new()),
            added: bytes,
        }
    }
}

impl Read for Overlay<'_> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        let mut count = self.input.read(bytes)?;
        if count == 0 && !self.added.is_empty() {
            let end = self.input.seek(SeekFrom::End(0))?;
            let index = usize::try_from(self.place.saturating_sub(end)).unwrap_or(usize::MAX);
            let rest = self.added.get(index..).unwrap_or_default();
            count = rest.len().min(bytes.len());
            bytes[..count].copy_from_slice(&rest[..count]);
        }
        let (place, replaced) = &self.replaced;
        for (place, &byte) in (*place..).zip(replaced) {
            let index = place.checked_sub(self.place).map(usize::try_from);
            if let Some(Ok(index)) = index
                && let Some(old) = bytes[..count].get_mut(index)
            {
                *old = byte;
            }
        }
        self.place += count as u64;
        Ok(count)
    }
}

impl Seek for Overlay<'_> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.place = self.input.seek(to)?;
        Ok(self.place)
    }
}
