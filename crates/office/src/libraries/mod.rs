//! The part with the libraries of ArtCraft.

mod cells;
mod inserted;
mod macros;
mod mail;
mod old_sheets;
mod old_slides;
mod open_sheets;
mod package;
mod pages;
mod pictures;
mod properties;
mod recognize;
mod rich_text;
mod sheet;
mod slides;
mod source;
mod word;

pub use self::mail::{
    convert as convert_mail, properties as mail_properties, read_header as read_mail_header,
    take_apart as take_mail_apart,
};
pub use self::properties::read as properties;
pub use self::recognize::recognize;
use crate::{Converted, Damage, Error, Kind, Missing, Result};

pub fn convert(file: crate::Input<'_, impl AsRef<[u8]>>, kind: Kind) -> Result<Converted> {
    let drawing = file.drawing();
    let mut original = None;
    let mut converted = match kind {
        Kind::Docx | Kind::Doc | Kind::Odt | Kind::Rtf => {
            word::convert(file.as_borrowed(), file.bytes.as_ref(), kind)
        }
        Kind::Xlsx | Kind::Xls => sheet::convert(drawing, file.bytes, kind),
        Kind::Ods => open_sheets::convert(file.as_borrowed()),
        Kind::Pptx | Kind::Ppt => {
            let talk = slides::read(file.bytes.as_ref(), kind)?;
            drawing.stop.check()?;
            // Only binary PowerPoint needs the file itself for the comparison.
            if kind == Kind::Ppt {
                original = Some(source::binary_slides(file.bytes.as_ref()));
            }
            drop(file.bytes);
            slides::draw(drawing, talk)
        }
        Kind::Odp | Kind::Odg => pages::convert(file.as_borrowed()),
    }?;
    drawing.stop.check()?;
    if package::Package::open(drawing).is_some_and(|it| macros::is_there(&it.names())) {
        converted.missing.push(Missing::Macros);
    }
    if let Some(source) = original.or_else(|| source::read(drawing, kind)) {
        converted.missing.extend(source.missing);
        converted.source = Some(source.text);
    }
    Ok(converted)
}

/// Some programs write the name of the author also into the words.
fn comment(author: &str, words: &str) -> String {
    if author.is_empty() || words.starts_with(author) {
        return words.into();
    }
    format!("{author}: {words}")
}

fn unreadable(error: impl std::fmt::Display) -> Error {
    Error::Unreadable(Damage::of(&error.to_string()))
}
