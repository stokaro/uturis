//! Counts what lies on a page and is not a part of its contents. The crate draws none of it, and says
//! so if a person would see it in another program.

use std::collections::HashSet;

use hayro::hayro_syntax::content::UntypedIter;
use hayro::hayro_syntax::object::dict::keys::{
    ANNOTS, AP, AS, BC, BG, BORDER, BS, C, CA, F, FT, MK, N, PARENT, RECT, RESOURCES, SUBTYPE, V,
    W, XOBJECT,
};
use hayro::hayro_syntax::object::{Array, Dict, Name, Object, ObjectIdentifier, Rect, Stream};
use hayro::hayro_syntax::page::Page;

/// The flags of an annotation that is not seen on a screen.
const HIDDEN: u32 = 1 << 1;
const NO_VIEW: u32 = 1 << 5;

/// The kinds that other programs draw by themselves if there is no picture of them in the file.
const DRAWN: [&[u8]; 18] = [
    b"Caret",
    b"Circle",
    b"FileAttachment",
    b"FreeText",
    b"Highlight",
    b"Ink",
    b"Line",
    b"Movie",
    b"PolyLine",
    b"Polygon",
    b"Redact",
    b"Sound",
    b"Square",
    b"Squiggly",
    b"Stamp",
    b"StrikeOut",
    b"Text",
    b"Underline",
];

/// How many annotations of the page would be seen in another program.
pub(crate) fn missing(page: &Page<'_>) -> u32 {
    let Some(annotations) = page.raw().get::<Array<'_>>(ANNOTS) else {
        return 0;
    };
    let seen = annotations.filter_iter::<Dict<'_>>().filter(is_seen);
    seen.count() as u32
}

fn is_seen(annotation: &Dict<'_>) -> bool {
    let kind = annotation.get::<Name<'_>>(SUBTYPE);
    let kind = kind.as_deref().unwrap_or_default();
    // The window of a note is closed until somebody opens it. A signature that is not to be seen has a
    // place without a size.
    let has_size = annotation
        .get::<Rect>(RECT)
        .is_some_and(|rect| rect.x0 != rect.x1 && rect.y0 != rect.y1);
    let flags = annotation.get::<u32>(F).unwrap_or(0);
    if flags & (HIDDEN | NO_VIEW) != 0 || kind == b"Popup" || !has_size {
        return false;
    }
    if let Some(appearance) = appearance(annotation) {
        return has_marks(&appearance, &mut HashSet::new());
    }
    match kind {
        b"Link" => has_border(annotation),
        b"Widget" => shows_field(annotation),
        kind => DRAWN.contains(&kind),
    }
}

/// The picture of the annotation that is in the file. One with several states has a picture for each.
fn appearance<'a>(annotation: &Dict<'a>) -> Option<Stream<'a>> {
    match annotation.get::<Dict<'_>>(AP)?.get::<Object<'_>>(N)? {
        Object::Stream(stream) => Some(stream),
        Object::Dict(states) => states.get(annotation.get::<Name<'_>>(AS)?),
        _ => None,
    }
}

/// Whether a form draws anything. That of an empty field mostly has operators, and draws nothing.
fn has_marks(form: &Stream<'_>, seen: &mut HashSet<ObjectIdentifier>) -> bool {
    if form.dict().obj_id().is_some_and(|id| !seen.insert(id)) {
        return false;
    }
    let Ok(contents) = form.decoded() else {
        // Something is there, and nobody knows what.
        return true;
    };
    let mut operators = UntypedIter::new(&contents);
    while let Some(instruction) = operators.next() {
        let mut operands = instruction.operands();
        let is_mark = match instruction.operator.as_ref() {
            b"S" | b"s" | b"f" | b"F" | b"f*" | b"B" | b"B*" | b"b" | b"b*" | b"sh" | b"BI" => true,
            b"Tj" | b"TJ" | b"'" | b"\"" => operands.any(|operand| has_text(&operand)),
            b"Do" => match operands.next() {
                Some(Object::Name(name)) => {
                    let forms = form.dict().get::<Dict<'_>>(RESOURCES);
                    let forms = forms.and_then(|resources| resources.get::<Dict<'_>>(XOBJECT));
                    let inner = forms.and_then(|forms| forms.get::<Stream<'_>>(name));
                    inner.is_some_and(|inner| {
                        let kind = inner.dict().get::<Name<'_>>(SUBTYPE);
                        kind.as_deref() != Some(b"Form") || has_marks(&inner, seen)
                    })
                }
                _ => false,
            },
            _ => false,
        };
        if is_mark {
            return true;
        }
    }
    false
}

fn has_text(operand: &Object<'_>) -> bool {
    match operand {
        Object::String(text) => text.as_bytes().iter().any(|byte| *byte != b' '),
        Object::Array(parts) => parts.iter::<Object<'_>>().any(|part| has_text(&part)),
        _ => false,
    }
}

/// A link has a line around it, unless the file says that it has none.
fn has_border(link: &Dict<'_>) -> bool {
    let is_clear = |color: Array<'_>| color.iter::<Object<'_>>().next().is_none();
    let width = match link.get::<Dict<'_>>(BS) {
        Some(style) => style.get::<f32>(W),
        None => link
            .get::<Array<'_>>(BORDER)
            .and_then(|border| border.iter::<f32>().nth(2)),
    };
    width != Some(0.0) && !link.get::<Array<'_>>(C).is_some_and(is_clear)
}

/// Whether a field of a form has a value, or a frame or a ground of its own.
fn shows_field(field: &Dict<'_>) -> bool {
    if let Some(look) = field.get::<Dict<'_>>(MK) {
        let has_color = |key| {
            let color = look.get::<Array<'_>>(key);
            color.is_some_and(|color| color.iter::<Object<'_>>().next().is_some())
        };
        if has_color(BC) || has_color(BG) || look.get(CA).is_some_and(|text| has_text(&text)) {
            return true;
        }
    }
    let kind = inherited(field, FT);
    let value = inherited(field, V);
    match (kind, value) {
        (Some(Object::Name(kind)), value) if *kind == *b"Btn" => {
            let state = field.get::<Object<'_>>(AS).or(value);
            matches!(state, Some(Object::Name(state)) if *state != *b"Off")
        }
        // A signature without a picture has nothing to show.
        (Some(Object::Name(kind)), _) if *kind == *b"Sig" => false,
        (_, Some(Object::Name(_) | Object::Stream(_))) => true,
        (_, Some(value)) => has_text(&value),
        (_, None) => false,
    }
}

/// An entry of a field, or of the fields that it belongs to.
fn inherited<'a>(field: &Dict<'a>, key: &[u8]) -> Option<Object<'a>> {
    let mut field = field.clone();
    // A wrong file can have a circle of them.
    for _ in 0..32 {
        if let Some(value) = field.get(key) {
            return Some(value);
        }
        field = field.get::<Dict<'_>>(PARENT)?;
    }
    None
}
