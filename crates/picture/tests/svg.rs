//! SVG files: what a drawing gives, what it does not show, and files that want too much.
#![cfg(feature = "svg")]

mod common;

use std::cell::Cell;
use std::fmt::Write as _;
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;
use common::svg::{OPEN_SANS, draw, font_with, open, open_sans, open_with, painted, square, svg};
use common::{at, encode, picture, size};
use image::{DynamicImage, ImageFormat};
use uturis_base::{Error, LimitKind, Limits, NotShown, Stop};
use uturis_picture::{DrawRequest, Drawing, Fonts, Format, PictureFile, UsualFont, WantedFonts};

fn link(kind: &str, file: &[u8]) -> String {
    let data = BASE64_STANDARD.encode(file);
    format!("<image width='100' height='100' href='data:{kind};base64,{data}'/>")
}

#[test]
fn a_drawing_gets_the_size_that_the_program_wants() {
    let content = "<rect width='20' height='10' fill='#ff0000'/>\
        <rect x='20' width='20' height='10' fill='#0000ff' fill-opacity='.5'/>";
    let text = svg("width='40' height='20'", content);
    let drawing = open(&text).unwrap();
    assert_eq!(drawing.size(), (40.0, 20.0));
    for side in [40, 400, 1, 7] {
        let picture = drawing
            .draw(&DrawRequest::with_longest_side(side), &Stop::new())
            .unwrap();
        let other = (side as f32 / 2.0).round() as u32;
        assert_eq!(size(&picture), (side, other));
        assert_eq!(picture.not_shown, []);
    }
    let picture = draw(&text, 40).unwrap();
    assert_eq!(at(&picture, 5, 5), [255, 0, 0, 255]);
    // The colors are not multiplied with alpha.
    let [red, green, blue, alpha] = at(&picture, 30, 5);
    assert_eq!([red, green, blue], [0, 0, 255]);
    assert!((127..=128).contains(&alpha));
    assert_eq!(at(&picture, 30, 15), [0; 4]);
}

/// The flag of Finland in a collection of clip art has such a form.
#[test]
fn a_form_far_away_does_not_disturb() {
    let far = "<rect y='-2800456' width='7472763' height='66033' fill='url(#a)'/>";
    let near = "<linearGradient id='a'><stop/></linearGradient><rect width='100' height='50'/>";
    let picture = draw(&square(&format!("{far}{near}")), 2000).unwrap();
    assert_eq!(painted(&picture), 2000 * 1000);
}

#[test]
fn a_drawing_has_the_size_that_its_file_gives() {
    let rect = "<rect x='10' y='5' width='50' height='20'/>";
    for (attributes, wanted) in [
        ("width='30' height='60'", (30.0, 60.0)),
        ("width='1in' height='25.4mm'", (96.0, 96.0)),
        ("width='30' viewBox='0 0 10 20'", (30.0, 60.0)),
        ("height='30' viewBox='0 0 10 20'", (15.0, 30.0)),
        ("viewBox='5 5 10 20'", (10.0, 20.0)),
        ("width='50%' height='100%' viewBox='0 0 10 20'", (5.0, 20.0)),
        ("", (60.0, 25.0)),
    ] {
        assert_eq!(
            open(&svg(attributes, rect)).unwrap().size(),
            wanted,
            "{attributes}"
        );
    }
    assert_eq!(open(&svg("", "")).unwrap().size(), (100.0, 100.0));
}

#[test]
fn a_file_is_known_in_the_forms_that_programs_write() {
    let rect = "<rect width='100' height='100'/>";
    let plain = square(rect);
    let wide = |text: &str| -> Vec<u8> {
        let units = std::iter::once(0xfeff).chain(text.encode_utf16());
        units.flat_map(u16::to_le_bytes).collect()
    };
    let doctype = "<!DOCTYPE svg PUBLIC '-//W3C//DTD SVG 1.1//EN' 'svg11.dtd' [\
        <!ENTITY ns 'http://www.w3.org/2000/svg'>]>";
    let files = [
        plain.clone().into_bytes(),
        format!("\u{feff}\n<?xml version='1.0'?><!-- x -->{plain}").into_bytes(),
        format!("{doctype}<svg xmlns='&ns;' width='100' height='100'>{rect}</svg>").into_bytes(),
        "<s:svg xmlns:s='http://www.w3.org/2000/svg' width='100' height='100'>\
            <s:rect width='100' height='100'/></s:svg>"
            .into(),
        wide(&plain),
        // Old programs forget the namespace.
        format!("<svg width='100' height='100'>{rect}</svg>").into_bytes(),
        format!("<?xml version='1.0'?>\n<svg\nwidth='100' height='100'>{rect}</svg>").into_bytes(),
    ];
    for file in files {
        let what = String::from_utf8_lossy(&file).into_owned();
        assert_eq!(Format::detect(&file, None), Some(Format::Svg), "{what}");
        let drawing = Drawing::open(&file, |_| Fonts::new(), &Limits::default(), &Stop::new());
        let request = DrawRequest::with_longest_side(100);
        let picture = drawing.unwrap().draw(&request, &Stop::new()).unwrap();
        assert_eq!(painted(&picture), 100 * 100, "{what}");
    }
    assert_eq!(Format::from_extension("SVG"), Some(Format::Svg));
    for other in ["", "<svg", "<html><svg/></html>", "GIF89a", "<rss></rss>"] {
        let error = open(other).err().unwrap();
        let is_wanted = matches!(error, Error::UnknownFormat | Error::EndMissing);
        assert!(is_wanted, "{other}: {error}");
    }
    assert!(matches!(
        open("<svg xmlns='http://www.w3.org/2000/svg'><g>"),
        Err(Error::EndMissing)
    ));
    assert!(matches!(
        open(&square("<g></a>")),
        Err(Error::Damaged { .. })
    ));
    // It has no pixels.
    let mut file = plain.as_bytes().to_vec();
    file.resize(5000, b' ');
    let file = PictureFile::from_bytes(&file, None, &Limits::default(), &Stop::new());
    assert!(matches!(file, Err(Error::NotSupported { .. })));
}

