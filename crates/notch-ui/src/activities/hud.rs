//! The pop-ups (`pill/hud.rs` and `activities::draw_hud`): volume, charging,
//! on battery, low battery and Bluetooth. A capsule with a glyph at the left
//! end, a label (or the volume's level bar) after it and the value or the
//! battery at the right one.
//!
//! The reference draws the same content twice: Classic's hanging pop-up
//! (316/300 x 40) and Pill's floating capsule (272/216 x 32). Both are here;
//! the platform picks by the theme.

use notch_core::geom::{palette, Color, Point, Rect};

use crate::canvas::{Canvas, TextStyle, Weight};
use crate::icons::{self, Icon};
use crate::island::{HudKind, HudTag};

use super::clock::battery_glyph;

/// Pill's capsule and Classic's hanging pop-up (`pill/hud.rs:18-22`,
/// `activities.rs:313-315`).
pub const PILL_H: f32 = 32.0;
pub const CLASSIC_H: f32 = 40.0;

/// Pill's left glyph, its 16-box 12 in; labels start past it
/// (`pill/hud.rs:28-41`).
const GLYPH: f32 = 16.0;
const GLYPH_X: f32 = 12.0;
const BATTERY_ICON: f32 = 20.0;
const TEXT_X: f32 = 36.0;
const TRACK_X: f32 = 40.0;
const VALUE_INSET: f32 = 14.0;
const BATTERY_INSET: f32 = 16.0;
const TRACK_H: f32 = 5.0;
const TRACK: Color = Color::rgba(255, 255, 255, 56);
const FILL: Color = Color::WHITE;
const VALUE_GAP: f32 = 10.0;
/// The battery cluster: a percentage slot, a gap, the 20 x 10 body and nub
/// (`pill/hud.rs:49-58`).
const PCT_SLOT: f32 = 35.0;
const PCT_GAP: f32 = 6.0;
const BODY_H: f32 = 10.0;
const BATT_W: f32 = 22.5;
const CLUSTER_W: f32 = PCT_SLOT + PCT_GAP + BATT_W;
const MID_GAP: f32 = 16.0;
/// Bluetooth fits its line between these (`pill/hud.rs:23-25`).
const BT_MIN_W: f32 = 160.0;
const BT_MAX_W: f32 = 360.0;
/// The device's disc and glyph in it, and the gap before its state
/// (`pill/hud.rs:51-55`).
const DISC: f32 = 20.0;
const DISC_GLYPH: f32 = 12.0;
const SEP: f32 = 7.0;

/// The pop-up's size and corner radius for a theme (`pill/hud.rs:59-66`,
/// `activities.rs:313-315`).
pub fn size(kind: &HudKind, floating: bool) -> (f32, f32, f32) {
    if let HudKind::Bluetooth {
        name,
        connected,
        battery,
        ..
    } = kind
    {
        // Its line names the device, so it is as wide as its words
        // (`pill/hud.rs:238-244`).
        let w = bluetooth_width(name, *connected, battery.is_some());
        return if floating {
            (w, PILL_H, PILL_H / 2.0)
        } else {
            (w, CLASSIC_H, 19.0)
        };
    }
    size_of_tag(kind.tag(), floating)
}

/// The pop-up's size from its kind alone, for a mode whose kind is gone
/// (never happens while a pop-up is up; the retarget keeps it alive).
pub fn size_of_tag(tag: HudTag, floating: bool) -> (f32, f32, f32) {
    if floating {
        let w = match tag {
            HudTag::Volume => 272.0,
            HudTag::Charging | HudTag::LowBattery | HudTag::Bluetooth => 216.0,
        };
        (w, PILL_H, PILL_H / 2.0)
    } else {
        let (w, h) = match tag {
            HudTag::Volume => (316.0, 40.0),
            HudTag::Charging | HudTag::LowBattery | HudTag::Bluetooth => (300.0, 40.0),
        };
        (w, h, 19.0)
    }
}

fn label_style() -> TextStyle {
    TextStyle::body().weight(Weight::Semibold)
}

