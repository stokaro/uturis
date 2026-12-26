use std::fmt;

/// Something that the file has, and that a result does not show. A result carries a list of these.
///
/// The texts are for logs, as those of [`Error`](crate::Error). Later crates add kinds of their own
/// here.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum NotShown {
    /// Rows of a picture could not be read.
    Rows {
        /// How many, if the decoder can tell. They are rows of the file, before it is turned or
        /// made smaller. With 0, only something after the last row is wrong.
        missing: Option<u32>,
        why: Gap,
    },
    /// The colors have this many bits for each channel, and the result has 8.
    Depth { bits: u8 },
}

/// Why a part is missing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Gap {
    /// The file ends too early.
    EndMissing,
    /// The part is there, but it is damaged.
    Damaged,
}

impl fmt::Display for NotShown {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rows { missing, why } => {
                match missing {
                    Some(0) => formatter.write_str("no row is missing")?,
                    Some(1) => formatter.write_str("1 row is missing")?,
                    Some(rows) => write!(formatter, "{rows} rows are missing")?,
                    None => formatter.write_str("a part of the picture is missing")?,
                }
                let link = if *missing == Some(0) {
                    "but"
                } else {
                    "because"
                };
                let why = match why {
                    Gap::EndMissing => "the file ends too early",
                    Gap::Damaged => "the file is damaged",
                };
                write!(formatter, ", {link} {why}")
            }
            Self::Depth { bits } => write!(
                formatter,
                "the colors have {bits} bits for each channel, and only 8 are shown"
            ),
        }
    }
}
