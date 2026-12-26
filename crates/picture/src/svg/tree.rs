//! Reads and draws a drawing with `usvg` and `resvg`.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

use image::ExtendedColorType::Rgba8;
use image::ImageEncoder;
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::roxmltree::{self, Document, ParsingOptions};
use resvg::usvg::{
    self, Font, FontData, FontKey, FontResolver, FontdbResolver, Group, ImageHrefResolver,
    ImageKind, Node, Options, Resolvers,
};
use uturis_base::{Error, LimitKind, Limits, NotShown, Result, Stop};

use super::cost::{self, Cost};
use super::fonts::FontSource;
use super::scan::{self, DEEPEST, SVG, add_line};
use super::{DrawRequest, Fonts, UsualFont, WantedFonts, detect, too_long};
use crate::pixels::limit;
use crate::{Picture, PictureFile, Pixels, Request};

/// The elements, texts and comments of the XML. Each one needs about 200 bytes. No drawing with so
/// many is within the limit for the time.
const MOST_NODES: u32 = 600_000;

pub struct Tree {
    tree: usvg::Tree,
    text: String,
    not_shown: Vec<NotShown>,
    limits: Limits,
}

pub fn open(
    file: &[u8],
    fonts: impl FnOnce(&WantedFonts) -> Fonts,
    limits: &Limits,
    stop: &Stop,
) -> Result<Tree> {
    stop.check()?;
    let size = file.len() as u64;
    if size > limits.input_bytes {
        return Err(limit(LimitKind::InputBytes, limits.input_bytes, size));
    }
    let text = match detect::text(file) {
        Some(text) => text,
        None if detect::is_svg(file) => {
            return Err(Error::not_supported(
                "an SVG with this encoding of its text",
            ));
        }
        None => return Err(Error::UnknownFormat),
    };
    // Web servers can write empty lines in front of the file.
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text).trim_start();
    let complete;
    let mut document = parse(text);
    if let Some(text) = document.as_ref().ok().and_then(with_namespace) {
        complete = text;
        document = parse(&complete);
    }
    let document = document.map_err(|error| match error {
        _ if !detect::is_svg(file) => Error::UnknownFormat,
        roxmltree::Error::UnexpectedEndOfStream | roxmltree::Error::UnclosedRootNode => {
            Error::EndMissing
        }
        roxmltree::Error::NodesLimitReached => too_long(None),
        roxmltree::Error::AttributesLimitReached | roxmltree::Error::NamespacesLimitReached => {
            Error::not_supported("an SVG with so many attributes")
        }
        // The text of the error has words of the file.
        _ => Error::damaged("its XML is not correct"),
    })?;
    let found = scan::look(&document)?;
    stop.check()?;

    let fonts = if found.fonts.letters.is_empty() {
        Fonts::new()
    } else {
        fonts(&found.fonts)
    };
    let resolver = Resolver {
        fonts: FontdbResolver::new(move || database(fonts)),
        has_no_font: AtomicBool::new(false),
        stop: stop.clone(),
    };
    let pictures = Pictures {
        limits: *limits,
        stop: stop.clone(),
        pixels: AtomicU64::new(0),
        not_read: AtomicU32::new(0),
        notes: Mutex::new(Vec::new()),
        problem: Mutex::new(None),
    };
    let resolvers = Resolvers {
        image_href: ImageHrefResolver {
            resolve_data: Box::new(|_, data, _, _| pictures.read(&data)),
            // It would open a file.
            resolve_string: Box::new(|_, _, _| None),
        },
        font: &resolver,
    };
    let options = Options {
        max_depth: DEEPEST,
        ..Options::default()
    };
    let tree = catch(|| usvg::Tree::from_xmltree(&document, &options, &resolvers));
    drop(resolvers);
    stop.check()?;
    let Pictures {
        not_read,
        notes,
        problem,
        ..
    } = pictures;
    if let Some(error) = problem.into_inner().ok().flatten() {
        return Err(error);
    }
    let tree = tree?.map_err(|error| match error {
        usvg::Error::ParsingFailed(roxmltree::Error::NodesLimitReached)
        | usvg::Error::ElementsLimitReached => scan::too_deep(),
        usvg::Error::InvalidSize => Error::damaged("its size is not a size"),
        _ => Error::damaged("it is not a correct SVG"),
    })?;

    cost::check_lines(&tree)?;
    stop.check()?;

    let mut words = Words::default();
    words.of(tree.root());
    let has_no_font = resolver.has_no_font.into_inner();
    let mut characters = words.without_font;
    if has_no_font {
        // The library says nothing about a text that got no font.
        let shown = |c: &char| words.shown.contains(c) || c.is_whitespace();
        characters.clear();
        for c in found.words.chars().filter(|c| !shown(c)) {
            *characters.entry(c).or_default() += 1;
        }
    }
    let mut text = if has_no_font { found.words } else { words.text };
    add_line(&mut text, &found.words_of_parts);
    let mut not_shown = found.not_shown;
    if !characters.is_empty() {
        not_shown.push(NotShown::Characters {
            count: characters.values().sum(),
            known: characters.into_keys().collect(),
        });
    }
    not_shown.extend(notes.into_inner().unwrap_or_default());
    let count = not_read.into_inner();
    if count > 0 {
        not_shown.push(NotShown::Images { count });
    }
    Ok(Tree {
        tree,
        text,
        not_shown,
        limits: *limits,
    })
}

