//! Reads style sheets, and finds the rules for an element.
//!
//! The library has a reader of its own, which knows less, says nothing about the rest, and can try
//! a selector for ever. So it never sees a style sheet.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use uturis_base::Result;

use super::elements::Elements;
use super::value::{Link, end_of, starts_with};
use super::work::Work;

/// Rules inside of `@media` inside of others.
const DEEPEST: u32 = 5;

/// All rules of a drawing.
#[derive(Default)]
pub struct Sheet<'a> {
    rules: Vec<Rule<'a>>,
    /// The selectors that can fit an element, by their last part.
    by_end: HashMap<End<'a>, Vec<usize>>,
    /// The names of `@layer`, in the order of the file.
    layers: Vec<&'a str>,
    pub missed: Missed,
}

/// What a style sheet has and nobody will see.
#[derive(Default)]
pub struct Missed {
    pub outside: u32,
    pub parts: u32,
    pub has_movement: bool,
}

struct Rule<'a> {
    layer: Layer,
    selector: Selector<'a>,
    declarations: Rc<[Declaration<'a>]>,
}

/// The place of a `@layer` among the others. The later one wins, and what is in none of them wins
/// over all.
type Layer = usize;

const NO_LAYER: Layer = usize::MAX;

#[derive(Clone, Debug, PartialEq)]
pub struct Declaration<'a> {
    pub name: &'a str,
    pub value: &'a str,
    pub is_important: bool,
}

/// What the last part of a selector asks for first.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum End<'a> {
    All,
    Name(&'a str),
    Class(&'a str),
    Id(&'a str),
}

/// A selector, with its last part first.
struct Selector<'a> {
    last: Part<'a>,
    /// Each with its place, as seen from the part before it in this list.
    others: Vec<(Place, Part<'a>)>,
    weight: Weight,
}

/// How many names, classes and elements a selector has. The larger one wins.
type Weight = [u32; 3];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    Parent,
    AnyParent,
    Before,
    AnyBefore,
}

/// `rect.a:first-child` and similar.
#[derive(Default)]
struct Part<'a> {
    element: Option<&'a str>,
    conditions: Vec<Condition<'a>>,
}

