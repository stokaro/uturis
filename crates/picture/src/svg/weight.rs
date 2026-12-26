//! Counts what it costs to read a drawing, before the library gets it.
//!
//! The library makes a copy of an element for each `use`, and of a mask, a pattern or a marker for
//! each element that has one. It also copies the values of a style sheet into each element. A copy
//! can have copies, so a small file can need more than any memory holds.

use std::collections::HashMap;

use resvg::usvg::roxmltree::{Document, Node, NodeId};
use uturis_base::Result;

use super::scan::{DEEPEST, too_deep, too_large, words};
use super::{MOST_STEPS, numbers, too_long};

/// The steps, see [`MOST_STEPS`]. The numbers come from measurements. The library also needs about
/// 1 KB for an element, and as many bytes as a value has letters. So this limits the memory too.
const ELEMENT: f64 = 6_000.0;
const LETTER_OF_A_TEXT: f64 = 10_000.0;
/// The library puts the letters of one text in order, and the time grows with their square.
const SQUARE_OF_A_TEXT: f64 = 2.5;
const LETTER_OF_A_VALUE: f64 = 10.0;
/// Each copy of a picture inside of the file is decoded again.
const LETTER_OF_A_PICTURE: f64 = 0.6;
/// One of the curves that the library makes of an arc.
const CURVE: f64 = 100.0;
/// Each rule of a style sheet is compared with each element.
const COMPARISON: f64 = 50.0;

/// No drawing within the other limits has so many references.
const MOST_LOOKS: usize = 1_000_000;

/// The longest name of a property is shorter.
const NAME: usize = 100;

/// An error if the library would need too long to read the file.
pub fn check(document: &Document, styles: &str) -> Result<()> {
    let mut names = HashMap::<_, Vec<_>>::new();
    for node in document.root_element().descendants() {
        if let Some(name) = node.attribute("id") {
            names.entry(name).or_default().push(node);
        }
    }
    let mut weights = Weights {
        names,
        rules: Rules::of(styles),
        known: HashMap::new(),
        looks: 0,
    };
    let all = weights.of(document.root_element(), 0)?;
    let steps = all.steps + weights.rules.count * all.elements * COMPARISON;
    if steps > MOST_STEPS {
        return Err(too_long(Some(steps)));
    }
    Ok(())
}

/// An element with everything inside of it, and with all copies.
#[derive(Clone, Copy, Default)]
struct Weight {
    steps: f64,
    /// Only with the copies of `use`. Each of them can get a color or a marker from the outside.
    elements: f64,
    /// Those of all lines. Each of them can have a marker.
    points: f64,
}

/// How many copies of a thing an element needs that names it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Spread {
    /// One, such as a mask.
    Once,
    /// One for each element inside of it, because they inherit the property.
    Elements,
    /// One for each point of their lines too.
    Points,
}

struct Weights<'a, 'input> {
    /// Two elements can have the same name. The library takes the first one for a `use`, and the last
    /// one for the others.
    names: HashMap<&'a str, Vec<Node<'a, 'input>>>,
    rules: Rules<'a>,
    /// `None` while the element is counted. A file that copies itself comes back to it.
    known: HashMap<NodeId, Option<Weight>>,
    /// How many elements were looked up by a name.
    looks: usize,
}

impl<'a, 'input> Weights<'a, 'input> {
    fn of(&mut self, node: Node<'a, 'input>, level: u32) -> Result<Weight> {
        if level > DEEPEST {
            return Err(too_deep());
        }
        let own = Weight {
            steps: ELEMENT,
            elements: 1.0,
            points: 0.0,
        };
        match self.known.get(&node.id()) {
            Some(Some(weight)) => return Ok(*weight),
            // The library ends such a circle.
            Some(None) => return Ok(own),
            None => {}
        }
        self.known.insert(node.id(), None);

        let mut weight = own;
        let mut wanted = Vec::new();
        let element = node.tag_name().name();
        match element {
            "circle" | "ellipse" | "rect" => weight.steps += 16.0 * CURVE,
            "text" => {
                let letters = words(node).chars().count() as f64;
                weight.steps += letters * LETTER_OF_A_TEXT + letters.powi(2) * SQUARE_OF_A_TEXT;
            }
            _ => {}
        }
        for attribute in node.attributes() {
            let (name, value) = (attribute.name(), attribute.value());
            if name == "href" {
                weight.steps += value.len() as f64 * LETTER_OF_A_PICTURE;
                // A gradient can take its colors from another one.
                if let Some(target) = without_spaces(value).strip_prefix('#') {
                    let target = target.split(' ').next().unwrap_or_default();
                    let target = self.of_name(target, level + 1)?;
                    weight.steps += target.steps;
                    if element == "use" {
                        weight.elements += target.elements;
                        weight.points += target.points;
                    }
                }
                continue;
            }
            weight.steps += value.len() as f64 * LETTER_OF_A_VALUE;
            match name {
                "d" => {
                    let path = numbers::path(value).ok_or_else(too_large)?;
                    weight.points += path.points;
                    weight.steps += path.curves * CURVE;
                }
                "points" => {
                    // At most, because a number can begin without a space before it.
                    let starts = value.matches([' ', ',', '\n', '\t', '\r', '-', '+', '.']);
                    weight.points += (starts.count() + 1) as f64 / 2.0;
                }
                "style" => wanted.extend(references(value)),
                _ => wanted.extend(references(value).map(|(_, target)| (spread(name), target))),
            }
        }
        for rule in self.rules.for_element(node) {
            weight.steps += rule.letters * LETTER_OF_A_VALUE;
            wanted.extend(&rule.wanted);
        }
        for child in node.children().filter(Node::is_element) {
            let child = self.of(child, level + 1)?;
            weight.steps += child.steps;
            weight.elements += child.elements;
            weight.points += child.points;
        }
        for (spread, target) in wanted {
            let copies = match spread {
                Spread::Once => 1.0,
                Spread::Elements => weight.elements,
                Spread::Points => weight.elements + weight.points,
            };
            weight.steps += self.of_name(target, level + 1)?.steps * copies;
        }
        self.known.insert(node.id(), Some(weight));
        Ok(weight)
    }

