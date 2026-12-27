//! SVG files. Such a file says what to draw, and has no pixels.

#[cfg(feature = "svg")]
use uturis_base::{Error, LimitKind};
use uturis_base::{Limits, NotShown, Result, Stop};

use crate::Picture;

#[cfg(feature = "svg")]
mod cost;
mod detect;
#[cfg(feature = "svg")]
mod drawing;
#[cfg(feature = "svg")]
mod elements;
mod fonts;
#[cfg(feature = "svg")]
mod letters;
#[cfg(feature = "svg")]
mod numbers;
#[cfg(feature = "svg")]
mod plain;
#[cfg(feature = "svg")]
mod sheet;
#[cfg(feature = "svg")]
mod tree;
#[cfg(not(feature = "svg"))]
#[path = "svg/without.rs"]
mod tree;
#[cfg(feature = "svg")]
mod value;
#[cfg(feature = "svg")]
mod weight;
#[cfg(feature = "svg")]
mod work;
#[cfg(feature = "svg")]
mod write;
#[cfg(feature = "svg")]
mod xml;

pub(crate) use detect::is_svg;
pub use fonts::{Fonts, UsualFont, WantedFonts};

/// The most steps to open a drawing, and then to draw it once. The library cannot be stopped, so they
/// are counted before it begins. A step takes about a nanosecond on a usual computer of today.
#[cfg(feature = "svg")]
const MOST_STEPS: f64 = 1e9;

#[cfg(feature = "svg")]
fn too_long(steps: Option<f64>) -> Error {
    let milliseconds = |steps: f64| (steps / 1e6) as u64;
    Error::Limit {
        kind: LimitKind::WorkTime,
        most: milliseconds(MOST_STEPS),
        // A larger number says nothing.
        needed: steps.filter(|&steps| steps < 1e15).map(milliseconds),
    }
}

#[cfg(feature = "svg")]
fn too_large() -> Error {
    Error::not_supported("an SVG with such large numbers")
}

#[cfg(feature = "svg")]
fn too_large_file() -> Error {
    Error::not_supported("an SVG with so much text")
}

#[cfg(feature = "svg")]
fn too_deep() -> Error {
    Error::not_supported("an SVG with so many levels inside of each other")
}

/// An SVG file that is open. It can be drawn many times, in several sizes.
///
/// ```no_run
/// use uturis_base::{Limits, Stop};
/// use uturis_picture::{DrawRequest, Drawing, Fonts, UsualFont};
///
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let stop = Stop::new();
/// let file = std::fs::read("map.svg")?;
/// let drawing = Drawing::open(
///     &file,
///     |wanted| {
///         println!("fonts for {:?}", wanted.families);
///         let mut fonts = Fonts::new();
///         fonts.add_file("/usr/share/fonts/LiberationSans-Regular.ttf");
///         fonts.add_name("Arial", "Liberation Sans");
///         fonts.set_usual(UsualFont::SansSerif, "Liberation Sans");
///         fonts
///     },
///     &Limits::default(),
///     &stop,
/// )?;
/// let picture = drawing.draw(&DrawRequest::with_longest_side(2048), &stop)?;
/// assert_eq!(picture.width.max(picture.height), 2048);
/// # Ok(())
/// # }
/// ```
pub struct Drawing(tree::Tree);

/// How to draw a drawing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct DrawRequest {
    /// The longest side of the result, in pixels. A drawing has no size in pixels, so a small one
    /// becomes larger.
    pub longest_side: u32,
}

impl DrawRequest {
    #[must_use]
    pub fn with_longest_side(pixels: u32) -> Self {
        Self {
            longest_side: pixels,
        }
    }
}

impl Drawing {
    /// Whether this build draws SVG files, so whether it has the feature `svg`.
    #[must_use]
    pub const fn is_supported() -> bool {
        cfg!(feature = "svg")
    }

    /// Reads a file, and draws nothing.
    ///
    /// The program calls `fonts` at most once, and only if the drawing has words.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownFormat`] if this is no SVG. [`Error::NotSupported`] if the crate is built
    /// without the feature `svg`, or if the text of the file is in an encoding that the crate does
    /// not know.
    ///
    /// [`Error::NotSupported`]: uturis_base::Error::NotSupported
    /// [`Error::UnknownFormat`]: uturis_base::Error::UnknownFormat
    pub fn open(
        file: &[u8],
        fonts: impl FnOnce(&WantedFonts) -> Fonts,
        limits: &Limits,
        stop: &Stop,
    ) -> Result<Self> {
        tree::open(file, fonts, limits, stop).map(Self)
    }

    /// Width and height, in pixels of CSS. An inch has 96 of them.
    ///
    /// - A file with a width and a height has these. Units such as `mm` count.
    /// - With only one of them, the other one comes from the form of the `viewBox`.
    /// - With only a `viewBox`, it is the size of that. A percentage is a part of it.
    /// - A percentage without a `viewBox` means nothing, and then both count as if they were not there.
    /// - With none of them, the size goes from the zero point to the end of what is drawn. If
    ///   nothing is drawn, it is 100 × 100.
    #[must_use]
    pub fn size(&self) -> (f32, f32) {
        self.0.size()
    }

    /// The words that the drawing shows, with a line for each element `text`. Behind them are the
    /// words of HTML and of other parts that are not drawn.
    ///
    /// If a text has no font at all, it is not drawn. Then these are all words of the file, also
    /// those that it hides.
    #[must_use]
    pub fn text(&self) -> &str {
        self.0.text()
    }

    /// What the file has, and no picture of it shows. Each [`Picture`] has the same list.
    #[must_use]
    pub fn not_shown(&self) -> &[NotShown] {
        self.0.not_shown()
    }

    /// Draws the whole drawing. The pixels are RGBA, and they are transparent where nothing is
    /// drawn.
    ///
    /// The limits are those of [`Drawing::open`]. Nothing can end the drawing itself: `stop` counts
    /// before and after it. So a drawing that would take longer than about a second is an error with
    /// [`LimitKind::WorkTime`]. A slow or busy computer needs more time.
    ///
    /// The estimate comes first and costs next to nothing, so a program can try a smaller size after
    /// such an error. `needed` in the error is only where the count ended, and not all that the
    /// drawing would need.
    ///
    /// # Errors
    ///
    /// [`Error::Limit`] if this size needs too much, [`Error::Stopped`], and
    /// [`Error::OutOfTime`].
    ///
    /// [`Error::Limit`]: uturis_base::Error::Limit
    /// [`LimitKind::WorkTime`]: uturis_base::LimitKind::WorkTime
    /// [`Error::OutOfTime`]: uturis_base::Error::OutOfTime
    /// [`Error::Stopped`]: uturis_base::Error::Stopped
    pub fn draw(&self, request: &DrawRequest, stop: &Stop) -> Result<Picture> {
        self.0.draw(request, stop)
    }
}
