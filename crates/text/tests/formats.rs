use uturis_base::{Error, Limits, Stop};
use uturis_text::{Notice, preview};

#[test]
fn bounded_and_cancelable() {
    let stop = Stop::new();
    let mut limits = Limits::default();
    limits.input_bytes = 4;
    let result = preview(&b"unrecognized"[..], "unknown", &limits, &stop).unwrap();
    assert_eq!(result.text, "unre");
    assert!(result.notices.contains(&Notice::Prefix));
    stop.stop();
    assert!(matches!(
        preview(&b"x"[..], "csv", &limits, &stop),
        Err(Error::Stopped)
    ));
}

#[cfg(feature = "tables")]
#[test]
fn first_rows_are_independent_of_file_length() {
    use std::io::Read;
    let started = std::time::Instant::now();
    let mut input = b"item;value\n\"a;b\";42\ncaf\xe9;7\n"
        .as_slice()
        .chain(std::io::repeat(b'x'))
        .take(1_000_000_000);
    let out = preview(&mut input, "csv", &Limits::default(), &Stop::new()).unwrap();
    let elapsed = started.elapsed();
    assert_eq!(input.limit(), 1_000_000_000 - 65536);
    assert_eq!(out.encoding, "windows-1252");
    assert_eq!(out.blocks.len(), 3);
    assert!(elapsed.as_secs() < 1, "{elapsed:?}");
    println!("1 GB CSV prefix: {elapsed:?}");
}

#[cfg(feature = "source")]
#[test]
fn grammar_stops_at_long_lines() {
    let input = format!("fn main() {{}}\n{}\nlet a = 1;", "a".repeat(2049));
    let out = preview(input.as_bytes(), "rs", &Limits::default(), &Stop::new()).unwrap();
    assert!(!out.spans.is_empty());
    assert!(out.spans.iter().all(|s| s.range.end <= 13));
    assert_eq!(out.text, input);
    assert!(out.notices.contains(&Notice::PlainTail));
    assert!(!uturis_text::grammar_licenses().is_empty());
}

#[cfg(all(
    feature = "tables",
    feature = "data",
    feature = "books",
    feature = "notebooks",
    feature = "markup",
    feature = "manual",
    feature = "diff",
    feature = "terminal",
    feature = "cards"
))]
#[test]
fn structured_and_broken() {
    for (extensions, good, bad) in [
        ("csv tsv", "a\tb\n1\t2", "a,b\n1"),
        ("json", r#"{"a":[1,true]}"#, "{"),
        ("jsonl", "{}\n[]", "[]\n{"),
        ("yaml yml", "a: [1,2]", "a: ["),
        ("toml", "[a]\nb=1", "[a"),
        ("xml", "<a id='2'>text</a>", "<a>"),
        (
            "plist",
            "<plist><dict><key>x</key><true/></dict></plist>",
            "<html/>",
        ),
        (
            "ipynb",
            r##"{"cells":[{"cell_type":"markdown","source":"# Title"},{"cell_type":"code","source":["1+1"],"outputs":[{"text":["2"]}]}]}"##,
            "{}",
        ),
        (
            "fb2",
            "<FictionBook><body><p>Story</p><image href='#x'/></body><binary id='x'>AQI=</binary></FictionBook>",
            "<body/>",
        ),
        (
            "mhtml",
            "Content-Type: text/html\r\n\r\n<html><script>hidden</script><p>safe</p></html>",
            "broken",
        ),
        (
            "man 1 2 3 4 5 6 7 8 9",
            ".TH APP 1\n.SH NAME\nhello",
            "broken",
        ),
        ("diff patch", "@@ -1 +1 @@\n-old\n+new", "broken"),
        ("log ansi nfo", "\x1b[31mred\x1b[0m\x1b]title\x07", "\x1b["),
        ("srt vtt", "1\n00:00:00 --> 00:00:02\nsample", "00 -->"),
        ("vcf", "BEGIN:VCARD\nFN:A\nEND:VCARD", "BEGIN:VCARD"),
        (
            "ics",
            "BEGIN:VCALENDAR\nSUMMARY:Hi\nEND:VCALENDAR",
            "BEGIN:VCALENDAR",
        ),
    ] {
        for ext in extensions.split_whitespace() {
            let read =
                |s: &str| preview(s.as_bytes(), ext, &Limits::default(), &Stop::new()).unwrap();
            let out = read(good);
            assert!(
                !out.blocks.is_empty() || !out.spans.is_empty(),
                "{ext} {out:?}"
            );
            assert!(!out.notices.contains(&Notice::InvalidFormat), "{ext}");
            let out = read(bad);
            assert!(
                out.notices.contains(&Notice::InvalidFormat),
                "{ext} {out:?}"
            );
        }
    }
    for ext in ["adoc", "org", "wiki", "rst", "textile"] {
        for s in ["= Title\nBody", "? unknown"] {
            let out = preview(s.as_bytes(), ext, &Limits::default(), &Stop::new()).unwrap();
            assert_eq!(out.text, s);
            assert!(!out.blocks.is_empty());
        }
    }
}

#[cfg(feature = "books")]
#[test]
fn spine_order_and_local_images() {
    use uturis_text::{Block, Package, epub};
    struct Book(bool);
    impl Package for Book {
        fn entry(&mut self, path: &str, _: usize, _: &Stop) -> uturis_base::Result<Vec<u8>> {
            Ok(match path{
 "META-INF/container.xml" if self.0=>"<rootfile full-path='book/main.opf'/>",
 "META-INF/container.xml"=>"<bad>",
 "book/main.opf"=>"<package><item id='a' href='a'/><item id='b' href='b'/><spine><itemref idref='b'/><itemref idref='a'/></spine></package>",
 "book/a"=>"<html><p>last</p></html>",
 "book/b"=>"<html><h1>first</h1><script>run()</script><img src='cover'/><img src='https://invalid'/><img src='../../other'/></html>",
 "book/cover"=>"picture",
 _=>panic!("{path}")
 }.as_bytes().to_vec())
        }
    }
    let read = |b| epub(&mut Book(b), &Limits::default(), &Stop::new());
    let out = read(true).unwrap();
    assert!(matches!(
        out.blocks.as_slice(),
        [Block::Heading(_), Block::Image { .. }, Block::Paragraph(_)]
    ));
    assert!(out.notices.contains(&Notice::MissingImage));
    assert!(read(false).is_err());
}

#[cfg(feature = "books")]
#[test]
fn saved_html_joins_inline_words_and_drops_active_content() {
    let input=b"Content-Type: text/html\r\n\r\n<p>one <b>two</b><br>three<script>secret</script><img src='https://invalid'>";
    let out = preview(input.as_slice(), "mhtml", &Limits::default(), &Stop::new()).unwrap();
    assert_eq!(
        out.blocks,
        [
            uturis_text::Block::Paragraph("one two".into()),
            uturis_text::Block::Paragraph("three".into())
        ]
    );
    assert!(out.notices.contains(&Notice::MissingImage));
    assert!(out.notices.contains(&Notice::SkippedContent));
}
