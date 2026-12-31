//! Reads an office file or a mail and draws it as a PDF.
//!
//! A file goes in. Its text, its properties, a PDF and a list of what is missing
//! in them come out. This crate knows no database, no settings and no server.
//! It checks input size and cancellation. The caller runs layout in a
//! process with hard time and memory limits. It starts no program and opens no connection.

mod damage;
mod libraries;
pub mod package;

use std::cell::RefCell;
use uturis_base::{LimitKind, Limits, Stop};

use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};

pub use self::damage::Damage;

/// A type of office file that this crate reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Docx,
    Doc,
    Odt,
    Rtf,
    Xlsx,
    Xls,
    Ods,
    /// Also a slide show, `.ppsx`.
    Pptx,
    Ppt,
    Odp,
    Odg,
}

/// What the parts of a file say about its type.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Recognized {
    /// The media type of an office file. This crate cannot read each of them.
    Type(String),
    /// Everything is encrypted, also the type.
    NeedsPassword,
}

/// What came out of a file.
#[derive(Debug)]
pub struct Converted {
    /// In reading order, the parts without a place on the pages too.
    pub text: String,
    /// The part of the text that a person must find on the pages.
    pub shown: String,
    /// All words that the file has, in any order. Depaper reads them without the
    /// libraries, so it can tell what they lose. The formats before 2007 and the
    /// tables have none.
    pub source: Option<String>,
    /// The pages. A PDF has pages of one size, so a drawing with other ones has
    /// more of these.
    pub pdfs: Vec<Vec<u8>>,
    pub missing: Vec<Missing>,
}

/// Something that the file has, and that the text or the pages do not have.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum Missing {
    /// No font has these letters. The pages have an empty box in their place.
    Letters(Names),
    /// Pictures that are not on the pages.
    Pictures(Names),
    /// Pages of a file with pictures, by their numbers. The file is cut or damaged, so a
    /// part of the picture is missing there, or it can be wrong.
    PartsOfPictures(Names),
    /// The list of the pictures in a file is damaged, so there can be more of them.
    LastPictures,
    /// Slides that the file only names.
    Slides {
        count: u64,
    },
    /// Somebody deleted it while the program recorded the changes.
    DeletedText,
    /// The text has them, and the pages do not.
    CommentsOnlyInText,
    NotesOnlyInText,
    HiddenSlidesOnlyInText,
    HiddenSheetsOnlyInText,
    /// The comments of a file that Word 97 to 2003 wrote.
    Comments,
    /// Text boxes inside each other after the fourth one.
    DeepTextBoxes,
    /// Tables inside each other after the ninth one. The text has them.
    DeepTables,
    /// Nothing is missing here: a form over a photo was too wild to say what it hides, so
    /// a part that somebody covered can still be in the PDF file.
    CoveredParts,
    /// Files of another format that a Word file takes into its text. Their text
    /// or their pictures are not complete.
    InsertedFiles {
        count: u64,
    },
    /// Formulas that have no result in the file, so their cells are empty.
    Formulas {
        count: u64,
    },
    /// Formulas whose results the file calls old.
    OldResults {
        count: u64,
    },
    /// All formulas of the file have the result 0 or an empty text. Programs that
    /// do not calculate write that, and it can be right too.
    EmptyResults {
        count: u64,
    },
    /// Sheets that are no tables, for example one with only a chart.
    OtherSheets {
        count: u64,
    },
    /// Cells of a damaged table.
    Cells {
        count: u64,
    },
    /// The chart reader stopped at its limit for cells.
    ChartCellLimit,
    /// Buttons, fields and embedded objects of a table.
    Controls,
    /// Pictures in the headers and footers of a table.
    HeaderPictures,
    /// Charts whose names are only in the text.
    Charts {
        count: u64,
    },
    /// Lines, arrows and other drawn things without a picture.
    Shapes {
        count: u64,
    },
    /// Entries of lists whose number is missing or can be wrong.
    ListNumbers {
        count: u64,
    },
    /// Colors and other looks that depend on the values of the cells.
    Rules,
    /// Programs in the file. Depaper never runs them.
    Macros,
    /// The pages end after this number.
    LastPagesOnlyInText {
        most: u64,
    },
    /// Words that neither the text nor a page has.
    Words(Names),
    WordsOnlyInText(Names),
    WordsOnlyOnPages(Names),
    /// Objects without a page representation, including embedded documents
    /// and diagrams without a preview, 3D scenes, form fields and videos.
    Objects {
        count: u64,
    },
    /// Formulas on a page of an OpenDocument file. They have no fractions and no
    /// roots there, and are one line of text.
    Equations {
        count: u64,
    },
    /// Fields and calculated cells that the program behind the file never filled.
    Fields {
        count: u64,
    },
    /// The libraries read a damaged part up to the damage, or not at all.
    DamagedParts {
        count: u64,
    },
    /// Pictures that a mail program would load from a server.
    PicturesOnServers {
        count: u64,
    },
    /// Parts of a mail that are too deep inside each other, or too many.
    ClosedParts {
        count: u64,
    },
    /// Character sets of a mail that Depaper cannot read, or not all of it.
    Charsets(Names),
    /// A PDF file ends too early, so its last pages or their contents can be missing.
    EndOfPdf,
    /// Something in the middle of a PDF file is missing.
    PartsOfPdf,
    /// A PDF file names more pages than anybody can read.
    PagesOfPdf {
        said: u64,
        found: u64,
    },
    /// Nobody could look whether words are lost.
    NotCompared,
    /// Something that only a sentence of a library describes. The sentence can
    /// have words of the document, and only its developers understand it.
    Other,
}

