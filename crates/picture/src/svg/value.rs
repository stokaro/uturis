//! The properties that the library knows, and which of their values it understands.
//!
//! A value that is not understood does not replace the one before it, as in CSS. The library itself
//! would drop it later and draw black, without a word.

use std::borrow::Cow;
use std::str::FromStr;

use svgtypes::{Color, FilterValueListParser, Length, LengthListParser, Number, PaintOrder};
use svgtypes::{Transform, TransformOrigin};
use uturis_base::Result;

use super::work::Work;

/// A property that can be an attribute, or in a style.
#[derive(Debug)]
pub struct Property {
    pub name: &'static str,
    kind: Kind,
    /// The library takes it only from a `style`.
    pub is_only_in_styles: bool,
}

#[derive(Debug)]
enum Kind {
    Paint,
    Color,
    /// A number, or a percentage.
    Share,
    Number,
    Length,
    /// A length, or one of these words.
    LengthOr(&'static [&'static str]),
    Lengths,
    Words(&'static [&'static str]),
    /// A number, or one of these words.
    NumberOr(&'static [&'static str]),
    /// `url(#name)`.
    Link,
    Filter,
    Families,
    Decoration,
    Display,
    Order,
    Transform,
    Origin,
    /// Any text without a function. The library knows a few words, and nobody misses the others.
    Text,
}

const fn property(name: &'static str, kind: Kind) -> Property {
    Property {
        name,
        kind,
        is_only_in_styles: false,
    }
}

const fn only_in_styles(name: &'static str, kind: Kind) -> Property {
    Property {
        name,
        kind,
        is_only_in_styles: true,
    }
}

const BASELINES: &[&str] = &[
    "auto",
    "use-script",
    "no-change",
    "reset-size",
    "baseline",
    "before-edge",
    "text-before-edge",
    "middle",
    "central",
    "after-edge",
    "text-after-edge",
    "ideographic",
    "alphabetic",
    "hanging",
    "mathematical",
];
const COLOR_SPACES: &[&str] = &["auto", "sRGB", "linearRGB"];
const FILL_RULES: &[&str] = &["nonzero", "evenodd"];

