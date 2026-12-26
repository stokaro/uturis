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
/// The time is not here. [`Stop`](crate::Stop) has it, because it begins to run with the work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Limits {
    /// The most bytes of a file. The default is 64 MiB.
    ///
    /// A program that reads a file in parts, and does not keep it in memory, can set a larger
    /// number.
    pub input_bytes: u64,
    /// The most pixels of a picture that is decoded whole, and of a result. The default is 24
    /// megapixels (24 × 1024 × 1024).
    ///
    /// A picture with more pixels can still give a smaller result if its format can be reduced
    /// while it is decoded.
    pub pixels: u64,
    /// The most bytes of decoded pixels that a reader holds at one time: a whole picture, or one
    /// row, strip or tile of a larger one. The default is 96 MiB.
    ///
    /// A reader needs some memory beside them. The documentation of each crate says how much.
    pub decoder_bytes: u64,
    /// The longest side of a result, in pixels. The default is 16,384.
    pub longest_side: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            input_bytes: 64 * MIB,
            pixels: 24 * MIB,
            decoder_bytes: 96 * MIB,
            longest_side: 16_384,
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
    /// Frames or pages of one file. This number is fixed in the crate that reads the file.
    Frames,
}

impl fmt::Display for LimitKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::InputBytes => "bytes of the file",
            Self::Pixels => "pixels",
            Self::DecoderBytes => "bytes for decoding",
            Self::LongestSide => "pixels on the longest side",
            Self::Frames => "frames",
        })
    }
}
