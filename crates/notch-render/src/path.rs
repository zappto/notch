//! Turning the UI's path segments into tiny-skia paths.
//!
//! Arcs are the only tricky part: SVG arcs are endpoint-based with radii,
//! rotation and flags, while tiny-skia only takes cubics. The conversion below
//! is the standard endpoint → centre → cubic one, split at 90°, so a quarter
//! turn is one cubic and a full circle is four.

use notch_core::geom::{Point, Rect};
use notch_ui::canvas::Seg;
use tiny_skia::{Path, PathBuilder};

use std::f32::consts::{FRAC_PI_2, TAU};

type Control = (Point, Point, Point);

/// Build a tiny-skia path from the UI's segments. `None` when nothing usable
/// was added (an empty path, which tiny-skia refuses to fill).
pub fn build(segs: &[Seg]) -> Option<Path> {
    let mut b = PathBuilder::new();
    let mut at = Point::new(0.0, 0.0);

    for seg in segs {
        match *seg {
            Seg::MoveTo(p) => {
                b.move_to(p.x, p.y);
                at = p;
            }
            Seg::LineTo(p) => {
                b.line_to(p.x, p.y);
                at = p;
            }
            Seg::CubicTo(c1, c2, p) => {
                b.cubic_to(c1.x, c1.y, c2.x, c2.y, p.x, p.y);
                at = p;
            }
            Seg::ArcTo {
                rx,
                ry,
                rotation,
                large,
                sweep,
                to,
            } => {
                let cubics = arc_cubics(at, rx, ry, rotation, large, sweep, to);
                if cubics.is_empty() {
                    b.line_to(to.x, to.y);
                } else {
                    for (c1, c2, p) in cubics {
                        b.cubic_to(c1.x, c1.y, c2.x, c2.y, p.x, p.y);
                    }
                }
                at = to;
            }
            Seg::Close => b.close(),
        }
    }

    b.finish()
}

/// A rounded rectangle. A radius past half the shorter side makes a capsule.
pub fn rrect(r: Rect, radius: f32) -> Option<Path> {
    let rad = radius.min(r.w / 2.0).min(r.h / 2.0).max(0.0);
    let mut b = PathBuilder::new();
    let (x0, y0, x1, y1) = (r.x, r.y, r.right(), r.bottom());

    if rad <= 0.0 {
        b.push_rect(rect(x0, y0, r.w, r.h)?);
        return b.finish();
    }

    b.move_to(x0 + rad, y0);
    b.line_to(x1 - rad, y0);
    b.cubic_to(
        x1 - rad + rad * KAPPA,
        y0,
        x1,
        y0 + rad - rad * KAPPA,
        x1,
        y0 + rad,
    );
    b.line_to(x1, y1 - rad);
    b.cubic_to(
        x1,
        y1 - rad + rad * KAPPA,
        x1 - rad + rad * KAPPA,
        y1,
        x1 - rad,
        y1,
    );
    b.line_to(x0 + rad, y1);
    b.cubic_to(
        x0 + rad - rad * KAPPA,
        y1,
        x0,
        y1 - rad + rad * KAPPA,
        x0,
        y1 - rad,
    );
    b.line_to(x0, y0 + rad);
    b.cubic_to(
        x0,
        y0 + rad - rad * KAPPA,
        x0 + rad - rad * KAPPA,
        y0,
        x0 + rad,
        y0,
    );
    b.close();
    b.finish()
}

/// A circular arc: `start` and `sweep` in turns (1 = a full circle), clockwise
/// from twelve o'clock.
pub fn circle_arc(c: Point, radius: f32, start: f32, sweep: f32) -> Vec<Control> {
    let sweep = sweep.clamp(-4.0, 4.0);
    if radius <= 0.0 || sweep == 0.0 {
        return Vec::new();
    }

    let begin = start * TAU - FRAC_PI_2;
    let total = sweep * TAU;
    let steps = ((total.abs() / FRAC_PI_2).ceil() as usize).max(1);
    let delta = total / steps as f32;

    let mut out = Vec::with_capacity(steps);
    for i in 0..steps {
        let a0 = begin + delta * i as f32;
        let a1 = a0 + delta;
        let alpha = 4.0 / 3.0 * (delta / 4.0).tan();

        let (s0, c0) = a0.sin_cos();
        let (s1, c1) = a1.sin_cos();

        let d0 = Point::new(
            c.x + radius * (c0 - alpha * s0),
            c.y + radius * (s0 + alpha * c0),
        );
        let d1 = Point::new(
            c.x + radius * (c1 + alpha * s1),
            c.y + radius * (s1 - alpha * c1),
        );
        let end = Point::new(c.x + radius * c1, c.y + radius * s1);
        out.push((d0, d1, end));
    }
    out
}

