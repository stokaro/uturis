//! Counts what it costs the library to read a plain drawing.
//!
//! The library cannot be stopped, and it does not say what it needs. So this has one number for each
//! of its loops that can be longer than the file. The [decision record] has the table: each loop,
//! what makes it long, and what limits it.
//!
//! [decision record]: https://github.com/stokaro/uturis/blob/main/docs/svg.md

use uturis_base::Result;

use super::elements::DEEPEST;
use super::plain::{Child, New, Plain};
use super::work::Work;
use super::{MOST_STEPS, numbers, too_deep, too_large, too_long};

/// The steps, see [`MOST_STEPS`]. The numbers come from measurements. The library also needs about
/// 1 KB for an element, and up to 8 bytes for a letter. So this limits the memory too.
const ELEMENT: f64 = 6_000.0;
/// One of a gradient or of a filter. The library reads it again for each form that uses it.
const SMALL_ELEMENT: f64 = 1_000.0;
/// For each property, the library looks at all attributes of an element and of its parents.
const LOOK_AT_AN_ATTRIBUTE: f64 = 100.0;
/// A value that is inherited is read again for each element.
const LETTER_OF_A_VALUE: f64 = 10.0;
const LETTER_OF_A_PATH: f64 = 10.0;
/// One of the curves that an arc or a round form becomes.
const CURVE: f64 = 100.0;
/// Its form is looked up in the font, and becomes lines.
const LETTER_OF_A_TEXT: f64 = 10_000.0;
/// The whole text is put together again for each part with a style of its own.
const LETTER_FOR_A_SPAN: f64 = 250.0;
/// The letters of one text are searched one after the other.
const PAIR_OF_LETTERS: f64 = 2.5;
/// For each letter on a path, the library goes along the whole path.
const POINT_FOR_A_LETTER: f64 = 1.0;
/// Each gradient, pattern, mask, clip path and filter is compared with all that were there before.
const PAIR_OF_LINKS: f64 = 0.5;
/// Each step of a filter searches the results of those before it.
const PAIR_OF_FILTER_STEPS: f64 = 50.0;

/// An element with everything inside of it, and with all copies.
#[derive(Clone, Copy, Default)]
struct Weight {
    steps: f64,
    /// Each of them reads the values again that it inherits.
    elements: f64,
    /// Those of all lines. Each of them can have a marker.
    points: f64,
    /// The gradients, patterns, masks, clip paths and filters that are used.
    links: f64,
    letters: f64,
    /// The parts of a text between two elements.
    spans: f64,
}

/// How many copies of a thing an element needs that refers to it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Spread {
    /// One, such as a mask.
    Once,
    /// One for each element inside of it, because they inherit the property.
    Elements,
    /// One for each point of their lines.
    Points,
}

impl Spread {
    pub fn of(property: &str) -> Self {
        match property {
            "marker-mid" => Self::Points,
            "clip-path" | "filter" | "mask" => Self::Once,
            _ => Self::Elements,
        }
    }
}

