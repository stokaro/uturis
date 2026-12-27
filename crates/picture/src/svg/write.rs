//! Writes a plain drawing as XML for the library.

use uturis_base::Result;

use super::drawing::{Child, Entry, New};
use super::plain::Plain;
use super::work::Work;

/// All names of elements and attributes are ours. So only values and texts can come from a stranger,
/// and each sign that means something in XML is written as a number.
#[derive(Default)]
struct Writer {
    text: String,
}

impl Writer {
    fn open(&mut self, name: &'static str) {
        self.text.push('<');
        self.text.push_str(name);
    }

    fn attribute(&mut self, name: &'static str, value: &str) {
        self.text.push(' ');
        self.text.push_str(name);
        self.text.push_str("=\"");
        self.escaped(value);
        self.text.push('"');
    }

    fn end_of_start(&mut self) {
        self.text.push('>');
    }

    fn close(&mut self, name: &'static str) {
        self.text.push_str("</");
        self.text.push_str(name);
        self.text.push('>');
    }

    fn escaped(&mut self, text: &str) {
        for c in text.chars() {
            match c {
                '<' | '>' | '&' | '"' | '\'' | '\t' | '\n' | '\r' => {
                    self.text.push_str(&format!("&#{};", u32::from(c)));
                }
                // XML does not have these.
                c if c < ' ' || matches!(c, '\u{fffe}' | '\u{ffff}') => {}
                c => self.text.push(c),
            }
        }
    }
}

/// `has_picture` says for each picture whether it could be read. One that could not is left out.
pub fn write(plain: &Plain, has_picture: &[bool], work: &mut Work) -> Result<String> {
    let mut writer = Writer::default();
    write_element(&plain.elements, 0, has_picture, &mut writer, work)?;
    Ok(writer.text)
}

/// The levels are counted, so this fits into the stack.
fn write_element(
    all: &[New],
    index: usize,
    has_picture: &[bool],
    writer: &mut Writer,
    work: &mut Work,
) -> Result<()> {
    let element = &all[index];
    let name = element.name();
    let picture = element.picture().filter(|&it| has_picture[it]);
    if name == "image" && picture.is_none() {
        return Ok(());
    }
    writer.open(name);
    if index == 0 {
        writer.attribute("xmlns", "http://www.w3.org/2000/svg");
    }
    let mut style = String::new();
    for Entry {
        name,
        value,
        is_style,
    } in element.entries(work)?
    {
        let value = value.to_text();
        if *is_style {
            style += &format!("{name}:{value};");
        } else {
            writer.attribute(name, &value);
        }
    }
    if let Some(picture) = picture {
        writer.attribute("href", &format!("data:,{picture}"));
    }
    if !style.is_empty() {
        writer.attribute("style", &style);
    }
    writer.end_of_start();
    for child in element.children(work)? {
        match child {
            Child::Text(text) => writer.escaped(text),
            Child::Element(child) => write_element(all, *child, has_picture, writer, work)?,
        }
    }
    writer.close(name);
    Ok(())
}