#[rustfmt::skip]
static PROPERTIES: [Property; 60] = [
    property("alignment-baseline", Kind::Words(BASELINES)),
    property("background-color", Kind::Color),
    property("baseline-shift", Kind::LengthOr(&["baseline", "sub", "super"])),
    property("clip-path", Kind::Link),
    property("clip-rule", Kind::Words(FILL_RULES)),
    property("color", Kind::Color),
    property("color-interpolation", Kind::Words(COLOR_SPACES)),
    property("color-interpolation-filters", Kind::Words(COLOR_SPACES)),
    property("direction", Kind::Words(&["ltr", "rtl"])),
    property("display", Kind::Display),
    property("dominant-baseline", Kind::Words(BASELINES)),
    property("fill", Kind::Paint),
    property("fill-opacity", Kind::Share),
    property("fill-rule", Kind::Words(FILL_RULES)),
    property("filter", Kind::Filter),
    property("flood-color", Kind::Color),
    property("flood-opacity", Kind::Share),
    property("font-family", Kind::Families),
    only_in_styles("font-kerning", Kind::Words(&["auto", "normal", "none"])),
    property("font-optical-sizing", Kind::Words(&["auto", "none"])),
    property("font-size", Kind::LengthOr(&["xx-small", "x-small", "small", "medium", "large", "x-large", "xx-large", "smaller", "larger"])),
    property("font-stretch", Kind::Words(&["normal", "ultra-condensed", "extra-condensed", "condensed", "semi-condensed", "semi-expanded", "expanded", "extra-expanded", "ultra-expanded", "narrower", "wider"])),
    property("font-style", Kind::Words(&["normal", "italic", "oblique"])),
    property("font-variant", Kind::Words(&["normal", "small-caps"])),
    property("font-variation-settings", Kind::Text),
    property("font-weight", Kind::NumberOr(&["normal", "bold", "bolder", "lighter"])),
    only_in_styles("image-rendering", Kind::Words(&["auto", "optimizeSpeed", "optimizeQuality", "smooth", "high-quality", "crisp-edges", "pixelated"])),
    only_in_styles("isolation", Kind::Words(&["auto", "isolate"])),
    property("letter-spacing", Kind::LengthOr(&["normal"])),
    property("lighting-color", Kind::Color),
    property("marker-end", Kind::Link),
    property("marker-mid", Kind::Link),
    property("marker-start", Kind::Link),
    property("mask", Kind::Link),
    property("mask-type", Kind::Words(&["luminance", "alpha"])),
    only_in_styles("mix-blend-mode", Kind::Words(&["normal", "multiply", "screen", "overlay", "darken", "lighten", "color-dodge", "color-burn", "hard-light", "soft-light", "difference", "exclusion", "hue", "saturation", "color", "luminosity", "plus-lighter"])),
    property("opacity", Kind::Share),
    property("overflow", Kind::Words(&["visible", "hidden", "scroll", "auto"])),
    property("paint-order", Kind::Order),
    property("shape-rendering", Kind::Words(&["auto", "optimizeSpeed", "crispEdges", "geometricPrecision"])),
    property("stop-color", Kind::Color),
    property("stop-opacity", Kind::Share),
    property("stroke", Kind::Paint),
    property("stroke-dasharray", Kind::Lengths),
    property("stroke-dashoffset", Kind::Length),
    property("stroke-linecap", Kind::Words(&["butt", "round", "square"])),
    property("stroke-linejoin", Kind::Words(&["miter", "miter-clip", "round", "bevel"])),
    property("stroke-miterlimit", Kind::Number),
    property("stroke-opacity", Kind::Share),
    property("stroke-width", Kind::Length),
    property("text-anchor", Kind::Words(&["start", "middle", "end"])),
    property("text-decoration", Kind::Decoration),
    property("text-rendering", Kind::Words(&["auto", "optimizeSpeed", "optimizeLegibility", "geometricPrecision"])),
    property("transform", Kind::Transform),
    property("transform-origin", Kind::Origin),
    property("visibility", Kind::Words(&["visible", "hidden", "collapse"])),
    // Not of the library: it becomes `xml:space`.
    property("white-space", Kind::Text),
    property("word-spacing", Kind::LengthOr(&["normal"])),
    property("writing-mode", Kind::Words(&["lr-tb", "lr", "rl-tb", "rl", "tb", "tb-rl", "horizontal-tb", "vertical-rl", "vertical-lr"])),
    property("kerning", Kind::LengthOr(&["auto"])),
];

/// These change what a person sees, and nothing here knows them. Without this list, a file with one
/// of them would look different without a word.
const OTHERS: &[&str] = &[
    "all",
    "backdrop-filter",
    "clip",
    "mask-border",
    "mask-composite",
    "mask-image",
    "offset-path",
    "rotate",
    "scale",
    "text-orientation",
    "text-shadow",
    "text-transform",
    "transform-box",
    "translate",
    "vector-effect",
    "-webkit-mask",
    "-webkit-mask-image",
    "-webkit-text-stroke",
];

/// How the line under or through a text looks. They say something only if there is one.
pub const LINES: [&str; 3] = [
    "text-decoration-color",
    "text-decoration-style",
    "text-decoration-thickness",
];

/// The library knows some properties only as a whole, and others only by the name of the part that it
/// draws.
pub fn usual_name(name: &str) -> &str {
    match name {
        "background" => "background-color",
        "font-variant-caps" => "font-variant",
        "text-decoration-line" => "text-decoration",
        name => name,
    }
}

/// A property with this name, if the library knows it.
pub fn property_of(name: &str) -> Option<&'static Property> {
    PROPERTIES.iter().find(|property| property.name == name)
}

