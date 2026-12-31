//! An absent optional entry is different from an error reading an existing one.
use crate::package::Failure;
use std::cell::RefCell;

pub struct Package<'a> {
    parts: &'a crate::package::Package<'a>,
    stop: &'a uturis_base::Stop,
    failure: &'a RefCell<Option<Failure>>,
    recover_parts: bool,
}
impl<'a> Package<'a> {
    pub fn open<B>(file: crate::Input<'a, B>) -> Option<Self> {
        Some(Self {
            parts: file.package?,
            stop: file.stop,
            failure: file.failure?,
            recover_parts: file.recover_parts,
        })
    }
    pub fn names(&self) -> Vec<String> {
        self.parts.names()
    }
    pub fn contains(&self, name: &str) -> bool {
        self.parts.contains(name)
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
            // The reader of each part knows what was lost. Only the text
            // comparison can say whether words could not be checked.
            Err(Failure::Damaged { .. } | Failure::EndMissing | Failure::DuplicatePart)
                if self.recover_parts =>
            {
                None
            }
            Err(error) => {
                self.failure.replace(Some(error));
                None
            }
        }
    }
}
