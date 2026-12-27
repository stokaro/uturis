//! How long the work goes on after a stop.

mod common;

use std::time::{Duration, Instant};

use common::Large;
use uturis_base::{Error, Limits, Stop};
use uturis_picture::{PictureFile, Request};

/// The work needed at most 45 ms of the processor after a stop. On a busy machine this takes longer.
const MOST: Duration = Duration::from_millis(500);

/// Starts the work, stops it from another thread after `wait`, and gives the time until it ends.
/// There is none if the picture was ready before.
fn time_to_stop(
    bytes: &[u8],
    request: &Request,
    limits: &Limits,
    wait: Duration,
) -> Option<Duration> {
    let stop = Stop::new();
    std::thread::scope(|scope| {
        let other = scope.spawn(|| {
            std::thread::sleep(wait);
            stop.stop();
            Instant::now()
        });
        let result = PictureFile::from_bytes(bytes, None, limits, &stop)
            .and_then(|mut file| file.decode(request, &stop));
        let ended = Instant::now();
        let stopped = other.join().unwrap();
        match result {
            Ok(_) => None,
            Err(Error::Stopped) => Some(ended.saturating_duration_since(stopped)),
            Err(error) => panic!("{error}"),
        }
    })
}

#[test]
fn a_large_picture_stops_soon_and_at_its_deadline() {
    let large = Large {
        width: 10_000,
        height: 10_000,
    };
    // Limits that let the picture through in its full size.
    let mut wide = Limits::default();
    wide.pixels = 100_000_000;
    wide.decoder_bytes = 1 << 30;
    let files = [
        ("JPEG", large.jpeg()),
        ("PNG", large.png()),
        ("TIFF", large.tiff()),
    ];
    for (name, bytes) in files {
        for (request, limits) in [
            (Request::within(2048), Limits::default()),
            (Request::full(), wide),
        ] {
            let mut stops = 0;
            for wait in [5, 40, 120, 250].map(Duration::from_millis) {
                // Other programs can take the processor away, so the best of some tries counts.
                let tries = (0..5).filter_map(|_| time_to_stop(&bytes, &request, &limits, wait));
                if let Some(best) = tries.min() {
                    assert!(best < MOST, "{name}: {best:?}");
                    stops += 1;
                }
            }
            assert!(stops >= 2, "{name} was ready before the stops");
        }
        // The end of the time is the same, with an error of its own. It is here and not in a test
        // beside this one, because that would take the processor away.
        let stop = Stop::new().with_time_limit(Duration::from_millis(20));
        let result = PictureFile::from_bytes(&bytes, None, &Limits::default(), &stop)
            .and_then(|mut file| file.decode(&Request::within(2048), &stop));
        assert!(matches!(result, Err(Error::OutOfTime)), "{result:?}");
    }
}

#[test]
fn nothing_is_read_after_a_stop() {
    let bytes = common::encode(&common::picture(20, 20), image::ImageFormat::Png);
    let limits = Limits::default();
    let mut file = common::open(&bytes).unwrap();
    let stop = Stop::new();
    stop.stop();
    let request = Request::within(8);
    assert!(matches!(file.decode(&request, &stop), Err(Error::Stopped)));
    assert!(matches!(file.info(0, &stop), Err(Error::Stopped)));
    let opened = PictureFile::from_bytes(&bytes, None, &limits, &stop);
    assert!(matches!(opened, Err(Error::Stopped)));
    // The file itself can be used again.
    assert!(file.decode(&request, &Stop::new()).is_ok());
}

#[test]
fn a_gif_with_millions_of_short_blocks_stops_while_opening() {
    // One pixel, then a comment with no terminating block or trailer.
    let mut bytes =
        b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0!\xfe"
            .to_vec();
    bytes.extend([1, b'x'].into_iter().cycle().take(60_000_000));
    let stop = Stop::new().with_time_limit(Duration::from_millis(10));
    let start = Instant::now();
    let result = PictureFile::from_bytes(&bytes, None, &Limits::default(), &stop);
    assert!(matches!(result, Err(Error::OutOfTime)));
    assert!(start.elapsed() < MOST);
}