    /// The largest numbers of all elements with this name, or nothing if there is none.
    fn of_name(&mut self, name: &str, level: u32) -> Result<Weight> {
        let mut most = Weight::default();
        let count = self.names.get(name).map_or(0, Vec::len);
        self.looks += count;
        if self.looks > MOST_LOOKS {
            return Err(too_long(None));
        }
        for index in 0..count {
            let node = self.names[name][index];
            let weight = self.of(node, level)?;
            most.steps = most.steps.max(weight.steps);
            most.elements = most.elements.max(weight.elements);
            most.points = most.points.max(weight.points);
        }
        Ok(most)
    }
}

fn spread(property: &str) -> Spread {
    let has = |name| property.contains(name);
    if has("marker") && !has("marker-start") && !has("marker-end") {
        Spread::Points
    } else if has("mask") || has("clip-path") || has("filter") {
        Spread::Once
    } else {
        Spread::Elements
    }
}

/// The names in `url(#name)`, and how many copies the property before them needs. A name ends where it
/// ends for the library, because a name can have a space of another language at its end.
fn references(text: &str) -> impl Iterator<Item = (Spread, &str)> {
    text.match_indices("url(").filter_map(|(at, start)| {
        let rest = without_spaces(&text[at + start.len()..]);
        let name = match rest.chars().next()? {
            quote @ ('"' | '\'') => {
                let name = without_spaces(&rest[1..]).strip_prefix('#')?;
                name.split(quote).next()?.trim_end()
            }
            _ => rest.strip_prefix('#')?.split([' ', ')']).next()?,
        };

        let mut start = at.saturating_sub(NAME);
        while !text.is_char_boundary(start) {
            start += 1;
        }
        let before = &text[start..at];
        let property = before
            .rfind([';', '{'])
            .map_or(before, |at| &before[at + 1..]);
        // Without a name, the most copies count.
        let spread = property
            .split_once(':')
            .map_or(Spread::Points, |it| spread(it.0));
        Some((spread, name))
    })
}

/// The library goes over these at the start of a name, and over no others.
fn without_spaces(text: &str) -> &str {
    text.trim_start_matches([' ', '\t', '\n', '\r'])
}

