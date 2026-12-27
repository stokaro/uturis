//! Finds a font for each letter of a drawing, and says which letters have none.
//!
//! The library stops at the first letter of a text that no font has, and looks for no other one. It
//! also does not say which are missing. So this looks into the fonts itself.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use fontdb::Database;
use resvg::usvg::{self, Font, FontData, FontKey, FontResolver, FontdbResolver, Group, Node, Text};
use skrifa::raw::TableProvider;
use skrifa::{FontRef, Tag, charmap::Charmap};
use uturis_base::{Result, Stop};

use super::fonts::FontSource;
use super::work::Work;
use super::{Fonts, UsualFont};

/// The fonts of a drawing.
pub struct Letters {
    fonts: FontdbResolver,
    /// The first font with each letter of the drawing.
    first: HashMap<char, FontKey>,
    /// All fonts in `first`, each once.
    others: Vec<FontKey>,
    has_no_font: AtomicBool,
    stop: Stop,
}

/// What the fonts do not have, although a drawing asks for it.
#[derive(Default)]
pub struct Missing {
    pub letters: BTreeSet<char>,
    /// The texts with small capitals that are drawn with small letters.
    pub capitals: u32,
}

impl Letters {
    pub fn find(
        fonts: Fonts,
        wanted: &BTreeSet<char>,
        stop: &Stop,
        work: &mut Work,
    ) -> Result<Self> {
        let database = database(fonts);
        let mut first = HashMap::new();
        let mut others = Vec::new();
        let mut open: Vec<_> = wanted.iter().copied().collect();
        // The keys of the library are the places in this list.
        for (key, face) in (0..).map(FontKey).zip(database.faces()) {
            if open.is_empty() {
                break;
            }
            work.pay(1_000 + 20 * open.len())?;
            let before = open.len();
            database.with_face_data(face.id, |data, index| {
                let Ok(font) = FontRef::from_index(data, index) else {
                    return;
                };
                let letters = Charmap::new(&font);
                open.retain(|&c| {
                    let is_there = letters.map(c).is_some();
                    if is_there {
                        first.insert(c, key);
                    }
                    !is_there
                });
            });
            if open.len() < before {
                others.push(key);
            }
        }
        Ok(Self {
            fonts: FontdbResolver::new(move || database),
            first,
            others,
            has_no_font: AtomicBool::new(false),
            stop: stop.clone(),
        })
    }

    /// How often the library can put a text together again, to find a font for each letter.
    pub fn attempts(&self) -> usize {
        self.others.len()
    }

    /// Looks at the texts that the library has made. `all` are the letters of the drawing.
    pub fn missing(&self, tree: &usvg::Tree, all: &BTreeSet<char>) -> Missing {
        let mut missing = Missing::default();
        if self.has_no_font.load(Relaxed) {
            missing.letters.clone_from(all);
        }
        // An empty .notdef outline can make an entire text disappear from
        // the tree. A character absent from the font map may still be part
        // of a shaped glyph, for example a combining accent.
        let mut unseen: BTreeSet<_> = all
            .iter()
            .copied()
            .filter(|&c| has_form(c) && !self.first.contains_key(&c))
            .collect();
        self.walk(tree.root(), &mut missing, &mut unseen);
        missing.letters.extend(unseen);
        missing
    }

    fn walk(&self, group: &Group, missing: &mut Missing, unseen: &mut BTreeSet<char>) {
        for node in group.children() {
            match node {
                Node::Group(group) => self.walk(group, missing, unseen),
                Node::Text(text) => self.look(text, missing, unseen),
                Node::Path(_) | Node::Image(_) => {}
            }
            node.subroots(|root| self.walk(root, missing, unseen));
        }
    }

