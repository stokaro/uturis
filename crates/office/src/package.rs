//! The application supplies the archive engine. A reader never opens a path from
//! an entry. Use the same entry index for listing and reading.
use std::cell::Cell;
use std::collections::BTreeMap;
use uturis_base::Stop;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    Password,
    Damaged,
    Duplicate(String),
    TooLarge,
    TooMany,
    Stopped,
    OutOfTime,
    Missing,
}
pub type Result<T> = std::result::Result<T, Failure>;

#[derive(Debug, Clone, Copy)]
pub struct Budget {
    pub entries: usize,
    pub part: u64,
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

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub size: Option<u64>,
}

/// Return file entries only. Enforce the budget while listing and while
/// decompressing, even when the size in the directory is wrong.
pub trait Parts {
    fn list(&self, budget: Budget, stop: &Stop) -> Result<Vec<Entry>>;
    fn read(&self, index: usize, most: u64, stop: &Stop) -> Result<Vec<u8>>;
}

/// Build a new in-memory package. The original input is never a destination.
pub trait Writer {
    fn build(&self, parts: &[(&str, &[u8])], budget: Budget, stop: &Stop) -> Result<Vec<u8>>;
}

fn check(stop: &Stop) -> Result<()> {
    stop.check().map_err(|why| match why {
        uturis_base::Error::OutOfTime => Failure::OutOfTime,
        _ => Failure::Stopped,
    })
}

fn normalized(name: &str) -> Result<String> {
    let path = name.replace('\\', "/");
    if path.contains(['\0', ':']) || path.split('/').any(|part| matches!(part, "" | "." | "..")) {
        return Err(Failure::Damaged);
    }
    Ok(path)
}

pub struct Package<'a> {
    parts: &'a dyn Parts,
    entries: Vec<Entry>,
    sizes: Vec<Cell<Option<u64>>>,
    remaining: Cell<u64>,
    index: BTreeMap<String, usize>,
    budget: Budget,
    stop: &'a Stop,
}

impl<'a> Package<'a> {
    pub fn open(parts: &'a dyn Parts, budget: Budget, stop: &'a Stop) -> Result<Self> {
        check(stop)?;
        let mut entries = parts.list(budget, stop)?;
        check(stop)?;
        if entries.len() > budget.entries {
            return Err(Failure::TooMany);
        }
        let mut index = BTreeMap::new();
        let mut total = 0u64;
        for (i, entry) in entries.iter_mut().enumerate() {
            check(stop)?;
            entry.name = normalized(&entry.name)?;
            if index.insert(entry.name.to_ascii_lowercase(), i).is_some() {
                return Err(Failure::Duplicate(entry.name.clone()));
            }
            let size = entry.size.unwrap_or_default();
            total = total.checked_add(size).ok_or(Failure::TooLarge)?;
            if size > budget.part || total > budget.total {
                return Err(Failure::TooLarge);
            }
        }
        Ok(Self {
            parts,
            sizes: entries.iter().map(|e| Cell::new(e.size)).collect(),
            remaining: Cell::new(budget.total - total),
            entries,
            index,
            budget,
            stop,
        })
    }
    pub fn names(&self) -> Vec<String> {
        self.entries.iter().map(|e| e.name.clone()).collect()
    }
    fn find(&self, name: &str) -> Result<usize> {
        self.index
            .get(&normalized(name)?.to_ascii_lowercase())
            .copied()
            .ok_or(Failure::Missing)
    }
    pub fn size(&self, name: &str) -> Option<u64> {
        self.sizes[self.find(name).ok()?].get()
    }
    pub fn read(&self, name: &str, most: u64) -> Result<Vec<u8>> {
        check(self.stop)?;
        let id = self.find(name)?;
        let most = most.min(self.budget.part).min(self.budget.total);
        let expected = self.sizes[id].get();
        let most = most.min(expected.unwrap_or(self.remaining.get()));
        if expected.is_some_and(|s| s > most) {
            return Err(Failure::TooLarge);
        }
        let bytes = self.parts.read(id, most, self.stop)?;
        check(self.stop)?;
        let len = bytes.len() as u64;
        if len > most {
            return Err(Failure::TooLarge);
        }
        if expected.is_some_and(|n| n != len) {
            return Err(Failure::Damaged);
        }
        if expected.is_none() {
            self.remaining.set(
                self.remaining
                    .get()
                    .checked_sub(len)
                    .ok_or(Failure::TooLarge)?,
            );
            self.sizes[id].set(Some(len));
        }
        Ok(bytes)
    }
}

/// Write only the parts of a new copy that another reader needs.
pub fn build(
    writer: &dyn Writer,
    parts: &[(&str, &[u8])],
    budget: Budget,
    stop: &Stop,
) -> Result<Vec<u8>> {
    check(stop)?;
    if parts.len() > budget.entries {
        return Err(Failure::TooMany);
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut total = 0u64;
    for &(name, bytes) in parts {
        check(stop)?;
        if !seen.insert(normalized(name)?.to_ascii_lowercase()) {
            return Err(Failure::Duplicate(name.into()));
        }
        let size = bytes.len() as u64;
        total = total.checked_add(size).ok_or(Failure::TooLarge)?;
        if size > budget.part || total > budget.total {
            return Err(Failure::TooLarge);
        }
    }
    let bytes = writer.build(parts, budget, stop)?;
    check(stop)?;
    if bytes.len() as u64 > budget.total {
        return Err(Failure::TooLarge);
    }
    Ok(bytes)
}
