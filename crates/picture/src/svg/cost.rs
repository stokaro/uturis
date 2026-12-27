//! Counts what it costs to draw a drawing, before anything is drawn.
//!
//! `resvg` cannot be stopped, and it does not say how much memory it needs. So this follows the
//! drawing in the same way: each layer with its size, each path with its lines, each filter.

use resvg::tiny_skia::{PathSegment, Point, Rect, Transform};
use resvg::usvg::filter::Filter;
use resvg::usvg::filtra_types::{ColorInterpolation, Input, Primitive};
use resvg::usvg::{self, ClipPath, Group, ImageKind, Mask, Node, Paint, Path, Pattern, Stroke};
use uturis_base::{Error, LimitKind, Limits, Result};

use super::{MOST_STEPS, too_large as strange, too_long};

/// The steps for other things than pixels, and for each pixel of some, see [`MOST_STEPS`]. The numbers
/// come from measurements.
const NODE: f64 = 500.0;
const PATH: f64 = 3_000.0;
const POINT: f64 = 60.0;
const GRADIENT: f64 = 6.0;
const STOP: f64 = 0.1;
/// The library makes more stops if the colors between two of them are mixed as light.
const STOPS_FOR_LIGHT: f64 = 64.0;
const PATTERN: f64 = 40.0;
const LAYER: f64 = 12.0;
const ROW_OF_A_LINE: f64 = 12.0;

/// To find the borders of a curve that is drawn as a line.
const CURVE_AS_A_LINE: f64 = 10_000.0;
const POINT_OF_A_LINE: f64 = 500.0;

/// The largest number that a place can have, in pixels of the result. The library calculates with
/// 32 bits, and ends the program at some larger ones.
const FARTHEST: f64 = 1e6;

pub struct Cost {
    steps: f64,
    /// The layers that are in the memory at this moment.
    bytes: f64,
    most_bytes: f64,
}

/// What a group is drawn on: a part of the result, in its pixels.
#[derive(Clone, Copy)]
struct Layer {
    area: Area,
    /// A layer with a filter can be larger than the result, but not larger than this.
    filter: Area,
}

#[derive(Clone, Copy)]
struct Area {
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
}

impl Area {
    fn of(rect: Rect) -> Self {
        Self {
            left: rect.left().into(),
            top: rect.top().into(),
            right: rect.right().into(),
            bottom: rect.bottom().into(),
        }
    }

    fn width(self) -> f64 {
        (self.right - self.left).max(0.0)
    }

    fn height(self) -> f64 {
        (self.bottom - self.top).max(0.0)
    }

    fn pixels(self) -> f64 {
        self.width() * self.height()
    }

    /// Larger on all sides.
    fn with(self, border: f64) -> Self {
        Self {
            left: self.left - border,
            top: self.top - border,
            right: self.right + border,
            bottom: self.bottom + border,
        }
    }

    /// The part that is in the other one too.
    fn within(self, other: Self) -> Self {
        Self {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        }
    }

    /// The smallest area with all of this one after the transformation.
    fn moved(self, transform: Transform) -> Result<Self> {
        let [left, top, right, bottom] =
            [self.left, self.top, self.right, self.bottom].map(|side| side as f32);
        let rect = Rect::from_ltrb(left, top, right, bottom);
        let rect = rect.and_then(|rect| rect.transform(transform));
        rect.map(Self::of).ok_or_else(strange)
    }

    fn is_near(self) -> bool {
        let sides = [self.left, self.top, self.right, self.bottom];
        sides.iter().all(|side| side.abs() <= FARTHEST)
    }
}

