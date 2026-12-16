//! Island geometry: the silhouette, its hit test, and the input region.
//!
//! One rule runs through this module: what is drawn and what takes the pointer
//! are the same shape. `notch_segments` draws it, `in_notch` answers for a
//! point, and `input_rows` turns the answer into rectangles the compositor can
//! use. If one of the three changes, all three change together.

use notch_core::geom::{Point, Rect};

use crate::canvas::Seg;

/// Concave flare where the island meets the top edge of the screen.
pub const SHOULDER: f32 = 9.0;

/// Room the surface keeps around the body on each side. `SHOULDER +
/// HIT_MARGIN` is even (20) so the body's edge lands on a whole pixel at 150 %
/// scaling.
pub const HIT_MARGIN: f32 = 11.0;

/// The body's size. `dy` is how far the floating island sits below its gap.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geom {
    pub w: f32,
    pub h: f32,
    /// Bottom corner radius; every corner's while the island floats.
    pub r: f32,
    pub dy: f32,
}

impl Geom {
    pub const fn new(w: f32, h: f32, r: f32) -> Self {
        Self { w, h, r, dy: 0.0 }
    }

    pub const fn below(self, dy: f32) -> Self {
        Self { dy, ..self }
    }
}

/// The outline: flat top, concave shoulders flaring into the top edge, body
/// with rounded bottom corners.
///
/// The top edge is the surface's own `y = 0`: the surface is placed flush with
/// the top of the screen, so the shoulders meet the edge exactly.
pub fn notch_segments(body: Rect, radius: f32, shoulder: f32) -> Vec<Seg> {
    let s = shoulder.max(0.0);
    let r = radius.min(body.h).min(body.w / 2.0).max(0.0);
    let (x0, x1, y1) = (body.x, body.right(), body.bottom());

    let mut segs = vec![Seg::MoveTo(Point::new(x0 - s, 0.0))];
    if s > 0.0 {
        segs.push(Seg::ArcTo {
            rx: s,
            ry: s,
            rotation: 0.0,
            large: false,
            sweep: true,
            to: Point::new(x0, s.min(body.h)),
        });
    }
    segs.push(Seg::LineTo(Point::new(x0, (y1 - r).max(0.0))));
    segs.push(Seg::ArcTo {
        rx: r,
        ry: r,
        rotation: 0.0,
        large: false,
        sweep: false,
        to: Point::new(x0 + r, y1),
    });
    segs.push(Seg::LineTo(Point::new(x1 - r, y1)));
    segs.push(Seg::ArcTo {
        rx: r,
        ry: r,
        rotation: 0.0,
        large: false,
        sweep: false,
        to: Point::new(x1, (y1 - r).max(0.0)),
    });
    segs.push(Seg::LineTo(Point::new(x1, s.min(body.h))));
    if s > 0.0 {
        segs.push(Seg::ArcTo {
            rx: s,
            ry: s,
            rotation: 0.0,
            large: false,
            sweep: true,
            to: Point::new(x1 + s, 0.0),
        });
    }
    segs.push(Seg::Close);
    segs
}

/// The outline without its top edge: only the sides and the bottom, which is
/// what the border stroke uses. Stroking the closing top segment or the
/// shoulders would leave a seam against the screen edge (`gfx.rs:1868-1887`).
pub fn notch_border_segments(body: Rect, radius: f32, shoulder: f32) -> Vec<Seg> {
    let s = shoulder.max(0.0);
    let r = radius.min(body.h).min(body.w / 2.0).max(0.0);
    let (x0, x1, y1) = (body.x, body.right(), body.bottom());
    let top = s.min(body.h);

    vec![
        Seg::MoveTo(Point::new(x0, top)),
        Seg::LineTo(Point::new(x0, (y1 - r).max(top))),
        Seg::ArcTo {
            rx: r,
            ry: r,
            rotation: 0.0,
            large: false,
            sweep: false,
            to: Point::new(x0 + r, y1),
        },
        Seg::LineTo(Point::new(x1 - r, y1)),
        Seg::ArcTo {
            rx: r,
            ry: r,
            rotation: 0.0,
            large: false,
            sweep: false,
            to: Point::new(x1, (y1 - r).max(top)),
        },
        Seg::LineTo(Point::new(x1, top)),
    ]
}