fn value_style() -> TextStyle {
    TextStyle::body()
        .weight(Weight::Medium)
        .tabular(true)
        .color(palette::TEXT_DIM)
}

/// Draw the pop-up in `body`; `level` is the volume bar's shown level (the
/// exact number is drawn from the kind).
pub fn draw(c: &mut impl Canvas, body: Rect, kind: &HudKind, level: f32, floating: bool) {
    let cy = body.center().y;
    match kind {
        HudKind::Volume {
            level: exact,
            muted,
        } => {
            if floating {
                volume_pill(c, body, *exact, *muted, level, cy);
            } else {
                volume_classic(c, body, *exact, *muted, level, cy);
            }
        }
        HudKind::Charging { percent, plugged } => {
            let (icon, color, label) = if *plugged {
                (Icon::Bolt, palette::GREEN, "Charging")
            } else {
                (Icon::Battery, palette::TEXT, "On battery")
            };
            power(
                c, body, icon, color, label, *percent, *plugged, floating, cy,
            );
        }
        HudKind::LowBattery { percent } => {
            power(
                c,
                body,
                Icon::Battery,
                palette::RED,
                "Low battery",
                *percent,
                false,
                floating,
                cy,
            );
        }
        HudKind::Bluetooth {
            name,
            connected,
            battery,
            audio,
        } => bluetooth(c, body, name, *connected, *battery, *audio, cy),
    }
}

/// The device's glyph in a disc (the accent while connected), its name and
/// whether it came or went on one line, and its battery when it reports one
/// (`pill/hud.rs:178-224`).
fn bluetooth(
    c: &mut impl Canvas,
    body: Rect,
    name: &str,
    connected: bool,
    battery: Option<u8>,
    audio: bool,
    cy: f32,
) {
    let center = Point::new(body.x + body.h / 2.0, cy);
    let accent = c.look().accent.unwrap_or(palette::ACCENT);
    let (disc, glyph) = if connected {
        (accent, ink_on(accent))
    } else {
        (palette::TRACK, palette::TEXT)
    };
    c.fill_circle(center, DISC / 2.0, disc);
    icons::draw(
        c,
        if audio {
            Icon::Headphones
        } else {
            Icon::Bluetooth
        },
        Rect::from_center(center, DISC_GLYPH, DISC_GLYPH),
        glyph,
    );

    let name_st = label_style();
    let state_st = TextStyle::body().color(palette::TEXT_DIM);
    let state = if connected {
        "Connected"
    } else {
        "Disconnected"
    };
    let sw = c.measure(state, &state_st, 400.0).0;
    let nw = c.measure(name, &name_st, 10_000.0).0;
    let x = body.x + TEXT_X;
    // Rooms are taken at the pop-up's own width: a long name gives way, the
    // state stays whole (`pill/hud.rs:197-213`).
    let full = body
        .w
        .max(bluetooth_width(name, connected, battery.is_some()));
    match battery {
        Some(percent) => {
            battery_cluster(c, body.right() - BATTERY_INSET, cy, percent, false);
            let pw = c.measure(&format!("{percent}%"), &value_style(), 100.0).0;
            let sep = if nw > 0.0 { SEP } else { 0.0 };
            let room = full - TEXT_X - (BATTERY_INSET + BATT_W + PCT_GAP + pw + MID_GAP) - sep - sw;
            let name_w = text_upto(c, name, nw, x, body, room, &name_st);
            c.text(
                state,
                Rect::new(x + name_w + sep, body.y, sw + 2.0, body.h),
                &state_st,
            );
        }
        None => {
            let right = body.right() - BATTERY_INSET;
            c.text(
                state,
                Rect::new(right - sw - 2.0, body.y, sw + 2.0, body.h),
                &state_st.align(crate::canvas::Align::Right),
            );
            text_upto(
                c,
                name,
                nw,
                x,
                body,
                full - TEXT_X - BATTERY_INSET - sw - SEP,
                &name_st,
            );
        }
    }
}

