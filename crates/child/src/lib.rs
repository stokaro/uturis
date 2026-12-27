//! An optional worker for applications that read files in a child process.
//! The worker runs the current executable. Dispatch CHILD_PROCESS before
//! starting threads. See tests/exchange.rs. Linux supports memory and file limits,
//! process groups and CPU limits. macOS lacks the memory and rights limits.
//! Windows uses a job object and a wall timeout. It has no file or network restrictions.
use std::time::Duration;
mod error;
#[cfg(unix)]
mod limited;
#[cfg(unix)]
mod rights;
#[cfg(unix)]
mod run;
#[cfg(unix)]
mod start;
#[cfg(unix)]
mod worker;
pub use error::{Error, Result};
#[cfg(unix)]
pub use rights::{Rights, rights_left, try_rights};
#[cfg(unix)]
use run::{Bounds, plain};
#[cfg(unix)]
pub use worker::{Worker, work, work_with_stack};
pub const CHILD_PROCESS: &str = "child-process";
pub const RIGHTS: &str = "rights";
pub const OUT_OF_MEMORY: &str = "a library got no memory";

/// What a worker may use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// In bytes, for all questions together.
    pub memory: u64,
    /// The seconds of processor time for each question.
    pub seconds: u64,
    /// The time for each answer on the clock. A busy machine needs much more
    /// than the processor time, so this is only for a process that hangs.
    pub wait: Duration,
}

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{Worker, work, work_with_stack};
