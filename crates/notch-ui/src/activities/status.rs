//! Pill's status bar idle look (`pill/status.rs`): the volume at the left
//! end, the date and time in a lighter inner pill, the battery at the right
//! one. Only state the island already has: the sink's volume, the clock and
//! the battery.
//!
//! The island is sized from a first estimate (a stretched bar reads better
//! than a squeezed one); the drawing measures the words and hands back the
//! exact width, so the next frame hugs them (`status.rs:89-187`).

use notch_core::data::audio::Volume;
use notch_core::datetime::Local;
use notch_core::geom::{palette, Color, Rect};

use crate::canvas::{Canvas, TextStyle, Weight};
use crate::icons::{self, Icon};

use super::clock::battery_glyph;

/// Every resting pill is this tall (`status.rs:23`).
pub const H: f32 = 32.0;
const GLYPH: Color = Color::rgba(255, 255, 255, 217);
const VOL_X: f32 = 10.0;
const VOL_BOX: f32 = 18.0;
const VOL_W: f32 = 36.0;
/// The inner pill (`status.rs:37-40`).
const CHIP_H: f32 = 22.0;
const CHIP_PAD: f32 = 10.0;
const CHIP_FILL: Color = Color::rgba(255, 255, 255, 36);
const CHIP_RIM: Color = Color::rgba(255, 255, 255, 41);
const DATE_GAP: f32 = 6.0;
/// The battery at the right end (`status.rs:45-50`).
const PCT_GAP: f32 = 8.0;
const BATT_GAP: f32 = 6.0;
const BATT_H: f32 = 10.0;
/// Body + nub, as `battery_glyph` takes the box (`status.rs:48-50`).
const BATT_W: f32 = 22.5;
const BATT_END: f32 = 14.0;
const PCT: Color = Color::rgba(255, 255, 255, 140);

fn text_style() -> TextStyle {
    TextStyle::body().weight(Weight::Medium).tabular(true)
}

/// A whole number of DIP pairs, so the centred body keeps crisp edges
/// (`status.rs:100-102`).
pub fn even(w: f32) -> f32 {
    (w / 2.0).ceil() * 2.0
}

/// The speaker's slot: its own width when a sink answered, else the round
/// end's inset (`status.rs:109-115`).
fn left_w(known: bool, h: f32) -> f32 {
    if known {
        VOL_W
    } else {
        end_inset(h)
    }
}

fn end_inset(h: f32) -> f32 {
    ((h - CHIP_H) / 2.0).max(0.0)
}

/// The width before anything was measured (`status.rs:89-96`): character
/// counts on the wide side.
pub fn estimate(
    clock: Option<&Local>,
    battery: Option<(u8, bool)>,
    volume_known: bool,
    use_24h: bool,
) -> f32 {
    let Some(clock) = clock else {
        return 200.0;
    };
    let chars = |s: &str| s.chars().count() as f32 * 7.6;
    let text = chars(&clock.date_short()) + DATE_GAP + chars(&clock.clock(use_24h));
    let right = if battery.is_some() {
        PCT_GAP + chars("100%") + BATT_GAP + BATT_W + BATT_END
    } else {
        end_inset(H)
    };
    even(left_w(volume_known, H) + text + 2.0 * CHIP_PAD + right)
}

/// Draw the bar in `body` and return the width it wants next (`status.rs:118-180`).
pub fn draw(
    c: &mut impl Canvas,
    body: Rect,
    clock: Option<&Local>,
    battery: Option<(u8, bool)>,
    volume: Volume,
    use_24h: bool,
) -> f32 {
    let Some(clock) = clock else {
        return 0.0;
    };
    let cy = body.center().y;
    let ts = text_style();
    let date = clock.date_short();
    let time = clock.clock(use_24h);
    let (dw, _) = c.measure(&date, &ts, 400.0);
    let (tw, _) = c.measure(&time, &ts, 400.0);
    let chip_w = (dw + DATE_GAP + tw + 2.0 * CHIP_PAD).ceil();

    // Left: the volume, picking the glyph the volume pop-up would.
    let mut x0 = body.x + left_w(volume.known, body.h);
    if volume.known {
        let icon = if volume.muted || volume.level <= 0.001 {
            Icon::VolumeMute
        } else if volume.level < 0.5 {
            Icon::VolumeLow
        } else {
            Icon::Volume
        };
        icons::draw(
            c,
            icon,
            Rect::new(body.x + VOL_X, cy - VOL_BOX / 2.0, VOL_BOX, VOL_BOX),
            GLYPH,
        );
    }

    // Right: the battery, its nub `BATT_END` from the end.
    let mut x1 = body.right() - end_inset(body.h);
    let mut right_w = end_inset(H);
    if let Some((percent, charging)) = battery {
        let percent = percent.min(100);
        let pct = format!("{percent}%");
        let pct_style = ts.color(if percent <= 20 && !charging {
            palette::RED
        } else {
            PCT
        });
        let (pw, _) = c.measure(&pct, &pct_style, 100.0);
        let bx = snap(c.scale(), body.right() - BATT_END - BATT_W);
        let by = snap(c.scale(), cy - BATT_H / 2.0);
        battery_glyph(c, Rect::new(bx, by, BATT_W, BATT_H), percent, charging);
        let tx = bx - BATT_GAP - pw;
        c.text(&pct, Rect::new(tx, body.y, pw + 2.0, body.h), &pct_style);
        x1 = tx - PCT_GAP;
        right_w = PCT_GAP + pw + BATT_GAP + BATT_W + BATT_END;
    }

    // The inner pill, centred between the two ends.
    let room = (x1 - x0).max(0.0);
    let cw = chip_w.min(room);
    x0 += (room - cw) / 2.0;
    let chip = Rect::new(x0, cy - CHIP_H / 2.0, cw, CHIP_H);
    c.fill_rrect(chip, CHIP_H / 2.0, CHIP_FILL);
    c.stroke_rrect(
        Rect::new(
            chip.x + 0.5,
            chip.y + 0.5,
            (chip.w - 1.0).max(0.0),
            (chip.h - 1.0).max(0.0),
        ),
        CHIP_H / 2.0 - 0.5,
        CHIP_RIM,
        1.0,
    );
    let tx = chip.x + (cw - (dw + DATE_GAP + tw)) / 2.0;
    c.text(&date, Rect::new(tx, body.y, dw + 2.0, body.h), &ts);
    c.text(
        &time,
        Rect::new(tx + dw + DATE_GAP, body.y, tw + 2.0, body.h),
        &ts,
    );

    even(left_w(volume.known, H) + chip_w + right_w)
}

fn snap(scale: f32, v: f32) -> f32 {
    let s = scale.max(0.1);
    (v * s).round() / s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clock() -> Local {
        Local {
            year: 2026,
            month: 12,
            day: 9,
            hour: 18,
            minute: 37,
        }
    }

    #[test]
    fn the_estimate_is_a_whole_number_of_dip_pairs() {
        let w = estimate(Some(&clock()), Some((83, false)), true, true);
        assert!(w >= 180.0, "{w}");
        assert_eq!(w % 2.0, 0.0);
        // The same words at 12 hours ask for more room.
        assert!(estimate(Some(&clock()), Some((83, false)), true, false) > w);
    }

    #[test]
    fn a_missing_sink_or_battery_leaves_less_room() {
        let full = estimate(Some(&clock()), Some((83, false)), true, true);
        assert!(estimate(Some(&clock()), Some((83, false)), false, true) < full);
        assert!(estimate(Some(&clock()), None, true, true) < full);
    }
}
