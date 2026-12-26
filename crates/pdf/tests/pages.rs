//! Pages, their sizes, limits, and files that are cut or damaged.

mod api {
    pub use uturis_pdf::*;
}
mod common;

use std::io::{self, Cursor, Read, Seek, SeekFrom};
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{
    RED, WHITE, at, deflated, draw, four_page_pdf, is_blank, open, page_with, page_with_image,
    page_with_operators, pdf_with_objects, request, rgb, size, stream,
};
use uturis_base::{Error, Gap, LimitKind, Limits, NotShown, Stop};
use uturis_pdf::{Fonts, PageSize, PdfFile, Request, is_pdf};

/// The kind of the limit that an error names.
#[track_caller]
fn limit(error: Error) -> LimitKind {
    match error {
        Error::Limit { kind, .. } => kind,
        error => panic!("{error:?}"),
    }
}

#[test]
fn each_page_is_drawn_and_bad_input_is_an_error() {
    let bytes = four_page_pdf();
    assert!(is_pdf(&bytes));
    let mut pdf = open(&bytes, &Fonts::none()).unwrap();
    assert_eq!(pdf.pages(), 4);
    assert_eq!(pdf.pages_gap(), None);
    for (index, color) in [RED, [0, 255, 0], [0, 0, 255], [255, 0, 255]]
        .into_iter()
        .enumerate()
    {
        let picture = pdf.draw(&request(index as u32), &Stop::new()).unwrap();
        assert_eq!(size(&picture), (80, 120));
        assert_eq!(rgb(&picture)[4000], color);
        assert_eq!(picture.not_shown, []);
    }
    for index in [4, u32::MAX] {
        let missing = |error: Error| matches!(error, Error::NoSuchPage { index: found, count: 4 } if found == index);
        assert!(missing(pdf.page_size(index).unwrap_err()));
        assert!(missing(
            pdf.draw(&request(index), &Stop::new()).unwrap_err()
        ));
    }

    let error = |bytes: &[u8]| open(&Arc::new(bytes.to_vec()), &Fonts::none()).unwrap_err();
    assert!(matches!(
        error(b"%PDF-1.4\ninvalid\n%%EOF"),
        Error::Damaged { .. }
    ));
    assert!(matches!(error(b"%PDF-1.4\ninvalid"), Error::EndMissing));
    // The cut is before the first page.
    assert!(matches!(error(&bytes[..100]), Error::EndMissing));
    assert!(matches!(
        error(b"<p>There is no mark.</p>"),
        Error::UnknownFormat
    ));
    assert!(matches!(error(b""), Error::UnknownFormat));
    // Some files have lost their mark, and are a PDF all the same.
    let unmarked = Arc::new(bytes[9..].to_vec());
    assert!(!is_pdf(&unmarked));
    assert_eq!(open(&unmarked, &Fonts::none()).unwrap().pages(), 4);
}

#[test]
fn a_document_without_pages_says_so() {
    let pdf = pdf_with_objects(&[
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Count 0 /Kids [] >>",
    ]);
    let error = open(&pdf, &Fonts::none()).unwrap_err();
    assert!(
        matches!(error, Error::NoSuchPage { index: 0, count: 0 }),
        "{error:?}"
    );
}

/// A page with this entry, red in its lower half.
fn page_of(entries: &str) -> Arc<Vec<u8>> {
    pdf_with_objects(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_vec(),
        format!("<< /Type /Page {entries} /Contents 4 0 R >>").into_bytes(),
        stream("", b"1 0 0 rg 0 0 1000 30 re f"),
    ])
}

#[test]
fn a_page_has_a_size_in_points() {
    for (entries, width, height) in [
        ("/MediaBox [0 0 40 60]", 40.0, 60.0),
        ("/MediaBox [0 0 40 60] /Rotate 90", 60.0, 40.0),
        ("/MediaBox [0 0 40 60] /UserUnit 5", 200.0, 300.0),
        ("/MediaBox [0 0 90 90] /CropBox [10 10 50 70]", 40.0, 60.0),
        // A box in which nothing can be seen does not count.
        ("/MediaBox [0 0 40 60] /CropBox [0 0 0 0]", 40.0, 60.0),
        ("/MediaBox [0 0 40 60] /CropBox [40 60 90 90]", 40.0, 60.0),
        ("/MediaBox [5 5 5 5]", 595.275_6, 841.889_8),
    ] {
        let mut pdf = open(&page_of(entries), &Fonts::none()).unwrap();
        assert_eq!(
            pdf.page_size(0).unwrap(),
            PageSize { width, height },
            "{entries}"
        );
        let picture = pdf.draw(&request(0), &Stop::new()).unwrap();
        assert!(!is_blank(&picture), "{entries}");
    }
}

