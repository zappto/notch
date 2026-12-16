//! The Pill theme's island: a black capsule floating a little below the top
//! edge, every corner rounded, with a soft shadow under it
//! (`poni/src/pill/shape.rs`, `motion.rs`, `look.rs` PILL).
//!
//! Only the parts this build's surfaces use live here: the outline, the
//! shadow, the hover growth and the content offsets. Media, lyrics, HUDs and
//! notices arrive with the services that feed them.

use notch_core::geom::{Color, Point, Rect};

use crate::canvas::{Canvas, Seg};
use crate::island::Geom;
use crate::look::{self, Frame};

/// The island floats this far below the screen's top edge (`pill/mod.rs:45-46`).
pub const TOP_GAP: f32 = 8.0;
/// Room the surface keeps beside and below the body for the shadow
/// (`shape.rs:10-14`): the shadow reaches ~15 DIP side/below.
pub const MARGIN: f32 = 20.0;
/// The open card's corners (`expanded.rs:20-23`).
pub const OPEN_RADIUS: f32 = 40.0;

/// Classic's black, a hair brighter at the rim so the capsule holds its shape
/// on a dark screen (`look.rs:206-220`: white 0.10).
pub const GROUND: Color = Color::BLACK;
pub const BORDER: Color = Color::rgba(255, 255, 255, 26);

/// The resting pill under the pointer swells this much on every side, and
/// sinks this much so it reaches 2 DIP into the gap (`motion.rs:56-63`).
pub const HOVER_OUTSET: f32 = 3.0;
pub const HOVER_SINK: f32 = 1.0;
/// Incoming content drops this far as it fades in (Classic drops 6).
pub const CONTENT_DROP: f32 = 2.0;

/// The outline: every corner rounded, the radius clamped so a short island is
/// a capsule (`shape.rs:44-61`).
pub fn segments(body: Rect, radius: f32) -> Vec<Seg> {
    let r = radius.min(body.h / 2.0).min(body.w / 2.0).max(0.0);
    let (x0, y0, x1, y1) = (body.x, body.y, body.right(), body.bottom());
    vec![
        Seg::MoveTo(Point::new(x0 + r, y0)),
        Seg::LineTo(Point::new(x1 - r, y0)),
        Seg::ArcTo {
            rx: r,
            ry: r,
            rotation: 0.0,
            large: false,
            sweep: true,
            to: Point::new(x1, y0 + r),
        },
        Seg::LineTo(Point::new(x1, y1 - r)),
        Seg::ArcTo {
            rx: r,
            ry: r,
            rotation: 0.0,
            large: false,
            sweep: true,
            to: Point::new(x1 - r, y1),
        },
        Seg::LineTo(Point::new(x0 + r, y1)),
        Seg::ArcTo {
            rx: r,
            ry: r,
            rotation: 0.0,
            large: false,
            sweep: true,
            to: Point::new(x0, y1 - r),
        },
        Seg::LineTo(Point::new(x0, y0 + r)),
        Seg::ArcTo {
            rx: r,
            ry: r,
            rotation: 0.0,
            large: false,
            sweep: true,
            to: Point::new(x0 + r, y0),
        },
        Seg::Close,
    ]
}

/// The hairline's width in DIPs: whole pixels, one up to 150 %
/// (`shape.rs:73-78`).
pub fn hairline(scale: f32) -> f32 {
    let s = scale.max(0.25);
    (s + 0.25).floor().max(1.0) / s
}

/// The open card's frame, and the shorter side from which a body has it
/// (`shape.rs:126-135`).
pub const FRAME_MAX: f32 = 5.0;
const FRAME_GROWN: f32 = 150.0;
/// How far the frame's shadow on the pane reaches below its top edge (DIPs),
/// and how dark it starts there.
const PANE_SHADE: f32 = 5.0;
const PANE_SHADE_ALPHA: f32 = 0.16;
/// How far the light takes the frame's face toward its lit colour at the
/// top, and toward its unlit one at the bottom.
const FRAME_LIT: f32 = 0.85;
const FRAME_UNLIT: f32 = 0.7;

/// The floating body: the rounded outline over its soft shadow, filled and
/// (when asked) outlined. A look with a frame (Diorama's) draws the body as
/// that frame round a pane instead (`shape.rs:92-99`).
pub fn draw_body(c: &mut impl Canvas, body: Rect, radius: f32, with_border: bool, scale: f32) {
    if let Some(frame) = c.look().frame {
        draw_framed_body(c, body, radius, with_border, scale, &frame);
        return;
    }
    draw_shadow(c, body, radius, Color::BLACK);
    let segs = segments(body, radius);
    let border = with_border.then_some((BORDER, hairline(scale)));
    c.path(&segs, Some(GROUND), border);
}

