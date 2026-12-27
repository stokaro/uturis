use std::fmt;
use std::io::{Read, Seek, SeekFrom};
use std::sync::Arc;

use hayro::hayro_syntax::limits::{MAX_PAGES, MAX_STREAM};
use hayro::hayro_syntax::page::Page;
use hayro::hayro_syntax::{DecryptionError, LoadPdfError, Pdf, PdfData};
use hayro_font::FontResolverFn;
use uturis_base::{Error, Gap, LimitKind, Limits, NotShown, Picture, Result, Source, Stop};

use crate::{Fonts, Request, annotations, draw, fonts, work};

/// A PDF file that is open.
///
/// ```no_run
/// use std::time::Duration;
/// use uturis_base::{Limits, Stop};
/// use uturis_pdf::{Fonts, PdfFile, Request};
///
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let stop = Stop::new();
/// let opening = stop.clone().with_time_limit(uturis_pdf::OPEN_TIME);
/// let input = std::fs::File::open("report.pdf")?;
/// let mut file = PdfFile::open(input, &Limits::default(), &Fonts::installed(), &opening)?;
/// for page in 0..file.pages() {
///     let drawing = stop.clone().with_time_limit(uturis_pdf::DRAW_TIME);
///     let picture = file.draw(&Request::within(page, 1600), &drawing)?;
///     println!("{} × {} pixels", picture.width, picture.height);
/// }
/// # Ok(())
/// # }
/// ```
pub struct PdfFile {
    pdf: Pdf,
    limits: Limits,
    fonts: FontResolverFn,
    /// The bytes of the page contents that `pdf` keeps.
    contents: usize,
}

/// The size of an upright page in points. A point is 1/72 inch.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageSize {
    pub width: f32,
    pub height: f32,
}

impl PdfFile {
    /// Reads the whole file, and finds its pages. The file begins at the place 0 of the input.
    ///
    /// # Errors
    ///
    /// Those of [`PdfFile::from_bytes`], and [`Error::Read`].
    pub fn open(
        mut input: impl Read + Seek,
        limits: &Limits,
        fonts: &Fonts,
        stop: &Stop,
    ) -> Result<Self> {
        stop.check()?;
        let size = input.seek(SeekFrom::End(0)).map_err(Error::Read)?;
        check_size(size, limits)?;
        let mut source = Source::new(input, stop);
        let mut bytes = Vec::new();
        // The input can become longer while it is read.
        let most = limits.input_bytes.saturating_add(1);
        let read = source.restart().take(most).read_to_end(&mut bytes);
        source.settle_io(read)?;
        drop(source);
        Self::from_bytes(Arc::new(bytes), limits, fonts, stop)
    }

