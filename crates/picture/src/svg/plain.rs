//! Makes a plain drawing out of the file of a stranger.
//!
//! The library never sees the file itself. This has only elements, attributes and values that the
//! library knows, with names of our own. Style sheets are resolved, and comments, entities and
//! everything that nobody knows are gone. What a person can miss becomes a note.

use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use resvg::usvg::roxmltree::NS_XML_URI;
use svgtypes::{FontShorthand, Length};
use uturis_base::{NotShown, Result};

use super::drawing::{Child, New, Value, name_of};
use super::elements::{Attribute, Elements, Inside, Kind, XHTML, in_one_line};
use super::sheet::{Declaration, Sheet, declarations, without_comments};
use super::value::{self, Link, Property, Understood, property_of, resolved, starts_with};

use super::work::Work;
use super::{WantedFonts, numbers, too_large};

const XLINK: &str = "http://www.w3.org/1999/xlink";
const MATH: &str = "http://www.w3.org/1998/Math/MathML";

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
    "systemLanguage",
];
const MARKERS: [&str; 3] = ["marker-start", "marker-mid", "marker-end"];
/// The lines of a drawing.
const PATHS: &[&str] = &["d", "path", "points"];
/// These can be in a style too, and win over the attribute there.
const SIZES: &[&str] = &["cx", "cy", "height", "r", "rx", "ry", "width", "x", "y"];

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
    /// All characters of the texts in the new file.
    pub letters: BTreeSet<char>,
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
    for index in 0..elements.len() {
        if elements[index].kind != Kind::Style {
            continue;
        }
        let mut value = |name: &str| -> Result<&str> {
            let value = elements.value(index, name, work)?;
            Ok(value.unwrap_or_default().trim_ascii())
        };
        let (kind, media) = (value("type")?, value("media")?);
        let is_css = kind.is_empty() || kind.eq_ignore_ascii_case("text/css");
        if is_css && matches!(media, "" | "all" | "screen") {
            found.push(without_comments(&elements.text(index, work)?, work)?);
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
        outside: sheet.missed.outside + elements.sheets_outside,
        parts: sheet.missed.parts,
        has_movement: sheet.missed.has_movement,
        ..Notes::default()
    };
    // Two elements can have the same name. The first one counts, as in a browser.
    let mut names = HashMap::new();
    let mut numbers = vec![None; elements.len()];
    let mut count = 0;
    let mut has_marker = false;
    for index in 0..elements.len() {
        if let Some(name) = elements.value(index, "id", work)? {
            names.entry(name).or_insert(index);
        }
        match elements[index].kind {
            Kind::Known(name) => {
                numbers[index] = Some(count);
                count += 1;
                has_marker |= name == "marker";
            }
            Kind::Script => notes.has_script = true,
            Kind::Movement => notes.has_movement = true,
            _ => {}
        }
    }
    let choice = Choice::of(elements, work)?;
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
            letters: BTreeSet::new(),
            not_shown: notes,
        },
        pictures: HashMap::new(),
        families: HashSet::new(),
        is_text: vec![false; elements.len()],
        values: vec![Names::default(); elements.len()],
        has_marker,
    };
    let mut is_left_out = Vec::with_capacity(count);
    for index in 0..elements.len() {
        if let Kind::Known(name) = elements[index].kind {
            reader.element(index, name, work)?;
            is_left_out.push(choice.is_left_out[index]);
        } else if let Some(parent) = elements[index].parent {
            reader.values[index] = reader.values[parent].clone();
        }
    }
    let mut plain = reader.plain;
    let mut is_used = vec![false; plain.elements.len()];
    for element in &plain.elements {
        for target in element.targets(work)? {
            is_used[target] = true;
        }
    }
    for index in (0..is_used.len()).filter(|&index| is_used[index]) {
        plain.elements[index].set_text("id", &name_of(index), work)?;
    }
    plain.find_words(&is_used, &is_left_out, work)?;
    for (missed, instead) in choice.missed {
        let words = elements.words(missed, work)?;
        // Many programs write a text for a viewer without HTML. Often, it is cut.
        let is_same = match instead {
            None => false,
            Some(instead) => elements.words(instead, work)? == words,
        };
        if !is_same {
            work.keep(words.len())?;
            add_line(&mut plain.words, &words);
        }
        // Also a picture of the text is drawn, and not the HTML itself.
        let is_picture = instead.is_some_and(|it| elements[it].kind == Kind::Known("image"));
        if !is_same && !is_picture {
            match elements[missed].kind {
                Kind::Html => plain.not_shown.html += 1,
                _ => plain.not_shown.parts += 1,
            }
        }
    }
    Ok(plain)
}