/// The Bluetooth pop-up's width: the disc, the name and the state, and the
/// battery when known. `size()` cannot measure text, so the name is guessed a
/// little wide; the drawing measures, and a wrong guess only moves the room
/// in the middle (`pill/hud.rs:238-244`).
fn bluetooth_width(name: &str, connected: bool, has_battery: bool) -> f32 {
    let state = approx_w(if connected {
        "Connected"
    } else {
        "Disconnected"
    });
    let end = if has_battery {
        MID_GAP + CLUSTER_W + BATTERY_INSET
    } else {
        BATTERY_INSET
    };
    (TEXT_X + approx_w(name) + SEP + state + end)
        .clamp(BT_MIN_W, BT_MAX_W)
        .round()
}

/// A generous guess of `s`'s width in 13 DIP semibold: Inter's widths, a
/// little wider than SF Pro's and about 8 % wider than Segoe UI's
/// (`pill/hud.rs:246-262`).
fn approx_w(s: &str) -> f32 {
    s.chars()
        .map(|ch| match ch {
            ' ' => 3.4,
            'i' | 'j' | 'l' | 'I' | '.' | ',' | ':' | ';' | '\'' | '|' | '!' => 3.6,
            '(' | ')' | 'f' | 'r' | 't' => 5.2,
            'm' | 'M' => 12.0,
            'w' => 11.0,
            'W' => 13.4,
            c if c.is_ascii_uppercase() => 9.6,
            c if (c as u32) < 0x1100 => 8.0,
            // Hangul, kana, CJK and the like are about an em wide.
            _ => 13.0,
        })
        .sum()
}

/// `s` at `x` in at most `room`: whole when it fits, else ellipsized.
/// Returns the width it takes (`pill/hud.rs:214-224`).
fn text_upto(
    c: &mut impl Canvas,
    s: &str,
    w: f32,
    x: f32,
    body: Rect,
    room: f32,
    style: &TextStyle,
) -> f32 {
    let w = w.min(room).max(0.0);
    if w > 0.0 {
        // Slack for text that fits, so rounding doesn't ellipsize it.
        let slack = if w < room { 2.0 } else { 0.0 };
        c.text(s, Rect::new(x, body.y, w + slack, body.h), style);
    }
    w
}

/// White on the accent, dark on a very light one (`pill/hud.rs:227-234`).
fn ink_on(fill: Color) -> Color {
    let luma =
        (0.299 * f32::from(fill.r) + 0.587 * f32::from(fill.g) + 0.114 * f32::from(fill.b)) / 255.0;
    if luma > 0.6 {
        Color::rgb(20, 20, 24)
    } else {
        Color::WHITE
    }
}

fn speaker_state(shown: f32, muted: bool) -> (f32, f32, f32, f32) {
    let lvl = shown.clamp(0.0, 1.0);
    let waves = (lvl / 0.30).min(1.0) + ((lvl - 0.30) / 0.50).clamp(0.0, 1.0);
    let cross = if muted {
        1.0
    } else {
        (1.0 - lvl / 0.03).clamp(0.0, 1.0)
    };
    let scale = if muted { 0.85 } else { 0.85 + 0.15 * lvl };
    let alpha = if muted { 0.6 } else { 0.6 + 0.4 * lvl };
    (waves, cross, scale, alpha)
}

fn volume_pill(c: &mut impl Canvas, body: Rect, _exact: f32, muted: bool, shown: f32, cy: f32) {
    let (waves, cross, scale, alpha) = speaker_state(shown, muted);
    c.with_alpha(alpha, |c| {
        speaker(
            c,
            Rect::new(body.x + GLYPH_X, cy - GLYPH / 2.0, GLYPH, GLYPH),
            waves,
            cross,
            scale,
            palette::TEXT,
        );
    });
    let style = value_style();
    let slot = c
        .measure("100%", &style, 200.0)
        .0
        .max(c.measure("Muted", &style, 200.0).0);
    let right = body.right() - VALUE_INSET;
    let (x0, x1) = (body.x + TRACK_X, right - slot - VALUE_GAP);
    if x1 - x0 >= TRACK_H {
        let bar = Rect::new(x0, cy - TRACK_H / 2.0, x1 - x0, TRACK_H);
        c.fill_rrect(bar, TRACK_H / 2.0, TRACK);
        if shown > 0.0 {
            c.fill_rrect(
                Rect::new(bar.x, bar.y, (bar.w * shown).max(TRACK_H), bar.h),
                TRACK_H / 2.0,
                FILL,
            );
        }
    }
    let value = if muted {
        "Muted".to_string()
    } else {
        format!("{}%", (shown.clamp(0.0, 1.0) * 100.0).round() as i32)
    };
    c.text(
        &value,
        Rect::new(right - slot - 4.0, body.y, slot + 4.0, body.h),
        &style.align(crate::canvas::Align::Right),
    );
}

