//! The allowance for our own work on a file.

use uturis_base::Result;

use super::too_long;

/// Each loop whose length comes from the file pays here, so none of them can keep the program busy.
/// A step is a letter that is read, or an element that is compared.
pub struct Work {
    left: usize,
}

impl Work {
    /// About a second. The real drawing that needs most has XXX.
    const ALL: usize = 300_000_000;

    pub fn new() -> Self {
        Self { left: Self::ALL }
    }

    pub fn pay(&mut self, steps: usize) -> Result<()> {
        self.left = self.left.checked_sub(steps).ok_or_else(|| too_long(None))?;
        Ok(())
    }
}
