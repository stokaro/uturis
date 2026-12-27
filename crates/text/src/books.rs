use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use mailparse::MailHeaderMap;
use roxmltree::Document;
use std::collections::HashMap;

/// Read an entry from this package only. The caller implements archive access.
/// Return at most "most" uncompressed bytes and check stop while decompressing.
pub trait Package {
    fn entry(&mut self, name: &str, most: usize, stop: &Stop) -> Result<Vec<u8>>;
}

fn local(base: &str, path: &str) -> Option<String> {
    if path.is_empty() || path.starts_with('/') || path.contains([':', '%', '\\', '\0']) {
        return None;
    }
    let mut parts: Vec<_> = base.split('/').collect();
    parts.pop();
    for part in path.split('/') {
        match part {
            ".." => {
                parts.pop()?;
            }
            "" | "." => {}
            _ => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

/// Follow the book's spine, in order. Entry names never reach the file system.
pub fn epub(package: &mut impl Package, limits: &Limits, stop: &Stop) -> Result<Preview> {
    let mut left = budget(limits).min(usize::try_from(limits.input_bytes).unwrap_or(usize::MAX));
    let mut get = |name: &str| -> Result<Vec<u8>> {
        stop.check()?;
        let bytes = package.entry(name, left, stop)?;
        left = left
            .checked_sub(bytes.len())
            .ok_or(Error::damaged("package over budget"))?;
        Ok(bytes)
    };
    let invalid = || Error::damaged("invalid EPUB");
    let xml = |bytes: Vec<u8>| String::from_utf8(bytes).map_err(|_| invalid());
    let container = xml(get("META-INF/container.xml")?)?;
    let doc = Document::parse(&container).map_err(|_| invalid())?;
    let path = doc
        .descendants()
        .find_map(|n| n.attribute("full-path"))
        .and_then(|p| local("", p))
        .ok_or_else(invalid)?;
    let manifest = xml(get(&path)?)?;
    let doc = Document::parse(&manifest).map_err(|_| invalid())?;
    let items: HashMap<_, _> = doc
        .descendants()
        .filter_map(|n| Some((n.attribute("id")?, n.attribute("href")?)))
        .collect();
    let mut out = Preview {
        encoding: "UTF-8",
        ..Preview::default()
    };
    for (index, id) in doc
        .descendants()
        .filter_map(|n| n.attribute("idref"))
        .enumerate()
    {
        if index >= limits.frames as usize {
            out.note(Notice::Prefix);
            break;
        }
        let name = local(&path, items.get(id).ok_or_else(invalid)?).ok_or_else(invalid)?;
        let chapter = xml(get(&name)?)?;
        out.text.push_str(&chapter);
        if blocks(&mut out, &chapter, stop, |p| {
            local(&name, p).and_then(|s| get(&s).ok())
        })
        .is_err()
        {
            out.blocks.push(Block::Paragraph(chapter));
            out.note(Notice::InvalidFormat);
        }
        stop.check()?;
    }
    if out.text.is_empty() {
        return Err(invalid());
    }
    Ok(out)
}

pub fn read(
    out: &mut Preview,
    ext: &str,
    bytes: &[u8],
    stop: &Stop,
) -> std::result::Result<(), ()> {
    let mut images = HashMap::new();
    let mut pages = Vec::new();
    if ext == "fb2" {
        let doc = Document::parse(&out.text).map_err(|_| ())?;
        if !doc.root_element().has_tag_name("FictionBook") {
            return Err(());
        }
        for node in doc.descendants().filter(|n| n.has_tag_name("binary")) {
            let data = node
                .text()
                .unwrap_or_default()
                .split_whitespace()
                .collect::<String>();
            if let Ok(bytes) = STANDARD.decode(data) {
                images.insert(node.attribute("id").ok_or(())?.to_owned(), bytes);
            }
        }
        pages.push(out.text.clone());
    } else {
        // Bound recursive MIME parsing even if every boundary opens a nested part.
        if bytes
            .split(|b| *b == b'\n')
            .filter(|l| l.starts_with(b"--"))
            .count()
            > 128
        {
            return Err(());
        }
        let mail = mailparse::parse_mail(bytes).map_err(|_| ())?;
        for part in mail.parts() {
            if part.ctype.mimetype == "text/html" {
                pages.push(part.get_body().map_err(|_| ())?);
            } else if part.ctype.mimetype.starts_with("image/") {
                let name = part
                    .headers
                    .get_first_value("Content-ID")
                    .or_else(|| part.headers.get_first_value("Content-Location"))
                    .ok_or(())?;
                images.insert(
                    name.trim_matches(['<', '>']).to_owned(),
                    part.get_body_raw().map_err(|_| ())?,
                );
            } else if part.subparts.is_empty() {
                out.note(Notice::SkippedContent);
            }
        }
    }
    if pages.is_empty() {
        return Err(());
    }
    let mut left = bytes.len();
    for page in pages {
        blocks(out, &page, stop, |key| {
            let image = images.get(key.trim_start_matches('#').trim_start_matches("cid:"))?;
            left = left.checked_sub(image.len())?;
            Some(image.clone())
        })?;
    }
    Ok(())
}

fn blocks(
    out: &mut Preview,
    page: &str,
    stop: &Stop,
    mut image: impl FnMut(&str) -> Option<Vec<u8>>,
) -> std::result::Result<(), ()> {
    use html5gum::{Token, Tokenizer};
    let mut hidden = None;
    let mut heading = false;
    let mut line = String::new();
    let flush = |out: &mut Preview, line: &mut String, heading: bool| {
        if !line.trim().is_empty() {
            let text = line.trim().to_owned();
            out.blocks.push(if heading {
                Block::Heading(text)
            } else {
                Block::Paragraph(text)
            });
        }
        line.clear();
    };
    for token in Tokenizer::new(page) {
        if stop.is_stopped() {
            return Err(());
        }
        let token = token.map_err(|_| ())?;
        if let Some(ref name) = hidden {
            if matches!(token,Token::EndTag(ref t) if t.name==*name) {
                hidden = None;
            }
            continue;
        }
        match token {
            Token::StartTag(tag) => {
                let name = &tag.name[..];
                if matches!(
                    name,
                    b"script" | b"style" | b"iframe" | b"object" | b"binary" | b"template"
                ) {
                    if name != b"binary" {
                        out.note(Notice::SkippedContent);
                    }
                    if !tag.self_closing {
                        hidden = Some(tag.name);
                    }
                    continue;
                }
                let title = matches!(
                    name,
                    b"h1" | b"h2" | b"h3" | b"h4" | b"h5" | b"h6" | b"title"
                );
                if title
                    || matches!(
                        name,
                        b"p" | b"div" | b"br" | b"li" | b"tr" | b"img" | b"image"
                    )
                {
                    flush(out, &mut line, heading);
                    heading |= title;
                }
                if matches!(name, b"img" | b"image") {
                    let attr = |key: &[u8]| {
                        tag.attributes
                            .iter()
                            .find(|(k, _)| &k[..] == key)
                            .and_then(|(_, v)| std::str::from_utf8(v).ok())
                    };
                    let src = attr(b"src")
                        .or_else(|| attr(b"href"))
                        .or_else(|| attr(b"l:href"))
                        .or_else(|| attr(b"xlink:href"));
                    match src.and_then(&mut image) {
                        Some(bytes) => out.blocks.push(Block::Image {
                            description: attr(b"alt").unwrap_or_default().into(),
                            bytes,
                        }),
                        None => out.note(Notice::MissingImage),
                    }
                }
            }
            Token::EndTag(tag) => {
                let name = &tag.name[..];
                let title = matches!(
                    name,
                    b"h1" | b"h2" | b"h3" | b"h4" | b"h5" | b"h6" | b"title"
                );
                if title || matches!(name, b"p" | b"div" | b"li" | b"tr" | b"td") {
                    flush(out, &mut line, heading);
                    if title {
                        heading = false;
                    }
                }
            }
            Token::String(s) => line.push_str(&String::from_utf8_lossy(&s)),
            Token::Error(_) => out.note(Notice::InvalidFormat),
            _ => {}
        }
    }
    flush(out, &mut line, heading);
    if hidden.is_some() {
        out.note(Notice::SkippedContent);
    }
    Ok(())
}
