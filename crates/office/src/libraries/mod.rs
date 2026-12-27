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

pub fn convert(file: crate::Input<'_>, kind: Kind) -> Result<Converted> {
    let mut converted = match kind {
        Kind::Docx | Kind::Doc | Kind::Odt | Kind::Rtf => word::convert(file, file.bytes, kind),
        Kind::Xlsx | Kind::Xls => sheet::convert(file, kind),
        Kind::Ods => open_sheets::convert(file),
        Kind::Pptx | Kind::Ppt => slides::convert(file, kind),
        Kind::Odp | Kind::Odg => pages::convert(file),
    }?;
    file.stop.check()?;
    if package::Package::open(file).is_some_and(|it| macros::is_there(&it.names())) {
        converted.missing.push(Missing::Macros);
    }
    if let Some(source) = source::read(file, kind) {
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
