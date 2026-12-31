//! Count frames that refer only to an outside picture. Never keep the address.
use quick_xml::{
    XmlVersion,
    events::{BytesStart, Event},
    name::{Namespace, NamespaceResolver, ResolveResult::Bound},
    reader::NsReader,
};

const DRAW: &str = "urn:oasis:names:tc:opendocument:xmlns:drawing:1.0";
const TEXT: &str = "urn:oasis:names:tc:opendocument:xmlns:text:1.0";
const OFFICE: &str = "urn:oasis:names:tc:opendocument:xmlns:office:1.0";
const XLINK: &str = "http://www.w3.org/1999/xlink";

#[derive(Default)]
struct Frame {
    depth: usize,
    outside: bool,
    alternative: bool,
}

fn leaves_package(target: &str) -> bool {
    if target.starts_with("//") {
        return true;
    }
    if let Some((scheme, _)) = target.split_once(':')
        && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'.' | b'-'))
    {
        return !scheme.eq_ignore_ascii_case("data");
    }
    let path = target.split(['?', '#']).next().unwrap_or_default();
    let mut depth = 0;
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." if depth == 0 => return true,
            ".." => depth -= 1,
            _ => depth += 1,
        }
    }
    false
}

impl Frame {
    fn picture(&mut self, tag: &BytesStart<'_>, names: &NamespaceResolver) -> Option<()> {
        for (index, attr) in tag.attributes().enumerate() {
            if index >= 1024 {
                return None;
            }
            let attr = attr.ok()?;
            let (space, name) = names.resolve_attribute(attr.key);
            if space == Bound(Namespace(XLINK)) && name.as_ref() == "href" {
                if attr.value.len() > 4096 {
                    return None;
                }
                let target = attr.normalized_value(XmlVersion::Implicit1_0).ok()?;
                let target = target.trim();
                if leaves_package(target) {
                    self.outside = true;
                } else if !target.is_empty() {
                    self.alternative = true;
                }
            }
        }
        Some(())
    }
}

pub(super) fn linked(text: &str) -> Option<u64> {
    if !text.contains("href") {
        return Some(0);
    }
    let mut reader = NsReader::from_str(text);
    let mut frames = Vec::<Frame>::new();
    let mut depth = 0;
    let mut skip = None;
    let mut count = 0;
    loop {
        let event = reader.read_event().ok()?;
        match &event {
            Event::Start(tag) | Event::Empty(tag) => {
                depth += 1;
                if depth > 256 {
                    return None;
                }
                let names = reader.resolver();
                let (space, local) = names.resolve_element(tag.name());
                if skip.is_none() {
                    match (space, local.as_ref()) {
                        (Bound(Namespace(TEXT)), "tracked-changes" | "deletion") => {
                            skip = Some(depth)
                        }
                        (Bound(Namespace(DRAW)), "frame") => frames.push(Frame {
                            depth,
                            ..Frame::default()
                        }),
                        (Bound(Namespace(DRAW)), "image") => {
                            if let Some(frame) = frames.last_mut().filter(|f| f.depth + 1 == depth)
                            {
                                frame.picture(tag, names)?;
                            }
                        }
                        (Bound(Namespace(DRAW)), "object" | "object-ole")
                        | (Bound(Namespace(OFFICE)), "binary-data") => {
                            if let Some(frame) = frames.last_mut() {
                                frame.alternative = true;
                            }
                        }
                        _ => {}
                    }
                }
                if matches!(event, Event::Start(_)) {
                    continue;
                }
            }
            Event::End(_) => {}
            Event::Eof => return (depth == 0).then_some(count),
            _ => continue,
        }
        if skip == Some(depth) {
            skip = None;
        }
        if frames.last().is_some_and(|frame| frame.depth == depth) {
            let frame = frames.pop()?;
            count += u64::from(frame.outside && !frame.alternative);
        }
        depth = depth.checked_sub(1)?;
    }
}
