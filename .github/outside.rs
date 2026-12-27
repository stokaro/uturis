//! A program that is not in the repository. CI builds it with the commit of the pull request, as other
//! projects use the crates: each one by its name, without a `[patch]`.

use std::sync::Arc;

use uturis_base::{Limits, NotShown, Stop};
use uturis_pdf::{Fonts, PdfFile, Request};
use uturis_picture as _;

const PDF: &str = "%PDF-1.4
1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj
2 0 obj << /Type /Pages /Count 1 /Kids [3 0 R] >> endobj
3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 40 60] /Contents 4 0 R
/Resources << /Font << /F << /Type /Font /Subtype /Type1 /BaseFont /Nobody >> >> >> >> endobj
4 0 obj << /Length 58 >> stream
1 0 0 rg 0 0 40 60 re f 0 g BT /F 9 Tf 2 30 Td (Text) Tj ET
endstream endobj
%%EOF";

fn main() {
    let (limits, stop) = (Limits::default(), Stop::new());
    let letter = uturis_office::Input::new(br"{\rtf1 Hello}", &limits, &stop).unwrap();
    let output = uturis_office::convert(letter, uturis_office::Kind::Rtf).unwrap();
    assert!(output.text.contains("Hello"));
    assert!(output.pdfs[0].starts_with(b"%PDF-"));
    // This looks at the fonts of the computer too.
    let fonts = Fonts::installed();
    let pdf = Arc::new(PDF.as_bytes().to_vec());
    let mut file = PdfFile::from_bytes(pdf, &limits, &fonts, &stop).unwrap();
    let page = file.draw(&Request::within(0, 600), &stop).unwrap();
    assert_eq!((page.width, page.height), (400, 600));
    assert_eq!(page.pixels.as_bytes()[..3], [255, 0, 0]);
    assert!(
        page.pixels.as_bytes().contains(&0),
        "there is no black text"
    );
    assert_eq!(page.not_shown, Vec::<NotShown>::new());
    println!("drew a page");
}