#[test]
fn only_a_drawing_with_words_asks_for_fonts() {
    let asked = Cell::new(0);
    let fonts = |_: &WantedFonts| {
        asked.set(asked.get() + 1);
        open_sans()
    };
    let text = square("<title>Name</title><rect width='9' height='9' font-family='A'/>");
    open_with(&text, fonts, &Limits::default()).unwrap();
    assert_eq!(asked.get(), 0);

    let text = square(
        "<style>.a { font: bold 12px/1.5 'Two Words', serif } text { font-family: inherit }</style>\
        <text y='50' style='font-family:Arial, sans-serif'>ab<tspan class='a'>c b</tspan></text>",
    );
    let wanted = Cell::new(WantedFonts::default());
    let fonts = |found: &WantedFonts| {
        asked.set(asked.get() + 1);
        wanted.set(found.clone());
        open_sans()
    };
    open_with(&text, fonts, &Limits::default()).unwrap();
    assert_eq!(asked.get(), 1);
    let wanted = wanted.into_inner();
    assert_eq!(
        wanted.families,
        ["Arial", "sans-serif", "Two Words", "serif"]
    );
    assert_eq!(wanted.letters.into_iter().collect::<String>(), " abc");
}

#[test]
fn words_without_a_font_are_named() {
    let text = square("<text y='50' font-size='30'>Ein Bär 猫猫</text>");
    let drawing = open(&text).unwrap();
    assert_eq!(drawing.text(), "Ein Bär 猫猫");
    let missing = |count, known: &str| NotShown::Characters {
        count,
        known: known.chars().collect(),
    };
    assert_eq!(drawing.not_shown(), [missing(2, "猫")]);
    let request = DrawRequest::with_longest_side(100);
    let picture = drawing.draw(&request, &Stop::new()).unwrap();
    assert_eq!(picture.not_shown, drawing.not_shown());
    assert!(painted(&picture) > 200);

    // Without any font, nothing is drawn, and the words are still there.
    let drawing = open_with(&text, |_| Fonts::new(), &Limits::default()).unwrap();
    assert_eq!(drawing.text(), "Ein Bär 猫猫");
    assert_eq!(drawing.not_shown(), [missing(8, "BEinrä猫")]);
    let picture = drawing.draw(&request, &Stop::new()).unwrap();
    assert_eq!(painted(&picture), 0);

    // A text of which nothing can be drawn.
    let only = open(&square("<text y='50'>猫</text>")).unwrap();
    assert_eq!(
        (only.text(), only.not_shown()),
        ("猫", &[missing(1, "猫")][..])
    );
    // Signs without a form are not missing.
    let joined = open(&square("<text y='50'>a\u{200d}b\u{ad}\u{feff}</text>")).unwrap();
    assert_eq!(joined.not_shown(), []);

    // A file that is no font, and one that is not there.
    let mut fonts = Fonts::new();
    fonts.add_bytes(b"no font".to_vec());
    fonts.add_file("/this/file/is/not/there.ttf");
    let drawing = open_with(&text, |_| fonts, &Limits::default()).unwrap();
    assert_eq!(drawing.not_shown(), [missing(8, "BEinrä猫")]);
}

/// The library stops at the first letter that no font has.
#[test]
fn each_letter_without_a_font_is_named() {
    let check = |words: &str, count, known: &str| {
        let fonts = |_: &WantedFonts| {
            let mut fonts = open_sans();
            fonts.add_bytes(font_with("☃☀"));
            fonts
        };
        let text = square(&format!("<text y='50' font-size='30'>{words}</text>"));
        let drawing = open_with(&text, fonts, &Limits::default()).unwrap();
        let known: Vec<_> = known.chars().collect();
        let wanted = (count > 0).then_some(NotShown::Characters { count, known });
        assert_eq!(drawing.not_shown(), wanted.as_slice(), "{words}");
        let picture = drawing.draw(&DrawRequest::with_longest_side(200), &Stop::new());
        painted(&picture.unwrap())
    };
    let snowman = check("☃", 0, "");
    assert!(snowman > 100);
    check("猫犬鳥猫", 4, "犬猫鳥");
    // The others are drawn, also those behind the one that is missing.
    assert!(check("猫☃", 1, "猫") >= snowman);
    assert!(check("猫a犬☃☀", 2, "犬猫") > 2 * snowman);
    // A letter with a sign above it, and a sign that no font has.
    check("a\u{f39}", 1, "\u{f39}");
    // Nobody sees this one.
    check("a\u{83}", 0, "");
    // Both are the same letter, and the font needs only one of them.
    for letter in ["\u{e9}", "e\u{301}"] {
        assert!(check(letter, 0, "") > 100, "{letter}");
    }
}

/// Many drawings can share a font, so nobody has to copy it.
#[test]
fn a_font_can_be_given_in_each_form_that_has_its_bytes() {
    let shared: std::sync::Arc<[u8]> = OPEN_SANS.into();
    let text = square("<text y='50' font-family='Open Sans'>Words</text>");
    let ink = |change: &dyn Fn(&mut Fonts)| {
        let mut fonts = Fonts::new();
        change(&mut fonts);
        let drawing = open_with(&text, |_| fonts, &Limits::default()).unwrap();
        assert_eq!(drawing.not_shown(), []);
        let request = DrawRequest::with_longest_side(100);
        painted(&drawing.draw(&request, &Stop::new()).unwrap())
    };
    let all = [
        ink(&|fonts| fonts.add_bytes(OPEN_SANS)),
        ink(&|fonts| fonts.add_bytes(OPEN_SANS.to_vec())),
        ink(&|fonts| fonts.add_bytes(shared.clone())),
    ];
    assert!(all[0] > 100 && all == [all[0]; 3], "{all:?}");
}

