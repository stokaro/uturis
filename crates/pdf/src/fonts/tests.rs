//! Fonts by their names and glyph numbers, and pages whose fonts are not in the PDF.

mod api {
    pub use crate::*;
}
#[path = "../../tests/common/mod.rs"]
mod common;

use common::{draw, draw_with, page_with_operators, rgb, stream};
use uturis_base::{NotShown, Pixels};

use super::*;

fn render(pdf: Arc<Vec<u8>>) -> Pixels {
    render_with(pdf, Fonts::none)
}

fn render_with(pdf: Arc<Vec<u8>>, installed: fn() -> Fonts) -> Pixels {
    draw_with(&pdf, &installed()).unwrap().pixels
}

#[test]
fn a_family_is_known_in_its_usual_spellings() {
    let last_known = |name| numbered_family(name).map_or(0, |family| family.last);
    for name in [
        "Arial",
        "ArialMT",
        "Arial-BoldItalicMT",
        "Arial-ItalicMT,Italic",
        "Times New Roman",
        "TimesNewRomanPSMT-Identity-H",
        "TimesNewRoman,Bold",
        "CourierNewPS-BoldMT",
        "Tahoma-Bold",
    ] {
        assert_eq!(last_known(name), LAST_NUMBERED, "{name}");
    }
    for name in ["Arial-Black", "ArialNarrow-Bold", "TrebuchetMS"] {
        assert_eq!(last_known(name), 171, "{name}");
    }
    for name in [
        "",
        "ArialUnicodeMS",
        "Arial中",
        "Times-Roman",
        "Courier",
        "Calibri",
    ] {
        assert_eq!(last_known(name), 0, "{name}");
    }
    assert_eq!(NUMBERED.chars().count(), 255);
}

#[test]
fn a_font_is_found_by_its_name_and_style_only() {
    let mut installed = collection(false);
    for font in [
        &include_bytes!("../../tests/files/fonts/OpenSans-Regular.ttf")[..],
        include_bytes!("../../tests/files/fonts/OpenSans-Semibold.ttf"),
    ] {
        installed.register_fonts(Blob::from(font.to_vec()), None);
    }
    let (mut installed, mut files) = (Known::new(installed), SourceCache::default());
    let mut weight = |name: &str| {
        let (data, index) = find(&mut installed, &mut files, name)?;
        let font = FontRef::from_index(data.as_ref(), index).unwrap();
        Some(font.attributes().weight.value())
    };
    for name in [
        "OpenSans",
        "Open Sans",
        "OpenSans-Regular",
        "OpenSans,Regular",
    ] {
        assert_eq!(weight(name), Some(400.0), "{name}");
    }
    for name in [
        "OpenSans-Semibold",
        "OpenSans-SemiBold",
        "Open Sans Semibold",
    ] {
        assert_eq!(weight(name), Some(600.0), "{name}");
    }
    for name in [
        "",
        "Open",
        "OpenSans-Bold",
        "OpenSans-Italic",
        "OpenSans-Semibold,Italic",
        "OpenSansLight",
        "OpenSansHebrew-Regular",
        "Sans",
    ] {
        assert_eq!(weight(name), None, "{name}");
    }
}

#[test]
fn a_font_is_found_by_its_postscript_name_in_any_family() {
    let mut installed = collection(false);
    installed.register_fonts(
        Blob::from(include_bytes!("../../tests/files/fonts/OpenSans-Semibold.ttf").to_vec()),
        Some(fontique::FontInfoOverride {
            family_name: Some("Hiragino Sans"),
            ..Default::default()
        }),
    );
    let (mut installed, mut files) = (Known::new(installed), SourceCache::default());
    assert!(find(&mut installed, &mut files, "OpenSans-Semibold").is_some());
    assert!(find(&mut installed, &mut files, "OpenSans").is_none());
}

#[test]
fn a_font_file_is_in_memory_only_once() {
    let mut files = collection(false);
    files.load_fonts_from_paths([concat!(env!("CARGO_MANIFEST_DIR"), "/tests/files/fonts")]);
    let resolver = resolver(&Fonts {
        given: Arc::new(Mutex::new(Known::new(files))),
        installed: None,
    });
    let file = |numbers| {
        let query = FontQuery::Fallback(FallbackFontQuery {
            post_script_name: Some("OpenSans".to_owned()),
            numbers,
            ..Default::default()
        });
        resolver(&query).unwrap().data
    };
    let (one, other) = (file(vec![]), file(vec![(3, 26_000)]));
    assert_eq!((*one).as_ref().len(), 217_360);
    assert_eq!((*one).as_ref().as_ptr(), (*other).as_ref().as_ptr());
}

