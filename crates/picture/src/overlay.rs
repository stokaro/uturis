//! A file with a few other bytes, for a decoder that cannot be told what it should read.

use std::io::{self, Read, Seek, SeekFrom};
use std::ops::Range;

pub(crate) trait Input: Read + Seek {}

impl<R: Read + Seek> Input for R {}

/// The input itself, with some bytes replaced, or with more bytes after its end.
pub(crate) struct Overlay<'a> {
    input: &'a mut dyn Input,
    place: u64,
    replaced: (u64, Vec<u8>),
    filled: &'a [Range<u64>],
    added: &'static [u8],
}

impl<'a> Overlay<'a> {
    /// `replaced` has the place in the file and the new bytes, and `added` comes after the end.
    pub fn new(input: &'a mut dyn Input, replaced: (u64, Vec<u8>), added: &'static [u8]) -> Self {
        Self {
            input,
            place: 0,
            replaced,
            filled: &[],
            added,
        }
    }

    /// Gives 0xff for all bytes at these places. They are in order, and do not touch.
    pub fn fill(mut self, places: &'a [Range<u64>]) -> Self {
        self.filled = places;
        self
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
        let (start, end) = (self.place, self.place + count as u64);
        let first = self.filled.partition_point(|range| range.end <= start);
        for range in &self.filled[first..] {
            if range.start >= end {
                break;
            }
            // Both are inside of what was read.
            let from = (range.start.max(start) - start) as usize;
            let to = (range.end.min(end) - start) as usize;
            bytes[from..to].fill(0xff);
        }
        self.place = end;
        Ok(count)
    }
}

impl Seek for Overlay<'_> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.place = self.input.seek(to)?;
        Ok(self.place)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    #[test]
    fn all_changes_are_there_in_any_order_of_reading() {
        let bytes: Vec<u8> = (0..40).collect();
        let places = [2..3, 9..17, 30..32];
        let mut wanted = bytes.clone();
        for place in places.clone() {
            wanted[place.start as usize..place.end as usize].fill(0xff);
        }
        wanted[20..22].copy_from_slice(&[7, 7]);
        wanted.extend([0xff, 0xd9]);
        let mut input = Cursor::new(bytes);
        let mut overlay = Overlay::new(&mut input, (20, vec![7, 7]), &[0xff, 0xd9]).fill(&places);
        for step in 1..45 {
            overlay.seek(SeekFrom::Start(0)).unwrap();
            let mut found: Vec<u8> = Vec::new();
            let mut part = vec![0; step];
            loop {
                let count = overlay.read(&mut part).unwrap();
                if count == 0 {
                    break;
                }
                found.extend(&part[..count]);
            }
            assert_eq!(found, wanted, "{step}");
        }
        for start in 0..wanted.len() {
            overlay.seek(SeekFrom::Start(start as u64)).unwrap();
            let mut found = Vec::new();
            overlay.read_to_end(&mut found).unwrap();
            assert_eq!(found, wanted[start..], "{start}");
        }
    }
}