enum Condition<'a> {
    Class(&'a str),
    Id(&'a str),
    Attribute(&'a str, Test, &'a str),
    /// The place among the children of the parent: each `every`-th one, from `first` on.
    Child {
        every: i64,
        first: i64,
        is_from_the_end: bool,
    },
    Only,
    Root,
    Not(Vec<Part<'a>>),
    Any(Vec<Part<'a>>),
    /// The same, but it does not count for the weight.
    Where(Vec<Part<'a>>),
    /// `:hover` and others that a picture never has.
    Never,
}

#[derive(Clone, Copy)]
enum Test {
    IsThere,
    Is,
    HasWord,
    IsOrBeginsWithDash,
    Begins,
    Ends,
    Contains,
}

/// The text without comments. A comment without an end takes the rest.
pub fn without_comments(text: &str, work: &mut Work) -> Result<String> {
    work.pay(text.len())?;
    let mut clean = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(['"', '\'', '/']) {
        let (before, from) = rest.split_at(at);
        clean.push_str(before);
        if let Some(comment) = from.strip_prefix("/*") {
            // As in CSS, two words around a comment stay two words.
            clean.push(' ');
            rest = comment.split_once("*/").map_or("", |(_, after)| after);
        } else if let Some(after) = from.strip_prefix('/') {
            clean.push('/');
            rest = after;
        } else {
            let quote = &from[..1];
            let inside = from[1..].split_once(quote).map_or(&from[1..], |(it, _)| it);
            let end = (1 + inside.len() + 1).min(from.len());
            clean.push_str(&from[..end]);
            rest = &from[end..];
        }
    }
    clean.push_str(rest);
    Ok(clean)
}

/// The parts of `name: value; name: value`.
pub fn declarations<'a>(text: &'a str, work: &mut Work) -> Result<Vec<Declaration<'a>>> {
    work.pay(text.len())?;
    let mut found = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let end = end_of(rest, ";").unwrap_or(rest.len());
        let declaration = &rest[..end];
        rest = rest.get(end + 1..).unwrap_or_default();
        let Some((name, value)) = declaration.split_once(':') else {
            continue;
        };
        let value = value.trim_ascii();
        let (value, is_important) = match value.rsplit_once('!') {
            Some((value, mark)) if mark.trim_ascii().eq_ignore_ascii_case("important") => {
                (value.trim_ascii_end(), true)
            }
            _ => (value, false),
        };
        // It takes 40 bytes, and is looked at several times.
        work.pay(100)?;
        found.push(Declaration {
            name: name.trim_ascii(),
            value,
            is_important,
        });
    }
    Ok(found)
}

impl<'a> Sheet<'a> {
    /// Adds the rules of one `style` element, whose text has no comments any more.
    pub fn read(&mut self, text: &'a str, work: &mut Work) -> Result<()> {
        self.block(text, 0, NO_LAYER, work)
    }

    fn block(&mut self, text: &'a str, level: u32, layer: Layer, work: &mut Work) -> Result<()> {
        // Each level reads its text again.
        work.pay(text.len())?;
        let mut rest = next_rule(text);
        while !rest.is_empty() {
            if let Some(rule) = rest.strip_prefix('@') {
                let end = end_of(rule, ";{").unwrap_or(rule.len());
                let (before, after) = rule.split_at(end);
                if let Some(block) = after.strip_prefix('{') {
                    let end = end_of(block, "}").unwrap_or(block.len());
                    self.at_rule(before, &block[..end], level, layer, work)?;
                    rest = block.get(end + 1..).unwrap_or_default();
                } else {
                    self.missed.outside += u32::from(starts_with(before, "import"));
                    if let Some(names) = before.strip_prefix("layer") {
                        for name in names.split(',') {
                            self.layer(name.trim_ascii(), work)?;
                        }
                    }
                    rest = after.get(1..).unwrap_or_default();
                }
            } else {
                let Some(start) = end_of(rest, "{") else {
                    break;
                };
                let block = &rest[start + 1..];
                let end = end_of(block, "}").unwrap_or(block.len());
                self.rule(&rest[..start], &block[..end], layer, work)?;
                rest = block.get(end + 1..).unwrap_or_default();
            }
            rest = next_rule(rest);
        }
        Ok(())
    }

    /// The place of the layer with this name. One without a name is a new one.
    fn layer(&mut self, name: &'a str, work: &mut Work) -> Result<Layer> {
        work.pay(self.layers.len() * (1 + name.len() / 16))?;
        let old = self.layers.iter().position(|it| *it == name);
        if let Some(old) = old.filter(|_| !name.is_empty()) {
            return Ok(old);
        }
        work.keep(size_of::<&str>())?;
        self.layers.push(name);
        Ok(self.layers.len() - 1)
    }

    fn at_rule(
        &mut self,
        before: &'a str,
        block: &'a str,
        level: u32,
        layer: Layer,
        work: &mut Work,
    ) -> Result<()> {
        let end = before.find(|c: char| c.is_ascii_whitespace() || c == '(');
        let (name, condition) = before.split_at(end.unwrap_or(before.len()));
        match name.trim_start_matches("-webkit-") {
            "media" if level < DEEPEST => match fits_media(condition) {
                Some(true) => self.block(block, level + 1, layer, work)?,
                Some(false) => {}
                None => self.missed.parts += 1,
            },
            "layer" if level < DEEPEST => {
                // One inside of another one counts as a part of that.
                let layer = match layer {
                    NO_LAYER => self.layer(condition.trim_ascii(), work)?,
                    outer => outer,
                };
                self.block(block, level + 1, layer, work)?;
            }
            "font-face" => {
                let source = block
                    .find("url(")
                    .and_then(|at| Link::of_function(&block[at..]));
                match source {
                    Some((Link::Data(_), _)) => self.missed.parts += 1,
                    Some(_) => self.missed.outside += 1,
                    // A font of the computer.
                    None => {}
                }
            }
            "keyframes" => self.missed.has_movement = true,
            // They say nothing about how something looks here.
            "charset" | "namespace" | "page" | "property" | "counter-style" => {}
            _ => self.missed.parts += 1,
        }
        Ok(())
    }

    fn rule(
        &mut self,
        selectors: &'a str,
        block: &'a str,
        layer: Layer,
        work: &mut Work,
    ) -> Result<()> {
        work.pay(selectors.len())?;
        let mut declarations = declarations(block, work)?;
        // A rule inside of a rule. Nothing here reads these.
        let has_block = |it: &Declaration| {
            !it.name.starts_with("--") && (it.name.contains('{') || it.value.contains('{'))
        };
        self.missed.parts += u32::from(declarations.iter().any(has_block));
        declarations.retain(|it| !has_block(it));
        work.keep(declarations.len() * size_of::<Declaration>())?;
        let declarations: Rc<[_]> = declarations.into();
        if declarations.is_empty() {
            return Ok(());
        }
        let mut rest = selectors;
        loop {
            let end = end_of(rest, ",");
            let selector = &rest[..end.unwrap_or(rest.len())];
            match Selector::read(selector.trim_ascii(), work)? {
                Some(selector) => {
                    let index = self.rules.len();
                    let end = self.by_end.entry(selector.last.end()).or_default();
                    end.push(index);
                    self.rules.push(Rule {
                        layer,
                        selector,
                        declarations: declarations.clone(),
                    });
                }
                None => self.missed.parts += 1,
            }
            match end {
                Some(end) => rest = &rest[end + 1..],
                None => return Ok(()),
            }
        }
    }

    /// The rules for this element with their layers, the one that wins last. Important declarations
    /// have to come behind all others, and win in the opposite order of the layers.
    pub fn for_element(
        &self,
        elements: &Elements<'a, '_>,
        element: usize,
        work: &mut Work,
    ) -> Result<Vec<(Layer, &[Declaration<'a>])>> {
        if self.rules.is_empty() {
            return Ok(Vec::new());
        }
        let name = elements.name(element);
        work.pay(name.len())?;
        let mut ends = vec![End::All, End::Name(name)];
        ends.extend(elements.value(element, "id", work)?.map(End::Id));
        let classes = elements.value(element, "class", work)?.unwrap_or_default();
        // A class that is there twice counts once.
        let classes: HashSet<_> = classes.split_ascii_whitespace().collect();
        ends.extend(classes.into_iter().map(End::Class));

        let mut found = Vec::new();
        for index in ends.iter().filter_map(|end| self.by_end.get(end)).flatten() {
            work.pay(20)?;
            let rule = &self.rules[*index];
            if rule.selector.fits(elements, element, work)? {
                found.push((rule.layer, rule.selector.weight, *index));
            }
        }
        found.sort_unstable();
        let mut rules = Vec::with_capacity(found.len());
        for (layer, _, index) in found {
            let declarations = &self.rules[index].declarations;
            work.pay(20 * declarations.len())?;
            rules.push((layer, declarations.as_ref()));
        }
        Ok(rules)
    }
}

/// The text from the next rule on. Old files hide their rules in a comment of XML, and CSS knows its
/// two marks.
fn next_rule(text: &str) -> &str {
    let mut rest = text;
    loop {
        let next =
            rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || matches!(c, ';' | '}'));
        let next = next
            .strip_prefix("<!--")
            .or_else(|| next.strip_prefix("-->"))
            .unwrap_or(next);
        if next.len() == rest.len() {
            return next;
        }
        rest = next;
    }
}

/// Whether the rules of a `@media` are for a picture on a screen, in light colors. Nothing if this
/// depends on something else.
fn fits_media(condition: &str) -> Option<bool> {
    let mut is_known = false;
    for query in condition.split(',') {
        let query = query.trim_ascii().to_ascii_lowercase();
        let query: String = query.split_ascii_whitespace().collect::<Vec<_>>().join(" ");
        match query.as_str() {
            ""
            | "all"
            | "screen"
            | "only screen"
            | "(prefers-color-scheme: light)"
            | "(prefers-color-scheme:light)"
            | "screen and (prefers-color-scheme: light)"
            | "(prefers-reduced-motion: reduce)"
            | "(prefers-reduced-motion:reduce)" => {
                return Some(true);
            }
            "print"
            | "speech"
            | "(prefers-color-scheme: dark)"
            | "(prefers-color-scheme:dark)"
            | "screen and (prefers-color-scheme: dark)"
            | "(prefers-contrast: more)"
            | "(forced-colors: active)" => is_known = true,
            _ => return None,
        }
    }
    is_known.then_some(false)
}

impl<'a> Selector<'a> {
    /// Nothing if it has something that is not known here.
    fn read(text: &'a str, work: &mut Work) -> Result<Option<Self>> {
        // A letter can become a condition of 30 bytes.
        work.keep(size_of::<Self>() + 30 * text.len())?;
        let mut parts = Vec::new();
        let mut rest = text;
        let mut place = Place::AnyParent;
        loop {
            let Some((part, after)) = Part::read(rest, 0) else {
                return Ok(None);
            };
            parts.push((place, part));
            let next = after.trim_ascii_start();
            if next.is_empty() {
                break;
            }
            place = match next.as_bytes()[0] {
                b'>' => Place::Parent,
                b'+' => Place::Before,
                b'~' => Place::AnyBefore,
                _ if next.len() < after.len() => Place::AnyParent,
                _ => return Ok(None),
            };
            rest = match place {
                Place::AnyParent => next,
                _ => next[1..].trim_ascii_start(),
            };
        }
        let mut weight = [0; 3];
        for (_, part) in &parts {
            part.add_to(&mut weight);
        }
        // From the last part to the first one. Then each place belongs to the part before it.
        let places: Vec<_> = parts.iter().map(|(place, _)| *place).collect();
        let mut parts = parts.into_iter().map(|(_, part)| part).rev();
        let Some(last) = parts.next() else {
            return Ok(None);
        };
        Ok(Some(Self {
            last,
            others: places.into_iter().skip(1).rev().zip(parts).collect(),
            weight,
        }))
    }

    /// It goes from the element to its parents and to the ones before it, with all that fit so far.
    /// So it looks at each of them at most once for each part.
    fn fits(&self, elements: &Elements, element: usize, work: &mut Work) -> Result<bool> {
        if !self.last.fits(elements, element, work)? {
            return Ok(false);
        }
        let mut fitting = vec![element];
        for (place, part) in &self.others {
            let mut next = Vec::new();
            let mut seen = HashSet::new();
            for from in fitting {
                let mut at = from;
                loop {
                    let to = match place {
                        Place::Parent | Place::AnyParent => elements[at].parent,
                        Place::Before | Place::AnyBefore => elements[at].before,
                    };
                    let Some(to) = to.filter(|to| seen.insert(*to)) else {
                        break;
                    };
                    work.pay(40)?;
                    if part.fits(elements, to, work)? {
                        next.push(to);
                    }
                    if matches!(place, Place::Parent | Place::Before) {
                        break;
                    }
                    at = to;
                }
            }
            if next.is_empty() {
                return Ok(false);
            }
            fitting = next;
        }
        Ok(true)
    }
}

impl<'a> Part<'a> {
    /// The part at the start of this text, and what is behind it.
    fn read(text: &'a str, level: u32) -> Option<(Self, &'a str)> {
        let mut part = Self::default();
        let (name, mut rest) = split_name(text);
        if let Some(after) = rest.strip_prefix('*').filter(|_| name.is_empty()) {
            rest = after;
        } else if !name.is_empty() {
            part.element = Some(name);
        } else if !rest.starts_with(['.', '#', '[', ':']) {
            return None;
        }
        loop {
            let Some(sign) = rest.bytes().next() else {
                return Some((part, rest));
            };
            // Behind a letter of another alphabet, there is no sign that is known.
            let after = rest.get(1..)?;
            let (condition, after) = match sign {
                b'.' => {
                    let (name, after) = split_name(after);
                    (Condition::Class(name), after)
                }
                b'#' => {
                    let (name, after) = split_name(after);
                    (Condition::Id(name), after)
                }
                b'[' => {
                    let end = end_of(after, "]")?;
                    (Condition::attribute(&after[..end])?, &after[end + 1..])
                }
                b':' => Condition::state(after, level)?,
                b if b.is_ascii_whitespace() || matches!(b, b'>' | b'+' | b'~') => {
                    return Some((part, rest));
                }
                _ => return None,
            };
            if matches!(condition, Condition::Class("") | Condition::Id("")) {
                return None;
            }
            part.conditions.push(condition);
            rest = after;
        }
    }

    fn end(&self) -> End<'a> {
        let mut end = self.element.map_or(End::All, End::Name);
        for condition in &self.conditions {
            match *condition {
                Condition::Id(name) => return End::Id(name),
                Condition::Class(name) => end = End::Class(name),
                _ => {}
            }
        }
        end
    }

    fn add_to(&self, weight: &mut Weight) {
        weight[2] += u32::from(self.element.is_some());
        for condition in &self.conditions {
            match condition {
                Condition::Id(_) => weight[0] += 1,
                Condition::Not(parts) | Condition::Any(parts) => {
                    let heaviest = parts.iter().map(|part| {
                        let mut weight = [0; 3];
                        part.add_to(&mut weight);
                        weight
                    });
                    let heaviest = heaviest.max().unwrap_or_default();
                    for (all, own) in weight.iter_mut().zip(heaviest) {
                        *all += own;
                    }
                }
                Condition::Where(_) => {}
                _ => weight[1] += 1,
            }
        }
    }

    fn fits(&self, elements: &Elements, at: usize, work: &mut Work) -> Result<bool> {
        work.pay(10)?;
        let element = &elements[at];
        if let Some(name) = self.element {
            work.pay(name.len() / 16)?;
            if name != elements.name(at) {
                return Ok(false);
            }
        }
        for condition in &self.conditions {
            work.pay(10)?;
            let mut value = |name: &str| elements.value(at, name, work);
            let is_true = match condition {
                Condition::Class(name) => value("class")?
                    .is_some_and(|it| it.split_ascii_whitespace().any(|it| it == *name)),
                Condition::Id(name) => value("id")? == Some(name),
                Condition::Attribute(name, test, wanted) => {
                    value(name)?.is_some_and(|value| test.is_true(value, wanted))
                }
                Condition::Child {
                    every,
                    first,
                    is_from_the_end,
                } => {
                    let place = if *is_from_the_end {
                        elements.children_of(element.parent) - element.place + 1
                    } else {
                        element.place
                    };
                    let steps = place as i64 - first;
                    match *every {
                        0 => steps == 0,
                        every => steps % every == 0 && steps / every >= 0,
                    }
                }
                Condition::Only => elements.children_of(element.parent) == 1,
                Condition::Root => element.parent.is_none(),
                Condition::Not(parts) | Condition::Any(parts) | Condition::Where(parts) => {
                    let mut has_one = false;
                    for part in parts {
                        has_one |= part.fits(elements, at, work)?;
                    }
                    has_one != matches!(condition, Condition::Not(_))
                }
                Condition::Never => false,
            };
            if !is_true {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

impl<'a> Condition<'a> {
    /// The inside of `[name^='value']`.
    fn attribute(text: &'a str) -> Option<Self> {
        let (name, rest) = split_name(text.trim_ascii());
        if name.is_empty() {
            return None;
        }
        let rest = rest.trim_ascii_start();
        if rest.is_empty() {
            return Some(Self::Attribute(name, Test::IsThere, ""));
        }
        let (sign, value) = rest.split_once('=')?;
        let test = match sign {
            "" => Test::Is,
            "~" => Test::HasWord,
            "|" => Test::IsOrBeginsWithDash,
            "^" => Test::Begins,
            "$" => Test::Ends,
            "*" => Test::Contains,
            _ => return None,
        };
        let value = value.trim_ascii();
        let inside = ['"', '\''].iter().find_map(|&quote| {
            let inside = value.strip_prefix(quote)?;
            inside.strip_suffix(quote)
        });
        let value = match inside {
            Some(inside) => inside,
            None if split_name(value).1.is_empty() => value,
            None => return None,
        };
        Some(Self::Attribute(name, test, value))
    }

    /// The text behind a colon.
    fn state(text: &'a str, level: u32) -> Option<(Self, &'a str)> {
        // Two colons are for things that no picture has, such as `::before`.
        let is_double = text.starts_with(':');
        let (name, rest) = split_name(text.trim_start_matches(':'));
        let (inside, rest) = match rest.strip_prefix('(') {
            Some(after) => {
                let end = end_of(after, ")")?;
                (Some(after[..end].trim_ascii()), &after[end + 1..])
            }
            None => (None, rest),
        };
        let child = |every, first, is_from_the_end| Self::Child {
            every,
            first,
            is_from_the_end,
        };
        let condition = match (name, inside) {
            _ if is_double => Self::Never,
            ("first-child", None) => child(0, 1, false),
            ("last-child", None) => child(0, 1, true),
            ("only-child", None) => Self::Only,
            ("root", None) => Self::Root,
            ("nth-child" | "nth-last-child", Some(inside)) => {
                let (every, first) = steps(inside)?;
                child(every, first, name == "nth-last-child")
            }
            ("not", Some(inside)) => Self::Not(parts(inside, level)?),
            ("is", Some(inside)) => Self::Any(parts(inside, level)?),
            ("where", Some(inside)) => Self::Where(parts(inside, level)?),
            (
                "hover" | "focus" | "focus-within" | "focus-visible" | "active" | "visited"
                | "target" | "checked" | "disabled" | "before" | "after" | "first-line"
                | "first-letter" | "selection",
                None,
            ) => Self::Never,
            _ => return None,
        };
        Some((condition, rest))
    }
}

/// The list inside of `:not(…)`. Each has only one part.
fn parts(text: &str, level: u32) -> Option<Vec<Part<'_>>> {
    if level >= DEEPEST {
        return None;
    }
    let mut found = Vec::new();
    let mut rest = text;
    loop {
        let end = end_of(rest, ",");
        let (part, after) = Part::read(rest[..end.unwrap_or(rest.len())].trim_ascii(), level + 1)?;
        if !after.is_empty() {
            return None;
        }
        found.push(part);
        match end {
            Some(end) => rest = &rest[end + 1..],
            None => return Some(found),
        }
    }
}

/// `2n+1`, `odd`, `3` and similar: each how many, and which one is the first.
fn steps(text: &str) -> Option<(i64, i64)> {
    let text: String = text.split_ascii_whitespace().collect();
    match text.to_ascii_lowercase().as_str() {
        "odd" => Some((2, 1)),
        "even" => Some((2, 0)),
        text => {
            let number = |text: &str| text.trim_start_matches('+').parse::<i32>().ok();
            let Some((every, first)) = text.split_once('n') else {
                return Some((0, number(text)?.into()));
            };
            let every = match every {
                "" | "+" => 1,
                "-" => -1,
                every => number(every)?,
            };
            let first = if first.is_empty() { 0 } else { number(first)? };
            Some((every.into(), first.into()))
        }
    }
}

impl Test {
    fn is_true(self, value: &str, wanted: &str) -> bool {
        match self {
            Self::IsThere => true,
            Self::Is => value == wanted,
            Self::HasWord => value.split_ascii_whitespace().any(|word| word == wanted),
            Self::IsOrBeginsWithDash => {
                let rest = value.strip_prefix(wanted);
                rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
            }
            Self::Begins => !wanted.is_empty() && value.starts_with(wanted),
            Self::Ends => !wanted.is_empty() && value.ends_with(wanted),
            Self::Contains => !wanted.is_empty() && value.contains(wanted),
        }
    }
}

/// A name at the start of a text, and what is behind it. An escaped sign is not known here, so the
/// name ends in front of it.
fn split_name(text: &str) -> (&str, &str) {
    let is_name = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_') || !c.is_ascii();
    let end = text.find(|c: char| !is_name(c)).unwrap_or(text.len());
    text.split_at(end)
}
