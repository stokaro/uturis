//! The small types that all crates of Uturis share. It has no dependencies.
//!
//! - [`Stop`] ends work from another thread, or when its time is over.
//! - [`Limits`] says how much a file may need.
//! - [`Error`] says why there is no result, in kinds that a program can match.
//! - [`Picture`] has the pixels of a result, and [`NotShown`] says what they do not show.
//! - [`Source`] stands between a file and a decoder of another library, and keeps the errors of the
//!   file apart from those of the decoder.
//!
//! # A program with `panic = "abort"`
//!
//! The crate `uturis-pdf` ends the work on a page by unwinding. A program that uses it
//! cannot set `panic = "abort"`. The other crates do not need unwinding.
//!
//! The record [`docs/decisions/structure.md`][record] says how the crates belong together.
//!
//! [record]: https://github.com/stokaro/uturis/blob/main/docs/decisions/structure.md

mod error;
mod limits;
mod not_shown;
mod picture;
mod source;
mod stop;

pub use error::{Error, Result};
pub use limits::{LimitKind, Limits};
pub use not_shown::{Gap, Instead, NotShown};
pub use picture::{Picture, Pixels};
pub use source::Source;
pub use stop::{Stop, StopReason};

/// Bounded access to one named part, shared by book and office readers.
/// The caller provides the package, and names never denote local files.
pub trait PartReader {
    /// Return at most `most` bytes. Check `stop` during decompression.
    fn entry(&mut self, name: &str, most: usize, stop: &Stop) -> Result<Vec<u8>>;
}
