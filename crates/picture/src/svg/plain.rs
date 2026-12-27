//! Makes a plain drawing out of the file of a stranger.
//!
//! The library never sees the file itself. This has only elements, attributes and values that the
//! library knows, with names of our own. Style sheets are resolved, and comments, entities and
//! everything that nobody knows are gone. What a person can miss becomes a note.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

use resvg::usvg::roxmltree::{NS_XML_URI, Node};
use svgtypes::{FontShorthand, Length};
use uturis_base::{NotShown, Result};

use super::elements::{Elements, Kind, own};
use super::sheet::{Declaration, Sheet, declarations, without_comments};
use super::value::{self, Link, Property, Understood, property_of, resolved, starts_with};
use super::weight::Spread;
use super::work::Work;
use super::{WantedFonts, numbers, too_large};

const XLINK: &str = "http://www.w3.org/1999/xlink";

/// A longer value is no value that a person or a program writes, except for a path.
const LONGEST: usize = 100_000;

/// The attributes that are no properties. All of them have numbers or a few words.
const ATTRIBUTES: &[&str] = &[
    "amplitude",
    "azimuth",
    "baseFrequency",
    "bias",
    "clipPathUnits",
    "cx",
    "cy",
    "diffuseConstant",
    "divisor",
    "dx",
    "dy",
    "edgeMode",
    "elevation",
    "exponent",
    "filterUnits",
    "fr",
    "fx",
    "fy",
    "gradientTransform",
    "gradientUnits",
    "height",
    "intercept",
    "k1",
    "k2",
    "k3",
    "k4",
    "kernelMatrix",
    "kernelUnitLength",
    "lengthAdjust",
    "limitingConeAngle",
    "markerHeight",
    "markerUnits",
    "markerWidth",
    "maskContentUnits",
    "maskUnits",
    "mode",
    "numOctaves",
    "offset",
    "operator",
    "order",
    "orient",
    "pathLength",
    "patternContentUnits",
    "patternTransform",
    "patternUnits",
    "pointsAtX",
    "pointsAtY",
    "pointsAtZ",
    "preserveAlpha",
    "preserveAspectRatio",
    "primitiveUnits",
    "r",
    "radius",
    "refX",
    "refY",
    "rotate",
    "rx",
    "ry",
    "scale",
    "seed",
    "side",
    "slope",
    "specularConstant",
    "specularExponent",
    "spreadMethod",
    "startOffset",
    "stdDeviation",
    "stitchTiles",
    "surfaceScale",
    "tableValues",
    "targetX",
    "targetY",
    "textLength",
    "type",
    "values",
    "viewBox",
    "width",
    "x",
    "x1",
    "x2",
    "xChannelSelector",
    "y",
    "y1",
    "y2",
    "yChannelSelector",
    "z",
];
/// These have names in them, which can look like numbers.
const NAMES: &[&str] = &[
    "in",
    "in2",
    "result",
    "requiredExtensions",
    "requiredFeatures",
    "systemLanguage",
];
/// The lines of a drawing.
const PATHS: &[&str] = &["d", "path", "points"];
/// These can be in a style too, and win over the attribute there.
const SIZES: &[&str] = &["cx", "cy", "height", "r", "rx", "ry", "width", "x", "y"];

