//! The elements of a file, and what becomes of each.

use std::ops::Index;

use resvg::usvg::roxmltree::{Document, Node};
use uturis_base::Result;

use super::too_deep;
use super::work::Work;

const SVG: &str = "http://www.w3.org/2000/svg";
pub const XHTML: &str = "http://www.w3.org/1999/xhtml";

/// The levels of elements inside of each other, and of copies inside of copies. Each level needs
/// room on the stack. No person and no program draws so many.
pub const DEEPEST: u32 = 200;

/// The elements that the library knows. All others get a note, or nobody misses them.
const KNOWN: [&str; 52] = [
    "a",
    "circle",
    "clipPath",
    "defs",
    "ellipse",
    "feBlend",
    "feColorMatrix",
    "feComponentTransfer",
    "feComposite",
    "feConvolveMatrix",
    "feDiffuseLighting",
    "feDisplacementMap",
    "feDistantLight",
    "feDropShadow",
    "feFlood",
    "feFuncA",
    "feFuncB",
    "feFuncG",
    "feFuncR",
    "feGaussianBlur",
    "feImage",
    "feMerge",
    "feMergeNode",
    "feMorphology",
    "feOffset",
    "fePointLight",
    "feSpecularLighting",
    "feSpotLight",
    "feTile",
    "feTurbulence",
    "filter",
    "g",
    "image",
    "line",
    "linearGradient",
    "marker",
    "mask",
    "path",
    "pattern",
    "polygon",
    "polyline",
    "radialGradient",
    "rect",
    "stop",
    "svg",
    "switch",
    "symbol",
    "text",
    "textPath",
    "tref",
    "tspan",
    "use",
];

/// Nobody sees these, also in a browser.
const SILENT: [&str; 10] = [
    "title",
    "desc",
    "metadata",
    "view",
    "cursor",
    "color-profile",
    "font-face",
    "font-face-src",
    "handler",
    "hkern",
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// The library draws it.
    Known(&'static str),
    Style,
    Script,
    Movement,
    Html,
    /// A part of the format that nothing here draws.
    Part,
    /// Notes of a drawing program, a title, or something inside of an element that is left out.
    Silent,
}

/// One element. Its names, values and texts are only in the methods of [`Elements`], because these
/// want a payment.
pub struct Element<'a, 'input> {
    node: Node<'a, 'input>,
    pub kind: Kind,
    pub parent: Option<usize>,
    /// The elements before and behind it, inside of the same parent.
    pub before: Option<usize>,
    pub next: Option<usize>,
    /// Which child of its parent it is, from 1 on.
    pub place: usize,
    children: usize,
}

/// An attribute without a prefix has no space.
pub struct Attribute<'a> {
    pub space: Option<&'a str>,
    pub name: &'a str,
    pub value: &'a str,
}

/// What stands between the start and the end of an element.
pub enum Inside<'a> {
    Text(&'a str),
    Element(usize),
}

/// All elements in the order of the file, so a parent comes before its children.
pub struct Elements<'a, 'input> {
    all: Vec<Element<'a, 'input>>,
    /// The style sheets in other files that stand in front of the drawing.
    pub sheets_outside: u32,
}

impl<'a, 'input> Index<usize> for Elements<'a, 'input> {
    type Output = Element<'a, 'input>;

    fn index(&self, index: usize) -> &Self::Output {
        &self.all[index]
    }
}

impl<'a, 'input> Elements<'a, 'input> {
    pub fn of(document: &'a Document<'input>, work: &mut Work) -> Result<Self> {
        let mut sheets_outside = 0;
        for node in document.root().children() {
            work.pay(1)?;
            if let Some(it) = node.pi().filter(|it| it.target == "xml-stylesheet") {
                let value = it.value.unwrap_or_default();
                work.pay(value.len())?;
                // `#` is for one inside of the file.
                sheets_outside += u32::from(!value.is_empty() && !value.contains('#'));
            }
        }
        let mut all: Vec<Element> = Vec::new();
        // Without calls inside of each other, because the levels are not checked yet. Each entry has
        // the next child of an open element, its index, and its last child so far.
        let root = document.root_element();
        let mut open = vec![(Some(root), None, None)];
        while let Some((next, parent, before)) = open.last_mut() {
            let Some(node) = *next else {
                open.pop();
                continue;
            };
            work.pay(1)?;
            *next = node.next_sibling().filter(|_| node != root);
            if !node.is_element() {
                continue;
            }
            let index = all.len();
            let place = before.map_or(1, |before: usize| all[before].place + 1);
            work.pay(node.tag_name().name().len())?;
            work.keep(size_of::<Element>())?;
            let element = Element {
                node,
                kind: kind(node, parent.map(|parent: usize| all[parent].kind)),
                parent: *parent,
                before: before.replace(index),
                next: None,
                place,
                children: 0,
            };
            if let Some(before) = element.before {
                all[before].next = Some(index);
            }
            if let Some(parent) = element.parent {
                all[parent].children += 1;
            }
            all.push(element);
            open.push((node.first_child(), Some(index), None));
            if open.len() > DEEPEST as usize + 1 {
                return Err(too_deep());
            }
        }
        Ok(Self {
            all,
            sheets_outside,
        })
    }

