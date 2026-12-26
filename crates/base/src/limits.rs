use std::fmt;

const MIB: u64 = 1024 * 1024;

/// How much a file may need. The caller sets the numbers, and [`Limits::default`] has the usual
/// ones.
///
/// ```
/// use uturis_base::Limits;
///
/// let mut limits = Limits::default();
/// limits.pixels = 100_000_000;
/// ```
///
/// The maximum of a number means that there is no limit. [`Limits::none`] begins with that. A
/// reader never multiplies a limit without a check for overflow.
///
/// The time is not here. [`Stop`](crate::Stop) has it, because it begins to run with the work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Limits {
    /// The most bytes of a file. The default is 64 MiB.
    ///
    /// A program that reads a file in parts, and does not keep it in memory, can set a larger
    /// number.
    pub input_bytes: u64,
    /// The most pixels of a picture that is decoded whole. The default is 24 megapixels (24 × 1024
    /// × 1024).
    ///
    /// A picture with more pixels can still give a smaller result if its format can be reduced
    /// while it is decoded. The result then has no more pixels than this either.
    pub pixels: u64,
    /// The most bytes of decoded pixels that a reader holds at one time: a whole picture, or one
    /// row, strip or tile of a larger one. The default is 96 MiB.
    ///
    /// A reader needs some memory beside them. The documentation of each crate says how much.
    pub decoder_bytes: u64,
    /// The longest side of a result, in pixels. The default is 16,384.
    ///
    /// The sides of the picture in the file can be longer, if the result is smaller.
    pub longest_side: u32,
    /// The most frames or pages of a file. The default is 10,000.
    ///
    /// A file with more of them gives [`Error::Limit`](crate::Error::Limit), and not its first
    /// pages.
    pub frames: u32,
}

impl Limits {
    /// Every limit at its maximum, also those that come later. It is for a program that sets only
    /// some limits, and wants no others.
    ///
    /// Without limits, a small file can fill the memory.
    ///
    /// ```
    /// use uturis_base::Limits;
    ///
    /// let mut limits = Limits::none();
    /// limits.decoder_bytes = 4 << 30;
    /// ```
    #[must_use]
    pub fn none() -> Self {
        Self {
            input_bytes: u64::MAX,
            pixels: u64::MAX,
            decoder_bytes: u64::MAX,
            longest_side: u32::MAX,
            frames: u32::MAX,
        }
    }
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            input_bytes: 64 * MIB,
            pixels: 24 * MIB,
            decoder_bytes: 96 * MIB,
            longest_side: 16_384,
            frames: 10_000,
        }
    }
}

/// Which limit was reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum LimitKind {
    /// [`Limits::input_bytes`]
    InputBytes,
    /// [`Limits::pixels`]
    Pixels,
    /// [`Limits::decoder_bytes`]
    DecoderBytes,
    /// [`Limits::longest_side`]
    LongestSide,
    /// [`Limits::frames`]
    Frames,
    /// The memory for the work on a document or a page, beside the pixels. It has no number in
    /// [`Limits`]. The crate that does the work has it as a constant, and its documentation names it.
    WorkBytes,
    /// The time for work that nothing can interrupt, as a crate estimates it before it begins. It is
    /// a constant too. The time for work that can be stopped is in [`Stop`](crate::Stop).
    WorkTime,
    /// The objects that a document is made of. This is a constant too.
    Objects,
}

impl fmt::Display for LimitKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::InputBytes => "bytes of the file",
            Self::Pixels => "pixels",
            Self::DecoderBytes => "bytes for decoding",
            Self::LongestSide => "pixels on the longest side",
            Self::Frames => "frames",
            Self::WorkBytes => "bytes for the work on it",
            Self::WorkTime => "milliseconds of work that nothing can stop",
            Self::Objects => "objects",
        })
    }
}
