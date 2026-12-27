//! Read-only previews. All strings are inert text, including link targets and code.
//! Show the notices beside the preview. Block depth lets a caller fold children.
//! No path in the input is opened. See the crate README for limits.

use std::io::Read;
use uturis_base::{Error, LimitKind, Limits, Result, Stop};

#[cfg(feature = "source")]
mod source;
#[cfg(feature = "source")]
pub use source::grammar_licenses;
#[cfg(feature = "books")]
mod books;
#[cfg(feature = "books")]
pub use books::{Package, epub};
#[cfg(any(feature = "data", feature = "notebooks"))]
mod data;
mod lines;
#[cfg(feature = "tables")]
mod tables;

#[derive(Debug, PartialEq, Eq)]
pub enum Notice {
    Prefix,
    InvalidFormat,
    DisabledOrUnknown,
    ReplacedCharacters,
    PlainTail,
    RemovedControl,
    SkippedContent,
    MissingImage,
    UnsupportedStyle,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Block {
    Heading(String),
    Paragraph(String),
    Code(String),
    Output(String),
    Row(Vec<String>),
    Field(String, String),
    Node { depth: usize, label: String },
    Image { description: String, bytes: Vec<u8> },
}

/// A UTF-8 byte range in Preview::text. The caller chooses colors.
#[derive(Debug, PartialEq, Eq)]
pub struct Span {
    pub range: std::ops::Range<usize>,
    pub kind: String,
}

#[derive(Debug, Default)]
pub struct Preview {
    pub text: String,
    pub blocks: Vec<Block>,
    pub spans: Vec<Span>,
    pub notices: Vec<Notice>,
    pub encoding: &'static str,
}

impl Preview {
    fn note(&mut self, notice: Notice) {
        if !self.notices.contains(&notice) {
            self.notices.push(notice)
        }
    }
    fn fallback(&mut self, reason: Notice) {
        self.blocks.clear();
        self.spans.clear();
        self.note(reason);
    }
}

fn budget(limits: &Limits) -> usize {
    (limits.decoder_bytes / 64).min(1 << 20) as usize
}

/// Read only a bounded prefix. Pass a lowercase extension without the dot.
/// Set input_bytes high enough for the input or accept a prefix notice.
pub fn preview(mut input: impl Read, ext: &str, limits: &Limits, stop: &Stop) -> Result<Preview> {
    stop.check()?;
    let most = budget(limits);
    if most == 0 {
        return Err(Error::Limit {
            kind: LimitKind::DecoderBytes,
            most: limits.decoder_bytes,
            needed: Some(64),
        });
    }
    let mut cap = most.min(usize::try_from(limits.input_bytes).unwrap_or(usize::MAX));
    if matches!(ext, "csv" | "tsv") {
        cap = cap.min(64 * 1024);
    }
    if cap == 0 {
        return Err(Error::Limit {
            kind: LimitKind::InputBytes,
            most: 0,
            needed: Some(1),
        });
    }
    let mut bytes = Vec::new();
    let mut buf = [0; 8192];
    while bytes.len() < cap {
        stop.check()?;
        let n = buf.len().min(cap - bytes.len());
        let count = input.read(&mut buf[..n]).map_err(Error::Read)?;
        if count == 0 {
            break;
        }
        bytes.extend_from_slice(&buf[..count]);
    }
    let mut out = Preview::default();
    if bytes.len() == cap {
        out.note(Notice::Prefix);
    }
    let encoding = encoding_rs::Encoding::for_bom(&bytes)
        .map(|p| p.0)
        .unwrap_or_else(|| {
            if !matches!(std::str::from_utf8(&bytes),Err(e) if e.error_len().is_some()) {
                encoding_rs::UTF_8
            } else {
                encoding_rs::WINDOWS_1252
            }
        });
    let (text, encoding, errors) = encoding.decode(&bytes);
    out.encoding = encoding.name();
    if errors {
        out.note(Notice::ReplacedCharacters);
    }
    out.text = text.into_owned();
    let parsed = match ext {
        #[cfg(feature = "tables")]
        "csv" | "tsv" => tables::parse(&mut out, stop),
        #[cfg(feature = "data")]
        "json" | "jsonl" | "yaml" | "yml" | "toml" | "xml" | "plist" => {
            data::tree(&mut out, ext, stop)
        }
        #[cfg(feature = "notebooks")]
        "ipynb" => data::notebook(&mut out, stop),
        #[cfg(feature = "books")]
        "mhtml" | "fb2" => books::read(&mut out, ext, &bytes, stop),
        "epub" => {
            out.note(Notice::DisabledOrUnknown);
            Ok(())
        }
        _ => lines::parse(&mut out, ext, stop),
    };
    stop.check()?;
    if parsed.is_err() {
        out.fallback(Notice::InvalidFormat);
    }
    #[cfg(feature = "source")]
    if (out.blocks.is_empty() && out.spans.is_empty())
        || matches!(
            ext,
            "json" | "jsonl" | "yaml" | "yml" | "toml" | "xml" | "plist"
        )
    {
        source::highlight(&mut out, ext, stop)?;
    }
    stop.check()?;
    Ok(out)
}

#[cfg(feature = "formatted")]
pub mod formatted;