#[test]
fn a_font_can_stand_for_another_one() {
    let ink = |family: &str, change: fn(&mut Fonts)| {
        let text = square(&format!(
            "<text y='50' font-size='30' font-family='{family}'>WWW</text>"
        ));
        let mut fonts = Fonts::new();
        fonts.add_bytes(OPEN_SANS.to_vec());
        change(&mut fonts);
        let drawing = open_with(&text, |_| fonts, &Limits::default()).unwrap();
        let request = DrawRequest::with_longest_side(100);
        let picture = drawing.draw(&request, &Stop::new()).unwrap();
        (painted(&picture), picture.not_shown.is_empty())
    };
    let (own, is_complete) = ink("Open Sans", |_| ());
    assert!(own > 300 && is_complete);
    assert_eq!(
        ink("Arial", |fonts| fonts.add_name("Arial", "Open Sans")),
        (own, true)
    );
    assert_eq!(
        ink("monospace", |fonts| fonts
            .set_usual(UsualFont::Monospace, "Open Sans")),
        (own, true)
    );
}

#[test]
fn a_drawing_says_what_it_does_not_show() {
    let rect = "<rect width='10' height='10'/>";
    let outside = |count| NotShown::Outside { count };
    let html = "<foreignObject width='9' height='9'>\
        <p xmlns='http://www.w3.org/1999/xhtml'>Words</p></foreignObject>";
    let long: [(&str, &[NotShown]); 14] = [
        (rect, &[]),
        ("<script>let a = 1;</script>", &[NotShown::Script]),
        ("<rect onclick='a()'/>", &[NotShown::Script]),
        ("<a href='javascript:a()'/>", &[NotShown::Script]),
        ("<a href='https://example.org/'/>", &[]),
        ("<animate attributeName='x'/>", &[NotShown::Movement]),
        (
            "<style>@keyframes a { from { x: 1 } }</style>",
            &[NotShown::Movement],
        ),
        (html, &[NotShown::Html { count: 1 }]),
        ("<image href='https://example.org/a.png'/>", &[outside(1)]),
        ("<use href='other.svg#a'/>", &[outside(1)]),
        ("<style>@import 'a.css';</style>", &[outside(1)]),
        ("<rect fill='url(a.svg#b)'/>", &[outside(1)]),
        ("<flowRoot/>", &[NotShown::Parts { count: 1 }]),
        ("<font/><mesh/>", &[NotShown::Parts { count: 2 }]),
    ];
    for (content, wanted) in long {
        let drawing = open(&square(content)).unwrap();
        assert_eq!(drawing.not_shown(), wanted, "{content}");
    }
    // The words of a part that is not drawn can still be found.
    assert_eq!(open(&square(html)).unwrap().text(), "Words");
}

/// Drawing programs write a second form of the same words, for a viewer that does not know HTML.
#[test]
fn html_with_another_form_has_a_note_if_words_are_missing() {
    let html = |attributes: &str, words: &str| {
        format!(
            "<foreignObject width='9' height='9' {attributes}>\
             <p xmlns='http://www.w3.org/1999/xhtml'>{words}</p></foreignObject>"
        )
    };
    let long = &html("", "All\n <b>words</b>");
    let feature = "http://www.w3.org/TR/SVG11/feature#Extensibility";
    let of_draw_io = &html(&format!("requiredFeatures='{feature}'"), "All words");
    let of_adobe = &html(
        "requiredExtensions='http://ns.adobe.com/AdobeIllustrator/10.0/'",
        "x",
    );
    let group = "<g requiredExtensions='x'><text y='50'>Other</text></g>";
    let image = "<image width='9' height='9' href='data:image/png;base64,AAAA'/>";
    for (inside, words, count) in [
        (
            format!("{long}<text y='50'>All words</text>"),
            "All words",
            0,
        ),
        (
            format!("{long}<text y='50'>All...</text>"),
            "All...\nAll words",
            1,
        ),
        (
            format!("{of_draw_io}<text y='50'>All...</text>"),
            "All...\nAll words",
            1,
        ),
        // Nothing else can be shown.
        (format!("{long}{group}"), "All words", 1),
        (format!("{long}{long}"), "All words", 1),
        (format!("<title>Name</title>{long}"), "All words", 1),
        // A browser takes the first one that it knows.
        (format!("<text y='50'>Other</text>{long}"), "Other", 0),
        (format!("{of_adobe}<text y='50'>Other</text>"), "Other", 0),
        (
            "<text y='50' systemLanguage='de'>Anderer</text><text y='50'>Other</text>".into(),
            "Other",
            0,
        ),
    ] {
        let drawing = open(&square(&format!("<switch>{inside}</switch>"))).unwrap();
        let wanted = (count > 0).then_some(NotShown::Html { count });
        assert_eq!(drawing.not_shown(), wanted.as_slice(), "{inside}");
        assert_eq!(drawing.text(), words, "{inside}");
    }
    // A picture of the words. It cannot be read here.
    let drawing = open(&square(&format!("<switch>{long}{image}</switch>"))).unwrap();
    assert_eq!(drawing.not_shown(), [NotShown::Images { count: 1 }]);
    assert_eq!(drawing.text(), "All words");
}

#[test]
fn no_other_file_is_opened() {
    let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("secret.png");
    std::fs::write(&path, encode(&picture(50, 50), ImageFormat::Png)).unwrap();
    let path = path.to_str().unwrap().replace('\\', "/");
    for address in [path.clone(), format!("file://{path}"), "secret.png".into()] {
        let text = square(&format!(
            "<image width='100' height='100' href='{address}'/>"
        ));
        let picture = draw(&text, 100).unwrap();
        assert_eq!(painted(&picture), 0, "{address}");
        assert_eq!(picture.not_shown, [NotShown::Outside { count: 1 }]);
    }
    let entity = format!(
        "<!DOCTYPE svg [<!ENTITY a SYSTEM 'file://{path}'>]>{}",
        square("<text y='50'>&a;</text>")
    );
    assert!(matches!(open(&entity), Err(Error::Damaged { .. })));
}

