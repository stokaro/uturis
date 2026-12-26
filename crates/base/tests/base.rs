use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use uturis_base::{Error, Gap, Instead, LimitKind, Limits, NotShown, Stop, StopReason};

const HOUR: Duration = Duration::from_secs(3600);

#[test]
fn a_stop_reaches_all_clones_in_other_threads() {
    let stop = Stop::new();
    let clone = stop.clone();
    let worker = std::thread::spawn(move || {
        // Without this, a stop that does nothing would run without an end.
        let started = Instant::now();
        while !clone.is_stopped() && started.elapsed() < Duration::from_secs(20) {
            std::thread::yield_now();
        }
        clone.reason()
    });
    assert_eq!(stop.reason(), None);
    assert!(stop.check().is_ok());
    stop.stop();
    assert_eq!(worker.join().unwrap(), Some(StopReason::Caller));
    assert!(matches!(stop.check(), Err(Error::Stopped)));
}

#[test]
fn the_flag_of_the_program_and_that_of_the_stop_are_one() {
    let flag = Arc::new(AtomicBool::new(false));
    let stop = Stop::from_flag(Arc::clone(&flag));
    assert!(Arc::ptr_eq(&flag, &stop.flag()));
    assert!(!stop.is_stopped());
    flag.store(true, Ordering::Relaxed);
    assert_eq!(stop.reason(), Some(StopReason::Caller));

    let stop = Stop::new();
    stop.stop();
    assert!(stop.flag().load(Ordering::Relaxed));
}

#[test]
fn the_time_and_the_caller_are_told_apart() {
    let stop = Stop::new().with_time_limit(Duration::ZERO);
    assert_eq!(stop.reason(), Some(StopReason::Time));
    assert!(matches!(stop.check(), Err(Error::OutOfTime)));
    // The flag of the caller stays as it is.
    assert!(!stop.flag().load(Ordering::Relaxed));
    stop.stop();
    assert_eq!(stop.reason(), Some(StopReason::Caller));
}

#[test]
fn the_earliest_deadline_counts_and_belongs_to_one_clone() {
    let now = Instant::now();
    for (first, second) in [(now, now + HOUR), (now + HOUR, now)] {
        let stop = Stop::new().with_deadline(first).with_deadline(second);
        assert_eq!(stop.deadline(), Some(now));
        assert!(stop.is_stopped());
    }
    let document = Stop::new();
    let page = document.clone().with_deadline(now);
    assert!(page.is_stopped());
    assert!(!document.is_stopped());
    assert!(!document.clone().with_time_limit(HOUR).is_stopped());
    let endless = document.with_time_limit(Duration::MAX);
    assert_eq!(endless.deadline(), None);
}

#[test]
fn the_callback_can_outlive_the_stop_and_move_to_a_thread() {
    fn takes(check: impl Fn() -> bool + Send + Sync + 'static) -> impl Fn() -> bool {
        check
    }
    let stop = Stop::new();
    let check = takes(stop.callback());
    assert!(!check());
    stop.stop();
    drop(stop);
    assert!(check());
    assert!(takes(
        Stop::new().with_time_limit(Duration::ZERO).callback()
    )());
}

/// The time of one check is far below that of a row of a picture. The limit here is loose, so that
/// a slow machine passes.
#[test]
fn a_check_is_cheap() {
    let stop = Stop::new().with_time_limit(HOUR);
    let best = (0..5)
        .map(|_| {
            let started = Instant::now();
            for _ in 0..10_000 {
                assert!(!std::hint::black_box(&stop).is_stopped());
            }
            started.elapsed() / 10_000
        })
        .min()
        .unwrap();
    assert!(best < Duration::from_micros(5), "{best:?}");
}

#[test]
fn the_usual_limits_are_those_of_the_decision_record() {
    let limits = Limits::default();
    assert_eq!(limits.input_bytes, 67_108_864);
    assert_eq!(limits.pixels, 25_165_824);
    assert_eq!(limits.decoder_bytes, 100_663_296);
    assert_eq!(limits.longest_side, 16_384);
    assert_eq!(limits.frames, 10_000);
}

#[test]
fn a_program_can_begin_without_limits() {
    let limits = Limits::none();
    let numbers = [limits.input_bytes, limits.pixels, limits.decoder_bytes];
    assert_eq!(numbers, [u64::MAX; 3]);
    assert_eq!([limits.longest_side, limits.frames], [u32::MAX; 2]);
}

#[test]
fn errors_can_move_to_another_thread() {
    fn check<T: Send + Sync + 'static>() {}
    check::<Error>();
    check::<Stop>();
    check::<NotShown>();
}

