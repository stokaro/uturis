//! What the values and the style sheets of an SVG mean. Each file here has to look like a plain one,
//! and to say what it does not show.
#![cfg(feature = "svg")]

mod common;

use common::svg::{draw, open, square};
use uturis_base::NotShown;

const RECT: &str = "<rect width='50' height='50' fill='red'/>";

fn parts(count: u32) -> Vec<NotShown> {
    vec![NotShown::Parts { count }]
}

/// The first file has to look like the second one, and to have so many parts that are not shown.
fn check(files: &[(&str, &str, u32)]) {
    for (content, plain, count) in files {
        let picture = draw(&square(content), 100).unwrap();
        let wanted = if *count > 0 {
            parts(*count)
        } else {
            Vec::new()
        };
        assert_eq!(picture.not_shown, wanted, "{content}");
        let plain = draw(&square(plain), 100).unwrap();
        assert!(picture.pixels == plain.pixels, "{content}");
    }
}

/// A rectangle with this in its tag.
fn rect(attributes: &str) -> String {
    format!("<rect width='50' height='50' {attributes}/>")
}

/// A black rectangle has to be drawn only where the file says black.
#[test]
fn a_value_that_nobody_knows_does_not_replace_another_one() {
    for (attributes, color, count) in [
        // As draw.io writes its colors.
        (
            "fill='#ff0000' style='fill:light-dark(#ff0000, #121212)'",
            "red",
            0,
        ),
        (
            "style='fill:light-dark(rgb(255, 0, 0), rgb(1, 2, 3))'",
            "red",
            0,
        ),
        ("fill='red' style='fill:var(--a)'", "red", 1),
        ("fill='blue' style='fill:var(--a, red)'", "red", 0),
        ("fill='blue' style='fill:var(--a, var(--b, red))'", "red", 0),
        ("style='--a:var(--b);--b:red;fill:var(--a)'", "red", 0),
        ("fill='red' style='--a:var(--a);fill:var(--a)'", "red", 1),
        ("fill='red' style='fill:oklch(60% .2 140)'", "red", 1),
        ("fill='red' style='fill:'", "red", 0),
        // Programs write a second color for viewers that know it.
        ("style='fill:red;fill:color(display-p3 1 0 0)'", "red", 0),
        ("style='fill:color(display-p3 1 0 0);fill:red'", "red", 0),
        // The newer forms of old colors.
        ("fill='rgb(255 0 0)'", "red", 0),
        ("fill='rgb(255 0 0 / 50%)'", "rgba(255, 0, 0, .5)", 0),
        ("fill='rgb(255 0 0 / .5)'", "rgba(255, 0, 0, .5)", 0),
        ("fill='hsl(0deg 100% 50%)'", "red", 0),
        ("fill='#ff000080'", "#ff000080", 0),
        ("color='red' fill='currentcolor'", "red", 0),
        ("fill='URL(#a) red'", "red", 0),
        ("fill='url(#a) none'", "none", 0),
        ("fill='red' style='fill:initial'", "black", 0),
        (
            "fill='red' style='FILL: Red ! IMPORTANT ;fill:blue'",
            "red",
            0,
        ),
        ("style=\"fill:/* ; */red;stroke:/*'*/none\"", "red", 0),
    ] {
        check(&[(&rect(attributes), &rect(&format!("fill='{color}'")), count)]);
    }
    let group = |attributes: &str| format!("<g fill='red'>{}</g>", rect(attributes));
    check(&[
        (&group("style='fill:unset'"), RECT, 0),
        (&group("fill='blue' style='fill:inherit'"), RECT, 0),
        (&group("style='opacity:initial'"), RECT, 0),
    ]);
}