#[test]
fn widths_have_the_unit_of_the_pdf() {
    let font = include_bytes!("../../tests/files/fonts/OpenSans-Regular.ttf");
    let font = FontRef::new(font).unwrap();
    let widths = advances(&font);
    let width = |character| widths[font.charmap().map(character).unwrap().to_u32() as usize];
    assert_eq!(
        (width(' '), width('W'), width('@')),
        (25_977, 92_578, 89_893)
    );
}

#[test]
fn numbers_are_the_same_only_where_the_widths_fit_one_place() {
    // Ten digits of one width between letters, and far away ten more of these.
    let mut font: Vec<u32> = (0..200).map(|glyph| 20_000 + glyph * 300).collect();
    font[20..30].fill(55_000);
    font[180..190].fill(55_000);
    let digits: Vec<_> = (20..30).zip('0'..='9').collect();
    let widths = |numbers: &[u32]| -> Vec<_> {
        numbers
            .iter()
            .map(|number| (*number, font[*number as usize]))
            .collect()
    };

    assert_eq!(
        same_numbers(&font, &digits, &widths(&[0, 40, 41])),
        [40, 41]
    );
    // Ten digits in a row fit in this place only, if a letter is near.
    let text: Vec<_> = (20..32).collect();
    assert_eq!(same_numbers(&font, &digits, &widths(&text)), text);
    // The letter 31 tells the place of these two, but not which digits they are.
    assert_eq!(same_numbers(&font, &digits, &widths(&[21, 24, 31])), [31]);
    assert_eq!(same_numbers(&font, &digits, &widths(&[21, 24, 100])), [100]);
    // Rounded widths are the same.
    assert_eq!(same_numbers(&font, &digits, &[(40, font[40] + 99)]), [40]);
    // One other width, or a number that the font does not have, is another font.
    assert!(same_numbers(&font, &digits, &[(40, font[40]), (41, 90_000)]).is_empty());
    assert!(same_numbers(&font, &digits, &[(40, font[40]), (200, font[41])]).is_empty());
    assert!(same_numbers(&font, &digits, &[]).is_empty());
    assert!(same_numbers(&[], &digits, &[(1, 500)]).is_empty());
}

#[test]
fn a_glyph_that_can_be_another_one_of_its_row_is_left_out() {
    // Such as `u ú û ü`.
    let mut font: Vec<u32> = (0..100).map(|glyph| 20_000 + glyph * 300).collect();
    font[60..64].fill(55_000);
    let shown = |ascii: &[(u32, char)], numbers: &[u32]| {
        let pdf: Vec<_> = numbers
            .iter()
            .map(|number| (*number, font[*number as usize]))
            .collect();
        same_numbers(&font, ascii, &pdf)
    };
    let u = [(60, 'u')];
    assert_eq!(shown(&u, &[50, 62, 70]), [50, 70]);
    // A text with all of them does not show their order.
    assert_eq!(shown(&u, &[59, 60, 61, 62, 63, 64]), [59, 60, 64]);

    // The ASCII letter is shown, also where the other ones are not.
    assert_eq!(shown(&u, &[50, 60, 70]), [50, 60, 70]);
    assert_eq!(shown(&u, &[50, 60, 62, 70]), [50, 60, 70]);
    // Two of these can have changed places, such as `<` and `>`.
    let signs = [(60, '<'), (61, '>')];
    assert_eq!(shown(&signs, &[50, 60, 70]), [50, 70]);
    assert_eq!(shown(&signs, &[50, 60, 61, 70]), [50, 70]);
}
/// A page that shows `texts`, one below the other, with these fonts.
fn page_with_text(texts: &[(&str, String)]) -> Pixels {
    let (mut operators, mut fonts) = (String::new(), String::new());
    for (index, (text, font)) in texts.iter().enumerate() {
        let y = 340 - 60 * index;
        operators += &format!("BT /F{index} 40 Tf 10 {y} Td {text} Tj ET ");
        fonts += &format!("/F{index} {font} ");
    }
    let resources = format!("/Font << {fonts} >>");
    let unicode = b"1 begincodespacerange <0000> <FFFF> endcodespacerange \
                    2 beginbfchar <0010> <00AD> <0101> <0041> endbfchar";
    render(page_with_operators(
        &operators,
        &resources,
        &[stream("", unicode)],
    ))
}

/// A font that the PDF does not contain, with a glyph number for each two bytes of the text.
fn numbered_font(name: &str, entries: &str) -> String {
    format!(
        "<< /Type /Font /Subtype /Type0 /BaseFont /{name} /Encoding /Identity-H {entries} \
         /DescendantFonts [<< /Type /Font /Subtype /CIDFontType2 /BaseFont /{name} /DW 900 \
         /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> >>] >>"
    )
}

