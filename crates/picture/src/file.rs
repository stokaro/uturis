use std::fmt;
use std::io::{Cursor, Read, Seek};

use uturis_base::{Error, Gap, LimitKind, Limits, Picture, Result, Source, Stop};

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
    /// The places of the pages.
    Pages(Vec<u64>),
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
    /// Each pixel is the average of those at its place, and with alpha a color counts as much as its
    /// alpha.
    ///
    /// A JPEG with a great need for memory can become smaller than this, but never less than an
    /// eighth of its size.
    Within(u32),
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
        let (frames, has_gap, list) = with_reason(found, &mut source, format, None, limits)?;
        let gap = if has_gap {
            Some(end::reason(&mut source, format, None, limits)?)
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
    /// such as a JPEG with a second beginning after its size. So an error here does not mean that there
    /// is nothing to see.
    ///
    /// # Errors
    ///
    /// [`Error::NoSuchPage`], or what is wrong with the head.
    pub fn info(&mut self, frame: u32, stop: &Stop) -> Result<Info> {
        let (format, frames, limits) = (self.format, self.frames, self.limits);
        let page = self.page(frame)?;
        let mut source = self.source(stop)?;
        let info = match format {
            #[cfg(feature = "heic")]
            Format::Heic => crate::heic::info(&mut source, &limits),
            Format::Jpeg => jpeg::info(&mut source, frames, &limits),
            Format::Png => png::info(&mut source, frames, &limits),
            Format::Tiff => tiff::info(&mut source, page, frames, &limits),
            format => whole::info(&mut source, format, frames, &limits),
        };
        with_reason(info, &mut source, format, page, &limits)
    }

    /// Decodes one frame.
    ///
    /// # Errors
    ///
    /// All kinds of [`Error`] except [`Error::UnknownFormat`] and [`Error::PasswordNeeded`].
    pub fn decode(&mut self, request: &Request, stop: &Stop) -> Result<Picture> {
        let (format, limits) = (self.format, self.limits);
        let page = self.page(request.frame)?;
        let decoded = self.decode_frame(request, page, stop);
        // Only then the file is needed again. A source that failed is not read any more.
        let needs_reason = match &decoded {
            Ok(decoded) => decoded.notes.iter().any(Note::needs_reason),
            Err(error) => is_fault_of_the_file(error),
        };
        let mut reason = Gap::Damaged;
        if needs_reason {
            let mut source = self.source(stop)?;
            reason = end::reason(&mut source, format, page, &limits)?;
        }
        let mut decoded = decoded.map_err(|error| explain(error, reason))?;
        if reason == Gap::Damaged && matches!(format, Format::Jpeg | Format::Png) {
            decoded.forget_counts();
        }
        pixels::finish(decoded, reason, request.size, stop)
    }

    fn decode_frame(
        &mut self,
        request: &Request,
        page: Option<u64>,
        stop: &Stop,
    ) -> Result<Decoded> {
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
        let mut source = self.source(stop)?;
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
        #[cfg(feature = "heic")]
        if format == Format::Heic {
            return crate::heic::decode(source, size, &limits);
        }
        if let Some(index) = later {
            return whole::frame(source, format, index, size, &limits);
        }
        if format == Format::Tiff {
            return tiff::decode(source, page, size, &limits, may_have_gaps);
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

    /// The place of a page in a TIFF.
    fn page(&self, frame: u32) -> Result<Option<u64>> {
        if frame >= self.frames {
            return Err(Error::NoSuchPage {
                index: frame,
                count: self.frames,
            });
        }
        Ok(match &self.list {
            List::Pages(places) => places.get(frame as usize).copied(),
            _ => None,
        })
    }

    fn source<'a>(&'a mut self, stop: &'a Stop) -> Result<Source<'a>> {
        stop.check()?;
        Ok(Source::new(&mut self.input, stop))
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
            let tiff::Pages { places, has_gap } = tiff::pages(source, size, limits)?;
            (places.len() as u32, has_gap, List::Pages(places))
        }
        _ => (1, false, List::One),
    })
}

/// Puts the reason that the file itself gives into an error of a decoder.
fn with_reason<T>(
    result: Result<T>,
    source: &mut Source<'_>,
    format: Format,
    page: Option<u64>,
    limits: &Limits,
) -> Result<T> {
    match result {
        Err(error) if is_fault_of_the_file(&error) => {
            Err(explain(error, end::reason(source, format, page, limits)?))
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