/// An error if the lines of a drawing keep the library busy for too long. It draws each of them once
/// to find its borders, in the size of the file and before the first layer is made.
///
/// It cuts a curve into pieces until they are exact. Numbers with 32 bits are not exact enough for
/// that from about two million on, and then it makes more and more pieces.
pub fn check_lines(tree: &usvg::Tree) -> Result<()> {
    fn walk(group: &Group, steps: &mut f64) -> Result<()> {
        for node in group.children() {
            if let Node::Group(group) = node {
                walk(group, steps)?;
            }
            if let Node::Path(path) = node
                && let Some(stroke) = path.stroke()
            {
                *steps += steps_of(path, stroke)?;
                if *steps > MOST_STEPS {
                    return Err(too_long(Some(*steps)));
                }
            }
            let mut result = Ok(());
            node.subroots(|root| {
                if result.is_ok() {
                    result = walk(root, steps);
                }
            });
            result?;
        }
        Ok(())
    }

    fn steps_of(path: &Path, stroke: &Stroke) -> Result<f64> {
        let segments = path.data().segments();
        let curves = segments.filter(|it| matches!(it, PathSegment::CubicTo(..)));
        let curves = curves.count() as f64;
        let points = path.data().len() as f64;
        let bounds = Area::of(path.data().bounds());
        let width = f64::from(stroke.width().get());
        if curves > 0.0 && !bounds.with(width).is_near() {
            return Err(strange());
        }
        let size = bounds.width().max(bounds.height());
        // Such a line has no width in the numbers of the library.
        let weight = if width < size * 1e-7 { 30.0 } else { 1.0 };
        Ok(POINT_OF_A_LINE * points + CURVE_AS_A_LINE * curves * weight)
    }

    walk(tree.root(), &mut 0.0)
}

impl Cost {
    /// An error if this size needs more than the limits allow.
    pub fn check(
        tree: &usvg::Tree,
        transform: Transform,
        size: [u32; 2],
        limits: &Limits,
    ) -> Result<()> {
        Self::of(tree, transform, size, limits).map(drop)
    }

    fn of(
        tree: &usvg::Tree,
        transform: Transform,
        size: [u32; 2],
        limits: &Limits,
    ) -> Result<Self> {
        let [width, height] = size.map(f64::from);
        let mut cost = Self {
            steps: 0.0,
            bytes: 0.0,
            most_bytes: limits.decoder_bytes as f64,
        };
        let layer = Layer {
            area: Area {
                left: 0.0,
                top: 0.0,
                right: width,
                bottom: height,
            },
            filter: Area {
                left: -2.0 * width,
                top: -2.0 * height,
                right: 3.0 * width,
                bottom: 3.0 * height,
            },
        };
        // The colors are divided by alpha at the end. The result itself is no layer.
        cost.steps(4.0 * layer.area.pixels())?;
        cost.group(tree.root(), transform, layer)?;
        Ok(cost)
    }

    fn steps(&mut self, steps: f64) -> Result<()> {
        self.steps += steps;
        if self.steps > MOST_STEPS {
            // The rest is not counted.
            return Err(too_long(None));
        }
        Ok(())
    }

    /// Memory that is there while `work` goes on.
    fn layer(&mut self, bytes: f64, work: impl FnOnce(&mut Self) -> Result<()>) -> Result<()> {
        self.bytes += bytes;
        if self.bytes > self.most_bytes {
            return Err(Error::Limit {
                kind: LimitKind::DecoderBytes,
                most: self.most_bytes as u64,
                needed: Some(self.bytes as u64),
            });
        }
        work(self)?;
        self.bytes -= bytes;
        Ok(())
    }

    /// The content of a group on a layer that is there already.
    fn group(&mut self, group: &Group, transform: Transform, layer: Layer) -> Result<()> {
        for node in group.children() {
            self.steps(NODE)?;
            match node {
                Node::Group(group) => self.isolated(group, transform, layer)?,
                Node::Path(path) if path.is_visible() => self.path(path, transform, layer)?,
                Node::Path(_) => {}
                Node::Text(text) => self.isolated(text.flattened(), transform, layer)?,
                Node::Image(image) if image.is_visible() => {
                    self.image(image, transform, layer)?;
                }
                Node::Image(_) => {}
            }
        }
        Ok(())
    }