/// How many there are, and the first of them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Names {
    pub count: u64,
    pub names: Vec<String>,
}

impl Missing {
    /// Whether the document lacks something. The parts that only the text has are
    /// there, and nobody expects them on a page.
    #[must_use]
    pub fn is_loss(&self) -> bool {
        !matches!(
            self,
            Self::CommentsOnlyInText
                | Self::NotesOnlyInText
                | Self::HiddenSlidesOnlyInText
                | Self::HiddenSheetsOnlyInText
                | Self::Macros
                | Self::PicturesOnServers { .. }
        )
    }
}

/// A value that the file has about itself, for example `dcterms:created`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Property {
    pub key: String,
    pub value: String,
}

/// Which pages a mail gets, and in which order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MailLayout {
    /// The header with the plain text, then the HTML of the mail.
    #[default]
    HeaderFirst,
    HtmlFirst,
    OnlyHtml,
    /// A mail without HTML has these pages in each layout.
    OnlyHeader,
}

/// What came out of a mail.
#[derive(Debug)]
pub struct Mail {
    pub text: String,
    /// The part of the text that a person must find on the pages.
    pub shown: String,
    /// The time in the header: a point in time, or a local time if the header
    /// names no zone.
    pub created: Option<String>,
    /// PDF files whose pages follow each other.
    pub pages: Vec<Vec<u8>>,
    pub missing: Vec<Missing>,
}

/// What a mail says about itself. A text is empty if the mail does not have it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Envelope {
    pub subject: String,
    /// Without the angle brackets.
    pub message_id: String,
    pub sender_name: String,
    pub sender_address: String,
    /// The time in the header, in microseconds since 1970.
    pub sent_at: Option<i64>,
    pub files: Vec<MailFile>,
    /// The mail has more or longer lines than Depaper reads, so some files can be
    /// missing here.
    pub is_cut: bool,
    /// Nothing in the mail shows that it is here as a whole. The line that ends the last
    /// of several parts is missing, or the mail has no parts, and then no such line.
    pub lacks_end: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailFile {
    /// As the sender wrote it, so it can have a path.
    pub name: String,
    /// The sender wanted it beside the text. Otherwise it can be a part of the text,
    /// for example a picture.
    pub is_attached: bool,
}