#[test]
fn pictures_inside_are_read_by_this_crate() {
    let image = picture(50, 50);
    let png = encode(&image, ImageFormat::Png);
    let rgb = DynamicImage::from(image.to_rgb8());
    for (kind, file) in [
        ("image/png", png.clone()),
        ("image/jpeg", encode(&rgb, ImageFormat::Jpeg)),
        // Neither the name of the kind nor the library counts.
        ("image/png", encode(&rgb, ImageFormat::Bmp)),
        ("image/tiff", common::tiff(&rgb, 5, None)),
    ] {
        let found = draw(&square(&link(kind, &file)), 50).unwrap();
        assert_eq!(found.not_shown, [], "{kind}");
        let [red, green, _, alpha] = at(&found, 25, 25);
        assert!(red.abs_diff(100) < 40 && green.abs_diff(125) < 40 && alpha == 255);
    }
    let deep = encode(&DynamicImage::from(image.to_rgba16()), ImageFormat::Png);
    let found = draw(&square(&link("image/png", &deep)), 50).unwrap();
    assert_eq!(found.not_shown, [NotShown::Depth { bits: 16 }]);
    assert_eq!(painted(&found), 50 * 50);

    let cut = &png[..png.len() / 2];
    let inner = square("<rect width='9' height='9'/>");
    for wrong in [cut, b"no picture", inner.as_bytes()] {
        let content = [link("image/png", wrong), link("image/png", &png)].concat();
        let found = draw(&square(&content), 50).unwrap();
        assert_eq!(found.not_shown, [NotShown::Images { count: 1 }]);
        // The other one is there.
        assert_eq!(painted(&found), 50 * 50);
    }
    // All pictures together have the limit of one.
    let mut limits = Limits::default();
    limits.pixels = 6000;
    let pictures = [ImageFormat::Png, ImageFormat::Jpeg, ImageFormat::Bmp];
    let pictures = pictures.map(|format| link("image/png", &encode(&rgb, format)));
    // One that is there many times counts once.
    let two = square(&pictures[..2].concat().repeat(9));
    assert!(open_with(&two, |_| Fonts::new(), &limits).is_ok());
    let error = open_with(&square(&pictures.concat()), |_| Fonts::new(), &limits).err();
    let Some(Error::Limit { kind, needed, .. }) = error else {
        panic!("{error:?}");
    };
    assert_eq!((kind, needed), (LimitKind::Pixels, Some(7500)));

    // One that cannot be read costs as much as a good one, and also only once.
    let bad = link("image/png", &png[..png.len() - 40]).replace("<image", "<image id='a'");
    let many = square(&format!("{bad}{}", "<use href='#a'/>".repeat(400)));
    let found = open_with(&many, |_| Fonts::new(), &limits).unwrap();
    assert_eq!(found.not_shown(), [NotShown::Images { count: 1 }]);
    let cut = [40, 41, 42].map(|cut| link("image/png", &png[..png.len() - cut]));
    assert!(open_with(&square(&cut.concat()), |_| Fonts::new(), &limits).is_err());
    let no_data = "<image width='9' height='9' href='data:image/png;base64,!!!!'/>";
    let found = open(&square(no_data)).unwrap();
    assert_eq!(found.not_shown(), [NotShown::Images { count: 1 }]);
}

/// The letters of a picture can look like a large number, such as `+5e12`.
#[test]
fn a_picture_is_no_number() {
    let mut random = 1_u32;
    let noise = image::RgbImage::from_fn(300, 200, |_, _| {
        random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        image::Rgb([
            (random >> 8) as u8,
            (random >> 16) as u8,
            (random >> 24) as u8,
        ])
    });
    let content = link("image/png", &encode(&noise.into(), ImageFormat::Png));
    let picture = draw(&square(&content), 300).unwrap();
    assert_eq!((painted(&picture), picture.not_shown), (300 * 200, vec![]));
}

/// A card with a shadow, as Figma writes it, in the size of a large preview.
#[test]
fn a_shadow_over_the_whole_drawing_is_not_too_much() {
    let text = square(
        "<filter id='f' x='0' y='0' width='100' height='100' filterUnits='userSpaceOnUse' \
         color-interpolation-filters='sRGB'><feFlood flood-opacity='0' result='a'/>\
         <feColorMatrix in='SourceAlpha' values='0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 127 0' \
         result='b'/><feOffset dy='4'/><feGaussianBlur stdDeviation='2'/>\
         <feComposite in2='b' operator='out'/>\
         <feColorMatrix values='0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0.25 0'/>\
         <feBlend in2='a' result='c'/><feBlend in='SourceGraphic' in2='c'/></filter>\
         <g filter='url(#f)'><rect x='4' width='92' height='92' rx='8' fill='#fff'/></g>",
    );
    assert!(draw(&text, 2048).is_ok());
}

#[test]
fn the_limits_of_the_caller_count() {
    let text = square("<rect width='100' height='100'/>");
    let limit = |change: fn(&mut Limits), side| {
        let mut limits = Limits::default();
        change(&mut limits);
        let drawing = open_with(&text, |_| Fonts::new(), &limits)?;
        drawing.draw(&DrawRequest::with_longest_side(side), &Stop::new())
    };
    assert!(limit(|_| (), 1000).is_ok());
    for (change, wanted) in [
        (
            (|limits| limits.input_bytes = 50) as fn(&mut Limits),
            LimitKind::InputBytes,
        ),
        (|limits| limits.pixels = 999_999, LimitKind::Pixels),
        (|limits| limits.longest_side = 999, LimitKind::LongestSide),
        (
            |limits| limits.decoder_bytes = 3_999_999,
            LimitKind::DecoderBytes,
        ),
    ] {
        let error = limit(change, 1000).err();
        assert!(
            matches!(error, Some(Error::Limit { kind, .. }) if kind == wanted),
            "{error:?}"
        );
    }
}

#[test]
fn a_stop_ends_the_work() {
    let text = square("<text y='50'>Words</text>");
    let stopped = Stop::new();
    stopped.stop();
    let late = Stop::new().with_deadline(Instant::now());
    let drawing = open(&text).unwrap();
    for (stop, is_late) in [(&stopped, false), (&late, true)] {
        let results = [
            Drawing::open(text.as_bytes(), |_| open_sans(), &Limits::default(), stop).err(),
            drawing.draw(&DrawRequest::with_longest_side(9), stop).err(),
        ];
        for error in results {
            let is_wanted = match error {
                Some(Error::Stopped) => !is_late,
                Some(Error::OutOfTime) => is_late,
                _ => false,
            };
            assert!(is_wanted, "{error:?}");
        }
    }
    // The program can also stop while it looks for fonts.
    let stop = Stop::new();
    let fonts = |_: &WantedFonts| {
        stop.stop();
        open_sans()
    };
    let error = Drawing::open(text.as_bytes(), fonts, &Limits::default(), &stop).err();
    assert!(matches!(error, Some(Error::Stopped)), "{error:?}");
}

