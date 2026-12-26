//! Pictures that the crate `image` decodes whole.

use std::io::{BufReader, Read, Seek};

use image::codecs::{gif::GifDecoder, png::PngDecoder, tiff::TiffDecoder, webp::WebPDecoder};
use image::error::UnsupportedErrorKind;
use image::{
    AnimationDecoder, ColorType, DynamicImage, GrayAlphaImage, GrayImage, ImageDecoder, ImageError,
    ImageReader, RgbImage, RgbaImage,
};
use uturis_base::{Error, LimitKind, Limits, Result, Source, Stop};

use crate::info::{Channels, Direction, Info, Profile, Resolution};
use crate::pixels::{Decoded, allow_gap, check_result, check_whole, data_error, depth, filled};
use crate::reduce::Alpha;
use crate::{Format, Size, exif};

pub(crate) fn info(
    source: &mut Source<'_>,
    format: Format,
    frames: u32,
    limits: &Limits,
) -> Result<Info> {
    let head = source.head(Format::HEAD.max(BMP_HEAD))?;
    let info = read_info(source, format, frames, limits, &head);
    source.settle(info)
}

fn read_info(
    source: &mut Source<'_>,
    format: Format,
    frames: u32,
    limits: &Limits,
    head: &[u8],
) -> Result<Info> {
    let mut decoder = open(source, format, limits)?;
    let (width, height) = decoder.dimensions();
    let color = decoder.color_type();
    let icc = decoder.icc_profile().ok().flatten();
    let exif = decoder.exif_metadata().ok().flatten();
    let own = match format {
        Format::Exr | Format::Hdr => Some(Profile::LinearSrgb),
        Format::Qoi if head.get(13) == Some(&0) => Some(Profile::Srgb),
        Format::Qoi if head.get(13) == Some(&1) => Some(Profile::LinearSrgb),
        _ => None,
    };
    Ok(Info {
        format,
        width,
        height,
        frames,
        direction: Direction::from_chunk(exif.as_deref()),
        resolution: match format {
            Format::Bmp => bmp_resolution(head),
            _ => exif.as_deref().and_then(exif::resolution),
        },
        channels: if color.has_color() {
            Channels::Rgb
        } else {
            Channels::Gray
        },
        bits: channel_bits(color),
        profile: icc.map(Profile::Icc).or(own),
        jpeg: None,
    })
}

/// The bytes until the end of the resolution in a BMP file.
const BMP_HEAD: usize = 46;

fn bmp_resolution(head: &[u8]) -> Option<Resolution> {
    let number = |at: usize| {
        let bytes = head.get(at..at + 4)?.try_into().ok()?;
        Some(i32::from_le_bytes(bytes))
    };
    // The oldest kind of head has no resolution.
    if number(14)? < 40 {
        return None;
    }
    let (x, y) = (number(38)? as f32, number(42)? as f32);
    Resolution::new(x, y, Resolution::PER_METER)
}

fn channel_bits(color: ColorType) -> u8 {
    (color.bits_per_pixel() / u16::from(color.channel_count())) as u8
}

/// Decodes the first picture of a file, if it is within the limits.
pub(crate) fn decode(
    source: &mut Source<'_>,
    format: Format,
    size: Size,
    limits: &Limits,
) -> Result<Decoded> {
    let decoded = read(source, format, size, limits);
    source.settle(decoded)
}

fn read(source: &mut Source<'_>, format: Format, size: Size, limits: &Limits) -> Result<Decoded> {
    let stop = source.stop();
    let alpha = match format {
        Format::Exr => Alpha::Multiplied,
        _ => Alpha::Straight,
    };
    let decoder = open(source, format, limits)?;
    draw(decoder, format, alpha, size, limits, stop)
}

/// Decodes a page of a TIFF that has a form for this crate. The caller settles the result.
pub(crate) fn decode_tiff(
    page: impl Read + Seek,
    alpha: Alpha,
    size: Size,
    limits: &Limits,
    stop: &Stop,
) -> Result<Decoded> {
    let problem = |error| image_error(error, Format::Tiff, limits);
    let mut decoder = TiffDecoder::new(BufReader::new(page)).map_err(problem)?;
    decoder
        .set_limits(image_limits(limits, 1))
        .map_err(problem)?;
    draw(decoder, Format::Tiff, alpha, size, limits, stop)
}