/// The soft shadow under the floating body (`shape.rs:16-42`): a few rounded
/// rings falling away from the edge, the key shadow plus a tighter contact
/// one. Drawn before the body, so only the halo outside it remains.
///
/// The reference's software renderer skips it because its layered window
/// takes the mouse wherever the pixels aren't clear; our input region is a
/// separate shape, so the shadow cannot swallow a click.
/// The shadow falls this far below the body (`shape.rs:17`).
const SHADOW_DROP: f32 = 4.0;

/// The reference's ramp (`shape.rs:29-42`): opacity by distance from the
/// body's edge in DIPs (negative inside it), the spec's key shadow (black
/// 0.32, 4 down, sigma 6) and contact shadow (0.20, 1 down, sigma 1.5) in one
/// curve, cut to 0 at 15 DIP. It starts 6 inside, so it reaches under the
/// opaque body's edge; deeper in, the body covers it.
const SHADOW_RAMP: [(f32, f32); 12] = [
    (-6.0, 0.4121),
    (-5.0, 0.3906),
    (-4.25, 0.3641),
    (-3.25, 0.3136),
    (-1.75, 0.2292),
    (-0.75, 0.1869),
    (0.5, 0.1510),
    (3.25, 0.0941),
    (6.0, 0.0508),
    (8.75, 0.0232),
    (12.0, 0.0073),
    (15.0, 0.0),
];

pub fn draw_shadow(c: &mut impl Canvas, body: Rect, radius: f32, color: Color) {
    let cast = f32::from(color.a) / 255.0;
    if cast <= 0.0 {
        return;
    }
    // Bands from the outside in. Each band is a ring (outer edge clockwise,
    // inner edge counter-clockwise, so the inner one is a hole): only the
    // visible strip is filled, not the whole card twelve times. The band's
    // alpha is the step that makes the stack composite to the ramp's value
    // there, so the bands read as one gradient instead of adding up.
    let mut covered = 0.0f32;
    let mut outer: Option<f32> = None;
    for (reach, target) in SHADOW_RAMP.iter().rev() {
        let want = (target * cast).min(1.0);
        let step = if covered >= 1.0 {
            0.0
        } else {
            1.0 - (1.0 - want) / (1.0 - covered)
        };
        covered = want;
        let alpha = (step * 255.0).round() as u8;
        if let Some(inner) = outer {
            if alpha > 0 {
                let (outer_rect, inner_rect) = (
                    body.outset(*reach).offset(0.0, SHADOW_DROP),
                    body.outset(inner).offset(0.0, SHADOW_DROP),
                );
                let mut segs = segments(outer_rect, radius + *reach);
                segs.extend(segments_ccw(inner_rect, radius + inner));
                let ink = color.with_alpha(alpha);
                c.fill_path(&segs, ink);
            }
        }
        outer = Some(*reach);
    }
    // The last stop (the body's own edge) closes the innermost band; its hole
    // sits deep inside the opaque body, so the edge is not left pale.
    if let Some(inner) = outer {
        let (outer_rect, inner_rect) = (
            body.outset(inner).offset(0.0, SHADOW_DROP),
            body.outset(SHADOW_RAMP[0].0).offset(0.0, SHADOW_DROP),
        );
        let ink = color.with_alpha((covered * 255.0).round() as u8);
        if ink.a > 0 {
            let mut segs = segments(outer_rect, radius + inner);
            segs.extend(segments_ccw(inner_rect, radius + SHADOW_RAMP[0].0));
            c.fill_path(&segs, ink);
        }
    }
}

/// The same outline as [`segments`], counter-clockwise, so it cuts a hole in
/// a path filled with the non-zero rule.
fn segments_ccw(body: Rect, radius: f32) -> Vec<Seg> {
    let r = radius.min(body.h / 2.0).min(body.w / 2.0).max(0.0);
    let (x0, y0, x1, y1) = (body.x, body.y, body.right(), body.bottom());
    let arc = |to: Point| Seg::ArcTo {
        rx: r,
        ry: r,
        rotation: 0.0,
        large: false,
        sweep: false,
        to,
    };
    vec![
        Seg::MoveTo(Point::new(x0 + r, y0)),
        arc(Point::new(x0, y0 + r)),
        Seg::LineTo(Point::new(x0, y1 - r)),
        arc(Point::new(x0 + r, y1)),
        Seg::LineTo(Point::new(x1 - r, y1)),
        arc(Point::new(x1, y1 - r)),
        Seg::LineTo(Point::new(x1, y0 + r)),
        arc(Point::new(x1 - r, y0)),
        Seg::LineTo(Point::new(x0 + r, y0)),
        Seg::Close,
    ]
}

