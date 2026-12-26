//! Reading the pages of a PDF document.

use crate::content::{TypedIter, UntypedIter};
use crate::limits::{self, Exceeded};
use crate::object::Array;
use crate::object::Dict;
use crate::object::Name;
use crate::object::Rect;
use crate::object::Stream;
use crate::object::array::ArrayIter;
use crate::object::dict::keys::*;
use crate::object::{MaybeRef, Object};
use crate::reader::ReaderContext;
use crate::sync::{FxHashSet, OnceLock};
use crate::transform::Transform;
use crate::util::FloatExt;
use crate::xref::XRef;
use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;
use core::ops::Deref;

#[derive(Debug, Clone)]
struct PagesContext<'a> {
    media_box: Option<Rect>,
    crop_box: Option<Rect>,
    rotate: Option<i32>,
    resources: Dict<'a>,
}

impl PagesContext<'_> {
    fn new() -> Self {
        Self {
            media_box: None,
            crop_box: None,
            rotate: None,
            resources: Dict::empty(),
        }
    }
}

/// A structure holding the pages of a PDF document.
pub struct Pages<'a> {
    pages: Vec<Page<'a>>,
    // Uturis: see `is_count_known`.
    is_count_known: bool,
    xref: &'a XRef,
}

impl<'a> Pages<'a> {
    pub(crate) fn new(
        pages_dict: &Dict<'a>,
        ctx: &ReaderContext<'a>,
        xref: &'a XRef,
    ) -> Option<Self> {
        let mut pages = vec![];
        let pages_ctx = PagesContext::new();
        let is_count_known = resolve_pages(pages_dict, &mut pages, pages_ctx, ctx)?;

        Some(Self {
            pages,
            is_count_known,
            xref,
        })
    }

    pub(crate) fn new_brute_force(ctx: &ReaderContext<'a>, xref: &'a XRef) -> Option<Self> {
        let mut pages = vec![];

        for object in xref.objects() {
            limits::check();
            if pages.len() > limits::MAX_PAGES {
                break;
            }
            if let Some(dict) = object.into_dict()
                && let Some(page) = Page::new(&dict, &PagesContext::new(), ctx, true)
            {
                pages.push(page);
            }
        }

        if pages.is_empty() {
            return None;
        }

        Some(Self {
            pages,
            is_count_known: false,
            xref,
        })
    }

    /// Uturis: whether the document has as many pages as this, and each one is at its place. If
    /// not, some are missing, and nobody knows how many or where.
    pub fn is_count_known(&self) -> bool {
        self.is_count_known
    }

    /// Return the xref table (of the document the pages belong to).
    pub fn xref(&self) -> &'a XRef {
        self.xref
    }
}

impl<'a> Deref for Pages<'a> {
    type Target = [Page<'a>];

    fn deref(&self) -> &Self::Target {
        &self.pages
    }
}

struct PageTreeFrame<'a> {
    kids: ArrayIter<'a>,
    ctx: PagesContext<'a>,
    // Uturis: the number of pages in the document, before those of this node.
    start: usize,
    // Uturis: the places of the kids that can't be read. Each one is a page or a node with pages.
    broken: Vec<usize>,
    // Uturis: how many pages the node says that it has.
    count: Option<usize>,
}

impl<'a> PageTreeFrame<'a> {
    fn new(dict: &Dict<'a>, mut ctx: PagesContext<'a>, start: usize) -> Option<Self> {
        ctx.media_box = dict.get::<Rect>(MEDIA_BOX).or(ctx.media_box);
        ctx.crop_box = dict.get::<Rect>(CROP_BOX).or(ctx.crop_box);
        ctx.rotate = dict.get::<i32>(ROTATE).or(ctx.rotate);
        if let Some(resources) = dict.get::<Dict<'a>>(RESOURCES) {
            ctx.resources = resources;
        }

