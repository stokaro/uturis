//! Drawings for the tests of SVG files.

use uturis_base::{Limits, Result, Stop};
use uturis_picture::{DrawRequest, Drawing, Fonts, Picture, UsualFont, WantedFonts};

/// A font with Latin letters, and without Chinese ones.
pub const OPEN_SANS: &[u8] = include_bytes!("../../../pdf/tests/files/fonts/OpenSans-Regular.ttf");

pub fn svg(attributes: &str, content: &str) -> String {
    format!("<svg xmlns='http://www.w3.org/2000/svg' {attributes}>{content}</svg>")
}

/// 100 × 100, with this content.
pub fn square(content: &str) -> String {
    svg("width='100' height='100'", content)
}

pub fn open_with(
    text: &str,
    fonts: impl FnOnce(&WantedFonts) -> Fonts,
    limits: &Limits,
) -> Result<Drawing> {
    Drawing::open(text.as_bytes(), fonts, limits, &Stop::new())
}

pub fn open(text: &str) -> Result<Drawing> {
    open_with(text, |_| open_sans(), &Limits::default())
}

pub fn open_sans() -> Fonts {
    let mut fonts = Fonts::new();
    fonts.add_bytes(OPEN_SANS.to_vec());
    fonts.set_usual(UsualFont::Serif, "Open Sans");
    fonts
}

/// Open Sans, but it has only these letters. All of them look like one of its forms.
pub fn font_with(letters: &str) -> Vec<u8> {
    let letters: std::collections::BTreeSet<_> = letters.chars().map(u32::from).collect();
    let count = letters.len() as u32;
    let mut table = Vec::new();
    // A table for Unicode, and in it one part for each letter: from, to, and the form.
    for number in [0_u16, 1, 3, 10, 0, 12, 12, 0] {
        table.extend(number.to_be_bytes());
    }
    let groups = letters.into_iter().flat_map(|letter| [letter, letter, 36]);
    for number in [16 + 12 * count, 0, count].into_iter().chain(groups) {
        table.extend(number.to_be_bytes());
    }
    let mut font = OPEN_SANS.to_vec();
    let entry = font.windows(4).position(|it| it == b"cmap").unwrap();
    let place = [font.len() as u32, table.len() as u32].map(u32::to_be_bytes);
    font[entry + 8..entry + 16].copy_from_slice(place.as_flattened());
    font.extend(table);
    font
}

pub fn draw(text: &str, side: u32) -> Result<Picture> {
    open(text)?.draw(&DrawRequest::with_longest_side(side), &Stop::new())
}

/// The pixels that are not transparent.
pub fn painted(picture: &Picture) -> usize {
    let pixels = picture.pixels.as_bytes().as_chunks::<4>().0.iter();
    pixels.filter(|pixel| pixel[3] > 0).count()
}