fn parse(text: &str) -> std::result::Result<Document<'_>, roxmltree::Error> {
    let options = ParsingOptions {
        // Drawing programs write the names of their formats as entities.
        allow_dtd: true,
        nodes_limit: MOST_NODES,
        ..ParsingOptions::default()
    };
    Document::parse_with_options(text, options)
}

/// Some old programs forget to say that the elements are those of SVG. The library then sees no
/// drawing at all. This is the text with that, if it is missing.
fn with_namespace(document: &Document) -> Option<String> {
    let root = document.root_element();
    if root.tag_name().namespace().is_some() {
        return None;
    }
    let (before, element) = document.input_text().split_at(root.range().start);
    let rest = element.strip_prefix("<svg")?;
    let is_name = rest.starts_with(|c: char| c.is_whitespace() || matches!(c, '>' | '/'));
    is_name.then(|| format!("{before}<svg xmlns=\"{SVG}\"{rest}"))
}

impl Tree {
    pub fn size(&self) -> (f32, f32) {
        let size = self.tree.size();
        (size.width(), size.height())
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn not_shown(&self) -> &[NotShown] {
        &self.not_shown
    }

    pub fn draw(&self, request: &DrawRequest, stop: &Stop) -> Result<Picture> {
        stop.check()?;
        let limits = &self.limits;
        let side = request.longest_side.max(1);
        if side > limits.longest_side {
            let most = limits.longest_side.into();
            return Err(limit(LimitKind::LongestSide, most, side.into()));
        }
        let (width, height) = self.size();
        let scale = side as f32 / width.max(height);
        let pixels = |length: f32| (length * scale).round().clamp(1.0, side as f32) as u32;
        let (width, height) = (pixels(width), pixels(height));
        let count = u64::from(width) * u64::from(height);
        if count > limits.pixels {
            return Err(limit(LimitKind::Pixels, limits.pixels, count));
        }
        let transform = Transform::from_scale(scale, scale);
        Cost::check(&self.tree, transform, [width, height], limits)?;
        stop.check()?;
        let no_memory = || limit(LimitKind::DecoderBytes, limits.decoder_bytes, 4 * count);
        let mut pixmap = Pixmap::new(width, height).ok_or_else(no_memory)?;
        catch(|| resvg::render(&self.tree, transform, &mut pixmap.as_mut()))?;
        stop.check()?;
        // The colors are not multiplied with alpha any more.
        let pixels = Pixels::Rgba(pixmap.take_demultiplied());
        Ok(Picture::new(width, height, pixels).with_not_shown(self.not_shown.clone()))
    }
}

/// The libraries end the program at some numbers that nobody uses. The checks before should find all
/// of them, so this is only the last net. It does nothing in a program with `panic = "abort"`.
fn catch<T>(work: impl FnOnce() -> T) -> Result<T> {
    catch_unwind(AssertUnwindSafe(work))
        .map_err(|_| Error::not_supported("an SVG that the library cannot handle"))
}

/// Chooses fonts, and remembers whether a text got none.
struct Resolver {
    fonts: FontdbResolver,
    has_no_font: AtomicBool,
    stop: Stop,
}

impl FontResolver for Resolver {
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

