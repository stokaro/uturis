//! Decode the second reading without replacing an unknown character.

use quick_xml::{Reader, events::Event};

pub(super) fn decode(bytes: Vec<u8>, left: &mut u64) -> Option<String> {
    let size = bytes.len() as u64;
    let limit = *left;
    *left = limit.checked_sub(size)?;
    let (text, encoding, has_mark) = match bytes.as_slice() {
        [0xff, 0xfe, rest @ ..] => (wide(rest, true, limit)?, "UTF-16LE", true),
        [0xfe, 0xff, rest @ ..] => (wide(rest, false, limit)?, "UTF-16BE", true),
        [b'<', 0, b'?', 0, ..] => (wide(&bytes, true, limit)?, "UTF-16LE", false),
        [0, b'<', 0, b'?', ..] => (wide(&bytes, false, limit)?, "UTF-16BE", false),
        _ => (String::from_utf8(bytes).ok()?, "UTF-8", false),
    };
    *left = limit.checked_sub(size.max(text.len() as u64))?;
    if text.contains('\0') {
        return None;
    }
    let mut reader = Reader::from_str(&text);
    let mut explicit = false;
    if let Ok(Event::Decl(decl)) = reader.read_event()
        && let Some(declared) = decl.encoding()
    {
        let declared = declared.ok()?;
        explicit = declared.eq_ignore_ascii_case(encoding);
        if !(explicit || has_mark && declared.eq_ignore_ascii_case("UTF-16")) {
            return None;
        }
    }
    (has_mark || explicit || encoding == "UTF-8").then_some(text)
}

fn wide(bytes: &[u8], little: bool, limit: u64) -> Option<String> {
    let (pairs, rest) = bytes.as_chunks::<2>();
    if !rest.is_empty() {
        return None;
    }
    let units = pairs.iter().map(|&unit| {
        if little {
            u16::from_le_bytes(unit)
        } else {
            u16::from_be_bytes(unit)
        }
    });
    let mut text = String::new();
    for letter in char::decode_utf16(units) {
        let letter = letter.ok()?;
        if text.len() as u64 + letter.len_utf8() as u64 > limit {
            return None;
        }
        text.push(letter);
    }
    Some(text)
}
