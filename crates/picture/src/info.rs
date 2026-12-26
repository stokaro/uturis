use std::fmt;

use image::metadata::Orientation;

use crate::Format;

/// What the head of a file says about one frame. No pixel is decoded for it.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Info {
    pub format: Format,
    /// The columns of the pixels as they are stored, before the picture is turned. For a frame of
    /// an animation, this is the size of the whole animation.
    pub width: u32,
    /// The rows of the pixels as they are stored.
    pub height: u32,
    /// How many frames or pages the file has. It is at least 1.
    pub frames: u32,
    /// The way from the stored pixels to the upright picture. The result of
    /// [`PictureFile::decode`](crate::PictureFile::decode) is already upright.
    pub direction: Direction,
    /// The resolution, if the file names one in a unit of length. It belongs to the stored pixels.
    pub resolution: Option<Resolution>,
    pub channels: Channels,
    /// How many bits the file has for one channel of a pixel. For a palette, these are the bits of
    /// a color in it.
    pub bits: u8,
    /// `None` if the file has none, or one that is damaged. The gamma value of a PNG is not here.
    pub profile: Option<Profile>,
    /// Only for a JPEG.
    pub jpeg: Option<JpegInfo>,
}

/// What a program has to know before it puts the bytes of a JPEG into another file, such as a PDF.
///
/// # CMYK
///
/// In a CMYK file with the mark of Adobe, 255 stands for no ink and 0 for all of it. A PDF needs a
/// `Decode` array for such values. Without the mark it is the other way around.
///
/// [`PictureFile::decode`](crate::PictureFile::decode) looks at the mark. For both kinds, it
/// multiplies the light that each color leaves with the light that black leaves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct JpegInfo {
    /// The numbers of a pixel: 1 for gray, 3 for colors, and 4 for CMYK. A file with 2 is rare. It
    /// is [`Channels::Gray`] here, and the second number is taken as alpha.
    pub components: u8,
    /// Whether it is one of the rare files without a loss, which most programs cannot read.
    pub is_lossless: bool,
    /// The number for the colors in the mark of Adobe, if the file has this mark: 0 if the numbers
    /// are RGB or CMYK as they are, 1 for YCbCr, and 2 for CMYK whose first three numbers are
    /// stored as YCbCr.
    pub adobe_transform: Option<u8>,
}

impl Info {
    /// Width and height of the upright picture.
    #[must_use]
    pub fn upright_size(&self) -> (u32, u32) {
        if self.direction.swaps_sides() {
            (self.height, self.width)
        } else {
            (self.width, self.height)
        }
    }

    /// The resolution of the upright picture.
    #[must_use]
    pub fn upright_resolution(&self) -> Option<Resolution> {
        let resolution = self.resolution?;
        Some(if self.direction.swaps_sides() {
            Resolution {
                x: resolution.y,
                y: resolution.x,
            }
        } else {
            resolution
        })
    }
}

/// How the colors are stored. Transparency is not counted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Channels {
    Gray,
    Rgb,
    /// The result has RGB from a simple formula. A color profile of the file is one for CMYK, and
    /// does not fit the result.
    Cmyk,
    /// Another form, such as Lab. The crate cannot show it.
    Other,
}

/// Pixels per inch.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Resolution {
    pub x: f32,
    pub y: f32,
}

impl Resolution {
    pub(crate) const PER_METER: f32 = 0.0254;
    pub(crate) const PER_CENTIMETER: f32 = 2.54;

    /// Files with a resolution of zero or without a sense are common.
    pub(crate) fn new(x: f32, y: f32, scale: f32) -> Option<Self> {
        let (x, y) = (x * scale, y * scale);
        let is_real = |value: f32| value.is_finite() && value > 0.0;
        (is_real(x) && is_real(y)).then_some(Self { x, y })
    }

    /// `unit` is the number of TIFF and EXIF: 2 for an inch, 3 for a centimeter.
    pub(crate) fn with_unit(x: f32, y: f32, unit: u16) -> Option<Self> {
        match unit {
            2 => Self::new(x, y, 1.0),
            3 => Self::new(x, y, Self::PER_CENTIMETER),
            _ => None,
        }
    }
}

/// What a color value of the file means. The crate gives the values as they are and converts
/// nothing.
#[derive(Clone, PartialEq)]
#[non_exhaustive]
pub enum Profile {
    /// An ICC profile.
    Icc(Vec<u8>),
    /// The file says that it is sRGB.
    Srgb,
    /// The values grow with the light, and have the primaries of sRGB. OpenEXR and Radiance files
    /// are like this. The picture looks too dark when a program shows them as sRGB.
    LinearSrgb,
    /// The numbers of ITU-T H.273 for the primaries and the curve, as PNG files can have them.
    Coded { primaries: u8, transfer: u8 },
}

impl fmt::Debug for Profile {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Icc(bytes) => write!(formatter, "Icc({} bytes)", bytes.len()),
            Self::Srgb => formatter.write_str("Srgb"),
            Self::LinearSrgb => formatter.write_str("LinearSrgb"),
            Self::Coded {
                primaries,
                transfer,
            } => write!(formatter, "Coded({primaries}, {transfer})"),
        }
    }
}

/// What has to be done with the stored pixels so that the picture is upright. EXIF calls it
/// orientation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Direction {
    /// Nothing. The number in EXIF is 1.
    #[default]
    Upright,
    /// Swap left and right: 2.
    Mirror,
    /// Turn by half: 3.
    Turn180,
    /// Swap top and bottom: 4.
    Flip,
    /// Turn clockwise by a quarter, then swap left and right: 5.
    Turn90Mirror,
    /// Turn clockwise by a quarter: 6.
    Turn90,
    /// Turn clockwise by three quarters, then swap left and right: 7.
    Turn270Mirror,
    /// Turn clockwise by three quarters: 8.
    Turn270,
}

impl Direction {
    const ALL: [Self; 8] = [
        Self::Upright,
        Self::Mirror,
        Self::Turn180,
        Self::Flip,
        Self::Turn90Mirror,
        Self::Turn90,
        Self::Turn270Mirror,
        Self::Turn270,
    ];

    /// The direction for a number from 1 to 8 as EXIF and TIFF have it.
    #[must_use]
    pub fn from_exif(number: u16) -> Option<Self> {
        let index = usize::from(number).checked_sub(1)?;
        Self::ALL.get(index).copied()
    }

    /// The number in EXIF.
    #[must_use]
    pub fn exif(self) -> u16 {
        self as u16 + 1
    }

    /// Whether the width of the stored pixels is the height of the upright picture.
    #[must_use]
    pub fn swaps_sides(self) -> bool {
        self.exif() >= 5
    }

    pub(crate) fn from_chunk(exif: Option<&[u8]>) -> Self {
        exif.and_then(Orientation::from_exif_chunk)
            .map_or(Self::Upright, Self::from_image)
    }

    pub(crate) fn from_image(orientation: Orientation) -> Self {
        Self::from_exif(u16::from(orientation.to_exif())).unwrap_or_default()
    }
}