/// The frame's thickness (DIPs): the resting picture's bezel at its height,
/// growing to [`FRAME_MAX`] for the open card, so the pill's frame turns
/// into the card's as the island opens (`shape.rs:126-135`).
fn frame_width(w: f32, h: f32) -> f32 {
    let t = ((w.min(h) - notch_diorama::H) / (FRAME_GROWN - notch_diorama::H)).clamp(0.0, 1.0);
    notch_diorama::BEZEL + (FRAME_MAX - notch_diorama::BEZEL) * t
}

/// The Diorama island's body (`shape.rs:152-186`): the picture's raised frame
/// round a pane, lit at the top, its face at mid-height and turned away from
/// the light at the bottom; the pane is the look's ground, with the frame's
/// soft shadow along its top edge and a firm line round the outside. The
/// frame's own colours are drawn as they are, not through the look.
fn draw_framed_body(
    c: &mut impl Canvas,
    body: Rect,
    radius: f32,
    with_border: bool,
    scale: f32,
    frame: &Frame,
) {
    let ground = c.look().paint(GROUND).with_alpha(255);
    let line = with_border.then(|| c.look().paint(BORDER));
    let fw = frame_width(body.w, body.h)
        .min(body.h / 2.0)
        .min(body.w / 2.0);
    let inner = body.inset(fw);
    let lit = Color::lerp(frame.face, frame.lit, FRAME_LIT);
    let unlit = Color::lerp(frame.face, frame.unlit, FRAME_UNLIT);
    let shaded = Color::lerp(ground, frame.shade, PANE_SHADE_ALPHA);
    let r = radius.min(body.h / 2.0).min(body.w / 2.0).max(0.0);
    c.with_look(look::classic(), |c| {
        draw_shadow(c, body, radius, frame.shadow);
        c.fill_path_stops(
            &segments(body, r),
            body.y,
            body.bottom(),
            &[(0.0, lit), (0.5, frame.face), (1.0, unlit)],
        );
        if inner.w > 0.0 && inner.h > 0.0 {
            let reach = PANE_SHADE.min(inner.h);
            c.fill_path_stops(
                &segments(inner, (r - fw).max(0.0)),
                inner.y,
                inner.y + reach,
                &[(0.0, shaded), (1.0, ground)],
            );
        }
        if let Some(b) = line {
            hairline_round(c, body, r, b, scale);
        }
    });
}

/// A `border` hairline all the way round, just inside `body`'s edge
/// (`shape.rs:111-115`).
fn hairline_round(c: &mut impl Canvas, body: Rect, r: f32, b: Color, scale: f32) {
    let w = hairline(scale);
    let ink = b.with_alpha(((b.a as f32 / 255.0 / w).min(1.0) * 255.0) as u8);
    c.path(
        &segments(body.inset(w / 2.0), r - w / 2.0),
        None,
        Some((ink, w)),
    );
}

/// The resting island `g` under the pointer (`motion.rs:56-66`).
pub fn hover_geom(g: Geom) -> Geom {
    let d = HOVER_OUTSET;
    Geom::new(g.w + 2.0 * d, g.h + 2.0 * d, g.r + d).below(g.dy - d + HOVER_SINK)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_outline_is_a_rounded_rect_with_nine_segments() {
        let body = Rect::new(20.0, 8.0, 152.0, 32.0);
        let segs = segments(body, 16.0);
        assert_eq!(segs.len(), 10, "move, four sides and arcs, close");
        assert_eq!(segs[0], Seg::MoveTo(Point::new(36.0, 8.0)));
        assert!(matches!(segs.last(), Some(Seg::Close)));
    }

    #[test]
    fn a_radius_past_half_the_height_is_a_capsule() {
        let body = Rect::new(0.0, 0.0, 100.0, 32.0);
        let segs = segments(body, 400.0);
        assert!(matches!(
            segs[2],
            Seg::ArcTo {
                rx: 16.0,
                ry: 16.0,
                ..
            }
        ));
    }

    #[test]
    fn hover_grows_every_side_and_sinks_two_into_the_gap() {
        let g = Geom::new(152.0, 32.0, 16.0).below(8.0);
        let h = hover_geom(g);
        assert_eq!((h.w, h.h, h.r), (158.0, 38.0, 19.0));
        assert_eq!(h.dy, 6.0, "8 - 3 + 1");
    }

    #[test]
    fn the_hairline_is_whole_device_pixels() {
        // Width in DIPs times the scale = whole device pixels: one up to
        // 150 %, two from 175 % (`shape.rs:73-78`).
        for (scale, pixels) in [(1.0, 1.0), (1.5, 1.0), (1.75, 2.0), (2.0, 2.0), (3.0, 3.0)] {
            let px = hairline(scale) * scale;
            assert!((px - pixels).abs() < 0.001, "{scale}: {px}");
        }
    }
}
