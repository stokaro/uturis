//! Fixed rounds run under the normal workspace CI test command.
use std::{sync::LazyLock, time::Duration};
use uturis_base::{Limits, Stop};
use uturis_fixtures::{File, changed, files};

fn check(file: &File, bytes: Vec<u8>) {
    let stop = Stop::new().with_time_limit(Duration::from_secs(2));
    let mut limits = Limits::default();
    limits.decoder_bytes = 2 << 20;
    limits.frames = 16;
    limits.pixels = 512 * 512;
    if let Some(format) = file.picture {
        use uturis_picture::{PictureFile, Request};
        if let Ok(mut image) = PictureFile::from_bytes(&bytes, Some(format), &limits, &stop) {
            let _ = image.decode(&Request::within(128).with_gaps(), &stop);
        }
    } else {
        let ext = file.name.rsplit_once('.').unwrap().1;
        match ext {
            "pdf" => {
                use uturis_pdf::{Fonts, PdfFile, Request};
                if let Ok(mut doc) =
                    PdfFile::from_bytes(std::sync::Arc::new(bytes), &limits, &Fonts::none(), &stop)
                {
                    for i in 0..doc.pages() {
                        let _ = doc.draw(&Request::within(i, 128), &stop);
                    }
                }
            }
            "eml" | "rtf" => {} // Await the office reader.
            _ => {
                let _ = uturis_text::preview(bytes.as_slice(), ext, &limits, &stop);
            }
        }
    }
}

static SEEDS: LazyLock<Vec<File>> = LazyLock::new(files);

fn exercise(accept: impl Fn(&File) -> bool) {
    let mut count = 0;
    for file in SEEDS.iter().filter(|f| accept(f)) {
        count += 1;
        assert!(!file.purpose.is_empty());
        for round in 0..16 {
            eprintln!("{} round {round}", file.name);
            check(file, changed(file, round));
        }
    }

    assert!(count > 0);
}

#[test]
fn changed_pictures() {
    exercise(|file| file.picture.is_some());
}
#[test]
fn changed_pages() {
    exercise(|file| file.name.ends_with(".pdf"));
}
#[test]
fn changed_text() {
    exercise(|file| {
        file.picture.is_none()
            && ![".pdf", ".rtf", ".eml"]
                .iter()
                .any(|s| file.name.ends_with(s))
    });
}