#[test]
fn the_caller_chooses_the_size_of_a_result() {
    let mut pdf = open(&page_of("/MediaBox [0 0 40 60]"), &Fonts::none()).unwrap();
    for (request, wanted) in [
        (Request::scaled(0, 1.0), (40, 60)),
        (Request::scaled(0, 300.0 / 72.0), (167, 250)),
        (Request::scaled(0, 0.001), (1, 1)),
        (Request::within(0, 600), (400, 600)),
        (Request::within(0, 1), (1, 1)),
        (Request::within(0, 0), (1, 1)),
        (Request::within(0, 600).with_scale(2.0), (80, 120)),
        (Request::scaled(0, 9.0).with_longest_side(120), (80, 120)),
    ] {
        let picture = pdf.draw(&request, &Stop::new()).unwrap();
        assert_eq!(size(&picture), wanted, "{request:?}");
        if wanted.1 > 1 {
            assert_eq!(at(&picture, 0, 0), WHITE, "{request:?}");
            // The last column can be a part of the page only.
            let last = at(&picture, wanted.0 - 2, wanted.1 - 1);
            assert_eq!(last, RED, "{request:?}");
        }
    }
    for scale in [0.0, -1.0, f32::NAN] {
        let error = pdf.draw(&Request::scaled(0, scale), &Stop::new());
        assert!(
            matches!(error, Err(Error::NotSupported { .. })),
            "{scale}: {error:?}"
        );
    }
}

#[test]
fn the_limits_of_the_caller_count() {
    let bytes = four_page_pdf();
    let stop = Stop::new();
    let open =
        |limits: &Limits| PdfFile::from_bytes(Arc::clone(&bytes), limits, &Fonts::none(), &stop);
    let mut limits = Limits::default();
    limits.input_bytes = bytes.len() as u64 - 1;
    assert_eq!(limit(open(&limits).unwrap_err()), LimitKind::InputBytes);
    limits.input_bytes += 1;
    limits.frames = 3;
    assert_eq!(limit(open(&limits).unwrap_err()), LimitKind::Frames);
    limits.frames = 4;
    assert!(open(&limits).is_ok());

    let kind = |limits: &Limits, request: &Request| {
        limit(open(limits).unwrap().draw(request, &stop).unwrap_err())
    };
    let usual = Limits::default();
    let request = Request::within(0, 600);
    for (change, wanted) in [
        (
            (|limits| limits.longest_side = 599) as fn(&mut Limits),
            LimitKind::LongestSide,
        ),
        (|limits| limits.pixels = 400 * 600 - 1, LimitKind::Pixels),
        (
            |limits| limits.decoder_bytes = 400 * 600 * 4 - 1,
            LimitKind::DecoderBytes,
        ),
    ] {
        let mut limits = usual;
        change(&mut limits);
        assert_eq!(kind(&limits, &request), wanted);
    }
    assert_eq!(
        kind(&usual, &Request::within(0, 16_385)),
        LimitKind::LongestSide
    );
    assert_eq!(kind(&usual, &Request::within(0, 8000)), LimitKind::Pixels);
    // The renderer has no larger numbers, whatever the caller allows.
    for request in [Request::within(0, 65_536), Request::scaled(0, 1e30)] {
        assert_eq!(kind(&Limits::none(), &request), LimitKind::LongestSide);
    }
}

#[test]
fn a_file_can_come_from_a_source() {
    let bytes = four_page_pdf();
    let open = |input: Cursor<Vec<u8>>, limits: &Limits, stop: &Stop| {
        PdfFile::open(input, limits, &Fonts::none(), stop)
    };
    let input = || Cursor::new(bytes.to_vec());
    let mut pdf = open(input(), &Limits::default(), &Stop::new()).unwrap();
    let picture = pdf.draw(&request(1), &Stop::new()).unwrap();
    assert_eq!(at(&picture, 40, 60), [0, 255, 0]);

    let mut limits = Limits::default();
    limits.input_bytes = 100;
    let error = open(input(), &limits, &Stop::new()).unwrap_err();
    assert_eq!(limit(error), LimitKind::InputBytes);
    let stop = Stop::new();
    stop.stop();
    let error = open(input(), &Limits::default(), &stop).unwrap_err();
    assert!(matches!(error, Error::Stopped), "{error:?}");

    /// A source that has a size, and cannot be read.
    struct Broken;
    impl Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("the disk is gone"))
        }
    }
    impl Seek for Broken {
        fn seek(&mut self, _: SeekFrom) -> io::Result<u64> {
            Ok(100)
        }
    }
    let error = PdfFile::open(Broken, &Limits::default(), &Fonts::none(), &Stop::new());
    let Err(Error::Read(error)) = error else {
        panic!("{error:?}");
    };
    assert_eq!(error.to_string(), "the disk is gone");
}

#[test]
fn a_file_can_move_to_another_thread() {
    fn check<T: Send + Sync + 'static>() {}
    check::<PdfFile>();
    check::<Fonts>();
}

/// Whether a page has an error of its own, and which one.
#[track_caller]
fn assert_lost(pdf: &mut PdfFile, page: u32, is_cut: bool, name: &str) {
    let size = pdf.page_size(page).unwrap_err();
    let drawn = pdf.draw(&request(page), &Stop::new()).unwrap_err();
    for error in [size, drawn] {
        let is_right = match error {
            Error::Damaged { .. } => !is_cut,
            Error::EndMissing => is_cut,
            _ => false,
        };
        assert!(is_right, "{name}, page {page}: {error:?}");
    }
}

