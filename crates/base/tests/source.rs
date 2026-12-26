//! A source, and the errors that it keeps apart.

use std::fmt;
use std::io::{self, BufRead, BufReader, Cursor, Read, Seek, SeekFrom};
use std::time::Duration;

use uturis_base::{Error, Result, Source, Stop};

/// An error of the program that owns the source.
#[derive(Debug, PartialEq)]
struct ArchiveChanged(u32);

impl fmt::Display for ArchiveChanged {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "the archive changed")
    }
}

impl std::error::Error for ArchiveChanged {}

/// Counts what is read, and fails from one place on.
struct Input {
    bytes: Cursor<Vec<u8>>,
    good: u64,
    reads: Vec<u64>,
    failures: u32,
}

impl Input {
    fn new(length: usize) -> Self {
        Self {
            bytes: Cursor::new((0..length).map(|place| (place % 251) as u8).collect()),
            good: u64::MAX,
            reads: Vec::new(),
            failures: 0,
        }
    }
}

impl Read for Input {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        let place = self.bytes.position();
        self.reads.push(place);
        if place >= self.good {
            self.failures += 1;
            return Err(io::Error::other(ArchiveChanged(self.failures)));
        }
        self.bytes.read(bytes)
    }
}

impl Seek for Input {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.bytes.seek(to)
    }
}

/// A decoder of another library: it makes its own error out of each one, or goes on.
fn sum(mut input: impl Read, count: usize, is_content: bool) -> Result<u64> {
    let mut sum = 0;
    let mut byte = [0];
    for _ in 0..count {
        match input.read_exact(&mut byte) {
            Ok(()) => sum += u64::from(byte[0]),
            Err(_) if is_content => {}
            Err(_) => return Err(Error::damaged("a number is wrong")),
        }
    }
    Ok(sum)
}

#[test]
fn a_failed_read_comes_back_unchanged() {
    for is_content in [false, true] {
        let mut input = Input::new(300_000);
        input.good = 131_072;
        let stop = Stop::new();
        let mut source = Source::new(&mut input, &stop);
        let result = sum(&mut source, 200_000, is_content);
        assert_eq!(result.is_ok(), is_content);
        let Err(Error::Read(error)) = source.settle(result) else {
            panic!("the error is lost");
        };
        drop(source);
        let own = error.into_inner().unwrap().downcast::<ArchiveChanged>();
        assert_eq!(*own.unwrap(), ArchiveChanged(1));
        assert_eq!(input.failures, 1, "it was read after the error");
    }
}

#[test]
fn a_failed_seek_is_an_error_of_the_source_too() {
    struct NoSeek;
    impl Read for NoSeek {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Ok(0)
        }
    }
    impl Seek for NoSeek {
        fn seek(&mut self, _: SeekFrom) -> io::Result<u64> {
            Err(io::Error::other(ArchiveChanged(5)))
        }
    }
    let stop = Stop::new();
    let mut source = Source::new(NoSeek, &stop);
    let end = source.seek(SeekFrom::End(0));
    assert!(matches!(source.settle_io(end), Err(Error::Read(_))));
    let mut source = Source::new(NoSeek, &stop);
    assert!(matches!(source.head(4), Err(Error::Read(_))));
}

#[test]
fn a_missing_end_and_damage_are_told_apart() {
    let stop = Stop::new();
    let mut source = Source::new(Input::new(1000), &stop);
    let result = sum(&mut source, 1001, false);
    assert!(matches!(source.settle(result), Err(Error::EndMissing)));

    // The next result does not know of it.
    let damaged = || Err::<(), _>(Error::damaged("a number is wrong"));
    assert!(matches!(
        source.settle(damaged()),
        Err(Error::Damaged { .. })
    ));
    let result = sum(source.restart(), 1000, false);
    assert!(source.settle(result).is_ok());
    // The same without a decoder.
    source.seek(SeekFrom::Start(998)).unwrap();
    let read = source.read_exact(&mut [0; 3]);
    assert!(matches!(source.settle_io(read), Err(Error::EndMissing)));
    let seek = source.seek(SeekFrom::Current(-2000));
    assert!(matches!(source.settle_io(seek), Err(Error::Damaged { .. })));
}

