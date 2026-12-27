use std::num::NonZeroUsize;
use uturis_base::{Limits, Stop};
use uturis_office::{
    Error, Input, Kind, MailLayout, Missing, Recognized, convert, convert_mail, package, recognize,
};
use uturis_test_documents::office::{self, Parts};

struct Directory(Parts);
impl package::Parts for Directory {
    fn list(&self, _: package::Budget, _: &Stop) -> package::Result<Vec<package::Entry>> {
        Ok(self
            .0
            .iter()
            .enumerate()
            .map(|(id, (name, data))| package::Entry {
                id,
                name: name.clone(),
                size: Some(data.len() as u64),
            })
            .collect())
    }
    fn read(&self, i: usize, most: u64, _: &Stop) -> package::Result<Vec<u8>> {
        let data = &self.0[i].1;
        if data.len() as u64 > most {
            return Err(package::Failure::Limit {
                kind: uturis_base::LimitKind::WorkBytes,
                most,
                needed: Some(data.len() as u64),
            });
        }
        Ok(data.clone())
    }
}
#[test]
fn office_parts_and_bytes_describe_the_same_file() {
    let stop = Stop::new();
    for (kind, example) in [
        (Kind::Docx, office::docx()),
        (Kind::Xlsx, office::xlsx()),
        (Kind::Pptx, office::pptx()),
    ] {
        let bytes = office::pack(&example.parts);
        let directory = Directory(example.parts);
        let parts = package::Package::open(&directory, package::Budget::default(), &stop).unwrap();
        let input = Input::new(&bytes, &Limits::default(), &stop)
            .unwrap()
            .with_parts(&parts);
        let Some(Recognized::Type(mime)) = recognize(input).unwrap() else {
            panic!("{kind:?}")
        };
        assert_eq!(Kind::of(&mime), Some(kind));
        let out = convert(input, kind).unwrap();
        assert!(out.pdfs[0].starts_with(b"%PDF-"));
        assert!(!out.text.is_empty());
    }
}
#[test]
fn bounded_and_damaged_inputs() {
    let stop = Stop::new();
    let mut limits = Limits::default();
    let data = b"damaged";
    limits.input_bytes = 4;
    assert!(matches!(
        Input::new(data, &limits, &stop),
        Err(Error::Limit(_))
    ));
    let input = Input::new(data, &Limits::default(), &stop).unwrap();
    assert!(convert(input, Kind::Docx).is_err());
    assert!(convert_mail(input, MailLayout::default(), &jiff::tz::TimeZone::UTC).is_err());
    stop.stop();
    assert!(matches!(
        convert(input, Kind::Docx),
        Err(Error::Limit(uturis_base::Error::Stopped))
    ));
}
#[test]
fn a_preview_tells_the_caller_about_later_pages() {
    let stop = Stop::new();
    let data = br"{\rtf1\ansi First\page Second}";
    let input = Input::new(data, &Limits::default(), &stop).unwrap();
    let out = convert(input.first_pages(NonZeroUsize::MIN), Kind::Rtf).unwrap();
    assert!(
        out.missing
            .contains(&Missing::LastPagesOnlyInText { most: 1 })
    );
    assert!(out.text.contains("Second"));
}

#[test]
fn a_locked_part_is_not_an_absent_part() {
    struct Locked;
    impl package::Parts for Locked {
        fn list(&self, _: package::Budget, _: &Stop) -> package::Result<Vec<package::Entry>> {
            Ok(vec![package::Entry {
                id: 0,
                name: "[Content_Types].xml".into(),
                size: None,
            }])
        }
        fn read(&self, _: usize, _: u64, _: &Stop) -> package::Result<Vec<u8>> {
            Err(package::Failure::PasswordNeeded)
        }
    }
    let stop = Stop::new();
    let parts = package::Package::open(&Locked, package::Budget::default(), &stop).unwrap();
    let input = Input::new(b"PK\x03\x04abcdefgh", &Limits::default(), &stop)
        .unwrap()
        .with_parts(&parts);
    assert!(matches!(
        recognize(input),
        Err(Error::Package(package::Failure::PasswordNeeded))
    ));
}

