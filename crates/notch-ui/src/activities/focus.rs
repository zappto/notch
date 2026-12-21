use notch_core::datetime::fmt_countdown;
use notch_core::geom::{palette, Color, Point, Rect};
use notch_core::pomodoro::Pomodoro;

use crate::canvas::{Canvas, Seg, TextStyle, Weight};
use crate::island::SHOULDER;
use crate::pages::focus::phase_color;

pub const W: f32 = 104.0;
const RING_R: f32 = 8.0;
const RING_W: f32 = 2.5;
const RING_X: f32 = 21.0;
const TEXT_GAP: f32 = 7.0;
const PAD: f32 = 12.0;
const BORDER_W: f32 = 2.5;
const BORDER_INSET: f32 = 1.5;
const TRACK: Color = Color::rgba(255, 255, 255, 30);

pub fn size(floating: bool) -> (f32, f32, f32) {
    if floating {
        (W, 32.0, 16.0)
    } else {
        (W, 30.0, 14.0)
    }
}

pub fn ring_hit(body: Rect, at: Point) -> bool {
    let ring = Point::new(body.x + RING_X, body.center().y);
    (at.x - ring.x).hypot(at.y - ring.y) <= RING_R + 6.0
}

pub fn draw(c: &mut impl Canvas, body: Rect, pomodoro: &Pomodoro, now: f64) {
    if !pomodoro.is_active() {
        return;
    }
    let paused = !pomodoro.is_running();
    let color = phase_color(pomodoro.phase);
    let arc = if paused { color.with_alpha(140) } else { color };
    let ring = Point::new(body.x + RING_X, body.center().y);
    let remaining = (1.0 - pomodoro.progress(now)).clamp(0.0, 1.0);
    c.ring(ring, RING_R, RING_W, remaining, palette::TRACK, arc);
    let countdown = fmt_countdown(pomodoro.remaining(now));
    let style = TextStyle::body()
        .weight(Weight::Semibold)
        .tabular(true)
        .align(crate::canvas::Align::Center)
        .color(if paused {
            palette::TEXT_DIM
        } else {
            palette::TEXT
        });
    let x = body.x + RING_X + RING_R + TEXT_GAP;
    c.text_centered(
        &countdown,
        Rect::new(x, body.y, (body.right() - PAD - x).max(0.0), body.h),
        &style,
    );
}

pub fn draw_border(
    c: &mut impl Canvas,
    body: Rect,
    radius: f32,
    floating: bool,
    pomodoro: &Pomodoro,
    now: f64,
) {
    if !pomodoro.is_active() {
        return;
    }
    let geo = Geometry::border(body, radius, floating);
    c.path(&geo.track(), None, Some((TRACK, BORDER_W)));
    let paused = !pomodoro.is_running();
    let color = phase_color(pomodoro.phase);
    let color = if paused { color.with_alpha(140) } else { color };
    let remaining = (1.0 - pomodoro.progress(now)).clamp(0.0, 1.0);
    let arc = geo.arc(remaining);
    if arc.len() > 1 {
        c.path(&arc, None, Some((color, BORDER_W)));
    }
}

enum Piece {
    Line(Point, Point),
    Arc { c: Point, r: f32, a0: f32, a1: f32 },
}

impl Piece {
    fn len(&self) -> f32 {
        match *self {
            Piece::Line(a, b) => (b.x - a.x).hypot(b.y - a.y),
            Piece::Arc { r, a0, a1, .. } => r * (a1 - a0).abs(),
        }
    }

    fn at(&self, t: f32) -> Point {
        match *self {
            Piece::Line(a, b) => Point::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t),
            Piece::Arc { c, r, a0, a1 } => {
                let a = a0 + (a1 - a0) * t;
                Point::new(c.x + r * a.cos(), c.y + r * a.sin())
            }
        }
    }
}

struct Geometry {
    pieces: Vec<Piece>,
    total: f32,
    floating: bool,
}