/// A document of pages in red, green and blue, where `list` is the node with the pages 3, 5 and 7.
/// `second` takes the place of the green one.
fn document(list: &str, second: Option<&str>) -> Arc<Vec<u8>> {
    let page = |contents: u32| {
        format!("<< /Type /Page /MediaBox [0 0 40 60] /Contents {contents} 0 R >>").into_bytes()
    };
    let drawing = |color: &str| stream("", format!("{color} rg 0 0 40 60 re f").as_bytes());
    let second = second.map_or_else(|| page(6), |second| second.as_bytes().to_vec());
    pdf_with_objects(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        list.as_bytes().to_vec(),
        page(4),
        drawing("1 0 0"),
        second,
        drawing("0 1 0"),
        page(8),
        drawing("0 0 1"),
    ])
}

const BLUE: [u8; 3] = [0, 0, 255];

#[track_caller]
fn assert_color(pdf: &mut PdfFile, page: u32, color: [u8; 3], name: &str) {
    let picture = pdf.draw(&request(page), &Stop::new());
    let picture = picture.unwrap_or_else(|error| panic!("{name}, page {page}: {error:?}"));
    assert_eq!(at(&picture, 40, 60), color, "{name}, page {page}");
}

#[test]
fn a_page_that_cannot_be_read_keeps_its_place() {
    let list = "<< /Type /Pages /Count 3 /Kids [3 0 R 5 0 R 7 0 R] >>";
    let deep = format!(
        "<< /Type /Page /A {}{} >>",
        "[".repeat(3000),
        "]".repeat(3000)
    );
    for (name, second) in [
        (
            "a wrong number",
            "<< /Type /Page /MediaBox [0 0 1e30 1e30] >>",
        ),
        ("null", "null"),
        ("an array", "[1 2 3]"),
        (
            "a dictionary without its end",
            "<< /Type /Page /MediaBox [0 0 40 60]",
        ),
        ("arrays inside of each other", deep.as_str()),
    ] {
        let mut pdf = open(&document(list, Some(second)), &Fonts::none()).unwrap();
        assert_eq!((pdf.pages(), pdf.pages_gap()), (3, None), "{name}");
        assert_color(&mut pdf, 0, RED, name);
        assert_lost(&mut pdf, 1, false, name);
        assert_color(&mut pdf, 2, BLUE, name);
    }

    // The list names an object that is not there.
    let list = "<< /Type /Pages /Count 3 /Kids [3 0 R 50 0 R 7 0 R] >>";
    let mut pdf = open(&document(list, None), &Fonts::none()).unwrap();
    assert_eq!((pdf.pages(), pdf.pages_gap()), (3, None));
    assert_lost(&mut pdf, 1, false, "no object");
    assert_color(&mut pdf, 2, BLUE, "no object");

    // A file that has also lost the mark at its start is still a PDF.
    let mut unmarked = document(list, None).to_vec();
    unmarked[1] = b'?';
    let mut pdf = open(&Arc::new(unmarked), &Fonts::none()).unwrap();
    assert_eq!((pdf.pages(), pdf.pages_gap()), (3, None));
    assert_lost(&mut pdf, 1, false, "no mark");

    // The only page of a file is there too.
    let list = "<< /Type /Pages /Count 1 /Kids [5 0 R] >>";
    let mut pdf = open(&document(list, Some("null")), &Fonts::none()).unwrap();
    assert_eq!((pdf.pages(), pdf.pages_gap()), (1, None));
    assert_lost(&mut pdf, 0, false, "one page");
}

/// The pages can be in nodes, and a node says how many it has.
#[test]
fn the_count_of_a_node_gives_lost_pages_their_places() {
    // What each page is: a color, or nothing for one that is lost.
    let (red, green, blue, lost) = (Some(RED), Some([0, 255, 0]), Some(BLUE), None);
    let node = |entries: &str| format!("<< /Type /Pages {entries} >>");
    for (list, gap, wanted) in [
        // The second kid is a node that is not there.
        (
            node("/Count 5 /Kids [3 0 R 50 0 R 7 0 R]"),
            None,
            vec![red, lost, lost, lost, blue],
        ),
        // It is there and has no list, or an empty one.
        (
            node("/Count 4 /Kids [3 0 R << /Type /Pages /Count 2 >> 7 0 R]"),
            None,
            vec![red, lost, lost, blue],
        ),
        (
            node("/Count 4 /Kids [3 0 R << /Type /Pages /Count 2 /Kids [] >> 7 0 R]"),
            None,
            vec![red, lost, lost, blue],
        ),
        // The lost page is one of an inner node.
        (
            node("/Count 4 /Kids [3 0 R << /Type /Pages /Count 2 /Kids [50 0 R 5 0 R] >> 7 0 R]"),
            None,
            vec![red, lost, green, blue],
        ),
        // The list does not count the kid that is nothing.
        (
            node("/Count 2 /Kids [3 0 R null 7 0 R]"),
            None,
            vec![red, blue],
        ),
        // A page can be there twice.
        (
            node("/Count 3 /Kids [3 0 R 3 0 R 7 0 R]"),
            None,
            vec![red, red, blue],
        ),
        // The number is too small or missing, and all pages are there.
        (
            node("/Count 1 /Kids [3 0 R 5 0 R 7 0 R]"),
            None,
            vec![red, green, blue],
        ),
        (
            node("/Kids [3 0 R 5 0 R 7 0 R]"),
            None,
            vec![red, green, blue],
        ),
        // Nobody knows which one of the two is a node with three pages.
        (
            node("/Count 6 /Kids [3 0 R 50 0 R 7 0 R 51 0 R]"),
            Some(Gap::Damaged),
            vec![red, lost, blue, lost],
        ),
        // Or how many pages there are, and where the others belong.
        (
            node("/Count 9 /Kids [3 0 R 5 0 R 7 0 R]"),
            Some(Gap::Damaged),
            vec![red, green, blue],
        ),
        (
            node("/Kids [3 0 R 50 0 R 7 0 R]"),
            Some(Gap::Damaged),
            vec![red, lost, blue],
        ),
        (
            node("/Count -3 /Kids [3 0 R 5 0 R]"),
            Some(Gap::Damaged),
            vec![red, green],
        ),
        // A node that leads back to itself.
        (
            node("/Count 3 /Kids [3 0 R 2 0 R 7 0 R]"),
            Some(Gap::Damaged),
            vec![red, blue],
        ),
    ] {
        let mut pdf = open(&document(&list, None), &Fonts::none()).unwrap();
        assert_eq!(
            (pdf.pages(), pdf.pages_gap()),
            (wanted.len() as u32, gap),
            "{list}"
        );
        for (page, color) in (0..).zip(wanted) {
            match color {
                Some(color) => assert_color(&mut pdf, page, color, &list),
                None => assert_lost(&mut pdf, page, false, &list),
            }
        }
    }
}