/// `content` inside of itself, so many times.
fn nested(levels: usize, start: &str, end: &str) -> String {
    square(&format!(
        "{}<rect width='9' height='9'/>{}",
        start.repeat(levels),
        end.repeat(levels)
    ))
}

/// Each element shows the one before it twice.
fn doubled(kind: &str, attribute: &str) -> String {
    let mut text = String::from("<defs><rect id='a0' width='9' height='9'/>");
    for index in 1..40 {
        let before = index - 1;
        let inner = match kind {
            "g" => format!("<use href='#a{before}'/>").repeat(2),
            _ => format!("<rect width='9' height='9' {attribute}='url(#a{before})'/>").repeat(2),
        };
        write!(
            text,
            "<{kind} id='a{index}' width='9' height='9'>{inner}</{kind}>"
        )
        .unwrap();
    }
    let last = match kind {
        "g" => "<use href='#a39'/>".to_owned(),
        _ => format!("<rect width='9' height='9' {attribute}='url(#a39)'/>"),
    };
    square(&format!("{text}</defs>{last}"))
}

/// Many elements use a thing. A part of it was shown before, so its weight is known already.
fn known_before(kind: &str, attribute: &str) -> String {
    let rects = "<rect width='9' height='9'/>".repeat(6000);
    let users = match kind {
        "marker" => format!("<path d='M0 0h9' {attribute}='url(#a)'/>"),
        _ => format!("<rect width='9' height='9' {attribute}='url(#a)'/>"),
    };
    square(&format!(
        "<use href='#x'/><{kind} id='a' width='9' height='9'><g id='x'>{rects}</g></{kind}>{}",
        users.repeat(6000)
    ))
}

/// The same with masks inside of each other.
fn masks_with_known_parts() -> String {
    let mut text = String::from("<rect id='x0' width='9' height='9'/>");
    for index in 1..12 {
        let before = index - 1;
        let user = format!("<rect width='9' height='9' mask='url(#a{before})'/>").repeat(8);
        write!(
            text,
            "<use href='#x{index}'/><mask id='a{index}'><g id='x{index}'>{user}</g></mask>"
        )
        .unwrap();
    }
    square(&format!(
        "{text}<rect width='9' height='9' mask='url(#a11)'/>"
    ))
}

/// Each of these files is small, and would need more memory or time than anybody has.
#[test]
fn a_file_that_wants_too_much_is_refused_at_once() {
    let many = |count: usize, one: &str| square(&one.repeat(count));
    let rect = "<rect width='9' height='9'/>";
    let points = |count: usize| {
        let mut path = String::from("M0 0");
        for index in 0..count {
            write!(path, "L{} {}", index * 7919 % 100, index * 104_729 % 100).unwrap();
        }
        path
    };
    let mut entities = String::from("<!DOCTYPE svg [<!ENTITY a0 'aaaaaaaaaa'>");
    for index in 1..20 {
        let before = format!("&a{};", index - 1).repeat(10);
        write!(entities, "<!ENTITY a{index} '{before}'>").unwrap();
    }
    let entities = format!("{entities}]>{}", square("<text>&a19;</text>"));
    let filter = |inside: &str| {
        square(&format!(
            "<filter id='a'>{inside}</filter><rect width='100' height='100' filter='url(#a)'/>"
        ))
    };
    let files = [
        ("entities", entities),
        ("copies of copies", doubled("g", "")),
        ("masks of masks", doubled("mask", "mask")),
        ("clips of clips", doubled("clipPath", "clip-path")),
        ("patterns of patterns", doubled("pattern", "fill")),
        ("levels", nested(100_000, "<g>", "</g>")),
        ("levels with alpha", nested(199, "<g opacity='.5'>", "</g>")),
        ("elements", many(300_000, "<rect/>")),
        (
            "lines that cross",
            square(&format!("<path d='{}'/>", points(20_000))),
        ),
        (
            "dashes",
            square(
                "<path d='M0 0H90000000' stroke='red' stroke-width='3' stroke-dasharray='.0001'/>",
            ),
        ),
        (
            "a long text",
            square(&format!("<text>{}</text>", "ab ".repeat(40_000))),
        ),
        (
            "arcs",
            square(&format!(
                "<path d='M0 0{}'/>",
                "A.000001 1000 0 0 1 100 0".repeat(50_000)
            )),
        ),
        (
            "numbers",
            square("<g transform='scale(1e30)'><rect width='1e30' height='9'/></g>"),
        ),
        (
            "a curve that is far away",
            square("<path d='M0 0C9000000 1 5 9000000 9 9' stroke='red'/>"),
        ),
        (
            "noise",
            filter("<feTurbulence baseFrequency='.1' numOctaves='100000'/>"),
        ),
        (
            "a filter with many steps",
            filter(&"<feGaussianBlur stdDeviation='5'/>".repeat(3000)),
        ),
        ("a mask with a known part", known_before("mask", "mask")),
        (
            "a pattern with a known part",
            known_before("pattern", "fill"),
        ),
        (
            "a marker with a known part",
            known_before("marker", "marker-start"),
        ),
        ("masks of masks with known parts", masks_with_known_parts()),
        (
            "a marker with the paint of its line",
            square(&format!(
                "<pattern id='p' width='.1' height='.1'>{}</pattern><marker id='m'>{}</marker>\
                 <g fill='url(#p)'><path marker-mid='url(#m)' d='{}'/></g>",
                rect.repeat(1000),
                "<rect width='9' height='9' stroke='context-fill'/>".repeat(3),
                points(2000)
            )),
        ),
        (
            "a marker at each piece of an arc",
            square(&format!(
                "<marker id='m'>{}</marker><path marker-mid='url(#m)' d='M0 0{}'/>",
                rect.repeat(1000),
                "A.001 1000 0 0 1 9 9".repeat(100)
            )),
        ),
        (
            "a copy with the paint of its place",
            square(&format!(
                "<pattern id='p' width='.1' height='.1'>{}</pattern><defs><g id='a'>{}</g></defs>\
                 <use href='#a' stroke='url(#p)'/>",
                rect.repeat(1000),
                "<rect width='9' height='9' fill='context-stroke'/>".repeat(1000),
            )),
        ),
        (
            "names that are replaced",
            square(&format!(
                "<style>*{{--e:{};fill:{}}}</style>{}",
                "a".repeat(90),
                "var(--e) ".repeat(95),
                "<g/>".repeat(8000)
            )),
        ),
        (
            "long names that are replaced",
            square(&format!(
                "<style>*{{--a:{}}} g{{font-family:var(--a);display:var(--a)}}</style>{}",
                "a".repeat(9900),
                "<g/>".repeat(80_000)
            )),
        ),
        (
            "many masks in many groups",
            square(&format!(
                "{}{}{}",
                "<g x='1' y='1' rx='1' ry='1' cx='1' cy='1' r='1'>".repeat(190),
                "<mask/>".repeat(150_000),
                "</g>".repeat(190)
            )),
        ),
        (
            "many selectors",
            square(&format!(
                "<style>{}{{fill:red}}</style>",
                "a,".repeat(2_000_000)
            )),
        ),
        (
            "many formats",
            format!(
                "<svg xmlns='http://www.w3.org/2000/svg' {}>{}</svg>",
                (0..1000)
                    .map(|it| format!("xmlns:a{it}='a' "))
                    .collect::<String>(),
                "<g xmlns=''/>".repeat(190_000)
            ),
        ),
    ];
    for (name, text) in files {
        let start = Instant::now();
        let error = draw(&text, 2000).err();
        // Without the limits, the fastest of them needs minutes.
        assert!(start.elapsed() < Duration::from_secs(20), "{name}");
        let is_refused = matches!(
            error,
            Some(Error::Limit { .. } | Error::NotSupported { .. } | Error::Damaged { .. })
        );
        assert!(is_refused, "{name}: {error:?}");
    }
}

