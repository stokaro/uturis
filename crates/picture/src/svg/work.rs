//! The allowance for our own work on a file.

use uturis_base::{Result, Stop};

use super::too_long;

/// Everything that reads the file of a stranger, or puts something into the new one, pays here:
///
/// - [`Elements`](super::elements::Elements) has the elements, attributes and texts of the file, and
///   gives them out only for this.
/// - [`New`](super::drawing::New) takes the values of the new file only for this.
///
/// So a new loop cannot forget to count. A step is a letter that is read, or something small that is
/// compared, and takes a nanosecond or two. What stays in the memory costs more, see [`Work::keep`].
pub struct Work<'a> {
    left: usize,
    /// The steps until the next look at `stop`.
    next_look: usize,
    stop: &'a Stop,
}

impl<'a> Work<'a> {
    /// Less than a second. The real drawing that needs most is far below a tenth of it.
    const ALL: usize = 300_000_000;
    const BETWEEN_LOOKS: usize = 1_000_000;

    pub fn new(stop: &'a Stop) -> Self {
        Self {
            left: Self::ALL,
            next_look: Self::BETWEEN_LOOKS,
            stop,
        }
    }

    /// For a copy of something in the file. All of them together have less than 60 MB.
    pub fn keep(&mut self, bytes: usize) -> Result<()> {
        self.pay(bytes.saturating_mul(5))
    }

    pub fn pay(&mut self, steps: usize) -> Result<()> {
        self.left = self.left.checked_sub(steps).ok_or_else(|| too_long(None))?;
        match self.next_look.checked_sub(steps) {
            Some(left) => self.next_look = left,
            None => {
                self.next_look = Self::BETWEEN_LOOKS;
                self.stop.check()?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uturis_base::{Error, LimitKind};

    #[test]
    fn cancellation_is_checked_again_during_work() {
        let stop = Stop::new();
        let mut work = Work::new(&stop);
        work.pay(1).unwrap();
        stop.stop();
        assert!(matches!(work.pay(Work::BETWEEN_LOOKS), Err(Error::Stopped)));
    }

    #[test]
    fn retained_bytes_and_processing_share_one_allowance() {
        let stop = Stop::new();
        let mut work = Work::new(&stop);
        work.pay(Work::ALL - 5).unwrap();
        work.keep(1).unwrap();
        assert!(matches!(
            work.pay(1),
            Err(Error::Limit {
                kind: LimitKind::WorkTime,
                ..
            })
        ));
    }
}