/// An element of the new file.
#[derive(Debug)]
pub struct New {
    pub name: &'static str,
    pub parent: Option<usize>,
    pub attributes: Vec<(&'static str, String)>,
    /// The library takes a few properties only from a style.
    pub styles: Vec<(&'static str, String)>,
    pub children: Vec<Child>,
    /// What it refers to, and how many copies of that it needs.
    pub links: Vec<(Spread, usize)>,
    /// The element that a `use` shows once more.
    pub copy: Option<usize>,
    /// The number of a picture in [`Plain::pictures`].
    pub picture: Option<usize>,
}

impl New {
    /// Removes each reference to another element.
    pub fn forget(&mut self, target: usize) {
        let name = name_of(target);
        let (link, function) = (format!("#{name}"), format!("url(#{name})"));
        for (name, value) in &mut self.attributes {
            // Without a color, a form would be black.
            if matches!(*name, "fill" | "stroke") && value.starts_with(&function) {
                "none".clone_into(value);
            }
        }
        let is_other = |value: &str| value != link && !value.contains(&function);
        self.attributes.retain(|(_, value)| is_other(value));
        self.copy.take_if(|copy| *copy == target);
        self.links.retain(|(_, link)| *link != target);
    }
}

#[derive(Debug)]
pub enum Child {
    Element(usize),
    Text(String),
}

pub struct Plain<'a> {
    /// The first one is the root.
    pub elements: Vec<New>,
    /// The addresses of all pictures inside of the file, each once.
    pub pictures: Vec<&'a str>,
    pub fonts: WantedFonts,
    /// The words that the drawing shows, and then those of parts that are not drawn.
    pub words: String,
    /// How often each character is in the words that are drawn.
    pub characters: BTreeMap<char, u32>,
    pub not_shown: Notes,
}

/// What nobody will see.
#[derive(Default)]
pub struct Notes {
    pub outside: u32,
    pub html: u32,
    pub parts: u32,
    pub has_script: bool,
    pub has_movement: bool,
}

/// The values of names such as `--color`.
type Names = Rc<HashMap<String, String>>;

/// The text of all style sheets, without comments. [`read`] keeps parts of it.
pub fn sheets(elements: &Elements, work: &mut Work) -> Result<Vec<String>> {
    let mut found = Vec::new();
    for element in elements.iter().filter(|it| it.kind == Kind::Style) {
        let kind = own(element.node, "type").unwrap_or_default().trim_ascii();
        let media = own(element.node, "media").unwrap_or_default().trim_ascii();
        let is_css = kind.is_empty() || kind.eq_ignore_ascii_case("text/css");
        if is_css && matches!(media, "" | "all" | "screen") {
            let texts = element.node.children().filter(Node::is_text);
            let text: String = texts.filter_map(|text| text.text()).collect();
            found.push(without_comments(&text, work)?);
        }
    }
    Ok(found)
}

pub fn read<'a>(
    elements: &Elements<'a, '_>,
    sheets: &'a [String],
    work: &mut Work,
) -> Result<Plain<'a>> {
    let mut sheet = Sheet::default();
    for text in sheets {
        sheet.read(text, work)?;
    }
    let mut notes = Notes {
        outside: sheet.missed.outside,
        parts: sheet.missed.parts,
        has_movement: sheet.missed.has_movement,
        ..Notes::default()
    };
    // Two elements can have the same name. The first one counts, as in a browser.
    let mut names = HashMap::new();
    if let Some(root) = elements.iter().next() {
        // A style sheet can stand in front of the drawing. `#` is for one inside of the file.
        let before = root.node.document().root().children();
        let styles = before
            .filter_map(|it| it.pi())
            .filter(|it| it.target == "xml-stylesheet");
        let outside = styles.filter(|it| it.value.is_some_and(|it| !it.contains(['#'])));
        notes.outside += outside.count() as u32;
    }
    let mut numbers = vec![None; elements.len()];
    let mut count = 0;
    for (index, element) in elements.iter().enumerate() {
        if let Some(name) = own(element.node, "id") {
            names.entry(name).or_insert(index);
        }
        if matches!(element.kind, Kind::Known(_)) {
            numbers[index] = Some(count);
            count += 1;
        }
        notes.look(elements, index);
    }
    let mut reader = Reader {
        elements,
        sheet,
        names,
        numbers,
        plain: Plain {
            elements: Vec::with_capacity(count),
            pictures: Vec::new(),
            fonts: WantedFonts::default(),
            words: String::new(),
            characters: BTreeMap::new(),
            not_shown: notes,
        },
        pictures: HashMap::new(),
        families: HashSet::new(),
        is_text: vec![false; elements.len()],
        values: vec![Names::default(); elements.len()],
        referred: HashSet::new(),
    };
    for index in 0..elements.len() {
        if let Kind::Known(name) = elements[index].kind {
            reader.element(index, name, work)?;
        } else if let Some(parent) = elements[index].parent {
            reader.values[index] = reader.values[parent].clone();
        }
    }
    let referred = std::mem::take(&mut reader.referred);
    let mut plain = reader.plain;
    for index in referred {
        plain.elements[index]
            .attributes
            .push(("id", name_of(index)));
    }
    plain.find_words();
    for (index, element) in elements.iter().enumerate() {
        if notes_have_words(elements, index) {
            work.pay(element.node.range().len())?;
            add_line(&mut plain.words, &words(element.node));
        }
    }
    Ok(plain)
}