fn volume_classic(c: &mut impl Canvas, body: Rect, _exact: f32, muted: bool, shown: f32, cy: f32) {
    let (waves, cross, scale, alpha) = speaker_state(shown, muted);
    c.with_alpha(alpha, |c| {
        speaker(
            c,
            Rect::new(body.x + 16.0, cy - 10.0, 20.0, 20.0),
            waves,
            cross,
            scale,
            palette::TEXT,
        );
    });
    // The bar stops 62 DIPs short so "100%" and "Muted" keep a gap.
    let bar = Rect::new(body.x + 48.0, cy - 3.0, body.w - 48.0 - 62.0, 6.0);
    c.fill_rrect(bar, 3.0, palette::TRACK);
    if shown > 0.0 {
        let fill = c.look().accent.unwrap_or(Color::rgba(255, 255, 255, 242));
        c.fill_rrect(
            Rect::new(bar.x, bar.y, (bar.w * shown).max(6.0), bar.h),
            3.0,
            fill,
        );
    }
    let value = if muted {
        "Muted".to_string()
    } else {
        format!("{}%", (shown.clamp(0.0, 1.0) * 100.0).round() as i32)
    };
    c.text(
        &value,
        Rect::new(body.right() - 16.0 - 48.0, body.y, 48.0, body.h),
        &label_style()
            .tabular(true)
            .align(crate::canvas::Align::Right),
    );
}

