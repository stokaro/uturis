//! Account for the parts that the main Word document actually names.
//! A spare relationship is not a request to show a header or footer.

use std::collections::{BTreeMap, BTreeSet};

use quick_xml::{
    Reader, XmlVersion,
    events::{BytesStart, Event},
};

use super::{Package, comparison_key, xml};

// The comparison is optional. Bound its index independently of the size
// of the main XML part. A larger table leaves the comparison incomplete.
const MOST_LINKS: usize = 4096;
const MOST_BYTES_PER_NAME: usize = 2048;

#[derive(Default)]
pub(super) struct References(BTreeMap<String, &'static str>);

impl References {
    pub(super) fn collect(&mut self, text: &str) -> Option<()> {
        elements(text, |tag| {
            let kind = match tag.local_name().as_ref() {
                "headerReference" => "header",
                "footerReference" => "footer",
                _ => return Some(()),
            };
            let id = attribute(tag, "id")??;
            if id.is_empty() || self.0.insert(id, kind).is_some_and(|other| other != kind) {
                return None;
            }
            (self.0.len() <= MOST_LINKS).then_some(())
        })
    }

    pub(super) fn missing(
        self,
        parts: &crate::package::Package<'_>,
        package: &Package<'_>,
        left: &mut u64,
    ) -> Option<(u64, bool)> {
        if self.0.is_empty() {
            return Some((0, true));
        }
        let mut lists = parts.listed_names().filter(|(name, readable)| {
            comparison_key(name, *readable) == "word/_rels/document.xml.rels"
        });
        let Some((list, readable)) = lists.next() else {
            return Some((self.0.len() as u64, true));
        };
        if !readable || lists.next().is_some() || package.size(list).is_some_and(|n| n > *left) {
            return None;
        }
        let links = xml::decode(package.read(list, *left)?, left)?;
        // Keep uncertain links separate. An external footer, for example,
        // says nothing about whether an internal header is present.
        let mut found = BTreeMap::new();
        let mut all_ids = true;
        elements(&links, |tag| {
            if tag.local_name().as_ref() != "Relationship" {
                return Some(());
            }
            let Some(Some(id)) = attribute(tag, "Id") else {
                all_ids = false;
                return Some(());
            };
            if let Some(kind) = self.0.get(&id) {
                found
                    .entry(id)
                    .and_modify(|link| *link = None)
                    .or_insert_with(|| destination(tag, kind));
            }
            Some(())
        })?;
        let absent = if all_ids {
            self.0.len() - found.len()
        } else {
            0
        };
        let mut complete = all_ids && found.values().all(Option::is_some);
        let mut targets: BTreeSet<_> = found.into_values().flatten().collect();
        // Never open a relationship target. The regular comparison already
        // checks each conventional header and footer by its exact entry name.
        for (name, readable) in parts.listed_names() {
            let key = comparison_key(name, readable);
            if targets.remove(&key) {
                complete &= readable && is_margin(&key);
            }
        }
        Some(((absent + targets.len()) as u64, complete))
    }
}

fn destination(tag: &BytesStart<'_>, kind: &str) -> Option<String> {
    let relation = attribute(tag, "Type")??;
    if relation.rsplit('/').next() != Some(kind)
        || attribute(tag, "TargetMode")?.is_some_and(|mode| mode != "Internal")
    {
        return None;
    }
    let name = target(&attribute(tag, "Target")??, "word")?.to_ascii_lowercase();
    if is_margin(&name) && !name.strip_prefix("word/")?.starts_with(kind) {
        return None;
    }
    Some(name)
}

/// Resolve relative to the owning part. Never leave the package.
pub(super) fn target(value: &str, folder: &str) -> Option<String> {
    if value.contains([':', '\\', '?', '#', '%']) || value.starts_with("//") {
        return None;
    }
    let mut path = if value.starts_with('/') {
        vec![]
    } else {
        folder.split('/').collect()
    };
    for part in value.trim_start_matches('/').split('/') {
        match part {
            "" => return None,
            "." => {}
            ".." => {
                path.pop()?;
            }
            _ => path.push(part),
        }
    }
    Some(path.join("/"))
}

pub(super) fn attribute(tag: &BytesStart<'_>, name: &str) -> Option<Option<String>> {
    let mut result = None;
    for (index, attr) in tag.attributes().enumerate() {
        if index == 1024 {
            return None;
        }
        let attr = attr.ok()?;
        if attr.key.local_name().as_ref() == name {
            if result.is_some() || attr.value.len() > MOST_BYTES_PER_NAME {
                return None;
            }
            result = Some(
                attr.normalized_value(XmlVersion::Implicit1_0)
                    .ok()?
                    .into_owned(),
            );
        }
    }
    Some(result)
}

pub(super) fn elements(
    text: &str,
    mut visit: impl FnMut(&BytesStart<'_>) -> Option<()>,
) -> Option<()> {
    let mut reader = Reader::from_str(text);
    loop {
        match reader.read_event().ok()? {
            Event::Start(tag) | Event::Empty(tag) => visit(&tag)?,
            Event::Eof => return Some(()),
            _ => {}
        }
    }
}

pub(super) fn is_margin(key: &str) -> bool {
    key.strip_prefix("word/").is_some_and(|name| {
        name.ends_with(".xml") && (name.starts_with("header") || name.starts_with("footer"))
    })
}

pub(super) fn valid_attributes(tag: &BytesStart<'_>) -> bool {
    let mut names = BTreeSet::new();
    for attribute in tag.attributes().with_checks(false) {
        let Ok(attribute) = attribute else {
            return false;
        };
        if !names.insert(attribute.key)
            || attribute.value.contains('<')
            || attribute.normalized_value(XmlVersion::Implicit1_0).is_err()
        {
            return false;
        }
    }
    true
}