/// A standard font, with the same distance between the characters.
fn named_font(name: &str) -> String {
    let widths = "900 ".repeat(256);
    format!(
        "<< /Type /Font /Subtype /Type1 /BaseFont /{name} /Encoding /WinAnsiEncoding \
         /FirstChar 0 /LastChar 255 /Widths [{widths}] >>"
    )
}

#[test]
fn a_missing_font_shows_the_right_characters_for_its_numbers() {
    // A z “ ” Á ó € -
    let numbers = "<0024005D00B300B400C8007900BC0010>";
    let names = r"(Az\223\224\301\363\200-)";
    for (missing, standard) in [
        ("ArialMT", "Helvetica"),
        ("Arial,Bold", "Helvetica-Bold"),
        ("ABCDEF+Arial-BoldItalicMT", "Helvetica-BoldOblique"),
        ("TimesNewRomanPSMT", "Times-Roman"),
        ("Times#20New#20Roman,Italic", "Times-Italic"),
        ("CourierNewPS-BoldMT", "Courier-Bold"),
        ("Verdana", "Helvetica"),
    ] {
        let shown = page_with_text(&[(numbers, numbered_font(missing, ""))]);
        assert!(shown != page_with_text(&[]), "{missing}");
        assert!(
            shown == page_with_text(&[(names, named_font(standard))]),
            "{missing}"
        );
    }

    // The PDF says that glyph 16 is a soft hyphen, which the standard fonts do not have.
    let arial = numbered_font("ArialMT", "/ToUnicode 5 0 R");
    assert!(
        page_with_text(&[("<0010>", arial)]) == page_with_text(&[("(-)", named_font("Helvetica"))])
    );
}

#[test]
fn a_missing_font_shows_nothing_for_numbers_without_a_known_character() {
    let blank = page_with_text(&[]);
    for (font, numbers) in [
        ("Calibri", "<002400450100>"),
        ("NotoSans-Regular", "<002400450100>"),
        ("Helvetica", "<002400450100>"),
        // The numbers of Arial Black are those of Arial only at the start.
        ("Arial-Black", "<00B300B40100>"),
        ("ArialMT", "<0001010203FFD7FFFF24FFFF>"),
    ] {
        assert!(
            page_with_text(&[(numbers, numbered_font(font, ""))]) == blank,
            "{font}"
        );
    }

    // Helvetica stands in for all of these. Each keeps the characters that are known.
    let with_name = ("<0101>", numbered_font("NotoSans", "/ToUnicode 5 0 R"));
    let arial = ("<0024>", numbered_font("ArialMT", ""));
    let unknown = ("<0024>", numbered_font("NotoSans", ""));
    let letter = ("(A)", named_font("Helvetica"));
    assert!(
        page_with_text(&[with_name, arial, unknown]) == page_with_text(&[letter.clone(), letter])
    );
}

const OPEN_SANS: &[u8] = include_bytes!("../../tests/files/fonts/OpenSans-Regular.ttf");

/// A computer that has only one font, which can get another name for its family.
fn only(font: Vec<u8>, family_name: Option<&str>) -> Fonts {
    match family_name {
        Some(name) => Fonts::with_family(font, name),
        None => Fonts::none().with_font(font).unwrap(),
    }
}

/// A computer that has only Open Sans.
fn open_sans() -> Fonts {
    only(OPEN_SANS.to_vec(), None)
}

/// Open Sans with other bytes in place of `old`, which it has once.
fn changed_open_sans(old: &[u8], new: &[u8]) -> Vec<u8> {
    let mut font = OPEN_SANS.to_vec();
    let mut places = (0..font.len()).filter(|place| font[*place..].starts_with(old));
    let (place, None) = (places.next().unwrap(), places.next()) else {
        panic!("{old:?} is there more than once");
    };
    font[place..][..new.len()].copy_from_slice(new);
    font
}

/// A simple font without widths that the PDF does not contain.
fn simple_font(name: &str, encoding: &str) -> String {
    format!("<< /Type /Font /Subtype /TrueType /BaseFont /{name} {encoding} >>")
}

/// The same for a page of its own.
fn page_with_simple_font(text: &str, name: &str, encoding: &str) -> Arc<Vec<u8>> {
    page_with_font(text, &simple_font(name, encoding), name, false, Vec::new())
}

