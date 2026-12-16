//! What the resting island shows: the clock, centred, in the reference's
//! style — Classic 13 DIP semibold (`activities.rs:442-446`), the Pill theme
//! 15 DIP with the battery at its right end (`pill/idle.rs:118-150`).

use notch_core::datetime::Local;
use notch_core::geom::{palette, Color, Point, Rect};

use crate::canvas::{Canvas, Seg, TextStyle, Weight};
use crate::themes::Theme;

/// The Pill capsule's content metrics (`idle.rs:14-33`).
const SIDE: f32 = 16.0;
const BATTERY_W: f32 = 22.5;
const BATTERY_H: f32 = 10.0;
const PCT_GAP: f32 = 6.0;
/// The percent beside the glyph is dimmer than the time (`PCT_INK`).
const PCT_INK: Color = Color::rgba(255, 255, 255, 140);
const OUTLINE_INK: Color = Color::rgba(255, 255, 255, 107);

pub fn draw(
    c: &mut impl Canvas,
    body: Rect,
    clock: Option<&Local>,
    battery: Option<(u8, bool)>,
    theme: Theme,
    use_24h: bool,
) {
    let Some(clock) = clock else { return };
    if theme.floating() {
        draw_pill(c, body, clock, battery, use_24h);
    } else {
        draw_classic(c, body, clock, use_24h);
    }
}

fn draw_classic(c: &mut impl Canvas, body: Rect, clock: &Local, use_24h: bool) {
    let time = clock.clock(use_24h);
    let style = TextStyle::body()
        .weight(Weight::Semibold)
        .tabular(true)
        .color(palette::TEXT);
    let (width, height) = c.measure(&time, &style, body.w);
    c.text(
        &time,
        Rect::new(
            body.center().x - width / 2.0,
            body.center().y - height / 2.0,
            width + 2.0,
            height,
        ),
        &style,
    );
}

/// "13:27" at the left end, "99%" and the battery at the right one; without
/// a battery the time sits alone in the middle (`idle.rs:118-150`).
fn draw_pill(
    c: &mut impl Canvas,
    body: Rect,
    clock: &Local,
    battery: Option<(u8, bool)>,
    use_24h: bool,
) {
    let time = clock.clock(use_24h);
    let style = TextStyle::headline().tabular(true).color(palette::TEXT);

    let Some((percent, charging)) = battery else {
        let (width, height) = c.measure(&time, &style, body.w);
        c.text(
            &time,
            Rect::new(
                body.center().x - width / 2.0,
                body.center().y - height / 2.0,
                width + 2.0,
                height,
            ),
            &style,
        );
        return;
    };

    let (time_w, time_h) = c.measure(&time, &style, 400.0);
    c.text(
        &time,
        Rect::new(
            body.x + SIDE,
            body.center().y - time_h / 2.0,
            time_w + 2.0,
            time_h,
        ),
        &style,
    );

    let glyph = Rect::new(
        body.right() - SIDE - BATTERY_W,
        body.center().y - BATTERY_H / 2.0,
        BATTERY_W,
        BATTERY_H,
    );
    battery_glyph(c, glyph, percent, charging);

    let percent_text = format!("{percent}%");
    let percent_style = TextStyle::body()
        .weight(Weight::Medium)
        .tabular(true)
        .color(PCT_INK);
    let (percent_w, percent_h) = c.measure(&percent_text, &percent_style, 200.0);
    c.text(
        &percent_text,
        Rect::new(
            glyph.x - PCT_GAP - percent_w,
            body.center().y - percent_h / 2.0,
            percent_w + 2.0,
            percent_h,
        ),
        &percent_style,
    );
}

/// A drawn battery: grey outline and nub, the level in green (red at 20 % or
/// below unless it charges), and a white bolt cut out of the fill while it
/// charges (`idle.rs:152-223`).
pub(crate) fn battery_glyph(c: &mut impl Canvas, r: Rect, percent: u8, charging: bool) {
    let s = r.h / BATTERY_H;
    let (nub_gap, nub_w) = (0.75 * s, 1.75 * s);
    let body = Rect::new(r.x, r.y, (r.w - nub_gap - nub_w).max(0.0), r.h);

    let line = 1.25 * s;
    c.stroke_rrect(body, (3.0 * s - line / 2.0).max(0.0), OUTLINE_INK, line);
    c.fill_rrect(
        Rect::new(
            body.right() + nub_gap,
            body.center().y - 2.0 * s,
            nub_w,
            4.0 * s,
        ),
        0.75 * s,
        OUTLINE_INK,
    );

    let inner = body.inset_xy(2.0 * s, 2.0 * s);
    let level = percent.min(100) as f32 / 100.0;
    if level > 0.0 && inner.w > 0.0 && inner.h > 0.0 {
        let color = if !charging && percent <= 20 {
            palette::RED
        } else {
            palette::GREEN
        };
        let w = (inner.w * level).max(2.0 * s).min(inner.w);
        c.fill_rrect(
            Rect::new(inner.x, inner.y, w, inner.h),
            (1.5 * s).min(w / 2.0),
            color,
        );
    }

    if charging {
        // The bolt (6 × 8, `Icon::Bolt`'s shape) with a 1 DIP edge of the
        // island's black cut around it so it reads on the fill.
        let mid = body.center();
        let points = [
            (0.6, -4.0),
            (-3.0, 0.674),
            (-0.343, 0.674),
            (-0.9, 4.0),
            (3.0, -0.674),
            (0.3, -0.674),
        ];
        let mut segs: Vec<Seg> = points
            .iter()
            .enumerate()
            .map(|(i, (dx, dy))| {
                let p = Point::new(mid.x + dx * s, mid.y + dy * s);
                if i == 0 {
                    Seg::MoveTo(p)
                } else {
                    Seg::LineTo(p)
                }
            })
            .collect();
        segs.push(Seg::Close);
        c.path(
            &segs,
            Some(palette::ISLAND),
            Some((palette::ISLAND, 2.0 * s)),
        );
        c.path(&segs, Some(palette::TEXT), None);
    }
}