/// What takes the pointer. The open island is a forgiving rectangle; the
/// resting island is its silhouette; the floating island is a capsule.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HitMask {
    pub rect: Option<Rect>,
    /// Body, bottom corner radius, shoulder.
    pub notch: Option<(Rect, f32, f32)>,
    /// Body, corner radius.
    pub pill: Option<(Rect, f32)>,
}

impl HitMask {
    pub fn bounds(&self) -> Option<Rect> {
        let a = self.rect;
        let b = self
            .notch
            .map(|(body, _, s)| Rect::new(body.x - s, body.y, body.w + 2.0 * s, body.h));
        let c = self.pill.map(|(body, _)| body);

        let mut out: Option<Rect> = None;
        for r in [a, b, c].into_iter().flatten() {
            out = Some(match out {
                None => r,
                Some(prev) => union(prev, r),
            });
        }
        out
    }

    pub fn contains(&self, p: Point) -> bool {
        self.rect.is_some_and(|r| r.contains(p))
            || self
                .pill
                .is_some_and(|(body, radius)| in_rounded_rect(body, radius, p))
            || self
                .notch
                .is_some_and(|(body, radius, shoulder)| in_notch(body, radius, shoulder, p))
    }
}

/// `p` inside `body` with every corner rounded.
pub fn in_rounded_rect(body: Rect, radius: f32, p: Point) -> bool {
    if !body.contains(p) {
        return false;
    }
    let r = radius.min(body.h / 2.0).min(body.w / 2.0).max(0.0);
    // max/min rather than clamp: while the capsule moves, `y + r` can round one
    // step past `bottom - r`, and clamp panics when its bounds cross.
    let cx = p.x.max(body.x + r).min(body.right() - r);
    let cy = p.y.max(body.y + r).min(body.bottom() - r);
    (p.x - cx).hypot(p.y - cy) <= r
}

/// `p` inside [`notch_segments`]: the body from the top edge down with rounded
/// bottom corners, plus the concave shoulders beside it.
///
/// Assumes the notch hangs from the surface's top edge (`body.y == 0`), which
/// is how the platform places it; the floating island uses
/// [`in_rounded_rect`] instead.
pub fn in_notch(body: Rect, radius: f32, shoulder: f32, p: Point) -> bool {
    if p.y < 0.0 || p.y >= body.bottom() {
        return false;
    }

    if p.x >= body.x && p.x < body.right() {
        let r = radius.min(body.h).min(body.w / 2.0).max(0.0);
        let cx = p.x.max(body.x + r).min(body.right() - r);
        let cy = p.y.min(body.bottom() - r);
        return (p.x - cx).hypot(p.y - cy) <= r;
    }

    // A shoulder: outside the ellipse that runs `shoulder` out along the edge
    // and `shoulder` down the body's side.
    let sw = shoulder.max(0.0);
    let sh = shoulder.max(0.0).min(body.h);
    let out = if p.x < body.x {
        body.x - p.x
    } else {
        p.x - body.right()
    };
    if sw <= 0.0 || sh <= 0.0 || out > sw || p.y >= sh {
        return false;
    }
    let (u, v) = ((sw - out) / sw, (sh - p.y) / sh);
    u * u + v * v >= 1.0
}

fn union(a: Rect, b: Rect) -> Rect {
    let (x0, y0) = (a.x.min(b.x), a.y.min(b.y));
    Rect::new(
        x0,
        y0,
        a.right().max(b.right()) - x0,
        a.bottom().max(b.bottom()) - y0,
    )
}

