//! A notification from another app, drawn the way iOS puts one in the
//! Dynamic Island (`pill/notice.rs` has the old capsule): the app's own icon
//! at the left, the sender and the message beside it, and nothing else — a
//! tap opens the app.

use std::cell::Cell;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use notch_core::data::notice::{Glyph, Notice, Said};
use notch_core::geom::{palette, Color, Point, Rect};

use crate::canvas::{Align, Canvas, Image, Seg, TextStyle, Weight};
use crate::icons::{self, Icon};
use crate::themes::pill;

/// The expanded island's width and a notification's height: 371 pt wide on
/// the 393 pt phone, 84–160 tall for Live Activities; a message takes the
/// low end.
pub const W: f32 = 372.0;
pub const H: f32 = 64.0;
/// Not a full capsule: the expanded island's corners (44 of 132) at this
/// height.
pub const R: f32 = 24.0;
/// The app icon, its inset, and the corner of its tile.
const ICON: f32 = 38.0;
const ICON_INSET: f32 = 14.0;
const ICON_R: f32 = 10.0;
/// Where the words start (icon inset + tile + gap).
const TEXT_X: f32 = ICON_INSET + ICON + 12.0;
const TEXT_END: f32 = 16.0;
/// The sender action's chip, concentric with the right end.
const ACTION_W: f32 = 84.0;
const ACTION_H: f32 = 24.0;
const ACTION_INSET: f32 = 14.0;
const ACTION_GAP: f32 = 10.0;

thread_local! {
    static FIT: Cell<(u64, f32)> = const { Cell::new((0, 0.0)) };
}

fn key(notice: &Notice, said: &Said, action: Option<&str>) -> u64 {
    let mut h = DefaultHasher::new();
    said.title.hash(&mut h);
    said.subtitle.hash(&mut h);
    action.hash(&mut h);
    notice.count.hash(&mut h);
    h.finish()
}

fn guess(s: &str, size: f32) -> f32 {
    let em: f32 = s
        .chars()
        .map(|c| match c {
            ' ' | '.' | ',' | ':' | ';' | '\'' | '!' | '|' | '\u{b7}' | 'i' | 'j' | 'l' | 'I'
            | 'f' | 't' | 'r' => 0.30,
            'm' | 'w' | 'M' | 'W' | '%' | '@' | '\u{2014}' => 0.85,
            'A'..='Z' => 0.64,
            c if c as u32 >= 0x2E80 => 1.0,
            _ => 0.56,
        })
        .sum();
    em * size
}

pub fn width(notice: &Notice, said: &Said, action: Option<&str>) -> f32 {
    let k = key(notice, said, action);
    let cached = FIT.with(Cell::get);
    if cached.0 == k {
        return cached.1;
    }
    let title = guess(&said.title, 15.0);
    let subtitle = guess(&said.subtitle, 14.0);
    let right = match action {
        Some(_) => ACTION_GAP + ACTION_W + ACTION_INSET,
        None => TEXT_END,
    };
    (TEXT_X + title.max(subtitle) + right + 2.0).ceil().max(W)
}

/// A glyph that reads on `fill`.
fn ink_on(fill: Color) -> Color {
    let l = 0.2126 * f32::from(fill.r) + 0.7152 * f32::from(fill.g) + 0.0722 * f32::from(fill.b);
    if l > 191.0 {
        Color::rgb(0x14, 0x14, 0x18)
    } else {
        palette::TEXT
    }
}

/// Where the sender action's chip sits.
pub fn action_chip(body: Rect) -> Rect {
    Rect::new(
        body.right() - ACTION_INSET - ACTION_W,
        body.center().y - ACTION_H / 2.0,
        ACTION_W,
        ACTION_H,
    )
}

/// Whether `at` is on the action chip, when the sender offered one.
pub fn action_at(body: Rect, has: bool, at: Point) -> bool {
    has && action_chip(body).contains(at)
}

