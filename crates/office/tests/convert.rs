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
