//! Even when the text contains a workbook or diagram, its picture may be missing.
//! Inspect only the reference and the package index. Do not fetch a target.

use std::collections::BTreeMap;

use quick_xml::{
    Reader,
    events::{BytesStart, Event},
};

use super::{
    Kind, Package, comparison_key,
    word::{attribute, elements, target},
    xml,
};

pub(super) fn missing(
    kind: Kind,
    part: &str,
    text: &str,
    package: &Package<'_>,
    left: &mut u64,
) -> Option<u64> {
    let candidate = match kind {
        Kind::Docx => part.eq_ignore_ascii_case("word/document.xml"),
        Kind::Pptx => comparison_key(part, true).starts_with("ppt/slides/slide"),
        _ => false,
    };
    if !candidate
        || !(text.contains("oleObj")
            || text.contains("OLEObject")
            || text.contains("objectEmbed")
            || text.contains("relIds"))
    {
        return Some(0);
    }
    let mut images = None;
    let mut picture = |tag: &BytesStart<'_>, name| {
        let Some(id) = attribute(tag, name)? else {
            return Some(false);
        };
        if images.is_none() {
            images = Some(pictures(part, package, left)?);
        }
        Some(images.as_ref()?.get(&id) == Some(&true))
    };
    let mut reader = Reader::from_str(text);
    let mut count = 0;
    let mut left_objects = 4096_usize;
    let mut depth = 0_usize;
    let mut frames = Vec::<Frame>::new();
    let mut skip = None;
    loop {
        let event = reader.read_event().ok()?;
        match &event {
            Event::Start(tag) | Event::Empty(tag) => {
                depth += 1;
                let local = tag.local_name();
                let name = local.as_ref();
                if skip.is_none() {
                    let outer = frames.last_mut();
                    match name {
                        "del" | "moveFrom" => skip = Some(depth),
                        "AlternateContent" => {
                            let mut alternative = Frame::new(depth, true);
                            alternative.inside_object =
                                outer.is_some_and(|frame| !frame.alternate || frame.inside_object);
                            frames.push(alternative);
                        }
                        "Choice" => {
                            if let Some(frame) = outer
                                && frame.alternate
                            {
                                if frame.chosen {
                                    skip = Some(depth);
                                }
                                frame.chosen = true;
                            }
                        }
                        "Fallback" => {
                            if let Some(frame) = outer
                                && frame.alternate
                            {
                                // The fallback represents the same content as the choice.
                                frame.choice = Some(std::mem::take(&mut frame.objects));
                            }
                        }
                        "object" if kind == Kind::Docx => frames.push(Frame::new(depth, false)),
                        "oleObj" if kind == Kind::Pptx => {
                            let mut frame = Frame::new(depth, false);
                            frame.add(attribute(tag, "id")??, &mut left_objects)?;
                            frames.push(frame);
                        }
                        "link" if kind == Kind::Pptx => {
                            if let Some(frame) = outer
                                && !frame.alternate
                            {
                                frame.objects.clear();
                            }
                        }
                        "OLEObject" | "oleObject" | "objectEmbed" if kind == Kind::Docx => {
                            if let Some(frame) = outer
                                && !frame.alternate
                                && attribute(tag, "Type")?.as_deref() != Some("Link")
                            {
                                frame.add(attribute(tag, "id")??, &mut left_objects)?;
                            }
                        }
                        "relIds" if attribute(tag, "dm")?.is_some() => {
                            if let Some(frame) = outer {
                                frame.add(attribute(tag, "dm")??, &mut left_objects)?;
                            } else {
                                count += 1;
                            }
                        }
                        "imagedata" | "blip" => {
                            if let Some(frame) = outer
                                && (!frame.alternate
                                    || frame.choice.is_some()
                                    || frame.inside_object)
                            {
                                let key = if name == "blip" { "embed" } else { "id" };
                                frame.picture |= picture(tag, key)?;
                            }
                        }
                        _ => {}
                    }
                    // Bound the optional comparison independently of the XML size.
                    if frames.len() > 64 {
                        return None;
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
            count += frames.pop()?.finish(frames.last_mut());
        }
        depth = depth.checked_sub(1)?;
    }
}

// The same relationship may occur multiple times on one page. Within
// alternate representations, pair occurrences of the same ID in order.
type Objects = BTreeMap<String, Vec<bool>>;

#[derive(Default)]
struct Frame {
    depth: usize,
    alternate: bool,
    chosen: bool,
    choice: Option<Objects>,
    inside_object: bool,
    objects: Objects,
    picture: bool,
}

impl Frame {
    fn add(&mut self, id: String, left: &mut usize) -> Option<()> {
        *left = left.checked_sub(1)?;
        self.objects.entry(id).or_default().push(false);
        Some(())
    }

    fn finish(mut self, parent: Option<&mut Self>) -> u64 {
        // A fallback can contain a second representation of the object or
        // just its picture. A picture inside one object belongs only to it.
        if let Some(choice) = self.choice {
            for (id, entries) in choice {
                let other = self.objects.entry(id).or_default();
                other.resize(other.len().max(entries.len()), false);
                for (visible, image) in other.iter_mut().zip(entries) {
                    *visible |= image;
                }
            }
        }
        let Some(parent) = parent else {
            if self.picture {
                return 0;
            }
            return self
                .objects
                .values()
                .flatten()
                .filter(|&&seen| !seen)
                .count() as u64;
        };
        if self.objects.is_empty() && self.alternate {
            parent.picture |= self.picture;
        }
        for (id, mut entries) in self.objects {
            if self.picture {
                entries.fill(true);
            }
            parent.objects.entry(id).or_default().append(&mut entries);
        }
        0
    }

    fn new(depth: usize, alternate: bool) -> Self {
        Self {
            depth,
            alternate,
            ..Self::default()
        }
    }
}

fn pictures(part: &str, package: &Package<'_>, left: &mut u64) -> Option<BTreeMap<String, bool>> {
    let (folder, file) = part.rsplit_once('/')?;
    let name = format!("{folder}/_rels/{file}.rels");
    let mut images = BTreeMap::new();
    if !package.contains(&name) {
        return Some(images);
    }
    if package.size(&name).is_some_and(|size| size > *left) {
        return None;
    }
    let links = xml::decode(package.read(&name, *left)?, left)?;
    elements(&links, |tag| {
        if tag.local_name().as_ref() == "Relationship" {
            let id = attribute(tag, "Id")??;
            let stored = attribute(tag, "Type")?.is_some_and(|t| t.ends_with("/image"))
                && attribute(tag, "TargetMode")?.is_none_or(|m| m == "Internal")
                && attribute(tag, "Target")?
                    .and_then(|path| target(&path, folder))
                    .is_some_and(|path| package.contains(&path) && package.size(&path) != Some(0));
            if id.is_empty() || images.insert(id, stored).is_some() || images.len() > 4096 {
                return None;
            }
        }
        Some(())
    })?;
    Some(images)
}