    /// A group, on a layer of its own if it needs one.
    fn isolated(&mut self, group: &Group, transform: Transform, layer: Layer) -> Result<()> {
        let mut transform = transform.pre_concat(group.transform());
        if !group.should_isolate() {
            return self.group(group, transform, layer);
        }
        let Some(bounds) = group.layer_bounding_box() else {
            return Ok(());
        };
        let mut own = layer;
        let has_filter = !group.filters().is_empty();
        if has_filter {
            // The layer is not turned. Only its picture is, at the end.
            let turn = Transform::from_row(
                transform.sx / transform.sx.hypot(transform.ky),
                transform.ky / transform.sx.hypot(transform.ky),
                transform.kx / transform.kx.hypot(transform.sy),
                transform.sy / transform.kx.hypot(transform.sy),
                0.0,
                0.0,
            );
            // The library draws nothing then.
            let Some(back) = turn.invert() else {
                return Ok(());
            };
            transform = back.pre_concat(transform);
            own.area = layer.area.moved(back)?;
            own.filter = layer.filter.moved(back)?;
        }
        let bounds = bounds.transform(transform).ok_or_else(strange)?;
        let bounds = Area::of(bounds.to_rect()).with(2.0);
        own.area = bounds.within(if has_filter { own.filter } else { own.area });
        let pixels = own.area.pixels();
        // It is outside of what is drawn.
        if pixels == 0.0 {
            return Ok(());
        }
        self.steps(LAYER * pixels)?;
        self.layer(4.0 * pixels, |cost| {
            cost.group(group, transform, own)?;
            for filter in group.filters() {
                cost.filter(filter, transform, own)?;
            }
            if let Some(clip) = group.clip_path() {
                cost.clip(clip, transform, own)?;
            }
            if let Some(mask) = group.mask() {
                cost.mask(mask, transform, own)?;
            }
            Ok(())
        })
    }

    fn clip(&mut self, clip: &ClipPath, transform: Transform, layer: Layer) -> Result<()> {
        self.steps(NODE + LAYER * layer.area.pixels())?;
        // A layer, and a mask from it with one byte for each pixel.
        self.layer(5.0 * layer.area.pixels(), |cost| {
            let own = transform.pre_concat(clip.transform());
            cost.clip_group(clip.root(), own, layer)?;
            match clip.clip_path() {
                Some(clip) => cost.clip(clip, transform, layer),
                None => Ok(()),
            }
        })
    }

    fn clip_group(&mut self, group: &Group, transform: Transform, layer: Layer) -> Result<()> {
        for node in group.children() {
            self.steps(NODE)?;
            match node {
                Node::Path(path) if path.is_visible() => self.path(path, transform, layer)?,
                Node::Text(text) => self.clip_group(text.flattened(), transform, layer)?,
                Node::Group(group) => {
                    let transform = transform.pre_concat(group.transform());
                    if let Some(clip) = group.clip_path() {
                        self.steps(LAYER * layer.area.pixels())?;
                        self.layer(4.0 * layer.area.pixels(), |cost| {
                            cost.clip_group(group, transform, layer)?;
                            cost.clip(clip, transform, layer)
                        })?;
                    } else {
                        self.clip_group(group, transform, layer)?;
                    }
                }
                Node::Path(_) | Node::Image(_) => {}
            }
        }
        Ok(())
    }

    fn mask(&mut self, mask: &Mask, transform: Transform, layer: Layer) -> Result<()> {
        self.steps(NODE + 2.0 * LAYER * layer.area.pixels())?;
        self.layer(5.0 * layer.area.pixels(), |cost| {
            cost.group(mask.root(), transform, layer)?;
            match mask.mask() {
                Some(mask) => cost.mask(mask, transform, layer),
                None => Ok(()),
            }
        })
    }

    fn path(&mut self, path: &Path, transform: Transform, layer: Layer) -> Result<()> {
        self.steps(PATH + POINT * path.data().len() as f64)?;
        let bounds = path.data().bounds().transform(transform);
        let bounds = Area::of(bounds.ok_or_else(strange)?);
        let seen = bounds.with(1.0).within(layer.area).pixels();
        if let Some(fill) = path.fill() {
            // The library prepares a pattern also for a form that nobody sees.
            let weight = self.paint(fill.paint(), transform, layer)?;
            // Some files have such a form far away from what they show.
            if seen > 0.0 {
                if !bounds.is_near() {
                    return Err(strange());
                }
                let lines = Lines::of(path.data(), transform, layer.area);
                self.steps(lines.steps() + weight * seen)?;
            }
        }
        if let Some(stroke) = path.stroke() {
            let weight = self.paint(stroke.paint(), transform, layer)?;
            let scale = scale(transform);
            let width = f64::from(stroke.width().get()) * scale;
            // The sharp corner of a line can go far beyond the line.
            let bounds = bounds.with(width * f64::from(stroke.miterlimit().get()).max(1.5) + 1.0);
            if !bounds.is_near() {
                return Err(strange());
            }
            let lines = Lines::of(path.data(), transform, layer.area.with(width));
            let lines = lines.of_stroke(stroke, width, scale);
            let pixels = bounds.within(layer.area).pixels().min(lines.pixels);
            self.steps(lines.steps() + weight * pixels)?;
        }
        Ok(())
    }

