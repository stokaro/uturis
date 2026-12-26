use std::fmt;
use std::io::{Cursor, Read, Seek};

use uturis_base::{Error, Gap, LimitKind, Limits, NotShown, Result, Source, Stop};

use crate::overlay::Overlay;
use crate::pixels::{self, Decoded, Note};
use crate::{Format, Info, end, jpeg, png, tiff, whole};

/// A picture file that is open.
///
/// ```no_run
/// use uturis_base::{Limits, Stop};
/// use uturis_picture::{PictureFile, Request};
///
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let stop = Stop::new();
/// let input = std::fs::File::open("photo.jpg")?;
/// let mut file = PictureFile::open(input, None, &Limits::default(), &stop)?;
/// let info = file.info(0, &stop)?;
/// println!("{:?} with {} × {} pixels", info.format, info.width, info.height);
/// let picture = file.decode(&Request::within(2048), &stop)?;
/// let rgba = picture.pixels.into_rgba();
/// assert_eq!(rgba.len(), picture.width as usize * picture.height as usize * 4);
/// # Ok(())
/// # }
/// ```
pub struct PictureFile<R> {
    input: R,
    limits: Limits,
    format: Format,
    frames: u32,
    gap: Option<Gap>,
    list: List,
}

/// How to reach a frame.
enum List {
    One,
    Animation,
    /// An animation that has a picture of its own before the first frame.
    AfterStill,
    /// The pages of a TIFF. `needs_link` is that of [`tiff::Pages`].
    Pages {
        places: Vec<u64>,
        needs_link: bool,
    },
}

/// Which picture of a file is wanted, and how large.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Request {
    /// The first frame is 0.
    pub frame: u32,
    pub size: Size,
    /// Show the rest of a picture that is cut or damaged. [`Picture::not_shown`] says that
    /// something is missing. Without it, such a picture is an error.
    pub may_have_gaps: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Size {
    Full,
    /// The longest side has at most this many pixels. A smaller picture keeps its size.
    ///
    /// A JPEG with a great need for memory can become smaller than this, but never less than an
    /// eighth of its size.
    Within(u32),
}

/// An upright picture.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub pixels: Pixels,
    /// What the file has, and the pixels do not show.
    pub not_shown: Vec<NotShown>,
}

/// The pixels of a picture, as the file gives them: gray stays gray, so a scan needs a quarter of
/// the memory.
///
/// Each number has 8 bits. The rows come from the top, without space between them. The colors are
/// the values of the file, see [`Info::profile`].
#[derive(Clone, PartialEq, Eq)]
pub enum Pixels {
    /// One byte for each pixel. Black and white is 0 and 255.
    Gray(Vec<u8>),
    /// Red, green and blue.
    Rgb(Vec<u8>),
    /// Red, green, blue and alpha. The colors are not multiplied with alpha. Gray with alpha has
    /// this form too.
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

impl Size {
    pub(crate) fn side(self) -> u32 {
        match self {
            Self::Full => u32::MAX,
            Self::Within(side) => side.max(1),
        }
    }
}

impl Request {
    /// The first frame in its full size.
    #[must_use]
    pub fn full() -> Self {
        Self {
            frame: 0,
            size: Size::Full,
            may_have_gaps: false,
        }
    }

    /// The first frame with at most `side` pixels on its longest side.
    #[must_use]
    pub fn within(side: u32) -> Self {
        Self {
            size: Size::Within(side),
            ..Self::full()
        }
    }

    /// Another frame. The first one is 0.
    #[must_use]
    pub fn of_frame(self, frame: u32) -> Self {
        Self { frame, ..self }
    }