/// A page without contents is empty. One whose contents are lost is not.
#[test]
fn a_page_whose_contents_are_lost_is_an_error() {
    let page = |contents: &str| {
        let list = "<< /Type /Pages /Count 1 /Kids [5 0 R] >>";
        let page = format!("<< /Type /Page /MediaBox [0 0 40 60] {contents} >>");
        let mut pdf = open(&document(list, Some(&page)), &Fonts::none()).unwrap();
        assert!(pdf.page_size(0).is_ok());
        pdf.draw(&request(0), &Stop::new())
    };
    for contents in ["", "/Contents null", "/Contents []"] {
        assert!(is_blank(&page(contents).unwrap()), "{contents}");
    }
    for contents in ["/Contents 50 0 R", "/Contents 3 0 R", "/Contents (text)"] {
        let error = page(contents).unwrap_err();
        assert!(
            matches!(error, Error::Damaged { .. }),
            "{contents}: {error:?}"
        );
    }
}

/// A cut file has all pages that its list names, and those behind the cut are lost.
#[test]
fn a_cut_or_damaged_file_says_that_pages_can_be_missing() {
    let whole = four_page_pdf();
    let page = |number: usize| {
        let mark = format!("{} 0 obj", 3 + 2 * number);
        let place = whole
            .windows(mark.len())
            .position(|part| part == mark.as_bytes());
        place.unwrap()
    };
    let cut = Arc::new(whole[..page(2)].to_vec());
    let mut pdf = open(&cut, &Fonts::none()).unwrap();
    assert_eq!((pdf.pages(), pdf.pages_gap()), (4, Some(Gap::EndMissing)));
    assert_color(&mut pdf, 1, [0, 255, 0], "cut");
    for page in 2..4 {
        assert_lost(&mut pdf, page, true, "cut");
    }

    // The list of the pages is not there. The crate finds them by a search.
    let mut unlisted = whole.to_vec();
    let mark = b"/Type /Pages";
    let place = unlisted.windows(mark.len()).position(|part| part == mark);
    unlisted[place.unwrap() - 3] = b'(';
    let pdf = open(&Arc::new(unlisted), &Fonts::none()).unwrap();
    assert_eq!((pdf.pages(), pdf.pages_gap()), (4, Some(Gap::Damaged)));

    // The place of the list of objects is wrong. All pages are found, as many as there should be.
    let mut moved = whole.to_vec();
    let mark = b"startxref\n";
    let place = moved
        .windows(mark.len())
        .rposition(|part| part == mark)
        .unwrap();
    moved[place + mark.len()] = b'9';
    let pdf = open(&Arc::new(moved), &Fonts::none()).unwrap();
    assert_eq!((pdf.pages(), pdf.pages_gap()), (4, None));
}