    /// The steps for a pixel with this paint.
    fn paint(&mut self, paint: &Paint, transform: Transform, layer: Layer) -> Result<f64> {
        Ok(match paint {
            Paint::Color(_) => 1.0,
            Paint::LinearGradient(gradient) => GRADIENT + self.stops(gradient)?,
            Paint::RadialGradient(gradient) => 2.0 * GRADIENT + self.stops(gradient)?,
            Paint::Pattern(pattern) => {
                self.pattern(pattern, transform, layer)?;
                PATTERN
            }
        })
    }

    /// The steps for a pixel, because the stops of a gradient are searched for each.
    fn stops(&mut self, gradient: &usvg::BaseGradient) -> Result<f64> {
        let mut stops = gradient.stops().len() as f64;
        if gradient.color_interpolation() == usvg::ColorInterpolation::LinearRGB {
            stops *= STOPS_FOR_LIGHT;
        }
        self.steps(POINT * stops)?;
        Ok(STOP * stops)
    }

    fn pattern(&mut self, pattern: &Pattern, transform: Transform, layer: Layer) -> Result<()> {
        let (x, y) = transform.pre_concat(pattern.transform()).get_scale();
        let (width, height) = (pattern.rect().width(), pattern.rect().height());
        let own = Layer {
            area: Area {
                left: 0.0,
                top: 0.0,
                right: f64::from(width * x).round(),
                bottom: f64::from(height * y).round(),
            },
            filter: layer.filter,
        };
        // The library draws nothing then.
        if own.area.width() < 1.0 || own.area.height() < 1.0 {
            return Ok(());
        }
        self.steps(own.area.pixels())?;
        self.layer(4.0 * own.area.pixels(), |cost| {
            cost.group(pattern.root(), Transform::from_scale(x, y), own)
        })
    }

    fn image(&mut self, image: &usvg::Image, transform: Transform, layer: Layer) -> Result<()> {
        let place = Area::of(image.bounding_box()).moved(transform)?;
        if !place.is_near() {
            return Err(strange());
        }
        let seen = place.with(1.0).within(layer.area).pixels();
        if matches!(image.kind(), ImageKind::SVG(_)) {
            // Only a font with colors has one, for a letter.
            return self.steps(100.0 * seen);
        }
        // The picture itself. It is decoded each time that it is drawn.
        let pixels = f64::from(image.size().width()) * f64::from(image.size().height());
        self.steps(20.0 * pixels + PATTERN * seen)?;
        self.layer(8.0 * pixels, |_| Ok(()))
    }

    fn filter(&mut self, filter: &Filter, transform: Transform, layer: Layer) -> Result<()> {
        let pixels = layer.area.pixels();
        self.layer(4.0 * pixels * most_results(filter), |cost| {
            for node in filter.nodes() {
                let scale = scale(transform);
                let radius = |it: f32, side: f64| (f64::from(it) * scale).clamp(0.0, side);
                let steps = match &node.primitive {
                    Primitive::ConvolveMatrix(matrix) => {
                        2.0 * f64::from(matrix.order_x) * f64::from(matrix.order_y)
                    }
                    Primitive::Morphology(it) => {
                        let (width, height) = (layer.area.width(), layer.area.height());
                        radius(it.radius_x, width) + radius(it.radius_y, height)
                    }
                    Primitive::Turbulence(it) => 40.0 * f64::from(it.num_octaves.max(0)),
                    Primitive::Merge(_) => 1.5 * node.inputs.len() as f64,
                    Primitive::Image(group) => {
                        cost.group(group, transform, layer)?;
                        0.0
                    }
                    _ => 0.0,
                };
                cost.steps((steps + 10.0) * pixels)?;
            }
            Ok(())
        })
    }
}