    /// Opens a file in memory, and finds its pages. The bytes stay there as long as the file is
    /// open, and the caller can share them.
    ///
    /// The usual time for the stop is [`OPEN_TIME`](crate::OPEN_TIME).
    ///
    /// # Errors
    ///
    /// - [`Error::UnknownFormat`]: this is no PDF. The crate looks for the objects of one before it
    ///   says so, also in a file without the mark at its start. [`is_pdf`] answers sooner.
    /// - [`Error::PasswordNeeded`]: the file is encrypted, and needs a password.
    /// - [`Error::NotSupported`]: the file is encrypted in a way that this build does not know. Without
    ///   the feature `encryption`, it knows none.
    /// - [`Error::NoSuchPage`] with a `count` of 0: the file has no pages.
    /// - [`Error::Limit`] with [`LimitKind::Frames`]: it has more pages than the caller allows, or more
    ///   than 10,000. The other kinds are in the [list of limits](crate#limits).
    /// - [`Error::EndMissing`] if no page can be found, and the file has no mark at its end.
    /// - [`Error::Damaged`], [`Error::OutOfTime`] and [`Error::Stopped`].
    pub fn from_bytes<T: AsRef<[u8]> + Send + Sync + 'static>(
        bytes: Arc<T>,
        limits: &Limits,
        fonts: &Fonts,
        stop: &Stop,
    ) -> Result<Self> {
        let data = PdfData::from(bytes);
        check_size(data.as_ref().len() as u64, limits)?;
        let pdf = load(data, stop)?;
        let most = u64::from(limits.frames).min(MAX_PAGES as u64);
        if pdf.pages().len() as u64 > most {
            return Err(Error::Limit {
                kind: LimitKind::Frames,
                most,
                needed: None,
            });
        }
        if pdf.pages().is_empty() {
            return Err(if pdf.is_repaired() || !pdf.pages().is_count_known() {
                unreadable(pdf.data(), "no page of the PDF can be found")
            } else {
                Error::NoSuchPage { index: 0, count: 0 }
            });
        }
        Ok(Self {
            pdf,
            limits: *limits,
            fonts: fonts::resolver(fonts),
            contents: 0,
        })
    }

    /// How many pages the file has. It is at least 1.
    #[must_use]
    pub fn pages(&self) -> u32 {
        self.pdf.pages().len() as u32
    }

    /// Why the number of pages is not sure, if it is not. Then pages can be missing, and the others
    /// can have a wrong number.
    ///
    /// A single page that cannot be read is no reason for this. It keeps its number, and
    /// [`PdfFile::page_size`] and [`PdfFile::draw`] give an error for it.
    ///
    /// - [`Gap::Damaged`]: the list of the pages is damaged. It has fewer pages than it says, or there
    ///   is none, and the crate searched the file for pages.
    /// - [`Gap::EndMissing`]: the same in a file without its end. The end can also have a newer list
    ///   of the pages.
    #[must_use]
    pub fn pages_gap(&self) -> Option<Gap> {
        let is_known = self.pdf.pages().is_count_known();
        if !has_end(self.pdf.data().as_ref()) && (!is_known || self.pdf.is_repaired()) {
            Some(Gap::EndMissing)
        } else {
            (!is_known).then_some(Gap::Damaged)
        }
    }

    /// The size of an upright page.
    ///
    /// # Errors
    ///
    /// - [`Error::NoSuchPage`]
    /// - [`Error::Damaged`]: the page cannot be read, or its size is not possible.
    /// - [`Error::EndMissing`]: the page cannot be read, and the file has no end.
    pub fn page_size(&self, index: u32) -> Result<PageSize> {
        draw::page_size(self.page(index)?)
    }

    fn page(&self, index: u32) -> Result<&Page<'_>> {
        let pages = self.pdf.pages();
        match pages.get(index as usize) {
            None => Err(Error::NoSuchPage {
                index,
                count: self.pages(),
            }),
            Some(page) if page.is_broken() => Err(self.lost("the page cannot be read")),
            Some(page) => Ok(page),
        }
    }

    /// Why something in the file is not there.
    fn lost(&self, what: &'static str) -> Error {
        cut_or_damaged(self.pdf.data(), what)
    }

    /// Draws the contents of a page on white. The result has the colors sRGB, as [`Pixels::Rgb`].
    ///
    /// The usual time for the stop is [`DRAW_TIME`](crate::DRAW_TIME). Without a time limit, a small
    /// file can keep the thread for a very long time.
    ///
    /// [`Pixels::Rgb`]: uturis_base::Pixels::Rgb
    ///
    /// # Errors
    ///
    /// - Those of [`PdfFile::page_size`]. The contents of the page can be lost too.
    /// - [`Error::Limit`] with a kind of the [list of limits](crate#limits).
    /// - [`Error::OutOfTime`] and [`Error::Stopped`].
    pub fn draw(&mut self, request: &Request, stop: &Stop) -> Result<Picture> {
        let page = self.page(request.page)?;
        let plan = draw::Plan::new(page, request, &self.limits)?;
        let (mut picture, contents) = work::run(stop, || {
            if draw::has_lost_contents(page) {
                return None;
            }
            let picture = draw::draw(page, &plan, &self.fonts);
            Some((picture, page.page_stream().map_or(0, <[u8]>::len)))
        })?
        .ok_or_else(|| self.lost("the contents of the page cannot be read"))?;

        // This has limits of its own, because what is not drawn anyway must not cost the page.
        let annotations = match work::run(stop, || annotations::missing(page, true)) {
            Err(Error::Limit { .. } | Error::Damaged { .. }) => {
                work::run(stop, || annotations::missing(page, false))?
            }
            result => result?,
        };
        if annotations > 0 {
            let count = annotations;
            picture.not_shown.push(NotShown::Annotations { count });
        }

        // A page keeps its contents as long as the document is open.
        self.contents = self.contents.saturating_add(contents);
        if self.contents > MAX_STREAM
            && let Ok(pdf) = load(self.pdf.data().clone(), stop)
        {
            self.pdf = pdf;
            self.contents = 0;
        }
        Ok(picture)
    }
}

fn check_size(size: u64, limits: &Limits) -> Result<()> {
    if size > limits.input_bytes {
        return Err(Error::Limit {
            kind: LimitKind::InputBytes,
            most: limits.input_bytes,
            needed: Some(size),
        });
    }
    Ok(())
}

fn load(data: PdfData, stop: &Stop) -> Result<Pdf> {
    let bytes = data.clone();
    work::run(stop, || Pdf::new(bytes))?.map_err(|error| match error {
        LoadPdfError::Decryption(DecryptionError::PasswordProtected) => Error::PasswordNeeded,
        LoadPdfError::Decryption(DecryptionError::UnsupportedAlgorithm) => {
            Error::not_supported("this encryption of a PDF")
        }
        LoadPdfError::Decryption(DecryptionError::InvalidEncryption) => {
            Error::damaged("the encryption of the PDF")
        }
        LoadPdfError::Invalid => unreadable(&data, "the PDF has no pages that can be read"),
    })
}

/// Why a file has no pages.
fn unreadable(data: &PdfData, what: &'static str) -> Error {
    if is_pdf(data.as_ref()) {
        cut_or_damaged(data, what)
    } else {
        Error::UnknownFormat
    }
}

/// A file that is cut has no mark at its end. One wrong byte in the mark does no harm to a good file,
/// so it is never the reason for this error.
fn cut_or_damaged(data: &PdfData, what: &'static str) -> Error {
    if has_end(data.as_ref()) {
        Error::damaged(what)
    } else {
        Error::EndMissing
    }
}

/// How far from the start or the end of a file its mark can be. Some programs write other bytes
/// around the PDF.
const NEAR: usize = 1024;

/// Whether this can be a PDF. The start of a file is enough.
///
/// ```
/// assert!(uturis_pdf::is_pdf(b"%PDF-1.7\n"));
/// assert!(!uturis_pdf::is_pdf(b"<p>A file with %PDF"));
/// ```
#[must_use]
pub fn is_pdf(start: &[u8]) -> bool {
    has(&start[..start.len().min(NEAR)], b"%PDF-")
}

fn has_end(bytes: &[u8]) -> bool {
    has(&bytes[bytes.len().saturating_sub(NEAR)..], b"%%EOF")
}

fn has(bytes: &[u8], mark: &[u8]) -> bool {
    bytes.windows(mark.len()).any(|part| part == mark)
}

impl fmt::Debug for PdfFile {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PdfFile")
            .field("pages", &self.pages())
            .finish_non_exhaustive()
    }
}
