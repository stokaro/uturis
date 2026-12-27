use uturis_base::Stop;
use uturis_office::package::*;

struct Example(&'static [&'static str]);
impl Parts for Example {
    fn list(&self, _: Budget, _: &Stop) -> Result<Vec<Entry>> {
        if self.0.is_empty() {
            return Err(Failure::Damaged);
        }
        Ok(self
            .0
            .iter()
            .map(|name| Entry {
                name: name.to_string(),
                size: None,
            })
            .collect())
    }
    fn read(&self, i: usize, _: u64, _: &Stop) -> Result<Vec<u8>> {
        if i == 1 {
            return Err(Failure::Password);
        }
        Ok(b"text".to_vec())
    }
}
impl Writer for Example {
    fn build(&self, parts: &[(&str, &[u8])], _: Budget, _: &Stop) -> Result<Vec<u8>> {
        Ok(parts[0].1.to_vec())
    }
}
#[test]
fn parts_by_name() {
    let stop = Stop::new();
    let parts = Example(&["word\\file", "private"]);
    let package = Package::open(&parts, Budget::default(), &stop).unwrap();
    assert_eq!(package.names(), ["word/file", "private"]);
    assert_eq!(package.read("WORD/file", 4).unwrap(), b"text");
    assert_eq!(package.read("word/file", 3), Err(Failure::TooLarge));
    assert_eq!(package.read("private", 4), Err(Failure::Password));
    assert_eq!(package.read("other", 4), Err(Failure::Missing));
    stop.stop();
    assert_eq!(package.read("word/file", 4), Err(Failure::Stopped));
}
#[test]
fn bad_directories() {
    let stop = Stop::new();
    for names in [&[][..], &["../document"], &["A/b", "a\\B"], &["a", "a"]] {
        assert!(Package::open(&Example(names), Budget::default(), &stop).is_err());
    }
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
        build(&writer, &[("a", b"1234")], b, &stop).unwrap(),
        b"1234"
    );
    assert_eq!(
        build(&writer, &[("a", b"1234"), ("b", b"56")], b, &stop),
        Err(Failure::TooLarge)
    );
    assert!(matches!(
        build(&writer, &[("a", b""), ("A", b"")], b, &stop),
        Err(Failure::Duplicate(_))
    ));
}
#[test]
fn unknown_sizes_count_once() {
    let stop = Stop::new();
    let parts = Example(&["one", "private", "two"]);
    let package = Package::open(
        &parts,
        Budget {
            total: 7,
            ..Default::default()
        },
        &stop,
    )
    .unwrap();
    for _ in 0..2 {
        assert_eq!(package.read("one", 7).unwrap(), b"text");
    }
    assert_eq!(package.read("two", 7), Err(Failure::TooLarge));
}