pub fn draw(
    c: &mut impl Canvas,
    body: Rect,
    notice: &Notice,
    said: &Said,
    icon: Option<Image<'_>>,
    image: Option<Image<'_>>,
    action: Option<&str>,
) {
    let cy = body.center().y;
    let icon_rect = Rect::new(body.x + ICON_INSET, cy - ICON / 2.0, ICON, ICON);
    match image.or(icon) {
        Some(image) => {
            c.push_outline_mask(&pill::segments(icon_rect, ICON_R));
            c.image_smooth(&image, icon_rect);
            c.pop_mask();
        }
        None => {
            // No app icon on disk: a glyph that says what the app is (a chat,
            // a camera, a terminal), drawn from the tile's own box, so it is
            // crisp at any scale and needs no asset. A critical notice keeps
            // the red tile.
            let glyph = notice.glyph();
            let color = said.color.unwrap_or_else(|| {
                if notice.urgency == 2 {
                    palette::RED
                } else if glyph == Glyph::Moon {
                    c.look().accent.unwrap_or(palette::ACCENT)
                } else {
                    glyph_color(glyph)
                }
            });
            c.fill_rrect(icon_rect, ICON_R, color);
            draw_glyph(c, icon_rect, glyph, ink_on(color));
        }
    }

    // A stack of the same app's notices: the count rides the icon's corner,
    // the way iOS badges a group.
    if notice.count > 1 {
        let badge = Rect::new(icon_rect.right() - 11.0, icon_rect.y - 5.0, 20.0, 20.0);
        c.fill_circle(badge.center(), 10.0, palette::RED);
        c.text_centered(
            &notice.count.min(99).to_string(),
            badge,
            &TextStyle::new(11.0)
                .weight(Weight::Semibold)
                .align(Align::Center)
                .color(palette::TEXT),
        );
    }

    let tx = body.x + TEXT_X;
    let text_right = match action {
        Some(_) => action_chip(body).x - ACTION_GAP,
        None => body.right() - TEXT_END,
    };
    let tw = (text_right - tx).max(0.0);
    let title_style = TextStyle::new(15.0).weight(Weight::Semibold);
    let sub_style = TextStyle::new(14.0).color(palette::TEXT_DIM);
    let title_w = c.measure(&said.title, &title_style, f32::INFINITY).0;
    let sub_w = c.measure(&said.subtitle, &sub_style, f32::INFINITY).0;
    let trailing = match action {
        Some(_) => ACTION_GAP + ACTION_W + ACTION_INSET,
        None => TEXT_END,
    };
    let fit = (TEXT_X + title_w.max(sub_w) + trailing + 2.0).ceil().max(W);
    FIT.set((key(notice, said, action), fit));
    c.text(
        &said.title,
        Rect::new(tx, cy - 20.0, tw, 20.0),
        &title_style,
    );
    c.text(
        &said.subtitle,
        Rect::new(tx, cy + 1.0, tw, 18.0),
        &sub_style,
    );

    if let Some(label) = action {
        let r = action_chip(body);
        c.fill_rrect(r, ACTION_H / 2.0, Color::rgba(255, 255, 255, 30));
        c.text_centered(
            label,
            r,
            &TextStyle::footnote()
                .weight(Weight::Medium)
                .align(Align::Center)
                .color(palette::TEXT),
        );
    }
}

