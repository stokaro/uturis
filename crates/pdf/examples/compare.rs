//! Draw a local test file for tools/compare.py. Output is one PPM per page.
use std::{io::Write, sync::Arc, time::Instant};
use uturis_base::{Limits, Stop};
use uturis_pdf::{DRAW_TIME, Fonts, OPEN_TIME, PdfFile, Request};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args_os().nth(1).ok_or("missing test file")?;
    let bytes = Arc::new(std::fs::read(path)?);
    let fonts = Fonts::installed();
    let start = Instant::now();
    let mut pdf = PdfFile::from_bytes(
        bytes,
        &Limits::default(),
        &fonts,
        &Stop::new().with_time_limit(OPEN_TIME),
    )?;
    let mut elapsed = start.elapsed();
    for i in 0..pdf.pages() {
        let start = Instant::now();
        let pic = pdf.draw(
            &Request::within(i, 4096).with_scale(1.),
            &Stop::new().with_time_limit(DRAW_TIME),
        )?;
        elapsed += start.elapsed();
        let mut out = std::fs::File::create(format!("hayro-{i}.ppm"))?;
        writeln!(out, "P6\n{} {}\n255", pic.width, pic.height)?;
        out.write_all(pic.pixels.as_bytes())?;
        eprintln!("{:?}", pic.not_shown);
    }
    println!("{}", elapsed.as_micros());
    Ok(())
}
