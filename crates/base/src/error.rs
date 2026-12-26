use std::borrow::Cow;
use std::{fmt, io};

use crate::LimitKind;

pub type Result<T> = std::result::Result<T, Error>;

/// Why there is no result.
///
/// The texts are for logs. A program writes its own for its users, in their language, so it matches
/// the kinds.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// The content is not in a format that the crate knows.
    UnknownFormat,
    /// The format is known, but not this kind of it. The file itself can be good.
    NotSupported { what: Cow<'static, str> },
    /// The content breaks the rules of its format.
    Damaged { what: Cow<'static, str> },
    /// The file ends before its content does.
    EndMissing,
    /// The caller asked for a page or a frame that the file does not have. The first one is 0.
    NoSuchPage { index: u32, count: u32 },
    /// The file is encrypted, and the password is missing or wrong.
    PasswordNeeded,
    /// The file needs more than the caller allows.
    Limit {
        kind: LimitKind,
        /// The limit.
        most: u64,
        /// What the file needs, if this is known.
        needed: Option<u64>,
    },
    /// The deadline of [`Stop`](crate::Stop) is over.
    OutOfTime,
    /// The caller stopped the work with [`Stop`](crate::Stop).
    Stopped,
    /// The source gave this error for a read or a seek. It is the same value, so a program gets
    /// back an error of its own that it put inside.
    Read(io::Error),
}

impl Error {
    /// [`Error::NotSupported`] with a text for logs.
    pub fn not_supported(what: impl Into<Cow<'static, str>>) -> Self {
        Self::NotSupported { what: what.into() }
    }

    /// [`Error::Damaged`] with a text for logs.
    pub fn damaged(what: impl Into<Cow<'static, str>>) -> Self {
        Self::Damaged { what: what.into() }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownFormat => formatter.write_str("the format of the file is not known"),
            Self::NotSupported { what } => write!(formatter, "not supported: {what}"),
            Self::Damaged { what } => write!(formatter, "the file is damaged: {what}"),
            Self::EndMissing => formatter.write_str("the end of the file is missing"),
            Self::NoSuchPage { index, count } => write!(
                formatter,
                "there is no page {index}: the file has {count}, and the first one is 0"
            ),
            Self::PasswordNeeded => formatter.write_str("the file needs a password"),
            Self::Limit {
                kind,
                most,
                needed: Some(needed),
            } => write!(
                formatter,
                "a limit was reached: the file needs {needed} {kind}, and the limit is {most}"
            ),
            Self::Limit {
                kind,
                most,
                needed: None,
            } => write!(
                formatter,
                "a limit was reached: the file needs more than {most} {kind}"
            ),
            Self::OutOfTime => formatter.write_str("the time is over"),
            Self::Stopped => formatter.write_str("the caller stopped the work"),
            Self::Read(error) => write!(formatter, "the file could not be read: {error}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Read(error) => Some(error),
            _ => None,
        }
    }
}
