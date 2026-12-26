//! A look at the XML of a drawing, before the library for SVG gets it: what its words need, and what
//! nobody will see.

use resvg::usvg::roxmltree::{Document, Node};
use uturis_base::{Error, NotShown, Result};

use super::{WantedFonts, numbers, weight};

pub const SVG: &str = "http://www.w3.org/2000/svg";
const XHTML: &str = "http://www.w3.org/1999/xhtml";

/// The levels of elements inside of each other, and of copies inside of copies. Each level needs
/// room on the stack. No person and no program draws so many.
pub const DEEPEST: u32 = 200;

pub struct Found {
    pub fonts: WantedFonts,
    /// The words of all elements `text`, with a line for each.
    pub words: String,
    /// The words of parts that are not drawn.
    pub words_of_parts: String,
    pub not_shown: Vec<NotShown>,
}

/// Looks at the whole file. A file that is too large for the library is an error.
pub fn look(document: &Document) -> Result<Found> {
    let root = document.root_element();
    if !root.has_tag_name((SVG, "svg")) {
        return Err(Error::UnknownFormat);
    }
    let mut look = Look::default();
    // Without calls inside of each other, because the levels are not checked yet.
    let mut waiting = vec![(root, 1)];
    while let Some((node, level)) = waiting.pop() {
        if level > DEEPEST {
            return Err(too_deep());
        }
        if look.element(node) {
            let children = node.children().filter(Node::is_element);
            waiting.extend(children.rev().map(|child| (child, level + 1)));
        }
    }
    for node in document.root().children() {
        if node.pi().is_some_and(|pi| pi.target == "xml-stylesheet") {
            look.outside += 1;
        }
    }
    if look.has_large_number || !numbers::are_usual(&look.styles) {
        return Err(too_large());
    }
    weight::check(document, &look.styles)?;
    Ok(look.finish())
}

pub fn too_large() -> Error {
    Error::not_supported("an SVG with such large numbers")
}

pub fn too_deep() -> Error {
    Error::not_supported("an SVG with so many levels inside of each other")
}

#[derive(Default)]
struct Look {
    fonts: WantedFonts,
    words: String,
    words_of_parts: String,
    /// All style sheets.
    styles: String,
    outside: u32,
    html: u32,
    parts: u32,
    has_script: bool,
    has_movement: bool,
    has_large_number: bool,
}

impl Look {
    /// Returns whether the elements inside of this one count too.
    fn element(&mut self, node: Node) -> bool {
        let tag = node.tag_name();
        let name = tag.name();
        if tag.namespace() == Some(XHTML) {
            return self.part(node, |look| &mut look.html);
        }
        if tag.namespace() != Some(SVG) {
            // Notes of a drawing program.
            return false;
        }
        self.attributes(node);
        match name {
            "script" => {
                self.has_script = true;
                return false;
            }
            "animate" | "animateColor" | "animateMotion" | "animateTransform" | "set" => {
                self.has_movement = true;
                return false;
            }
            "style" => {
                let texts = node.children().filter_map(|child| child.text());
                let style = texts.collect::<String>();
                self.style(&style);
                self.styles += &style;
                return false;
            }
            "foreignObject" => return self.part(node, |look| &mut look.html),
            // Text with lines from old versions of Inkscape, fonts made of drawings, and what
            // SVG 2 took from HTML.
            "flowRoot" | "font" | "mesh" | "meshgradient" | "hatch" | "video" | "audio"
            | "canvas" | "iframe" => return self.part(node, |look| &mut look.parts),
            "text" => {
                let words = words(node);
                self.fonts.letters.extend(words.chars());
                add_line(&mut self.words, &words);
            }
            _ => {}
        }
        true
    }

    /// A part that is not drawn. If it is a choice of several, another one is drawn.
    fn part(&mut self, node: Node, count: fn(&mut Self) -> &mut u32) -> bool {
        let parent = node.parent_element();
        let has_other = parent.is_some_and(|parent| {
            let children = parent.children().filter(Node::is_element);
            parent.has_tag_name((SVG, "switch")) && children.count() > 1
        });
        if !has_other {
            *count(self) += 1;
            add_line(&mut self.words_of_parts, &words(node));
        }
        false
    }