/// The mask as one rectangle per device-pixel row, for a `wl_region`.
///
/// Rows are walked at pixel centres, so an edge pixel the shape mostly covers
/// counts. The result is in DIPs; the platform multiplies by `scale` when it
/// hands it over.
pub fn input_rows(mask: &HitMask, scale: f32) -> Vec<Rect> {
    let Some(bounds) = mask.bounds() else {
        return Vec::new();
    };

    let px = 1.0 / scale.max(1.0);
    let row0 = (bounds.y * scale).floor() as i32;
    let row1 = (bounds.bottom() * scale).ceil() as i32;
    let col0 = (bounds.x * scale).floor() as i32;
    let col1 = (bounds.right() * scale).ceil() as i32;

    let mut out = Vec::new();
    for row in row0..row1 {
        let y = (row as f32 + 0.5) * px;
        let mut start: Option<i32> = None;
        for col in col0..col1 {
            let x = (col as f32 + 0.5) * px;
            let inside = mask.contains(Point::new(x, y));
            match (inside, start) {
                (true, None) => start = Some(col),
                (false, Some(from)) => {
                    out.push(row_rect(from, col, row, px));
                    start = None;
                }
                _ => {}
            }
        }
        if let Some(from) = start {
            out.push(row_rect(from, col1, row, px));
        }
    }
    out
}

