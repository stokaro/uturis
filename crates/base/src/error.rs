use std::borrow::Cow;
use std::{fmt, io};

use crate::LimitKind;

pub type Result<T> = std::result::Result<T, Error>;

/// Why there is no result.
///
/// The texts are for logs. A program writes its own for its users, in their language, so it matches
/// the kinds. It can also show `what` to its users: this is short English, and never has text from
/// the file, such as names or paths.
///
/// # Files at fault, and sources at fault
///
/// A source, a file that ends too early and a decoder can all give an `io::Error`. They are not the
/// same for a user, so each has its kind:
///
/// - [`Error::EndMissing`]: the data ends too early.
/// - [`Error::Damaged`]: a decoder found a mistake in the data.
/// - [`Error::Read`]: the source failed, such as a disk or an archive. The file can be good.
///
/// [`Source`](crate::Source) tells them apart. There is no `From<io::Error>`, because a `?` cannot:
///
/// ```compile_fail,E0277
/// fn read(mut file: impl std::io::Read) -> uturis_base::Result<u8> {
///     let mut byte = [0];
///     file.read_exact(&mut byte)?;
///     Ok(byte[0])
/// }
/// ```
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
    /// The requested package part is absent.
    MissingPart,
    /// A package has several entries for the requested name.
    DuplicatePart,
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
    /// back an error of its own that it put inside. The text of this kind does not repeat it,
    /// because [`source`](std::error::Error::source) gives it.
    Read(io::Error),
}

impl Error {
    /// [`Error::NotSupported`] with a few words in English.
    pub fn not_supported(what: impl Into<Cow<'static, str>>) -> Self {
        Self::NotSupported { what: what.into() }
    }

    /// [`Error::Damaged`] with a few words in English.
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
            Self::MissingPart => formatter.write_str("the package part is missing"),
            Self::DuplicatePart => formatter.write_str("the package part occurs more than once"),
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
            Self::Read(_) => formatter.write_str("the file could not be read"),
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