/// What a `switch` and the conditions of the elements leave of a drawing.
struct Choice {
    is_left_out: Vec<bool>,
    /// The elements that a browser shows, and nothing here. With each, what is drawn in its place.
    missed: Vec<(usize, Option<usize>)>,
}

impl Choice {
    fn of(elements: &Elements, work: &mut Work) -> Result<Self> {
        let mut choice = Self {
            is_left_out: vec![false; elements.len()],
            missed: Vec::new(),
        };
        // For each `switch`, the part that a browser shows, and the one that the library draws.
        let mut wanted = HashMap::new();
        let mut drawn = HashMap::new();
        for index in 0..elements.len() {
            let element = &elements[index];
            let is_known = matches!(element.kind, Kind::Known(_));
            if !is_known && !matches!(element.kind, Kind::Html | Kind::Part) {
                continue;
            }
            let is_choice = |it: &usize| elements[*it].kind == Kind::Known("switch");
            let is_first = match element.parent.filter(is_choice) {
                _ if !fits(elements, index, work)? => false,
                None => true,
                Some(switch) => {
                    let first = *wanted.entry(switch).or_insert(index);
                    match is_known {
                        true => *drawn.entry(switch).or_insert(index) == index,
                        false => first == index,
                    }
                }
            };
            if is_known {
                choice.is_left_out[index] = !is_first;
            } else if is_first {
                choice.missed.push((index, None));
            }
        }
        for (missed, instead) in &mut choice.missed {
            let parent = elements[*missed].parent;
            *instead = parent.and_then(|parent| drawn.get(&parent).copied());
        }
        Ok(choice)
    }
}

/// Whether the conditions of an element are true. The features of old versions of SVG are always
/// there, as in a browser.
fn fits(elements: &Elements, index: usize, work: &mut Work) -> Result<bool> {
    let extensions = elements.value(index, "requiredExtensions", work)?;
    let languages = elements.value(index, "systemLanguage", work)?;
    let is_english = |it: &str| it.trim().split('-').next() == Some("en");
    Ok(extensions.is_none_or(is_html)
        && languages.is_none_or(|languages| languages.split(',').any(is_english)))
}

/// Whether these extensions of SVG are only those that each browser has.
fn is_html(extensions: &str) -> bool {
    let mut all = extensions.split_ascii_whitespace().peekable();
    all.peek().is_some() && all.all(|it| matches!(it, XHTML | MATH))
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
    has_marker: bool,
}

impl<'a> Reader<'_, 'a, '_> {
    fn element(&mut self, index: usize, name: &'static str, work: &mut Work) -> Result<()> {
        let elements = self.elements;
        let element = &elements[index];
        let parent = element.parent.and_then(|parent| self.numbers[parent]);
        // The text of another element becomes a part of this one.
        let new_name = if name == "tref" { "tspan" } else { name };
        let mut new = New::start(new_name, parent, work)?;
        let attributes = elements.attributes(index, work)?;
        self.attributes(&attributes, &mut new, work)?;
        self.styles(index, &attributes, &mut new, work)?;
        self.link(&attributes, name, &mut new, work)?;
        if self.has_marker && matches!(name, "circle" | "ellipse" | "rect") {
            // Browsers draw markers only on lines. The library draws them here too.
            for name in MARKERS {
                new.set_text(name, "none", work)?;
            }
        }

        let is_in_text = element.parent.is_some_and(|parent| self.is_text[parent]);
        let is_part = is_in_text && matches!(name, "a" | "textPath" | "tspan");
        self.is_text[index] = name == "text" || is_part;
        for part in elements.inside(index, work)? {
            match part {
                Inside::Text(text) if self.is_text[index] => new.add_text(text, work)?,
                Inside::Text(_) => {}
                Inside::Element(child) => {
                    if let Some(child) = self.numbers[child] {
                        new.add_child(child, work)?;
                    }
                }
            }
        }
        self.plain.elements.push(new);
        Ok(())
    }

