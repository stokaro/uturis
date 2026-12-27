//! The elements of a file, and what becomes of each.

use std::ops::Index;

use resvg::usvg::roxmltree::{Attribute, Document, Node};
use uturis_base::Result;

use super::too_deep;

const SVG: &str = "http://www.w3.org/2000/svg";
const XHTML: &str = "http://www.w3.org/1999/xhtml";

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

pub struct Element<'a, 'input> {
    pub node: Node<'a, 'input>,
    pub kind: Kind,
    pub parent: Option<usize>,
    /// The elements before and behind it, inside of the same parent.
    pub before: Option<usize>,
    pub next: Option<usize>,
    /// Which child of its parent it is, from 1 on.
    pub place: usize,
    children: usize,
}

/// All elements in the order of the file, so a parent comes before its children.
pub struct Elements<'a, 'input>(Vec<Element<'a, 'input>>);

impl<'a, 'input> Index<usize> for Elements<'a, 'input> {
    type Output = Element<'a, 'input>;

    fn index(&self, index: usize) -> &Self::Output {
        &self.0[index]
    }
}

impl<'a, 'input> Elements<'a, 'input> {
    pub fn of(document: &'a Document<'input>) -> Result<Self> {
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
            *next = node.next_sibling().filter(|_| node != root);
            if !node.is_element() {
                continue;
            }
            let index = all.len();
            let place = before.map_or(1, |before: usize| all[before].place + 1);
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
        Ok(Self(all))
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Element<'a, 'input>> {
        self.0.iter()
    }

    pub fn first_child(&self, parent: usize) -> Option<usize> {
        let next = self.0.get(parent + 1)?;
        (next.parent == Some(parent)).then_some(parent + 1)
    }

    pub fn children_of(&self, parent: Option<usize>) -> usize {
        parent.map_or(1, |parent| self.0[parent].children)
    }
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

/// The value of an attribute. The one that `roxmltree` finds by its name can be of another format, such
/// as `inkscape:label`.
pub fn own<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    let mut attributes = node.attributes();
    let is_own = |it: &Attribute| it.name() == name && it.namespace().is_none();
    attributes.find(is_own).map(|it| it.value())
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
