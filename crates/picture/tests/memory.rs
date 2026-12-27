//! The memory that large pictures need, measured by the system. Rust cannot do this without
//! `unsafe` on the other systems, so the test is for Linux only.
#![cfg(target_os = "linux")]

mod common;

use std::process::Command;

use common::{
    Large, black_and_white_tiff, black_png, clear_png, decode_with, encode, gray_png, long_png,
    one_strip_tiff, scan, size,
};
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

/// Prints how far the memory of this process grows while one picture is decoded. It has a process of
/// its own, because the memory from work before it would be used again and not be seen.
#[test]
#[ignore = "the other test starts it"]
fn measure_one_picture() {
    let variable = |name| std::env::var(name).unwrap();
    let bytes = std::fs::read(variable("UTURIS_FILE")).unwrap();
    let request = match variable("UTURIS_SIDE").parse().unwrap() {
        0 => Request::full(),
        side => Request::within(side),
    };
    let mut limits = Limits::default();
    if variable("UTURIS_LIMITS") == "none" {
        limits = Limits::none();
    }
    // A read-only /proc can prevent the reset. This fresh process then counts
    // earlier peaks too, which only makes the upper bound stricter.
    if let Err(error) = std::fs::write("/proc/self/clear_refs", "5") {
        assert_eq!(error.kind(), std::io::ErrorKind::ReadOnlyFilesystem);
    }
    let before = status("VmRSS");
    let picture = decode_with(&bytes, &request, &limits).unwrap();
    let peak = status("VmHWM").saturating_sub(before);
    let (width, height) = size(&picture);
    println!("\nMEASURED {peak} {width} {height}");
}

/// The peak in MiB, and the size of the result. A side of 0 is the full size.
fn measure(name: &str, bytes: &[u8], side: u32, limits: &str) -> (u64, (u32, u32)) {
    let file = std::env::temp_dir().join(format!("uturis-memory-{}", std::process::id()));
    std::fs::write(&file, bytes).unwrap();
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "--ignored", "--nocapture", "measure_one_picture"])
        .env("UTURIS_FILE", &file)
        .env("UTURIS_SIDE", side.to_string())
        .env("UTURIS_LIMITS", limits)
        .output()
        .unwrap();
    std::fs::remove_file(&file).unwrap();
    let output = String::from_utf8(output.stdout).unwrap();
    let line = output
        .lines()
        .find_map(|line| line.strip_prefix("MEASURED "));
    let numbers = line
        .unwrap_or_else(|| panic!("{name}: {output}"))
        .split(' ');
    let numbers: Vec<u64> = numbers.map(|number| number.parse().unwrap()).collect();
    (numbers[0] / MIB, (numbers[1] as u32, numbers[2] as u32))
}

#[test]
fn a_large_picture_stays_within_the_memory_that_the_documentation_names() {
    let mut report = String::new();
    let mut check = |name: &str, bytes: &[u8], side: u32, limits: &str, wanted, most: u64| {
        let (peak, size) = measure(name, bytes, side, limits);
        assert_eq!(size, wanted, "{name}");
        report += &format!("{name}: {peak} MiB\n");
        assert!(peak <= most, "{report}");
    };
    let large = Large {
        width: 10_000,
        height: 10_000,
    };
    for (name, bytes) in [
        ("JPEG with 100 megapixels", large.jpeg()),
        ("PNG with 100 megapixels", large.png()),
        ("TIFF with 100 megapixels", large.tiff()),
        ("PNG with 900 megapixels", black_png(30_000)),
    ] {
        check(name, &bytes, 2048, "usual", (2048, 2048), 96);
    }

    // With alpha, the sums for the averages need more.
    let clear = clear_png(10_000);
    check("PNG with alpha", &clear, 2048, "usual", (2048, 2048), 110);

    // As many pixels as the usual limit allows for a whole picture. They need 72 MiB.
    let whole = Large {
        width: 5792,
        height: 4344,
    };
    let full = (whole.width, whole.height);
    for (name, bytes) in [
        ("JPEG with 25 megapixels", whole.jpeg()),
        ("PNG with 25 megapixels", whole.png()),
        ("TIFF with 25 megapixels", whole.tiff()),
    ] {
        check(&format!("{name}, full"), &bytes, 0, "usual", full, 90);
        check(name, &bytes, 2048, "usual", (2048, 1536), 90);
    }

    // The longest rows, and the largest strip, that the usual limits allow. The decoder of a PNG keeps
    // several rows, and the reader of a TIFF one strip.
    let long = long_png(4_100_000, 40);
    check("PNG with long rows", &long, 2048, "usual", (2048, 1), 130);
    let strip = one_strip_tiff(8000, 4190);
    check(
        "TIFF with one strip",
        &strip,
        2048,
        "usual",
        (2048, 1073),
        160,
    );

    // Large scans in their full size. One pixel needs one byte.
    let page = image::GrayImage::from_fn(10_000, 10_000, |x, y| image::Luma([scan(x, y)]));
    let jpeg = encode(&page.into(), image::ImageFormat::Jpeg);
    let png = gray_png(10_000, 10_000);
    let fax = black_and_white_tiff(9933, 14_043);
    let square = (10_000, 10_000);
    check("gray JPEG, full", &jpeg, 0, "none", square, 115);
    check("gray PNG, full", &png, 0, "none", square, 115);
    let size = (9933, 14_043);
    check("black and white TIFF, full", &fax, 0, "none", size, 150);
    println!("{report}");
}