/// The fallback glyph, drawn in unit coordinates inside `r` (0..1 of its
/// width and height) so one shape fits the 38-DIP tile at every scale.
fn draw_glyph(c: &mut impl Canvas, r: Rect, glyph: Glyph, ink: Color) {
    let p = |x: f32, y: f32| Point::new(r.x + x * r.w, r.y + y * r.h);
    let boxed =
        |x: f32, y: f32, w: f32, h: f32| Rect::new(r.x + x * r.w, r.y + y * r.h, w * r.w, h * r.h);
    let lw = (r.w * 0.065).max(1.4);
    let dot = r.w * 0.075;
    match glyph {
        Glyph::Chat => {
            c.stroke_rrect(boxed(0.18, 0.22, 0.64, 0.46), r.w * 0.16, ink, lw);
            // The bubble's tail.
            c.fill_path(
                &[
                    Seg::MoveTo(p(0.34, 0.66)),
                    Seg::LineTo(p(0.30, 0.82)),
                    Seg::LineTo(p(0.48, 0.66)),
                    Seg::Close,
                ],
                ink,
            );
        }
        Glyph::Browser => {
            c.stroke_circle(p(0.5, 0.5), r.w * 0.31, ink, lw);
            c.line(p(0.19, 0.5), p(0.81, 0.5), ink, lw);
            c.line(p(0.5, 0.19), p(0.5, 0.81), ink, lw);
        }
        Glyph::Music => {
            c.fill_circle(p(0.36, 0.68), dot, ink);
            c.fill_circle(p(0.68, 0.62), dot, ink);
            c.line(p(0.44, 0.66), p(0.44, 0.28), ink, lw);
            c.line(p(0.76, 0.60), p(0.76, 0.24), ink, lw);
            c.line(p(0.44, 0.28), p(0.76, 0.24), ink, lw);
        }
        Glyph::Camera => {
            c.stroke_rrect(boxed(0.16, 0.30, 0.68, 0.44), r.w * 0.10, ink, lw);
            c.stroke_circle(p(0.5, 0.52), r.w * 0.13, ink, lw);
            c.fill_rrect(boxed(0.36, 0.22, 0.22, 0.10), r.w * 0.03, ink);
        }
        Glyph::Terminal => {
            c.stroke_rrect(boxed(0.14, 0.22, 0.72, 0.56), r.w * 0.10, ink, lw);
            c.line(p(0.30, 0.40), p(0.42, 0.50), ink, lw);
            c.line(p(0.42, 0.50), p(0.30, 0.60), ink, lw);
            c.line(p(0.52, 0.62), p(0.70, 0.62), ink, lw);
        }
        Glyph::Mail => {
            c.stroke_rrect(boxed(0.14, 0.28, 0.72, 0.44), r.w * 0.08, ink, lw);
            c.line(p(0.17, 0.33), p(0.5, 0.54), ink, lw);
            c.line(p(0.83, 0.33), p(0.5, 0.54), ink, lw);
        }
        Glyph::Download => {
            c.line(p(0.5, 0.22), p(0.5, 0.58), ink, lw);
            c.line(p(0.36, 0.46), p(0.5, 0.60), ink, lw);
            c.line(p(0.64, 0.46), p(0.5, 0.60), ink, lw);
            c.line(p(0.24, 0.72), p(0.76, 0.72), ink, lw);
        }
        Glyph::Game => {
            c.stroke_rrect(boxed(0.12, 0.34, 0.76, 0.36), r.w * 0.16, ink, lw);
            c.line(p(0.30, 0.44), p(0.30, 0.60), ink, lw);
            c.line(p(0.22, 0.52), p(0.38, 0.52), ink, lw);
            c.fill_circle(p(0.68, 0.48), dot * 0.55, ink);
            c.fill_circle(p(0.76, 0.57), dot * 0.55, ink);
        }
        Glyph::Calendar => {
            c.stroke_rrect(boxed(0.16, 0.24, 0.68, 0.58), r.w * 0.10, ink, lw);
            c.line(p(0.17, 0.40), p(0.83, 0.40), ink, lw);
            c.line(p(0.32, 0.15), p(0.32, 0.28), ink, lw);
            c.line(p(0.68, 0.15), p(0.68, 0.28), ink, lw);
            c.fill_circle(p(0.38, 0.55), dot * 0.5, ink);
        }
        Glyph::System => {
            for (y, x) in [(0.34, 0.40), (0.50, 0.64), (0.66, 0.32)] {
                c.line(p(0.20, y), p(0.80, y), ink, lw);
                c.fill_circle(p(x, y), dot * 0.6, ink);
            }
        }
        Glyph::Timer => {
            c.stroke_circle(p(0.5, 0.55), r.w * 0.25, ink, lw);
            c.line(p(0.5, 0.55), p(0.5, 0.41), ink, lw);
            c.line(p(0.5, 0.55), p(0.62, 0.61), ink, lw);
            c.line(p(0.43, 0.20), p(0.57, 0.20), ink, lw);
            c.line(p(0.78, 0.30), p(0.84, 0.24), ink, lw);
        }
        Glyph::Coffee => {
            c.stroke_rrect(boxed(0.20, 0.38, 0.44, 0.36), r.w * 0.10, ink, lw);
            c.arc(p(0.64, 0.56), r.w * 0.10, 0.0, 0.5, ink, lw);
            c.line(p(0.18, 0.80), p(0.70, 0.80), ink, lw);
            c.line(p(0.34, 0.30), p(0.34, 0.19), ink, lw);
            c.line(p(0.48, 0.30), p(0.48, 0.19), ink, lw);
        }
        Glyph::Moon => icons::draw(c, Icon::Moon, r, ink),
        Glyph::App => {
            c.stroke_rrect(boxed(0.16, 0.22, 0.68, 0.56), r.w * 0.10, ink, lw);
            c.line(p(0.17, 0.38), p(0.83, 0.38), ink, lw);
            c.fill_circle(p(0.26, 0.30), dot * 0.4, ink);
            c.fill_circle(p(0.36, 0.30), dot * 0.4, ink);
        }
    }
}

