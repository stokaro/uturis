/// Which page is wanted, and how large.
///
/// A page has a size in points, and none in pixels. So both numbers for the size are upper limits,
/// and the smaller result counts.
///
/// ```
/// use uturis_pdf::Request;
///
/// // 300 pixels per inch, and at most 4000 pixels on the longest side.
/// let request = Request::scaled(0, 300.0 / 72.0).with_longest_side(4000);
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Request {
    /// The first page is 0.
    pub page: u32,
    /// The most pixels for each point. A point is 1/72 inch, so 1.0 is 72 pixels per inch.
    pub scale: f32,
    /// The most pixels on the longest side.
    pub longest_side: u32,
}

impl Request {
    /// A page with this many pixels for each point.
    #[must_use]
    pub fn scaled(page: u32, scale: f32) -> Self {
        Self {
            page,
            scale,
            longest_side: u32::MAX,
        }
    }

    /// A page with this many pixels on its longest side. A small page becomes as large.
    #[must_use]
    pub fn within(page: u32, longest_side: u32) -> Self {
        Self {
            page,
            scale: f32::INFINITY,
            longest_side,
        }
    }

    /// Sets [`Request::scale`], so that a small page does not become too large.
    #[must_use]
    pub fn with_scale(self, scale: f32) -> Self {
        Self { scale, ..self }
    }

    /// Sets [`Request::longest_side`].
    #[must_use]
    pub fn with_longest_side(self, longest_side: u32) -> Self {
        Self {
            longest_side,
            ..self
        }
    }
}
