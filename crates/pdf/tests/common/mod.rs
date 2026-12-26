//! Invented PDF files for the tests, and the way to draw them.
#![allow(dead_code, reason = "each test file uses a part of it")]

use std::io::Write as _;
use std::sync::Arc;

use uturis_base::{Limits, Picture, Result, Stop};

use super::api::{DRAW_TIME, Fonts, OPEN_TIME, PdfFile, Request};

pub const RED: [u8; 3] = [255, 0, 0];
pub const WHITE: [u8; 3] = [255; 3];

/// The size in which most tests draw a page: twice as large as on paper at 72 pixels per inch.
pub fn request(page: u32) -> Request {
    Request::within(page, 1600).with_scale(2.0)
}

pub fn open(pdf: &Arc<Vec<u8>>, fonts: &Fonts) -> Result<PdfFile> {
    let stop = Stop::new().with_time_limit(OPEN_TIME);
    PdfFile::from_bytes(Arc::clone(pdf), &Limits::default(), fonts, &stop)
}

/// Draws the first page. The computer has no fonts, so that the tests do not depend on it.
pub fn draw(pdf: &Arc<Vec<u8>>) -> Result<Picture> {
    draw_with(pdf, &Fonts::none())
}

pub fn draw_with(pdf: &Arc<Vec<u8>>, fonts: &Fonts) -> Result<Picture> {
    let stop = Stop::new().with_time_limit(DRAW_TIME);
    open(pdf, fonts)?.draw(&request(0), &stop)
}

pub fn size(picture: &Picture) -> (u32, u32) {
    (picture.width, picture.height)
}

pub fn rgb(picture: &Picture) -> &[[u8; 3]] {
    assert_eq!(picture.pixels.channels(), 3);
    picture.pixels.as_bytes().as_chunks().0
}

pub fn at(picture: &Picture, x: u32, y: u32) -> [u8; 3] {
    rgb(picture)[(y * picture.width + x) as usize]
}

pub fn is_blank(picture: &Picture) -> bool {
    rgb(picture).iter().all(|pixel| *pixel == WHITE)
}

pub fn four_page_pdf() -> Arc<Vec<u8>> {
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        "<< /Type /Pages /Count 4 /Kids [3 0 R 5 0 R 7 0 R 9 0 R] >>".to_owned(),
    ];
    for (index, color) in ["1 0 0", "0 1 0", "0 0 1", "1 0 1"].into_iter().enumerate() {
        let contents = 4 + 2 * index;
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 40 60] /Contents {contents} 0 R >>"
        ));
        let drawing = format!("{color} rg 0 0 40 60 re f\n");
        objects.push(format!(
            "<< /Length {} >>\nstream\n{drawing}endstream",
            drawing.len()
        ));
    }
    pdf_with_objects(&objects)
}

pub fn pdf_with_objects(objects: &[impl AsRef<[u8]>]) -> Arc<Vec<u8>> {
    let mut pdf = b"%PDF-1.4\n".to_vec();
    let count = objects.len() + 1;
    let mut offsets = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        writeln!(pdf, "{} 0 obj", index + 1).unwrap();
        pdf.extend_from_slice(object.as_ref());
        pdf.extend_from_slice(b"\nendobj\n");
    }
    let xref = pdf.len();
    write!(pdf, "xref\n0 {count}\n0000000000 65535 f \n").unwrap();
    for offset in offsets {
        writeln!(pdf, "{offset:010} 00000 n ").unwrap();
    }
    write!(
        pdf,
        "trailer\n<< /Size {count} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n"
    )
    .unwrap();
    Arc::new(pdf)
}

pub fn pdf_with_jpeg_scan(width: u32, height: u32, jpeg: &[u8]) -> Arc<Vec<u8>> {
    let drawing = "q 100 0 0 100 0 0 cm /Scan Do Q\n";
    let mut scan = format!(
        "<< /Type /XObject /Subtype /Image /ColorSpace /DeviceGray /Width {width} /Height {height} /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n",
        jpeg.len()
    )
    .into_bytes();
    scan.extend_from_slice(jpeg);
    scan.extend_from_slice(b"\nendstream");
    let contents = format!(
        "<< /Length {} >>\nstream\n{drawing}endstream",
        drawing.len()
    );
    pdf_with_objects(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".as_slice(),
        b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R /Resources << /XObject << /Scan 5 0 R >> >> >>",
        contents.as_bytes(),
        &scan,
    ])
}

pub fn stream(entries: &str, data: &[u8]) -> Vec<u8> {
    let mut object = format!("<< {entries} /Length {} >>\nstream\n", data.len()).into_bytes();
    object.extend_from_slice(data);
    object.extend_from_slice(b"\nendstream");
    object
}

pub fn deflated(data: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(data).unwrap();
    encoder.finish().unwrap()
}

/// One page with these contents, where the objects of `others` start at number 5.
pub fn page_with(contents: Vec<u8>, resources: &str, others: &[Vec<u8>]) -> Arc<Vec<u8>> {
    let page = format!(
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 400] /Contents 4 0 R /Resources << {resources} >> >>"
    );
    let mut objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_vec(),
        page.into_bytes(),
        contents,
    ];
    objects.extend_from_slice(others);
    pdf_with_objects(&objects)
}

pub fn page_with_operators(operators: &str, resources: &str, others: &[Vec<u8>]) -> Arc<Vec<u8>> {
    let contents = stream("/Filter /FlateDecode", &deflated(operators.as_bytes()));
    page_with(contents, resources, others)
}

pub fn page_with_image(entries: &str, data: &[u8], times: usize) -> Arc<Vec<u8>> {
    let image = stream(&format!("/Type /XObject /Subtype /Image {entries}"), data);
    page_with_operators(
        &"q 400 0 0 400 0 0 cm /I Do Q ".repeat(times),
        "/XObject << /I 5 0 R >>",
        &[image],
    )
}