        Some(Self {
            kids: dict.get::<Array<'a>>(KIDS)?.raw_iter(),
            ctx,
            start,
            broken: vec![],
            count: page_count(dict),
        })
    }

    /// Uturis: keeps a place for a kid that can't be read.
    fn add_broken(&mut self, entries: &mut Vec<Page<'a>>, reader_ctx: &ReaderContext<'a>) {
        self.broken.push(entries.len());
        entries.push(Page::broken(&self.ctx, reader_ctx));
    }

    /// Uturis: gives the pages that can't be read their places, by the count of the node. Such a
    /// kid can be a node with many pages, or no page at all. Returns whether the number of pages in
    /// this node is known then.
    fn close(self, entries: &mut Vec<Page<'a>>, reader_ctx: &ReaderContext<'a>) -> bool {
        let found = entries.len() - self.start;
        let Some(count) = self.count else {
            return self.broken.is_empty();
        };

        if count == found {
            return true;
        }
        if count + self.broken.len() == found {
            let mut place = 0;
            entries.retain(|_| {
                place += 1;
                self.broken.binary_search(&(place - 1)).is_err()
            });
            return true;
        }
        if count < found {
            // The number is wrong, and no page is lost.
            return self.broken.is_empty();
        }

        // With several of them, nobody knows which one has more than one page.
        let place = match self.broken[..] {
            [place] => place,
            [] if found == 0 => self.start,
            _ => return false,
        };
        let missing = (found..count).map(|_| Page::broken(&self.ctx, reader_ctx));
        entries.splice(place..place, missing);
        true
    }
}

/// Uturis: the pages that a node of the page tree says that it has.
fn page_count(dict: &Dict<'_>) -> Option<usize> {
    let count = dict.get::<i32>(COUNT)?;
    usize::try_from(count)
        .ok()
        .filter(|count| *count <= limits::MAX_PAGES)
}

/// Uturis: a kid that can't be read keeps a place. Returns whether the document has as many pages
/// as `entries`.
fn resolve_pages<'a>(
    pages_dict: &Dict<'a>,
    entries: &mut Vec<Page<'a>>,
    ctx: PagesContext<'a>,
    reader_ctx: &ReaderContext<'a>,
) -> Option<bool> {
    let mut visited = FxHashSet::default();
    // Uturis: a page that is listed twice is there twice. Only nodes can lead back to themselves.
    let mut leaves = FxHashSet::default();

    if let Some(id) = pages_dict.obj_id() {
        visited.insert(id);
    }

    let mut stack = vec![PageTreeFrame::new(pages_dict, ctx, 0)?];
    let mut has_unknown = false;

    while let Some(frame) = stack.last_mut() {
        limits::check();
        if entries.len() > limits::MAX_PAGES {
            break;
        }

        let Some(kid) = frame.kids.next() else {
            if frame.kids.is_cut() {
                frame.add_broken(entries, reader_ctx);
            }
            if let Some(frame) = stack.pop() {
                has_unknown |= !frame.close(entries, reader_ctx);
            }

            continue;
        };

        let dict = match kid {
            MaybeRef::Ref(id) => {
                if !visited.insert(id.into()) && !leaves.contains(&id.into()) {
                    continue;
                }

                reader_ctx
                    .xref()
                    .get_with::<Dict<'a>>(id.into(), reader_ctx)
            }
            MaybeRef::NotRef(object) => object.into_dict(),
        };

        let Some(dict) = dict else {
            frame.add_broken(entries, reader_ctx);
            continue;
        };

        match dict.get::<Name<'_>>(TYPE).as_deref() {
            Some(PAGES) => {
                if let Some(child) = PageTreeFrame::new(&dict, frame.ctx.clone(), entries.len()) {
                    stack.push(child);
                } else if let Some(count) = page_count(&dict) {
                    entries.extend((0..count).map(|_| Page::broken(&frame.ctx, reader_ctx)));
                } else {
                    frame.add_broken(entries, reader_ctx);
                }
            }
            // Lenient: treat a missing or unknown `Type` as a page (corpus 0083781).
            _ => {
                if let Some(page) = Page::new(&dict, &frame.ctx, reader_ctx, false) {
                    entries.push(page);
                }
                leaves.extend(dict.obj_id());
            }
        }
    }

    let is_count_known = match page_count(pages_dict) {
        // A document with more pages than it says has lost none.
        Some(count) if count < entries.len() => entries.iter().all(|page| !page.is_broken),
        Some(count) => count == entries.len(),
        // Without the number, all kids that can be read are all pages. A wrong one says nothing.
        None => !has_unknown && !pages_dict.contains_key(COUNT),
    };
    Some(is_count_known)
}