/// Whether a person can miss this property, although nothing here knows it.
pub fn is_missed(name: &str, value: &str, is_attribute: bool) -> bool {
    if !is_attribute && name == "all" {
        return !value.is_empty();
    }
    // As an attribute, `rotate` is for the letters of a text, and `scale` for a filter.
    let is_known = !is_attribute || matches!(name, "clip" | "vector-effect");
    is_known
        && OTHERS.contains(&name)
        && !matches!(
            value,
            "none" | "auto" | "initial" | "unset" | "normal" | "view-box" | "mixed"
        )
}

/// What a value refers to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Link<'a> {
    /// `#name`, without the first sign.
    Here(&'a str),
    /// A picture or a font inside of the file.
    Data(&'a str),
    /// Another file, or an address.
    Outside,
}

impl<'a> Link<'a> {
    pub fn of(address: &'a str) -> Self {
        let address = address.trim_ascii();
        if let Some(name) = address.strip_prefix('#') {
            Self::Here(name)
        } else if starts_with(address, "data:") {
            Self::Data(address)
        } else {
            Self::Outside
        }
    }

    /// The first `url(…)` of a value, and the text behind it.
    pub fn of_function(value: &'a str) -> Option<(Self, &'a str)> {
        let rest = value.trim_ascii_start();
        let rest = starts_with(rest, "url(").then(|| rest["url(".len()..].trim_ascii_start())?;
        let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''));
        let (address, rest) = match quote {
            Some(quote) => {
                let (address, rest) = rest[1..].split_once(quote)?;
                (address, rest.trim_ascii_start().strip_prefix(')')?)
            }
            None => rest.split_once(')')?,
        };
        Some((Self::of(address), rest.trim_ascii()))
    }
}

/// What a value means for the new file.
#[derive(Debug, PartialEq)]
pub enum Understood<'a> {
    /// It goes into the file like this.
    Value(Cow<'a, str>),
    /// The same, but the library does not know all of it.
    InPart(Cow<'a, str>),
    /// It changes nothing.
    Nothing,
    /// The paint of the element that shows this one.
    Context(&'static str),
    /// It refers to something. Behind that can be a color for the case that it is missing.
    Link(Link<'a>, Option<Cow<'a, str>>),
}

impl Property {
    /// Whether the library calculates with the value.
    pub fn has_numbers(&self) -> bool {
        !matches!(self.kind, Kind::Families | Kind::Text | Kind::Words(_))
    }

    /// Nothing if the library does not understand the value.
    pub fn understand<'a>(&self, value: &'a str) -> Option<Understood<'a>> {
        let value = value.trim_ascii();
        if value.is_empty() {
            return None;
        }
        if value == "inherit" {
            return Some(Understood::Value(value.into()));
        }
        let as_it_is = |is_known: bool| is_known.then(|| Understood::Value(value.into()));
        let word = |words: &[&'static str]| {
            let word = words.iter().find(|word| word.eq_ignore_ascii_case(value));
            word.map(|&word| Understood::Value(word.into()))
        };
        let is_length = || Length::from_str(value).is_ok();
        match self.kind {
            Kind::Paint => paint(value),
            Kind::Color => color(value).map(Understood::Value),
            Kind::Share => {
                let number = value.strip_suffix('%').unwrap_or(value);
                as_it_is(Number::from_str(number).is_ok())
            }
            Kind::Number => as_it_is(Number::from_str(value).is_ok()),
            Kind::Length => as_it_is(is_length()),
            Kind::LengthOr(words) => word(words).or_else(|| as_it_is(is_length())),
            Kind::NumberOr(words) => {
                word(words).or_else(|| as_it_is(Number::from_str(value).is_ok()))
            }
            Kind::Lengths => {
                as_it_is(value == "none" || LengthListParser::from(value).all(|it| it.is_ok()))
            }
            Kind::Words(words) => word(words),
            Kind::Link => match Link::of_function(value) {
                Some((link, "")) => Some(Understood::Link(link, None)),
                Some(_) => None,
                None => as_it_is(value == "none"),
            },
            Kind::Filter => as_it_is(is_filter(value)),
            Kind::Families => as_it_is(!value.contains('(')),
            Kind::Decoration => {
                let known = ["none", "underline", "overline", "line-through"];
                let words = value.split_ascii_whitespace();
                let (lines, others): (Vec<_>, Vec<_>) = words.partition(|it| known.contains(it));
                let usual = |it: &&str| is_usual_line(it);
                let text = lines.join(" ").into();
                match lines.as_slice() {
                    [] => None,
                    ["none", ..] => Some(Understood::Value(text)),
                    _ if others.iter().all(usual) => Some(Understood::Value(text)),
                    _ => Some(Understood::InPart(text)),
                }
            }
            Kind::Display => {
                (!value.contains('(')).then(|| Understood::Value(value.to_ascii_lowercase().into()))
            }
            Kind::Order => as_it_is(PaintOrder::from_str(value).is_ok()),
            Kind::Transform => {
                if value == "none" {
                    return Some(Understood::Nothing);
                }
                if Transform::from_str(value).is_ok() {
                    return as_it_is(true);
                }
                // In a style, places have `px` and angles have `deg`.
                let plain = value.replace("px", "").replace("deg", "");
                let is_known = Transform::from_str(&plain).is_ok();
                is_known.then(|| Understood::Value(plain.into()))
            }
            Kind::Origin => as_it_is(TransformOrigin::from_str(value).is_ok()),
            Kind::Text => as_it_is(!value.contains('(')),
        }
    }
}

