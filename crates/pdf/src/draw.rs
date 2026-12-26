//! Draws one page, within limits of time and memory.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use hayro::hayro_interpret::util::TransformExt as _;
use hayro::hayro_interpret::{
    FontResolverFn, InterpreterSettings, InterpreterWarning, RenderContent,
};
use hayro::hayro_syntax::Pdf;
use hayro::hayro_syntax::object::dict::keys::{ANNOTS, AP, F, SUBTYPE, USER_UNIT};
use hayro::hayro_syntax::object::{Array, Dict, Name};
use hayro::hayro_syntax::page::Page;
use hayro::kurbo::Affine;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::vello_cpu::{Pixmap, RasterizerSettings, RenderContext, Resources, TargetInit};
use hayro::{RenderCache, RenderSettings};
use uturis_base::{Error, LimitKind, Limits, NotShown, Picture, Pixels, Result};

use crate::meter::measure;
use crate::{PageSize, Request};

const MAX_USER_UNIT: f32 = 75_000.0;
/// The renderer counts the pixels of a side with 16 bits.
const MAX_SIDE: u32 = u16::MAX as u32;

pub(crate) fn page(pdf: &Pdf, index: u32) -> Result<&Page<'_>> {
    let pages = pdf.pages();
    pages.get(index as usize).ok_or_else(|| Error::NoSuchPage {
        index,
        count: pages.len() as u32,
    })
}

pub(crate) fn page_size(page: &Page<'_>) -> Result<PageSize> {
    let (width, height) = page.render_dimensions();
    let (width, height) = (width * user_unit(page), height * user_unit(page));
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return Err(Error::damaged("the size of the page is not possible"));
    }
    Ok(PageSize { width, height })
}

/// The size of a unit of the page in points, which the renderer leaves out.
fn user_unit(page: &Page<'_>) -> f32 {
    page.raw()
        .get::<f32>(USER_UNIT)
        .filter(|unit| (1.0..=MAX_USER_UNIT).contains(unit))
        .unwrap_or(1.0)
}

/// The size of the result.
pub(crate) struct Plan {
    width: u16,
    height: u16,
    /// Pixels for each point.
    scale: f32,
}

impl Plan {
    /// Refuses a result that is over a limit, before anything is drawn.
    pub fn new(page: &Page<'_>, request: &Request, limits: &Limits) -> Result<Self> {
        let size = page_size(page)?;
        let longest = size.width.max(size.height);
        let side = request.longest_side.max(1);
        let scale = (side as f32 / longest).min(request.scale);
        // The smaller one of two numbers is never the one that is not a number.
        if request.scale.is_nan() || scale <= 0.0 {
            return Err(Error::not_supported("a page in this scale"));
        }
        // A side can be a little too long, because these numbers are not exact.
        let extent = |points: f32| (points * scale).ceil().clamp(1.0, side as f32) as u32;
        let (width, height) = (extent(size.width), extent(size.height));

        let limit = |kind, most: u64, needed: u64| {
            if needed > most {
                return Err(Error::Limit {
                    kind,
                    most,
                    needed: Some(needed),
                });
            }
            Ok(())
        };
        let most = limits.longest_side.min(MAX_SIDE);
        limit(
            LimitKind::LongestSide,
            most.into(),
            width.max(height).into(),
        )?;
        let pixels = u64::from(width) * u64::from(height);
        limit(LimitKind::Pixels, limits.pixels, pixels)?;
        limit(LimitKind::DecoderBytes, limits.decoder_bytes, pixels * 4)?;
        Ok(Self {
            width: width as u16,
            height: height as u16,
            scale,
        })
    }
}

pub(crate) fn draw(page: &Page<'_>, plan: &Plan, fonts: &FontResolverFn) -> Picture {
    let Plan {
        width,
        height,
        scale,
    } = *plan;
    let transform =
        Affine::scale(f64::from(scale * user_unit(page))) * page.initial_transform(true).to_kurbo();
    let failed = Arc::new(Failed::default());
    let warnings = Arc::clone(&failed);
    let settings = InterpreterSettings {
        render_content: RenderContent::PAGE,
        warning_sink: Arc::new(move |warning| warnings.add(warning)),
        font_resolver: Arc::clone(fonts),
        ..Default::default()
    };

    let characters = measure(page, width, height, transform, &settings);
    // The page is interpreted once more, with the same warnings.
    failed.reset();

    let mut context = RenderContext::new(width, height);
    hayro::render_into(
        page,
        &RenderCache::new(),
        &settings,
        &RenderSettings::default(),
        &mut context,
        transform,
    );
    context.flush();
    let mut pixmap = Pixmap::new(width, height);
    context.render_with(
        &mut pixmap,
        &mut Resources::default(),
        RasterizerSettings {
            target_init: TargetInit::Clear(WHITE),
            ..Default::default()
        },
    );
    drop(context);

    let mut not_shown = Vec::new();
    let mut note = |count, kind: fn(u32) -> NotShown| {
        if count > 0 {
            not_shown.push(kind(count));
        }
    };
    note(failed.images.load(Ordering::Relaxed), |count| {
        NotShown::Images { count }
    });
    note(characters, |count| NotShown::Characters { count });
    note(failed.fonts.load(Ordering::Relaxed), |count| {
        NotShown::Fonts { count }
    });
    note(annotations(page), |count| NotShown::Annotations { count });

    let pixels = Pixels::Rgb(opaque(pixmap.data_as_u8_slice()));
    Picture::new(width.into(), height.into(), pixels).with_not_shown(not_shown)
}

/// RGB out of RGBA. A page is drawn on white, so all of its pixels are opaque.
fn opaque(rgba: &[u8]) -> Vec<u8> {
    let mut rgb = vec![0; rgba.len() / 4 * 3];
    let places = rgb.as_chunks_mut::<3>().0.iter_mut();
    for (place, &[red, green, blue, _]) in places.zip(rgba.as_chunks::<4>().0) {
        *place = [red, green, blue];
    }
    rgb
}

/// How many parts of a page could not be read.
#[derive(Default)]
struct Failed {
    images: AtomicU32,
    fonts: AtomicU32,
}

impl Failed {
    fn add(&self, warning: InterpreterWarning) {
        let counter = match warning {
            InterpreterWarning::ImageDecodeFailure => &self.images,
            InterpreterWarning::UnsupportedFont => &self.fonts,
            // Annotations are not drawn, and are counted below.
            _ => return,
        };
        counter.fetch_add(1, Ordering::Relaxed);
    }

    fn reset(&self) {
        self.images.store(0, Ordering::Relaxed);
        self.fonts.store(0, Ordering::Relaxed);
    }
}

/// How many annotations a viewer would draw. A link has no look of its own.
fn annotations(page: &Page<'_>) -> u32 {
    const HIDDEN: u32 = 1 << 1;
    const NO_VIEW: u32 = 1 << 5;

    let Some(annotations) = page.raw().get::<Array<'_>>(ANNOTS) else {
        return 0;
    };
    let visible = annotations.filter_iter::<Dict<'_>>().filter(|annotation| {
        let flags = annotation.get::<u32>(F).unwrap_or(0);
        let is_popup = annotation.get::<Name<'_>>(SUBTYPE).as_deref() == Some(b"Popup".as_slice());
        flags & (HIDDEN | NO_VIEW) == 0 && !is_popup && annotation.contains_key(AP)
    });
    visible.count() as u32
}
