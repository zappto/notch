//! Geometry and colour primitives, in device-independent pixels (DIPs).
//!
//! Everything in the island is laid out in DIPs; the backend multiplies by the
//! output scale exactly once, when it rasterises. Keeping this here (and not in
//! the UI crate) means the numbers can be tested without a compositor.

/// A point in DIPs, origin at the top-left of the surface.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    /// Euclidean distance to another point, in DIPs.
    pub fn distance(self, other: Self) -> f32 {
        let dx = self.x - other.x;
        let dy = self.y - other.y;
        (dx * dx + dy * dy).sqrt()
    }
}

/// An axis-aligned rectangle in DIPs, top-left origin.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    /// A rect of `w`×`h` centred on `c` (`geom.rs:389-391` of the reference).
    pub fn from_center(c: Point, w: f32, h: f32) -> Self {
        Self::new(c.x - w / 2.0, c.y - h / 2.0, w.max(0.0), h.max(0.0))
    }

    /// The top `h` and everything under it.
    pub fn split_top(&self, h: f32) -> (Self, Self) {
        let h = h.clamp(0.0, self.h.max(0.0));
        (
            Self::new(self.x, self.y, self.w, h),
            Self::new(self.x, self.y + h, self.w, (self.h - h).max(0.0)),
        )
    }

    /// The bottom `h` and everything above it.
    pub fn split_bottom(&self, h: f32) -> (Self, Self) {
        let h = h.clamp(0.0, self.h.max(0.0));
        (
            Self::new(self.x, self.bottom() - h, self.w, h),
            Self::new(self.x, self.y, self.w, (self.h - h).max(0.0)),
        )
    }

    /// The left `w` and everything right of it.
    pub fn split_left(&self, w: f32) -> (Self, Self) {
        let w = w.clamp(0.0, self.w.max(0.0));
        (
            Self::new(self.x, self.y, w, self.h),
            Self::new(self.x + w, self.y, (self.w - w).max(0.0), self.h),
        )
    }

    /// `n` equal columns with `gap` between them (`geom.rs:401-415`).
    pub fn columns(&self, n: usize, gap: f32) -> Vec<Self> {
        if n == 0 {
            return Vec::new();
        }
        let gap = gap.max(0.0);
        let w = ((self.w - gap * (n as f32 - 1.0)) / n as f32).max(0.0);
        (0..n)
            .map(|i| Self::new(self.x + i as f32 * (w + gap), self.y, w, self.h))
            .collect()
    }

    /// Shrink by `dx` on each side and `dy` top/bottom (`geom.rs:377-387`).
    pub fn inset_xy(&self, dx: f32, dy: f32) -> Self {
        let (w, h) = ((self.w - 2.0 * dx).max(0.0), (self.h - 2.0 * dy).max(0.0));
        Self::new(
            self.x + (self.w - w) / 2.0,
            self.y + (self.h - h) / 2.0,
            w,
            h,
        )
    }

    /// The same rect moved by `dx`, `dy`.
    pub fn offset(&self, dx: f32, dy: f32) -> Self {
        Self::new(self.x + dx, self.y + dy, self.w, self.h)
    }

    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    pub fn center(&self) -> Point {
        Point::new(self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    /// Half-open on the right and bottom edges: a point on `x + w` is outside.
    /// That is what the input region needs, so two touching rects never both
    /// claim the same pixel.
    pub fn contains(&self, p: Point) -> bool {
        p.x >= self.x && p.x < self.right() && p.y >= self.y && p.y < self.bottom()
    }

    /// Shrink on every side by `d`. A rect smaller than `2d` collapses to zero
    /// around its centre instead of turning inside out.
    pub fn inset(&self, d: f32) -> Self {
        let (w, h) = ((self.w - 2.0 * d).max(0.0), (self.h - 2.0 * d).max(0.0));
        Self::new(
            self.x + (self.w - w) / 2.0,
            self.y + (self.h - h) / 2.0,
            w,
            h,
        )
    }

    /// Grow on every side by `d`.
    pub fn outset(&self, d: f32) -> Self {
        self.inset(-d)
    }

    pub fn is_empty(&self) -> bool {
        self.w <= 0.0 || self.h <= 0.0
    }
}

/// An sRGB colour with straight (not premultiplied) alpha.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const TRANSPARENT: Self = Self::rgba(0, 0, 0, 0);
    pub const BLACK: Self = Self::rgb(0, 0, 0);
    pub const WHITE: Self = Self::rgb(255, 255, 255);

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self::rgba(r, g, b, 255)
    }

    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// The same colour at another opacity; `0` is invisible, `255` opaque.
    pub const fn with_alpha(self, a: u8) -> Self {
        Self { a, ..self }
    }

    /// `t` of the way from `a` to `b` on every channel, alpha included
    /// (`Color::lerp` of the reference; `t` is clamped to `0..=1`).
    pub fn lerp(a: Self, b: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        let mix = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
        Self::rgba(mix(a.r, b.r), mix(a.g, b.g), mix(a.b, b.b), mix(a.a, b.a))
    }
}

/// The colours the pages paint with (`geom.rs:171-199` of the reference),
/// as the reference writes them: white at some opacity on the black island.
pub mod palette {
    use super::Color;