    /// Sets [`Request::may_have_gaps`].
    #[must_use]
    pub fn with_gaps(self) -> Self {
        Self {
            may_have_gaps: true,
            ..self
        }
    }
}

impl<'a> PictureFile<Cursor<&'a [u8]>> {
    /// [`PictureFile::open`] for a file in memory.
    ///
    /// # Errors
    ///
    /// Those of [`PictureFile::open`].
    pub fn from_bytes(
        bytes: &'a [u8],
        hint: Option<Format>,
        limits: &Limits,
        stop: &Stop,
    ) -> Result<Self> {
        Self::open(Cursor::new(bytes), hint, limits, stop)
    }
}

impl<R: Read + Seek> PictureFile<R> {
    /// Finds the format and counts the frames. The file begins at the place 0 of the input.
    ///
    /// The content decides the format. The hint is for TGA files, see [`Format::detect`].
    ///
    /// # Errors
    ///
    /// [`Error::UnknownFormat`] if this is no picture. [`Error::NotSupported`] if it is one of a
    /// format that this build does not read, see [`Format::is_supported`]. A picture that is damaged can still be opened, and
    /// the error comes from [`PictureFile::info`] or [`PictureFile::decode`].
    pub fn open(mut input: R, hint: Option<Format>, limits: &Limits, stop: &Stop) -> Result<Self> {
        stop.check()?;
        let size = input.seek(std::io::SeekFrom::End(0)).map_err(Error::Read)?;
        if size > limits.input_bytes {
            let most = limits.input_bytes;
            return Err(pixels::limit(LimitKind::InputBytes, most, size));
        }
        let mut source = Source::new(&mut input, stop);
        let head = source.head(Format::HEAD)?;
        let format = Format::detect(&head, hint).ok_or(Error::UnknownFormat)?;
        if !format.is_supported() {
            return Err(Error::not_supported(format!("{format:?} pictures")));
        }
        let found = find_frames(&mut source, format, size, limits);
        let (frames, has_gap, list) = with_reason(found, &mut source, format, limits)?;
        let gap = if has_gap {
            Some(end::reason(&mut source, format, limits)?)
        } else {
            None
        };
        if frames > limits.frames {
            let most = limits.frames.into();
            return Err(pixels::limit(LimitKind::Frames, most, frames.into()));
        }
        drop(source);
        Ok(Self {
            input,
            limits: *limits,
            format,
            frames,
            gap,
            list,
        })
    }

    #[must_use]
    pub fn format(&self) -> Format {
        self.format
    }

    /// How many frames or pages the file has. It is at least 1.
    ///
    /// The list of a cut or damaged file can end early. Then this is the number of the frames that
    /// were found, and only [`PictureFile::frames_gap`] says that some are missing.
    #[must_use]
    pub fn frames(&self) -> u32 {
        self.frames
    }

    /// Why the list of frames ends early, if it does. The frames before that can be read.
    #[must_use]
    pub fn frames_gap(&self) -> Option<Gap> {
        self.gap
    }

    /// Reads the head of one frame, and no pixels.
    ///
    /// It can fail for a damaged file whose picture [`PictureFile::decode`] still shows with gaps,
    /// such as a JPEG with a wrong marker after its size. So an error here does not mean that there
    /// is nothing to see.
    ///
    /// # Errors
    ///
    /// [`Error::NoSuchPage`], or what is wrong with the head.
    pub fn info(&mut self, frame: u32, stop: &Stop) -> Result<Info> {
        let (format, frames, limits) = (self.format, self.frames, self.limits);
        let mut source = self.source(frame, stop)?;
        let info = match format {
            Format::Jpeg => jpeg::info(&mut source, frames, &limits),
            Format::Png => png::info(&mut source, frames, &limits),
            Format::Tiff => tiff::info(&mut source, frames, &limits),
            format => whole::info(&mut source, format, frames, &limits),
        };
        with_reason(info, &mut source, format, &limits)
    }

    /// Decodes one frame.
    ///
    /// # Errors
    ///
    /// All kinds of [`Error`] except [`Error::UnknownFormat`] and [`Error::PasswordNeeded`].
    pub fn decode(&mut self, request: &Request, stop: &Stop) -> Result<Picture> {
        let (format, limits) = (self.format, self.limits);
        let decoded = self.decode_frame(request, stop);
        // Only then the file is needed again. A source that failed is not read any more.
        let needs_reason = match &decoded {
            Ok(decoded) => decoded.notes.iter().any(Note::needs_reason),
            Err(error) => is_fault_of_the_file(error),
        };
        let mut reason = Gap::Damaged;
        if needs_reason {
            let mut source = self.source(request.frame, stop)?;
            reason = end::reason(&mut source, format, &limits)?;
        }
        let mut decoded = decoded.map_err(|error| explain(error, reason))?;
        if reason == Gap::Damaged && matches!(format, Format::Jpeg | Format::Png) {
            decoded.forget_counts();
        }
        pixels::finish(decoded, reason, request.size, stop)
    }