#[test]
fn a_page_that_asks_for_too_much_ends_with_an_error() {
    const FLATE: &str = "/Filter /FlateDecode";
    const TWICE: &str = "/Filter [/FlateDecode /FlateDecode]";
    const GROUP: &str = "/Type /XObject /Subtype /Form /BBox [0 0 400 400] \
                         /Group << /S /Transparency /CS /DeviceGray >>";
    const IMAGE: &str = "/Type /XObject /Subtype /Image /ColorSpace /DeviceGray \
                         /BitsPerComponent 8";
    const CELL: &str = "/PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 400 400] \
                        /XStep 0.1 /YStep 0.1 /Resources << >>";
    let spaces = deflated(&vec![b' '; (64 << 20) + 1]);
    let cases = [
        ("contents", page_with(stream(FLATE, &spaces), "", &[])),
        (
            "contents compressed twice",
            page_with(stream(TWICE, &deflated(&spaces)), "", &[]),
        ),
        (
            "the text of one operator",
            page_with_operators(&format!("BT ({}) Tj ET", "a".repeat(2 << 20)), "", &[]),
        ),
        (
            "fills",
            page_with_operators(&"0 0 400 400 re f ".repeat(200_000), "", &[]),
        ),
        (
            "lines",
            page_with_operators(&"0 0 m 400 400 l S ".repeat(200_000), "", &[]),
        ),
        (
            "dashes",
            page_with_operators("[0.2] 0 d 0 200 m 1000000000 200 l S", "", &[]),
        ),
        (
            "groups",
            page_with_operators(
                &"/X Do ".repeat(300_000),
                "/XObject << /X 5 0 R >>",
                &[stream(GROUP, b"0 0 4 4 re f")],
            ),
        ),
        (
            "forms that draw each other",
            page_with_operators(
                "/X Do",
                "/XObject << /X 5 0 R >>",
                &(6..36)
                    .map(|next| {
                        let resources =
                            format!("{GROUP} /Resources << /XObject << /X {next} 0 R >> >>");
                        stream(&resources, b"0 0 400 400 re f /X Do /X Do")
                    })
                    .collect::<Vec<_>>(),
            ),
        ),
        (
            "copies of a pattern cell",
            page_with_operators(
                "/Pattern cs /P scn 0 0 400 400 re f",
                "/Pattern << /P 5 0 R >>",
                &[stream(CELL, b"0 0 400 400 re f")],
            ),
        ),
        (
            "images",
            page_with_image(
                "/Width 4096 /Height 4096 /ColorSpace /DeviceGray /BitsPerComponent 1 /Filter /FlateDecode",
                &deflated(&vec![0; 2 << 20]),
                500,
            ),
        ),
        (
            "masks that are larger than their image",
            page_with_operators(
                &"q 400 0 0 400 0 0 cm /I Do Q ".repeat(300),
                "/XObject << /I 5 0 R >>",
                &[
                    stream(&format!("{IMAGE} /Width 1 /Height 1 /SMask 6 0 R"), &[0]),
                    stream(
                        &format!("{IMAGE} /Width 1000 /Height 1000 {FLATE}"),
                        &deflated(&vec![0; 1_000_000]),
                    ),
                ],
            ),
        ),
    ];
    for (name, pdf) in cases {
        let kind = limit(draw(&pdf).expect_err(name));
        assert!(
            matches!(kind, LimitKind::WorkBytes | LimitKind::WorkTime),
            "{name}: {kind:?}"
        );
    }
}

#[test]
fn a_damaged_or_deeply_nested_pdf_does_not_stop_the_program() {
    let good = four_page_pdf();
    for end in (0..good.len()).step_by(13) {
        let _ = draw(&Arc::new(good[..end].to_vec()));
        let mut changed = good.to_vec();
        changed[end] ^= 0x15;
        let _ = draw(&Arc::new(changed));
    }

    for operators in ["[", "<</A", "q ", "/A BMC ", "BT ", "0 0 9 9 re W n "] {
        let _ = draw(&page_with_operators(&operators.repeat(100_000), "", &[]));
    }
    let mut tree = vec!["<< /Type /Catalog /Pages 2 0 R >>".to_owned()];
    for next in 3..20_000 {
        tree.push(format!("<< /Type /Pages /Count 1 /Kids [{next} 0 R] >>"));
    }
    let _ = draw(&pdf_with_objects(&tree));
}

#[test]
fn the_work_ends_after_a_stop_and_at_its_deadline() {
    let time = Duration::from_millis(100);
    let error = |pdf: &Arc<Vec<u8>>, stop: &Stop| {
        let started = Instant::now();
        let limits = Limits::default();
        let error = PdfFile::from_bytes(Arc::clone(pdf), &limits, &Fonts::none(), stop)
            .and_then(|mut pdf| pdf.draw(&request(0), stop))
            .unwrap_err();
        assert!(started.elapsed() < Duration::from_secs(2));
        error
    };
    let stopped = |pdf: Arc<Vec<u8>>| {
        let stop = Stop::new();
        let caller = stop.clone();
        let sleeper = std::thread::spawn(move || {
            std::thread::sleep(time);
            caller.stop();
        });
        assert!(matches!(error(&pdf, &stop), Error::Stopped));
        sleeper.join().unwrap();
        let stop = Stop::new().with_time_limit(time);
        assert!(matches!(error(&pdf, &stop), Error::OutOfTime));
        // The flag of the caller is not touched when the time is over.
        assert!(!stop.flag().load(std::sync::atomic::Ordering::Relaxed));
    };

    // Each level of the page tree has the next one twice. The last one is empty.
    let mut tree = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        "<< /Type /Pages /Kids 3 0 R >>".to_owned(),
    ];
    for next in 4..60 {
        let node = format!("<< /Type /Pages /Kids {next} 0 R >>");
        tree.push(format!("[{node} {node}]"));
    }
    tree.push("[]".to_owned());
    stopped(pdf_with_objects(&tree));

    // The end of the image could be at each of these places.
    let mut contents = b"BI /W 1 /H 1 /BPC 8 /CS /G ID ".to_vec();
    contents.extend(b"EI \xFF".repeat(2_000_000));
    let contents = stream("/Filter /FlateDecode", &deflated(&contents));
    stopped(page_with(contents, "", &[]));
}