/// The names of the new file. No other can be one of them.
fn name_of(index: usize) -> String {
    format!("n{index}")
}

impl Notes {
    fn look(&mut self, elements: &Elements, index: usize) {
        let element = &elements[index];
        match element.kind {
            Kind::Script => self.has_script = true,
            Kind::Movement => self.has_movement = true,
            Kind::Html => self.html += 1,
            Kind::Part if !has_other(elements, index) => self.parts += 1,
            Kind::Known(_) => {
                let mut attributes = element.node.attributes();
                self.has_script |= attributes.any(|it| {
                    let is_link = it.name() == "href";
                    is_link && starts_with(it.value().trim_ascii(), "javascript:")
                        || it.namespace().is_none() && starts_with(it.name(), "on")
                });
            }
            _ => {}
        }
    }
}

/// Whether another part is drawn in its place, because the file has a choice of several.
fn has_other(elements: &Elements, index: usize) -> bool {
    let parent = elements[index].parent;
    let is_choice = parent.is_some_and(|it| elements[it].kind == Kind::Known("switch"));
    is_choice && elements.children_of(parent) > 1
}

fn notes_have_words(elements: &Elements, index: usize) -> bool {
    elements[index].kind == Kind::Html
        || elements[index].kind == Kind::Part && !has_other(elements, index)
}

struct Reader<'e, 'a, 'input> {
    elements: &'e Elements<'a, 'input>,
    sheet: Sheet<'a>,
    names: HashMap<&'a str, usize>,
    /// The number of each element in the new file.
    numbers: Vec<Option<usize>>,
    plain: Plain<'a>,
    pictures: HashMap<&'a str, usize>,
    families: HashSet<String>,
    /// Whether the letters inside of each element are drawn.
    is_text: Vec<bool>,
    /// The names such as `--color` that each element knows.
    values: Vec<Names>,
    /// The elements of the new file that need a name.
    referred: HashSet<usize>,
}

impl<'a> Reader<'_, 'a, '_> {
    fn element(&mut self, index: usize, name: &'static str, work: &mut Work) -> Result<()> {
        let elements = self.elements;
        let element = &elements[index];
        let node = element.node;
        let parent = element.parent.and_then(|parent| self.numbers[parent]);
        let mut new = New {
            // The text of another element becomes a part of this one.
            name: if name == "tref" { "tspan" } else { name },
            parent,
            attributes: Vec::new(),
            styles: Vec::new(),
            children: Vec::new(),
            links: Vec::new(),
            copy: None,
            picture: None,
        };
        self.attributes(node, &mut new, work)?;
        self.styles(index, &mut new, work)?;
        self.link(node, name, &mut new, work)?;

        let is_in_text = element.parent.is_some_and(|parent| self.is_text[parent]);
        let is_part = is_in_text && matches!(name, "a" | "textPath" | "tspan");
        self.is_text[index] = name == "text" || is_part;
        let mut next = elements.first_child(index);
        for child in node.children() {
            work.pay(1)?;
            if child.is_text() && self.is_text[index] {
                let text = child.text().unwrap_or_default();
                work.pay(text.len())?;
                match new.children.last_mut() {
                    // There was a comment between them.
                    Some(Child::Text(before)) => before.push_str(text),
                    _ => new.children.push(Child::Text(text.to_owned())),
                }
            } else if child.is_element()
                && let Some(index) = next
            {
                next = elements[index].next;
                new.children.extend(self.numbers[index].map(Child::Element));
            }
        }
        self.plain.elements.push(new);
        Ok(())
    }