    fn decode_frame(&mut self, request: &Request, stop: &Stop) -> Result<Decoded> {
        let Request {
            frame,
            size,
            may_have_gaps,
        } = *request;
        let (format, limits) = (self.format, self.limits);
        // The first frame of an animation is the picture that other programs show.
        let later = match self.list {
            List::Animation if frame > 0 => Some(frame),
            List::AfterStill if frame > 0 => Some(frame - 1),
            _ => None,
        };
        let mut source = self.source(frame, stop)?;
        if format == Format::Jpeg {
            drop(source);
            return jpeg::decode(&mut self.input, size, &limits, may_have_gaps, stop);
        }
        if format == Format::Png
            && let Some(index) = later
        {
            drop(source);
            // The decoder needs a chunk after the last one of a frame. A cut file can have none.
            let file = Overlay::new(&mut self.input, Default::default(), end::PNG_END);
            return whole::frame(&mut Source::new(file, stop), format, index, size, &limits);
        }
        let source = &mut source;
        if let Some(index) = later {
            return whole::frame(source, format, index, size, &limits);
        }
        if format == Format::Tiff {
            return tiff::decode(source, size, &limits, may_have_gaps);
        }
        let decoded = whole::decode(source, format, size, &limits);
        let in_parts = match &decoded {
            Err(Error::Limit { .. }) => true,
            Err(Error::EndMissing | Error::Damaged { .. }) => may_have_gaps,
            _ => false,
        };
        if format == Format::Png && in_parts {
            return png::rows(source, size, &limits, may_have_gaps);
        }
        decoded
    }

    /// Gives the input back.
    pub fn into_inner(self) -> R {
        self.input
    }

    /// The file as the reader of this frame has to see it.
    fn source<'a>(&'a mut self, frame: u32, stop: &'a Stop) -> Result<Source<'a>> {
        stop.check()?;
        if frame >= self.frames {
            return Err(Error::NoSuchPage {
                index: frame,
                count: self.frames,
            });
        }
        let List::Pages { places, needs_link } = &self.list else {
            return Ok(Source::new(&mut self.input, stop));
        };
        let place = places[frame as usize];
        let pointer = tiff::pointer(&mut Source::new(&mut self.input, stop), place)?;
        let link = if *needs_link { tiff::NO_PAGE } else { &[] };
        let page = Overlay::new(&mut self.input, pointer, link);
        Ok(Source::new(page, stop))
    }
}

/// How many frames there are, whether the list ends early, and how to reach them.
fn find_frames(
    source: &mut Source<'_>,
    format: Format,
    size: u64,
    limits: &Limits,
) -> Result<(u32, bool, List)> {
    Ok(match format {
        Format::Gif => {
            let (frames, has_gap) = whole::gif_frames(source)?;
            (frames, has_gap, List::Animation)
        }
        Format::WebP => {
            let (frames, has_gap) = whole::webp_frames(source, size)?;
            (frames, has_gap, List::Animation)
        }
        Format::Png => match png::animation(source, limits) {
            Ok(Some(animation)) if animation.has_own_still => {
                let frames = animation.frames.saturating_add(1);
                (frames, animation.has_gap, List::AfterStill)
            }
            Ok(Some(animation)) => {
                let frames = animation.frames.max(1);
                (frames, animation.has_gap, List::Animation)
            }
            Ok(None) => (1, false, List::One),
            // The error comes again when the picture is asked for.
            Err(Error::Damaged { .. } | Error::EndMissing) => (1, false, List::One),
            Err(error) => return Err(error),
        },
        Format::Tiff => {
            let tiff::Pages {
                places,
                has_gap,
                needs_link,
            } = tiff::pages(source, size, limits)?;
            let frames = places.len() as u32;
            (frames, has_gap, List::Pages { places, needs_link })
        }
        _ => (1, false, List::One),
    })
}

/// Puts the reason that the file itself gives into an error of a decoder.
fn with_reason<T>(
    result: Result<T>,
    source: &mut Source<'_>,
    format: Format,
    limits: &Limits,
) -> Result<T> {
    match result {
        Err(error) if is_fault_of_the_file(&error) => {
            Err(explain(error, end::reason(source, format, limits)?))
        }
        result => result,
    }
}

fn is_fault_of_the_file(error: &Error) -> bool {
    matches!(error, Error::EndMissing | Error::Damaged { .. })
}

fn explain(error: Error, reason: Gap) -> Error {
    match (error, reason) {
        (_, Gap::EndMissing) => Error::EndMissing,
        (Error::EndMissing, Gap::Damaged) => {
            Error::damaged("it ends too early, or a number in it is wrong")
        }
        (error, Gap::Damaged) => error,
    }
}

impl<R> fmt::Debug for PictureFile<R> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PictureFile")
            .field("format", &self.format)
            .field("frames", &self.frames)
            .finish_non_exhaustive()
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