/// The rules of all style sheets, by the last part of their selectors. The parts before it can only
/// make a rule fit fewer elements.
struct Rules<'a> {
    count: f64,
    by_end: HashMap<End<'a>, Rule<'a>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum End<'a> {
    /// It can fit each element.
    All,
    Element(&'a str),
    Class(&'a str),
    Id(&'a str),
}

#[derive(Default)]
struct Rule<'a> {
    /// The length of all values.
    letters: f64,
    wanted: Vec<(Spread, &'a str)>,
}

impl<'a> Rules<'a> {
    fn of(styles: &'a str) -> Self {
        let mut rules = Self {
            count: styles.matches(['{', ',']).count() as f64,
            by_end: HashMap::new(),
        };
        if has_hidden_braces(styles) {
            rules.add(End::All, styles);
            return rules;
        }
        for rule in styles.split('}') {
            match rule.rsplit_once('{') {
                Some((selectors, values)) => {
                    for selector in selectors.split(',') {
                        rules.add(End::of(selector), values);
                    }
                }
                None => rules.add(End::All, rule),
            }
        }
        rules
    }

    fn add(&mut self, end: End<'a>, values: &'a str) {
        let rule = self.by_end.entry(end).or_default();
        rule.letters += values.trim().len() as f64;
        rule.wanted.extend(references(values));
    }

    /// The rules that can be for this element. They can also be for others.
    fn for_element(&self, node: Node<'a, '_>) -> impl Iterator<Item = &Rule<'a>> {
        let classes = node.attribute("class").unwrap_or_default();
        let ends = [End::All, End::Element(node.tag_name().name())];
        let ends = ends.into_iter().chain(node.attribute("id").map(End::Id));
        let ends = ends.chain(classes.split_whitespace().map(End::Class));
        ends.filter_map(|end| self.by_end.get(&end))
    }
}

impl<'a> End<'a> {
    fn of(selector: &'a str) -> Self {
        // Brackets, escapes, namespaces and comments.
        if selector.contains(['(', '\\', '|', '/']) {
            return Self::All;
        }
        let mut parts = selector.split(|c: char| c.is_whitespace() || matches!(c, '>' | '+' | '~'));
        let last = parts.rfind(|part| !part.is_empty()).unwrap_or_default();
        let last = last.split([':', '[']).next().unwrap_or_default();
        let until_next = |name: &'a str| name.split(['.', '#']).next().unwrap_or_default();
        if let Some((_, class)) = last.split_once('.') {
            Self::Class(until_next(class))
        } else if let Some((_, id)) = last.split_once('#') {
            Self::Id(until_next(id))
        } else if matches!(last, "" | "*") {
            Self::All
        } else {
            Self::Element(last)
        }
    }
}

/// Whether a style sheet has braces in comments or in quotation marks. Then nobody can say easily
/// where a rule ends.
fn has_hidden_braces(styles: &str) -> bool {
    let mut rest = styles;
    while let Some(at) = rest.find(['"', '\'', '/']) {
        let text = &rest[at..];
        let (sign, text) = text.split_at(1);
        let (end, text) = match (sign, text.strip_prefix('*')) {
            ("/", None) => {
                rest = text;
                continue;
            }
            ("/", Some(text)) => ("*/", text),
            _ => (sign, text),
        };
        let Some((inside, after)) = text.split_once(end) else {
            return true;
        };
        if inside.contains(['{', '}']) {
            return true;
        }
        rest = after;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_end_of_a_selector_says_which_elements_it_can_fit() {
        for (selector, end) in [
            ("rect", End::Element("rect")),
            (" g > rect:first-child ", End::Element("rect")),
            (".a", End::Class("a")),
            ("g rect.a.b", End::Class("a")),
            ("rect#c.a", End::Class("a")),
            ("rect.a#c", End::Class("a")),
            ("#c", End::Id("c")),
            ("rect#c:hover", End::Id("c")),
            ("*", End::All),
            ("[id=c]", End::All),
            (":first-child", End::All),
            ("g:not(.a", End::All),
            ("svg|rect", End::All),
            ("rect/**/", End::All),
            ("r\\65 ct", End::All),
            ("", End::All),
        ] {
            assert_eq!(End::of(selector), end, "{selector}");
        }
    }

    #[test]
    fn braces_that_are_no_braces_are_found() {
        for style in [
            "",
            ".a{fill:red}",
            ".a{font-family:'b'}/* c */",
            "a/b{c:\"it's\"}",
        ] {
            assert!(!has_hidden_braces(style), "{style}");
        }
        for style in [
            ".a{b:'}'}",
            ".a{b:\"{\"}",
            "/* .a{b:c} */",
            ".a{b:'c}",
            "/* c",
        ] {
            assert!(has_hidden_braces(style), "{style}");
        }
    }

    #[test]
    fn a_reference_knows_how_many_copies_it_needs() {
        let found = |text: &'static str| references(text).collect::<Vec<_>>();
        assert_eq!(
            found("fill:url(#a);mask: url( '#b' );marker:url(\"#c\")"),
            [
                (Spread::Elements, "a"),
                (Spread::Once, "b"),
                (Spread::Points, "c")
            ]
        );
        assert_eq!(found("marker-end:url(#a)"), [(Spread::Elements, "a")]);
        assert_eq!(found("url(#a;b)"), [(Spread::Points, "a;b")]);
        for (name, wanted) in [
            ("#a ", "a"),
            ("#a\u{2003}", "a\u{2003}"),
            ("#a\n", "a\n"),
            ("'#a\u{2003}'", "a"),
            ("\t\" #a'b\"", "a'b"),
        ] {
            assert_eq!(
                found(format!("mask:url({name})").leak()),
                [(Spread::Once, wanted)]
            );
        }
        assert_eq!(found("fill:url(a.svg#b)"), []);
    }
}