    fn attributes(&mut self, node: Node<'a, '_>, new: &mut New, work: &mut Work) -> Result<()> {
        for attribute in node.attributes() {
            let (name, value) = (attribute.name(), attribute.value());
            work.pay(50)?;
            if attribute.namespace() == Some(NS_XML_URI) && name == "space" {
                let is_kept = value == "preserve";
                set(
                    new,
                    "xml:space",
                    if is_kept { "preserve" } else { "default" },
                );
            }
            if attribute.namespace().is_some() {
                continue;
            }
            let known = |names: &[&'static str]| names.iter().copied().find(|it| *it == name);
            if let Some(name) = known(PATHS) {
                work.pay(value.len())?;
                if numbers::path(value).is_none() || !numbers::are_usual(value) && name == "points"
                {
                    return Err(too_large());
                }
                set(new, name, value);
            } else if let Some(name) = known(ATTRIBUTES) {
                if value.len() > LONGEST {
                    self.plain.not_shown.parts += 1;
                    continue;
                }
                work.pay(value.len())?;
                if !numbers::are_usual(value) {
                    return Err(too_large());
                }
                set(new, name, value);
            } else if let Some(name) = known(NAMES).filter(|_| value.len() <= LONGEST) {
                work.pay(value.len())?;
                set(new, name, value);
            }
        }
        Ok(())
    }

    /// Puts the values of all properties into the new element: those of its attributes, of the rules
    /// that fit it, and of its own style. The later ones win, and important ones over all others.
    fn styles(&mut self, index: usize, new: &mut New, work: &mut Work) -> Result<()> {
        let element = &self.elements[index];
        let node = element.node;
        let mut all: Vec<(Cow<str>, &str, Source)> = Vec::new();
        for attribute in node.attributes().filter(|it| it.namespace().is_none()) {
            all.push((
                attribute.name().into(),
                attribute.value(),
                Source::Attribute,
            ));
        }
        let declared;
        let own_text;
        let mut lists: Vec<&[Declaration]> = Vec::new();
        for rule in self.sheet.for_element(self.elements, index, work)? {
            work.pay(20 * rule.len())?;
            lists.push(rule);
        }
        if let Some(style) = own(node, "style") {
            own_text = without_comments(style, work)?;
            declared = declarations(&own_text, work)?;
            lists.push(&declared);
        }
        for is_important in [false, true] {
            let list = lists.iter().flat_map(|list| list.iter());
            for declaration in list.filter(|it| it.is_important == is_important) {
                // Shorthand properties expand into several entries before
                // the cascade chooses which ones to keep.
                let entries = match declaration.name {
                    "font" => 7,
                    "marker" => 3,
                    _ => 1,
                };
                work.pay(500 * entries + 10 * declaration.name.len() + declaration.value.len())?;
                add_all(declaration, &mut all);
            }
        }

        let parent = element.parent.map(|parent| self.values[parent].clone());
        let names = names(parent.unwrap_or_default(), &all, work)?;
        self.values[index] = names.clone();
        let mut done = HashSet::new();
        let mut wide_colors = HashSet::new();
        for (name, value, source) in all.iter().rev() {
            work.pay(100 + 4 * value.len())?;
            if name.starts_with("--") || done.contains(name.as_ref()) {
                continue;
            }
            let name = match name.as_ref() {
                "background" if new.parent.is_none() => "background-color",
                name => name,
            };
            let value = value.trim_ascii();
            if *source == Source::Style && self.size(name, value, &names, new, work)? {
                done.insert(name.to_owned());
                continue;
            }
            let Some(property) = property_of(name) else {
                let is_attribute = *source == Source::Attribute;
                let is_missed = value::is_missed(name, value, is_attribute);
                if is_missed && done.insert(name.to_owned()) {
                    self.plain.not_shown.parts += 1;
                }
                continue;
            };
            let is_attribute = *source == Source::Attribute;
            if is_attribute && property.is_only_in_styles && property.name != "image-rendering" {
                continue;
            }
            // Only the root has a ground that the library paints.
            if property.name == "background-color" && new.parent.is_some() {
                continue;
            }
            match self.property(property, value, &names, new, work)? {
                Answer::Understood => drop(done.insert(name.to_owned())),
                Answer::Outside => self.plain.not_shown.outside += 1,
                // A value without a word is a mistake, and browsers take the next one too.
                Answer::Unknown if value.is_empty() => {}
                Answer::Unknown if value.starts_with("color(display-p3") => {
                    wide_colors.insert(name);
                }
                Answer::Unknown => self.plain.not_shown.parts += 1,
            }
        }
        for name in wide_colors {
            self.plain.not_shown.parts += u32::from(!done.contains(name));
        }
        Ok(())
    }

    /// Another value can take the place of one that is not understood.
    fn property(
        &mut self,
        property: &'static Property,
        value: &str,
        names: &Names,
        new: &mut New,
        work: &mut Work,
    ) -> Result<Answer> {
        if value.len() > LONGEST {
            return Ok(Answer::Unknown);
        }
        let value = match value.to_ascii_lowercase().as_str() {
            "initial" => match value::first_value(property.name) {
                Some("") => return Ok(Answer::Understood),
                Some(value) => value,
                None => return Ok(Answer::Unknown),
            },
            // As if nothing said a value.
            "unset" | "revert" | "revert-layer" => return Ok(Answer::Understood),
            _ => value,
        };
        let Some(value) = resolved(value, names, work)? else {
            return Ok(Answer::Unknown);
        };
        if property.name == "filter" {
            return self.filter(&value, new);
        }
        if property.name == "transform" && value.eq_ignore_ascii_case("none") {
            return Ok(Answer::Understood);
        }
        if property.name == "display" && value.eq_ignore_ascii_case("none") {
            set(new, "display", "none");
            return Ok(Answer::Understood);
        }
        if property.name == "font-variant" && value.eq_ignore_ascii_case("small-caps")
            || property.name == "text-decoration"
                && value
                    .split_ascii_whitespace()
                    .any(|word| !matches!(word, "none" | "underline" | "overline" | "line-through"))
        {
            self.plain.not_shown.parts += 1;
        }
        let Some(value) = property.understand(&value) else {
            return Ok(Answer::Unknown);
        };
        let value = match value {
            Understood::Value(value) => value,
            Understood::Link(link, fallback) => match self.property_target(link, property.name) {
                Some(target) => {
                    self.referred.insert(target);
                    new.links.push((Spread::of(property.name), target));
                    let rest = fallback.map_or_else(String::new, |it| format!(" {it}"));
                    format!("url(#{}){rest}", name_of(target)).into()
                }
                None if link == Link::Outside => return Ok(Answer::Outside),
                None if matches!(property.name, "fill" | "stroke") => {
                    fallback.unwrap_or("none".into())
                }
                None => return Ok(Answer::Understood),
            },
        };
        match property.name {
            "white-space" => {
                let is_kept = matches!(value.as_ref(), "pre" | "pre-wrap" | "break-spaces");
                set(
                    new,
                    "xml:space",
                    if is_kept { "preserve" } else { "default" },
                );
            }
            "font-family" => {
                if !value.eq_ignore_ascii_case("inherit") {
                    self.family(&value);
                }
                set(new, property.name, &value);
            }
            _ => {
                if property.has_numbers() && !numbers::are_usual(&value) {
                    return Err(too_large());
                }
                if property.is_only_in_styles {
                    new.styles.push((property.name, value.into_owned()));
                } else {
                    set(new, property.name, &value);
                }
            }
        }
        Ok(Answer::Understood)
    }

    /// Decode a fragment only after the address is known to be local.
    fn named(&self, name: &str) -> Option<&usize> {
        if !name.contains('%') {
            return self.names.get(name);
        }
        let mut bytes = name.as_bytes().iter().copied();
        let mut decoded = Vec::with_capacity(name.len());
        while let Some(byte) = bytes.next() {
            decoded.push(if byte == b'%' {
                let high = char::from(bytes.next()?).to_digit(16)?;
                let low = char::from(bytes.next()?).to_digit(16)?;
                (16 * high + low) as u8
            } else {
                byte
            });
        }
        self.names.get(std::str::from_utf8(&decoded).ok()?)
    }

    fn property_target(&self, link: Link, property: &str) -> Option<usize> {
        let Link::Here(name) = link else {
            return None;
        };
        let index = *self.named(name)?;
        let Kind::Known(kind) = self.elements[index].kind else {
            return None;
        };
        let valid = match property {
            "mask" => kind == "mask",
            "clip-path" => kind == "clipPath",
            "fill" | "stroke" => matches!(kind, "pattern" | "linearGradient" | "radialGradient"),
            _ => kind == "marker",
        };
        if valid { self.numbers[index] } else { None }
    }

    fn is_filter(&self, link: Link) -> bool {
        let target = match link {
            Link::Here(name) => self.named(name),
            _ => None,
        };
        target.is_some_and(|target| self.elements[*target].kind == Kind::Known("filter"))
    }

    /// A list of links and functions, such as `url(#a) blur(2px)`.
    fn filter(&mut self, value: &str, new: &mut New) -> Result<Answer> {
        let mut all = Vec::new();
        let mut rest = value.trim_ascii();
        if matches!(rest, "none" | "inherit") {
            set(new, "filter", rest);
            return Ok(Answer::Understood);
        }
        while !rest.is_empty() {
            if let Some((link, after)) = Link::of_function(rest) {
                let Some(target) = self.target(link).filter(|_| self.is_filter(link)) else {
                    // With one that is not there, the others do nothing either.
                    return Ok(if link == Link::Outside {
                        Answer::Outside
                    } else {
                        Answer::Understood
                    });
                };
                self.referred.insert(target);
                new.links.push((Spread::Once, target));
                all.push(format!("url(#{})", name_of(target)));
                rest = after;
            } else {
                let end = value::end_of(rest, " \t\n\r").unwrap_or(rest.len());
                if !numbers::are_usual(&rest[..end]) {
                    return Err(too_large());
                }
                all.push(rest[..end].to_owned());
                rest = rest[end..].trim_ascii_start();
            }
        }
        let value = all.join(" ");
        if !value::is_filter(&value) {
            return Ok(Answer::Unknown);
        }
        set(new, "filter", &value);
        Ok(Answer::Understood)
    }

    /// The size and the place of a form can be in a style. Returns whether this was one.
    fn size(
        &mut self,
        name: &str,
        value: &str,
        names: &Names,
        new: &mut New,
        work: &mut Work,
    ) -> Result<bool> {
        let is_path = name == "d" && new.name == "path";
        let size = SIZES.iter().copied().find(|it| *it == name);
        // The size of the whole drawing depends on the page around it.
        if new.name == "use" && matches!(name, "width" | "height") {
            return Ok(true);
        }
        if !is_path && size.is_none()
            || (new.name == "svg" && new.parent.is_none())
            || matches!(new.name, "text" | "tspan")
        {
            return Ok(false);
        }
        let Some(value) = resolved(value, names, work)? else {
            self.plain.not_shown.parts += 1;
            return Ok(false);
        };
        if let Some(size) = size {
            if value == "auto" {
                return Ok(false);
            }
            if value.parse::<Length>().is_err() {
                self.plain.not_shown.parts += 1;
                return Ok(false);
            }
            if !numbers::are_usual(&value) {
                return Err(too_large());
            }
            set(new, size, &value);
        } else {
            let inside = value
                .strip_prefix("path(")
                .and_then(|it| it.strip_suffix(')'));
            let Some(inside) = inside.map(|it| it.trim_ascii().trim_matches(['"', '\''])) else {
                self.plain.not_shown.parts += u32::from(value != "none");
                return Ok(false);
            };
            if numbers::path(inside).is_none() {
                return Err(too_large());
            }
            set(new, "d", inside);
        }
        Ok(true)
    }

    fn family(&mut self, families: &str) {
        for family in families.split(',') {
            let family = family.trim_ascii().trim_matches(['"', '\'']).trim_ascii();
            if !family.is_empty() && !self.families.contains(family) {
                self.families.insert(family.to_owned());
                self.plain.fonts.families.push(family.to_owned());
            }
        }
    }

    /// The number of the element that a link names.
    fn target(&self, link: Link) -> Option<usize> {
        match link {
            Link::Here(name) => self.numbers[*self.named(name)?],
            _ => None,
        }
    }

    fn link(
        &mut self,
        node: Node<'a, '_>,
        name: &'static str,
        new: &mut New,
        work: &mut Work,
    ) -> Result<()> {
        // The one without a prefix is newer and wins.
        let address = |space: Option<&str>| {
            let mut attributes = node.attributes();
            let found = attributes.find(|it| it.name() == "href" && it.namespace() == space);
            found.map(|it| it.value())
        };
        let address = address(None).or_else(|| address(Some(XLINK)));
        let Some(address) = address.filter(|_| name != "a") else {
            return Ok(());
        };
        let link = Link::of(address);
        if name == "tref" {
            let target = match link {
                Link::Here(name) => self.named(name).copied(),
                _ => None,
            };
            if let Some(target) = target {
                let target = self.elements[target].node;
                // The library needs much more for each letter.
                work.pay(100 * target.range().len())?;
                let texts = target.descendants().filter(Node::is_text);
                let text: String = texts.filter_map(|text| text.text()).collect();
                new.children.push(Child::Text(text));
            }
            return Ok(());
        }
        match (link, name) {
            (Link::Data(address), "image" | "feImage") => {
                work.pay(address.len())?;
                let next = self.plain.pictures.len();
                let picture = *self.pictures.entry(address).or_insert(next);
                if picture == next {
                    self.plain.pictures.push(address);
                }
                new.picture = Some(picture);
            }
            // A picture of another element of this file.
            (Link::Here(_), "image") => self.plain.not_shown.parts += 1,
            (Link::Here(_), _) => {
                if let Some(target) = self.target(link) {
                    self.referred.insert(target);
                    set(new, "href", &format!("#{}", name_of(target)));
                    if name == "use" {
                        new.copy = Some(target);
                    } else {
                        new.links.push((Spread::Once, target));
                    }
                }
            }
            (Link::Outside | Link::Data(_), _) => self.plain.not_shown.outside += 1,
        }
        Ok(())
    }
}

enum Answer {
    Understood,
    Unknown,
    /// It needs another file.
    Outside,
}

#[derive(Clone, Copy, PartialEq)]
enum Source {
    Attribute,
    Style,
}

/// Adds a declaration, or several if it is a short form of them.
fn add_all<'d>(declaration: &Declaration<'d>, all: &mut Vec<(Cow<'d, str>, &'d str, Source)>) {
    let (name, value) = (declaration.name, declaration.value);
    let mut add = |name: &'d str, value: &'d str| all.push((name.into(), value, Source::Style));
    match name {
        "marker" => {
            for name in ["marker-start", "marker-mid", "marker-end"] {
                add(name, value);
            }
        }
        "font" => {
            let Ok(font) = FontShorthand::from_str(value) else {
                // It becomes a note.
                add("font-size", value);
                return;
            };
            add("font-style", font.font_style.unwrap_or("normal"));
            add("font-variant", font.font_variant.unwrap_or("normal"));
            add("font-weight", font.font_weight.unwrap_or("normal"));
            add("font-stretch", font.font_stretch.unwrap_or("normal"));
            add("font-kerning", "auto");
            add("font-size", font.font_size);
            add("font-family", font.font_family);
        }
        _ if name.starts_with("--") => add(name, value),
        // The names of properties can have large letters.
        _ => all.push((name.to_ascii_lowercase().into(), value, Source::Style)),
    }
}

