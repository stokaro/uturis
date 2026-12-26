//! The memory that large pictures need, measured by the system. Rust cannot do this without
//! `unsafe` on the other systems, so the test is for Linux only. It is alone in its process.
#![cfg(target_os = "linux")]

mod common;

use common::{Large, black_png, decode_with, size};
use uturis_base::Limits;
use uturis_picture::Request;

const MIB: u64 = 1024 * 1024;

/// A line of `/proc/self/status` in bytes.
fn status(name: &str) -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find_map(|line| line.strip_prefix(name));
    let number = line.unwrap().trim_start_matches(':').trim();
    number.strip_suffix(" kB").unwrap().parse::<u64>().unwrap() * 1024
}

/// How far the memory of the process grows at most while the picture is decoded.
fn peak(bytes: &[u8], request: &Request, limits: &Limits) -> (u64, (u32, u32)) {
    // This sets the highest value back to the present one.
    std::fs::write("/proc/self/clear_refs", "5").unwrap();
    let before = status("VmRSS");
    let picture = decode_with(bytes, request, limits).unwrap();
    (status("VmHWM").saturating_sub(before), size(&picture))
}

#[test]
fn a_large_picture_stays_within_the_memory_that_the_documentation_names() {
    let large = Large {
        width: 10_000,
        height: 10_000,
    };
    let limits = Limits::default();
    let request = Request::within(2048);
    let mut report = String::new();
    let mut check = |name: &str, bytes: &[u8], request: &Request, wanted, most: u64| {
        let (peak, size) = peak(bytes, request, &limits);
        assert_eq!(size, wanted, "{name}");
        report += &format!("{name}: {} MiB\n", peak / MIB);
        assert!(peak <= most * MIB, "{report}");
    };
    for (name, bytes) in [
        ("JPEG with 100 megapixels", large.jpeg()),
        ("PNG with 100 megapixels", large.png()),
        ("TIFF with 100 megapixels", large.tiff()),
        ("PNG with 900 megapixels", black_png(30_000)),
    ] {
        check(name, &bytes, &request, (2048, 2048), 96);
    }

    // As many pixels as the usual limit allows for a whole picture: 72 MiB in the file, and 96 MiB
    // as a result.
    let whole = Large {
        width: 5792,
        height: 4344,
    };
    let full = (whole.width, whole.height);
    for (name, bytes, most) in [
        ("JPEG", whole.jpeg(), 180),
        ("PNG", whole.png(), 180),
        ("TIFF", whole.tiff(), 180),
    ] {
        check(
            &format!("{name} whole"),
            &bytes,
            &Request::full(),
            full,
            most,
        );
        check(
            &format!("{name} whole, then small"),
            &bytes,
            &request,
            (2048, 1536),
            most,
        );
    }
    println!("{report}");
}