/// The glyph numbers of `text` in Open Sans and their widths, as `/W` has them.
fn numbers(text: &str) -> (Vec<u32>, String) {
    use skrifa::MetadataProvider as _;
    use skrifa::instance::{LocationRef, Size};

    let font = skrifa::FontRef::new(OPEN_SANS).unwrap();
    let metrics = font.glyph_metrics(Size::new(1000.0), LocationRef::default());
    let glyphs: Vec<_> = text
        .chars()
        .map(|character| font.charmap().map(character).unwrap())
        .collect();
    let widths = glyphs
        .iter()
        .map(|glyph| {
            let width = metrics.advance_width(*glyph).unwrap();
            format!("{} [{width}] ", glyph.to_u32())
        })
        .collect();
    (glyphs.iter().map(|glyph| glyph.to_u32()).collect(), widths)
}

/// A page with one text and one font. The objects 5 and 6 are its descriptor and Open Sans.
fn page_with_font(
    text: &str,
    font: &str,
    name: &str,
    embedded: bool,
    more: Vec<u8>,
) -> Arc<Vec<u8>> {
    let file = if embedded { "/FontFile2 6 0 R" } else { "" };
    let descriptor =
        format!("<< /Type /FontDescriptor /FontName /{name} /Flags 32 /ItalicAngle 0 {file} >>");
    page_with_operators(
        &format!("BT /F 40 Tf 10 200 Td {text} Tj ET"),
        &format!("/Font << /F {font} >>"),
        &[descriptor.into_bytes(), stream("", OPEN_SANS), more],
    )
}

/// Text in glyph numbers. `characters` is the entry that says which characters they are.
fn page_with_numbers(
    name: &str,
    (glyphs, widths): &(Vec<u32>, String),
    embedded: bool,
    characters: Option<&str>,
) -> Arc<Vec<u8>> {
    let text: String = glyphs.iter().map(|glyph| format!("{glyph:04X}")).collect();
    let entry = characters.map_or("", |_| "/ToUnicode 7 0 R");
    let font = format!(
        "<< /Type /Font /Subtype /Type0 /BaseFont /{name} /Encoding /Identity-H {entry} \
         /DescendantFonts [<< /Type /Font /Subtype /CIDFontType2 /BaseFont /{name} \
         /W [{widths}] /FontDescriptor 5 0 R /CIDToGIDMap /Identity \
         /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> >>] >>"
    );
    let map: String = characters
        .unwrap_or_default()
        .encode_utf16()
        .zip(glyphs)
        .map(|(character, glyph)| format!("<{glyph:04X}> <{character:04X}> "))
        .collect();
    let map = format!(
        "1 begincodespacerange <0000> <FFFF> endcodespacerange \
         {} beginbfchar {map} endbfchar",
        glyphs.len()
    );
    page_with_font(
        &format!("<{text}>"),
        &font,
        name,
        embedded,
        stream("", map.as_bytes()),
    )
}

/// Whether two pages look the same. The installed glyphs are fitted to the widths in the PDF,
/// which can move an edge by a small part of a pixel.
fn look_alike(one: &Pixels, other: &Pixels) -> bool {
    let numbers = one.as_bytes().iter().zip(other.as_bytes());
    numbers
        .into_iter()
        .all(|(one, other)| one.abs_diff(*other) <= 8)
}

#[test]
fn glyph_numbers_of_an_installed_font_look_as_if_the_pdf_had_it() {
    let blank = page_with_text(&[]);
    for text in ["cozy my vow", "съешь булок", "δεν κλπ"] {
        let numbers = numbers(text);
        let expected = render(page_with_numbers("OpenSans", &numbers, true, None));
        assert!(!look_alike(&expected, &blank), "{text}");
        for name in [
            "OpenSans",
            "OpenSans-Regular",
            "ABCDEF+OpenSans",
            "Open#20Sans",
        ] {
            let page = page_with_numbers(name, &numbers, false, None);
            let shown = render_with(page.clone(), open_sans);
            assert!(look_alike(&shown, &expected), "{text} in {name}");
            assert!(render(page) == blank, "{text} in {name}");
        }
        // These are other fonts, and Open Sans must not stand in for them.
        for name in [
            "OpenSans-Bold",
            "OpenSans,Italic",
            "OpenSansCondensed",
            "Calibri",
        ] {
            let page = page_with_numbers(name, &numbers, false, None);
            assert!(render_with(page, open_sans) == blank, "{text} in {name}");
        }
    }
}