/// The part that would show itself is left out, and all others are there.
#[test]
fn a_circle_of_references_is_cut() {
    let rect = "<rect width='100' height='100'/>";
    for circle in [
        "<g id='a'><use href='#b'/></g><g id='b'><use href='#a'/><use href='#a'/></g>",
        "<g id='a'><use href='#a'/></g>",
        "<use id='a' href='#b'/><use id='b' href='#a'/>",
        "<mask id='a'><rect width='9' height='9' mask='url(#a)'/></mask>\
         <rect width='9' height='9' mask='url(#a)'/>",
        "<pattern id='a' width='9' height='9'><rect width='9' height='9' fill='url(#a)'/></pattern>\
         <rect width='9' height='9' fill='url(#a)'/>",
        "<linearGradient id='a' href='#b'/><linearGradient id='b' href='#a'/>\
         <rect width='9' height='9' fill='url(#a)'/>",
    ] {
        let picture = draw(&square(&format!("{circle}{rect}")), 10).unwrap();
        assert_eq!(painted(&picture), 100, "{circle}");
    }
}

/// The library copies a thing for each element that uses it. So one large thing and many small
/// elements are as bad as millions of large ones.
#[test]
fn a_large_thing_with_many_copies_ends_soon() {
    let rect = "<rect width='9' height='9'/>";
    let (large, many) = (rect.repeat(3000), 3000);
    let long = "L9 9".repeat(100_000);
    let paths = "<path d='M0 0h9'/>".repeat(20_000);
    let sheet = |style: &str, content: &str| square(&format!("<style>{style}</style>{content}"));
    let used = |thing: &str| square(&format!("{thing}{}", "<use href='#a'/>".repeat(20_000)));
    let pattern = format!("<pattern id='p' width='.1' height='.1'>{large}</pattern>");
    let marker = format!("<marker id='m'>{large}</marker>");
    let rects = rect.repeat(many);
    let masked = |name: &str| format!("<rect width='9' height='9' mask='url(#{name})'/>");
    let mask = |name: &str, content: &str| format!("<mask id='{name}'>{content}</mask>");
    let files = [
        (
            "a value of a style sheet",
            sheet(&format!("path{{clip-path:path('M0 0{long}')}}"), &paths),
        ),
        (
            "a value with braces in it",
            sheet(&format!("path{{clip-path:path('}} x{{{long}')}}"), &paths),
        ),
        (
            "a value for a class",
            sheet(
                &format!(".a{{font-family:'{long}'}}"),
                &"<path class='b a' d='M0 0h9'/>".repeat(20_000),
            ),
        ),
        (
            "a long path",
            used(&format!("<path id='a' d='M0 0{long}'/>")),
        ),
        (
            "a long text",
            used(&format!("<text id='a' y='9'>{}</text>", "ab ".repeat(2000))),
        ),
        (
            "a pattern of a group",
            square(&format!("{pattern}<g fill='url(#p)'>{rects}</g>")),
        ),
        (
            "a pattern of a group in its style",
            square(&format!(
                "{pattern}<g style='x:y;stroke:url(#p)'>{rects}</g>"
            )),
        ),
        (
            "a pattern of a group in a style sheet",
            sheet("g{fill:url(#p)}", &format!("{pattern}<g>{rects}</g>")),
        ),
        (
            "a marker for each point",
            square(&format!(
                "{marker}<path marker-mid='url(#m)' d='M0 0{}'/>",
                "L9 9".repeat(many)
            )),
        ),
        (
            "a marker for each point of a polyline",
            square(&format!(
                "{marker}<polyline style='marker:url(#m)' points='{}'/>",
                "1 1 ".repeat(many)
            )),
        ),
        (
            "two elements with the same name",
            square(&format!(
                "{}{}{}{}",
                mask("a", &large),
                mask("b", &masked("a").repeat(many)),
                mask("a", rect),
                masked("b")
            )),
        ),
        (
            "a name with a space of another language",
            square(&format!(
                "{}{}{}",
                mask("a\u{2003}", &large),
                mask("b", &masked("a\u{2003}").repeat(many)),
                masked("b")
            )),
        ),
        (
            "a value that is inherited",
            square(&format!(
                "<g stroke='red' stroke-dasharray='{}'>{paths}</g>",
                "1 ".repeat(20_000)
            )),
        ),
        (
            "a value that is inherited from a style",
            square(&format!(
                "<g style=\"font-family:'{}'\">{}</g>",
                "a','".repeat(20_000),
                "<text y='9'>a</text>".repeat(20_000)
            )),
        ),
        (
            "a selector with a choice of parents",
            sheet(
                &format!("x {} rect{{fill:red}}", "g ".repeat(8)),
                &format!("{}{rect}{}", "<g>".repeat(150), "</g>".repeat(150)),
            ),
        ),
        (
            "a long selector",
            sheet(&format!("{}{{x:y}}", "rect + ".repeat(9000)), &rects),
        ),
        (
            "long classes and many rules",
            sheet(
                &".b{x:y}".repeat(3000),
                &format!("<rect class='{}'/>", "a ".repeat(1500)).repeat(1500),
            ),
        ),
        (
            "copies of a thing with many comments",
            square(&format!(
                "<g id='a'>{}</g>{}",
                "<!---->".repeat(200_000),
                "<use href='#a'/>".repeat(many)
            )),
        ),
        (
            "the text of another element",
            square(&format!(
                "<g id='a' display='none'>{}</g>{}",
                "ab ".repeat(700),
                "<text><tref href='#a'/></text>".repeat(2000)
            )),
        ),
        (
            "spaces that are kept",
            square(&format!(
                "<text xml:space='preserve'>a{}b</text>",
                " ".repeat(200_000)
            )),
        ),
        (
            "a style for each letter",
            square(&format!(
                "<text>{}</text>",
                "<tspan>a</tspan>".repeat(10_000)
            )),
        ),
        (
            "letters on a long path",
            square(&format!(
                "<path id='a' d='M0 0{}'/><text><textPath href='#a'>{}</textPath></text>",
                "L9 9".repeat(100_000),
                "a".repeat(9000)
            )),
        ),
        (
            "a list of filters for each element",
            square(&format!("<rect style='filter:{}'/>", "blur(1px) ".repeat(300)).repeat(300)),
        ),
        (
            "names for all elements",
            sheet(
                &format!(
                    "*{{{}}}",
                    (0..3000)
                        .map(|it| format!("--a{it}:b;"))
                        .collect::<String>()
                ),
                &rects,
            ),
        ),
        (
            "a name that doubles its value",
            sheet(
                &format!(
                    "*{{{}--a40:red;fill:var(--a0)}}",
                    (0..40)
                        .map(|it| format!("--a{it}:var(--a{0}) var(--a{0});", it + 1))
                        .collect::<String>()
                ),
                &rects,
            ),
        ),
        (
            "gradients that lead to each other",
            square(&format!(
                "{}{}",
                (0..5000)
                    .map(|it| format!("<linearGradient id='g{it}' href='#g{}'/>", it + 1))
                    .collect::<String>(),
                "<rect width='9' height='9' fill='url(#g0)'/>".repeat(many)
            )),
        ),
        (
            "letters that no font has",
            square(
                &(0..9000)
                    .filter_map(|it| char::from_u32(0x4e00 + it))
                    .map(|c| format!("<text>{c}</text>"))
                    .collect::<String>(),
            ),
        ),
        (
            "many elements with the same name",
            square(&"<g id='a'><use href='#a'/></g>".repeat(50_000)),
        ),
    ];
    for (name, text) in files {
        let start = Instant::now();
        let error = open(&text).err();
        assert!(start.elapsed() < Duration::from_secs(20), "{name}");
        // Some of them cost little here, and are drawn.
        let is_right = matches!(
            error,
            None | Some(
                Error::Limit {
                    kind: LimitKind::WorkTime,
                    ..
                } | Error::NotSupported { .. }
            )
        );
        assert!(is_right, "{name}: {error:?}");
    }
    // A layer of a map, or a style sheet of a drawing program, is not like that.
    let text = square(&format!(
        "<style>/* {{}} */ .a{{fill:url(#p)}}</style><pattern id='p' width='9' height='9'>{rect}\
        </pattern><g mask='url(#a)'>{}</g>{}",
        "<rect class='a' width='9' height='9'/>".repeat(many),
        mask("a", rect)
    ));
    assert!(draw(&text, 100).is_ok());
}

