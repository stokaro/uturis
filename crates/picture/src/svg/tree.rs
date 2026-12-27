//! Reads and draws a drawing with `usvg` and `resvg`.

use std::io::Cursor;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use data_url::DataUrl;
use image::ExtendedColorType::Rgba8;
use image::ImageEncoder;
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::roxmltree::{self, Document, ParsingOptions};
use resvg::usvg::{self, ImageHrefResolver, ImageKind, Options, Resolvers};
use uturis_base::{Error, LimitKind, Limits, NotShown, Result, Stop};

use super::cost::{self, Cost};
use super::drawing::New;
use super::elements::{self, DEEPEST, Elements};
use super::letters::Letters;
use super::plain::{self, Plain};
use super::work::Work;
use super::{DrawRequest, Fonts, WantedFonts, detect, too_deep, too_long, weight};
use super::{write, xml};
use crate::pixels::limit;
use crate::{Picture, PictureFile, Pixels, Request};

/// The elements, texts and comments of the XML. Each one needs about 200 bytes.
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
    xml::check(text)?;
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
        _ if text.contains("<!ENTITY %") => Error::not_supported("an SVG with such entities"),
        // The text of the error has words of the file.
        _ => Error::damaged("its XML is not correct"),
    })?;
    if !elements::is_svg(&document) {
        return Err(Error::UnknownFormat);
    }
    stop.check()?;

    let mut work = Work::new(stop);
    let elements = Elements::of(&document, &mut work)?;
    let sheets = plain::sheets(&elements, &mut work)?;
    let mut plain = plain::read(&elements, &sheets, &mut work)?;
    let weight = weight::check(&mut plain, &mut work)?;
    stop.check()?;

    let fonts = if plain.fonts.letters.is_empty() {
        Fonts::new()
    } else {
        fonts(&plain.fonts)
    };
    stop.check()?;
    let pictures = Pictures::read(&plain, limits, stop)?;
    let letters = Letters::find(fonts, &plain.letters, stop, &mut work)?;
    weight.check_fonts(letters.attempts())?;
    let has_picture: Vec<_> = pictures.all.iter().map(Option::is_some).collect();
    let text = write::write(&plain, &has_picture, &mut work)?;
    let tree = read(&text, &pictures, &letters)?;
    stop.check()?;
    cost::check_lines(&tree)?;
    stop.check()?;

    let missing = letters.missing(&tree, &plain.letters);
    plain.not_shown.parts += missing.capitals;
    let mut not_shown = std::mem::take(&mut plain.not_shown).into_list();
    let without_font: Vec<_> = plain
        .characters
        .iter()
        .filter(|(c, _)| missing.letters.contains(c))
        .collect();
    if !without_font.is_empty() {
        not_shown.push(NotShown::Characters {
            count: without_font.iter().map(|(_, count)| **count).sum(),
            known: without_font.iter().map(|(c, _)| **c).collect(),
        });
    }
    not_shown.extend(pictures.notes);
    if pictures.missing > 0 {
        not_shown.push(NotShown::Images {
            count: pictures.missing,
        });
    }
    Ok(Tree {
        tree,
        text: plain.words,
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

/// Some old programs forget to say that the elements are those of SVG. This is the text with that,
/// if it is missing.
fn with_namespace(document: &Document) -> Option<String> {
    let root = document.root_element();
    if root.tag_name().namespace().is_some() {
        return None;
    }
    let (before, element) = document.input_text().split_at(root.range().start);
    let rest = element.strip_prefix("<svg")?;
    let is_name = rest.starts_with(|c: char| c.is_whitespace() || matches!(c, '>' | '/'));
    is_name.then(|| format!("{before}<svg xmlns=\"http://www.w3.org/2000/svg\"{rest}"))
}

/// Gives the plain drawing to the library.
fn read(text: &str, pictures: &Pictures, letters: &Letters) -> Result<usvg::Tree> {
    let resolvers = Resolvers {
        image_href: ImageHrefResolver {
            // The new file has only the number of a picture.
            resolve_data: Box::new(|_, number, _, _| {
                let number: usize = std::str::from_utf8(&number).ok()?.parse().ok()?;
                pictures.all.get(number)?.clone().map(ImageKind::PNG)
            }),
            // It would open a file.
            resolve_string: Box::new(|_, _, _| None),
        },
        font: letters,
    };
    let options = Options {
        // The new file has the same levels, and the references have been counted.
        max_depth: 2 * DEEPEST,
        ..Options::default()
    };
    let tree = catch(|| {
        let document = Document::parse(text).map_err(usvg::Error::ParsingFailed)?;
        usvg::Tree::from_xmltree(&document, &options, &resolvers)
    });
    tree?.map_err(|error| match error {
        usvg::Error::ParsingFailed(roxmltree::Error::NodesLimitReached)
        | usvg::Error::ElementsLimitReached => too_deep(),
        usvg::Error::InvalidSize => Error::damaged("its size is not a size"),
        _ => Error::damaged("it is not a correct SVG"),
    })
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
        let no_memory = || limit(LimitKind::DecoderBytes, limits.decoder_bytes, 4 * count);
        if 4 * count > limits.decoder_bytes {
            return Err(no_memory());
        }
        let transform = Transform::from_scale(scale, scale);
        Cost::check(&self.tree, transform, [width, height], limits)?;
        stop.check()?;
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

/// The pictures inside of a drawing, read with the decoders of this crate.
#[derive(Default)]
struct Pictures {
    /// Each once, however often the drawing shows it. `resvg` takes no pixels, so this is a PNG that
    /// this crate has written. Nothing if it could not be read.
    all: Vec<Option<Arc<Vec<u8>>>>,
    /// How many elements show one that could not be read.
    missing: u32,
    /// What the pictures themselves have and do not show, each kind once.
    notes: Vec<NotShown>,
}

impl Pictures {
    fn read(plain: &Plain, limits: &Limits, stop: &Stop) -> Result<Self> {
        let mut pictures = Self::default();
        // The pixels of all of them, also of those that cannot be read.
        let mut pixels = 0;
        for address in &plain.pictures {
            let picture = match pictures.png(address, &mut pixels, limits, stop) {
                Ok(png) => Some(Arc::new(png)),
                Err(error @ (Error::Stopped | Error::OutOfTime | Error::Limit { .. })) => {
                    return Err(error);
                }
                Err(_) => None,
            };
            pictures.all.push(picture);
        }
        let used = plain.elements.iter().filter_map(New::picture);
        let missing = used.filter(|&picture| pictures.all[picture].is_none());
        pictures.missing = missing.count() as u32;
        Ok(pictures)
    }

    fn png(
        &mut self,
        address: &str,
        pixels: &mut u64,
        limits: &Limits,
        stop: &Stop,
    ) -> Result<Vec<u8>> {
        let damaged = || Error::damaged("a picture inside of it");
        let address = DataUrl::process(address).map_err(|_| damaged())?;
        let (file, _) = address.decode_to_vec().map_err(|_| damaged())?;
        let mut file = PictureFile::from_bytes(&file, None, limits, stop)?;
        let info = file.info(0, stop)?;
        *pixels += u64::from(info.width) * u64::from(info.height);
        if *pixels > limits.pixels {
            return Err(limit(LimitKind::Pixels, limits.pixels, *pixels));
        }
        let picture = file.decode(&Request::full(), stop)?;
        let (width, height) = (picture.width, picture.height);
        for note in picture.not_shown {
            if !self.notes.contains(&note) {
                self.notes.push(note);
            }
        }
        let mut png = Cursor::new(Vec::new());
        let encoder =
            PngEncoder::new_with_quality(&mut png, CompressionType::Fast, FilterType::Adaptive);
        let written = encoder.write_image(&picture.pixels.into_rgba(), width, height, Rgba8);
        written.map_err(|_| damaged())?;
        Ok(png.into_inner())
    }
}
