//! An application supplies the archive engine. A reader never opens a path from
//! an entry. Each entry has an opaque number chosen by the adapter.
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
pub use uturis_base::{Error as Failure, Result};
use uturis_base::{LimitKind, Stop};

/// Limits on the directory and uncompressed bytes.
#[derive(Debug, Clone, Copy)]
pub struct Budget {
    /// Maximum number of file entries, including rejected names.
    pub entries: usize,
    /// Maximum size of one requested part.
    pub part: u64,
    /// Maximum total for distinct parts and failed attempts.
    pub total: u64,
}
impl Default for Budget {
    fn default() -> Self {
        Self {
            entries: 100_000,
            part: 64 << 20,
            total: 256 << 20,
        }
    }
}

/// A file in the directory.
#[derive(Clone, Debug)]
pub struct Entry {
    /// Adapter-specific number passed back to [Parts::read].
    pub id: usize,
    /// Name inside the package, including any directories.
    pub name: String,
    /// Uncompressed size, if known.
    pub size: Option<u64>,
}

/// Return file entries only. Enforce the budget while listing and while
/// decompressing, even when the size in the directory is wrong.
pub trait Parts {
    /// Stop at the directory limit. Large unused files are allowed.
    fn list(&self, budget: Budget, stop: &Stop) -> Result<Vec<Entry>>;
    /// Read by adapter id. Stop before producing more than `most` bytes.
    fn read(&self, id: usize, most: u64, stop: &Stop) -> Result<Vec<u8>>;
}

/// Build a new in-memory package. The original input is never a destination.
pub trait Writer {
    /// Write the normalized names and bytes within the given limits.
    fn build(&self, parts: &[(&str, &[u8])], budget: Budget, stop: &Stop) -> Result<Vec<u8>>;
}

fn limit(most: u64, needed: Option<u64>) -> Failure {
    Failure::Limit {
        kind: LimitKind::WorkBytes,
        most,
        needed,
    }
}

fn check_count(count: usize, budget: Budget) -> Result<()> {
    if count > budget.entries {
        return Err(Failure::Limit {
            kind: LimitKind::Objects,
            most: budget.entries as u64,
            needed: Some(count as u64),
        });
    }
    Ok(())
}

fn normalized(name: &str) -> Result<String> {
    let path = name.replace('\\', "/");
    if path.contains(['\0', ':']) || path.split('/').any(|part| matches!(part, "" | "." | "..")) {
        return Err(Failure::damaged("invalid package part name"));
    }
    Ok(path)
}

/// Directory entries that cannot be read by name.
#[derive(Default, Debug, Clone, Copy)]
pub struct Skipped {
    /// Number of invalid paths.
    pub invalid: usize,
    /// Number of distinct names shared by two or more entries.
    pub duplicate: usize,
}

/// A single-threaded view. The adapter may use a local reader or cache.
/// Open a separate view per thread. Each has its own budget.
pub struct Package<'a> {
    parts: &'a dyn Parts,
    entries: Vec<Entry>,
    sizes: Vec<Cell<Option<u64>>>,
    remaining: Cell<u64>,
    index: BTreeMap<String, Option<usize>>,
    budget: Budget,
    skipped: Skipped,
}

impl<'a> Package<'a> {
    /// List without reserving space for unused parts. Inspect [Self::skipped]
    /// to report omitted directory entries.
    pub fn open(parts: &'a dyn Parts, budget: Budget, stop: &Stop) -> Result<Self> {
        stop.check()?;
        let mut entries = parts.list(budget, stop)?;
        stop.check()?;
        check_count(entries.len(), budget)?;
        let mut index = BTreeMap::new();
        let mut skipped = Skipped::default();
        for (i, entry) in entries.iter_mut().enumerate() {
            stop.check()?;
            let Ok(name) = normalized(&entry.name) else {
                skipped.invalid += 1;
                continue;
            };
            entry.name = name;
            let position = index.entry(entry.name.clone()).or_insert(Some(i));
            if position.is_some_and(|first| first != i) {
                *position = None;
                skipped.duplicate += 1;
            }
        }
        Ok(Self {
            parts,
            sizes: entries.iter().map(|_| Cell::new(None)).collect(),
            remaining: Cell::new(budget.total),
            entries,
            index,
            budget,
            skipped,
        })
    }
    // Some converters decompress XML again from the original bytes. Reject
    // implausible declarations before passing the bytes to those libraries.
    pub(crate) fn check_xml(&self, stop: &Stop) -> Result<()> {
        let mut left = self.budget.total;
        for entry in &self.entries {
            stop.check()?;
            let Some((_, ext)) = entry.name.rsplit_once('.') else {
                continue;
            };
            if !ext.eq_ignore_ascii_case("xml") && !ext.eq_ignore_ascii_case("rels") {
                continue;
            }
            if let Some(size) = entry.size {
                if size > self.budget.part {
                    return Err(limit(self.budget.part, Some(size)));
                }
                left = left
                    .checked_sub(size)
                    .ok_or_else(|| limit(self.budget.total, None))?;
            }
        }
        Ok(())
    }