/// How many results of a filter are needed at the same time.
fn most_results(filter: &Filter) -> f64 {
    let nodes = filter.nodes();
    // Some steps need more while they work.
    let more = nodes.iter().map(|node| {
        let own = match node.primitive {
            Primitive::GaussianBlur(_) => 0.5,
            Primitive::DropShadow(_) | Primitive::Morphology(_) => 1.0,
            _ => 0.0,
        };
        let is_changed = node.color_interpolation != ColorInterpolation::Srgb;
        own + f64::from(u8::from(is_changed))
    });
    let more = more.fold(0.0, f64::max);
    let mut last_use = (0..nodes.len()).collect::<Vec<_>>();
    for (at, node) in nodes.iter().enumerate() {
        for input in &node.inputs {
            if let Input::Result(result) = *input {
                last_use[result] = at;
            }
        }
    }
    let mut ends = vec![0_usize; nodes.len()];
    let (mut now, mut most) = (0, 0);
    for (at, last) in last_use.into_iter().enumerate() {
        ends[last] += 1;
        now += 1;
        most = most.max(now);
        now -= ends[at];
    }
    most as f64 + more
}

/// What the lines of a path need. `tiny-skia` goes over the rows of a form, and looks at each line
/// that crosses a row. It keeps them in order, and that takes long if many of them cross each other.
#[derive(Clone, Copy, Default)]
struct Lines {
    points: f64,
    /// The rows of all lines together, as far as they are in the layer.
    rows: f64,
    /// The way of all lines.
    length: f64,
    /// The rows from the top to the bottom, as far as they are in the layer.
    height: f64,
    /// No line paints more pixels than this.
    pixels: f64,
}

impl Lines {
    fn of(path: &resvg::tiny_skia::Path, transform: Transform, layer: Area) -> Self {
        let mut lines = Self::default();
        let mut start = [0.0; 2];
        let mut last = [0.0; 2];
        let [mut top, mut bottom] = [f64::MAX, f64::MIN];
        for segment in path.segments() {
            let place = |mut point: Point| {
                transform.map_point(&mut point);
                [f64::from(point.x), f64::from(point.y)]
            };
            // A curve becomes up to 32 lines.
            let (points, count) = match segment {
                PathSegment::MoveTo(point) => {
                    start = place(point);
                    last = start;
                    ([start; 3], 0.0)
                }
                PathSegment::LineTo(point) => ([place(point); 3], 1.0),
                PathSegment::QuadTo(a, b) => ([place(a), place(b), place(b)], 8.0),
                PathSegment::CubicTo(a, b, c) => ([place(a), place(b), place(c)], 16.0),
                PathSegment::Close => ([start; 3], 1.0),
            };
            lines.points += count;
            for point in points {
                lines.length += (point[0] - last[0]).hypot(point[1] - last[1]);
                let from = last[1].min(point[1]).max(layer.top);
                let to = last[1].max(point[1]).min(layer.bottom);
                if from < to {
                    lines.rows += to - from;
                    (top, bottom) = (top.min(from), bottom.max(to));
                }
                last = point;
            }
        }
        lines.height = (bottom - top).max(1.0);
        lines
    }

    /// A line becomes a form with two long sides, and an end or a corner at each point.
    fn of_stroke(self, stroke: &Stroke, width: f64, scale: f64) -> Self {
        let mut lines = Self {
            points: 6.0 * self.points,
            rows: 2.0 * self.rows + 2.0 * width * self.points,
            length: 2.0 * self.length,
            height: self.height + width,
            pixels: (self.length + self.points) * (width + 2.0),
        };
        if let Some(dashes) = stroke.dasharray() {
            let period = dashes.iter().map(|&it| f64::from(it)).sum::<f64>() * scale;
            // The library draws no dashes above a million.
            let count = (self.length / period.max(1e-9) * dashes.len() as f64).min(1e6);
            lines.points += 12.0 * count;
            lines.rows += 2.0 * width * count;
        }
        lines
    }

    fn steps(self) -> f64 {
        let at_once = self.rows / self.height;
        POINT * self.points + ROW_OF_A_LINE * self.rows * (1.0 + at_once / 300.0)
    }
}

fn scale(transform: Transform) -> f64 {
    let (x, y) = transform.get_scale();
    f64::from(x.max(y))
}