fn row_rect(from: i32, to: i32, row: i32, px: f32) -> Rect {
    Rect::new(
        from as f32 * px,
        row as f32 * px,
        (to - from) as f32 * px,
        px,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(x: f32, y: f32) -> Point {
        Point::new(x, y)
    }

    #[test]
    fn outline_is_nine_segments_with_shoulders_and_seven_without() {
        let body = Rect::new(20.0, 0.0, 84.0, 30.0);
        let segs = notch_segments(body, 14.0, SHOULDER);
        assert_eq!(segs.len(), 9);
        assert_eq!(segs[0], Seg::MoveTo(pt(20.0 - SHOULDER, 0.0)));
        assert_eq!(*segs.last().unwrap(), Seg::Close);

        assert_eq!(notch_segments(body, 14.0, 0.0).len(), 7);
    }

    #[test]
    fn the_border_leaves_the_top_edge_and_shoulders_alone() {
        let body = Rect::new(20.0, 0.0, 84.0, 30.0);
        let segs = notch_border_segments(body, 14.0, SHOULDER);
        assert_eq!(segs.len(), 6, "no closing segment, no shoulders");
        assert_eq!(segs[0], Seg::MoveTo(pt(20.0, 9.0)));
        assert_eq!(*segs.last().unwrap(), Seg::LineTo(pt(104.0, 9.0)));
        assert!(!segs.iter().any(|s| matches!(s, Seg::Close)));
    }

    #[test]
    fn a_radius_past_half_the_body_is_a_capsule_not_a_lens() {
        let body = Rect::new(20.0, 0.0, 84.0, 20.0);
        let segs = notch_segments(body, 400.0, 0.0);
        // The radius clamps to half the height, never past it.
        assert!(matches!(
            segs[2],
            Seg::ArcTo {
                rx: 20.0,
                ry: 20.0,
                ..
            }
        ));
    }

    #[test]
    fn notch_contains_body_and_shoulders() {
        let body = Rect::new(100.0, 0.0, 84.0, 30.0);
        let m = HitMask {
            notch: Some((body, 14.0, SHOULDER)),
            ..Default::default()
        };
        assert!(
            m.contains(pt(142.0, 0.0)),
            "the body from the top edge down"
        );
        assert!(m.contains(pt(142.0, 29.5)), "down to the bottom edge");
        assert!(
            m.contains(pt(100.5, 0.5)),
            "the body's top corner is square"
        );
        assert!(!m.contains(pt(100.5, 29.5)), "bottom corners are round");
        assert!(m.contains(pt(99.0, 0.5)), "a shoulder beside the body");
        assert!(
            !m.contains(pt(99.0, 8.5)),
            "the shoulder thins down the side"
        );
        assert!(!m.contains(pt(91.5, 0.2)), "and out along the edge");
        assert!(!m.contains(pt(90.0, 0.0)), "past the shoulder");
        assert!(!m.contains(pt(142.0, 30.0)), "below");
    }

    #[test]
    fn a_body_shorter_than_the_shoulder_shrinks_the_shoulder_with_it() {
        let strip = Rect::new(100.0, 0.0, 150.0, 5.0);
        let m = HitMask {
            notch: Some((strip, 2.5, SHOULDER)),
            ..Default::default()
        };
        assert!(m.contains(pt(99.0, 0.5)));
        assert!(!m.contains(pt(99.0, 5.5)));
    }

    #[test]
    fn capsule_contains_its_shape_only() {
        let body = Rect::new(100.0, 8.0, 152.0, 32.0);
        let m = HitMask {
            pill: Some((body, 16.0)),
            ..Default::default()
        };
        assert!(m.contains(pt(176.0, 24.0)), "centre");
        assert!(m.contains(pt(100.5, 24.0)), "the left end's middle");
        assert!(m.contains(pt(251.5, 24.0)), "the right end's middle");
        assert!(!m.contains(pt(100.5, 8.5)), "the top-left corner is round");
        assert!(
            !m.contains(pt(251.5, 39.5)),
            "the bottom-right corner is round"
        );
        assert!(
            !m.contains(pt(99.5, 24.0)) && !m.contains(pt(252.0, 24.0)),
            "beside"
        );
        assert!(
            !m.contains(pt(176.0, 7.5)) && !m.contains(pt(176.0, 40.0)),
            "above and below"
        );

        // A radius past half the height is still a capsule.
        let big = HitMask {
            pill: Some((body, 40.0)),
            ..Default::default()
        };
        assert!(big.contains(pt(130.0, 9.0)) && !big.contains(pt(101.0, 9.0)));
    }

    #[test]
    fn a_moving_capsule_never_panics_the_hit_test() {
        let body = Rect::new(100.0, 5.903, 152.0, 38.169);
        let m = HitMask {
            pill: Some((body, 20.0)),
            ..Default::default()
        };
        assert!(m.contains(pt(176.0, 40.0)));

        for i in 0..400 {
            let (y, h) = (5.0 + i as f32 * 0.0173, 30.0 + i as f32 * 0.0311);
            let b = Rect::new(100.3, y, 151.7, h);
            let m = HitMask {
                notch: Some((b, h / 2.0, SHOULDER)),
                pill: Some((b, h / 2.0)),
                ..Default::default()
            };
            let _ = m.contains(pt(176.0, y + h * 0.75));
        }
    }

    #[test]
    fn bounds_cover_each_shape() {
        let body = Rect::new(100.0, 0.0, 84.0, 30.0);
        let notch = HitMask {
            notch: Some((body, 14.0, SHOULDER)),
            ..Default::default()
        };
        assert_eq!(
            notch.bounds(),
            Some(Rect::new(91.0, 0.0, 102.0, 30.0)),
            "Classic: the body and both shoulders"
        );

        let open = Rect::new(80.0, 0.0, 660.0, 245.0);
        assert_eq!(
            HitMask {
                rect: Some(open),
                ..Default::default()
            }
            .bounds(),
            Some(open)
        );
        assert_eq!(HitMask::default().bounds(), None);
    }

    #[test]
    fn input_rows_cover_the_shape_at_pixel_resolution() {
        let body = Rect::new(20.0, 0.0, 84.0, 30.0);
        let m = HitMask {
            notch: Some((body, 14.0, SHOULDER)),
            ..Default::default()
        };
        let rows = input_rows(&m, 1.0);

        assert_eq!(rows.len(), 30, "one rectangle per pixel row");
        for r in &rows {
            assert_eq!(r.h, 1.0);
            assert!(m.contains(r.center()), "row centre must be inside: {r:?}");
            assert!(r.x >= 11.0 - 0.001 && r.right() <= 133.0 + 0.001);
        }

        // The top row reaches into the shoulders, the bottom row does not.
        let top = rows.iter().find(|r| r.y == 0.0).unwrap();
        assert!(top.x < 20.0, "shoulder extends left of the body: {top:?}");
        let bottom = rows.iter().find(|r| r.y == 29.0).unwrap();
        assert!(bottom.x > 20.0, "bottom corner is round: {bottom:?}");
    }

    #[test]
    fn input_rows_follow_the_scale() {
        let body = Rect::new(20.0, 0.0, 84.0, 30.0);
        let m = HitMask {
            notch: Some((body, 14.0, SHOULDER)),
            ..Default::default()
        };
        let rows = input_rows(&m, 2.0);
        assert_eq!(rows.len(), 60);
        assert_eq!(rows[0].h, 0.5);
    }

    #[test]
    fn an_empty_mask_has_no_rows() {
        assert!(input_rows(&HitMask::default(), 1.0).is_empty());
    }
}