#[test]
fn glyph_numbers_of_another_version_of_the_font_are_left_out() {
    let blank = page_with_text(&[]);
    // The PDF was made with a version that has one glyph less before these.
    let (glyphs, widths) = numbers("The quick fox");
    let moved: Vec<_> = glyphs.iter().map(|glyph| glyph - 1).collect();
    let moved_widths = widths
        .split_inclusive("] ")
        .map(|entry| {
            let (glyph, width) = entry.split_once(' ').unwrap();
            format!("{} {width}", glyph.parse::<u32>().unwrap() - 1)
        })
        .collect();
    let page = page_with_numbers("OpenSans", &(moved, moved_widths), false, None);
    assert!(render_with(page, open_sans) == blank);

    // All digits have the same width, so these could as well be 235 or 346.
    let page = page_with_numbers("OpenSans", &numbers("124"), false, None);
    assert!(render_with(page, open_sans) == blank);

    // Next to q are glyphs of the same width, and one of these could have been in its place.
    let page = |text, embedded| {
        let page = page_with_numbers("OpenSans", &numbers(text), embedded, None);
        render_with(page, open_sans)
    };
    assert!(look_alike(
        &page("vow my cozy", false),
        &page("vow my cozy", true)
    ));
    assert!(!look_alike(
        &page("vow my q", false),
        &page("vow my q", true)
    ));
    assert!(look_alike(&page("vow my q", false), &page("vow my", true)));

    // The PDF says nothing about the widths.
    let page = page_with_numbers("OpenSans", &(glyphs, String::new()), false, None);
    assert!(render_with(page, open_sans) == blank);
}

#[test]
fn characters_that_the_pdf_names_come_from_the_installed_font() {
    let blank = page_with_text(&[]);
    for text in ["Привет, мир", "Ελληνικά", "124"] {
        let numbers = numbers(text);
        let expected = render(page_with_numbers("OpenSans", &numbers, true, None));
        // The numbers are those of another version, and only the characters are right.
        let glyphs: Vec<_> = (1..).take(numbers.0.len()).collect();
        let widths = numbers
            .1
            .split_inclusive("] ")
            .zip(&glyphs)
            .map(|(entry, glyph)| format!("{glyph} {}", entry.split_once(' ').unwrap().1))
            .collect();
        let page = page_with_numbers("OpenSans", &(glyphs, widths), false, Some(text));
        let shown = render_with(page, open_sans);
        assert!(look_alike(&shown, &expected), "{text}");
    }

    // Open Sans has no Hebrew. No other glyph has the width of this one, so without the
    // character it would be shown.
    let page = |character| page_with_numbers("OpenSans", &numbers("€"), false, character);
    assert!(render_with(page(Some("א")), open_sans) == blank);
    assert!(render_with(page(None), open_sans) != blank);
    // A character for private use says nothing.
    assert!(render_with(page(Some("\u{f020}")), open_sans) != blank);
}

#[test]
fn known_glyph_numbers_need_the_widths_of_the_font() {
    let blank = page_with_text(&[]);
    let shown = |name, widths: &str, installed| {
        let numbers = (vec![36, 37, 38], widths.to_owned());
        render_with(page_with_numbers(name, &numbers, false, None), installed) != blank
    };
    // This program wrote the widths of T and V after kerning.
    let kerned = "36 [722] 48 [889] 51 [556] 55 [576] 57 [593] 68 [444] 70 [444 500 444] \
                  76 [278] 79 [278 778 500 500 500]";
    assert!(shown("Times#20New#20Roman", kerned, Fonts::none));

    // A, B and C, and three glyphs that got these numbers in a subset.
    for (name, widths) in [
        ("ABCDEF+ArialMT", "36 [667 667 722]"),
        ("Arial,Bold", "36 [722 722 722]"),
        ("TimesNewRomanPS-ItalicMT", "36 [611 611 667]"),
        ("CourierNewPSMT", "36 38 600"),
    ] {
        assert!(shown(name, widths, Fonts::none), "{name}");
        assert!(shown(name, "", Fonts::none), "{name}");
        assert!(!shown(name, "36 [278 278 556]", Fonts::none), "{name}");
    }

    // The widths of Verdana are known only where it is installed.
    fn verdana() -> Fonts {
        only(OPEN_SANS.to_vec(), Some("Verdana"))
    }
    let (_, own) = numbers("ABC");
    assert!(shown("Verdana", &own, verdana));
    assert!(!shown("Verdana", "36 [278 278 556]", verdana));
}

