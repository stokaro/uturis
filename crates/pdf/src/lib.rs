//! Draws the pages of PDF files.
//!
//! [`PdfFile`] opens a file, [`PdfFile::pages`] and [`PdfFile::page_size`] say what is in it, and
//! [`PdfFile::draw`] gives a page as pixels: upright, in RGB on white, in the size that the caller
//! wants. The file comes from memory or from anything that can be read. The crate changes no file,
//! uses no network and starts no program.
//!
//! It draws the contents of a page. Notes, stamps and form fields are not drawn, but the result says
//! that they are there. It gives no text, has no JavaScript and no window.
//!
//! The renderer is [hayro](https://github.com/LaurenzV/hayro), in changed copies that are a part of
//! this repository. The record [`docs/pdf-renderer.md`][record] has the changes, the reasons, and the
//! rules for fonts and large scans.
//!
//! # What a result does not show
//!
//! [`Picture::not_shown`] has a list of it:
//!
//! - [`NotShown::Images`]: pictures that could not be decoded or are too large. If the page is white
//!   and this is in the list, it is not an empty page.
//! - [`NotShown::Characters`]: characters of a font that is not in the file, see [Fonts](#fonts).
//! - [`NotShown::Fonts`]: fonts in the file that could not be read.
//! - [`NotShown::Annotations`]: notes, highlights, stamps, form fields with a value, and all others
//!   that a person would see in another program.
//!
//! A page that cannot be read keeps its number. [`PdfFile::page_size`] and [`PdfFile::draw`] give an
//! error for it, and the other pages can be drawn. [`PdfFile::pages_gap`] speaks if the number of the
//! pages itself is not sure.
//!
//! Other damage can stay hidden: the renderer goes on after an operator that it does not
//! understand, a decoder can give a part of a picture without an error, and a page whose contents
//! are in several streams is drawn with those that can be read.
//!
//! # Limits
//!
//! The caller sets [`Limits`]:
//!
//! - [`Limits::input_bytes`] counts for the file, which is in memory as long as it is open.
//! - [`Limits::frames`] counts for the pages. More than 10,000 are never allowed.
//! - [`Limits::longest_side`] and [`Limits::pixels`] count for a result. A side never has more than
//!   65,535 pixels. [`Limits::decoder_bytes`] is compared with 4 bytes for each pixel.
//!
//! The renderer has limits of its own, because a few bytes can ask for thousands of layers. They are
//! constants, and give an [`Error::Limit`] with these kinds:
//!
//! | Limit | Number | Kind |
//! | --- | --- | --- |
//! | One stream, and the contents of a page | 64 MiB | [`LimitKind::WorkBytes`] |
//! | One operator with its text | 1.5 MiB | [`LimitKind::WorkBytes`] |
//! | Lists of objects that are kept as long as the file is open | 512 MiB | [`LimitKind::WorkBytes`] |
//! | Fonts, functions and meshes of a page | 512 MiB | [`LimitKind::WorkBytes`] |
//! | One function or mesh | 64 KiB to 256 MiB | [`LimitKind::WorkBytes`] |
//! | Outlines of a page, estimated | 480 MB | [`LimitKind::WorkBytes`] |
//! | Pictures, masks and cells of patterns of a page, estimated | 512 MB | [`LimitKind::WorkBytes`] |
//! | Time that nothing can interrupt, estimated for a fast computer | 5 seconds | [`LimitKind::WorkTime`] |
//! | Objects in a file | 4,194,304 | [`LimitKind::Objects`] |
//!
//! The estimates are made before a page is drawn: the crate goes through its contents once and draws
//! nothing. A larger result needs more, so a page can be over a limit in one size and not in a
//! smaller one. For some color gradients, the crate draws a small part first and measures the time. So a
//! slow computer can refuse a page that a fast one draws.
//!
//! A picture inside of a page can have 2²⁴ pixels. A scan with one bit for each pixel can have 2²⁷,
//! and some JPEG files 2²⁶. They become smaller while they are decoded. A picture that is over these
//! limits is left out, and the page is still drawn.
//!
//! # Stop and time
//!
//! [`OPEN_TIME`] and [`DRAW_TIME`] are the usual times. The caller puts them into the [`Stop`],
//! because a `Stop` without a time never ends by itself:
//!
//! ```
//! use uturis_base::Stop;
//!
//! let document = Stop::new();
//! let page = document.clone().with_time_limit(uturis_pdf::DRAW_TIME);
//! ```
//!
//! After a stop, the work ends at the next operator, object or stream. The last step, which fills the
//! pixels, runs to its end, and so do a few others. They are the parts whose time is estimated before.
//! Of 591 stops at random moments, half ended the work within 10 ms and all of them within 100 ms.
//!
//! The work runs in a thread of its own with a stack of 16 MiB, because forms, patterns and masks can
//! be inside of each other. The thread of the caller waits for it.
//!
//! # A program with `panic = "abort"`
//!
//! The work ends by unwinding, so such a program cannot use the crate, and does not compile with it.
//!
//! # Fonts
//!
//! A PDF can name a font without having it. [`Fonts`] says where to look for it: among the fonts of
//! the computer, among those that the program brings, or nowhere. A font is used if it has this name.
//! If there is none, a font of the crate stands in. These fonts have about 230 Latin characters, and
//! no Greek or Cyrillic. They come from the Foxit fonts in hayro.
//!
//! Some files give only the numbers of the characters in the missing font. Another font, and another
//! version of the same font, has other characters there. So the crate shows a number only if it
//! knows the character, or if the widths in the file fit the font of the computer. All others are
//! left out and counted, because a missing character is better than a wrong one. In rare cases a
//! letter can be shown without its accent.
//!
//! The same file can look different on two computers with [`Fonts::installed`]. With
//! [`Fonts::none`] it cannot.
//!
//! # Features
//!
//! - `encryption`, on by default: opens encrypted files that need no password. Without it, a program
//!   has no ciphers, and each encrypted file gives [`Error::NotSupported`].
//!
//! [record]: https://github.com/stokaro/uturis/blob/main/docs/pdf-renderer.md
//! [`Error::Limit`]: uturis_base::Error::Limit
//! [`Error::NotSupported`]: uturis_base::Error::NotSupported
//! [`LimitKind::Objects`]: uturis_base::LimitKind::Objects
//! [`LimitKind::WorkBytes`]: uturis_base::LimitKind::WorkBytes
//! [`LimitKind::WorkTime`]: uturis_base::LimitKind::WorkTime
//! [`Limits`]: uturis_base::Limits
//! [`Limits::decoder_bytes`]: uturis_base::Limits::decoder_bytes
//! [`Limits::frames`]: uturis_base::Limits::frames
//! [`Limits::input_bytes`]: uturis_base::Limits::input_bytes
//! [`Limits::longest_side`]: uturis_base::Limits::longest_side
//! [`Limits::pixels`]: uturis_base::Limits::pixels
//! [`NotShown::Annotations`]: uturis_base::NotShown::Annotations
//! [`NotShown::Characters`]: uturis_base::NotShown::Characters
//! [`NotShown::Fonts`]: uturis_base::NotShown::Fonts
//! [`NotShown::Images`]: uturis_base::NotShown::Images
//! [`Picture::not_shown`]: uturis_base::Picture::not_shown
//! [`Stop`]: uturis_base::Stop

#[cfg(panic = "abort")]
compile_error!("uturis-pdf ends its work by unwinding, so a program cannot set panic = \"abort\"");

mod annotations;
mod draw;
mod file;
mod fonts;
mod meter;
mod request;
mod work;

use std::time::Duration;

pub use file::{PageSize, PdfFile, is_pdf};
pub use fonts::Fonts;
pub use request::Request;

/// The usual time to open a file, for [`Stop::with_time_limit`](uturis_base::Stop::with_time_limit).
pub const OPEN_TIME: Duration = Duration::from_secs(3);
/// The usual time to draw a page.
pub const DRAW_TIME: Duration = Duration::from_secs(15);
