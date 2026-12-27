//! HEIF still pictures. Craft checks item references before the decoder follows them.
use crate::{Channels, Direction, Format, Info, Profile, Size, pixels, reduce::Alpha};
use heic_rs::{Rotation, Transform};
use image::{DynamicImage, ImageBuffer};
use std::io::Read;
use uturis_base::{Error, LimitKind, Limits, Result, Source};

fn read(source: &mut Source<'_>, limits: &Limits) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    let result = source
        .restart()
        .take(limits.input_bytes.saturating_add(1))
        .read_to_end(&mut data);
    source.settle_io(result)?;
    if data.len() as u64 > limits.input_bytes {
        return Err(pixels::limit(
            LimitKind::InputBytes,
            limits.input_bytes,
            data.len() as u64,
        ));
    }
    Ok(data)
}
fn error(e: craft_heif::Error, limits: &Limits) -> Error {
    match e {
        craft_heif::Error::Unsupported(reason) => Error::not_supported(reason),
        craft_heif::Error::Malformed(reason) => Error::damaged(reason),
        craft_heif::Error::Limit(_) => Error::Limit {
            kind: LimitKind::DecoderBytes,
            most: limits.decoder_bytes,
            needed: None,
        },
    }
}
fn direction(transforms: &[Transform]) -> Direction {
    // Keep a clockwise turn followed by a horizontal reflection, in that order.
    let mut turns = 0;
    let mut reflected = false;
    for transform in transforms {
        match transform {
            Transform::Crop(_) => {}
            Transform::Mirror(axis) => {
                reflected = !reflected;
                if *axis == heic_rs::Mirror::TopBottom {
                    turns += 2;
                }
            }
            Transform::Rotate(angle) => {
                let ccw = match angle {
                    Rotation::None => 0,
                    Rotation::Ccw90 => 1,
                    Rotation::Ccw180 => 2,
                    Rotation::Ccw270 => 3,
                };
                turns += if reflected { ccw } else { 4 - ccw };
            }
        }
        turns %= 4;
    }
    use Direction::{Flip, Mirror, Turn90, Turn90Mirror, Turn180, Turn270, Turn270Mirror, Upright};
    if reflected {
        [Mirror, Turn90Mirror, Flip, Turn270Mirror][turns]
    } else {
        [Upright, Turn90, Turn180, Turn270][turns]
    }
}
pub(super) fn info(source: &mut Source<'_>, limits: &Limits) -> Result<Info> {
    let data = read(source, limits)?;
    let head = craft_heif::probe(&data).map_err(|e| error(e, limits))?;
    let props = std::panic::catch_unwind(|| {
        let ctx = heic_rs::context::Context::open(&data)?;
        ctx.props(ctx.meta.primary)
    })
    .ok()
    .and_then(|r| r.ok())
    .ok_or_else(|| Error::damaged("HEIF properties"))?;
    let direction = direction(&props.transforms);
    let (width, height) = if direction.swaps_sides() {
        (head.height, head.width)
    } else {
        (head.width, head.height)
    };
    source.stop().check()?;
    Ok(Info {
        format: Format::Heic,
        width,
        height,
        frames: 1,
        direction,
        resolution: None,
        channels: Channels::Rgb,
        bits: head.bit_depth,
        profile: props.icc.map(|p| Profile::Icc(p.to_vec())),
        jpeg: None,
    })
}
pub(super) fn decode(
    source: &mut Source<'_>,
    size: Size,
    limits: &Limits,
) -> Result<pixels::Decoded> {
    let data = read(source, limits)?;
    let head = craft_heif::probe(&data).map_err(|e| error(e, limits))?;
    // Version 0.1.4 can silently return the wrong colors for these files.
    if heic_rs::probe(&data).is_ok_and(|info| info.chroma == heic_rs::ChromaFormat::Yuv422) {
        return Err(Error::not_supported("HEIC 4:2:2"));
    }
    pixels::check_result([head.width, head.height], size, limits)?;
    let options = craft_heif::Options {
        max_pixels: limits.pixels.min(limits.decoder_bytes / 8),
        ..Default::default()
    };
    source.stop().check()?;
    let small = match size {
        Size::Within(side) => {
            craft_heif::decode_thumbnail(&data, side, &options).unwrap_or_default()
        }
        Size::Full => None,
    };
    let decoded = if let Some(small) = small {
        small
    } else {
        pixels::check_whole([head.coded_width, head.coded_height], 8, limits)?;
        source.stop().check()?;
        craft_heif::decode(&data, &options).map_err(|e| error(e, limits))?
    };
    source.stop().check()?;
    let bytes = decoded
        .data
        .into_iter()
        .map(|sample| (sample >> 8) as u8)
        .collect();
    let image = if decoded.has_alpha {
        ImageBuffer::from_raw(decoded.width, decoded.height, bytes).map(DynamicImage::ImageRgba8)
    } else {
        ImageBuffer::from_raw(decoded.width, decoded.height, bytes).map(DynamicImage::ImageRgb8)
    }
    .ok_or_else(|| Error::damaged("HEIF pixel count"))?;
    Ok(pixels::Decoded {
        image,
        alpha: Alpha::Straight,
        direction: Direction::Upright,
        notes: pixels::depth(decoded.bit_depth),
    })
}