    fn select_fallback(&self, c: char, font: &Font, used: &[FontKey]) -> Option<FontKey> {
        if self.stop.is_stopped() {
            return None;
        }
        self.fonts.select_fallback(c, font, used)
    }

    fn load(&self, key: FontKey) -> Option<FontData> {
        self.fonts.load(key)
    }
}

fn database(fonts: Fonts) -> fontdb::Database {
    let mut database = fontdb::Database::new();
    for source in fonts.sources {
        match source {
            // Its letters are missing then, and the result says so.
            FontSource::File(path) => drop(database.load_font_file(path)),
            FontSource::Bytes(bytes) => database.load_font_data(bytes),
        }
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

/// Reads the pictures inside of a drawing with the decoders of this crate.
struct Pictures {
    limits: Limits,
    stop: Stop,
    /// All of them together.
    pixels: AtomicU64,
    not_read: AtomicU32,
    /// What the pictures themselves have and do not show, each kind once.
    notes: Mutex<Vec<NotShown>>,
    /// An error that ends the work.
    problem: Mutex<Option<Error>>,
}

impl Pictures {
    fn read(&self, file: &[u8]) -> Option<ImageKind> {
        // Nobody needs the others after an error that ends the work.
        if self.problem.lock().ok()?.is_some() {
            return None;
        }
        match self.png(file) {
            Ok(png) => return Some(ImageKind::PNG(Arc::new(png))),
            Err(error @ (Error::Stopped | Error::OutOfTime | Error::Limit { .. })) => {
                if let Ok(mut problem) = self.problem.lock() {
                    problem.get_or_insert(error);
                }
            }
            Err(_) => drop(self.not_read.fetch_add(1, Relaxed)),
        }
        None
    }

    /// `resvg` takes no pixels, so it gets a PNG that this crate has written.
    fn png(&self, file: &[u8]) -> Result<Vec<u8>> {
        let mut file = PictureFile::from_bytes(file, None, &self.limits, &self.stop)?;
        let picture = file.decode(&Request::full(), &self.stop)?;
        let (width, height) = (picture.width, picture.height);
        let count = u64::from(width) * u64::from(height);
        let all = self.pixels.fetch_add(count, Relaxed) + count;
        if all > self.limits.pixels {
            return Err(limit(LimitKind::Pixels, self.limits.pixels, all));
        }
        if let Ok(mut notes) = self.notes.lock() {
            for note in picture.not_shown {
                if !notes.contains(&note) {
                    notes.push(note);
                }
            }
        }
        let mut png = Cursor::new(Vec::new());
        let encoder =
            PngEncoder::new_with_quality(&mut png, CompressionType::Fast, FilterType::Adaptive);
        let written = encoder.write_image(&picture.pixels.into_rgba(), width, height, Rgba8);
        written.map_err(|_| Error::damaged("a picture inside of it"))?;
        Ok(png.into_inner())
    }
}

/// The words of a drawing, and the characters without a font.
#[derive(Default)]
struct Words {
    text: String,
    shown: BTreeSet<char>,
    /// How often each one is there.
    without_font: BTreeMap<char, u32>,
}

impl Words {
    fn of(&mut self, group: &Group) {
        for node in group.children() {
            match node {
                Node::Group(group) => self.of(group),
                Node::Text(text) => {
                    let mut line = String::new();
                    for chunk in text.chunks() {
                        line.push_str(chunk.text());
                    }
                    let words = line.split_whitespace().collect::<Vec<_>>();
                    add_line(&mut self.text, &words.join(" "));
                    let spans = text.layouted().iter();
                    for glyph in spans.flat_map(|span| &span.positioned_glyphs) {
                        let has_font = glyph.id.0 != 0;
                        for c in glyph.text.chars().filter(|c| !c.is_whitespace()) {
                            if has_font {
                                self.shown.insert(c);
                            } else {
                                *self.without_font.entry(c).or_default() += 1;
                            }
                        }
                    }
                }
                Node::Path(_) | Node::Image(_) => {}
            }
        }
    }
}
