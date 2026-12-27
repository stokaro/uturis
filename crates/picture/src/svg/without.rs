//! The place of the drawing code in a build without the feature `svg`.

use uturis_base::{Error, Limits, NotShown, Result, Stop};

use super::{DrawRequest, Fonts, WantedFonts, is_svg};
use crate::Picture;

/// There is none.
pub enum Tree {}

pub fn open(
    file: &[u8],
    _: impl FnOnce(&WantedFonts) -> Fonts,
    _: &Limits,
    _: &Stop,
) -> Result<Tree> {
    Err(if is_svg(file) {
        Error::not_supported("SVG pictures, because this program is built without them")
    } else {
        Error::UnknownFormat
    })
}

impl Tree {
    pub fn size(&self) -> (f32, f32) {
        match *self {}
    }

    pub fn text(&self) -> &str {
        match *self {}
    }

    pub fn not_shown(&self) -> &[NotShown] {
        match *self {}
    }

    pub fn draw(&self, _: &DrawRequest, _: &Stop) -> Result<Picture> {
        match *self {}
    }
}
