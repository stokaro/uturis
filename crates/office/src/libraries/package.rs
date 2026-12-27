//! An absent optional entry is different from an error reading an existing one.
use crate::package::Failure;
use std::cell::RefCell;

pub struct Package<'a> {
    parts: &'a crate::package::Package<'a>,
    stop: &'a uturis_base::Stop,
    failure: &'a RefCell<Option<Failure>>,
    incomplete: Option<&'a std::cell::Cell<bool>>,
}
impl<'a> Package<'a> {
    pub fn open(file: crate::Input<'a>) -> Option<Self> {
        Some(Self {
            parts: file.package?,
            stop: file.stop,
            failure: file.failure?,
            incomplete: file.incomplete,
        })
    }
    pub fn names(&self) -> Vec<String> {
        self.parts.names()
    }
    pub fn size(&self, name: &str) -> Option<u64> {
        self.parts.size(name)
    }
    pub fn read(&self, name: &str, most: u64) -> Option<Vec<u8>> {
        if self.failure.borrow().is_some() {
            return None;
        }
        match self.parts.read(name, most, self.stop) {
            Ok(bytes) => Some(bytes),
            Err(Failure::MissingPart) => None,
            // The converter can still have pages from the other parts. Keep
            // reading them and flag the incomplete comparison for this call.
            Err(Failure::Damaged { .. } | Failure::EndMissing | Failure::DuplicatePart)
                if let Some(incomplete) = self.incomplete =>
            {
                incomplete.set(true);
                None
            }
            Err(error) => {
                self.failure.replace(Some(error));
                None
            }
        }
    }
}