/// Many decoders read the whole file, or look for its end, before they find a wrong checksum.
#[test]
fn a_decoder_that_only_finds_the_end_can_still_report_damage() {
    let ways: [fn(&mut Source<'_>); 5] = [
        |source| {
            source.read_to_end(&mut Vec::new()).unwrap();
        },
        |source| while source.read(&mut [0; 700]).unwrap() > 0 {},
        |source| {
            BufReader::new(source).read_to_end(&mut Vec::new()).unwrap();
        },
        |source| {
            source.read_exact(&mut [0; 1000]).unwrap();
            assert!(source.fill_buf().unwrap().is_empty());
        },
        |source| {
            source.seek(SeekFrom::Start(5000)).unwrap();
            assert_eq!(source.read(&mut [0; 8]).unwrap(), 0);
        },
    ];
    for (number, read) in ways.into_iter().enumerate() {
        let stop = Stop::new();
        let mut source = Source::new(Input::new(1000), &stop);
        read(&mut source);
        let result = source.settle(Err::<(), _>(Error::damaged("its checksum is wrong")));
        assert!(
            matches!(result, Err(Error::Damaged { .. })),
            "{number}: {result:?}"
        );
        read(source.restart());
        assert!(source.settle(Ok(())).is_ok(), "{number}");
    }

    // A decoder that says itself that the end is missing keeps its answer.
    let stop = Stop::new();
    let mut source = Source::new(Input::new(1000), &stop);
    let result = BufReader::new(&mut source).read_exact(&mut [0; 1001]);
    assert!(matches!(source.settle_io(result), Err(Error::EndMissing)));
}

#[test]
fn a_stop_ends_the_reads_and_wins_over_the_error_of_a_decoder() {
    for is_content in [false, true] {
        let stop = Stop::new();
        let mut input = Input::new(300_000);
        let mut source = Source::new(&mut input, &stop);
        assert!(sum(&mut source, 10_000, false).is_ok());
        stop.stop();
        let result = sum(&mut source, 290_000, is_content);
        assert!(matches!(source.settle(result), Err(Error::Stopped)));
        drop(source);
        assert_eq!(input.reads, [0]);
    }
    let stop = Stop::new().with_time_limit(Duration::ZERO);
    let mut source = Source::new(Input::new(10), &stop);
    assert!(matches!(source.head(4), Err(Error::OutOfTime)));
}

#[test]
fn a_step_back_reads_nothing_again() {
    let stop = Stop::new();
    let mut input = Input::new(400_000);
    let mut source = Source::new(&mut input, &stop);
    let mut two = [0; 2];
    for _ in 0..100_000 {
        source.read_exact(&mut two).unwrap();
        source.seek_relative(-1).unwrap();
    }
    assert_eq!(source.stream_position().unwrap(), 100_000);
    assert_eq!(source.restart().head(3).unwrap(), [0, 1, 2]);
    drop(source);
    assert_eq!(input.reads, [0]);
}

#[test]
fn it_gives_the_same_bytes_as_the_input_at_any_place() {
    let stop = Stop::new();
    let bytes = Input::new(300_000).bytes.into_inner();
    let mut plain = Cursor::new(bytes.as_slice());
    let mut source = Source::new(Cursor::new(bytes.as_slice()), &stop);
    let mut random = 1_u32;
    let mut next = |below: u32| {
        random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (random >> 8) % below
    };
    for _ in 0..3000 {
        let to = match next(4) {
            0 => SeekFrom::Start(next(310_000).into()),
            1 => SeekFrom::End(-i64::from(next(300_000))),
            _ => SeekFrom::Current(i64::from(next(9000)) - 4000),
        };
        let place = plain.seek(to);
        assert_eq!(source.seek(to).ok(), place.ok());
        let count = next(9000) as usize;
        let (mut wanted, mut found) = (Vec::new(), Vec::new());
        plain
            .by_ref()
            .take(count as u64)
            .read_to_end(&mut wanted)
            .unwrap();
        source
            .by_ref()
            .take(count as u64)
            .read_to_end(&mut found)
            .unwrap();
        assert!(found == wanted, "{to:?} {count}");
    }
    assert_eq!(source.head(7).unwrap(), bytes[..7]);
    assert_eq!(source.head(400_000).unwrap(), bytes);
}

#[test]
fn an_interrupted_read_is_tried_again() {
    struct Interrupted(Input, bool);
    impl Read for Interrupted {
        fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
            self.1 = !self.1;
            if self.1 {
                return Err(io::ErrorKind::Interrupted.into());
            }
            // A source can also give less than it was asked for.
            let count = bytes.len().min(7);
            self.0.read(&mut bytes[..count])
        }
    }
    impl Seek for Interrupted {
        fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
            self.0.seek(to)
        }
    }
    let stop = Stop::new();
    let mut source = Source::new(Interrupted(Input::new(1000), false), &stop);
    assert_eq!(source.head(1000).unwrap().len(), 1000);
}