/// The speaker: a filled cone with `waves` sound waves or a cross when
/// `None` (`pill/hud.rs:143-175`).
fn speaker(c: &mut impl Canvas, r: Rect, waves: f32, cross: f32, scale: f32, color: Color) {
    let s = r.w / 16.0;
    let (cx, cy) = (r.x + r.w / 2.0, r.center().y);
    let at = |dx: f32, dy: f32| Point::new(cx + (dx - 8.0) * s * scale, cy + dy * s * scale);
    let pts = [
        (1.0, -3.0),
        (4.0, -3.0),
        (8.0, -6.5),
        (8.0, 6.5),
        (4.0, 3.0),
        (1.0, 3.0),
    ];
    let mut cone: Vec<crate::canvas::Seg> = Vec::with_capacity(7);
    for (i, (dx, dy)) in pts.iter().enumerate() {
        let p = at(*dx, *dy);
        cone.push(if i == 0 {
            crate::canvas::Seg::MoveTo(p)
        } else {
            crate::canvas::Seg::LineTo(p)
        });
    }
    cone.push(crate::canvas::Seg::Close);
    c.path(&cone, Some(color), Some((color, 0.75 * s * scale)));
    let w = 1.5 * s * scale;
    if cross > 0.01 {
        let (ox, d) = (4.5, 2.5);
        c.with_alpha(cross, |c| {
            c.line(at(8.0 + ox - d, -d), at(8.0 + ox + d, d), color, w);
            c.line(at(8.0 + ox - d, d), at(8.0 + ox + d, -d), color, w);
        });
    }
    if waves > 0.01 {
        let center = at(8.5, 0.0);
        for i in 0..2 {
            let a = (waves - i as f32).clamp(0.0, 1.0);
            if a > 0.01 {
                c.with_alpha(a, |c| {
                    c.arc(
                        center,
                        (4.0 + 3.2 * i as f32) * s * scale,
                        40.0 / 360.0,
                        100.0 / 360.0,
                        color,
                        w,
                    );
                });
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn power(
    c: &mut impl Canvas,
    body: Rect,
    icon: Icon,
    color: Color,
    label: &str,
    percent: u8,
    charging: bool,
    floating: bool,
    cy: f32,
) {
    let (glyph, glyph_x, text_x, inset) = if floating {
        (
            if icon == Icon::Battery {
                BATTERY_ICON
            } else {
                GLYPH
            },
            GLYPH_X,
            TEXT_X,
            BATTERY_INSET,
        )
    } else {
        (20.0, 16.0, 46.0, 16.0)
    };
    icons::draw(
        c,
        icon,
        Rect::from_center(Point::new(body.x + glyph_x + glyph / 2.0, cy), glyph, glyph),
        color,
    );
    battery_cluster(c, body.right() - inset, cy, percent, charging);
    let room = body.w.max(216.0) - text_x - MID_GAP - CLUSTER_W - inset;
    c.text_centered(
        label,
        Rect::new(body.x + text_x, body.y, room.max(0.0), body.h),
        &label_style(),
    );
}

/// The percentage, then the drawn battery, its right end at `right`
/// (`pill/hud.rs:252-259`).
fn battery_cluster(c: &mut impl Canvas, right: f32, cy: f32, percent: u8, charging: bool) {
    let gx = right - BATT_W;
    battery_glyph(
        c,
        Rect::new(gx, cy - BODY_H / 2.0, BATT_W, BODY_H),
        percent,
        charging,
    );
    let (tr, bw) = (gx - PCT_GAP, PCT_SLOT + 12.0);
    let style = value_style().align(crate::canvas::Align::Right);
    c.text_centered(
        &format!("{percent}%"),
        Rect::new(tr - bw, cy - 10.0, bw, 20.0),
        &style,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_speaker_waves_follow_the_smoothed_level() {
        let (waves, cross, scale, alpha) = speaker_state(0.0, false);
        assert_eq!(waves, 0.0);
        assert_eq!(cross, 1.0);
        assert!((scale - 0.85).abs() < 1e-4);
        assert!((alpha - 0.6).abs() < 1e-4);
        let (waves, cross, scale, alpha) = speaker_state(1.0, false);
        assert!((waves - 2.0).abs() < 1e-4);
        assert_eq!(cross, 0.0);
        assert!((scale - 1.0).abs() < 1e-4);
        assert!((alpha - 1.0).abs() < 1e-4);
        let (waves, _, _, _) = speaker_state(0.3, false);
        assert!((waves - 1.0).abs() < 0.02);
        let (waves, cross, scale, alpha) = speaker_state(0.5, true);
        assert!(waves > 0.0);
        assert_eq!(cross, 1.0);
        assert!((scale - 0.85).abs() < 1e-4);
        assert!((alpha - 0.6).abs() < 1e-4);
    }

    #[test]
    fn the_sizes_are_the_references() {
        assert_eq!(size_of_tag(HudTag::Volume, true), (272.0, 32.0, 16.0));
        assert_eq!(size_of_tag(HudTag::Charging, true), (216.0, 32.0, 16.0));
        assert_eq!(size_of_tag(HudTag::Volume, false), (316.0, 40.0, 19.0));
        assert_eq!(size_of_tag(HudTag::LowBattery, false), (300.0, 40.0, 19.0));
    }

    #[test]
    fn the_bluetooth_popup_is_as_wide_as_its_words() {
        let bob = HudKind::Bluetooth {
            name: "Bob".into(),
            connected: true,
            battery: None,
            audio: true,
        };
        let long = HudKind::Bluetooth {
            name: "Sony WH-1000XM5 Noise Cancelling Headphones".into(),
            connected: false,
            battery: Some(90),
            audio: true,
        };
        let (w, h, r) = size(&bob, true);
        assert!(
            (w - BT_MIN_W).abs() < 1.0,
            "the shortest keeps {BT_MIN_W}: {w}"
        );
        assert_eq!((h, r), (PILL_H, PILL_H / 2.0));
        let (w, ..) = size(&long, false);
        assert_eq!(w, BT_MAX_W, "a long name stops at {BT_MAX_W}");
        assert!(size(&long, true).0 > size(&bob, true).0);
    }
}
