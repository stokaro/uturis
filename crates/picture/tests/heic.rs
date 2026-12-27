#![cfg(feature = "heic")]
use uturis_base::{Error, Limits, Stop};
use uturis_picture::{Format, PictureFile, Request};
const PAGE: &[u8] = include_bytes!("heic/page.heic");
#[test]
fn same_samples_as_depaper() {
    for data in [PAGE, include_bytes!("heic/photo-profile.heic")] {
        let stop = Stop::new();
        let mut file = PictureFile::from_bytes(data, None, &Limits::default(), &stop).unwrap();
        let info = file.info(0, &stop).unwrap();
        assert_eq!(info.format, Format::Heic);
        let original = craft_heif::decode(data, &Default::default()).unwrap();
        assert_eq!(info.upright_size(), (original.width, original.height));
        let picture = file.decode(&Request::full(), &stop).unwrap();
        let expected: Vec<_> = original
            .data
            .chunks_exact(if original.has_alpha { 4 } else { 3 })
            .flat_map(|p| {
                [
                    p[0] >> 8,
                    p[1] >> 8,
                    p[2] >> 8,
                    p.get(3).copied().unwrap_or(u16::MAX) >> 8,
                ]
                .map(|s| s as u8)
            })
            .collect();
        assert!(picture.pixels.into_rgba() == expected);
        let small = file.decode(&Request::within(32), &stop).unwrap();
        assert_eq!(small.width.max(small.height), 32);
    }
}
#[test]
fn rejects_damage_unsupported_colors_and_excess_pixels() {
    let stop = Stop::new();
    let decode = |data: &[u8], limits: &Limits| {
        PictureFile::from_bytes(data, None, limits, &stop)?.decode(&Request::full(), &stop)
    };
    let limits = Limits::default();
    assert!(matches!(
        decode(include_bytes!("heic/colors-422.heic"), &limits),
        Err(Error::NotSupported { .. })
    ));
    assert!(decode(&PAGE[..60], &limits).is_err());
    let mut tiny = limits;
    tiny.pixels = 10;
    assert!(matches!(decode(PAGE, &tiny), Err(Error::Limit { .. })));
    stop.stop();
    assert!(matches!(decode(PAGE, &limits), Err(Error::Stopped)));
}
