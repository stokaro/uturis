use std::num::NonZeroUsize;
use uturis_base::{Limits, Stop};
use uturis_office::{
    Error, Input, Kind, MailLayout, Missing, Recognized, convert, convert_mail, convert_owned,
    package, recognize,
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
        // A caller can keep using convert as a callback for any borrowed input.
        let run: fn(Input<'_>, Kind) -> uturis_office::Result<uturis_office::Converted> = convert;
        let out = run(input, kind).unwrap();
        assert!(out.pdfs[0].starts_with(b"%PDF-"));
        assert!(!out.text.is_empty());

        let parts = package::Package::open(&directory, package::Budget::default(), &stop).unwrap();
        let owned = Input::from_vec(bytes, &Limits::default(), &stop)
            .unwrap()
            .with_parts(&parts);
        assert_eq!(
            recognize(owned.as_borrowed()).unwrap(),
            Some(Recognized::Type(mime))
        );
        let other = convert_owned(owned, kind).unwrap();
        assert_eq!(other.text, out.text, "{kind:?}");
        assert_eq!(other.shown, out.shown, "{kind:?}");
        assert_eq!(other.source, out.source, "{kind:?}");
        assert_eq!(other.missing, out.missing, "{kind:?}");
        assert!(other.pdfs == out.pdfs, "{kind:?}");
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
    assert!(matches!(
        Input::from_vec(data.to_vec(), &limits, &stop),
        Err(Error::Limit(_))
    ));
    let owned = Input::from_vec(data.to_vec(), &Limits::default(), &stop).unwrap();
    let input = Input::new(data, &Limits::default(), &stop).unwrap();
    assert!(convert(input, Kind::Docx).is_err());
    assert!(convert_mail(input, MailLayout::default(), &jiff::tz::TimeZone::UTC).is_err());
    stop.stop();
    assert!(matches!(
        convert_owned(owned, Kind::Pptx),
        Err(Error::Limit(uturis_base::Error::Stopped))
    ));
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
    let owned = Input::from_vec(data.to_vec(), &Limits::default(), &stop).unwrap();
    let preview = convert_owned(owned.first_pages(NonZeroUsize::MIN), Kind::Rtf).unwrap();
    assert_eq!(preview.missing, out.missing);
    assert_eq!(preview.text, out.text);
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
    struct Damaged<'a>(&'a Directory, fn() -> package::Failure, &'a str);
    impl package::Parts for Damaged<'_> {
        fn list(
            &self,
            budget: package::Budget,
            stop: &Stop,
        ) -> package::Result<Vec<package::Entry>> {
            self.0.list(budget, stop)
        }
        fn read(&self, id: usize, most: u64, stop: &Stop) -> package::Result<Vec<u8>> {
            if self.0.0[id].0 == self.2 {
                return Err((self.1)());
            }
            self.0.read(id, most, stop)
        }
    }
    let directory = Directory(office::docx().parts);
    let bytes = office::pack(&directory.0);
    let stop = Stop::new();
    let check = |name, fail| {
        let adapter = Damaged(&directory, fail, name);
        let parts = package::Package::open(&adapter, package::Budget::default(), &stop).unwrap();
        let input = Input::new(&bytes, &Limits::default(), &stop)
            .unwrap()
            .with_parts(&parts);
        convert(input, Kind::Docx)
    };
    let header = check("word/header1.xml", || package::Failure::damaged("part")).unwrap();
    assert!(header.pdfs[0].starts_with(b"%PDF-"));
    assert!(header.text.contains("Headingword"));
    assert!(header.missing.contains(&Missing::DamagedParts { count: 1 }));
    assert!(header.missing.contains(&Missing::NotCompared));
    let run = |fail| check("word/document.xml", fail);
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

fn with_extra_part(
    kind: Kind,
    mut files: Parts,
    name: &str,
    data: &[u8],
) -> uturis_office::Converted {
    files.push((name.into(), data.to_vec()));
    with_parts(kind, files)
}

fn with_parts(kind: Kind, files: Parts) -> uturis_office::Converted {
    let bytes = office::pack(&files);
    let directory = Directory(files);
    let stop = Stop::new();
    let parts = package::Package::open(&directory, package::Budget::default(), &stop).unwrap();
    let input = Input::new(&bytes, &Limits::default(), &stop)
        .unwrap()
        .with_parts(&parts);
    let output = convert(input, kind).unwrap();
    assert!(output.pdfs[0].starts_with(b"%PDF-"));
    assert!(!output.text.is_empty());
    output
}

#[test]
fn the_comparison_reads_the_actual_spelling_of_each_text_part() {
    for (kind, example, name) in [
        (Kind::Docx, office::docx(), "WoRd/EndNotes2.XmL"),
        (
            Kind::Pptx,
            office::pptx(),
            "PPT/NotesSlides/notesslide8.XML",
        ),
    ] {
        let out = with_extra_part(kind, example.parts, name, b"<t>Missingwords</t>");
        assert!(
            out.source.as_deref().unwrap().contains("Missingwords"),
            "{name}"
        );
        assert!(!out.missing.contains(&Missing::NotCompared));
    }
}

#[test]
fn the_comparison_reports_rejected_text_parts_but_ignores_unrelated_pictures() {
    for (name, omitted) in [
        ("/WoRd/Endnotes2.XML", true),
        (r"\Word\Endnotes5.xml", true),
        ("word//endnotes5.xml", true),
        ("WoRD/./EndNotes5.Xml", true),
        ("/word/HEADER2.xml", true),
        ("WORD/COMMENTS.xml", true),
        ("/word/media/picture.png", false),
    ] {
        let out = with_extra_part(Kind::Docx, office::docx().parts, name, b"<t>Omitted</t>");
        assert_eq!(
            out.missing.contains(&Missing::NotCompared),
            omitted,
            "{name}"
        );
        assert!(!out.source.unwrap().contains("Omitted"));
    }
}

#[test]
fn the_comparison_never_picks_a_case_variant_of_a_duplicate() {
    let stop = Stop::new();
    let files = office::docx().parts;
    let bytes = office::pack(&files);
    for position in 0..=2 {
        // Only the adapter's directory can list exact duplicates.
        let mut directory = Directory(files.clone());
        let mut names = vec!["word/endnotes5.xml"; 2];
        names.insert(position, "WORD/ENDNOTES5.xml");
        for name in names {
            directory
                .0
                .push((name.into(), b"<t>Unrendered</t>".to_vec()));
        }
        let parts = package::Package::open(&directory, package::Budget::default(), &stop).unwrap();
        let input = Input::new(&bytes, &Limits::default(), &stop)
            .unwrap()
            .with_parts(&parts);
        let result = convert(input, Kind::Docx).unwrap();
        assert!(result.missing.contains(&Missing::NotCompared));
        assert!(!result.source.unwrap().contains("Unrendered"));
    }
}

fn change_part(files: &mut Parts, name: &str, from: &str, to: &str) {
    let (_, bytes) = files.iter_mut().find(|(path, _)| path == name).unwrap();
    let xml = std::str::from_utf8(bytes).unwrap();
    assert!(xml.contains(from), "{name}: {from}");
    *bytes = xml.replacen(from, to, 1).into_bytes();
}

fn check_picture_loss(kind: Kind, parts: Parts, count: u64) {
    let output = with_parts(kind, parts);
    let reports = output.missing.iter().filter_map(|line| match line {
        Missing::Pictures(names) => Some(names.count),
        _ => None,
    });
    assert_eq!(reports.sum::<u64>(), count, "{:?}", output.missing);
    assert!(!format!("{:?}", output.missing).contains("images.invalid"));
}

fn image_reference(parts: &mut Parts, from: &str, to: &str) {
    change_part(parts, "ppt/slides/slide1.xml", from, to);
}

#[test]
fn report_linked_pictures_in_slides() {
    let mut parts = office::pptx().parts;
    check_picture_loss(Kind::Pptx, parts.clone(), 0);
    image_reference(&mut parts, r#"r:embed="rId3""#, r#"r:link="rId3""#);
    change_part(
        &mut parts,
        "ppt/slides/_rels/slide1.xml.rels",
        r#"Target="../media/image1.png""#,
        r#"Target="https://images.invalid/photo.png" TargetMode="External""#,
    );
    check_picture_loss(Kind::Pptx, parts, 1);
}

#[test]
fn report_damaged_pictures_in_slides() {
    let mut parts = office::pptx().parts;
    let (_, bytes) = parts
        .iter_mut()
        .find(|(path, _)| path == "ppt/media/image1.png")
        .unwrap();
    bytes.truncate(bytes.len() / 2);
    check_picture_loss(Kind::Pptx, parts.clone(), 1);
    image_reference(
        &mut parts,
        "</p:spPr></p:pic>",
        r#"<a:effectLst><a:outerShdw blurRad="12700" dist="25400" dir="2700000"><a:srgbClr val="000000"/></a:outerShdw></a:effectLst></p:spPr></p:pic>"#,
    );
    check_picture_loss(Kind::Pptx, parts, 1);
}

fn illustrated_letter(image: &str) -> Parts {
    let xml = format!(
        r#"<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
      xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"
      xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0"
      xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0"
      xmlns:xlink="http://www.w3.org/1999/xlink" office:version="1.3">
      <office:body><office:text><text:p>Headingword</text:p>
      <text:p><draw:frame draw:name="Postcard" text:anchor-type="as-char" svg:width="3cm" svg:height="2cm">
      {image}</draw:frame></text:p></office:text></office:body></office:document-content>"#
    );
    vec![
        (
            "mimetype".into(),
            b"application/vnd.oasis.opendocument.text".to_vec(),
        ),
        ("content.xml".into(), xml.into_bytes()),
        ("Pictures/photo.png".into(), office::picture()),
    ]
}

#[test]
fn report_linked_pictures_outside_the_letter_package() {
    for link in ["../photo.png", "./../photo.png", "Pictures/../../photo.png"] {
        let outside = illustrated_letter(&format!(r#"<draw:image xlink:href="{link}"/>"#));
        check_picture_loss(Kind::Odt, outside, 1);
    }
}

#[test]
fn report_linked_pictures_skips_unused_letter_styles() {
    let mut files = illustrated_letter(r#"<draw:image xlink:href="Pictures/photo.png"/>"#);
    files.push((
        "styles.xml".into(),
        br#"<office:document-styles xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
           xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0"
           xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0"
           xmlns:xlink="http://www.w3.org/1999/xlink">
           <office:master-styles><style:master-page style:name="Unused">
           <style:header><draw:frame><draw:image xlink:href="https://images.invalid/photo.png"/>
           </draw:frame></style:header></style:master-page></office:master-styles>
           </office:document-styles>"#
            .to_vec(),
    ));
    check_picture_loss(Kind::Odt, files, 0);
}

#[test]
fn report_linked_pictures_in_letters() {
    let local =
        illustrated_letter(r#"<draw:image xlink:href="Pictures/photo.png" xlink:type="simple"/>"#);
    check_picture_loss(Kind::Odt, local, 0);
    let linked = illustrated_letter(
        r#"<draw:image xlink:href="https://images.invalid/photo.png" xlink:type="simple"/>"#,
    );
    check_picture_loss(Kind::Odt, linked, 1);
}

#[test]
fn report_linked_pictures_only_in_active_letter_frames() {
    let both = illustrated_letter(
        r#"<draw:image xlink:href="Pictures/photo.png"/><draw:image xlink:href="https://images.invalid/fallback.png"/>"#,
    );
    check_picture_loss(Kind::Odt, both, 0);
    let unused = illustrated_letter(
        r#"<unused:image xmlns:unused="urn:other" xlink:href="https://images.invalid/other"/><draw:image xmlns:unused="urn:other" unused:href="https://images.invalid/other"/>"#,
    );
    check_picture_loss(Kind::Odt, unused, 0);
    let alias = illustrated_letter(
        r#"<d:image xmlns:d="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:l="http://www.w3.org/1999/xlink" l:href="file:///absent.png" l:type="simple"/>"#,
    );
    check_picture_loss(Kind::Odt, alias, 1);
}

#[test]
fn report_damaged_pictures_only_on_visible_slides() {
    let mut parts = office::pptx().parts;
    image_reference(
        &mut parts,
        r#"r:embed="rId3""#,
        r#"r:embed="rId3" r:link="outside""#,
    );
    change_part(
        &mut parts,
        "ppt/slides/_rels/slide1.xml.rels",
        "</Relationships>",
        r#"<Relationship Id="outside" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="https://images.invalid/original" TargetMode="External"/></Relationships>"#,
    );
    check_picture_loss(Kind::Pptx, parts.clone(), 0);
    let (_, bytes) = parts
        .iter_mut()
        .find(|(path, _)| path == "ppt/media/image1.png")
        .unwrap();
    bytes.truncate(bytes.len() / 2);
    image_reference(&mut parts, "<p:sld ", r#"<p:sld show="0" "#);
    check_picture_loss(Kind::Pptx, parts, 0);
}

#[test]
fn report_objects_without_their_own_picture() {
    let diagram = r#"<a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/diagram"><dgm:relIds xmlns:dgm="http://schemas.openxmlformats.org/drawingml/2006/diagram" r:dm="rId90"/></a:graphicData></a:graphic>"#;
    let book = r#"<o:OLEObject xmlns:o="urn:schemas-microsoft-com:office:office" Type="Embed" r:id="rId91"/>"#;
    let picture =
        r#"<v:shape xmlns:v="urn:schemas-microsoft-com:vml"><v:imagedata r:id="rId5"/></v:shape>"#;
    let slide_picture = r#"<p:pic><p:blipFill><a:blip r:embed="rId3"/></p:blipFill></p:pic>"#;
    let slide_book = r#"<p:oleObj r:id="rId91"><p:embed/>"#;
    let fallback = |drawing: &str, image: &str| {
        format!(
            r#"<mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><mc:Choice Requires="a">{drawing}</mc:Choice><mc:Fallback>{image}</mc:Fallback></mc:AlternateContent>"#
        )
    };
    let other = book.replace("rId91", "rId92");
    let pair = format!("<w:object>{picture}{book}</w:object><w:object>{other}</w:object>");
    let other_slide = slide_book.replace("rId91", "rId92");
    let slides = format!("{slide_book}{slide_picture}</p:oleObj>{other_slide}</p:oleObj>");
    for (kind, section, count) in [
        (Kind::Docx, fallback(&pair, ""), 1),
        (
            Kind::Docx,
            fallback(
                &pair,
                &format!("<w:object>{picture}{other}</w:object><w:object>{book}</w:object>"),
            ),
            0,
        ),
        (Kind::Docx, fallback(&pair, &pair), 1),
        (Kind::Pptx, fallback(&slides, ""), 1),
        (Kind::Pptx, fallback(&slides, &slides), 1),
        (
            Kind::Docx,
            format!("<w:object>{}{book}</w:object>", fallback(picture, picture)),
            0,
        ),
        (
            Kind::Pptx,
            format!(
                "{slide_book}{}</p:oleObj>",
                fallback(slide_picture, slide_picture)
            ),
            0,
        ),
        (
            Kind::Docx,
            r#"<w:object><w:objectEmbed r:id="doc"/></w:object>"#.to_owned(),
            1,
        ),
        (
            Kind::Docx,
            format!("<w:object>{book}</w:object><w:object>{book}</w:object>"),
            2,
        ),
        (
            Kind::Docx,
            fallback(
                &format!("<w:object>{book}</w:object>"),
                &format!("<w:object>{picture}{book}</w:object>"),
            ),
            0,
        ),
        (
            Kind::Docx,
            fallback(
                &format!("<w:object>{book}</w:object>"),
                &format!("<w:object>{book}</w:object>"),
            ),
            1,
        ),
        (
            Kind::Docx,
            format!("<w:object>{picture}{book}</w:object>"),
            0,
        ),
        (
            Kind::Docx,
            format!(
                "<w:object>{}{book}</w:object>",
                picture.replace("rId5", "rId1")
            ),
            1,
        ),
        (
            Kind::Docx,
            format!("<w:object>{}</w:object>", book.replace("Embed", "Link")),
            0,
        ),
        (
            Kind::Docx,
            format!("<w:del><w:object>{book}</w:object></w:del>"),
            0,
        ),
        (
            Kind::Docx,
            format!("<w:drawing><wp:inline>{diagram}</wp:inline></w:drawing>"),
            1,
        ),
        (
            Kind::Docx,
            fallback(
                &format!("<w:drawing><wp:inline>{diagram}</wp:inline></w:drawing>"),
                picture,
            ),
            0,
        ),
        (
            Kind::Pptx,
            fallback(
                &format!("{slide_book}</p:oleObj>"),
                &format!("{slide_book}{slide_picture}</p:oleObj>"),
            ),
            0,
        ),
        (
            Kind::Pptx,
            fallback(
                &format!("{slide_book}</p:oleObj>"),
                &format!("{slide_book}</p:oleObj>"),
            ),
            1,
        ),
        (
            Kind::Pptx,
            format!("{slide_book}</p:oleObj>{slide_picture}"),
            1,
        ),
        (
            Kind::Pptx,
            fallback(
                &format!("<p:graphicFrame>{diagram}</p:graphicFrame>"),
                &slide_picture.replace("rId3", "absent"),
            ),
            1,
        ),
        (
            Kind::Pptx,
            fallback(
                &format!("<p:graphicFrame>{diagram}</p:graphicFrame>"),
                slide_picture,
            ) + &format!("<p:graphicFrame>{diagram}</p:graphicFrame>"),
            1,
        ),
        (
            Kind::Pptx,
            format!("{slide_book}{slide_picture}</p:oleObj>"),
            0,
        ),
        (
            Kind::Pptx,
            format!("{slide_book}<p:pic><a:blip r:link=\"rId3\"/></p:pic></p:oleObj>"),
            1,
        ),
        (
            Kind::Pptx,
            format!("<p:graphicFrame>{diagram}</p:graphicFrame>"),
            1,
        ),
        (
            Kind::Pptx,
            fallback(
                &format!("<p:graphicFrame>{diagram}</p:graphicFrame>"),
                slide_picture,
            ),
            0,
        ),
    ] {
        let (mut parts, name, anchor, xml) = if kind == Kind::Docx {
            (
                office::docx().parts,
                "word/document.xml",
                "<w:sectPr>",
                format!("<w:p><w:r>{section}</w:r></w:p>"),
            )
        } else {
            (
                office::pptx().parts,
                "ppt/slides/slide1.xml",
                "</p:spTree>",
                section.clone(),
            )
        };
        change_part(&mut parts, name, anchor, &format!("{xml}{anchor}"));
        let out = with_parts(kind, parts);
        let objects = out
            .missing
            .iter()
            .filter_map(|item| match item {
                Missing::Objects { count } => Some(*count),
                _ => None,
            })
            .sum::<u64>();
        assert_eq!(objects, count, "{section}: {:?}", out.missing);
    }
}

#[test]
fn the_comparison_checks_only_requested_headers_and_footers_for_absence() {
    for (absent, count) in [
        ("word/header1.xml", 1),
        ("word/footer1.xml", 1),
        ("both", 2),
        ("unused", 0),
        ("no links", 2),
    ] {
        let mut files = office::docx().parts;
        if absent == "unused" {
            change_part(
                &mut files,
                "word/document.xml",
                r#"<w:footerReference w:type="default" r:id="rId2"/>"#,
                "",
            );
        }
        files.retain(|(name, _)| match absent {
            "both" => !matches!(name.as_str(), "word/header1.xml" | "word/footer1.xml"),
            "unused" => name != "word/footer1.xml",
            "no links" => name != "word/_rels/document.xml.rels",
            _ => name != absent,
        });
        let result = with_parts(Kind::Docx, files);
        assert!(result.text.contains("Headingword"));
        let damaged = result.missing.iter().find_map(|missing| match missing {
            Missing::DamagedParts { count } => Some(*count),
            _ => None,
        });
        assert_eq!(damaged.unwrap_or_default(), count, "{absent}");
    }
}

#[test]
fn a_damaged_character_reference_is_still_damage_in_a_footer() {
    let mut files = office::docx().parts;
    change_part(&mut files, "word/footer1.xml", "Footerword", "R&bad;D");
    let result = with_parts(Kind::Docx, files);
    assert!(result.missing.contains(&Missing::DamagedParts { count: 1 }));
}

#[test]
fn an_uncertain_footer_cannot_hide_a_missing_header() {
    for link in [
        r#"TargetMode="External" Target="footer1.xml""#,
        r#"Target="header1.xml""#,
    ] {
        let mut files = office::docx().parts;
        files.retain(|(name, _)| name != "word/header1.xml");
        change_part(
            &mut files,
            "word/_rels/document.xml.rels",
            r#"Target="footer1.xml""#,
            link,
        );
        let result = with_parts(Kind::Docx, files);
        assert!(result.missing.contains(&Missing::NotCompared), "{link}");
        assert!(
            result.missing.contains(&Missing::DamagedParts { count: 1 }),
            "{link}"
        );
    }
}

#[test]
fn the_comparison_never_follows_an_external_or_ambiguous_relationship() {
    for (target, uncertain) in [
        (r#"Target="/word/footer1.xml""#, false),
        (r#"Target="../word/./footer1.xml""#, false),
        (r#"Target="footer&#49;.xml""#, false),
        (r#"TargetMode="External" Target="footer1.xml""#, true),
        (r#"Target="https://example.test/word/footer1.xml""#, true),
        (r#"Target="../../word/footer1.xml""#, true),
        (r#"Target="header1.xml""#, true),
    ] {
        let mut files = office::docx().parts;
        change_part(
            &mut files,
            "word/_rels/document.xml.rels",
            r#"Target="footer1.xml""#,
            target,
        );
        let result = with_parts(Kind::Docx, files);
        assert_eq!(
            result.missing.contains(&Missing::NotCompared),
            uncertain,
            "{target}"
        );
        assert!(
            !result
                .missing
                .iter()
                .any(|m| matches!(m, Missing::DamagedParts { .. })),
            "{target}"
        );
    }
}

#[test]
fn the_comparison_checks_attributes_in_word_headers_and_footers() {
    for (name, tag, change) in [
        ("word/footer1.xml", "<w:ftr ", "<w:ftr broken "),
        ("word/header1.xml", "<w:hdr ", "<w:hdr a='one' a='two' "),
        ("word/footer1.xml", "<w:p>", "<w:p><w:r bad/>"),
        ("word/header1.xml", "<w:hdr ", "<w:hdr a='one&bad;' "),
    ] {
        let mut files = office::docx().parts;
        change_part(&mut files, name, tag, change);
        let result = with_parts(Kind::Docx, files);
        assert!(
            result.missing.contains(&Missing::DamagedParts { count: 1 }),
            "{change}"
        );
    }
}

#[test]
fn both_byte_orders_of_utf16_contribute_their_words() {
    for little in [true, false] {
        let content =
            "\u{feff}<?xml version='1.0' encoding='UTF-16'?><endnotes><t>Grüße 文 𐐀</t></endnotes>";
        let bytes: Vec<_> = content
            .encode_utf16()
            .flat_map(|unit| {
                if little {
                    unit.to_le_bytes()
                } else {
                    unit.to_be_bytes()
                }
            })
            .collect();
        let result = with_extra_part(
            Kind::Docx,
            office::docx().parts,
            "word/endnotes.xml",
            &bytes,
        );
        assert!(!result.missing.contains(&Missing::NotCompared));
        assert!(result.source.unwrap().contains("Grüße 文 𐐀"));
    }
}

#[test]
fn a_broken_or_contradictory_encoding_is_not_a_complete_comparison() {
    let wrong = "\u{feff}<?xml version='1.0' encoding='UTF-8'?><styles/>";
    for bytes in [
        vec![0xff, 0xfe, 0],
        vec![0xfe, 0xff, 0xd8, 0x00],
        wrong.encode_utf16().flat_map(u16::to_le_bytes).collect(),
        b"<?xml version='1.0' encoding='UTF-16'?><styles/>".to_vec(),
    ] {
        let out = with_extra_part(Kind::Docx, office::docx().parts, "word/styles.xml", &bytes);
        assert!(out.missing.contains(&Missing::NotCompared));
    }
}

#[test]
fn a_utf16_style_sheet_is_checked_without_adding_its_words() {
    let utf16: Vec<_> = "\u{feff}<styles/>"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let out = with_extra_part(Kind::Docx, office::docx().parts, "word/styles.xml", &utf16);
    assert!(
        !out.missing
            .iter()
            .any(|loss| matches!(loss, Missing::DamagedParts { .. }))
    );
    assert!(!out.missing.contains(&Missing::NotCompared));
}

#[test]
fn the_comparison_reports_a_broken_word_style_sheet_without_adding_its_words() {
    for (xml, count) in [
        ("<styles><t>Styleword</t></styles>", 0),
        ("\u{feff}<?xml version=\"1.0\"?><styles/>", 0),
        ("<styles><t>Styleword</t>", 1),
        ("<w:styles xmlns:w='urn:word'/>", 0),
        ("<styles/><styles/>", 1),
        ("<wrong/>", 1),
        ("", 1),
        ("not XML", 1),
    ] {
        let out = with_extra_part(
            Kind::Docx,
            office::docx().parts,
            "word/styles.xml",
            xml.as_bytes(),
        );
        assert!(!out.source.unwrap().contains("Styleword"));
        let damaged = out
            .missing
            .iter()
            .filter(|loss| matches!(loss, Missing::DamagedParts { count: 1 }))
            .count();
        assert_eq!(damaged, count, "{xml}");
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
