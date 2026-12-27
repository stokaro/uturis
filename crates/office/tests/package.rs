use uturis_base::{LimitKind, Stop};
use uturis_office::package::*;

struct Example(&'static [(&'static str, Option<u64>)]);
impl Parts for Example {
    fn list(&self, _: Budget, _: &Stop) -> Result<Vec<Entry>> {
        if self.0.is_empty() {
            return Err(Failure::damaged("empty directory"));
        }
        Ok(self
            .0
            .iter()
            .enumerate()
            .map(|(i, &(name, size))| Entry {
                id: i + 10,
                name: name.into(),
                size,
            })
            .collect())
    }
    fn read(&self, id: usize, _: u64, _: &Stop) -> Result<Vec<u8>> {
        match self.0[id - 10].0 {
            "private" => Err(Failure::PasswordNeeded),
            "disk" => Err(Failure::Read(std::io::Error::other("disk"))),
            "unknown" => Err(Failure::not_supported("compression method")),
            "broken" => Err(Failure::damaged("checksum")),
            _ => Ok(b"text".to_vec()),
        }
    }
}
impl Writer for Example {
    fn build(&self, parts: &[(&str, &[u8])], _: Budget, _: &Stop) -> Result<Vec<u8>> {
        assert_eq!(parts[0].0, "a/b");
        Ok(parts[0].1.to_vec())
    }
}
#[test]
fn unused_parts_do_not_block_the_document() {
    let parts = Example(&[
        ("a\\b", Some(4)),
        ("video", Some(70 << 20)),
        ("A/b", None),
        ("bad:name", None),
        ("a//b", None),
        ("/a", None),
        ("../bad", None),
        ("thumb", None),
        ("thumb", None),
    ]);
    let package = Package::open(&parts, Budget::default(), &Stop::new()).unwrap();
    assert_eq!(package.names(), ["a/b", "video", "A/b"]);
    assert_eq!(package.skipped().invalid, 4);
    assert_eq!(package.skipped().duplicate, 1);
    let stop = Stop::new();
    assert_eq!(package.read("a/b", 4, &stop).unwrap(), b"text");
    assert_eq!(package.read("A/b", 4, &stop).unwrap(), b"text");
    assert!(matches!(
        package.read("thumb", 4, &stop),
        Err(Failure::DuplicatePart)
    ));
    assert!(matches!(
        package.read("other", 4, &stop),
        Err(Failure::MissingPart)
    ));
    assert!(matches!(
        package.read("video", u64::MAX, &stop),
        Err(Failure::Limit {
            kind: LimitKind::WorkBytes,
            most: 67108864,
            needed: Some(73400320)
        })
    ));
    stop.stop();
    assert!(matches!(
        package.read("a/b", 4, &stop),
        Err(Failure::Stopped)
    ));
    assert!(package.read("a/b", 4, &Stop::new()).is_ok());
}
#[test]
fn errors_keep_their_reason() {
    let stop = Stop::new();
    assert!(Package::open(&Example(&[]), Budget::default(), &stop).is_err());
    let parts = Example(&[
        ("disk", None),
        ("unknown", None),
        ("private", None),
        ("short", Some(6)),
        ("long", Some(2)),
    ]);
    let p = Package::open(&parts, Budget::default(), &stop).unwrap();
    assert!(matches!(p.read("disk", 6, &stop), Err(Failure::Read(_))));
    assert!(matches!(
        p.read("unknown", 6, &stop),
        Err(Failure::NotSupported { .. })
    ));
    assert!(matches!(
        p.read("private", 6, &stop),
        Err(Failure::PasswordNeeded)
    ));
    assert!(matches!(
        p.read("short", 6, &stop),
        Err(Failure::Damaged { .. })
    ));
    assert!(matches!(
        p.read("long", 6, &stop),
        Err(Failure::Limit {
            most: 2,
            needed: Some(4),
            ..
        })
    ));
}
#[test]
fn charge_distinct_parts_and_failed_reads() {
    let stop = Stop::new();
    let parts = Example(&[("one", None), ("broken", None), ("two", Some(4))]);
    let p = Package::open(
        &parts,
        Budget {
            total: 10,
            ..Default::default()
        },
        &stop,
    )
    .unwrap();
    for _ in 0..2 {
        assert_eq!(p.read("one", 7, &stop).unwrap(), b"text");
    }
    assert_eq!(p.size("one"), Some(4));
    assert!(matches!(
        p.read("broken", 3, &stop),
        Err(Failure::Damaged { .. })
    ));
    assert!(matches!(
        p.read("two", 4, &stop),
        Err(Failure::Limit {
            most: 3,
            needed: Some(4),
            ..
        })
    ));
}
#[test]
fn writes_only_bounded_new_copies() {
    let writer = Example(&[]);
    let stop = Stop::new();
    let b = Budget {
        entries: 2,
        part: 4,
        total: 5,
    };
    assert_eq!(
        build(&writer, &[("a\\b", b"1234")], b, &stop).unwrap(),
        b"1234"
    );
    assert!(matches!(
        build(&writer, &[("a", b"1234"), ("b", b"56")], b, &stop),
        Err(Failure::Limit {
            most: 5,
            needed: Some(6),
            ..
        })
    ));
    assert!(matches!(
        build(&writer, &[("a/b", b""), ("a\\b", b"")], b, &stop),
        Err(Failure::DuplicatePart)
    ));
}
