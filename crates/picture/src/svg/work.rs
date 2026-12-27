//! The allowance for our own work on a file.

use uturis_base::{Result, Stop};

use super::too_long;

/// Each loop whose length comes from the file pays here, so none of them can keep the program busy.
/// A step is a letter that is read, or an element that is compared.
pub struct Work {
    left: usize,
    stop: Stop,
    until_check: usize,
}

impl Work {
    /// A shared allowance for parsing, style resolution and counting references.
    const ALL: usize = 300_000_000;

    pub fn new(stop: &Stop) -> Self {
        Self {
            left: Self::ALL,
            stop: stop.clone(),
            until_check: 0,
        }
    }

    pub fn pay(&mut self, steps: usize) -> Result<()> {
        if steps >= self.until_check {
            self.stop.check()?;
            self.until_check = 32_768;
        } else {
            self.until_check -= steps;
        }
        self.left = self.left.checked_sub(steps).ok_or_else(|| too_long(None))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::svg::{elements::Elements, plain, sheet::Sheet, value, weight};
    use resvg::usvg::roxmltree::Document;

    #[test]
    fn cancellation_is_checked_again_during_work() {
        let stop = Stop::new();
        let mut work = Work::new(&stop);
        work.pay(1).unwrap();
        stop.stop();
        assert!(work.pay(32_768).is_err());
    }

    #[test]
    fn expanded_values_and_selector_storage_use_the_allowance() {
        let mut work = Work::new(&Stop::new());
        work.left = 1000;
        let names = [("--a".to_owned(), "x".repeat(200))].into();
        assert!(value::resolved("var(--a)", &names, &mut work).is_err());
        work.left = 5000;
        assert!(Sheet::default().read("a,a,a{fill:red}", &mut work).is_err());
    }

    #[test]
    fn each_mask_pays_for_its_parents() {
        let xml = "<svg xmlns='http://www.w3.org/2000/svg'><g><g><mask/><mask/></g></g></svg>";
        let document = Document::parse(xml).unwrap();
        let elements = Elements::of(&document).unwrap();
        let mut work = Work::new(&Stop::new());
        let mut drawing = plain::read(&elements, &[], &mut work).unwrap();
        // Five elements and only enough for one walk up the tree.
        work.left = 5 * 300 + 300;
        assert!(weight::check(&mut drawing, &mut work).is_err());
    }
}