#[test]
fn the_text_includes_the_rendered_list_number_once() {
    let mut files = office::docx().parts;
    let mut replace = |name: &str, old: &str, new: &str| {
        let (_, data) = files.iter_mut().find(|(path, _)| path == name).unwrap();
        let xml = std::str::from_utf8(data).unwrap();
        assert!(xml.contains(old));
        *data = xml.replace(old, new).into_bytes();
    };
    replace(
        "word/document.xml",
        r#"<w:pStyle w:val="Heading1"/>"#,
        r#"<w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr>"#,
    );
    replace(
        "word/_rels/document.xml.rels",
        "</Relationships>",
        r#"<Relationship Id="rId90" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering" Target="numbering.xml"/></Relationships>"#,
    );
    replace(
        "[Content_Types].xml",
        "</Types>",
        r#"<Override PartName="/word/numbering.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml"/></Types>"#,
    );
    files.push(("word/numbering.xml".into(), br#"<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
    <w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum>
    <w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#.to_vec()));
    let bytes = office::pack(&files);
    let directory = Directory(files);
    let stop = Stop::new();
    let parts = package::Package::open(&directory, package::Budget::default(), &stop).unwrap();
    let input = Input::new(&bytes, &Limits::default(), &stop)
        .unwrap()
        .with_parts(&parts);
    let result = convert(input, Kind::Docx).unwrap();
    for text in [result.text, result.shown] {
        assert!(text.starts_with("1. Headingword"), "{text}");
    }
}

#[test]
fn damaged_comparison_xml_keeps_the_pdf_but_a_password_or_limit_stops_it() {
    struct Damaged<'a>(&'a Directory, fn() -> package::Failure);
    impl package::Parts for Damaged<'_> {
        fn list(
            &self,
            budget: package::Budget,
            stop: &Stop,
        ) -> package::Result<Vec<package::Entry>> {
            self.0.list(budget, stop)
        }
        fn read(&self, id: usize, most: u64, stop: &Stop) -> package::Result<Vec<u8>> {
            if self.0.0[id].0 == "word/document.xml" {
                return Err((self.1)());
            }
            self.0.read(id, most, stop)
        }
    }
    let directory = Directory(office::docx().parts);
    let bytes = office::pack(&directory.0);
    let stop = Stop::new();
    let run = |fail| {
        let adapter = Damaged(&directory, fail);
        let parts = package::Package::open(&adapter, package::Budget::default(), &stop).unwrap();
        let input = Input::new(&bytes, &Limits::default(), &stop)
            .unwrap()
            .with_parts(&parts);
        convert(input, Kind::Docx)
    };
    let result = run(|| package::Failure::damaged("part")).unwrap();
    assert!(result.pdfs[0].starts_with(b"%PDF-"));
    assert!(result.missing.contains(&Missing::NotCompared));
    assert!(matches!(
        run(|| package::Failure::PasswordNeeded),
        Err(Error::Package(package::Failure::PasswordNeeded))
    ));
    assert!(matches!(
        run(|| package::Failure::Limit {
            kind: uturis_base::LimitKind::WorkBytes,
            most: 12,
            needed: None
        }),
        Err(Error::Package(package::Failure::Limit { .. }))
    ));
}

#[test]
fn declared_xml_sizes_are_checked_before_layout() {
    let stop = Stop::new();
    let directory = Directory(vec![
        ("a.XML".into(), vec![0; 8]),
        ("b.rels".into(), vec![0; 7]),
    ]);
    for (part, total) in [(7, 16), (8, 14)] {
        let budget = package::Budget {
            part,
            total,
            ..Default::default()
        };
        let parts = package::Package::open(&directory, budget, &stop).unwrap();
        let file = Input::new(b"unreadable", &Limits::default(), &stop)
            .unwrap()
            .with_parts(&parts);
        assert!(matches!(
            convert(file, Kind::Docx),
            Err(Error::Package(package::Failure::Limit { .. }))
        ));
    }
}

#[test]
fn a_duplicate_part_excluded_from_comparison_is_reported() {
    let stop = Stop::new();
    let mut directory = Directory(office::docx().parts);
    let bytes = office::pack(&directory.0);
    for _ in 0..2 {
        directory.0.push(("word/media/x.png".into(), Vec::new()));
    }
    let parts = package::Package::open(&directory, package::Budget::default(), &stop).unwrap();
    let input = Input::new(&bytes, &Limits::default(), &stop)
        .unwrap()
        .with_parts(&parts);
    let result = convert(input, Kind::Docx).unwrap();
    assert!(!result.missing.contains(&Missing::NotCompared));
    directory.0.push(("word/document.xml".into(), Vec::new()));
    let parts = package::Package::open(&directory, package::Budget::default(), &stop).unwrap();
    assert_eq!(parts.skipped().duplicate, 2);
    let input = Input::new(&bytes, &Limits::default(), &stop)
        .unwrap()
        .with_parts(&parts);
    let result = convert(input, Kind::Docx).unwrap();
    assert!(result.pdfs[0].starts_with(b"%PDF-"));
    assert!(result.missing.contains(&Missing::NotCompared));
}

#[test]
fn an_oversized_comparison_part_is_not_requested() {
    struct Slides(Directory);
    impl package::Parts for Slides {
        fn list(
            &self,
            budget: package::Budget,
            stop: &Stop,
        ) -> package::Result<Vec<package::Entry>> {
            let mut entries = self.0.list(budget, stop)?;
            entries.push(package::Entry {
                id: usize::MAX,
                name: "ppt/slides/slide99.xml".into(),
                size: Some(300 << 20),
            });
            Ok(entries)
        }
        fn read(&self, id: usize, most: u64, stop: &Stop) -> package::Result<Vec<u8>> {
            assert_ne!(id, usize::MAX);
            self.0.read(id, most, stop)
        }
    }
    let stop = Stop::new();
    let slides = office::pptx();
    let bytes = office::pack(&slides.parts);
    let directory = Slides(Directory(slides.parts));
    let budget = package::Budget {
        part: 512 << 20,
        total: 512 << 20,
        ..Default::default()
    };
    let parts = package::Package::open(&directory, budget, &stop).unwrap();
    let input = Input::new(&bytes, &Limits::default(), &stop)
        .unwrap()
        .with_parts(&parts);
    let result = convert(input, Kind::Pptx).unwrap();
    assert!(result.pdfs[0].starts_with(b"%PDF-"));
    assert!(result.missing.contains(&Missing::NotCompared));
}