    // The text comparison also needs to know which names were left out.
    // The flag says that a lookup by this exact name identifies this entry.
    pub(crate) fn listed_names(&self) -> impl Iterator<Item = (&str, bool)> {
        self.entries.iter().enumerate().map(|(i, entry)| {
            let readable = self.index.get(&entry.name) == Some(&Some(i));
            (entry.name.as_str(), readable)
        })
    }

    /// Counts of names omitted from [Self::names].
    pub fn skipped(&self) -> Skipped {
        self.skipped
    }
    /// Unique readable names in their original order, with forward slashes.
    pub fn names(&self) -> Vec<String> {
        self.listed_names()
            .filter(|(_, readable)| *readable)
            .map(|(name, _)| name.to_owned())
            .collect()
    }
    fn find(&self, name: &str) -> Result<usize> {
        self.index
            .get(&normalized(name)?)
            .ok_or(Failure::MissingPart)?
            .ok_or(Failure::DuplicatePart)
    }
    pub(crate) fn contains(&self, name: &str) -> bool {
        self.find(name).is_ok()
    }
    /// Observed or listed size of a unique part, if known.
    pub fn size(&self, name: &str) -> Option<u64> {
        let i = self.find(name).ok()?;
        self.sizes[i].get().or(self.entries[i].size)
    }
    /// Read one case-sensitive name. Charge a successful part once. On an
    /// error the adapter cannot say how far it got, so keep its reservation.
    pub fn read(&self, name: &str, most: u64, stop: &Stop) -> Result<Vec<u8>> {
        stop.check()?;
        let i = self.find(name)?;
        let entry = &self.entries[i];
        let paid = self.sizes[i].get();
        let expected = paid.or(entry.size);
        let available = self.remaining.get();
        let most = most.min(self.budget.part).min(paid.unwrap_or(available));
        if expected.is_some_and(|size| size > most) {
            return Err(limit(most, expected));
        }
        let reserved = expected.unwrap_or(most);
        let result = self.parts.read(entry.id, reserved, stop);
        let checked = stop.check().and(result).and_then(|bytes| {
            let len = bytes.len() as u64;
            if len > reserved {
                return Err(limit(reserved, Some(len)));
            }
            if expected.is_some_and(|size| size != len) {
                return Err(Failure::damaged("incorrect package part size"));
            }
            Ok(bytes)
        });
        match &checked {
            Ok(bytes) if paid.is_none() => {
                let len = bytes.len() as u64;
                self.remaining.set(available - len);
                self.sizes[i].set(Some(len));
            }
            Err(_) => self.remaining.set(available.saturating_sub(reserved)),
            _ => {}
        }
        checked
    }
}

/// Write only the parts of a new copy that another reader needs.
pub fn build(
    writer: &dyn Writer,
    parts: &[(&str, &[u8])],
    budget: Budget,
    stop: &Stop,
) -> Result<Vec<u8>> {
    stop.check()?;
    check_count(parts.len(), budget)?;
    let mut names = Vec::with_capacity(parts.len());
    let mut total = 0u64;
    for &(name, bytes) in parts {
        stop.check()?;
        names.push(normalized(name)?);
        let size = bytes.len() as u64;
        if size > budget.part {
            return Err(limit(budget.part, Some(size)));
        }
        total = total
            .checked_add(size)
            .ok_or_else(|| limit(budget.total, None))?;
        if total > budget.total {
            return Err(limit(budget.total, Some(total)));
        }
    }
    let mut seen = BTreeSet::new();
    let mut clean = Vec::with_capacity(parts.len());
    for (name, (_, bytes)) in names.iter().zip(parts) {
        if !seen.insert(name) {
            return Err(Failure::DuplicatePart);
        }
        clean.push((name.as_str(), *bytes));
    }
    let bytes = writer.build(&clean, budget, stop)?;
    stop.check()?;
    if bytes.len() as u64 > budget.total {
        return Err(limit(budget.total, Some(bytes.len() as u64)));
    }
    Ok(bytes)
}

impl uturis_base::PartReader for Package<'_> {
    fn entry(&mut self, name: &str, most: usize, stop: &Stop) -> Result<Vec<u8>> {
        self.read(name, most as u64, stop)
    }
}
