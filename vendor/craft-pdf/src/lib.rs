//! The PDF writer used by WordCraft.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

mod link;
pub use link::safe_url;

#[cfg(feature = "write")]
pub mod write;
