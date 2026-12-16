//! The drawing contract every backend implements.
//!
//! `notch-ui` lays everything out and paints only through this trait, so it
//! never depends on a rasteriser. The contract is deliberately flat: shapes,
//! one path type, one text run, and a transform stack. Anything a page needs
//! beyond this (images, icons, glass) is added here when it is first used, not
//! guessed in advance.
//!
//! Coordinates are DIPs. The backend multiplies by [`Canvas::scale`] once.

use notch_core::geom::{Color, Point, Rect};

use crate::look;

/// A straight (not premultiplied) RGBA picture, top-down rows. A theme paints
/// its pixels once and the backend blits them as one image.
pub struct Image<'a> {
    pub w: u32,
    pub h: u32,
    pub rgba: &'a [u8],
}

/// A path segment. Absolute coordinates, DIPs, origin top-left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seg {
    MoveTo(Point),
    LineTo(Point),
    /// Cubic Bézier: two control points then the endpoint.
    CubicTo(Point, Point, Point),
    /// Elliptical arc to `to`. `rotation` is in radians.
    ArcTo {
        rx: f32,
        ry: f32,
        rotation: f32,
        large: bool,
        sweep: bool,
        to: Point,
    },
    Close,
}

/// Text weight; the backend maps it onto the font's own weights.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Weight {
    #[default]
    Regular,
    Medium,
    Semibold,
    Bold,
}

/// How a text run sits inside its box.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

/// One line (or, with `wrap`, one paragraph) of text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    pub size: f32,
    pub weight: Weight,
    pub color: Color,
    pub align: Align,
    /// Digits keep a fixed width, so a clock does not jitter as it ticks.
    pub tabular: bool,
    /// Break at word boundaries instead of cutting with an ellipsis.
    pub wrap: bool,
    /// Centre vertically inside the rect (the reference's default), or
    /// top-align (`gfx.rs:155-224`).
    pub vcenter: bool,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            size: 13.0,
            weight: Weight::Regular,
            color: Color::WHITE,
            align: Align::Left,
            tabular: false,
            wrap: false,
            vcenter: true,
        }
    }
}

impl TextStyle {
    pub const fn new(size: f32) -> Self {
        Self {
            size,
            weight: Weight::Regular,
            color: Color::WHITE,
            align: Align::Left,
            tabular: false,
            wrap: false,
            vcenter: true,
        }
    }

    pub const fn weight(mut self, weight: Weight) -> Self {
        self.weight = weight;
        self
    }

    pub const fn color(mut self, color: Color) -> Self {
        self.color = color;
        self
    }

    pub const fn align(mut self, align: Align) -> Self {
        self.align = align;
        self
    }

    pub const fn tabular(mut self, on: bool) -> Self {
        self.tabular = on;
        self
    }

    pub const fn wrap(mut self, on: bool) -> Self {
        self.wrap = on;
        self
    }

    /// Top-align instead of the default vertical centring.
    pub const fn top(mut self) -> Self {
        self.vcenter = false;
        self
    }

    /// 11 DIP, for the smallest labels (`gfx.rs:144-152`).
    pub const fn caption() -> Self {
        Self::new(11.0)
    }

    /// 12 DIP.
    pub const fn footnote() -> Self {
        Self::new(12.0)
    }

    /// 13 DIP, the default body size.
    pub const fn body() -> Self {
        Self::new(13.0)
    }

    /// 15 DIP semibold, for page titles.
    pub const fn headline() -> Self {
        Self::new(15.0).weight(Weight::Semibold)
    }

    /// 18 DIP semibold, for the number a card leads with.
    pub const fn value() -> Self {
        Self::new(18.0).weight(Weight::Semibold)
    }

    /// 30 DIP, for the one big number on a page.
    pub const fn display() -> Self {
        Self::new(30.0)
    }
}

/// Everything a page, a theme or the island is allowed to ask a backend to do.
pub trait Canvas {
    /// Device pixels per DIP. Always 1.0 or more.
    fn scale(&self) -> f32;

    fn fill_rect(&mut self, r: Rect, c: Color);
    fn fill_rrect(&mut self, r: Rect, radius: f32, c: Color);
    fn stroke_rrect(&mut self, r: Rect, radius: f32, c: Color, width: f32);
    fn fill_circle(&mut self, c: Point, radius: f32, color: Color);
    fn stroke_circle(&mut self, c: Point, radius: f32, color: Color, width: f32);
    fn line(&mut self, a: Point, b: Point, c: Color, width: f32);