    fn attributes(&mut self, all: &[Attribute], new: &mut New, work: &mut Work) -> Result<()> {
        for &Attribute { space, name, value } in all {
            if space == Some(NS_XML_URI) && name == "space" {
                new.set_text("xml:space", kept(value == "preserve"), work)?;
            }
            let is_script = name == "href" && starts_with(value.trim_ascii(), "javascript:")
                || space.is_none() && starts_with(name, "on");
            self.plain.not_shown.has_script |= is_script;
            if space.is_some() {
                continue;
            }
            let known = |names: &[&'static str]| names.iter().copied().find(|it| *it == name);
            if let Some(name) = known(PATHS) {
                work.pay(value.len())?;
                if numbers::path(value).is_none() || !numbers::are_usual(value) && name == "points"
                {
                    return Err(too_large());
                }
                new.set_text(name, value, work)?;
            } else if let Some(name) = known(ATTRIBUTES) {
                if value.len() > LONGEST {
                    self.plain.not_shown.parts += 1;
                    continue;
                }
                work.pay(value.len())?;
                if !numbers::are_usual(value) {
                    return Err(too_large());
                }
                new.set_text(name, value, work)?;
            } else if let Some(name) = known(NAMES).filter(|_| value.len() <= LONGEST) {
                // The library does not know that these are there.
                if name != "requiredExtensions" || !is_html(value) {
                    new.set_text(name, value, work)?;
                }
            }
        }
        Ok(())
    }

    /// Puts the values of all properties into the new element: those of its attributes, of the rules
    /// that fit it, and of its own style. The later ones win, and important ones over all others.
    fn styles(
        &mut self,
        index: usize,
        attributes: &[Attribute],
        new: &mut New,
        work: &mut Work,
    ) -> Result<()> {
        let mut all: Vec<(Cow<str>, &str, Source)> = Vec::new();
        for it in attributes.iter().filter(|it| it.space.is_none()) {
            all.push((it.name.into(), it.value, Source::Attribute));
        }
        let declared;
        let own_text;
        let mut lists = self.sheet.for_element(self.elements, index, work)?;
        let own = attributes
            .iter()
            .find(|it| it.space.is_none() && it.name == "style");
        let rules = lists.len();
        if let Some(style) = own {
            own_text = without_comments(style.value, work)?;
            declared = declarations(&own_text, work)?;
            lists.push((0, &declared));
        }
        let mut order: Vec<_> = (0..lists.len()).collect();
        for is_important in [false, true] {
            if is_important {
                // Then the first layer wins, and the style of the element itself over all.
                order.sort_by_key(|&list| (list == rules, Reverse(lists[list].0)));
            }
            for &list in &order {
                for declaration in lists[list].1 {
                    if declaration.is_important == is_important {
                        add_all(declaration, Source::Style(list), &mut all);
                    }
                }
            }
        }

        let parent = self.elements[index].parent;
        let parent = parent.map(|parent| self.values[parent].clone());
        let names = names(parent.unwrap_or_default(), &all, work)?;
        self.values[index] = names.clone();
        let mut done = HashSet::new();
        // Values that nobody here knows, until there is another one from the same place.
        let mut unknown: Vec<(&str, Source)> = Vec::new();
        // The color and the form of a line under the text.
        let mut line_looks = Vec::new();
        for (name, value, source) in all.iter().rev() {
            work.pay(100)?;
            let (source, name) = (*source, value::usual_name(name));
            if name.starts_with("--") || done.contains(name) {
                continue;
            }
            let value = value.trim_ascii();
            if source != Source::Attribute && self.size(name, value, &names, new, work)? {
                done.insert(name);
                continue;
            }
            let is_attribute = source == Source::Attribute;
            let Some(property) = property_of(name) else {
                if value::LINES.contains(&name) && done.insert(name) {
                    line_looks.push(value);
                }
                if value::is_missed(name, value, is_attribute) && done.insert(name) {
                    self.plain.not_shown.parts += 1;
                }
                continue;
            };
            if is_attribute && property.is_only_in_styles && property.name != "image-rendering" {
                continue;
            }
            // Only the root has a ground that the library paints.
            if property.name == "background-color" && new.parent().is_some() {
                continue;
            }
            match self.property(property, value, &names, new, work)? {
                Answer::Understood => {
                    done.insert(name);
                    // Programs write `fill:red;fill:color(…)`, so that each viewer finds one.
                    work.pay(unknown.len())?;
                    unknown.retain(|it| *it != (name, source));
                }
                Answer::Outside => self.plain.not_shown.outside += 1,
                // A value without a word is a mistake, and browsers take the next one too.
                Answer::Unknown if value.is_empty() => {}
                Answer::Unknown => unknown.push((name, source)),
            }
        }
        self.plain.not_shown.parts += unknown.len() as u32;
        if !line_looks.is_empty()
            && let Some(Value::Text(line)) = new.value("text-decoration", work)?
            && line != "none"
        {
            // Drawing programs also write the color of the text itself.
            let paint = new.value("fill", work)?;
            let is_same = |it: &str| match paint {
                Some(Value::Text(paint)) => paint == it,
                Some(_) => false,
                None => matches!(it, "#000" | "#000000" | "black"),
            };
            let others = line_looks
                .iter()
                .filter(|it| !value::is_usual_line(it) && !is_same(it));
            self.plain.not_shown.parts += others.count() as u32;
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
        work.pay(4 * value.len())?;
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
        let known = |name: &str| names.get(name).map(String::as_str);
        let Some(value) = resolved(value, known, work)? else {
            return Ok(Answer::Unknown);
        };
        if let Cow::Owned(value) = &value {
            work.pay(4 * value.len())?;
        }
        if property.name == "filter" {
            return self.filter(&value, new, work);
        }
        let Some(value) = property.understand(&value) else {
            return Ok(Answer::Unknown);
        };
        let value = match value {
            Understood::Value(value) => value,
            Understood::InPart(value) => {
                self.plain.not_shown.parts += 1;
                value
            }
            Understood::Nothing => return Ok(Answer::Understood),
            Understood::Context(word) => {
                new.set(property.name, Value::Context(word), work)?;
                return Ok(Answer::Understood);
            }
            Understood::Link(link, fallback) => match self.target_for(property.name, link) {
                Some(target) => {
                    let rest = fallback.map_or_else(String::new, |it| format!(" {it}"));
                    let links = vec![(target, rest)];
                    let before = String::new();
                    new.set(property.name, Value::Links { before, links }, work)?;
                    return Ok(Answer::Understood);
                }
                None if link == Link::Outside => return Ok(Answer::Outside),
                None if matches!(property.name, "fill" | "stroke") => {
                    fallback.unwrap_or("none".into())
                }
                None => return Ok(Answer::Understood),
            },
        };
        if property.has_numbers() && !numbers::are_usual(&value) {
            return Err(too_large());
        }
        match property.name {
            "white-space" => {
                let is_kept = matches!(value.as_ref(), "pre" | "pre-wrap" | "break-spaces");
                new.set_text("xml:space", kept(is_kept), work)?;
            }
            name if property.is_only_in_styles => {
                new.set_style(name, Value::Text(value.into_owned()), work)?;
            }
            name => {
                if name == "font-family" {
                    self.family(&value, work)?;
                }
                new.set(name, Value::Text(value.into_owned()), work)?;
            }
        }
        Ok(Answer::Understood)
    }

    /// A list of links and functions, such as `url(#a) blur(2px)`.
    fn filter(&mut self, value: &str, new: &mut New, work: &mut Work) -> Result<Answer> {
        let mut rest = value.trim_ascii();
        if matches!(rest, "none" | "inherit") {
            new.set_text("filter", rest, work)?;
            return Ok(Answer::Understood);
        }
        let mut before = String::new();
        let mut links: Vec<(usize, String)> = Vec::new();
        while !rest.is_empty() {
            if let Some((link, after)) = Link::of_function(rest) {
                let Some(target) = self.target_for("filter", link) else {
                    // With one that is not there, the others do nothing either.
                    return Ok(if link == Link::Outside {
                        Answer::Outside
                    } else {
                        Answer::Understood
                    });
                };
                links.push((target, " ".into()));
                rest = after;
            } else {
                let end = value::end_of(rest, " \t\n\r").unwrap_or(rest.len());
                if !numbers::are_usual(&rest[..end]) {
                    return Err(too_large());
                }
                let texts = links.last_mut().map_or(&mut before, |(_, text)| text);
                texts.push_str(&rest[..end]);
                texts.push(' ');
                rest = rest[end..].trim_ascii_start();
            }
        }
        let value = Value::Links { before, links };
        if !value::is_filter(value.to_text().trim_ascii_end()) {
            return Ok(Answer::Unknown);
        }
        new.set("filter", value, work)?;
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
        let is_path = name == "d" && new.name() == "path";
        let size = SIZES.iter().copied().find(|it| *it == name);
        let is_side = matches!(name, "height" | "width");
        let has_size = match new.name() {
            // The size of the whole drawing depends on the page around it.
            "svg" => new.parent().is_some(),
            "text" | "tspan" => false,
            "use" => !is_side,
            _ => true,
        };
        if !is_path && size.is_none() || !has_size {
            return Ok(false);
        }
        work.pay(4 * value.len())?;
        let known = |name: &str| names.get(name).map(String::as_str);
        let Some(value) = resolved(value, known, work)? else {
            self.plain.not_shown.parts += 1;
            return Ok(false);
        };
        work.pay(4 * value.len())?;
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
            new.set_text(size, &value, work)?;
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
            new.set_text("d", inside, work)?;
        }
        Ok(true)
    }

    fn family(&mut self, families: &str, work: &mut Work) -> Result<()> {
        for family in families.split(',') {
            let family = family.trim_ascii().trim_matches(['"', '\'']).trim_ascii();
            if !matches!(family, "" | "inherit") && !self.families.contains(family) {
                work.keep(2 * (size_of::<String>() + family.len()))?;
                self.families.insert(family.to_owned());
                self.plain.fonts.families.push(family.to_owned());
            }
        }
        Ok(())
    }

    /// The element that a link names.
    fn named(&self, link: Link) -> Option<usize> {
        let Link::Here(name) = link else {
            return None;
        };
        let decoded = || self.names.get(decoded(name)?.as_str()).copied();
        self.names.get(name).copied().or_else(decoded)
    }

    /// The number of the element in the new file.
    fn target(&self, link: Link) -> Option<usize> {
        self.numbers[self.named(link)?]
    }

    /// The same, if this property can use such an element. A browser draws a form without a mask if
    /// the name is the one of a circle.
    fn target_for(&self, property: &str, link: Link) -> Option<usize> {
        let named = self.named(link)?;
        let Kind::Known(name) = self.elements[named].kind else {
            return None;
        };
        let can_use = match property {
            "clip-path" => name == "clipPath",
            "fill" | "stroke" => matches!(name, "linearGradient" | "pattern" | "radialGradient"),
            _ if MARKERS.contains(&property) => name == "marker",
            _ => name == property,
        };
        self.numbers[named].filter(|_| can_use)
    }

    fn link(
        &mut self,
        attributes: &[Attribute<'a>],
        name: &'static str,
        new: &mut New,
        work: &mut Work,
    ) -> Result<()> {
        // The one without a prefix is newer and wins.
        let address = |space: Option<&str>| {
            let mut attributes = attributes.iter();
            let found = attributes.find(|it| it.name == "href" && it.space == space);
            found.map(|it| it.value)
        };
        let address = address(None).or_else(|| address(Some(XLINK)));
        let Some(address) = address.filter(|_| name != "a") else {
            return Ok(());
        };
        let link = Link::of(address);
        if name == "tref" {
            if let Some(target) = self.named(link) {
                new.add_text(&self.elements.text(target, work)?, work)?;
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
                new.show_picture(picture);
            }
            // A picture of another element of this file.
            (Link::Here(_), "image") => self.plain.not_shown.parts += 1,
            (Link::Here(_), _) => {
                if let Some(target) = self.target(link) {
                    new.set("href", Value::Address(target), work)?;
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
    /// The number of the rule, or of the style of the element itself.
    Style(usize),
}

/// The value of `xml:space`.
fn kept(is_kept: bool) -> &'static str {
    if is_kept { "preserve" } else { "default" }
}

/// A name with signs such as `%20`, as an address has them. Nothing if it has none.
fn decoded(name: &str) -> Option<String> {
    let (before, _) = name.split_once('%')?;
    let mut bytes = before.as_bytes().to_vec();
    let mut rest = &name.as_bytes()[before.len()..];
    while let Some((&byte, after)) = rest.split_first() {
        let digit = |at: usize| char::from(*after.get(at)?).to_digit(16);
        if byte == b'%'
            && let (Some(high), Some(low)) = (digit(0), digit(1))
        {
            bytes.push((high * 16 + low) as u8);
            rest = &after[2..];
        } else {
            bytes.push(byte);
            rest = after;
        }
    }
    String::from_utf8(bytes).ok()
}

/// Adds a declaration, or several if it is a short form of them.
fn add_all<'d>(
    declaration: &Declaration<'d>,
    source: Source,
    all: &mut Vec<(Cow<'d, str>, &'d str, Source)>,
) {
    let (name, value) = (declaration.name, declaration.value);
    let mut add = |name: &'d str, value: &'d str| all.push((name.into(), value, source));
    match name {
        "marker" => {
            for name in MARKERS {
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
        _ => all.push((name.to_ascii_lowercase().into(), value, source)),
    }
}

/// The names such as `--color` of an element: its own ones, and those of its parent.
fn names(parent: Names, all: &[(Cow<str>, &str, Source)], work: &mut Work) -> Result<Names> {
    /// The bytes of an entry, without its letters.
    const NAME: usize = 100;
    let own = || all.iter().filter(|(name, ..)| name.starts_with("--"));
    if own().next().is_none() {
        return Ok(parent);
    }
    let mut names = HashMap::new();
    let inherited = parent
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()));
    let own = own().map(|(name, value, _)| (name.as_ref(), value.trim_ascii()));
    for (name, value) in inherited.chain(own) {
        work.keep(NAME + name.len() + value.len())?;
        names.insert(name.to_owned(), value.to_owned());
    }
    Ok(names.into())
}

impl Plain<'_> {
    /// Finds the words that a person can see.
    fn find_words(
        &mut self,
        is_used: &[bool],
        is_left_out: &[bool],
        work: &mut Work,
    ) -> Result<()> {
        let mut is_hidden = vec![false; self.elements.len()];
        let mut lines: Vec<String> = Vec::new();
        let mut line_of = vec![None; self.elements.len()];
        for (index, element) in self.elements.iter().enumerate() {
            let is_store = matches!(element.name(), "defs" | "symbol");
            let parent = element.parent();
            let has_no_place =
                is_store || is_left_out[index] || parent.is_some_and(|parent| is_hidden[parent]);
            is_hidden[index] =
                element.has("display", "none", work)? || !is_used[index] && has_no_place;
            line_of[index] = parent.and_then(|parent| line_of[parent]);
            if element.name() == "text" && line_of[index].is_none() && !is_hidden[index] {
                line_of[index] = Some(lines.len());
                lines.push(String::new());
            }
        }
        // The parts of a line in the order of the file.
        let mut open = vec![self.elements[0].children(work)?.iter()];
        let mut inside = vec![0];
        while let (Some(children), Some(&index)) = (open.last_mut(), inside.last()) {
            match children.next() {
                Some(Child::Text(text)) => {
                    work.pay(text.len())?;
                    self.letters.extend(text.chars());
                    if let Some(line) = line_of[index].filter(|_| !is_hidden[index]) {
                        lines[line].push_str(text);
                    }
                }
                Some(Child::Element(next)) => {
                    open.push(self.elements[*next].children(work)?.iter());
                    inside.push(*next);
                }
                None => {
                    open.pop();
                    inside.pop();
                }
            }
        }
        for line in lines {
            let words = in_one_line(&line);
            work.keep(words.len())?;
            self.fonts.letters.extend(words.chars());
            for c in words.chars().filter(|c| !c.is_whitespace()) {
                *self.characters.entry(c).or_default() += 1;
            }
            add_line(&mut self.words, &words);
        }
        Ok(())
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

pub fn add_line(text: &mut String, line: &str) {
    if !line.is_empty() {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(line);
    }
}