/// The crate looks at the file before the library does. These would keep a simple search busy.
#[test]
fn a_file_cannot_keep_the_crate_itself_busy() {
    let files = [
        format!("<path style='{}'/>", "font:a ".repeat(500_000)),
        format!("<style>.a{{{}}}</style>", "font:".repeat(500_000)),
        format!("<path fill='{}'/>", "url(#a".repeat(500_000)),
        format!(
            "<style>path{{fill:{}}}</style>{}",
            "url(#a) ".repeat(50_000),
            "<path/>".repeat(5000)
        ),
        format!(
            "<style>{}{{x:{}}}</style>",
            ".b,".repeat(300_000),
            "a ".repeat(100_000)
        ),
        format!("<switch>{}</switch>", "<foreignObject/>".repeat(100_000)),
        format!(
            "{}{}{}",
            "<text>".repeat(190),
            "a b ".repeat(100_000),
            "</text>".repeat(190)
        ),
        format!(
            "<text font-family='{}'>a</text>",
            (0..60_000).map(|it| format!("F{it},")).collect::<String>()
        ),
    ];
    for content in files {
        let start = Instant::now();
        let _ = open(&square(&content));
        let kind = &content[..30];
        assert!(start.elapsed() < Duration::from_secs(20), "{kind}");
    }
}

/// This is the stack that a second thread of a program has.
#[test]
fn the_deepest_drawing_fits_into_a_small_stack() {
    let thread = std::thread::Builder::new().stack_size(2 << 20);
    let work = || {
        for text in [
            nested(190, "<g>", "</g>"),
            nested(20, "<g opacity='.99'>", "</g>"),
            nested(190, "<svg width='100' height='100'>", "</svg>"),
        ] {
            let picture = draw(&text, 100).unwrap();
            assert!(painted(&picture) >= 81);
        }
        assert!(matches!(
            draw(&nested(200, "<g>", "</g>"), 100),
            Err(Error::NotSupported { .. })
        ));
    };
    thread.spawn(work).unwrap().join().unwrap();
}

