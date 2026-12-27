//! Writes a plain drawing as XML for the library.

use super::plain::{Child, New, Plain};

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

/// `is_there` says for each picture whether it could be read. One that could not is left out.
pub fn write(plain: &Plain, is_there: &[bool]) -> String {
    let mut writer = Writer::default();
    write_element(&plain.elements, 0, is_there, &mut writer);
    writer.text
}

/// The levels are counted, so this fits into the stack.
fn write_element(all: &[New], index: usize, is_there: &[bool], writer: &mut Writer) {
    let element = &all[index];
    let picture = element.picture.filter(|&picture| is_there[picture]);
    if element.name == "image" && picture.is_none() {
        return;
    }
    writer.open(element.name);
    if index == 0 {
        writer.attribute("xmlns", "http://www.w3.org/2000/svg");
    }
    for (name, value) in &element.attributes {
        writer.attribute(name, value);
    }
    if let Some(picture) = picture {
        writer.attribute("href", &format!("data:,{picture}"));
    }
    if !element.styles.is_empty() {
        let styles = element.styles.iter();
        let styles: Vec<_> = styles
            .map(|(name, value)| format!("{name}:{value}"))
            .collect();
        writer.attribute("style", &styles.join(";"));
    }
    writer.end_of_start();
    for child in &element.children {
        match child {
            Child::Text(text) => writer.escaped(text),
            Child::Element(child) => write_element(all, *child, is_there, writer),
        }
    }
    writer.close(element.name);
}