#[test]
fn rules_of_a_style_sheet_find_their_elements() {
    let blue = RECT.replace("red", "blue");
    for (rules, is_red, count) in [
        ("rect{fill:red}", true, 0),
        ("*{fill:red}", true, 0),
        (".b{fill:red}", true, 0),
        (".c{fill:red}", false, 0),
        ("#a{fill:red}", true, 0),
        ("g rect{fill:red}", true, 0),
        ("g>rect{fill:red}", true, 0),
        ("svg>rect{fill:red}", false, 0),
        ("circle + rect{fill:red}", true, 0),
        ("path ~ rect{fill:red}", true, 0),
        ("path + rect{fill:red}", false, 0),
        ("rect:not(.c){fill:red}", true, 0),
        ("rect:not(.b){fill:red}", false, 0),
        ("rect:not(.c, #b){fill:red}", true, 0),
        (":is(circle, rect){fill:red}", true, 0),
        ("rect:nth-child(3){fill:red}", true, 0),
        ("rect:nth-child(odd){fill:red}", true, 0),
        ("rect:nth-child(2n){fill:red}", false, 0),
        ("rect:nth-last-child(1){fill:red}", true, 0),
        ("rect:last-child{fill:red}", true, 0),
        ("rect:first-child{fill:red}", false, 0),
        ("[class^=x]{fill:red}", true, 0),
        ("[class$='b']{fill:red}", true, 0),
        ("[class~=b]{fill:red}", true, 0),
        ("[data-c|=d]{fill:red}", true, 0),
        ("[class=b]{fill:red}", false, 0),
        ("rect:hover{fill:red}", false, 0),
        // The more exact one wins, and the later one of two.
        ("#a{fill:red} rect.x.b{fill:green}", true, 0),
        (".b{fill:green} .x{fill:red}", true, 0),
        ("rect{fill:red!important} #a{fill:green}", true, 0),
        // Comments, blocks for others, and a mistake.
        ("/* rect{} */ rect{fill:red;/* fill:green */}", true, 0),
        ("<!-- rect{fill:red} -->", true, 0),
        ("@media screen{rect{fill:red}}", true, 0),
        ("@media print{rect{fill:green}} rect{fill:red}", true, 0),
        (
            "rect{fill:red} @media (prefers-color-scheme:dark){rect{fill:#fff}}",
            true,
            0,
        ),
        ("@layer a{rect{fill:red}}", true, 0),
        ("rect{fill:red} @layer a{#a{fill:green}}", true, 0),
        ("@layer a{#a{fill:green}} @layer b{rect{fill:red}}", true, 0),
        (
            "@layer b,a; @layer a{rect{fill:red}} @layer b{#a{fill:green}}",
            true,
            0,
        ),
        (
            "@layer a{rect{fill:red!important}} @layer b{#a{fill:green!important}} \
             #a{fill:green!important}",
            true,
            0,
        ),
        // The inside of `:where()` does not make a rule stronger.
        ("rect:where(#a){fill:green} rect{fill:red}", true, 0),
        ("rect:is(#a){fill:red} rect.x{fill:green}", true, 0),
        ("rect{fill:red} @charset 'a';", true, 0),
        // These say that something can look different.
        ("rect:has(a){fill:red}", false, 1),
        ("rect:not(.c)é{fill:red}", false, 1),
        ("*é{fill:red}", false, 1),
        // No element of an SVG has this.
        ("rect::before{fill:red}", false, 0),
        ("rect,,circle{fill:red}", true, 1),
        ("@media (min-width:9px){rect{fill:red}}", false, 1),
        ("@supports (a:b){rect{fill:red}}", false, 1),
        ("g{rect{fill:red}}", false, 1),
        ("rect{fill:red;&amp;:hover{fill:blue}}", true, 1),
    ] {
        let text = format!(
            "<style>{}</style><g><path/><circle/>\
             <rect id='a' class='x b' data-c='d-e' width='50' height='50' fill='blue'/></g>",
            rules.replace('<', "&lt;").replace('>', "&gt;")
        );
        check(&[(&text, if is_red { RECT } else { &blue }, count)]);
    }
}

#[test]
fn a_style_can_have_the_size_and_the_place_of_a_form() {
    let place = "<rect x='20' y='10' width='50' height='30' rx='5'/>";
    check(&[
        (
            "<style>rect{x:20px;y:10px;width:50px;height:30px;rx:5px}</style><rect/>",
            place,
            0,
        ),
        (
            "<circle r='1' style='cx:50px;cy:50px;r:20px'/>",
            "<circle cx='50' cy='50' r='20'/>",
            0,
        ),
        (
            "<rect width='50' height='30' style='transform:translate(20px, 10px)' rx='5'/>",
            place,
            0,
        ),
        (
            "<rect x='9' y='9' width='50' height='30' style='width:calc(1px + 1em)'/>",
            "<rect x='9' y='9' width='50' height='30'/>",
            1,
        ),
        (
            "<path style=\"d:path('M0 0H50V50z')\"/>",
            "<path d='M0 0H50V50z'/>",
            0,
        ),
        (
            "<svg style='width:50px;height:50px'><rect width='90' height='90' fill='red'/></svg>",
            RECT,
            0,
        ),
        // The size of a `use` is only an attribute.
        (
            "<symbol id='a' viewBox='0 0 9 9'><rect width='9' height='9' fill='red'/></symbol>\
             <use href='#a' width='50' height='50' style='width:9px;height:9px'/>",
            RECT,
            0,
        ),
        (
            &rect("fill='red' transform='scale(.5)' style='transform:none'"),
            RECT,
            0,
        ),
        (&rect("style='display:NONE'"), "", 0),
    ]);
}