/// An error if the library would need too long to read this drawing. Also removes each reference that
/// leads back to where it is, because the library follows some of them to its deepest level.
pub fn check(plain: &mut Plain, work: &mut Work) -> Result<()> {
    // A marker can import a pattern through the paint of its host. The
    // same marker then has a different cost at every use.
    let mut context = false;
    let mut linked_paint = false;
    for element in &plain.elements {
        work.pay(100)?;
        for (name, value) in &element.attributes {
            if matches!(*name, "fill" | "stroke") {
                context |= matches!(value.as_str(), "context-fill" | "context-stroke");
                linked_paint |= value.starts_with("url(");
            }
        }
    }
    if context && linked_paint {
        return Err(too_long(None));
    }
    let mut scale = Scale {
        work,
        elements: &plain.elements,
        known: vec![Known::New; plain.elements.len()],
        circles: Vec::new(),
    };
    // First what is drawn, in the order of the library. The rest needs only its place in the memory.
    let mut all = scale.of(0, 0)?;
    for index in 0..plain.elements.len() {
        if matches!(scale.known[index], Known::New) {
            all.steps += scale.of(index, 0)?.steps;
        }
    }
    let circles = scale.circles;
    if all.steps + all.links.powi(2) * PAIR_OF_LINKS > MOST_STEPS {
        return Err(too_long(Some(all.steps)));
    }
    // What a file means that shows itself inside of itself, nobody knows.
    plain.not_shown.parts += circles.len() as u32;
    for (element, target) in circles {
        plain.elements[element].forget(target);
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum Known {
    New,
    /// It is counted at this moment.
    Open,
    Done(Weight),
}

struct Scale<'a> {
    work: &'a mut Work,
    elements: &'a [New],
    known: Vec<Known>,
    /// An element, and the one that it refers to, although it is a part of that.
    circles: Vec<(usize, usize)>,
}

/// Whether the library draws it only where something refers to it.
fn is_store(name: &str) -> bool {
    matches!(
        name,
        "clipPath"
            | "defs"
            | "filter"
            | "linearGradient"
            | "marker"
            | "mask"
            | "pattern"
            | "radialGradient"
            | "symbol"
    )
}

impl Scale<'_> {
    /// `level` counts the elements and the references on the way here.
    fn of(&mut self, index: usize, level: u32) -> Result<Weight> {
        if level > DEEPEST {
            return Err(too_deep());
        }
        self.work.pay(200)?;
        match self.known[index] {
            Known::Done(weight) => return Ok(weight),
            Known::Open => return Err(too_deep()),
            Known::New => self.known[index] = Known::Open,
        }
        let element = &self.elements[index];
        let is_small = matches!(element.name, "stop") || element.name.starts_with("fe");
        let mut weight = Weight {
            steps: if is_small { SMALL_ELEMENT } else { ELEMENT },
            elements: 1.0,
            ..Weight::default()
        };
        if matches!(element.name, "circle" | "ellipse" | "rect") {
            weight.steps += 16.0 * CURVE;
            weight.points += 16.0;
        }
        // The values that each element inside can read again.
        let mut letters = 0;
        for (name, value) in element.attributes.iter().chain(&element.styles) {
            match *name {
                "d" | "path" => {
                    let path = numbers::path(value).ok_or_else(too_large)?;
                    weight.points += path.points + path.curves;
                    weight.steps += path.curves * CURVE + value.len() as f64 * LETTER_OF_A_PATH;
                }
                "points" => {
                    // At most, because a number can begin without a space before it.
                    let starts = value.matches([' ', ',', '\n', '\t', '\r', '-', '+', '.']);
                    weight.points += (starts.count() + 1) as f64 / 2.0;
                    weight.steps += value.len() as f64 * LETTER_OF_A_PATH;
                }
                _ => letters += value.len(),
            }
            if *name == "filter" {
                // Each function in the list becomes a filter.
                weight.links += value.matches('(').count() as f64;
            }
        }
        for child in &element.children {
            match child {
                Child::Text(text) => {
                    weight.letters += text.chars().count() as f64;
                    weight.spans += 1.0;
                }
                Child::Element(child) => {
                    let is_store = is_store(self.elements[*child].name);
                    if is_store {
                        // It is drawn only where another element refers to it.
                        continue;
                    }
                    let child = self.of(*child, level + 1)?;
                    weight.steps += child.steps;
                    weight.elements += child.elements;
                    weight.points += child.points;
                    weight.links += child.links;
                    weight.letters += child.letters;
                    weight.spans += child.spans;
                }
            }
        }
        if let Some(copy) = element.copy
            && let Some(copy) = self.target(index, copy, level)?
        {
            weight.steps += copy.steps;
            weight.elements += copy.elements;
            weight.points += copy.points;
            weight.links += copy.links;
        }
        if element.name == "text" {
            weight.steps += weight.letters
                * (LETTER_OF_A_TEXT
                    + weight.spans * LETTER_FOR_A_SPAN
                    + weight.letters * PAIR_OF_LETTERS);
            (weight.letters, weight.spans) = (0.0, 0.0);
        }
        if element.name == "filter" {
            weight.steps += (element.children.len() as f64).powi(2) * PAIR_OF_FILTER_STEPS;
        }
        let attributes = (element.attributes.len() + element.styles.len() + 1) as f64;
        weight.steps += weight.elements
            * (attributes * LOOK_AT_AN_ATTRIBUTE + letters as f64 * LETTER_OF_A_VALUE);
        // Something that is used at another place inherits from the elements around it all the same.
        let mut around = is_store(element.name).then_some(element.parent).flatten();
        let mut links: Vec<_> = element.links.iter().map(|link| (index, *link)).collect();
        while let Some(parent) = around {
            let element = &self.elements[parent];
            self.work
                .pay(100 + 50 * element.attributes.len() + 200 * element.links.len())?;
            let letters: usize = element
                .attributes
                .iter()
                .map(|(_, value)| value.len())
                .sum();
            let attributes = element.attributes.len() as f64;
            weight.steps += weight.elements
                * (attributes * LOOK_AT_AN_ATTRIBUTE + letters as f64 * LETTER_OF_A_VALUE);
            let inherited = element
                .links
                .iter()
                .filter(|(spread, _)| *spread != Spread::Once);
            links.extend(inherited.map(|link| (parent, *link)));
            around = element.parent;
        }
        for (from, (spread, target)) in links {
            self.work.pay(200)?;
            let Some(target) = self.target(from, target, level)? else {
                continue;
            };
            let copies = match spread {
                Spread::Once => 1.0,
                Spread::Elements => weight.elements,
                Spread::Points => weight.points,
            };
            if element.name == "textPath" {
                weight.steps += weight.letters * target.points * POINT_FOR_A_LETTER;
            }
            weight.steps += target.steps * copies;
            weight.links += (1.0 + target.links) * copies;
        }
        self.known[index] = Known::Done(weight);
        Ok(weight)
    }

    /// The weight of something that another element refers to, or nothing if that is a circle.
    fn target(&mut self, from: usize, target: usize, level: u32) -> Result<Option<Weight>> {
        match self.known[target] {
            Known::New => self.of(target, level + 1).map(Some),
            Known::Open => {
                self.circles.push((from, target));
                Ok(None)
            }
            Known::Done(weight) => Ok(Some(weight)),
        }
    }
}