/// Whether the library draws a line under a text like this, and in the color of the text.
pub fn is_usual_line(look: &str) -> bool {
    matches!(
        look,
        "auto" | "currentcolor" | "from-font" | "initial" | "solid" | "unset"
    )
}

/// The value of a property that `initial` stands for. Empty if no value says the same, and nothing if
/// this is not known.
pub fn first_value(name: &str) -> Option<&'static str> {
    Some(match name {
        "fill" | "color" => "#000",
        "stroke" | "stroke-dasharray" | "marker-start" | "marker-mid" | "marker-end" => "none",
        "stroke-width" | "fill-opacity" | "stroke-opacity" => "1",
        "stroke-dashoffset" => "0",
        "stroke-linecap" => "butt",
        "stroke-linejoin" => "miter",
        "stroke-miterlimit" => "4",
        "fill-rule" | "clip-rule" => "nonzero",
        "visibility" | "overflow" => "visible",
        "font-size" => "medium",
        "font-style" | "font-variant" | "font-weight" | "font-stretch" | "letter-spacing"
        | "word-spacing" => "normal",
        "text-anchor" => "start",
        // The elements around do not hand these down.
        "clip-path" | "display" | "filter" | "flood-color" | "flood-opacity" | "isolation"
        | "lighting-color" | "mask" | "mix-blend-mode" | "opacity" | "stop-color"
        | "stop-opacity" | "text-decoration" | "transform" => "",
        _ => return None,
    })
}

/// Whether the library knows each function of a filter.
pub fn is_filter(value: &str) -> bool {
    FilterValueListParser::from(value).all(|function| function.is_ok())
}

fn paint(value: &str) -> Option<Understood<'_>> {
    if let Some((link, rest)) = Link::of_function(value) {
        let fallback = match rest {
            "" => None,
            "none" => Some("none".into()),
            rest => Some(color(rest)?),
        };
        return Some(Understood::Link(link, fallback));
    }
    match value {
        "none" => return Some(Understood::Value(value.into())),
        "context-fill" => return Some(Understood::Context("context-fill")),
        "context-stroke" => return Some(Understood::Context("context-stroke")),
        _ => {}
    }
    color(value).map(Understood::Value)
}