    /// Clockwise from twelve o'clock. `start` and `sweep` are turns, `0..=1`;
    /// a sweep of 1 or more is a full circle.
    fn arc(&mut self, c: Point, radius: f32, start: f32, sweep: f32, color: Color, width: f32);

    /// A track ring with a progress arc over it.
    fn ring(&mut self, c: Point, radius: f32, width: f32, progress: f32, track: Color, fill: Color);

    fn path(&mut self, segs: &[Seg], fill: Option<Color>, stroke: Option<(Color, f32)>);

    /// Vertical multi-stop gradient clipped to a path.
    fn fill_path_stops(&mut self, segs: &[Seg], y0: f32, y1: f32, stops: &[(f32, Color)]);

    /// A path filled with one colour, its contours following the non-zero
    /// rule (a counter-clockwise contour cuts a hole). The default does
    /// nothing, for canvases that only measure text.
    fn fill_path(&mut self, _segs: &[Seg], _c: Color) {}

    /// The island silhouette: flat top, concave shoulders, rounded bottom.
    ///
    /// The default builds the same segments the hit test uses, so what is drawn
    /// and what takes the pointer can never disagree.
    fn notch(
        &mut self,
        body: Rect,
        radius: f32,
        shoulder: f32,
        fill: Color,
        border: Option<Color>,
    ) {
        let segs = crate::island::geometry::notch_segments(body, radius, shoulder);
        self.path(&segs, Some(fill), border.map(|c| (c, 1.0)));
    }

    /// Begin drawing inside the shape only.
    fn push_shape_mask(&mut self, body: Rect, radius: f32, shoulder: f32);
    /// Begin drawing inside an arbitrary outline only.
    fn push_outline_mask(&mut self, segs: &[Seg]);
    fn pop_mask(&mut self);

    /// Axis-aligned clip, nested with `unclip`.
    fn clip(&mut self, r: Rect);
    fn unclip(&mut self);

    fn translate(&mut self, dx: f32, dy: f32);
    fn reset_transform(&mut self);
    fn scale_about(&mut self, p: Point, s: f32);

    /// One run of text in `r`; ellipsis when it does not fit, unless `wrap`.
    fn text(&mut self, s: &str, r: Rect, style: &TextStyle);
    /// (width, height) of `s` in `style`, broken at `max_w`.
    fn measure(&mut self, s: &str, style: &TextStyle, max_w: f32) -> (f32, f32);

    /// Blit `img` to fill `r`, its pixels kept crisp (nearest sampling).
    fn image(&mut self, img: &Image<'_>, r: Rect);

    /// Blit `img` smoothed (a photograph, album art); pixel art uses
    /// [`Canvas::image`] instead.
    fn image_smooth(&mut self, img: &Image<'_>, r: Rect) {
        self.image(img, r);
    }

    /// One line centred vertically in `r`.
    fn text_centered(&mut self, s: &str, r: Rect, style: &TextStyle) {
        let (_, h) = self.measure(s, style, r.w);
        let top = r.y + (r.h - h) / 2.0;
        self.text(s, Rect::new(r.x, top, r.w, h), style);
    }

    /// The look colours are mapped through while drawing. Backends that paint
    /// colours map every fill, stroke, gradient and text run; a measurer has
    /// no colours and keeps Classic.
    fn look(&self) -> &'static look::Look {
        look::classic()
    }

    /// Paint as `look` asks, for the body this call draws.
    fn set_look(&mut self, _look: &'static look::Look) {}

    /// Run `f` with colours mapped through `look`.
    fn with_look(&mut self, _look: &'static look::Look, f: impl FnOnce(&mut Self)) {
        f(self);
    }

    /// Run `f` with every colour it paints multiplied by `a`, as one group
    /// (`gfx.rs:1672-1678`). The morph fades a whole page in and out with it.
    ///
    /// A backend that cannot group alpha draws at full strength; it must say
    /// so rather than silently drop it.
    fn with_alpha(&mut self, _a: f32, f: impl FnOnce(&mut Self)) {
        f(self);
    }
}
