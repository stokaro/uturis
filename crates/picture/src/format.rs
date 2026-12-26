use std::ffi::OsStr;

use image::ImageFormat;
use uturis_base::Error;

/// The formats that this crate reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Format {
    Bmp,
    Dds,
    /// OpenEXR
    Exr,
    Farbfeld,
    Gif,
    /// Radiance
    Hdr,
    Ico,
    Jpeg,
    Png,
    /// PBM, PGM, PPM and PAM
    Pnm,
    Qoi,
    Tga,
    Tiff,
    WebP,
}

impl Format {
    /// How many bytes from the start of a file are enough for [`Format::detect`].
    pub const HEAD: usize = 32;

    /// Finds the format from the first bytes of a file.
    ///
    /// TGA files have no signature, so they need a hint. A hint of another format changes nothing.
    #[must_use]
    pub fn detect(head: &[u8], hint: Option<Self>) -> Option<Self> {
        match image::guess_format(head) {
            Ok(format) => Self::from_image(format),
            // BigTIFF
            Err(_) if head.starts_with(b"II+\0") || head.starts_with(b"MM\0+") => Some(Self::Tiff),
            Err(_) => hint.filter(|hint| *hint == Self::Tga),
        }
    }

    /// The format that files with this extension usually have, for a hint. It is `tga` and not
    /// `.tga`, in small or large letters.
    #[must_use]
    pub fn from_extension(extension: impl AsRef<OsStr>) -> Option<Self> {
        ImageFormat::from_extension(extension).and_then(Self::from_image)
    }

    /// Whether a large picture of this format can become a small one without the whole picture in
    /// memory.
    #[must_use]
    pub fn is_read_in_parts(self) -> bool {
        matches!(self, Self::Jpeg | Self::Png | Self::Tiff)
    }

    /// Why there is no format for this head.
    pub(crate) fn missing(head: &[u8]) -> Error {
        match image::guess_format(head) {
            Ok(ImageFormat::Avif) => Error::not_supported("AVIF"),
            _ => Error::UnknownFormat,
        }
    }

    fn from_image(format: ImageFormat) -> Option<Self> {
        Some(match format {
            ImageFormat::Bmp => Self::Bmp,
            ImageFormat::Dds => Self::Dds,
            ImageFormat::OpenExr => Self::Exr,
            ImageFormat::Farbfeld => Self::Farbfeld,
            ImageFormat::Gif => Self::Gif,
            ImageFormat::Hdr => Self::Hdr,
            ImageFormat::Ico => Self::Ico,
            ImageFormat::Jpeg => Self::Jpeg,
            ImageFormat::Png => Self::Png,
            ImageFormat::Pnm => Self::Pnm,
            ImageFormat::Qoi => Self::Qoi,
            ImageFormat::Tga => Self::Tga,
            ImageFormat::Tiff => Self::Tiff,
            ImageFormat::WebP => Self::WebP,
            _ => return None,
        })
    }

    pub(crate) fn to_image(self) -> ImageFormat {
        match self {
            Self::Bmp => ImageFormat::Bmp,
            Self::Dds => ImageFormat::Dds,
            Self::Exr => ImageFormat::OpenExr,
            Self::Farbfeld => ImageFormat::Farbfeld,
            Self::Gif => ImageFormat::Gif,
            Self::Hdr => ImageFormat::Hdr,
            Self::Ico => ImageFormat::Ico,
            Self::Jpeg => ImageFormat::Jpeg,
            Self::Png => ImageFormat::Png,
            Self::Pnm => ImageFormat::Pnm,
            Self::Qoi => ImageFormat::Qoi,
            Self::Tga => ImageFormat::Tga,
            Self::Tiff => ImageFormat::Tiff,
            Self::WebP => ImageFormat::WebP,
        }
    }
}