#[test]
fn a_pdf_has_at_most_ten_thousand_pages() {
    let with_pages = |count| {
        let kids = "<< /Type /Page /MediaBox [0 0 9 9] >>".repeat(count);
        pdf_with_objects(&[
            "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
            format!("<< /Type /Pages /Count {count} /Kids [{kids}] >>"),
        ])
    };
    let pdf = open(&with_pages(10_000), &Fonts::none()).unwrap();
    assert_eq!(pdf.pages(), 10_000);
    // Also if the caller allows more.
    for limits in [Limits::default(), Limits::none()] {
        let error = PdfFile::from_bytes(with_pages(10_001), &limits, &Fonts::none(), &Stop::new());
        let Err(Error::Limit {
            kind: LimitKind::Frames,
            most: 10_000,
            needed: None,
        }) = error
        else {
            panic!("{error:?}");
        };
    }
}

#[test]
fn a_page_unit_makes_the_page_larger() {
    let pdf = pdf_with_objects(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_vec(),
        b"<< /Type /Page /MediaBox [0 0 40 60] /UserUnit 5 /Contents 4 0 R >>".to_vec(),
        stream("", b"1 0 0 rg 0 0 40 30 re f"),
    ]);
    let raster = draw(&pdf).unwrap();
    assert_eq!(size(&raster), (400, 600));
    assert_eq!(rgb(&raster)[299 * 400], WHITE);
    assert_eq!(rgb(&raster)[300 * 400], RED);
}

#[test]
fn annotations_are_not_drawn_and_are_named() {
    let page = |annotations: &str| {
        let page = format!("<< /Type /Page /MediaBox [0 0 40 60] /Annots [{annotations}] >>");
        let pdf = pdf_with_objects(&[
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_vec(),
            page.into_bytes(),
            stream(
                "/Type /XObject /Subtype /Form /BBox [0 0 40 60]",
                b"1 0 0 rg 0 0 40 60 re f",
            ),
        ]);
        let picture = draw(&pdf).unwrap();
        assert!(is_blank(&picture));
        picture.not_shown
    };
    let stamp = "<< /Type /Annot /Subtype /Stamp /F 4 /Rect [0 0 40 60] /AP << /N 4 0 R >> >>";
    let count = |count| vec![NotShown::Annotations { count }];
    assert_eq!(page(stamp), count(1));
    assert_eq!(page(&format!("{stamp} {stamp}")), count(2));
    // Nobody sees a hidden stamp, one that is only for paper, one without a size, a closed window of a
    // note, or a picture that draws nothing.
    let hidden = stamp.replace("/F 4", "/F 2") + &stamp.replace("/F 4", "/F 32");
    let point = stamp.replace("[0 0 40 60]", "[9 9 9 9]");
    let window = stamp.replace("/Stamp", "/Popup");
    assert_eq!(page(&format!("{hidden} {point} {window}")), []);
}