#[test]
fn the_texts_of_the_errors_name_the_kind_and_the_numbers() {
    let limit = |kind, needed| Error::Limit {
        kind,
        most: 100,
        needed,
    };
    let texts = [
        (Error::UnknownFormat, "the format of the file is not known"),
        (Error::not_supported("JBIG"), "not supported: JBIG"),
        (
            Error::damaged(format!("row {}", 7)),
            "the file is damaged: row 7",
        ),
        (Error::EndMissing, "the end of the file is missing"),
        (
            Error::NoSuchPage { index: 3, count: 2 },
            "there is no page 3: the file has 2, and the first one is 0",
        ),
        (Error::PasswordNeeded, "the file needs a password"),
        (
            limit(LimitKind::Pixels, Some(900)),
            "a limit was reached: the file needs 900 pixels, and the limit is 100",
        ),
        (
            limit(LimitKind::InputBytes, None),
            "a limit was reached: the file needs more than 100 bytes of the file",
        ),
        (
            limit(LimitKind::DecoderBytes, None),
            "a limit was reached: the file needs more than 100 bytes for decoding",
        ),
        (
            limit(LimitKind::LongestSide, None),
            "a limit was reached: the file needs more than 100 pixels on the longest side",
        ),
        (
            limit(LimitKind::Frames, None),
            "a limit was reached: the file needs more than 100 frames",
        ),
        (Error::OutOfTime, "the time is over"),
        (Error::Stopped, "the caller stopped the work"),
        (
            Error::Read(io::Error::other("disk 7")),
            "the file could not be read",
        ),
    ];
    for (error, text) in texts {
        assert_eq!(error.to_string(), text);
        // A log that writes the whole chain has the error of the source once.
        let source = std::error::Error::source(&error).map(ToString::to_string);
        let is_read = matches!(error, Error::Read(_));
        assert_eq!(source, is_read.then(|| "disk 7".to_owned()));
    }
}

#[test]
fn the_texts_of_the_notes_say_what_the_result_shows() {
    let texts = [
        (
            Some(0),
            Gap::EndMissing,
            Instead::White,
            "no row is missing, but the file ends too early",
        ),
        (
            Some(1),
            Gap::Damaged,
            Instead::RowAbove,
            "1 row is missing, because the file is damaged, and the result shows the row above there",
        ),
        (
            Some(5),
            Gap::EndMissing,
            Instead::White,
            "5 rows are missing, because the file ends too early, and the result shows white there",
        ),
        (
            Some(5),
            Gap::Damaged,
            Instead::Black,
            "5 rows are missing, because the file is damaged, and the result shows black there",
        ),
        (
            Some(2),
            Gap::Damaged,
            Instead::Transparent,
            "2 rows are missing, because the file is damaged, and the result shows nothing there",
        ),
        (
            None,
            Gap::Damaged,
            Instead::Gray,
            "a part of the picture can be missing, because the file is damaged, and the result shows gray there",
        ),
    ];
    for (missing, why, instead, text) in texts {
        let rows = NotShown::Rows {
            missing,
            at_least: missing.unwrap_or(0),
            why,
            instead,
        };
        assert_eq!(rows.to_string(), text);
    }
    for (at_least, start) in [(1, "at least 1 row is"), (7, "at least 7 rows are")] {
        let rows = NotShown::Rows {
            missing: None,
            at_least,
            why: Gap::Damaged,
            instead: Instead::White,
        };
        let end = "missing, because the file is damaged, and the result shows white there";
        assert_eq!(rows.to_string(), format!("{start} {end}"));
    }
    assert_eq!(
        NotShown::Depth { bits: 16 }.to_string(),
        "the colors have 16 bits for each channel, and only 8 are shown"
    );
    for (what, text) in [
        (
            NotShown::Images { count: 2 },
            "pictures that could not be decoded: 2",
        ),
        (
            NotShown::Characters {
                count: 3,
                known: vec!['a', 'b'],
            },
            "characters that are not shown, because there is no font for them: 3",
        ),
        (
            NotShown::Fonts { count: 1 },
            "fonts that could not be read: 1",
        ),
        (
            NotShown::Annotations { count: 4 },
            "notes and form fields that are not drawn: 4",
        ),
        (
            NotShown::Outside { count: 5 },
            "places that need something outside: 5",
        ),
        (
            NotShown::Script,
            "the file has a script, and it did not run",
        ),
        (
            NotShown::Movement,
            "the file has a movement, and it is not shown",
        ),
        (NotShown::Html { count: 6 }, "places with HTML: 6"),
        (
            NotShown::Parts { count: 7 },
            "places with a part that is not drawn: 7",
        ),
    ] {
        assert_eq!(what.to_string(), text);
    }
}