    pub const ISLAND: Color = Color::rgb(0, 0, 0);
    pub const BORDER: Color = Color::rgba(255, 255, 255, 18);
    pub const TEXT: Color = Color::rgba(255, 255, 255, 245);
    pub const TEXT_DIM: Color = Color::rgba(255, 255, 255, 158);
    pub const TEXT_FAINT: Color = Color::rgba(255, 255, 255, 128);
    /// A control the player does not offer (reference `palette::DISABLED`).
    pub const DISABLED: Color = Color::rgba(255, 255, 255, 77);
    pub const SURFACE: Color = Color::rgba(255, 255, 255, 20);
    pub const SURFACE_HOVER: Color = Color::rgba(255, 255, 255, 38);
    pub const TRACK: Color = Color::rgba(255, 255, 255, 41);
    pub const GREEN: Color = Color::rgb(0x30, 0xD1, 0x58);
    pub const ORANGE: Color = Color::rgb(0xFF, 0x9F, 0x0A);
    pub const RED: Color = Color::rgb(0xFF, 0x45, 0x3A);
    pub const BLUE: Color = Color::rgb(0x0A, 0x84, 0xFF);
    pub const CYAN: Color = Color::rgb(0x5A, 0xC8, 0xFA);
    pub const PURPLE: Color = Color::rgb(0xBF, 0x5A, 0xF2);
    pub const YELLOW: Color = Color::rgb(0xFF, 0xD6, 0x0A);
    pub const PINK: Color = Color::rgb(0xFF, 0x37, 0x5F);
    /// The page's accent until themes exist (`state.rs:909`: the system accent).
    pub const ACCENT: Color = BLUE;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_center_places_the_middle_on_the_point() {
        let r = Rect::from_center(Point::new(50.0, 20.0), 10.0, 4.0);
        assert_eq!(r, Rect::new(45.0, 18.0, 10.0, 4.0));
        assert_eq!(r.center(), Point::new(50.0, 20.0));
    }

    #[test]
    fn splits_never_leave_the_rect() {
        let r = Rect::new(10.0, 20.0, 100.0, 60.0);
        let (top, rest) = r.split_top(20.0);
        assert_eq!(top, Rect::new(10.0, 20.0, 100.0, 20.0));
        assert_eq!(rest, Rect::new(10.0, 40.0, 100.0, 40.0));
        let (bottom, above) = r.split_bottom(15.0);
        assert_eq!(bottom, Rect::new(10.0, 65.0, 100.0, 15.0));
        assert_eq!(above, Rect::new(10.0, 20.0, 100.0, 45.0));
        let (left, right) = r.split_left(30.0);
        assert_eq!(left, Rect::new(10.0, 20.0, 30.0, 60.0));
        assert_eq!(right, Rect::new(40.0, 20.0, 70.0, 60.0));
        // Over-splitting clamps instead of inverting.
        assert_eq!(r.split_top(999.0).1.h, 0.0);
    }

    #[test]
    fn columns_share_the_width_exactly() {
        let r = Rect::new(0.0, 0.0, 100.0, 10.0);
        let cols = r.columns(3, 5.0);
        assert_eq!(cols.len(), 3);
        assert!((cols[0].w - 30.0).abs() < 0.001);
        assert!((cols[2].right() - 100.0).abs() < 0.001);
        assert!((cols[1].x - cols[0].right() - 5.0).abs() < 0.001);
        assert!(r.columns(0, 5.0).is_empty());
    }

    #[test]
    fn inset_xy_keeps_the_center_and_offset_moves_it() {
        let r = Rect::new(10.0, 10.0, 100.0, 50.0);
        assert_eq!(r.inset_xy(5.0, 2.0), Rect::new(15.0, 12.0, 90.0, 46.0));
        assert_eq!(r.offset(3.0, -4.0), Rect::new(13.0, 6.0, 100.0, 50.0));
    }

    #[test]
    fn center_of_a_rect_is_the_middle_point() {
        let r = Rect::new(10.0, 20.0, 100.0, 40.0);
        assert_eq!(r.center(), Point::new(60.0, 40.0));
    }

    #[test]
    fn contains_is_half_open_on_the_far_edges() {
        let r = Rect::new(0.0, 0.0, 10.0, 10.0);
        assert!(r.contains(Point::new(0.0, 0.0)));
        assert!(r.contains(Point::new(9.999, 9.999)));
        assert!(!r.contains(Point::new(10.0, 5.0)));
        assert!(!r.contains(Point::new(5.0, 10.0)));
        assert!(!r.contains(Point::new(-0.001, 5.0)));
    }

    #[test]
    fn inset_and_outset_are_inverses() {
        let r = Rect::new(10.0, 10.0, 100.0, 50.0);
        assert_eq!(r.inset(4.0), Rect::new(14.0, 14.0, 92.0, 42.0));
        assert_eq!(r.inset(4.0).outset(4.0), r);
    }

    #[test]
    fn insetting_past_the_middle_collapses_instead_of_inverting() {
        let r = Rect::new(0.0, 0.0, 10.0, 6.0);
        let i = r.inset(10.0);
        assert!(i.is_empty());
        assert!(i.w >= 0.0 && i.h >= 0.0);
        assert_eq!(i.center(), r.center());
    }

    #[test]
    fn alpha_keeps_the_colour() {
        let c = Color::rgb(0xF0, 0x89, 0x2E).with_alpha(0);
        assert_eq!(c, Color::rgba(0xF0, 0x89, 0x2E, 0));
        assert_eq!(c.with_alpha(255), Color::rgb(0xF0, 0x89, 0x2E));
    }

    #[test]
    fn distance_is_euclidean() {
        let d = Point::new(0.0, 0.0).distance(Point::new(3.0, 4.0));
        assert!((d - 5.0).abs() < 1e-6);
    }
}