#[test]
fn a_symbol_font_never_shows_letters() {
    let blank = page_with_text(&[]);
    let ansi = "/Encoding /WinAnsiEncoding";
    for name in [
        "Wingdings",
        "Wingdings-Regular",
        "Wingdings,Bold",
        "ABCDEF+Wingdings2",
        "Webdings",
        "MonotypeSorts",
    ] {
        for encoding in ["", ansi] {
            let font = simple_font(name, encoding);
            assert!(page_with_text(&[("(ABC)", font)]) == blank, "{name}");
        }
        let font = numbered_font(name, "/ToUnicode 5 0 R");
        assert!(page_with_text(&[("<0101>", font)]) == blank, "{name}");
    }

    // The glyphs of an installed one are found by the codes, whatever the PDF calls them.
    fn wingdings() -> Fonts {
        let (unicode, symbols) = (
            [0, 0, 0, 1, 0, 3, 0, 1, 0, 0, 0, 12],
            [0, 0, 0, 1, 0, 3, 0, 0],
        );
        only(changed_open_sans(&unicode, &symbols), Some("Wingdings"))
    }
    let page = |text, encoding| {
        render_with(
            page_with_simple_font(text, "Wingdings", encoding),
            wingdings,
        )
    };
    let expected = page("(ABC)", "");
    assert!(expected != blank);
    assert!(expected != page("(XYZ)", ""));
    for encoding in [ansi, "/Encoding << /Differences [65 /X /Y /Z] >>"] {
        assert!(page("(ABC)", encoding) == expected, "{encoding}");
    }
}

/// Whether each of `names` is shown like the standard font, also where the installed font of
/// that family has none of its characters.
fn check_standard_symbols(standard: &str, names: &[&str], installed: fn() -> Fonts) {
    let page = |name| page_with_simple_font("(abc)", name, "/Encoding /WinAnsiEncoding");
    let expected = render(page(standard));
    assert!(expected != page_with_text(&[]));
    for name in names {
        for installed in [Fonts::none, installed] {
            let shown = render_with(page(name), installed);
            assert!(shown == expected, "{name}");
        }
    }
}

#[test]
fn symbol_is_known_by_its_other_names() {
    check_standard_symbols(
        "Symbol",
        &["SymbolMT", "Symbol,Bold", "SymbolMT,Italic"],
        || only(OPEN_SANS.to_vec(), Some("Symbol")),
    );
    // These are other fonts.
    for name in ["AppleSymbols", "SymbolsNerdFont"] {
        let page = |name| page_with_simple_font("(abc)", name, "");
        assert!(render(page(name)) == render(page("Helvetica")), "{name}");
    }
}

#[test]
fn zapf_dingbats_is_known_by_its_other_names() {
    check_standard_symbols("ZapfDingbats", &["ZapfDingbats-Regular"], || {
        only(OPEN_SANS.to_vec(), Some("Zapf Dingbats"))
    });
}

#[test]
fn an_installed_font_keeps_its_own_widths() {
    fn neue() -> Fonts {
        only(OPEN_SANS.to_vec(), Some("Helvetica Neue"))
    }
    let page = |name| page_with_simple_font("(Widths)", name, "");
    let expected = render_with(page("OpenSans"), open_sans);
    assert!(render_with(page("HelveticaNeue"), neue) == expected);

    // Like the glyphs of Helvetica itself, these are not fitted to the widths in the PDF.
    let widths = |widths| {
        let page = page_with_simple_font("(W)", "HelveticaNeue", widths);
        render_with(page, neue)
    };
    assert!(widths("/FirstChar 87 /LastChar 87 /Widths [400]") == widths(""));
}

#[test]
fn a_soft_hyphen_is_shown_as_a_hyphen() {
    // The last bytes are the code with which a part of the character map starts. The part has
    // the soft hyphen, and starts after it here.
    fn without() -> Fonts {
        let map = [0, 0x20, 0, 0x49, 0, 0x4a, 0, 0xa0];
        only(
            changed_open_sans(&map, &[0, 0x20, 0, 0x49, 0, 0x4a, 0, 0xae]),
            None,
        )
    }
    let blank = page_with_text(&[]);
    for installed in [Fonts::none, open_sans, without] {
        let shown = |text| {
            let page = page_with_simple_font(text, "OpenSans", "/Encoding /WinAnsiEncoding");
            render_with(page, installed)
        };
        assert!(shown("(-)") != blank);
        assert!(shown(r"(\255)") == shown("(-)"));
    }
}