/// Endpoint-parameterised elliptical arc → cubics (SVG 1.1 F.6.5).
fn arc_cubics(
    from: Point,
    rx: f32,
    ry: f32,
    rotation: f32,
    large: bool,
    sweep: bool,
    to: Point,
) -> Vec<Control> {
    let (mut rx, mut ry) = (rx.abs(), ry.abs());
    if rx == 0.0 || ry == 0.0 || (from.x == to.x && from.y == to.y) {
        return Vec::new();
    }

    let (sin_p, cos_p) = rotation.sin_cos();
    let dx2 = (from.x - to.x) / 2.0;
    let dy2 = (from.y - to.y) / 2.0;
    let x1p = cos_p * dx2 + sin_p * dy2;
    let y1p = -sin_p * dx2 + cos_p * dy2;

    // Scale the radii up when they are too small to reach.
    let lambda = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
    if lambda > 1.0 {
        let s = lambda.sqrt();
        rx *= s;
        ry *= s;
    }

    let (rx2, ry2) = (rx * rx, ry * ry);
    let denom = rx2 * y1p * y1p + ry2 * x1p * x1p;
    let mut coef = if denom == 0.0 {
        0.0
    } else {
        ((rx2 * ry2 - rx2 * y1p * y1p - ry2 * x1p * x1p) / denom)
            .max(0.0)
            .sqrt()
    };
    if large == sweep {
        coef = -coef;
    }

    let cxp = coef * rx * y1p / ry;
    let cyp = -coef * ry * x1p / rx;
    let cx = cos_p * cxp - sin_p * cyp + (from.x + to.x) / 2.0;
    let cy = sin_p * cxp + cos_p * cyp + (from.y + to.y) / 2.0;

    let ux = (x1p - cxp) / rx;
    let uy = (y1p - cyp) / ry;
    let vx = (-x1p - cxp) / rx;
    let vy = (-y1p - cyp) / ry;

    let theta = uy.atan2(ux);
    let mut delta = (ux * vy - uy * vx).atan2(ux * vx + uy * vy);
    if !sweep && delta > 0.0 {
        delta -= TAU;
    } else if sweep && delta < 0.0 {
        delta += TAU;
    }

    let steps = ((delta.abs() / FRAC_PI_2).ceil() as usize).max(1);
    let step = delta / steps as f32;

    let map = |x: f32, y: f32| {
        Point::new(
            cx + cos_p * rx * x - sin_p * ry * y,
            cy + sin_p * rx * x + cos_p * ry * y,
        )
    };

    let mut out = Vec::with_capacity(steps);
    for i in 0..steps {
        let a0 = theta + step * i as f32;
        let a1 = a0 + step;
        let alpha = 4.0 / 3.0 * (step / 4.0).tan();

        let (s0, c0) = a0.sin_cos();
        let (s1, c1) = a1.sin_cos();

        let d0 = map(c0 - alpha * s0, s0 + alpha * c0);
        let d1 = map(c1 + alpha * s1, s1 - alpha * c1);
        let end = map(c1, s1);
        out.push((d0, d1, end));
    }
    out
}

/// Bounding rect as a tiny-skia `Rect`, `None` when the size is not finite or
/// not positive (tiny-skia refuses those).
pub fn rect(x: f32, y: f32, w: f32, h: f32) -> Option<tiny_skia::Rect> {
    tiny_skia::Rect::from_xywh(x, y, w.max(0.0), h.max(0.0))
}

/// f32 cubic-to-arc constant for a quarter circle.
const KAPPA: f32 = 0.552_284_8;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quarter_arc_ends_where_it_says() {
        let from = Point::new(0.0, -10.0);
        let to = Point::new(10.0, 0.0);
        let c = arc_cubics(from, 10.0, 10.0, 0.0, false, true, to);
        assert_eq!(c.len(), 1);
        assert!((c[0].2.x - 10.0).abs() < 1e-3 && (c[0].2.y).abs() < 1e-3);
    }

    #[test]
    fn a_full_circle_is_four_cubics_and_ends_at_the_start() {
        let from = Point::new(0.0, -10.0);
        let c = arc_cubics(from, 10.0, 10.0, 0.0, false, true, from);
        // Same endpoints: the degenerate guard returns nothing.
        assert!(c.is_empty());

        let c = circle_arc(Point::new(0.0, 0.0), 10.0, 0.0, 1.0);
        assert_eq!(c.len(), 4);
        assert!((c[3].2.x).abs() < 1e-3 && (c[3].2.y + 10.0).abs() < 1e-3);
    }

    #[test]
    fn an_arc_with_zero_radius_is_a_straight_line() {
        let c = arc_cubics(
            Point::new(0.0, 0.0),
            0.0,
            5.0,
            0.0,
            false,
            true,
            Point::new(10.0, 0.0),
        );
        assert!(c.is_empty());
    }

    #[test]
    fn a_rounded_rect_builds_and_a_capsule_clamps() {
        assert!(rrect(Rect::new(0.0, 0.0, 40.0, 20.0), 6.0).is_some());
        let capsule = rrect(Rect::new(0.0, 0.0, 40.0, 20.0), 99.0).unwrap();
        let b = capsule.bounds();
        assert!(b.left() >= -0.001 && b.right() <= 40.001);
    }

    #[test]
    fn segments_build_a_path_and_an_empty_one_is_none() {
        let segs = vec![
            Seg::MoveTo(Point::new(0.0, 0.0)),
            Seg::LineTo(Point::new(10.0, 0.0)),
            Seg::Close,
        ];
        assert!(build(&segs).is_some());
        assert!(build(&[]).is_none());
    }
}
