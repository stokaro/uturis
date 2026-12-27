use std::fmt;

use crate::NotShown;

/// An upright picture: one out of a file, or a page of a document that a crate has drawn.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub pixels: Pixels,
    /// What the file has, and the pixels do not show.
    pub not_shown: Vec<NotShown>,
}

impl Picture {
    /// A picture that shows everything. The pixels have to fit the size.
    #[must_use]
    pub fn new(width: u32, height: u32, pixels: Pixels) -> Self {
        Self {
            width,
            height,
            pixels,
            not_shown: Vec::new(),
        }
    }

    /// Says what the picture does not show.
    #[must_use]
    pub fn with_not_shown(mut self, not_shown: Vec<NotShown>) -> Self {
        self.not_shown = not_shown;
        self
    }
}

/// The pixels of a picture. Gray stays gray, so a scan needs a quarter of the memory.
///
/// Each number has 8 bits. The rows come from the top, without space between them. The crate that
/// made the picture says what the colors mean.
#[derive(Clone, PartialEq, Eq)]
pub enum Pixels {
    /// One byte for each pixel. Black and white is 0 and 255.
    Gray(Vec<u8>),
    /// Red, green and blue.
    Rgb(Vec<u8>),
    /// Red, green, blue and alpha. The colors are not multiplied with alpha, also if the file has
    /// them like that. Gray with alpha has this form too.
    Rgba(Vec<u8>),
}

impl Pixels {
    /// How many bytes a pixel has.
    #[must_use]
    pub fn channels(&self) -> usize {
        match self {
            Self::Gray(_) => 1,
            Self::Rgb(_) => 3,
            Self::Rgba(_) => 4,
        }
    }

    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        match self {
            Self::Gray(bytes) | Self::Rgb(bytes) | Self::Rgba(bytes) => bytes,
        }
    }

    /// Red, green, blue and alpha for each pixel, for a program that wants one form. The colors are
    /// not multiplied with alpha.
    ///
    /// Gray and RGB need new memory for it, and are in memory together with the new bytes. The color
    /// profile of a gray file does not fit them any more.
    #[must_use]
    pub fn into_rgba(self) -> Vec<u8> {
        match self {
            Self::Gray(bytes) => {
                let pixels = bytes.iter().map(|&gray| [gray, gray, gray, 255]);
                pixels.collect::<Vec<_>>().into_flattened()
            }
            Self::Rgb(bytes) => {
                let pixels = bytes.as_chunks::<3>().0.iter();
                let pixels = pixels.map(|&[red, green, blue]| [red, green, blue, 255]);
                pixels.collect::<Vec<_>>().into_flattened()
            }
            Self::Rgba(bytes) => bytes,
        }
    }
}

impl fmt::Debug for Picture {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Picture")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("pixels", &self.pixels)
            .field("not_shown", &self.not_shown)
            .finish_non_exhaustive()
    }
}

/// Without the bytes, because there are millions of them.
impl fmt::Debug for Pixels {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Self::Gray(_) => "Gray",
            Self::Rgb(_) => "Rgb",
            Self::Rgba(_) => "Rgba",
        };
        write!(formatter, "{name}({} bytes)", self.as_bytes().len())
    }
}