/// A line of the header, and also what Depaper says about the mail itself. These
/// have an empty prefix.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeaderLine {
    pub prefix: String,
    pub key: String,
    pub value: String,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Package(package::Failure),
    #[error(transparent)]
    Limit(#[from] uturis_base::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("the file is protected with a password")]
    Password,
    /// The formats of these programs are different ones.
    #[error("the file is from a version of Office before 97")]
    TooOld,
    #[error("the mail has no sender")]
    NoSender,
    #[error("{0}")]
    Unreadable(Damage),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Reads a file and draws it.
///
/// # Errors
///
/// The file is damaged, is no file of this kind, is too old, or needs a
/// password.
pub fn convert(file: Input<'_>, kind: Kind) -> Result<Converted> {
    convert_input(file, kind)
}

/// Reads a file and draws it. The converter owns the buffer and can free it
/// before drawing the pages of a presentation or a spreadsheet.
///
/// # Errors
///
/// The same errors as [`convert`].
pub fn convert_owned(file: Input<'_, Vec<u8>>, kind: Kind) -> Result<Converted> {
    convert_input(file, kind)
}

fn convert_input(file: Input<'_, impl AsRef<[u8]>>, kind: Kind) -> Result<Converted> {
    if let Some(package) = file.package {
        package.check_xml(file.stop).map_err(Error::Package)?;
    }
    Input {
        recover_parts: true,
        ..file
    }
    .run(|input| libraries::convert(input, kind))
}

/// Reads a mail and draws it. Times are shown in `zone`.
///
/// # Errors
///
/// The file is no mail, or the mail has no sender.
pub fn convert_mail(file: crate::Input<'_>, layout: MailLayout, zone: &TimeZone) -> Result<Mail> {
    file.run(|input| libraries::convert_mail(input, layout, zone))
}

/// What a mail says about itself, and its files. Each file goes to `take` with its
/// number in the list, so that not all of them are in memory. `zone` is for a time
/// without one.
///
/// # Errors
///
/// The file is no mail, or `take` had a problem.
pub fn take_mail_apart(
    file: crate::Input<'_>,
    zone: &TimeZone,
    take: impl FnMut(usize, &[u8]) -> std::io::Result<()>,
) -> Result<Envelope> {
    file.run(|input| libraries::take_mail_apart(input, zone, take))
}

/// The same for the lines of a header without their mail. If nobody can read them,
/// everything is empty.
#[must_use]
pub fn read_mail_header(lines: &[u8], zone: &TimeZone) -> Envelope {
    libraries::read_mail_header(lines, zone)
}

/// The lines in the header of a mail, its attachments and its time. `zone` is for
/// a time without one. A file that nobody can read has an empty list.
pub fn mail_properties(file: crate::Input<'_>, zone: &TimeZone) -> Result<Vec<HeaderLine>> {
    file.run(|input| Ok(libraries::mail_properties(input, zone)))
}

/// What a file says about itself: the title, the times, the numbers of pages and
/// words, and others. A file that nobody can read has an empty list.
pub fn properties(file: crate::Input<'_>) -> Result<Vec<Property>> {
    file.run(|input| Ok(libraries::properties(input)))
}

/// Looks into a file for which `file` has no clear answer. The result is
/// nothing if it is no office file.
pub fn recognize(file: crate::Input<'_>) -> Result<Option<Recognized>> {
    file.run(|input| Ok(libraries::recognize(input)))
}

impl Kind {
    /// The kind of files with this media type.
    #[must_use]
    pub fn of(media_type: &str) -> Option<Self> {
        Some(match media_type {
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => Self::Docx,
            "application/msword" => Self::Doc,
            "application/vnd.oasis.opendocument.text" => Self::Odt,
            "text/rtf" => Self::Rtf,
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => Self::Xlsx,
            "application/vnd.ms-excel" => Self::Xls,
            "application/vnd.oasis.opendocument.spreadsheet" => Self::Ods,
            "application/vnd.openxmlformats-officedocument.presentationml.presentation"
            | "application/vnd.openxmlformats-officedocument.presentationml.slideshow" => {
                Self::Pptx
            }
            "application/vnd.ms-powerpoint" => Self::Ppt,
            "application/vnd.oasis.opendocument.presentation" => Self::Odp,
            "application/vnd.oasis.opendocument.graphics" => Self::Odg,
            _ => return None,
        })
    }
}

/// The document can be borrowed or owned. Its package directory is borrowed.
/// The application sets hard process limits around third-party layout calls.
#[derive(Clone, Copy)]
pub struct Input<'a, B = &'a [u8]> {
    bytes: B,
    package: Option<&'a package::Package<'a>>,
    pages: usize,
    stop: &'a Stop,
    failure: Option<&'a RefCell<Option<package::Failure>>>,
    recover_parts: bool,
}
/// Keep the package, limits and stop handle after releasing the input bytes.
type Drawing<'a> = Input<'a, ()>;

impl<'a> Input<'a> {
    /// Reject oversized inputs before parsing. The default renders all pages.
    pub fn new(bytes: &'a [u8], limits: &Limits, stop: &'a Stop) -> Result<Self> {
        Self::checked(bytes, limits, stop)
    }
}

impl<'a> Input<'a, Vec<u8>> {
    /// Give the converter the buffer so it can free it before drawing slides and sheets.
    pub fn from_vec(bytes: Vec<u8>, limits: &Limits, stop: &'a Stop) -> Result<Self> {
        Self::checked(bytes, limits, stop)
    }
}

impl<'a, B: AsRef<[u8]>> Input<'a, B> {
    fn checked(bytes: B, limits: &Limits, stop: &'a Stop) -> Result<Self> {
        stop.check()?;
        let size = bytes.as_ref().len() as u64;
        if size > limits.input_bytes {
            return Err(uturis_base::Error::Limit {
                kind: LimitKind::InputBytes,
                most: limits.input_bytes,
                needed: Some(size),
            }
            .into());
        }
        Ok(Self {
            bytes,
            package: None,
            failure: None,
            recover_parts: false,
            pages: usize::MAX,
            stop,
        })
    }
    /// Inspect the file without giving up its buffer.
    #[must_use]
    pub fn as_borrowed(&self) -> Input<'_> {
        self.with_bytes(self.bytes.as_ref())
    }

    fn drawing(&self) -> Drawing<'a> {
        self.with_bytes(())
    }

    fn with_bytes<C>(&self, bytes: C) -> Input<'a, C> {
        Input {
            bytes,
            package: self.package,
            pages: self.pages,
            stop: self.stop,
            failure: self.failure,
            recover_parts: self.recover_parts,
        }
    }

    #[must_use]
    pub fn with_parts(mut self, package: &'a package::Package<'a>) -> Self {
        self.package = Some(package);
        self
    }
    /// Limit PDF drawing. Layout and text extraction still see the full document.
    #[must_use]
    pub fn first_pages(mut self, pages: std::num::NonZeroUsize) -> Self {
        self.pages = pages.get();
        self
    }
}

impl<B> Input<'_, B> {
    // Some upstream readers can only return None for an unreadable part.
    // Keep the first cause for this operation, without poisoning later reads.
    fn run<T>(self, work: impl FnOnce(Input<'_, B>) -> Result<T>) -> Result<T> {
        self.stop.check()?;
        let failure = RefCell::new(None);
        let result = work(Input {
            failure: Some(&failure),
            ..self
        });
        self.stop.check()?;
        if let Some(reason) = failure.into_inner() {
            return Err(Error::Package(reason));
        }
        result
    }
    fn cut(self) -> Missing {
        Missing::LastPagesOnlyInText {
            most: self.pages as u64,
        }
    }
}

/// Read an already open file. The caller supplies any package directory separately.
pub fn read_file(file: &mut std::fs::File, limits: &Limits, stop: &Stop) -> Result<Vec<u8>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    let mut source = uturis_base::Source::new(file, stop);
    let read = source
        .restart()
        .take(limits.input_bytes.saturating_add(1))
        .read_to_end(&mut bytes);
    source.settle_io(read)?;
    Input::new(&bytes, limits, stop)?;
    Ok(bytes)
}