impl Geometry {
    fn border(body: Rect, radius: f32, floating: bool) -> Self {
        let b = body.inset(BORDER_INSET);
        let r = (radius - BORDER_INSET).clamp(0.0, (b.h / 2.0).min(b.w / 2.0));
        let pieces = if floating {
            let (x0, x1) = (b.x, b.right());
            let (y0, y1) = (b.y, b.bottom());
            let cx = b.center().x;
            let (pi, tau) = (std::f32::consts::PI, std::f32::consts::TAU);
            vec![
                Piece::Line(Point::new(cx, y1), Point::new(x0 + r, y1)),
                Piece::Arc {
                    c: Point::new(x0 + r, y1 - r),
                    r,
                    a0: pi / 2.0,
                    a1: pi,
                },
                Piece::Line(Point::new(x0, y1 - r), Point::new(x0, y0 + r)),
                Piece::Arc {
                    c: Point::new(x0 + r, y0 + r),
                    r,
                    a0: pi,
                    a1: 3.0 * pi / 2.0,
                },
                Piece::Line(Point::new(x0 + r, y0), Point::new(x1 - r, y0)),
                Piece::Arc {
                    c: Point::new(x1 - r, y0 + r),
                    r,
                    a0: 3.0 * pi / 2.0,
                    a1: tau,
                },
                Piece::Line(Point::new(x1, y0 + r), Point::new(x1, y1 - r)),
                Piece::Arc {
                    c: Point::new(x1 - r, y1 - r),
                    r,
                    a0: 0.0,
                    a1: pi / 2.0,
                },
                Piece::Line(Point::new(x1 - r, y1), Point::new(cx, y1)),
            ]
        } else {
            let top = SHOULDER.min(b.h);
            let y1 = b.bottom();
            let y_line = (y1 - r).max(top);
            let pi = std::f32::consts::PI;
            vec![
                Piece::Line(Point::new(b.x, top), Point::new(b.x, y_line)),
                Piece::Arc {
                    c: Point::new(b.x + r, y_line),
                    r,
                    a0: pi,
                    a1: pi / 2.0,
                },
                Piece::Line(Point::new(b.x + r, y1), Point::new(b.right() - r, y1)),
                Piece::Arc {
                    c: Point::new(b.right() - r, y_line),
                    r,
                    a0: pi / 2.0,
                    a1: 0.0,
                },
                Piece::Line(Point::new(b.right(), y_line), Point::new(b.right(), top)),
            ]
        };
        let total = pieces.iter().map(Piece::len).sum();
        Self {
            pieces,
            total,
            floating,
        }
    }

    fn point(&self, mut s: f32) -> Point {
        for piece in &self.pieces {
            let len = piece.len();
            if s <= len {
                return piece.at(if len > 0.0 {
                    (s / len).clamp(0.0, 1.0)
                } else {
                    0.0
                });
            }
            s -= len;
        }
        self.pieces
            .last()
            .map_or(Point::new(0.0, 0.0), |p| p.at(1.0))
    }

    fn sample(&self, start: f32, len: f32) -> Vec<Seg> {
        if len <= 0.0 {
            return Vec::new();
        }
        let steps = ((len / 2.0).ceil() as usize).max(1);
        let mut out = Vec::with_capacity(steps + 1);
        for i in 0..=steps {
            let mut s = start + len * i as f32 / steps as f32;
            if self.floating {
                s = s.rem_euclid(self.total);
            } else {
                s = s.clamp(0.0, self.total);
            }
            let p = self.point(s);
            out.push(if i == 0 {
                Seg::MoveTo(p)
            } else {
                Seg::LineTo(p)
            });
        }
        out
    }

    fn track(&self) -> Vec<Seg> {
        self.sample(0.0, self.total)
    }

    fn arc(&self, remaining: f32) -> Vec<Seg> {
        let len = remaining.clamp(0.0, 1.0) * self.total;
        if len <= 0.0005 {
            return Vec::new();
        }
        let start = if self.floating {
            self.total - len / 2.0
        } else {
            (self.total - len) / 2.0
        };
        self.sample(start, len)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_size_matches_the_resting_islands() {
        assert_eq!(size(true), (W, 32.0, 16.0));
        assert_eq!(size(false), (W, 30.0, 14.0));
    }

    #[test]
    fn the_border_arc_recedes_around_the_bottom() {
        let body = Rect::new(0.0, 0.0, 104.0, 32.0);
        for floating in [true, false] {
            let b = if floating {
                body
            } else {
                Rect::new(0.0, 0.0, 84.0, 30.0)
            };
            let geo = Geometry::border(b, if floating { 16.0 } else { 14.0 }, floating);
            assert!(geo.total > 50.0, "{floating}: {}", geo.total);
            assert!(geo.arc(0.0).is_empty());
            let full = geo.arc(1.0);
            let half = geo.arc(0.5);
            assert!(full.len() > half.len() && half.len() > 2, "{floating}");
            let lo = b.y + BORDER_INSET;
            let hi = b.bottom() - BORDER_INSET;
            for seg in &half {
                let (Seg::MoveTo(p) | Seg::LineTo(p)) = *seg else {
                    panic!("only points");
                };
                assert!(p.y >= b.center().y - 0.1, "{floating}: {p:?}");
                assert!(p.y <= hi + 0.01 && p.y >= lo - 0.01, "{floating}: {p:?}");
            }
            let quirk = geo.arc(0.25);
            assert!(quirk.len() < half.len());
            let xs: Vec<f32> = quirk
                .iter()
                .filter_map(|s| match *s {
                    Seg::MoveTo(p) | Seg::LineTo(p) => Some(p.x),
                    _ => None,
                })
                .collect();
            let (min, max) = (
                xs.iter().copied().fold(f32::MAX, f32::min),
                xs.iter().copied().fold(f32::MIN, f32::max),
            );
            assert!((min + max) / 2.0 - b.center().x < 2.0, "{floating}");
        }
    }
}