#[test]
fn a_simple_font_takes_greek_and_cyrillic_from_the_installed_font() {
    let blank = page_with_text(&[]);
    for (differences, text) in [
        ("/Pi /alpha /omega /Sigma", "ΠαωΣ"),
        ("/afii10017 /afii10066 /uni0451 /u044F", "Абёя"),
    ] {
        let widths: String = numbers(text)
            .1
            .split_inclusive("] ")
            .map(|entry| entry.split_once(' ').unwrap().1.replace(['[', ']'], ""))
            .collect();
        let widths = format!("/Widths [{widths}]");
        let font = |name: &str, widths: &str| {
            format!(
                "<< /Type /Font /Subtype /TrueType /BaseFont /{name} /FontDescriptor 5 0 R \
                 /FirstChar 1 /LastChar 4 {widths} \
                 /Encoding << /Type /Encoding /Differences [1 {differences}] >> >>"
            )
        };
        let page = |widths: &str, embedded| {
            let font = font("OpenSans", widths);
            page_with_font("<01020304>", &font, "OpenSans", embedded, Vec::new())
        };
        let expected = render(page(&widths, true));
        assert!(!look_alike(&expected, &blank), "{text}");
        // Some PDFs have no widths. Those of the installed font are right then.
        for widths in [widths.as_str(), ""] {
            let shown = render_with(page(widths, false), open_sans);
            assert!(look_alike(&shown, &expected), "{text} {widths}");
        }
        assert!(render(page(&widths, false)) == blank, "{text}");
    }
}

/// A character that nobody knows is missing in the picture, and the result says so.
#[test]
fn characters_that_are_left_out_are_counted() {
    let shown = |name, numbers: &str| {
        let font = numbered_font(name, "/ToUnicode 5 0 R");
        let unicode = b"1 begincodespacerange <0000> <FFFF> endcodespacerange \
                        2 beginbfchar <0005> <0020> <0006> <05D0> endbfchar";
        let page = page_with_operators(
            &format!("BT /F 40 Tf 10 200 Td {numbers} Tj ET"),
            &format!("/Font << /F {font} >>"),
            &[stream("", unicode)],
        );
        draw(&page).unwrap()
    };
    let count = |count| {
        vec![NotShown::Characters {
            count,
            known: Vec::new(),
        }]
    };
    assert_eq!(shown("ArialMT", "<00240025>").not_shown, []);
    assert_eq!(shown("ArialMT", "<0024FFF00025FFF1>").not_shown, count(2));
    assert_eq!(shown("Calibri", "<00240025>").not_shown, count(2));
    // The PDF says that the first one is a space, and the second one a letter that no font has.
    assert_eq!(shown("Calibri", "<0005>").not_shown, []);
    assert_eq!(shown("Calibri", "<0006>").not_shown, count(1));
}

/// Text that is there twice, for people and for programs, is not left out.
#[test]
fn hidden_text_is_not_counted() {
    let font = numbered_font("Calibri", "");
    let page = page_with_operators(
        "BT /F 40 Tf 3 Tr 10 200 Td <00240025> Tj ET",
        &format!("/Font << /F {font} >>"),
        &[],
    );
    assert_eq!(draw(&page).unwrap().not_shown, []);
}

#[test]
fn a_program_can_bring_its_own_fonts() {
    let page = page_with_simple_font("(Text)", "OpenSans", "/Encoding /WinAnsiEncoding");
    let picture = |fonts: &Fonts| draw_with(&page, fonts).unwrap();
    let own = Fonts::none().with_font(OPEN_SANS).unwrap();
    assert!(rgb(&picture(&own)) != rgb(&picture(&Fonts::none())));
    // They come before the fonts of the computer.
    let both = Fonts::installed().with_font(OPEN_SANS).unwrap();
    assert!(rgb(&picture(&both)) == rgb(&picture(&own)));

    let semibold = include_bytes!("../../tests/files/fonts/OpenSans-Semibold.ttf");
    let two = own.with_font(semibold).unwrap();
    for name in ["OpenSans-Semibold", "OpenSans"] {
        assert!(resolves(&two, name), "{name}");
        assert!(!resolves(&Fonts::none(), name), "{name}");
    }
    let error = Fonts::none().with_font(b"no font").unwrap_err();
    assert!(matches!(error, Error::Damaged { .. }), "{error:?}");
}

/// A font of the program can have the same name as one of the computer.
#[test]
fn the_fonts_of_the_program_come_first() {
    let size = |fonts: &Fonts| {
        let query = FontQuery::Fallback(FallbackFontQuery {
            post_script_name: Some("OpenSans".to_owned()),
            ..Default::default()
        });
        let data = resolver(fonts)(&query).unwrap().data;
        (*data).as_ref().len()
    };
    let computer = Fonts {
        installed: Some(|| open_sans().given),
        ..Fonts::none()
    };
    assert_eq!(size(&computer), OPEN_SANS.len());
    let longer = [OPEN_SANS, &[0; 4]].concat();
    let both = computer.with_font(longer).unwrap();
    assert_eq!(size(&both), OPEN_SANS.len() + 4);
}

