use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::{Error, Result};

/// Ends work early: another thread asks for it, or the time is over.
///
/// A clone shares the flag, so one call of [`Stop::stop`] ends the work of all clones. The deadline
/// belongs to each clone alone. A viewer can keep one `Stop` for a document and give each page its
/// own time:
///
/// ```
/// use std::time::Duration;
/// use uturis_base::Stop;
///
/// let document = Stop::new();
/// let page = document.clone().with_time_limit(Duration::from_secs(15));
/// document.stop();
/// assert!(page.is_stopped());
/// ```
///
/// A check costs one atomic load, and one look at the clock if there is a deadline. That is cheap
/// enough for each row of a picture and for each operator of a page.
#[derive(Clone, Debug, Default)]
pub struct Stop {
    flag: Arc<AtomicBool>,
    deadline: Option<Instant>,
}

/// Why the work ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopReason {
    /// The caller asked for it.
    Caller,
    /// The deadline is over.
    Time,
}

impl Stop {
    /// Work that ends only when [`Stop::stop`] is called.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Uses a flag that the program already has. `true` means stop. Nobody may set it back to
    /// `false`.
    #[must_use]
    pub fn from_flag(flag: Arc<AtomicBool>) -> Self {
        Self {
            flag,
            deadline: None,
        }
    }

    /// Adds a deadline. An earlier one that is already there stays.
    #[must_use]
    pub fn with_deadline(mut self, deadline: Instant) -> Self {
        self.deadline = Some(self.deadline.map_or(deadline, |old| old.min(deadline)));
        self
    }

    /// Adds a deadline that is `limit` away from now. A limit that is too long for the clock is no
    /// limit.
    #[must_use]
    pub fn with_time_limit(self, limit: Duration) -> Self {
        match Instant::now().checked_add(limit) {
            Some(deadline) => self.with_deadline(deadline),
            None => self,
        }
    }

    /// Asks this work and that of all clones to end.
    pub fn stop(&self) {
        self.flag.store(true, Ordering::Release);
    }

    /// The flag, for a library that looks at one by itself.
    ///
    /// The flag does not know the deadline. Work in a library that sees only the flag needs
    /// somebody else who sets one when the time is over.
    #[must_use]
    pub fn flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.flag)
    }

    /// The deadline, for work that has to wait for something.
    #[must_use]
    pub fn deadline(&self) -> Option<Instant> {
        self.deadline
    }

    /// Why the work has to end, or `None` if it can go on. If both reasons are true, it is the
    /// caller.
    #[must_use]
    pub fn reason(&self) -> Option<StopReason> {
        if self.flag.load(Ordering::Acquire) {
            return Some(StopReason::Caller);
        }
        let deadline = self.deadline?;
        (Instant::now() >= deadline).then_some(StopReason::Time)
    }

    /// Whether the work has to end.
    #[must_use]
    pub fn is_stopped(&self) -> bool {
        self.reason().is_some()
    }

    /// The same as an error, for use with `?`.
    ///
    /// # Errors
    ///
    /// [`Error::Stopped`] or [`Error::OutOfTime`].
    pub fn check(&self) -> Result<()> {
        match self.reason() {
            None => Ok(()),
            Some(reason) => Err(reason.into()),
        }
    }

    /// [`Stop::is_stopped`] as a closure, for a library that calls one.
    pub fn callback(&self) -> impl Fn() -> bool + Clone + Send + Sync + 'static {
        let stop = self.clone();
        move || stop.is_stopped()
    }
}

impl From<StopReason> for Error {
    fn from(reason: StopReason) -> Self {
        match reason {
            StopReason::Caller => Self::Stopped,
            StopReason::Time => Self::OutOfTime,
        }
    }
}