/// The names such as `--color` of an element: its own ones, and those of its parent.
fn names(parent: Names, all: &[(Cow<str>, &str, Source)], work: &mut Work) -> Result<Names> {
    let own = || all.iter().filter(|(name, ..)| name.starts_with("--"));
    if own().next().is_none() {
        return Ok(parent);
    }
    work.pay(
        parent
            .iter()
            .map(|(name, value)| 500 + name.len() + value.len())
            .sum(),
    )?;
    let mut names = HashMap::clone(&parent);
    for (name, value, _) in own() {
        work.pay(name.len() + value.len())?;
        names.insert(name.clone().into_owned(), value.trim_ascii().to_owned());
    }
    Ok(names.into())
}

fn set(new: &mut New, name: &'static str, value: &str) {
    match new.attributes.iter_mut().find(|(it, _)| *it == name) {
        Some((_, old)) => value.clone_into(old),
        None => new.attributes.push((name, value.to_owned())),
    }
}

impl Plain<'_> {
    /// Finds the words that a person can see.
    fn find_words(&mut self) {
        let mut is_used = vec![false; self.elements.len()];
        for element in &self.elements {
            let links = element.links.iter().map(|(_, link)| *link);
            for used in links.chain(element.copy) {
                is_used[used] = true;
            }
        }
        let mut is_hidden = vec![false; self.elements.len()];
        let mut lines: Vec<String> = Vec::new();
        let mut line_of = vec![None; self.elements.len()];
        for (index, element) in self.elements.iter().enumerate() {
            let has = |name: &str, value: &str| {
                let mut attributes = element.attributes.iter();
                attributes.any(|(own, it)| *own == name && it == value)
            };
            let is_store = matches!(element.name, "defs" | "symbol");
            let parent = element.parent;
            is_hidden[index] = has("display", "none")
                || !is_used[index] && (is_store || parent.is_some_and(|parent| is_hidden[parent]));
            line_of[index] = parent.and_then(|parent| line_of[parent]);
            if element.name == "text" && line_of[index].is_none() && !is_hidden[index] {
                line_of[index] = Some(lines.len());
                lines.push(String::new());
            }
        }
        // The parts of a line in the order of the file.
        let mut open = vec![(0, 0)];
        while let Some((index, child)) = open.last_mut() {
            let element = &self.elements[*index];
            match element.children.get(*child) {
                Some(Child::Text(text)) => {
                    if let Some(line) = line_of[*index].filter(|_| !is_hidden[*index]) {
                        lines[line].push_str(text);
                    }
                    *child += 1;
                }
                Some(Child::Element(next)) => {
                    *child += 1;
                    open.push((*next, 0));
                }
                None => drop(open.pop()),
            }
        }
        for line in lines {
            let words = line.split_whitespace().collect::<Vec<_>>().join(" ");
            self.fonts.letters.extend(words.chars());
            for c in words.chars().filter(|c| !c.is_whitespace()) {
                *self.characters.entry(c).or_default() += 1;
            }
            add_line(&mut self.words, &words);
        }
    }
}

impl Notes {
    pub fn into_list(self) -> Vec<NotShown> {
        let count = |count: u32, kind: fn(u32) -> NotShown| (count > 0).then(|| kind(count));
        let all = [
            count(self.outside, |count| NotShown::Outside { count }),
            self.has_script.then_some(NotShown::Script),
            self.has_movement.then_some(NotShown::Movement),
            count(self.html, |count| NotShown::Html { count }),
            count(self.parts, |count| NotShown::Parts { count }),
        ];
        all.into_iter().flatten().collect()
    }
}

fn words(node: Node) -> String {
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
