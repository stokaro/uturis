//! Shared, generated test files. See the crate README for reproduction.
mod api {
    pub use uturis_pdf::*;
}
#[path = "../../pdf/tests/common/mod.rs"]
pub mod pdf;
#[path = "../../picture/tests/common/mod.rs"]
pub mod picture;

#[derive(Clone, Debug)]
pub struct File {
    pub name: String,
    pub purpose: &'static str,
    pub bytes: Vec<u8>,
    pub picture: Option<uturis_picture::Format>,
}

/// Each picture uses the corresponding reader as a hint, including TGA.
pub fn files() -> Vec<File> {
    let mut files: Vec<_> = picture::samples()
        .into_iter()
        .map(|sample| File {
            name: format!("gradient.{:?}", sample.format).to_ascii_lowercase(),
            purpose: "A gradient and an edge show channel order and direction.",
            bytes: sample.bytes,
            picture: Some(sample.format),
        })
        .collect();
    let mut add = |name: &str, purpose, bytes: Vec<u8>| {
        files.push(File {
            name: name.into(),
            purpose,
            bytes,
            picture: None,
        })
    };
    add(
        "colors.pdf",
        "Four pages with different fills show page order.",
        pdf::four_page_pdf().as_ref().clone(),
    );
    add(
        "letter.rtf",
        "A paragraph with bold text.",
        br"{\rtf1\ansi One {\b word}.\par}".to_vec(),
    );
    add("letter.eml","A plain UTF-8 mail with a subject.",b"From: a@example.invalid\r\nTo: b@example.invalid\r\nSubject: Hello\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=UTF-8\r\n\r\nOne word.\r\n".to_vec());
    for (name, purpose, text) in [
        (
            "sample.rs",
            "A keyword and a string.",
            r#"fn main(){println!("test")}"#,
        ),
        (
            "quoted.csv",
            "A separator inside a field.",
            "a,b\n1,\"x,y\"\n",
        ),
        (
            "nested.json",
            "An array inside an object.",
            r#"{"a":[1,true]}"#,
        ),
        ("tree.xml", "Nested elements.", "<a><b>word</b></a>"),
        (
            "page.fb2",
            "A paragraph inside a book.",
            "<FictionBook><body><p>word</p></body></FictionBook>",
        ),
        (
            "saved.mhtml",
            "Saved HTML.",
            "Content-Type: text/html\r\n\r\n<p>Hello</p>",
        ),
        (
            "cells.ipynb",
            "A saved code cell.",
            r#"{"cells":[{"cell_type":"code","source":"1","outputs":[]}]}"#,
        ),
        ("section.org", "A heading and paragraph.", "* Heading\nWord"),
        ("entry.1", "A manual section.", ".SH NAME\nname"),
        (
            "color.ansi",
            "Foreground color and reset.",
            "\x1b[31mred\x1b[0m",
        ),
        (
            "event.ics",
            "A calendar summary.",
            "BEGIN:VCALENDAR\nSUMMARY:Hi\nEND:VCALENDAR",
        ),
        (
            "change.diff",
            "An added line and a removed one.",
            "-old\n+new",
        ),
        ("list.yaml", "A short list.", "a: [1,2]"),
        ("config.toml", "A table and an integer.", "[a]\nb=1"),
        ("cue.srt", "A timed line.", "1\n00:00:00 --> 00:00:01\nHi"),
    ] {
        add(name, purpose, text.as_bytes().to_vec());
    }
    files
}

/// Reproduce a case by file name and round number.
pub fn changed(file: &File, round: usize) -> Vec<u8> {
    let mut b = file.bytes.clone();
    if !b.is_empty() {
        let pos = round.wrapping_mul(7919).wrapping_add(17) % b.len();
        match round % 4 {
            0 => b.truncate(pos),
            1 => b[pos] ^= 1 << (round / 4 % 8),
            2 => {
                b.remove(pos);
            }
            _ => b.insert(pos, 0),
        }
    }
    b
}
