//! The minutes before a prayer, in the closed pill: the moon, the prayer's
//! name and minutes left, and its OK to put the countdown away.

use notch_core::geom::{palette, Rect};
use notch_core::prayer::Prayer;

use crate::canvas::{Align, Canvas, TextStyle, Weight};
use crate::icons::{self, Icon};

pub const W: f32 = 152.0 + OK_ROOM;
const OK_W: f32 = 40.0;
const OK_H: f32 = 24.0;
const OK_INSET: f32 = (32.0 - OK_H) / 2.0;
const OK_ROOM: f32 = 12.0 + OK_W + OK_INSET;
const MOON: f32 = 16.0;
const MOON_X: f32 = 14.0;
const TEXT_X: f32 = 36.0;

pub fn size(floating: bool) -> (f32, f32, f32) {
    let _ = floating;
    (W, 32.0, 15.0)
}

pub fn ok_rect(body: Rect) -> Rect {
    Rect::new(
        body.right() - OK_INSET - OK_W,
        body.center().y - OK_H / 2.0,
        OK_W,
        OK_H,
    )
}

pub fn ok_hit(body: Rect, at: notch_core::geom::Point) -> bool {
    ok_rect(body).contains(at)
}

pub fn draw(c: &mut impl Canvas, body: Rect, prayer: Prayer, left: i64) {
    let cy = body.center().y;
    let accent = c.look().accent.unwrap_or(palette::ACCENT);
    icons::draw(
        c,
        Icon::Moon,
        Rect::new(body.x + MOON_X, cy - MOON / 2.0, MOON, MOON),
        accent,
    );
    let text = format!("{} {} min", prayer.name(), left.max(0));
    let style = TextStyle::body()
        .weight(Weight::Semibold)
        .tabular(true)
        .align(Align::Right)
        .color(accent);
    let end = body.right() - OK_ROOM;
    let (_, h) = c.measure(&text, &style, 400.0);
    c.text(
        &text,
        Rect::new(
            body.x + TEXT_X,
            cy - h / 2.0,
            (end - body.x - TEXT_X).max(0.0),
            h,
        ),
        &style,
    );
    let ok = ok_rect(body);
    c.fill_rrect(ok, OK_H / 2.0, palette::SURFACE);
    c.text_centered(
        "OK",
        ok,
        &TextStyle::footnote()
            .weight(Weight::Medium)
            .align(Align::Center)
            .color(palette::TEXT_DIM),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use notch_core::geom::Point;

    #[test]
    fn the_prayer_pill_has_the_references_size_and_ok_hit() {
        assert_eq!(size(true), (208.0, 32.0, 15.0));
        assert_eq!(size(false), (208.0, 32.0, 15.0));
        let body = Rect::new(20.0, 0.0, W, 32.0);
        let ok = ok_rect(body);
        assert!(ok_hit(body, ok.center()));
        assert!(!ok_hit(body, Point::new(body.x + 10.0, body.center().y)));
    }
}