/// Other programs draw many annotations by themselves if the file has no picture of them.
#[test]
fn annotations_without_a_picture_count_if_a_person_would_see_them() {
    let missing = |entries: &str| {
        let place = match entries.contains("/Rect") {
            true => "",
            false => "/Rect [0 0 40 60]",
        };
        let page = format!(
            "<< /Type /Page /MediaBox [0 0 40 60] \
             /Annots [<< /Type /Annot {place} {entries} >>] >>"
        );
        let field = "<< /FT /Tx /V (value) /Kids [] >>";
        let form = |contents: &str| {
            let resources = "/Resources << /XObject << /Empty 5 0 R /Full 6 0 R /Own 7 0 R >> >>";
            stream(
                &format!("/Type /XObject /Subtype /Form /BBox [0 0 9 9] {resources}"),
                contents.as_bytes(),
            )
        };
        let pdf = pdf_with_objects(&[
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_vec(),
            page.into_bytes(),
            field.into(),
            form("/Tx BMC q BT /F 9 Tf (  ) Tj ET Q EMC"),
            form("/Tx BMC BT /F 9 Tf [(a) 5 (b)] TJ ET EMC"),
            form("/Empty Do /Own Do"),
            form("/Empty Do /Own Do /Full Do"),
        ]);
        let picture = draw(&pdf).unwrap();
        assert!(is_blank(&picture), "{entries}");
        match picture.not_shown[..] {
            [] => false,
            [NotShown::Annotations { count: 1 }] => true,
            ref other => panic!("{entries}: {other:?}"),
        }
    };
    for entries in [
        "/Subtype /Highlight /QuadPoints [0 9 9 9 0 0 9 0]",
        "/Subtype /FreeText /Contents (text) /DA (/F 9 Tf)",
        "/Subtype /Line /L [0 0 9 9]",
        "/Subtype /Text /Contents (a note)",
        // The icon of a note has a size of its own.
        "/Rect [9 9 9 9] /Subtype /Text",
        "/Rect [9 9 9 9] /Subtype /Line /L [0 0 9 9]",
        "/Subtype /Link",
        "/Subtype /Link /Border [0 0 1] /C [1 0 0]",
        "/Subtype /Link /BS << /W 2 >> /Border [0 0 0]",
        "/Subtype /Widget /FT /Tx /V (value)",
        "/Subtype /Widget /Parent 4 0 R",
        "/Subtype /Widget /FT /Ch /V [(one) (two)]",
        "/Subtype /Widget /FT /Btn /AS /On",
        "/Subtype /Widget /FT /Btn /MK << /CA (Send) >>",
        "/Subtype /Widget /FT /Tx /MK << /BC [0] >>",
        // These have a picture with something in it.
        "/Subtype /Widget /FT /Tx /AP << /N 6 0 R >>",
        "/Subtype /Widget /FT /Btn /AS /On /AP << /N << /On 6 0 R /Off 5 0 R >> >>",
        "/Subtype /Widget /FT /Tx /AP << /N 8 0 R >>",
    ] {
        assert!(missing(entries), "{entries}");
    }
    for entries in [
        "/Subtype /Highlight /F 2",
        "/Rect [9 9 9 9] /Subtype /Widget /FT /Tx /V (value)",
        "/Subtype /Popup /Open false",
        "/Subtype /Link /Border [0 0 0]",
        "/Subtype /Link /BS << /W 0 >>",
        "/Subtype /Link /C []",
        "/Subtype /Screen",
        "/Subtype /Widget /FT /Tx",
        "/Subtype /Widget /FT /Tx /V ()",
        "/Subtype /Widget /FT /Btn /AS /Off",
        "/Subtype /Widget /FT /Btn /V /Off",
        "/Subtype /Widget /FT /Sig /V << /Type /Sig >>",
        "/Subtype /Widget /FT /Tx /MK << /R 90 /BC [] >>",
        // These have a picture, and it is empty.
        "/Subtype /Widget /FT /Tx /AP << /N 5 0 R >>",
        "/Subtype /Widget /FT /Btn /AS /Off /AP << /N << /On 6 0 R /Off 5 0 R >> >>",
        "/Subtype /Widget /FT /Btn /AS /Off /AP << /N << /On 6 0 R >> >>",
        "/Subtype /Widget /FT /Tx /AP << /N 7 0 R >>",
    ] {
        assert!(!missing(entries), "{entries}");
    }
}

/// A page with one annotation, whose picture is the object 4. `others` start at number 5.
fn page_with_picture(picture: Vec<u8>, others: &[Vec<u8>], count: usize) -> Arc<Vec<u8>> {
    let field = "<< /Type /Annot /Subtype /Widget /Rect [0 0 40 60] /AP << /N 4 0 R >> >>";
    let page = format!(
        "<< /Type /Page /MediaBox [0 0 40 60] /Annots [{}] >>",
        field.repeat(count)
    );
    let mut objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_vec(),
        page.into_bytes(),
        picture,
    ];
    objects.extend_from_slice(others);
    pdf_with_objects(&objects)
}

/// The picture of an annotation is not drawn, so a hostile one must not cost the page.
#[test]
fn a_page_is_drawn_whatever_its_annotations_have() {
    const FORM: &str = "/Type /XObject /Subtype /Form /BBox [0 0 9 9]";
    let started = Instant::now();
    // Over the limit of a stream. Nobody knows what is in it.
    let entries = format!("{FORM} /Filter /FlateDecode");
    let bomb = stream(&entries, &deflated(&vec![b' '; (64 << 20) + 1]));
    let picture = draw(&page_with_picture(bomb, &[], 2)).unwrap();
    assert_eq!(picture.not_shown, [NotShown::Annotations { count: 2 }]);

    // Many annotations with one large picture, which is empty.
    let large = stream(&entries, &deflated(&b"q Q ".repeat(4 << 20)));
    let picture = draw(&page_with_picture(large, &[], 5000)).unwrap();
    assert_eq!(picture.not_shown, []);

    // A long chain of forms, and one that has itself inside.
    let inner = |next: usize| {
        let resources = format!("{FORM} /Resources << /XObject << /X {next} 0 R >> >>");
        stream(&resources, b"/X Do")
    };
    let chain: Vec<_> = (6..100_000).map(inner).collect();
    for others in [&chain[..], &[]] {
        let first = inner(if others.is_empty() { 4 } else { 5 });
        let picture = draw(&page_with_picture(first, others, 1)).unwrap();
        assert_eq!(picture.not_shown, []);
    }
    assert!(started.elapsed() < Duration::from_secs(30));
}

