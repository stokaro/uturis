//! Finds out whether a file is an SVG, and reads its text.

use std::borrow::Cow;

/// Whether the first element of this XML is `svg`. The start of a file is enough, if it has the
/// first element or the DOCTYPE. A file can be cut there at any place.
pub(crate) fn is_svg(head: &[u8]) -> bool {
    let Some(text) = start_of_text(head) else {
        return false;
    };
    let mut rest = &*text;
    loop {
        rest = rest.trim_start();
        let after = if let Some(after) = rest.strip_prefix("<?") {
            after.split_once("?>")
        } else if let Some(after) = rest.strip_prefix("<!--") {
            after.split_once("-->")
        } else if let Some(after) = rest.strip_prefix("<!DOCTYPE") {
            // It names the first element.
            return starts_with_svg(after.trim_start());
        } else {
            return rest.strip_prefix('<').is_some_and(starts_with_svg);
        };
        let Some((_, after)) = after else {
            return false;
        };
        rest = after;
    }
}

/// Whether the name is `svg`, also with a prefix.
fn starts_with_svg(text: &str) -> bool {
    let end = text.find(|c: char| c.is_whitespace() || matches!(c, '>' | '/' | '['));
    let name = end.map(|end| &text[..end]);
    name.is_some_and(|name| name.rsplit(':').next() == Some("svg"))
}

/// The text at the start of a file, for a look at it.
fn start_of_text(head: &[u8]) -> Option<Cow<'_, str>> {
    if let Some(text) = utf_16(head) {
        return Some(text.into());
    }
    let head = head.strip_prefix(b"\xef\xbb\xbf").unwrap_or(head);
    head.trim_ascii_start()
        .starts_with(b"<")
        .then(|| String::from_utf8_lossy(head))
}

/// The text of a file in UTF-16, with a mark at its start or without one. An odd byte at the end is
/// left out, and a broken letter becomes a sign for that.
fn utf_16(file: &[u8]) -> Option<String> {
    let (rest, is_big) = match file {
        [0xff, 0xfe, rest @ ..] => (rest, false),
        [0xfe, 0xff, rest @ ..] => (rest, true),
        [b'<', 0, ..] => (file, false),
        [0, b'<', ..] => (file, true),
        _ => return None,
    };
    let units = rest.as_chunks::<2>().0.iter().map(|unit| match is_big {
        true => u16::from_be_bytes(*unit),
        false => u16::from_le_bytes(*unit),
    });
    let text = char::decode_utf16(units);
    Some(
        text.map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect(),
    )
}

/// The text of a whole file. Nothing if its encoding is not known.
///
/// UTF-8 and UTF-16 are the usual ones. Old programs also wrote Latin-1 and the table 1252 of
/// Windows, and named them in the first line.
#[cfg(any(feature = "svg", test))]
pub(crate) fn text(file: &[u8]) -> Option<Cow<'_, str>> {
    if let Some(text) = utf_16(file) {
        return Some(text.into());
    }
    let file = file.strip_prefix(b"\xef\xbb\xbf").unwrap_or(file);
    if let Ok(text) = std::str::from_utf8(file) {
        return Some(text.into());
    }
    let first = &file[..file.len().min(200)];
    let first = String::from_utf8_lossy(first).to_ascii_lowercase();
    let (_, encoding) = first.split_once("?>")?.0.split_once("encoding")?;
    let encoding = encoding.trim_start().strip_prefix('=')?.trim_start();
    let encoding = encoding.trim_matches(['"', '\'']);
    let names = [
        "iso-8859-1",
        "iso_8859-1",
        "latin1",
        "windows-1252",
        "cp1252",
        "us-ascii",
    ];
    names
        .iter()
        .any(|name| encoding.starts_with(name))
        .then(|| file.iter().map(|&byte| windows_1252(byte)).collect())
}

/// Latin-1 has signs for the control of terminals where the other table has letters. Nobody means
/// the first ones in an XML file.
#[cfg(any(feature = "svg", test))]
fn windows_1252(byte: u8) -> char {
    const FROM_128: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž',
        '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}',
        'ž', 'Ÿ',
    ];
    match byte {
        128..160 => FROM_128[usize::from(byte) - 128],
        _ => byte.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wide(text: &str, is_big: bool, has_mark: bool) -> Vec<u8> {
        let mark = has_mark.then_some(0xfeff);
        let units = mark.into_iter().chain(text.encode_utf16());
        let bytes = units.flat_map(|unit| match is_big {
            true => unit.to_be_bytes(),
            false => unit.to_le_bytes(),
        });
        bytes.collect()
    }

    #[test]
    fn an_svg_is_known_by_its_first_element() {
        let real = [
            "<svg>",
            "<svg/>",
            "  \n<svg xmlns='http://www.w3.org/2000/svg'>",
            "<?xml version='1.0'?><!-- <html> --><svg >",
            "<x:svg xmlns:x='http://www.w3.org/2000/svg'>",
            "<!DOCTYPE svg PUBLIC '-//W3C//DTD SVG 1.1//EN' 'a' [ <!ENTITY a 'b'",
            "<?xml version='1.0'?>\n<!DOCTYPE svg [",
        ];
        for text in real {
            assert!(is_svg(text.as_bytes()), "{text}");
            assert!(
                is_svg(&[b"\xef\xbb\xbf", text.as_bytes()].concat()),
                "{text}"
            );
        }
        for (is_big, has_mark) in [(true, true), (true, false), (false, true), (false, false)] {
            let text = "<?xml version='1.0' encoding='UTF-16'?><svg width='1'>";
            let mut file = wide(text, is_big, has_mark);
            assert!(is_svg(&file));
            file.push(b'<');
            assert!(is_svg(&file));
            assert_eq!(
                super::text(&file).unwrap().trim_start_matches('\u{feff}'),
                text
            );
        }
    }

    #[test]
    fn other_files_are_no_svg() {
        let other = [
            "",
            "<",
            "<sv",
            "<svg",
            "svg",
            "<html><svg></svg></html>",
            "<svgs>",
            "<!DOCTYPE html><svg>",
            "<!-- <svg> ",
            "<?xml version='1.0'?><rss>",
            "\u{feff}",
        ];
        for text in other {
            assert!(!is_svg(text.as_bytes()), "{text}");
        }
        assert!(!is_svg(&[0xff, 0xfe, 0]));
        assert!(!is_svg(&[0x89, b'P', b'N', b'G']));
    }

    #[test]
    fn old_encodings_are_read_if_the_file_names_them() {
        let file = |encoding: &str| {
            let start = format!("<?xml version=\"1.0\" encoding=\"{encoding}\"?><svg>");
            [start.as_bytes(), b"Stra\xdfe \x80</svg>"].concat()
        };
        for encoding in ["ISO-8859-1", "windows-1252"] {
            let file = file(encoding);
            assert!(text(&file).unwrap().ends_with("Straße €</svg>"));
        }
        for encoding in ["UTF-8", "Shift_JIS", "koi8-r"] {
            assert_eq!(text(&file(encoding)), None, "{encoding}");
        }
        assert_eq!(text(b"<svg>\xdf</svg>"), None);
    }
}