/// The rotation of the page.
#[derive(Debug, Copy, Clone)]
pub enum Rotation {
    /// No rotation.
    None,
    /// A rotation of 90 degrees.
    Horizontal,
    /// A rotation of 180 degrees.
    Flipped,
    /// A rotation of 270 degrees.
    FlippedHorizontal,
}

fn has_area(rect: &Rect) -> bool {
    let is_side = |length: f64| length > 0.0 && !(length as f32).is_nearly_zero();
    is_side(rect.width()) && is_side(rect.height())
}

/// A PDF page.
pub struct Page<'a> {
    inner: Dict<'a>,
    media_box: Rect,
    crop_box: Rect,
    rotation: Rotation,
    page_streams: OnceLock<Option<Box<[u8]>>>,
    resources: Resources<'a>,
    ctx: ReaderContext<'a>,
    // Uturis: see `is_broken`.
    is_broken: bool,
}

impl<'a> Page<'a> {
    /// Uturis: a page that is in the page tree and can't be read.
    fn broken(ctx: &PagesContext<'a>, reader_ctx: &ReaderContext<'a>) -> Self {
        let media_box = ctx.media_box.unwrap_or(A4);

        Self {
            inner: Dict::empty(),
            media_box,
            crop_box: ctx.crop_box.unwrap_or(media_box),
            rotation: Rotation::None,
            page_streams: OnceLock::new(),
            resources: Resources::new(ctx.resources.clone()),
            ctx: reader_ctx.clone(),
            is_broken: true,
        }
    }

    /// Uturis: whether the document has a page here that can't be read. Its size is a guess, and it
    /// has no content.
    pub fn is_broken(&self) -> bool {
        self.is_broken
    }

    fn new(
        dict: &Dict<'a>,
        ctx: &PagesContext<'a>,
        reader_ctx: &ReaderContext<'a>,
        brute_force: bool,
    ) -> Option<Self> {
        if brute_force && !dict.contains_key(CONTENTS) {
            return None;
        }

        // Uturis: nothing of a page is seen in a box without an area. So such a box does not count.
        let media_box = dict
            .get::<Rect>(MEDIA_BOX)
            .or(ctx.media_box)
            .filter(has_area)
            .unwrap_or(A4);

        let crop_box = dict
            .get::<Rect>(CROP_BOX)
            .or(ctx.crop_box)
            .filter(|crop_box| has_area(&crop_box.intersect(media_box)))
            .unwrap_or(media_box);

        let rotation = match dict
            .get::<i32>(ROTATE)
            .or(ctx.rotate)
            .unwrap_or(0)
            .rem_euclid(360)
        {
            0 => Rotation::None,
            90 => Rotation::Horizontal,
            180 => Rotation::Flipped,
            270 => Rotation::FlippedHorizontal,
            _ => Rotation::None,
        };

        let resources = Resources::new(
            dict.get::<Dict<'a>>(RESOURCES)
                .unwrap_or_else(|| ctx.resources.clone()),
        );

        Some(Self {
            inner: dict.clone(),
            media_box,
            crop_box,
            rotation,
            page_streams: OnceLock::new(),
            resources,
            ctx: reader_ctx.clone(),
            is_broken: false,
        })
    }

    fn operations_impl(&self) -> Option<UntypedIter<'_>> {
        let stream = self.page_stream()?;
        let iter = UntypedIter::new(stream);