#[test]
fn an_encrypted_pdf_opens_only_without_a_password() {
    const OWNER: &str = "2055c756c72e1ad702608e8196acad447ad32d17cff583235f6dd15fed7dab67";
    let bytes = |hex: &str| {
        (0..hex.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap())
            .collect::<Vec<_>>()
    };
    let encrypted = |handler: &str, user: &str, contents: &str| {
        let mut pdf = pdf_with_objects(&[
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_vec(),
            b"<< /Type /Page /MediaBox [0 0 40 60] /Contents 4 0 R >>".to_vec(),
            stream("", &bytes(contents)),
            format!("<< /Filter /Standard {handler} /P -4 /O <{OWNER}> /U <{user}> >>")
                .into_bytes(),
        ])
        .to_vec();
        let trailer = pdf.windows(5).rposition(|text| text == b"/Root").unwrap();
        let id = b"/Encrypt 5 0 R /ID [(0123456789abcdef) (0123456789abcdef)] ";
        pdf.splice(trailer..trailer, id.iter().copied());
        draw(&Arc::new(pdf))
    };

    let open = encrypted(
        "/V 1 /R 2",
        "a64e367000e34d42af67b3be5c91f5f87f252a369c6a874ea40a79129903a526",
        "80c4f1d260c0f3d76f3a247bde1096f3dd29e66b9133cc4b",
    );
    let with_password = encrypted(
        "/V 1 /R 2",
        "c862c99b5925110c4f69d50f873d61f8461556883a9ed53f8924ea991033998e",
        "0a990d79ea1970a42a67921d7eb83812eba046ade26f5a50",
    );
    // The pages are not encrypted. The password is for the attachments only.
    let drawing = b"1 0 0 rg 0 0 40 60 re f\n".map(|byte| format!("{byte:02x}"));
    let attachments = encrypted(
        "/V 4 /R 4 /Length 128 /CF << /StdCF << /CFM /AESV2 >> >> /StmF /Identity /StrF /Identity /EFF /StdCF",
        &"00".repeat(32),
        &drawing.concat(),
    );
    if cfg!(feature = "encryption") {
        assert_eq!(at(&open.unwrap(), 0, 0), RED);
        assert_eq!(at(&attachments.unwrap(), 0, 0), RED);
        let error = with_password.unwrap_err();
        assert!(matches!(error, Error::PasswordNeeded), "{error:?}");
    } else {
        for error in [open, attachments, with_password].map(Result::unwrap_err) {
            assert!(matches!(error, Error::NotSupported { .. }), "{error:?}");
        }
    }
}

/// Files with a changed byte or without their end give a result or an error, in little time.
#[test]
fn a_changed_or_cut_file_never_ends_the_program() {
    let text = "BT /F 40 Tf 10 200 Td (Text) Tj ET /P gs 0 0 9 9 re W n 9 0 0 9 0 0 cm /I Do";
    let page = page_with_operators(
        text,
        "/Font << /F << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> \
         /XObject << /I 5 0 R >> /ExtGState << /P << /ca 0.5 /BM /Multiply >> >>",
        &[stream(
            "/Type /XObject /Subtype /Image /Width 8 /Height 8 /ColorSpace /DeviceGray \
             /BitsPerComponent 8 /Filter /FlateDecode",
            &deflated(&[90; 64]),
        )],
    );
    let mut limits = Limits::default();
    limits.pixels = 200 * 200;
    let started = Instant::now();
    let mut drawn = 0;
    let mut try_to_draw = |bytes: Vec<u8>| {
        let stop = Stop::new().with_time_limit(Duration::from_secs(5));
        let picture = PdfFile::from_bytes(Arc::new(bytes), &limits, &Fonts::none(), &stop)
            .and_then(|mut pdf| pdf.draw(&Request::within(0, 200), &stop));
        match picture {
            Ok(_) => drawn += 1,
            Err(Error::OutOfTime | Error::Stopped | Error::Read(_)) => panic!("it took too long"),
            Err(_) => {}
        }
    };
    for place in 0..page.len() {
        let mut changed = page.to_vec();
        changed[place] ^= 1 << (place % 8);
        try_to_draw(changed);
        try_to_draw(page[..place].to_vec());
    }
    assert!(drawn > page.len() / 2, "{drawn} of {}", page.len() * 2);
    assert!(started.elapsed() < Duration::from_secs(120));
}

/// An older version of the library that draws lines never came to an end here.
#[test]
fn a_dash_can_have_a_negative_length() {
    let page = page_with_operators(
        "9 w [-3 2] 0 d 0 200 m 400 200 l S [-100 100.0001] 0 d 0 100 m 400 100 l S",
        "",
        &[],
    );
    let started = Instant::now();
    assert!(draw(&page).is_ok());
    assert!(started.elapsed() < Duration::from_secs(5));
}

/// Each pattern draws with the next one, and the renderer goes down 50 levels. A thread of a program
/// can have a small stack, and a stack that is too small ends the whole program.
#[test]
fn patterns_inside_of_each_other_need_no_large_stack_of_the_caller() {
    let patterns: Vec<_> = (6..70)
        .map(|next| {
            stream(
                &format!(
                    "/PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 9 9] /XStep 9 /YStep 9 \
                     /Resources << /Pattern << /P {next} 0 R >> >>"
                ),
                b"1 0 0 rg 0 0 4 4 re f /Pattern cs /P scn 4 4 5 5 re f",
            )
        })
        .collect();
    let page = page_with_operators(
        "/Pattern cs /P scn 0 0 90 90 re f",
        "/Pattern << /P 5 0 R >>",
        &patterns,
    );
    let small = std::thread::Builder::new().stack_size(128 << 10);
    let picture = small.spawn(move || draw(&page).unwrap()).unwrap();
    assert!(!is_blank(&picture.join().unwrap()));
}