/// The reader for XML copies the text of an entity for each time that it is named.
#[test]
fn the_reader_for_xml_cannot_be_kept_busy() {
    let with = |entities: &str, content: &str| {
        let start = Instant::now();
        let error = open(&format!("<!DOCTYPE svg [{entities}]>{}", square(content))).err();
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "{:?}",
            start.elapsed()
        );
        error
    };
    let entity = |name: &str, value: &str| format!("<!ENTITY {name} '{value}'>");
    // As drawing programs write the names of their formats.
    let usual = entity("ns", "http://www.w3.org/2000/svg");
    assert!(with(&usual, &"<g kind='&ns;'/>".repeat(1000)).is_none());
    let long = entity("a", &"b".repeat(200_000));
    let list = |count: usize, one: &str| -> String {
        (0..count).map(|it| format!(" {one}{it}=''")).collect()
    };
    let chain: String = (1..9)
        .map(|it| entity(&format!("a{it}"), &format!("&a{};", it - 1).repeat(10)))
        .collect();
    for error in [
        with(&long, &"<g kind='&a;'/>".repeat(20_000)),
        with(&long, &"&a;".repeat(20_000)),
        with(&(entity("a0", "words") + &chain), "<text>&a8;</text>"),
        with(&entity("a", "b").repeat(100_000), &"&a;".repeat(50_000)),
        // The reader compares each attribute with the others, and each name with all prefixes.
        with("", &format!("<g{}/>", list(60_000, "a"))),
        with("", &format!("<g a='>'{}/>", list(60_000, "a"))),
        with(
            "",
            &format!("<g{}>{}</g>", list(9000, "xmlns:a"), "<g/>".repeat(200_000)),
        ),
        with(
            &format!("<!ENTITY a \"<g{}/>\">", list(9000, "a")),
            &"&a;".repeat(80),
        ),
    ] {
        let is_right = matches!(
            error,
            Some(
                Error::Limit {
                    kind: LimitKind::WorkTime,
                    ..
                } | Error::NotSupported { .. }
            )
        );
        assert!(is_right, "{error:?}");
    }
}

#[test]
fn a_cut_or_changed_file_makes_no_panic() {
    let png = link("image/png", &encode(&picture(8, 8), ImageFormat::Png));
    let content = format!(
        "<defs><linearGradient id='g'><stop offset='0' stop-color='red'/><stop offset='1'/>\
        </linearGradient><mask id='m'><circle r='50' fill='#fff'/></mask>\
        <filter id='f'><feGaussianBlur stdDeviation='2'/></filter></defs>\
        <style>.a {{ fill: url(#g); font: 12px 'Open Sans' }}</style>\
        <path class='a' mask='url(#m)' d='M0 0A5 5 0 0 1 10 0C1 2 3 4 50 60z' stroke='blue'/>\
        <text class='a' y='50' transform='rotate(5)'>Words</text>\
        <rect width='9' height='9' filter='url(#f)' stroke-dasharray='1 2'/>{png}"
    );
    let text = square(&content);
    assert!(draw(&text, 60).unwrap().not_shown.is_empty());
    for length in (0..text.len()).step_by(7) {
        let cut = &text[..length];
        assert!(draw(cut, 20).is_err(), "{length}");
    }
    let mut random = 1_u32;
    let mut next = |below: usize| {
        random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (random >> 8) as usize % below
    };
    let (mut drawn, mut refused) = (0, 0);
    for round in 0..600 {
        let mut bytes = text.clone().into_bytes();
        for _ in 0..=round % 4 {
            let place = next(bytes.len());
            bytes[place] = b"0987654321.-e#'<> "[next(18)];
        }
        let drawing = Drawing::open(&bytes, |_| open_sans(), &Limits::default(), &Stop::new());
        let request = DrawRequest::with_longest_side(20);
        match drawing.and_then(|drawing| drawing.draw(&request, &Stop::new())) {
            Ok(_) => drawn += 1,
            Err(_) => refused += 1,
        }
    }
    assert!(drawn > 50 && refused > 50, "{drawn} {refused}");
}

/// Some fonts have no outline for glyph zero. The renderer may then drop
/// the whole label, including the record of which letters were missing.
#[test]
fn an_empty_missing_glyph_still_gives_a_note() {
    let fonts = |_: &WantedFonts| {
        let mut bytes = OPEN_SANS.to_vec();
        let entry = bytes.windows(4).position(|s| s == b"loca").unwrap();
        let start = u32::from_be_bytes(bytes[entry + 8..entry + 12].try_into().unwrap()) as usize;
        // Open Sans uses short offsets. Give glyph zero an empty range.
        bytes.copy_within(start + 2..start + 4, start);
        let mut fonts = Fonts::new();
        fonts.add_bytes(bytes);
        fonts.set_usual(UsualFont::Serif, "Open Sans");
        fonts
    };
    for prefix in ["", "<text y='20'>Name</text>"] {
        let text = square(&format!("{prefix}<text y='50'>猫犬猫</text>"));
        let drawing = open_with(&text, fonts, &Limits::default()).unwrap();
        assert!(drawing.text().ends_with("猫犬猫"));
        assert_eq!(
            drawing.not_shown(),
            [NotShown::Characters {
                count: 3,
                known: vec!['犬', '猫']
            }]
        );
    }
}

#[test]
fn all_missing_letters_are_reported_and_the_others_are_drawn() {
    let text = square("<text y='40' font-family='inherit'>猫犬鳥猫a&#xF39;</text>");
    let drawing = open_with(
        &text,
        |wanted| {
            assert!(wanted.families.is_empty());
            open_sans()
        },
        &Limits::default(),
    )
    .unwrap();
    assert_eq!(drawing.text(), "猫犬鳥猫a\u{f39}");
    assert_eq!(
        drawing.not_shown(),
        [NotShown::Characters {
            count: 5,
            known: vec!['\u{f39}', '犬', '猫', '鳥'],
        }]
    );
    let picture = drawing
        .draw(&DrawRequest::with_longest_side(100), &Stop::new())
        .unwrap();
    assert!(painted(&picture) > 0);
}
