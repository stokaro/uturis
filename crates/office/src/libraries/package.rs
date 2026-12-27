//! An absent optional entry is different from an error reading an existing one.
use crate::package::Failure;
use std::cell::RefCell;

pub struct Package<'a> {
    parts: &'a crate::package::Package<'a>,
    stop: &'a uturis_base::Stop,
    failure: &'a RefCell<Option<Failure>>,
}
impl<'a> Package<'a> {
    pub fn open(file: crate::Input<'a>) -> Option<Self> {
        Some(Self {
            parts: file.package?,
            stop: file.stop,
            failure: file.failure?,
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
            Err(error) => {
                self.failure.replace(Some(error));
                None
            }
        }
    }
}