    fn attributes(&mut self, node: Node) {
        let element = node.tag_name().name();
        for attribute in node.attributes() {
            let (name, value) = (attribute.name(), attribute.value());
            let is_own = attribute.namespace().is_none();
            let is_text = matches!(name, "d" | "id" | "class" | "href" | "font-family" | "lang");
            if is_own && !is_text && !name.starts_with("data-") && !numbers::are_usual(value) {
                self.has_large_number = true;
            }
            match name {
                "href" => self.link(element, value),
                "font-family" if is_own => self.families(value),
                _ if is_own && name.to_ascii_lowercase().starts_with("on") => {
                    self.has_script = true;
                }
                _ if is_own && (name == "style" || value.contains('(')) => self.style(value),
                _ => {}
            }
        }
    }

    fn link(&mut self, element: &str, address: &str) {
        let address = address.trim();
        if starts_with(address, "javascript:") {
            self.has_script = true;
        } else if element != "a" && !is_inside(address) {
            self.outside += 1;
        }
    }

    /// A style sheet, or the value of an attribute.
    fn style(&mut self, text: &str) {
        let small = text.to_ascii_lowercase();
        self.outside += small.matches("@import").count() as u32;
        self.has_movement |= small.contains("@keyframes") || small.contains("animation:");
        for part in small.split("url(").skip(1) {
            let end = part.find(')').unwrap_or(part.len());
            let address = part[..end].trim().trim_matches(['"', '\'']);
            if !is_inside(address) {
                self.outside += 1;
            } else if ["data:font", "data:application"]
                .iter()
                .any(|kind| address.starts_with(kind))
            {
                // A font inside of the file.
                self.parts += 1;
            }
        }
        for name in ["font-family", "font"] {
            for (at, _) in small.match_indices(name) {
                let value = text[at + name.len()..].trim_start();
                if let Some(value) = value.strip_prefix(':') {
                    let end = value.find([';', '}']).unwrap_or(value.len());
                    let value = &value[..end];
                    // `font` has the families after the size.
                    let start = if name == "font" { after_size(value) } else { 0 };
                    self.families(&value[start..]);
                }
            }
        }
    }

    fn families(&mut self, list: &str) {
        for family in list.split(',') {
            let family = family.trim().trim_matches(['"', '\'']).trim();
            let known = &mut self.fonts.families;
            if !family.is_empty() && !known.iter().any(|it| it == family) {
                known.push(family.into());
            }
        }
    }

    fn finish(self) -> Found {
        let count = |count: u32, kind: fn(u32) -> NotShown| (count > 0).then(|| kind(count));
        let not_shown = [
            count(self.outside, |count| NotShown::Outside { count }),
            self.has_script.then_some(NotShown::Script),
            self.has_movement.then_some(NotShown::Movement),
            count(self.html, |count| NotShown::Html { count }),
            count(self.parts, |count| NotShown::Parts { count }),
        ];
        Found {
            fonts: self.fonts,
            words: self.words,
            words_of_parts: self.words_of_parts,
            not_shown: not_shown.into_iter().flatten().collect(),
        }
    }
}

/// The part of `font: bold 12px/1.5 Arial, serif` behind the size.
fn after_size(value: &str) -> usize {
    let mut from = 0;
    for word in value.split_inclusive(char::is_whitespace) {
        from += word.len();
        let is_size = word.starts_with(|c: char| c.is_ascii_digit() || c == '.');
        // A weight is a number without a unit.
        let has_unit = word
            .trim_end()
            .contains(|c: char| c.is_alphabetic() || c == '%');
        if is_size && has_unit {
            return from;
        }
    }
    0
}

/// Whether the address is a place in this file.
fn is_inside(address: &str) -> bool {
    address.is_empty() || address.starts_with('#') || starts_with(address, "data:")
}

fn starts_with(text: &str, start: &str) -> bool {
    let part = text.get(..start.len());
    part.is_some_and(|part| part.eq_ignore_ascii_case(start))
}

pub fn words(node: Node) -> String {
    let texts = node.descendants().filter(Node::is_text);
    let texts = texts.filter_map(|text| text.text()).collect::<String>();
    texts.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn add_line(text: &mut String, line: &str) {
    if !line.is_empty() {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(line);
    }
}