/// The tile behind a fallback glyph: the category's own colour, so two
/// notices from different kinds of apps do not look the same.
fn glyph_color(glyph: Glyph) -> Color {
    match glyph {
        Glyph::Chat => Color::rgb(0x25, 0xD3, 0x66),
        Glyph::Browser => Color::rgb(0x2A, 0xAB, 0xEE),
        Glyph::Music => Color::rgb(0xD9, 0x3A, 0x4A),
        Glyph::Camera => Color::rgb(0x2F, 0x6F, 0xE0),
        Glyph::Terminal => Color::rgb(0x3A, 0x3A, 0x42),
        Glyph::Mail => Color::rgb(0x4A, 0x7C, 0xF0),
        Glyph::Download => Color::rgb(0x14, 0x9E, 0x8F),
        Glyph::Game => Color::rgb(0x7A, 0x4D, 0xD1),
        Glyph::Calendar => Color::rgb(0xD9, 0x3A, 0x4A),
        Glyph::System => Color::rgb(0x5A, 0x5F, 0x6B),
        Glyph::Timer => Color::rgb(0xFF, 0x9F, 0x0A),
        Glyph::Coffee => Color::rgb(0x30, 0xD1, 0x58),
        Glyph::Moon => Color::rgb(0xB9, 0xAE, 0xF7),
        Glyph::App => Color::rgb(0x2F, 0x6F, 0xE0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_action_chip_sits_inside_the_right_end() {
        let body = Rect::new(100.0, 0.0, W, H);
        let r = action_chip(body);
        assert_eq!(r.right(), body.right() - ACTION_INSET);
        assert_eq!(r.center().y, body.center().y);
        assert!(action_at(body, true, r.center()));
        assert!(!action_at(body, false, r.center()));
    }

    #[test]
    fn the_icon_and_words_do_not_collide() {
        const { assert!(TEXT_X > ICON_INSET + ICON) };
        const { assert!(TEXT_X + 40.0 < W) };
    }

    struct Measurer;
    impl Canvas for Measurer {
        fn scale(&self) -> f32 {
            1.0
        }
        fn fill_rect(&mut self, _: Rect, _: Color) {}
        fn fill_rrect(&mut self, _: Rect, _: f32, _: Color) {}
        fn stroke_rrect(&mut self, _: Rect, _: f32, _: Color, _: f32) {}
        fn fill_circle(&mut self, _: Point, _: f32, _: Color) {}
        fn stroke_circle(&mut self, _: Point, _: f32, _: Color, _: f32) {}
        fn line(&mut self, _: Point, _: Point, _: Color, _: f32) {}
        fn arc(&mut self, _: Point, _: f32, _: f32, _: f32, _: Color, _: f32) {}
        fn ring(&mut self, _: Point, _: f32, _: f32, _: f32, _: Color, _: Color) {}
        fn path(&mut self, _: &[crate::canvas::Seg], _: Option<Color>, _: Option<(Color, f32)>) {}
        fn fill_path_stops(
            &mut self,
            _: &[crate::canvas::Seg],
            _: f32,
            _: f32,
            _: &[(f32, Color)],
        ) {
        }
        fn push_shape_mask(&mut self, _: Rect, _: f32, _: f32) {}
        fn push_outline_mask(&mut self, _: &[crate::canvas::Seg]) {}
        fn pop_mask(&mut self) {}
        fn clip(&mut self, _: Rect) {}
        fn unclip(&mut self) {}
        fn translate(&mut self, _: f32, _: f32) {}
        fn reset_transform(&mut self) {}
        fn scale_about(&mut self, _: Point, _: f32) {}
        fn text(&mut self, _: &str, _: Rect, _: &TextStyle) {}
        fn measure(&mut self, s: &str, _: &TextStyle, _: f32) -> (f32, f32) {
            (s.chars().count() as f32 * 9.0, 16.0)
        }
        fn image(&mut self, _: &crate::canvas::Image<'_>, _: Rect) {}
    }

    #[test]
    fn a_long_notice_is_measured_wider_than_the_fallback() {
        let notice = Notice {
            id: 1,
            app: "Screenshot".into(),
            app_id: "shot".into(),
            summary: "Screenshot captured".into(),
            body: "You can paste the image from the clipboard. A long line that must not be clipped at 372 or 620 pixels at all".into(),
            urgency: 1,
            launch: None,
            count: 1,
        };
        let said = notch_core::data::notice::compose(&notice).unwrap();
        let guessed = width(&notice, &said, None);
        assert!(guessed > 620.0, "{guessed}");
        let body = Rect::new(0.0, 0.0, guessed, H);
        let mut c = Measurer;
        draw(&mut c, body, &notice, &said, None, None, None);
        let measured = width(&notice, &said, None);
        assert!(measured > 620.0, "{measured}");
        let expected = (TEXT_X + said.subtitle.chars().count() as f32 * 9.0 + TEXT_END + 2.0)
            .ceil()
            .max(W);
        assert_eq!(measured, expected);
        assert!(measured > guessed, "{measured} vs guess {guessed}");
    }

    #[test]
    fn a_light_tile_gets_a_dark_initial() {
        assert_eq!(
            ink_on(Color::rgb(250, 240, 200)),
            Color::rgb(0x14, 0x14, 0x18)
        );
        assert_eq!(ink_on(Color::rgb(0x25, 0xD3, 0x66)), palette::TEXT);
    }
}