/// A color as the library writes it. Newer forms of the functions become the old ones.
fn color(value: &str) -> Option<Cow<'_, str>> {
    if value.eq_ignore_ascii_case("currentcolor") {
        return Some("currentColor".into());
    }
    let is_known = |value: &str| Color::from_str(value).is_ok();
    if is_known(value) {
        return Some(value.into());
    }
    let (name, rest) = value.split_once('(')?;
    let name = name.trim_ascii().to_ascii_lowercase();
    let inside = rest.strip_suffix(')')?;
    if !matches!(name.as_str(), "rgb" | "rgba" | "hsl" | "hsla") {
        return None;
    }
    let numbers = inside.split(|c: char| c.is_ascii_whitespace() || matches!(c, ',' | '/'));
    let numbers = numbers.filter(|number| !number.is_empty());
    let mut numbers: Vec<_> = numbers.map(Cow::from).collect();
    let name = &name[..3];
    let alpha = if numbers.len() == 4 { "a" } else { "" };
    if let Some(number) = numbers.get_mut(3)
        && let Some(percent) = number.strip_suffix('%')
    {
        *number = (percent.parse::<f32>().ok()? / 100.0).to_string().into();
    }
    let plain = format!("{name}{alpha}({})", numbers.join(","));
    is_known(&plain).then(|| plain.into())
}

/// Puts the values of `var()` and `light-dark()` in their places. Nothing if one is not known.
///
/// `known` gives the value of a name such as `--color`.
pub fn resolved<'a, 'k>(
    value: &'a str,
    known: impl Fn(&str) -> Option<&'k str>,
    work: &mut Work,
) -> Result<Option<Cow<'a, str>>> {
    /// A value can lead to another one.
    const DEEPEST: usize = 10;
    /// Each step can make the value longer.
    const LONGEST: usize = 10_000;
    let mut value = Cow::Borrowed(value);
    for _ in 0..DEEPEST * 10 {
        work.pay(value.len())?;
        let (at, name) = match (value.find("var("), value.find("light-dark(")) {
            (Some(var), Some(both)) if both < var => (both, "light-dark("),
            (Some(var), _) => (var, "var("),
            (None, Some(both)) => (both, "light-dark("),
            (None, None) => return Ok(Some(value)),
        };
        let inside = &value[at + name.len()..];
        let Some(end) = end_of(inside, ")") else {
            return Ok(None);
        };
        let (first, second) = match end_of(&inside[..end], ",") {
            Some(comma) => (&inside[..comma], Some(&inside[comma + 1..end])),
            None => (&inside[..end], None),
        };
        let new = match name {
            "var(" => known(first.trim_ascii()).or(second),
            _ => Some(first),
        };
        // The length comes before the copy.
        let Some(new) = new
            .map(str::trim_ascii)
            .filter(|new| value.len() + new.len() <= LONGEST)
        else {
            return Ok(None);
        };
        work.pay(100)?;
        work.keep(value.len() + new.len())?;
        let after = &inside[end + 1..];
        value = [&value[..at], new, after].concat().into();
    }
    Ok(None)
}

/// Where the first of these signs is that does not stand in quotation marks or in brackets.
pub fn end_of(text: &str, signs: &str) -> Option<usize> {
    let mut open = 0_usize;
    let mut quote = None;
    let mut is_escaped = false;
    for (at, byte) in text.bytes().enumerate() {
        if std::mem::take(&mut is_escaped) {
            continue;
        }
        if byte == b'\\' {
            is_escaped = true;
        } else if let Some(end) = quote {
            if byte == end {
                quote = None;
            }
        } else if open == 0 && signs.as_bytes().contains(&byte) {
            return Some(at);
        } else {
            match byte {
                b'"' | b'\'' => quote = Some(byte),
                b'(' | b'[' | b'{' => open += 1,
                b')' | b']' | b'}' => open = open.saturating_sub(1),
                _ => {}
            }
        }
    }
    None
}

pub fn starts_with(text: &str, start: &str) -> bool {
    let part = text.get(..start.len());
    part.is_some_and(|part| part.eq_ignore_ascii_case(start))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// People read there what a drawing can have, and what has a note.
    #[test]
    fn the_documentation_names_each_property() {
        let documentation = include_str!("../lib.rs");
        let names = PROPERTIES.iter().map(|property| property.name);
        for name in names.chain(OTHERS.iter().copied()).chain(LINES) {
            assert!(documentation.contains(&format!("`{name}`")), "{name}");
        }
    }
}