    pub fn len(&self) -> usize {
        self.all.len()
    }

    pub fn first_child(&self, parent: usize) -> Option<usize> {
        let next = self.all.get(parent + 1)?;
        (next.parent == Some(parent)).then_some(parent + 1)
    }

    pub fn children_of(&self, parent: Option<usize>) -> usize {
        parent.map_or(1, |parent| self.all[parent].children)
    }

    /// The name of the element, also of one that is not known.
    pub fn name(&self, index: usize) -> &'a str {
        self.all[index].node.tag_name().name()
    }

    /// The value of an attribute without a prefix. `inkscape:label` is no `label`.
    pub fn value(&self, index: usize, name: &str, work: &mut Work) -> Result<Option<&'a str>> {
        let node = self.all[index].node;
        // Long names that differ only at their end take longer.
        work.pay(5 + node.attributes().len() * (4 + name.len() / 16))?;
        let mut attributes = node.attributes();
        let found = attributes.find(|it| it.name() == name && it.namespace().is_none());
        let value = found.map(|it| it.value());
        work.pay(value.map_or(0, str::len))?;
        Ok(value)
    }

    /// All attributes, in the order of the file.
    pub fn attributes(&self, index: usize, work: &mut Work) -> Result<Vec<Attribute<'a>>> {
        let attributes = self.all[index].node.attributes();
        let mut all = Vec::with_capacity(attributes.len());
        for it in attributes {
            work.pay(50 + it.name().len() + it.value().len())?;
            all.push(Attribute {
                space: it.namespace(),
                name: it.name(),
                value: it.value(),
            });
        }
        Ok(all)
    }

    /// The texts and elements inside of this one.
    pub fn inside(&self, index: usize, work: &mut Work) -> Result<Vec<Inside<'a>>> {
        let mut all = Vec::new();
        let mut next = self.first_child(index);
        for child in self.all[index].node.children() {
            work.pay(20)?;
            if child.is_element()
                && let Some(index) = next
            {
                next = self.all[index].next;
                all.push(Inside::Element(index));
            } else if child.is_text() {
                let text = child.text().unwrap_or_default();
                work.pay(text.len())?;
                all.push(Inside::Text(text));
            }
        }
        Ok(all)
    }

    /// All texts inside of this element, also those of its children.
    pub fn text(&self, index: usize, work: &mut Work) -> Result<String> {
        let mut all = String::new();
        for node in self.all[index].node.descendants() {
            work.pay(5)?;
            if node.is_text() {
                let text = node.text().unwrap_or_default();
                work.pay(text.len())?;
                all.push_str(text);
            }
        }
        Ok(all)
    }

    /// The words of [`Elements::text`], with one space between them.
    pub fn words(&self, index: usize, work: &mut Work) -> Result<String> {
        Ok(in_one_line(&self.text(index, work)?))
    }
}

/// The words of a text, with one space between them.
pub fn in_one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn kind(node: Node, parent: Option<Kind>) -> Kind {
    if parent.is_some_and(|parent| !matches!(parent, Kind::Known(_))) {
        return Kind::Silent;
    }
    match node.tag_name().namespace() {
        Some(SVG) => {}
        Some(XHTML) => return Kind::Html,
        // Notes of a drawing program.
        _ => return Kind::Silent,
    }
    let name = node.tag_name().name();
    match name {
        "style" => Kind::Style,
        "script" => Kind::Script,
        "animate" | "animateColor" | "animateMotion" | "animateTransform" | "set" | "discard" => {
            Kind::Movement
        }
        "foreignObject" => Kind::Html,
        _ => match KNOWN.iter().find(|known| **known == name) {
            Some(name) => Kind::Known(name),
            None if SILENT.contains(&name) => Kind::Silent,
            None => Kind::Part,
        },
    }
}

/// Whether the root of the file is an SVG.
pub fn is_svg(document: &Document) -> bool {
    document.root_element().has_tag_name((SVG, "svg"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_documentation_names_each_element() {
        let documentation = include_str!("../lib.rs");
        for name in KNOWN.iter().chain(&SILENT) {
            assert!(documentation.contains(&format!("`{name}`")), "{name}");
        }
    }
}