fn draw(
    mut decoder: impl ImageDecoder,
    format: Format,
    alpha: Alpha,
    size: Size,
    limits: &Limits,
    stop: &Stop,
) -> Result<Decoded> {
    let problem = |error| image_error(error, format, limits);
    let (width, height) = decoder.dimensions();
    check_result([width, height], size, limits)?;
    check_whole([width, height], decoder.total_bytes(), limits)?;
    let direction = Direction::from_image(decoder.orientation().map_err(problem)?);
    let color = decoder.color_type();
    let notes = depth(channel_bits(color));
    if channel_bits(color) > 8 {
        return Ok(Decoded {
            image: DynamicImage::from_decoder(decoder).map_err(problem)?,
            alpha,
            direction,
            notes,
        });
    }
    // `from_decoder` does the same, but nothing can stop it while it fills the memory with zeros.
    let mut bytes = filled(0, decoder.total_bytes(), limits, stop)?;
    decoder.read_image(&mut bytes).map_err(problem)?;
    let image = match color {
        ColorType::L8 => GrayImage::from_raw(width, height, bytes).map(DynamicImage::from),
        ColorType::La8 => GrayAlphaImage::from_raw(width, height, bytes).map(DynamicImage::from),
        ColorType::Rgb8 => RgbImage::from_raw(width, height, bytes).map(DynamicImage::from),
        _ => RgbaImage::from_raw(width, height, bytes).map(DynamicImage::from),
    };
    Ok(Decoded {
        image: image.ok_or_else(|| Error::damaged("its size is not possible"))?,
        alpha,
        direction,
        notes,
    })
}

fn open<'a>(
    source: &'a mut Source<'_>,
    format: Format,
    limits: &Limits,
) -> Result<impl ImageDecoder + 'a> {
    let image_format = format
        .to_image()
        .ok_or_else(|| Error::not_supported(format!("{format:?} pictures")))?;
    let mut reader = ImageReader::with_format(source.restart(), image_format);
    reader.limits(image_limits(limits, 1));
    reader
        .into_decoder()
        .map_err(|error| image_error(error, format, limits))
}

/// Room for `pictures` whole ones, and a third more for the work of the decoder.
fn image_limits(limits: &Limits, pictures: u64) -> image::Limits {
    let whole = limits.decoder_bytes;
    let mut own = image::Limits::default();
    own.max_alloc = Some(whole.saturating_mul(pictures).saturating_add(whole / 3));
    own
}

/// Decodes one frame of an animation. The frames before it are decoded too, because each one
/// changes only a part of the picture.
pub(crate) fn frame(
    source: &mut Source<'_>,
    format: Format,
    index: u32,
    size: Size,
    limits: &Limits,
) -> Result<Decoded> {
    let frame = read_frame(source, format, index, size, limits);
    source.settle(frame)
}

fn read_frame(
    source: &mut Source<'_>,
    format: Format,
    index: u32,
    size: Size,
    limits: &Limits,
) -> Result<Decoded> {
    let problem = |error| image_error(error, format, limits);
    let stop = source.stop();
    // The frame, the one before it, and the changed part.
    let own = image_limits(limits, 3);
    let check = |(width, height): (u32, u32)| {
        check_result([width, height], size, limits)?;
        let bytes = u64::from(width) * u64::from(height) * 4;
        check_whole([width, height], bytes, limits)
    };
    let source = source.restart();
    let (mut frames, direction) = match format {
        Format::Gif => {
            let mut decoder = GifDecoder::new(source).map_err(problem)?;
            check(decoder.dimensions())?;
            decoder.set_limits(own).map_err(problem)?;
            (decoder.into_frames(), Direction::Upright)
        }
        Format::WebP => {
            let mut decoder = WebPDecoder::new(source).map_err(problem)?;
            check(decoder.dimensions())?;
            let orientation = decoder.orientation().map_err(problem)?;
            // Without a color, the decoder does not clear the frames that have to be cleared.
            decoder
                .set_background_color(image::Rgba([0; 4]))
                .map_err(problem)?;
            (decoder.into_frames(), Direction::from_image(orientation))
        }
        Format::Png => {
            let mut decoder = PngDecoder::with_limits(source, own).map_err(problem)?;
            check(decoder.dimensions())?;
            let orientation = decoder.orientation().map_err(problem)?;
            let decoder = decoder.apng().map_err(problem)?;
            (decoder.into_frames(), Direction::from_image(orientation))
        }
        _ => return Err(Error::not_supported("animations of this format")),
    };
    let missing = || Error::damaged(format!("frame {index} is missing"));
    for _ in 0..index {
        stop.check()?;
        frames.next().ok_or_else(missing)?.map_err(problem)?;
    }
    stop.check()?;
    let frame = frames.next().ok_or_else(missing)?.map_err(problem)?;
    Ok(Decoded {
        image: DynamicImage::ImageRgba8(frame.into_buffer()),
        alpha: Alpha::Straight,
        direction,
        notes: Vec::new(),
    })
}

