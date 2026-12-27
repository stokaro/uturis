use std::ffi::OsStr;

use image::ImageFormat;

use crate::svg;

/// The formats that this crate knows. It does not read all of them, see [`Format::is_supported`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Format {
    /// It is known, and not read.
    Avif,
    Bmp,
    Dds,
    /// OpenEXR
    Exr,
    Farbfeld,
    Gif,
    /// Radiance
    Hdr,
    /// HEIC still pictures need the `heic` feature.
    Heic,
    Ico,
    Jpeg,
    Png,
    /// PBM, PGM, PPM and PAM
    Pnm,
    Qoi,
    /// It says what to draw, and has no pixels. [`Drawing`](crate::Drawing) reads it, and not
    /// [`PictureFile`](crate::PictureFile).
    Svg,
    Tga,
    Tiff,
    WebP,
}

impl Format {
    /// How many bytes from the start of a file are enough for [`Format::detect`]. An SVG can begin
    /// with a long comment.
    pub const HEAD: usize = 4096;

    /// Finds the format from the first bytes of a file.
    ///
    /// TGA files have no signature, so they need a hint. A hint of another format changes nothing.
    #[must_use]
    pub fn detect(head: &[u8], hint: Option<Self>) -> Option<Self> {
        match image::guess_format(head) {
            Ok(format) => Self::from_image(format),
            // BigTIFF
            Err(_) if head.starts_with(b"II+\0") || head.starts_with(b"MM\0+") => Some(Self::Tiff),
            Err(_) if svg::is_svg(head) => Some(Self::Svg),
            Err(_) => heif(head).or(hint.filter(|hint| *hint == Self::Tga)),
        }
    }

    /// Whether [`PictureFile`] reads the format. If it does not, [`PictureFile::open`] gives
    /// [`Error::NotSupported`].
    ///
    /// [`Error::NotSupported`]: uturis_base::Error::NotSupported
    /// [`PictureFile`]: crate::PictureFile
    /// [`PictureFile::open`]: crate::PictureFile::open
    #[must_use]
    pub fn is_supported(self) -> bool {
        self.to_image().is_some() || (cfg!(feature = "heic") && self == Self::Heic)
    }

    /// The format that files with this extension usually have, for a hint. It is `tga` and not
    /// `.tga`, in small or large letters.
    #[must_use]
    pub fn from_extension(extension: impl AsRef<OsStr>) -> Option<Self> {
        let extension = extension.as_ref();
        if ["heic", "heif"]
            .iter()
            .any(|own| extension.eq_ignore_ascii_case(own))
        {
            return Some(Self::Heic);
        }
        if extension.eq_ignore_ascii_case("svg") {
            return Some(Self::Svg);
        }
        ImageFormat::from_extension(extension).and_then(Self::from_image)
    }

    /// Whether a large picture of this format can become a small one without the whole picture in
    /// memory.
    #[must_use]
    pub fn is_read_in_parts(self) -> bool {
        matches!(self, Self::Jpeg | Self::Png | Self::Tiff)
    }

    fn from_image(format: ImageFormat) -> Option<Self> {
        Some(match format {
            ImageFormat::Avif => Self::Avif,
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

    /// `None` for a format that this build does not read.
    pub(crate) fn to_image(self) -> Option<ImageFormat> {
        Some(match self {
            Self::Avif | Self::Heic | Self::Svg => return None,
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
        })
    }
}

/// HEIC and AVIF begin with a list of names for what is inside. Videos have such a list too.
fn heif(head: &[u8]) -> Option<Format> {
    let (length, rest) = head.split_first_chunk::<4>()?;
    let length = u32::from_be_bytes(*length) as usize;
    let names = rest.strip_prefix(b"ftyp")?;
    let names = &names[..names.len().min(length.saturating_sub(8))];
    let names = names.as_chunks::<4>().0;
    let has = |own: &[&[u8; 4]]| names.iter().any(|name| own.contains(&name));
    if has(&[b"avif", b"avis"]) {
        Some(Format::Avif)
    } else if has(&[
        b"heic", b"heix", b"heim", b"heis", b"hevc", b"hevx", b"hevm", b"hevs", b"mif1", b"msf1",
    ]) {
        Some(Format::Heic)
    } else {
        None
    }
}