        Some(iter)
    }

    /// Return the decoded content stream of the page.
    pub fn page_stream(&self) -> Option<&[u8]> {
        let convert_single = |s: Stream<'_>| {
            let data = s.decoded_data().ok()?;
            Some(data.into_owned())
        };

        self.page_streams
            .get_or_init(|| {
                if let Some(stream) = self.inner.get::<Stream<'_>>(CONTENTS) {
                    convert_single(stream)
                } else if let Some(array) = self.inner.get::<Array<'_>>(CONTENTS) {
                    let streams = array.filter_iter::<Stream<'_>>().flat_map(convert_single);

                    let mut collected = vec![];

                    for stream in streams {
                        if collected.len() + stream.len() > limits::MAX_STREAM {
                            limits::exceed(Exceeded::Bytes(limits::MAX_STREAM));
                            break;
                        }
                        collected.extend(stream);
                        // Streams must have at least one whitespace in-between.
                        collected.push(b' ');
                    }

                    Some(collected)
                } else {
                    None
                }
                .map(Vec::into_boxed_slice)
            })
            .as_deref()
    }

    /// Get the resources of the page.
    pub fn resources(&self) -> &Resources<'a> {
        &self.resources
    }

    /// Get the media box of the page.
    pub fn media_box(&self) -> Rect {
        self.media_box
    }

    /// Get the rotation of the page.
    pub fn rotation(&self) -> Rotation {
        self.rotation
    }

    /// Get the crop box of the page.
    pub fn crop_box(&self) -> Rect {
        self.crop_box
    }

    /// Return the intersection of crop box and media box.
    pub fn intersected_crop_box(&self) -> Rect {
        self.crop_box().intersect(self.media_box())
    }

    /// Return the dimensions of the intersected crop box, or A4 for zero-area pages.
    pub fn base_dimensions(&self) -> (f32, f32) {
        let crop_box = self.intersected_crop_box();

        if (crop_box.width() as f32).is_nearly_zero() || (crop_box.height() as f32).is_nearly_zero()
        {
            (A4.width() as f32, A4.height() as f32)
        } else {
            (
                crop_box.width().max(1.0) as f32,
                crop_box.height().max(1.0) as f32,
            )
        }
    }

    /// Return the rotated width and height of the page.
    pub fn render_dimensions(&self) -> (f32, f32) {
        let (mut base_width, mut base_height) = self.base_dimensions();

        if matches!(
            self.rotation(),
            Rotation::Horizontal | Rotation::FlippedHorizontal
        ) {
            core::mem::swap(&mut base_width, &mut base_height);
        }

        (base_width, base_height)
    }

    /// Return an untyped iterator over the operators of the page's content stream.
    pub fn operations(&self) -> UntypedIter<'_> {
        self.operations_impl().unwrap_or(UntypedIter::empty())
    }

    /// Get the raw dictionary of the page.
    pub fn raw(&self) -> &Dict<'a> {
        &self.inner
    }

    /// Get the xref table (of the document the page belongs to).
    pub fn xref(&self) -> &'a XRef {
        self.ctx.xref()
    }

    /// Return a typed iterator over the operators of the page's content stream.
    pub fn typed_operations(&self) -> TypedIter<'_> {
        TypedIter::from_untyped(self.operations())
    }

    /// Return the initial transform for rendering the page.
    pub fn initial_transform(&self, invert_y: bool) -> Transform {
        let crop_box = self.intersected_crop_box();
        let (_, base_height) = self.base_dimensions();
        let (width, height) = self.render_dimensions();

        let horizontal_t = Transform::ROTATE_CW_90 * Transform::translate((0.0, -width as f64));
        let flipped_horizontal_t =
            Transform::translate((0.0, height as f64)) * Transform::ROTATE_CCW_90;

        let rotation_transform = match self.rotation() {
            Rotation::None => Transform::IDENTITY,
            Rotation::Horizontal => {
                if invert_y {
                    horizontal_t
                } else {
                    flipped_horizontal_t
                }
            }
            Rotation::Flipped => {
                Transform::scale(-1.0) * Transform::translate((-width as f64, -height as f64))
            }
            Rotation::FlippedHorizontal => {
                if invert_y {
                    flipped_horizontal_t
                } else {
                    horizontal_t
                }
            }
        };

        let inversion_transform = if invert_y {
            Transform::new([1.0, 0.0, 0.0, -1.0, 0.0, base_height as f64])
        } else {
            Transform::IDENTITY
        };

        rotation_transform
            * inversion_transform
            * Transform::translate((-crop_box.x0, -crop_box.y0))
    }
}

/// A structure keeping track of the resources of a page.
#[derive(Clone, Debug)]
pub struct Resources<'a> {
    /// The raw dictionary of external graphics states.
    pub ext_g_states: Dict<'a>,
    /// The raw dictionary of fonts.
    pub fonts: Dict<'a>,
    /// The raw dictionary of properties.
    pub properties: Dict<'a>,
    /// The raw dictionary of color spaces.
    pub color_spaces: Dict<'a>,
    /// The raw dictionary of x objects.
    pub x_objects: Dict<'a>,
    /// The raw dictionary of patterns.
    pub patterns: Dict<'a>,
    /// The raw dictionary of shadings.
    pub shadings: Dict<'a>,
}