/// The library does not know these, and says nothing.
#[test]
fn what_looks_different_has_a_note() {
    let line = "<path d='M9 9H90' stroke='red'/>";
    check(&[
        (
            "<path d='M9 9H90' stroke='red' vector-effect='non-scaling-stroke'/>",
            line,
            1,
        ),
        (
            "<path d='M9 9H90' stroke='red' vector-effect='none'/>",
            line,
            0,
        ),
        (&rect("fill='red' style='clip-path:circle(9px)'"), RECT, 1),
        (&rect("fill='red' style='rotate:45deg'"), RECT, 1),
        (&rect("fill='red' style='all:revert-layer'"), RECT, 1),
        (&rect("fill='red' style='all:initial'"), RECT, 1),
        (&rect("fill='red' style='all:unset'"), RECT, 1),
        (
            &rect("fill='red' style='backdrop-filter:blur(5px)'"),
            RECT,
            1,
        ),
        // What nobody sees in a picture has no note.
        (
            &rect("fill='red' style='cursor:pointer;-inkscape-a:b'"),
            RECT,
            0,
        ),
        (
            &rect("fill='red' aria-label='a' data-a='b' role='img'"),
            RECT,
            0,
        ),
    ]);
    let text = |style: &str| {
        let content = format!("<text y='50' font-size='30' {style}>a b</text>");
        open(&square(&content)).unwrap().not_shown().to_vec()
    };
    assert_eq!(text("style='text-transform:uppercase'"), parts(1));
    assert_eq!(text("rotate='5 9'"), []);
    assert_eq!(text("style='text-orientation:upright'"), parts(1));
    // The library draws each line in the color of the text.
    for (line, count) in [
        ("text-decoration:underline", 0),
        ("text-decoration:none solid rgb(0, 0, 0)", 0),
        ("text-decoration:underline solid", 0),
        ("text-decoration:underline wavy", 1),
        (
            "text-decoration-line:underline;text-decoration-color:red",
            1,
        ),
        (
            "fill:red;text-decoration-line:underline;text-decoration-color:red",
            0,
        ),
        // As Inkscape writes each text.
        (
            "text-decoration-line:none;text-decoration-style:solid;text-decoration-color:#123456",
            0,
        ),
    ] {
        let wanted = if count > 0 { parts(count) } else { Vec::new() };
        assert_eq!(text(&format!("style='{line}'")), wanted, "{line}");
    }
    let line = |style: &str| {
        draw(
            &square(&format!("<text y='50' style='{style}'>a</text>")),
            100,
        )
    };
    let underlined = line("text-decoration:underline").unwrap();
    for style in [
        "text-decoration-line:underline",
        "text-decoration:none;text-decoration-line:underline",
    ] {
        assert!(line(style).unwrap().pixels == underlined.pixels, "{style}");
    }
    // This font has no small capitals, so the letters stay small.
    for style in ["font-variant:small-caps", "font-variant-caps:small-caps"] {
        assert_eq!(text(&format!("style='{style}'")), parts(1), "{style}");
    }
    assert_eq!(text("style='font-variant-caps:normal'"), []);
}

/// A name with a prefix belongs to another format, and `space` alone means nothing.
#[test]
fn an_attribute_of_another_format_is_not_taken() {
    let kite = "xmlns:kite='https://example.org/kite'";
    check(&[
        (
            &format!(
                "<g {kite} kite:id='a' kite:style='x'/><rect id='a' kite:x='30' {kite} width='50' height='50' fill='red'/>"
            ),
            RECT,
            0,
        ),
        (
            &format!(
                "<linearGradient id='b'><stop stop-color='red'/></linearGradient>\
                      <rect {kite} kite:fill='blue' width='50' height='50' fill='url(#b)'/>"
            ),
            RECT,
            0,
        ),
        (
            &format!(
                "<rect {kite} width='50' height='50' fill='red'/><use {kite} kite:href='#a'/>"
            ),
            RECT,
            0,
        ),
    ]);
    let words = |attribute: &str| {
        format!("<text y='50' font-size='30' {attribute}> <tspan>a</tspan></text>")
    };
    check(&[(&words("space='preserve'"), &words(""), 0)]);
    let kept = draw(&square(&words("xml:space='preserve'")), 100).unwrap();
    let without = draw(&square(&words("")), 100).unwrap();
    assert!(kept.pixels != without.pixels);
    let style = draw(&square(&words("style='white-space:pre'")), 100).unwrap();
    assert!(style.pixels == kept.pixels);
    let both = words("xml:space='preserve' style='white-space:normal'");
    assert!(draw(&square(&both), 100).unwrap().pixels == without.pixels);
}

