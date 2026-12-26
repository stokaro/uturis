//! The resolution in EXIF data.

use crate::Resolution;

/// EXIF data has the form of a small TIFF file. The first list of entries has the resolution.
pub(crate) fn resolution(data: &[u8]) -> Option<Resolution> {
    let list = List::first(data)?;
    let (x, y) = (list.fraction(282)?, list.fraction(283)?);
    Resolution::with_unit(x, y, list.short(296).unwrap_or(2))
}

struct List<'a> {
    data: &'a [u8],
    is_little: bool,
    entries: &'a [u8],
}

impl<'a> List<'a> {
    fn first(data: &'a [u8]) -> Option<Self> {
        let is_little = match data.get(..4)? {
            b"II*\0" => true,
            b"MM\0*" => false,
            _ => return None,
        };
        let mut list = Self {
            data,
            is_little,
            entries: &[],
        };
        let at = list.long(data.get(4..8)?) as usize;
        let count = usize::from(list.number(data.get(at..at.checked_add(2)?)?));
        let entries = data.get(at + 2..)?;
        list.entries = entries.get(..count * 12).unwrap_or(entries);
        Some(list)
    }

    /// The type, the count and the value of an entry.
    fn entry(&self, tag: u16) -> Option<(u16, u32, &'a [u8])> {
        let (entries, _) = self.entries.as_chunks::<12>();
        let entry = entries
            .iter()
            .find(|entry| self.number(&entry[..2]) == tag)?;
        Some((
            self.number(&entry[2..4]),
            self.long(&entry[4..8]),
            &entry[8..],
        ))
    }

    fn short(&self, tag: u16) -> Option<u16> {
        match self.entry(tag)? {
            (3, 1, value) => Some(self.number(&value[..2])),
            _ => None,
        }
    }

    fn fraction(&self, tag: u16) -> Option<f32> {
        let (5, 1, value) = self.entry(tag)? else {
            return None;
        };
        let at = self.long(value) as usize;
        let value = self.data.get(at..at.checked_add(8)?)?;
        Some(self.long(&value[..4]) as f32 / self.long(&value[4..]) as f32)
    }

    fn number(&self, bytes: &[u8]) -> u16 {
        let bytes = [bytes[0], bytes[1]];
        if self.is_little {
            u16::from_le_bytes(bytes)
        } else {
            u16::from_be_bytes(bytes)
        }
    }

    fn long(&self, bytes: &[u8]) -> u32 {
        let bytes = [bytes[0], bytes[1], bytes[2], bytes[3]];
        if self.is_little {
            u32::from_le_bytes(bytes)
        } else {
            u32::from_be_bytes(bytes)
        }
    }
}
