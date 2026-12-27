//! Counts what it costs the library to read a plain drawing.
//!
//! The library cannot be stopped, and it does not say what it needs. So this has one number for each
//! of its loops that can be longer than the file. The [decision record] has the table: each loop,
//! what makes it long, and what limits it.
//!
//! [decision record]: https://github.com/stokaro/uturis/blob/main/docs/svg.md

use std::collections::BTreeSet;

use uturis_base::Result;

use super::drawing::{Child, New, Value};
use super::elements::DEEPEST;
use super::plain::Plain;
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
    /// The values `context-fill` and `context-stroke`. Each of them gets a copy of a paint that
    /// stands at an element further out, for example at the line with a marker.
    contexts: f64,
    /// Those of all lines. Each of them can have a marker.
    points: f64,
    /// The gradients, patterns, masks, clip paths and filters that are used.
    links: f64,
    letters: f64,
    /// The parts of a text between two elements.
    spans: f64,
    /// The steps to put all texts together once more.
    again: f64,
}

impl Weight {
    /// Adds something that is drawn inside of this one.
    fn add(&mut self, other: Self) {
        self.steps += other.steps;
        self.elements += other.elements;
        self.contexts += other.contexts;
        self.points += other.points;
        self.links += other.links;
        self.letters += other.letters;
        self.spans += other.spans;
        self.again += other.again;
    }
}

/// How many copies of a thing an element needs that refers to it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Spread {
    /// One, such as a mask. The elements inside do not inherit it.
    Once,
    /// One for each element inside of it, because they inherit the property.
    Elements,
    /// One for each point of their lines.
    Points,
    /// One for each element inside of it, and for each that asks for the paint of these.
    Paint,
}

impl Spread {
    fn of(name: &str) -> Self {
        match name {
            "clip-path" | "filter" | "href" | "mask" => Self::Once,
            "fill" | "stroke" => Self::Paint,
            "marker-mid" => Self::Points,
            _ => Self::Elements,
        }
    }
}

/// An error if the library would need too long to read this drawing. Also removes each reference that
/// leads back to where it is, because the library follows some of them to its deepest level.
pub fn check(plain: &mut Plain, work: &mut Work) -> Result<Reading> {
    let mut scale = Scale {
        elements: &plain.elements,
        known: vec![Known::New; plain.elements.len()],
        circles: BTreeSet::new(),
        work,
    };
    // First what is drawn, in the order of the library. The rest needs only its place in the memory.
    let mut all = scale.of(0, 0)?;
    for index in 0..plain.elements.len() {
        if matches!(scale.known[index], Known::New) {
            let other = scale.of(index, 0)?;
            all.steps += other.steps;
            all.again += other.again;
        }
    }
    let circles = scale.circles;
    let steps = all.steps + all.links.powi(2) * PAIR_OF_LINKS;
    limited(steps)?;
    // What a file means that shows itself inside of itself, nobody knows.
    plain.not_shown.parts += circles.len() as u32;
    for (element, target) in circles {
        plain.elements[element].forget(target);
    }
    let again = all.again;
    Ok(Reading { steps, again })
}

/// What it costs to read a drawing.
pub struct Reading {
    steps: f64,
    again: f64,
}

impl Reading {
    /// The library puts a text together again with each font that it tries for a missing letter.
    pub fn check_fonts(&self, fonts: usize) -> Result<()> {
        limited(self.steps + self.again * fonts as f64)
    }
}