/// The rules for filters: with one that is not there, all of them do nothing.
#[test]
fn a_reference_that_leads_nowhere_changes_nothing() {
    for attribute in [
        "filter='url(#a)'",
        "style='filter:url(#a) blur(2px)'",
        "mask='url(#a)'",
        "clip-path='url(#a)'",
        "marker-mid='url(#a)'",
    ] {
        check(&[(&rect(&format!("fill='red' {attribute}")), RECT, 0)]);
    }
    // These are there, and of another kind.
    for attribute in ["filter", "mask", "clip-path", "marker-start"] {
        let rect = rect(&format!("fill='red' {attribute}='url(#a)'"));
        check(&[(
            &format!("<defs><circle id='a' r='9'/></defs>{rect}"),
            RECT,
            0,
        )]);
    }
    // Browsers draw a marker only on a line, a path, and the two forms with points.
    let marker = "<marker id='a'><circle r='9'/></marker>";
    for form in [
        RECT,
        "<ellipse cx='50' cy='50' rx='35' ry='20'/>",
        "<circle cx='50' cy='50' r='40'/>",
    ] {
        let marked = format!("{marker}<g style='marker:url(#a)'>{form}</g>");
        check(&[(&marked, form, 0)]);
    }
    let marked = format!("{marker}<g style='marker:url(#a)'><path d='M9 9H50'/></g>");
    assert!(common::svg::painted(&draw(&square(&marked), 100).unwrap()) > 0);
    let circle = "<defs><circle id='a' r='9'/></defs>";
    check(&[
        (&format!("{circle}{}", rect("fill='url(#a) red'")), RECT, 0),
        (&format!("{circle}{}", rect("fill='url(#a)'")), "", 0),
    ]);
}

/// An address can write a letter as a number.
#[test]
fn a_name_can_have_other_letters() {
    let linked = format!("<defs><g id='ä'>{RECT}</g></defs><use href='#%C3%A4'/>");
    check(&[(&linked, RECT, 0)]);
    let gradient = "<linearGradient id='ä b'><stop stop-color='red'/></linearGradient>";
    for name in ["ä b", "%C3%A4%20b", "%c3%a4 b"] {
        let rect = rect(&format!("fill=\"url('#{name}')\""));
        check(&[(&format!("{gradient}{rect}"), RECT, 0)]);
    }
    check(&[(&rect("fill='url(#%C3) red'"), RECT, 0)]);
}

#[test]
fn a_style_sheet_of_another_file_has_a_note() {
    let rect = square(RECT);
    for (line, count) in [
        ("<?xml-stylesheet href='a.css' type='text/css'?>", 1),
        ("<?xml-stylesheet href='#a' type='text/css'?>", 0),
        ("<?other href='a.css'?>", 0),
    ] {
        let drawing = open(&format!("{line}{rect}")).unwrap();
        let outside = |count| NotShown::Outside { count };
        let wanted: Vec<_> = (count > 0).then(|| outside(count)).into_iter().collect();
        assert_eq!(drawing.not_shown(), wanted, "{line}");
    }
}

/// A large number is a problem only if the library calculates with it.
#[test]
fn words_that_look_like_numbers_do_no_harm() {
    let kite = "xmlns:kite='https://example.org/kite'";
    for attributes in [
        "aria-label='Order 12345678901'",
        "content='&lt;mxfile a=\"1e99\">7e+45'",
        "class='a123456789012' id='a5e12'",
        "style='-my-text:123456789012345'",
        &format!("{kite} kite:a='99999999999999'"),
    ] {
        check(&[(&rect(&format!("fill='red' {attributes}")), RECT, 0)]);
    }
    assert!(draw(&square(&rect("x='99999999999999'")), 100).is_err());
}