    fn look(&self, text: &Text, missing: &mut Missing, unseen: &mut BTreeSet<char>) {
        let spans = text.layouted().iter();
        let mut fonts = HashSet::new();
        for glyph in spans.flat_map(|span| &span.positioned_glyphs) {
            fonts.insert(glyph.font);
            if !unseen.is_empty() {
                for c in glyph.text.chars() {
                    unseen.remove(&c);
                }
            }
            // The number of the sign that stands for a missing one.
            if glyph.id.0 != 0 {
                continue;
            }
            // A letter with its accents is one text. Only one of them may be missing.
            let letters = || glyph.text.chars().filter(|&c| has_form(c));
            let mut without_font = letters().filter(|c| !self.first.contains_key(c)).peekable();
            if without_font.peek().is_none() {
                // The library could not put them together.
                missing.letters.extend(letters().next());
            }
            missing.letters.extend(without_font);
        }
        let mut spans = text.chunks().iter().flat_map(|chunk| chunk.spans());
        let has_small = spans.any(|span| span.small_caps());
        if has_small && !fonts.into_iter().all(|font| self.has_capitals(font)) {
            missing.capitals += 1;
        }
    }

    /// Whether this font has small capitals.
    fn has_capitals(&self, key: FontKey) -> bool {
        self.load(key).is_some_and(|font| {
            let font = FontRef::from_index(font.data.as_ref().as_ref(), font.index).ok();
            let table = font.as_ref().and_then(|font| font.gsub().ok());
            let features = table.and_then(|table| table.feature_list().ok());
            features.is_some_and(|features| {
                let mut all = features.feature_records().iter();
                all.any(|feature| feature.feature_tag() == Tag::new(b"smcp"))
            })
        })
    }
}

impl FontResolver for Letters {
    fn select_font(&self, font: &Font) -> Option<FontKey> {
        if self.stop.is_stopped() {
            return None;
        }
        let key = self.fonts.select_font(font);
        if key.is_none() {
            self.has_no_font.store(true, Relaxed);
        }
        key
    }

    fn select_fallback(&self, c: char, _: &Font, used: &[FontKey]) -> Option<FontKey> {
        if self.stop.is_stopped() {
            return None;
        }
        // If no font has this letter, one with another letter of the drawing keeps the library going.
        let mut keys = self.first.get(&c).into_iter().chain(&self.others);
        keys.find(|key| !used.contains(key)).copied()
    }

    fn load(&self, key: FontKey) -> Option<FontData> {
        self.fonts.load(key)
    }
}

/// Signs that only say how others are joined or in which direction they go have no form.
fn has_form(c: char) -> bool {
    !c.is_control()
        && !matches!(
            c,
            '\u{ad}'
                | '\u{200b}'..='\u{200f}'
                | '\u{202a}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{fe00}'..='\u{fe0f}'
                | '\u{feff}'
                | '\u{e0100}'..='\u{e01ef}'
        )
}

fn database(fonts: Fonts) -> Database {
    let mut database = Database::new();
    for source in fonts.sources {
        let content = match source {
            // The library would open the file again for each look. If it cannot be read, its
            // characters are missing, and the result says so.
            FontSource::File(path) => match std::fs::read(path) {
                Ok(content) => Arc::new(content),
                Err(_) => continue,
            },
            FontSource::Content(content) => content,
        };
        database.load_font_source(fontdb::Source::Binary(content));
    }
    for [wanted, family] in fonts.names {
        let has = |face: &fontdb::FaceInfo, name: &str| {
            let mut families = face.families.iter();
            families.any(|(own, _)| own.eq_ignore_ascii_case(name))
        };
        if database.faces().any(|face| has(face, &wanted)) {
            continue;
        }
        let faces: Vec<_> = database
            .faces()
            .filter(|it| has(it, &family))
            .cloned()
            .collect();
        for mut face in faces {
            face.families = vec![(wanted.clone(), fontdb::Language::English_UnitedStates)];
            database.push_face_info(face);
        }
    }
    for (usual, family) in fonts.usual {
        match usual {
            UsualFont::Serif => database.set_serif_family(family),
            UsualFont::SansSerif => database.set_sans_serif_family(family),
            UsualFont::Monospace => database.set_monospace_family(family),
            UsualFont::Cursive => database.set_cursive_family(family),
            UsualFont::Fantasy => database.set_fantasy_family(family),
        }
    }
    database
}
