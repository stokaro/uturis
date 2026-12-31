//! Reads the words of a file without the libraries, to find what they lose.

mod linked;
mod preview;
mod word;
mod xml;

use quick_xml::Reader;
use quick_xml::events::{BytesRef, BytesStart, Event};

use super::old_slides;
use super::package::Package;
use crate::{Kind, Missing, Names};

/// All parts together. A file with more has no comparison.
const MOST_BYTES: u64 = 256 << 20;

/// WordCraft reads no deeper text boxes, and draws no deeper tables.
const DEEPEST_TEXT_BOX: usize = 4;
const DEEPEST_TABLE: usize = 9;

#[derive(Default)]
pub struct Source {
    pub text: String,
    pub missing: Vec<Missing>,
}

pub fn binary_slides(bytes: &[u8]) -> Source {
    let text = old_slides::words(bytes);
    let missing = Vec::from_iter(text.is_none().then_some(Missing::NotCompared));
    let text = text.unwrap_or_default();
    Source { text, missing }
}

/// Nothing for a format that has no comparison, for example a table of Excel.
///
/// The libraries read a damaged part up to the damage, and most of them do not
/// say so. So such a part is a loss of its own.
pub fn read(file: crate::Drawing<'_>, kind: Kind) -> Option<Source> {
    let has_words = match kind {
        Kind::Docx => is_part_of_text,
        Kind::Pptx => is_part_of_slides,
        Kind::Odt | Kind::Ods | Kind::Odp | Kind::Odg => |name: &str| name == "content.xml",
        _ => return None,
    };
    // ArcForge is stricter than the libraries, for example about a file with a
    // byte after its end.
    let Some(package) = Package::open(file) else {
        return Some(Source {
            missing: vec![Missing::NotCompared],
            ..Source::default()
        });
    };
    let mut left = MOST_BYTES;
    let mut words = Words::new(kind);
    let (parts, mut is_compared) = comparison_parts(file.package?, kind, has_words);
    let mut references = word::References::default();
    let mut damaged = 0;
    let mut objects = 0;
    let mut outside = 0;
    for (name, has_words) in parts {
        // This is a second, optional reading. Do not request a part that
        // cannot fit in the remaining comparison budget.
        if package.size(name).is_some_and(|size| size > left) {
            is_compared = false;
            continue;
        }
        let word_part = kind == Kind::Docx && !has_words;
        let Some(content) = package.read(name, left) else {
            if word_part {
                damaged += 1;
            }
            is_compared = false;
            continue;
        };
        let Some(content) = xml::decode(content, &mut left) else {
            is_compared = false;
            continue;
        };
        if kind == Kind::Docx && name.eq_ignore_ascii_case("word/document.xml") {
            is_compared &= references.collect(&content).is_some();
        }
        if kind == Kind::Odt && has_words {
            match linked::linked(&content) {
                Some(count) => outside += count,
                None => is_compared = false,
            }
        }
        match preview::missing(kind, name, &content, &package, &mut left) {
            Some(absent) => objects += absent,
            None => is_compared = false,
        }
        let is_whole = if has_words {
            words.read(&content)
        } else if word_part {
            let key = name.to_ascii_lowercase();
            let root = if key == "word/styles.xml" {
                "styles"
            } else if key.starts_with("word/header") {
                "hdr"
            } else {
                "ftr"
            };
            complete_word_part(&content, root)
        } else {
            Words::new(kind).read(&content)
        };
        damaged += u64::from(!is_whole);
    }
    match references.missing(file.package?, &package, &mut left) {
        Some((absent, complete)) => {
            damaged += absent;
            is_compared &= complete;
        }
        None => is_compared = false,
    }
    let mut missing = Vec::new();
    if objects > 0 {
        missing.push(Missing::Objects { count: objects });
    }
    if damaged > 0 {
        missing.push(Missing::DamagedParts { count: damaged });
    }
    if !is_compared {
        missing.push(Missing::NotCompared);
    }
    let mut not_drawn = Names {
        count: outside,
        names: Vec::new(),
    };
    let is_of_pages = matches!(kind, Kind::Ods | Kind::Odp | Kind::Odg);
    if is_of_pages {
        // The reader of these files has its own list.
        words.objects.clear();
    }
    for object in std::mem::take(&mut words.objects) {
        let content = package.read(&format!("{object}/content.xml"), left);
        let content = content.unwrap_or_default();
        left -= content.len() as u64;
        let has = |name: &str| {
            content
                .windows(name.len())
                .any(|part| part == name.as_bytes())
        };
        // WordCraft draws formulas and charts itself, and for all others it has
        // only their picture. LibreOffice writes it in a format of its own.
        if has("<math") || has("<office:chart") || has_usual_picture(&package, &object) {
            continue;
        }
        not_drawn.count += 1;
        not_drawn.names.push(object);
        words.text.push('\n');
        // The object is lost in any case, and not only its words.
        let _ = words.read(&String::from_utf8_lossy(&content));
    }
    if not_drawn.count > 0 {
        missing.push(Missing::Pictures(not_drawn));
    }
    if words.deepest_text_box > DEEPEST_TEXT_BOX && !is_of_pages {
        missing.push(Missing::DeepTextBoxes);
    }
    if words.deepest_table > DEEPEST_TABLE && !is_of_pages {
        missing.push(Missing::DeepTables);
    }
    Some(Source {
        text: words.text,
        missing,
    })
}