impl<'a> Resources<'a> {
    /// Create a new `Resources` object.
    pub fn new(resources: Dict<'a>) -> Self {
        let ext_g_states = resources.get::<Dict<'_>>(EXT_G_STATE).unwrap_or_default();
        let fonts = resources.get::<Dict<'_>>(FONT).unwrap_or_default();
        let color_spaces = resources.get::<Dict<'_>>(COLORSPACE).unwrap_or_default();
        let x_objects = resources.get::<Dict<'_>>(XOBJECT).unwrap_or_default();
        let patterns = resources.get::<Dict<'_>>(PATTERN).unwrap_or_default();
        let shadings = resources.get::<Dict<'_>>(SHADING).unwrap_or_default();
        let properties = resources.get::<Dict<'_>>(PROPERTIES).unwrap_or_default();

        Self {
            ext_g_states,
            fonts,
            color_spaces,
            properties,
            x_objects,
            patterns,
            shadings,
        }
    }

    /// Get an external graphics state by name.
    pub fn get_ext_g_state(&self, name: &Name<'_>) -> Option<Dict<'a>> {
        self.ext_g_states.get(name)
    }

    /// Get a color space by name.
    pub fn get_color_space(&self, name: &Name<'_>) -> Option<Object<'a>> {
        self.color_spaces.get(name)
    }

    /// Get a font by name.
    pub fn get_font(&self, name: &Name<'_>) -> Option<Dict<'a>> {
        self.fonts.get(name)
    }

    /// Get a pattern by name.
    pub fn get_pattern(&self, name: &Name<'_>) -> Option<Object<'a>> {
        self.patterns.get(name)
    }

    /// Get an x object by name.
    pub fn get_x_object(&self, name: &Name<'_>) -> Option<Stream<'a>> {
        self.x_objects.get(name)
    }

    /// Get a shading by name.
    pub fn get_shading(&self, name: &Name<'_>) -> Option<Object<'a>> {
        self.shadings.get(name)
    }
}

const POINTS_PER_INCH: f64 = 72.0;
const POINTS_PER_MM: f64 = 1.0 / (10.0 * 2.54) * POINTS_PER_INCH;

/// The dimension of an A4 page.
pub const A4: Rect = Rect {
    x0: 0.0,
    y0: 0.0,
    x1: 210.0 * POINTS_PER_MM,
    y1: 297.0 * POINTS_PER_MM,
};

pub(crate) mod cached {
    use crate::page::Pages;
    use crate::reader::ReaderContext;
    use crate::xref::XRef;
    use core::ops::Deref;

    // Keep in sync with the `sync` module.
    #[cfg(feature = "std")]
    pub(crate) use std::sync::Arc;

    #[cfg(not(feature = "std"))]
    pub(crate) use alloc::rc::Rc as Arc;

    pub(crate) struct CachedPages {
        pages: Pages<'static>,
        // Uturis: whether the document has no list of pages that can be read.
        pub(crate) is_guessed: bool,
        // Must come after `pages`, which borrows from it.
        _xref: Arc<XRef>,
    }

    impl CachedPages {
        pub(crate) fn new(xref: Arc<XRef>) -> Option<Self> {
            // SAFETY:
            // - The XRef's location is stable in memory:
            //   - We wrapped it in a `Arc` (or `Rc` in `no_std`), which implements `StableDeref`.
            //   - The struct owns the `Arc`, ensuring that the inner value is not dropped during the whole
            //     duration.
            // - The internal 'static lifetime is not leaked because its rewritten
            //   to the self-lifetime in `pages()`.
            let xref_reference: &'static XRef = unsafe { core::mem::transmute(xref.deref()) };

            let ctx = ReaderContext::new(xref_reference, false);
            let listed = xref_reference
                .get_with(xref.trailer_data().pages_ref, &ctx)
                .and_then(|p| Pages::new(&p, &ctx, xref_reference));
            let is_guessed = listed.is_none();
            let pages = listed.or_else(|| Pages::new_brute_force(&ctx, xref_reference))?;

            Some(Self {
                pages,
                is_guessed,
                _xref: xref,
            })
        }

        pub(crate) fn get(&self) -> &Pages<'_> {
            &self.pages
        }
    }
}
