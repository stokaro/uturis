use std::fmt;

/// Something that the file has, and that a result does not show. A result carries a list of these.
///
/// It has what pictures, drawings and the pages of PDF files need. The texts are for logs, as those of
/// [`Error`](crate::Error).
///
/// A program names all kinds in its `match`, without `_`. A new kind then does not compile there,
/// so it cannot reach a program that says nothing about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotShown {
    /// Rows of a picture could not be read.
    Rows {
        /// How many, if the decoder can tell. They are rows of the file, before it is turned or
        /// made smaller. With 0, only something after the last row is wrong.
        missing: Option<u32>,
        /// So many have nothing of the file. It is the same number as `missing`, or a smaller one if
        /// some rows of a JPEG are there in part. Without `missing`, rows that the result shows can
        /// be wrong.
        ///
        /// A damaged JPEG has one exception: rows at its end that have exactly the gray of `instead`
        /// themselves can count too.
        at_least: u32,
        why: Gap,
        /// What the result has at their place.
        instead: Instead,
    },
    /// The colors have this many bits for each channel, and the result has 8.
    Depth { bits: u8 },
    /// Pictures inside of a page or a drawing, or the masks of pictures, could not be decoded or are
    /// over a limit. The result is without them.
    Images {
        /// How many. One that the page shows twice counts twice.
        count: u32,
    },
    /// Characters of a text are not there, because the file does not have the font and nobody knows
    /// how they look, or because no font that the program gave has them. Their place is empty, or
    /// has the box of a font for this.
    Characters {
        /// How many. One that is there twice counts twice.
        count: u32,
        /// Which ones, each once. A PDF can have only the numbers of glyphs, and then this is empty.
        known: Vec<char>,
    },
    /// Fonts in the file could not be read. Their text is shown with another font, and characters
    /// that this one does not have are left out.
    Fonts {
        /// How many. One that the page chooses twice counts twice.
        count: u32,
    },
    /// Notes, stamps, form fields with a value, links with a frame, and other things that are on a page
    /// and not a part of its contents. Those that nobody would see anyway do not count.
    Annotations { count: u32 },
    /// Places that need something outside of the file, such as a picture or a font on a server. No
    /// crate opens another file or an address.
    Outside { count: u32 },
    /// A script. No crate runs one, so the result shows only what is there without it.
    Script,
    /// Something that moves. The result shows it as it is without the movement.
    Movement,
    /// Places with HTML inside of a drawing.
    Html { count: u32 },
    /// Places with a part of the format that the crate does not draw.
    Parts { count: u32 },
}

/// Why a part is missing. A `match` names both kinds, for the same reason as with [`NotShown`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gap {
    /// The file ends too early.
    EndMissing,
    /// The part is there, but it is damaged.
    Damaged,
}

/// What a result has at the place of a row that could not be read. A `match` names all kinds, for
/// the same reason as with [`NotShown`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Instead {
    /// The same pixels as in the row above.
    RowAbove,
    White,
    Black,
    /// The color that a JPEG decoder gives for a part without data. A progressive JPEG can also
    /// show the place with fewer details.
    Gray,
    Transparent,
}

impl fmt::Display for NotShown {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rows {
                missing,
                at_least,
                why,
                instead,
            } => {
                let why = match why {
                    Gap::EndMissing => "the file ends too early",
                    Gap::Damaged => "the file is damaged",
                };
                match (missing, at_least) {
                    (Some(0), _) => return write!(formatter, "no row is missing, but {why}"),
                    (Some(1), _) => formatter.write_str("1 row is missing")?,
                    (Some(rows), _) => write!(formatter, "{rows} rows are missing")?,
                    (None, 0) => formatter.write_str("a part of the picture can be missing")?,
                    (None, 1) => formatter.write_str("at least 1 row is missing")?,
                    (None, rows) => write!(formatter, "at least {rows} rows are missing")?,
                }
                let instead = match instead {
                    Instead::RowAbove => "the row above",
                    Instead::White => "white",
                    Instead::Black => "black",
                    Instead::Gray => "gray",
                    Instead::Transparent => "nothing",
                };
                write!(
                    formatter,
                    ", because {why}, and the result shows {instead} there"
                )
            }
            Self::Depth { bits } => write!(
                formatter,
                "the colors have {bits} bits for each channel, and only 8 are shown"
            ),
            Self::Images { count } => {
                write!(formatter, "pictures that could not be decoded: {count}")
            }
            // A log must not have words of the file, so it does not say which ones.
            Self::Characters { count, .. } => write!(
                formatter,
                "characters that are not shown, because there is no font for them: {count}"
            ),
            Self::Fonts { count } => write!(formatter, "fonts that could not be read: {count}"),
            Self::Annotations { count } => {
                write!(
                    formatter,
                    "notes and form fields that are not drawn: {count}"
                )
            }
            Self::Outside { count } => {
                write!(formatter, "places that need something outside: {count}")
            }
            Self::Script => formatter.write_str("the file has a script, and it did not run"),
            Self::Movement => formatter.write_str("the file has a movement, and it is not shown"),
            Self::Html { count } => write!(formatter, "places with HTML: {count}"),
            Self::Parts { count } => {
                write!(formatter, "places with a part that is not drawn: {count}")
            }
        }
    }
}