/// Counts the frames of a GIF without decoding them, and says whether the list ends early.
pub(crate) fn gif_frames(source: &mut Source<'_>) -> Result<(u32, bool)> {
    let mut frames = 0;
    let result = count_gif_frames(source, &mut frames);
    let mut has_gap = false;
    if let Err(error) = source.settle(result) {
        // The decoder has the better message for a file without a frame.
        allow_gap(error, true)?;
        has_gap = true;
    }
    Ok((frames.max(1), has_gap))
}

fn count_gif_frames(source: &mut Source<'_>, frames: &mut u32) -> Result<()> {
    let problem = |error: gif::DecodingError| Error::damaged(error.to_string());
    let mut options = gif::DecodeOptions::new();
    options.skip_frame_decoding(true);
    let mut decoder = options.read_info(source.restart()).map_err(problem)?;
    while decoder.next_frame_info().map_err(problem)?.is_some() {
        *frames += 1;
    }
    Ok(())
}

/// Counts the frames of a WebP. The list of its parts has them.
pub(crate) fn webp_frames(source: &mut Source<'_>, size: u64) -> Result<(u32, bool)> {
    let decoder = image_webp::WebPDecoder::new(source.restart());
    let list = decoder.map(|decoder| (decoder.num_frames(), decoder.is_animated()));
    let list = list.map_err(|error| Error::damaged(error.to_string()));
    match source.settle(list) {
        Ok((frames, is_animated)) => {
            let head = source.head(8)?;
            let content = head.get(4..8).and_then(|bytes| bytes.try_into().ok());
            let content = content.map_or(0, u32::from_le_bytes);
            let is_short = is_animated && u64::from(content) + 8 > size;
            Ok((frames.max(1), is_short))
        }
        // The error comes again when the picture is asked for.
        Err(Error::Damaged { .. } | Error::EndMissing) => Ok((1, false)),
        Err(error) => Err(error),
    }
}

fn image_error(error: ImageError, format: Format, limits: &Limits) -> Error {
    // These heads are text, and the messages of the decoders repeat parts of it.
    let has_text = matches!(format, Format::Pnm | Format::Hdr | Format::Exr);
    match error {
        ImageError::Limits(_) => Error::Limit {
            kind: LimitKind::DecoderBytes,
            most: limits.decoder_bytes,
            needed: None,
        },
        ImageError::Unsupported(_) if has_text => {
            Error::not_supported(format!("this kind of {format:?}"))
        }
        ImageError::Unsupported(error) => Error::not_supported(match error.kind() {
            UnsupportedErrorKind::GenericFeature(what) => what,
            UnsupportedErrorKind::Color(kind) => format!("the colors {kind:?}"),
            _ => error.to_string(),
        }),
        ImageError::IoError(error) => data_error(&error),
        // The decoder says this for sides that are no multiple of 4, as other programs write them.
        ImageError::Parameter(_) if format == Format::Dds => {
            Error::not_supported("a DDS with this size")
        }
        _ if has_text => Error::damaged("a part of the file has a wrong form"),
        // The message without the name of the format before it.
        ImageError::Decoding(error) => Error::damaged(
            std::error::Error::source(&error)
                .map_or_else(|| error.to_string(), ToString::to_string),
        ),
        error => Error::damaged(error.to_string()),
    }
}
