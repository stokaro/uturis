//! The fonts for the words of a drawing. They come from the caller.

use std::collections::BTreeSet;
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

/// What the words of a drawing need, so that a program can load only these fonts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct WantedFonts {
    /// The families that the file names, each once and in its order. They can be general names such
    /// as `sans-serif`. A file can name none, and it can name some that no word uses.
    pub families: Vec<String>,
    /// All letters of the words.
    pub letters: BTreeSet<char>,
}

/// The fonts that the program gives. The crate looks for no others.
///
/// If the wanted family is missing, the crate takes the font for [`UsualFont::Serif`], and for a
/// letter that this one does not have, the first font that has it.
#[derive(Clone, Debug, Default)]
pub struct Fonts {
    pub(super) sources: Vec<FontSource>,
    pub(super) names: Vec<[String; 2]>,
    pub(super) usual: Vec<(UsualFont, String)>,
}

/// The content of a font file. Many drawings can share it.
type Content = Arc<dyn AsRef<[u8]> + Send + Sync>;

#[derive(Clone)]
#[cfg_attr(
    not(feature = "svg"),
    expect(dead_code, reason = "only a program that draws reads the fonts")
)]
pub(super) enum FontSource {
    File(PathBuf),
    Content(Content),
}

impl fmt::Debug for FontSource {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::File(path) => write!(formatter, "File({})", path.display()),
            Self::Content(_) => formatter.write_str("Content"),
        }
    }
}

/// The general names that a file can have in place of a family.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UsualFont {
    /// It also takes the place of a family that is missing.
    Serif,
    SansSerif,
    Monospace,
    Cursive,
    Fantasy,
}

impl Fonts {
    /// No fonts. The words of a drawing are not drawn then.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a font file (TrueType, OpenType or a collection). It is read later, and only if the
    /// drawing has words. A file that cannot be read is not there: the letters that are missing
    /// because of that are in [`NotShown::Characters`](uturis_base::NotShown::Characters).
    pub fn add_file(&mut self, path: impl Into<PathBuf>) {
        self.sources.push(FontSource::File(path.into()));
    }

    /// Adds the content of a font file. A program that draws many files can give the same content each
    /// time, for example in an `Arc`, and nothing copies it.
    pub fn add_bytes(&mut self, font: impl AsRef<[u8]> + Send + Sync + 'static) {
        self.sources.push(FontSource::Content(Arc::new(font)));
    }

    /// Lets `family` stand for `wanted`, for example `Liberation Sans` for `Arial`. A font with the
    /// wanted name comes first, if there is one.
    pub fn add_name(&mut self, wanted: impl Into<String>, family: impl Into<String>) {
        self.names.push([wanted.into(), family.into()]);
    }

    /// Sets the family for a general name.
    pub fn set_usual(&mut self, usual: UsualFont, family: impl Into<String>) {
        self.usual.push((usual, family.into()));
    }
}