fn has_usual_picture(package: &Package, object: &str) -> bool {
    let picture = package.read(&format!("ObjectReplacements/{object}"), MOST_BYTES);
    picture.is_some_and(|picture| !picture.is_empty() && !picture.starts_with(b"VCLMTF"))
}

// A rejected path can still identify a gap in the comparison. Ignore
// redundant separators and current-directory components for reporting
// only. Never resolve a parent directory or use this key for a read.
fn comparison_key(name: &str, readable: bool) -> String {
    if readable {
        return name.to_ascii_lowercase();
    }
    let mut key = String::new();
    for part in name.split(['/', '\\']) {
        if matches!(part, "" | ".") {
            continue;
        }
        if !key.is_empty() {
            key.push('/');
        }
        key.push_str(part);
    }
    key.make_ascii_lowercase();
    key
}

// Match the usual ASCII names without changing the address of a part.
// Never choose between two spellings or try to open an invalid name.
fn comparison_parts<'a>(
    package: &'a crate::package::Package<'_>,
    kind: Kind,
    has_words: fn(&str) -> bool,
) -> (Vec<(&'a str, bool)>, bool) {
    let mut positions = std::collections::BTreeMap::new();
    let mut selected = Vec::new();
    let mut complete = true;
    for (name, readable) in package.listed_names() {
        let key = comparison_key(name, readable);
        let text = has_words(&key);
        if !text && !check_only(&key, kind) {
            continue;
        }
        // Reserve the spelling even if the package rejected it as a duplicate.
        complete &= readable;
        let first = *positions.entry(key).or_insert(selected.len());
        if first == selected.len() {
            selected.push(readable.then_some((name, text)));
        } else {
            complete = false;
            selected[first] = None;
        }
    }
    (selected.into_iter().flatten().collect(), complete)
}

// Neither style names nor words from unused headers and footers belong in
// the comparison. Still check their XML for damaged elements and attributes.
fn complete_word_part(content: &str, expected: &str) -> bool {
    let mut reader = Reader::from_str(content);
    let mut depth = 0_usize;
    let mut root = false;
    loop {
        let Ok(event) = reader.read_event() else {
            return false;
        };
        match &event {
            Event::Start(tag) | Event::Empty(tag) => {
                if !word::valid_attributes(tag) {
                    return false;
                }
                if depth == 0 {
                    if root || tag.local_name().as_ref() != expected {
                        return false;
                    }
                    root = true;
                }
                depth += usize::from(matches!(event, Event::Start(_)));
            }
            Event::End(_) if depth == 0 => return false,
            Event::End(_) => depth -= 1,
            Event::Text(text) if depth == 0 && !text.xml10_content().trim().is_empty() => {
                return false;
            }
            Event::GeneralRef(name) if depth == 0 || letter(name).is_none() => return false,
            Event::CData(_) if depth == 0 => return false,
            Event::Eof => return root && depth == 0,
            _ => {}
        }
    }
}

/// Headers, footers and styles can contain words that no page uses.
fn check_only(name: &str, kind: Kind) -> bool {
    match kind {
        Kind::Docx => name == "word/styles.xml" || word::is_margin(name),
        Kind::Odt | Kind::Ods | Kind::Odp | Kind::Odg => name == "styles.xml",
        _ => false,
    }
}

fn is_part_of_text(name: &str) -> bool {
    let parts = ["document", "footnotes", "endnotes", "comments"];
    let is_drawing =
        |name: &str| name.starts_with("diagrams/data") || name.starts_with("charts/chart");
    let name = name
        .strip_prefix("word/")
        .filter(|name| name.ends_with(".xml"));
    name.is_some_and(|name| parts.iter().any(|part| name.starts_with(part)) || is_drawing(name))
}

fn is_part_of_slides(name: &str) -> bool {
    let parts = [
        "slides/slide",
        "notesslides/notesslide",
        "comments/",
        "diagrams/data",
        "charts/chart",
    ];
    let name = name
        .strip_prefix("ppt/")
        .filter(|name| name.ends_with(".xml"));
    name.is_some_and(|name| parts.iter().any(|part| name.starts_with(part)))
}

struct Words {
    kind: Kind,
    text: String,
    deepest_text_box: usize,
    deepest_table: usize,
    /// The places of the documents inside of an OpenDocument file.
    objects: Vec<String>,
}

impl Words {
    fn new(kind: Kind) -> Self {
        Self {
            kind,
            text: String::new(),
            deepest_text_box: 0,
            deepest_table: 0,
            objects: Vec::new(),
        }
    }

    /// Adds the words of one part, up to its first mistake. Says whether the part
    /// has none.
    #[must_use]
    fn read(&mut self, content: &str) -> bool {
        let mut reader = Reader::from_str(content);
        let (mut text_boxes, mut tables, mut inside, mut skipped) = (0_usize, 0_usize, 0_usize, 0);
        let (mut open, mut is_whole) = (0_usize, true);
        loop {
            let Ok(event) = reader.read_event() else {
                return false;
            };
            match event {
                Event::Start(start) => {
                    open += 1;
                    let name = start.local_name();
                    let name = name.as_ref();
                    if skipped > 0 || self.is_skipped(name) {
                        skipped += 1;
                        continue;
                    }
                    match name {
                        // These stand inside of a paragraph.
                        "txbxContent" | "text-box" => {
                            text_boxes += 1;
                            self.text.push('\n');
                        }
                        "note" => self.text.push('\n'),
                        "object" | "object-ole" => self.add_object(&start),
                        "tbl" | "table" => tables += 1,
                        _ if self.has_text(name) => inside += 1,
                        _ => {}
                    }
                    self.deepest_text_box = self.deepest_text_box.max(text_boxes);
                    self.deepest_table = self.deepest_table.max(tables);
                }
                Event::End(end) => {
                    open -= 1;
                    if skipped > 0 {
                        skipped -= 1;
                        continue;
                    }
                    let name = end.local_name();
                    match name.as_ref() {
                        "txbxContent" | "text-box" => text_boxes -= 1,
                        "tbl" | "table" => tables -= 1,
                        "p" | "h" | "tc" | "pt" | "note-citation" => self.text.push('\n'),
                        name if self.has_text(name) => {
                            inside -= 1;
                            if name != "t" {
                                self.text.push('\n');
                            }
                        }
                        _ => {}
                    }
                }
                Event::Empty(empty) if skipped == 0 => {
                    let name = empty.local_name();
                    if matches!(name.as_ref(), "object" | "object-ole") {
                        self.add_object(&empty);
                    }
                    if matches!(
                        name.as_ref(),
                        "tab" | "br" | "cr" | "s" | "line-break" | "p"
                    ) {
                        self.text.push(' ');
                    }
                }
                Event::Text(text) if self.is_read(inside, skipped) => {
                    self.text += &text.xml10_content();
                }
                Event::CData(text) if self.is_read(inside, skipped) => {
                    self.text += &text.xml10_content();
                }
                Event::GeneralRef(name) if self.is_read(inside, skipped) => {
                    let letter = letter(&name);
                    is_whole &= letter.is_some();
                    self.text.extend(letter);
                }
                // The reader does not mind elements without an end.
                Event::Eof => return is_whole && open == 0,
                _ => {}
            }
        }
    }

    fn add_object(&mut self, element: &BytesStart<'_>) {
        let mut attributes = element.attributes().flatten();
        let place = attributes.find(|attribute| attribute.key.local_name().as_ref() == "href");
        if let Some(place) = place.filter(|_| self.kind == Kind::Odt) {
            let place = place.value.trim_start_matches("./").trim_end_matches('/');
            self.objects.push(place.into());
        }
    }

    /// In OpenDocument, everything between the elements is text.
    fn is_read(&self, inside: usize, skipped: usize) -> bool {
        skipped == 0 && (inside > 0 || self.is_open())
    }

    /// `t` has the text of paragraphs and formulas, `v` the names in a chart,
    /// and `text` the old comments of slides. Deleted text has another name.
    fn has_text(&self, name: &str) -> bool {
        !self.is_open() && matches!(name, "t" | "v" | "text")
    }

    fn is_open(&self) -> bool {
        matches!(self.kind, Kind::Odt | Kind::Ods | Kind::Odp | Kind::Odg)
    }

    /// The numbers of slides and today's date are fields. The others are about
    /// the file, or deleted.
    fn is_skipped(&self, name: &str) -> bool {
        match self.kind {
            Kind::Odt => matches!(
                name,
                "tracked-changes"
                    | "creator"
                    | "date"
                    | "title"
                    | "desc"
                    | "forms"
                    | "scripts"
                    | "automatic-styles"
                    | "font-face-decls"
                    | "binary-data"
            ),
            // The help for somebody who fills a cell is in no cell.
            Kind::Ods => matches!(
                name,
                "tracked-changes"
                    | "creator"
                    | "date"
                    | "title"
                    | "desc"
                    | "forms"
                    | "scripts"
                    | "automatic-styles"
                    | "font-face-decls"
                    | "binary-data"
                    | "content-validations"
                    | "dde-links"
                    | "page-number"
                    | "page-count"
                    | "sheet-name"
                    | "file-name"
            ),
            // A page without a footer can have the text of one all the same.
            Kind::Odp | Kind::Odg => matches!(
                name,
                "creator"
                    | "date"
                    | "title"
                    | "desc"
                    | "forms"
                    | "scripts"
                    | "automatic-styles"
                    | "font-face-decls"
                    | "binary-data"
                    | "header-decl"
                    | "footer-decl"
                    | "date-time-decl"
                    | "page-number"
                    | "page-count"
                    | "page-name"
                    | "sheet-name"
            ),
            Kind::Pptx => matches!(name, "fld" | "numCache" | "numLit"),
            _ => matches!(name, "numCache" | "numLit"),
        }
    }
}

pub fn letter(name: &BytesRef<'_>) -> Option<char> {
    if let Ok(Some(letter)) = name.resolve_char_ref() {
        return Some(letter);
    }
    Some(match &*name.xml10_content() {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(kind: Kind, content: &str) -> Words {
        let mut words = Words::new(kind);
        assert!(words.read(content));
        words
    }

    #[test]
    fn a_damaged_part_gives_its_words_up_to_the_damage() {
        for damaged in [
            "<p><t>One</t></p><p><t>Two</t>",
            "<p><t>One</t></p><p><t>Two</t></",
            "<p><t>One</t></p><p><t>Two</t></x>",
            "<p><t>One</t></p><p><t>Two</t><t>&nobody;</t></p>",
        ] {
            let mut words = Words::new(Kind::Pptx);
            assert!(!words.read(damaged), "{damaged}");
            assert_eq!(words.text.trim(), "One\nTwo", "{damaged}");
        }
    }

    #[test]
    fn the_runs_of_a_word_stay_together() {
        let words = read(
            Kind::Docx,
            "<w:p><w:r><w:t>Con</w:t></w:r><w:r><w:t>tract A&amp;B &#8364;</w:t><w:tab/>\
             <w:t>4711</w:t></w:r></w:p><w:p><w:t>End</w:t></w:p>",
        );
        assert_eq!(words.text, "Contract A&B \u{20ac} 4711\nEnd\n");
    }

    #[test]
    fn deleted_text_and_fields_are_no_words() {
        let deleted = "<w:p><w:del><w:r><w:delText>old</w:delText></w:r></w:del>\
                       <w:instrText>PAGE</w:instrText><w:t>new</w:t></w:p>";
        assert_eq!(read(Kind::Docx, deleted).text, "new\n");
        let slide = "<a:p><a:fld><a:rPr/><a:t>7</a:t></a:fld><a:r><a:t>Talk</a:t></a:r></a:p>";
        assert_eq!(read(Kind::Pptx, slide).text, "Talk\n");
        let letter = "<office:text><text:tracked-changes><text:p>old</text:p>\
                      </text:tracked-changes><text:p>new<text:s/>word</text:p></office:text>";
        assert_eq!(read(Kind::Odt, letter).text, "new word\n");
    }

    #[test]
    fn a_note_is_not_a_part_of_the_word_before_it() {
        let letter = "<text:p>word<text:note><text:note-citation>1</text:note-citation>\
                      <text:note-body><text:p>Below</text:p></text:note-body></text:note></text:p>";
        assert_eq!(read(Kind::Odt, letter).text, "word\n1\nBelow\n\n");
    }

    #[test]
    fn a_letter_names_the_documents_inside_of_it() {
        let letter = "<draw:frame><draw:object xlink:href=\"./Object 1\"/><draw:image \
                      xlink:href=\"./ObjectReplacements/Object 1\"/></draw:frame>\
                      <draw:object-ole xlink:href=\"./Object 2/\"></draw:object-ole>";
        assert_eq!(read(Kind::Odt, letter).objects, ["Object 1", "Object 2"]);
    }

    #[test]
    fn the_depth_counts_only_what_is_inside_each_other() {
        let boxes = |count: usize| {
            let (start, end) = ("<w:txbxContent>", "</w:txbxContent>");
            format!("{}<w:t>a</w:t>{}", start.repeat(count), end.repeat(count))
        };
        assert_eq!(read(Kind::Docx, &boxes(5)).deepest_text_box, 5);
        let beside = format!("<w:p>{}{}</w:p>", boxes(3), boxes(2));
        assert_eq!(read(Kind::Docx, &beside).deepest_text_box, 3);
        let tables = format!("{}{}", "<w:tbl>".repeat(10), "</w:tbl>".repeat(10));
        assert_eq!(read(Kind::Docx, &tables).deepest_table, 10);
    }
}
