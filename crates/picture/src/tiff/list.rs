//! The list of entries of one page in a TIFF file.

use std::io::{Read, Seek, SeekFrom};

use tiff::tags::Tag;
use uturis_base::{Error, Result, Source};

/// A list of the old form cannot have more.
const MOST_ENTRIES: u64 = u16::MAX as u64;

pub(super) const BYTES: u16 = 1;
pub(super) const SHORT: u16 = 3;
const LONG: u16 = 4;
/// The place of another list.
const PLACE: u16 = 13;
pub(super) const LONG8: u16 = 16;
const PLACE8: u16 = 18;
/// Bytes without a meaning. The crate `tiff` takes them for numbers.
const ANY: u16 = 7;

/// The numbers of a TIFF file, in both orders of bytes and both sizes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Form {
    pub is_little: bool,
    /// Whether places have 8 bytes in place of 4.
    pub is_big: bool,
}

/// One entry, with the place of its values.
#[derive(Clone, Copy, Debug)]
pub(super) struct Entry {
    pub tag: u16,
    pub kind: u16,
    pub count: u64,
    place: u64,
}

/// The entries of one page. The values are still in the file.
pub(super) struct List {
    pub form: Form,
    /// The bytes of the file.
    pub size: u64,
    entries: Vec<Entry>,
}

impl Form {
    pub fn number(self, bytes: &[u8]) -> u64 {
        let add = |sum: u64, byte: &u8| sum << 8 | u64::from(*byte);
        if self.is_little {
            bytes.iter().rev().fold(0, add)
        } else {
            bytes.iter().fold(0, add)
        }
    }

    pub fn put(self, bytes: &mut Vec<u8>, number: u64, size: usize) {
        let number = number.to_le_bytes();
        let number = number[..size].iter().copied();
        if self.is_little {
            bytes.extend(number);
        } else {
            bytes.extend(number.rev());
        }
    }
}

impl Entry {
    /// The bytes of all values.
    pub fn size(&self) -> Option<u64> {
        size_of(self.kind)?.checked_mul(self.count)
    }
}

/// The bytes of one value.
fn size_of(kind: u16) -> Option<u64> {
    match kind {
        BYTES | 2 | 6 | ANY => Some(1),
        SHORT | 8 => Some(2),
        LONG | 9 | 11 | PLACE => Some(4),
        5 | 10 | 12 | LONG8 | 17 | PLACE8 => Some(8),
        _ => None,
    }
}

impl List {
    /// Reads the entries of the page at `place`, up to the end of the list or of the file. The rest
    /// of a cut list is of no use, and what is missing in it shows later.
    pub fn read(source: &mut Source<'_>, form: Form, place: u64) -> Result<Self> {
        let size = source.seek(SeekFrom::End(0));
        let size = source.settle_io(size)?;
        let mut list = Self {
            form,
            size,
            entries: Vec::new(),
        };
        let (count_size, place_size) = if form.is_big { (8, 8) } else { (2, 4) };
        let count = list.bytes(source, place, count_size)?;
        let count = count.ok_or_else(|| Error::damaged("the list of a page is missing"))?;
        let count = form.number(&count).min(MOST_ENTRIES);
        let start = place + count_size;
        let one = 4 + 2 * place_size;
        let there = size.saturating_sub(start) / one;
        let entries = list.bytes(source, start, count.min(there) * one)?;
        let entries = entries.unwrap_or_default();
        list.entries = (start..)
            .step_by(one as usize)
            .zip(entries.chunks_exact(one as usize))
            .filter_map(|(at, bytes)| {
                let (head, last) = bytes.split_at(4 + place_size as usize);
                let mut entry = Entry {
                    tag: form.number(&head[..2]) as u16,
                    kind: form.number(&head[2..4]) as u16,
                    count: form.number(&head[4..]),
                    place: form.number(last),
                };
                // A kind that nobody knows is as good as no entry.
                size_of(entry.kind)?;
                // Few bytes stand in the entry itself.
                if entry.size().is_some_and(|size| size <= place_size) {
                    entry.place = at + 4 + place_size;
                }
                Some(entry)
            })
            .collect();
        Ok(list)
    }

    pub fn find(&self, tag: Tag) -> Option<Entry> {
        let mut entries = self.entries.iter();
        entries.find(|entry| entry.tag == tag.to_u16()).copied()
    }

    /// Whether the file is long enough for all values of the entry.
    pub fn has_values(&self, entry: Entry) -> bool {
        let end = entry.size().and_then(|size| entry.place.checked_add(size));
        end.is_some_and(|end| end <= self.size)
    }

    /// The bytes of all values. `None` if a part of them is not in the file.
    pub fn values(&self, source: &mut Source<'_>, entry: Entry) -> Result<Option<Vec<u8>>> {
        match entry.size() {
            Some(size) => self.bytes(source, entry.place, size),
            None => Ok(None),
        }
    }

    /// The first number of an entry.
    pub fn first(&self, source: &mut Source<'_>, tag: Tag) -> Result<Option<u64>> {
        let entry = self.find(tag).filter(|entry| entry.count > 0);
        let Some(entry) = entry.filter(|entry| self.has_values(*entry)) else {
            return Ok(None);
        };
        let numbers = self.numbers(source, Entry { count: 1, ..entry })?;
        Ok(numbers.and_then(|numbers| numbers.first().copied()))
    }

    /// The same for a number that the crate `tiff` reads too. Both have to know the same.
    pub fn first_of_both(&self, source: &mut Source<'_>, tag: Tag) -> Result<Option<u64>> {
        match self.find(tag).filter(|entry| entry.kind == ANY) {
            Some(entry) if entry.count > 0 => {
                let kind = BYTES;
                let numbers = self.numbers(
                    source,
                    Entry {
                        count: 1,
                        kind,
                        ..entry
                    },
                )?;
                Ok(numbers.and_then(|numbers| numbers.first().copied()))
            }
            _ => self.first(source, tag),
        }
    }

    /// The whole numbers of an entry.
    pub fn numbers(&self, source: &mut Source<'_>, entry: Entry) -> Result<Option<Vec<u64>>> {
        let is_number = [BYTES, SHORT, LONG, PLACE, LONG8, PLACE8].contains(&entry.kind);
        let Some(size) = size_of(entry.kind).filter(|_| is_number) else {
            return Ok(None);
        };
        let values = self.values(source, entry)?;
        Ok(values.map(|values| {
            let values = values.chunks_exact(size as usize);
            values.map(|value| self.form.number(value)).collect()
        }))
    }

    /// Bytes that are not in the file are no error of the source.
    fn bytes(&self, source: &mut Source<'_>, place: u64, count: u64) -> Result<Option<Vec<u8>>> {
        let is_there = place.checked_add(count).is_some_and(|end| end <= self.size);
        let Some(count) = usize::try_from(count).ok().filter(|_| is_there) else {
            return Ok(None);
        };
        let mut bytes = vec![0; count];
        let read = source
            .seek(SeekFrom::Start(place))
            .and_then(|_| source.read_exact(&mut bytes));
        match source.settle_io(read) {
            Ok(()) => Ok(Some(bytes)),
            Err(Error::EndMissing | Error::Damaged { .. }) => Ok(None),
            Err(error) => Err(error),
        }
    }
}