#[test]
fn a_font_that_cannot_be_read_is_named() {
    let font = |entries: &str| {
        let page = page_with_operators(
            "BT /F 40 Tf 10 200 Td (Text) Tj ET",
            &format!("/Font << /F << /Type /Font {entries} >> >>"),
            &[],
        );
        draw(&page).unwrap()
    };
    // A Type 0 font without a descendant. Another font shows the text.
    let picture = font("/Subtype /Type0 /BaseFont /Own /Encoding /Identity-H");
    assert_eq!(picture.not_shown, [NotShown::Fonts { count: 1 }]);
    assert!(rgb(&picture) == rgb(&font("/Subtype /Type1 /BaseFont /Helvetica")));
}

/// Whether the font is not one of those in the crate, which are small.
fn resolves(fonts: &Fonts, name: &str) -> bool {
    let query = FontQuery::Fallback(FallbackFontQuery {
        post_script_name: Some(name.to_owned()),
        ..Default::default()
    });
    let data = resolver(fonts)(&query).unwrap().data;
    (*data).as_ref().len() > 200_000
}

/// Open Sans with this table in place of its own `GSUB`.
fn open_sans_with_substitutions(table: &[u8]) -> Vec<u8> {
    let mut font = OPEN_SANS.to_vec();
    let count = usize::from(u16::from_be_bytes([font[4], font[5]]));
    let mut records = (0..count).map(|index| 12 + index * 16);
    let record = records
        .find(|record| &font[*record..][..4] == b"GSUB")
        .unwrap();
    let place = font.len().next_multiple_of(4);
    font.resize(place, 0);
    font[record + 8..][..4].copy_from_slice(&(place as u32).to_be_bytes());
    font[record + 12..][..4].copy_from_slice(&(table.len() as u32).to_be_bytes());
    font.extend(table);
    font
}

/// The numbers in a font lead to the same places many times, so a small table stands for billions of
/// ligatures. Nothing can stop the auto-hinter while it looks at all of them.
#[test]
fn a_font_with_endless_substitutions_does_not_hold_up_the_page() {
    let table = |tables: u16, sets: u16, ligatures: u16| {
        let mut table = Vec::new();
        let mut add = |numbers: &[u16]| {
            table.extend(numbers.iter().flat_map(|number| number.to_be_bytes()));
        };
        let tag = |tag: &[u8; 4]| [0, 2].map(|at| u16::from_be_bytes([tag[at], tag[at + 1]]));
        // The places of the scripts, the features and the lookups.
        add(&[1, 0, 10, 30, 44]);
        let [one, two] = tag(b"latn");
        add(&[1, one, two, 8, 4, 0, 0, 0xffff, 1, 0]);
        let [one, two] = tag(b"liga");
        add(&[1, one, two, 8, 0, 1, 0]);
        // One lookup with ligatures. All of its tables are the same one.
        add(&[1, 4, 4, 0, tables]);
        add(&vec![6 + 2 * tables; usize::from(tables)]);
        // All sets of the table are the same one too, and all ligatures of the set.
        let (set, end) = (6 + 2 * sets, 2 + 2 * ligatures);
        add(&[1, set + end + 6, sets]);
        add(&vec![set; usize::from(sets)]);
        add(&[ligatures]);
        add(&vec![end; usize::from(ligatures)]);
        // The ligature of "f" and "i" is the glyph 5. The table is for the glyph 4.
        add(&[5, 2, 6, 1, 1, 4]);
        table
    };
    let page = |font: Vec<u8>| {
        let descriptor = "<< /Type /FontDescriptor /FontName /Own /Flags 32 /FontFile2 6 0 R >>";
        let font_file = stream("/Filter /FlateDecode", &common::deflated(&font));
        page_with_operators(
            "BT /F 40 Tf 10 200 Td (Text) Tj ET",
            "/Font << /F << /Type /Font /Subtype /TrueType /BaseFont /Own /FontDescriptor 5 0 R \
             /Encoding /WinAnsiEncoding >> >>",
            &[descriptor.into(), font_file],
        )
    };
    let started = std::time::Instant::now();
    let good = render(page(open_sans_with_substitutions(&table(1, 1, 1))));
    let bad = render(page(open_sans_with_substitutions(&table(
        8000, 20_000, 6000,
    ))));
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    // The text is there, and only its edges are not fitted to the pixels.
    let dark = |page: &Pixels| page.as_bytes().iter().filter(|value| **value < 100).count();
    assert!(dark(&good) > 1000);
    assert!(dark(&bad).abs_diff(dark(&good)) < dark(&good) / 5);
}