/// An error if these are too many steps.
fn limited(steps: f64) -> Result<()> {
    if steps > MOST_STEPS {
        return Err(too_long(Some(steps)));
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

struct Scale<'a, 'w, 's> {
    elements: &'a [New],
    known: Vec<Known>,
    /// An element, and the one that it refers to, although it is a part of that.
    circles: BTreeSet<(usize, usize)>,
    work: &'w mut Work<'s>,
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

impl Scale<'_, '_, '_> {
    /// `level` counts the elements and the references on the way here.
    fn of(&mut self, index: usize, level: u32) -> Result<Weight> {
        if level > DEEPEST {
            return Err(too_deep());
        }
        self.known[index] = Known::Open;
        self.work.pay(50)?;
        let element = &self.elements[index];
        let name = element.name();
        let is_small = name == "stop" || name.starts_with("fe");
        let mut weight = Weight {
            steps: if is_small { SMALL_ELEMENT } else { ELEMENT },
            elements: 1.0,
            ..Weight::default()
        };
        if matches!(name, "circle" | "ellipse" | "rect") {
            weight.steps += 16.0 * CURVE;
        }
        for entry in element.entries(self.work)? {
            if let ("d" | "path" | "points", Value::Text(text)) = (entry.name, &entry.value) {
                self.work.pay(text.len())?;
                weight.steps += text.len() as f64 * LETTER_OF_A_PATH;
                if entry.name == "points" {
                    // At most, because a number can begin without a space before it.
                    let starts = text.matches([' ', ',', '\n', '\t', '\r', '-', '+', '.']);
                    weight.points += (starts.count() + 1) as f64 / 2.0;
                } else {
                    let path = numbers::path(text).ok_or_else(too_large)?;
                    weight.points += path.points;
                    weight.steps += path.curves * CURVE;
                }
            }
        }
        let children = element.children(self.work)?;
        for child in children {
            match child {
                Child::Text(text) => {
                    self.work.pay(text.len())?;
                    weight.letters += text.chars().count() as f64;
                    weight.spans += 1.0;
                }
                // It is drawn only where another element refers to it.
                Child::Element(child) if is_store(self.elements[*child].name()) => {}
                // A reference may have led here before, and that says nothing about the copies here.
                Child::Element(child) => weight.add(match self.known[*child] {
                    Known::Done(weight) => weight,
                    Known::New | Known::Open => self.of(*child, level + 1)?,
                }),
            }
        }
        if name == "use"
            && let Some(Value::Address(original)) = element.value("href", self.work)?
            && let Some(copy) = self.target(index, *original, level)?
        {
            weight.add(copy);
        }
        if name == "text" {
            let again = weight.letters * weight.spans * LETTER_FOR_A_SPAN;
            weight.steps += again;
            weight.steps += weight.letters * (LETTER_OF_A_TEXT + weight.letters * PAIR_OF_LETTERS);
            weight.again += again;
            (weight.letters, weight.spans) = (0.0, 0.0);
        }
        if name == "filter" {
            weight.steps += (children.len() as f64).powi(2) * PAIR_OF_FILTER_STEPS;
        }
        // Something that is used at another place inherits from the elements around it all the same.
        let mut links = self.values(index, true, &mut weight)?;
        let mut around = is_store(name).then_some(element.parent()).flatten();
        while let Some(parent) = around {
            links.extend(self.values(parent, false, &mut weight)?);
            around = self.elements[parent].parent();
        }
        // The markers come first, because they can ask for the paint of this element.
        links.sort_by_key(|(_, spread, _)| *spread == Spread::Paint);
        for (from, spread, target) in links {
            let Some(target) = self.target(from, target, level)? else {
                continue;
            };
            let copies = match spread {
                Spread::Once => 1.0,
                Spread::Elements => weight.elements,
                Spread::Points => weight.points,
                Spread::Paint => weight.elements + weight.contexts,
            };
            if name == "textPath" {
                weight.steps += weight.letters * target.points * POINT_FOR_A_LETTER;
            }
            weight.steps += target.steps * copies;
            weight.again += target.again * copies;
            weight.links += (1.0 + target.links) * copies;
            weight.contexts += target.contexts * copies;
        }
        limited(weight.steps)?;
        self.known[index] = Known::Done(weight);
        Ok(weight)
    }

    /// Counts what the elements inside read in the values of this one, or of one around it. Gives the
    /// references: the element that has it, how many copies it needs, and the target.
    fn values(
        &mut self,
        index: usize,
        is_own: bool,
        weight: &mut Weight,
    ) -> Result<Vec<(usize, Spread, usize)>> {
        let element = &self.elements[index];
        let entries = element.entries(self.work)?;
        self.work.pay(100)?;
        let mut links = Vec::new();
        let mut letters = 0;
        for entry in entries {
            let spread = Spread::of(entry.name);
            // Each kind of value has to say here what it costs, also a new one.
            match &entry.value {
                // Counted with the element itself.
                Value::Text(_) if matches!(entry.name, "d" | "path" | "points") => continue,
                Value::Address(_) if element.name() == "use" => continue,
                Value::Text(_) | Value::Address(_) => {}
                Value::Links { before, links } => {
                    if is_own && entry.name == "filter" {
                        // Each function in the list becomes a filter.
                        let texts = links.iter().map(|(_, text)| text).chain([before]);
                        let functions = texts.map(|text| text.matches('(').count());
                        weight.links += functions.sum::<usize>() as f64;
                    }
                }
                Value::Context(_) => weight.contexts += weight.elements,
            }
            self.work.pay(entry.value.letters())?;
            letters += entry.value.letters();
            if is_own || spread != Spread::Once {
                let targets = entry.value.targets();
                links.extend(targets.map(|target| (index, spread, target)));
            }
        }
        let attributes = (entries.len() + 1) as f64;
        weight.steps += weight.elements
            * (attributes * LOOK_AT_AN_ATTRIBUTE + letters as f64 * LETTER_OF_A_VALUE);
        Ok(links)
    }

    /// The weight of something that another element refers to, or nothing if that is a circle.
    fn target(&mut self, from: usize, target: usize, level: u32) -> Result<Option<Weight>> {
        match self.known[target] {
            Known::New => self.of(target, level + 1).map(Some),
            Known::Open => {
                self.circles.insert((from, target));
                Ok(None)
            }
            Known::Done(weight) => Ok(Some(weight)),
        }
    }
}
