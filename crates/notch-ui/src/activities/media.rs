//! The collapsed music pill (`pill/media.rs`): album art at the left, the
//! song ("Title · artist") or an equalizer between them, and, in the Pill
//! and Diorama themes, a glow of the album's colour along the bottom edge.
//!
//! The width rule is the reference's: Pill and Diorama are as wide as their
//! words (between 240 and 300 DIPs, in 8-DIP steps); Classic is a fixed
//! 120-DIP pill that widens to 300 for three seconds after a new track
//! starts, when it shows the title (the peek, `activities.rs:2821`).
//!
//! While a synced line is being sung it takes the middle (`pill/media.rs`);
//! between lines the song does.

use notch_core::data::media::MediaSession;
use notch_core::geom::{palette, Color, Rect};

use crate::canvas::{Canvas, TextStyle, Weight};
use crate::icons::{self, Icon};

/// Every collapsed pill is this tall (`pill/media.rs:26`).
pub const H: f32 = 32.0;
pub const H_TWO: f32 = 46.0;
/// Art and equalizer sides together (`pill/media.rs:34`).
const SIDES: f32 = 88.0;
pub const MIN_W: f32 = 240.0;
/// The width the middle measures in, so text layout doesn't follow a morph
/// (`pill/media.rs:154`).
const AREA_W: f32 = 432.0;
const ARTIST_MIN: f32 = 64.0;
const W_STEP: f32 = 8.0;
/// The art: 20 DIPs, 6 in from the end (`pill/media.rs:54-56`).
const ART: f32 = 20.0;
const ART_INSET: f32 = 6.0;
const ART_R: f32 = 6.0;
/// Classic's art: 22 DIPs, 12 in (`activities.rs:574`).
const C_ART: f32 = 22.0;
const C_ART_INSET: f32 = 12.0;
const C_TEXT_GAP: f32 = 10.0;
const TEXT_CLEAR: f32 = 4.0;
/// The equalizer: 4 bars 3 wide and 2 apart, 13 in from the end
/// (`pill/media.rs:62-70`).
const BARS: usize = 4;
const BAR_W: f32 = 3.0;
const BAR_GAP: f32 = 2.0;
const EQ_RIGHT: f32 = 13.0;
const EQ_W: f32 = BARS as f32 * BAR_W + (BARS - 1) as f32 * BAR_GAP;
const BAR_LOW: f32 = 4.0;
const BAR_HIGH: f32 = 14.0;
const BARS_STILL: [f32; BARS] = [0.45, 0.85, 0.3, 0.65];
/// Classic's equalizer box: 20×16, 34 in from the right
/// (`activities.rs:577`).
const C_EQ_RIGHT: f32 = 34.0;
const C_EQ_W: f32 = 20.0;
const C_EQ_H: f32 = 16.0;
const C_BAR_GAP: f32 = 2.5;
/// The glow: the bottom 15 DIPs (`pill/media.rs:74-76`).
const GLOW_BAND: f32 = 15.0;
const GLOW_ALPHA: f32 = 0.55;
const GLOW_ROWS: usize = 30;
/// Paused, the art and the text dim (`pill/media.rs:80-82`).
const PAUSED_ART: f32 = 0.55;
const PAUSED_TEXT: f32 = 0.65;

/// The width for measured words, rounded up to a step.
fn fit(want: f32, max: f32) -> f32 {
    (((want + SIDES) / W_STEP).ceil() * W_STEP).clamp(MIN_W, max)
}

/// Draw the collapsed music pill; returns the width its words ask for.
/// `capsule` is the Pill/Diorama layout (glow, 20-DIP art); Classic keeps
/// its 22-DIP art, sine bars and no glow, but names the song too.
#[allow(clippy::too_many_arguments)]
/// The lyric pill's one line: the words being sung with their fill, and the
/// previous line still gliding out (Apple's karaoke, one row).
pub struct LyricView {
    pub text: String,
    pub words: Vec<(String, f32)>,
    pub bg: Vec<(String, f32)>,
    pub prev_words: Vec<(String, f32)>,
    pub prev_bg: Vec<(String, f32)>,
    pub transition: f32,
    /// 0..1 through the line change (the page's own scroll easing); the line
    /// rises into place, and only the current line is ever drawn.
    pub progress: f32,
    pub dots: Option<f32>,
}

#[allow(clippy::too_many_arguments)]
pub fn draw(
    c: &mut impl Canvas,
    body: Rect,
    media: &MediaSession,
    level: f32,
    playing: bool,
    now: f64,
    accent: Color,
    capsule: bool,
    line: Option<&LyricView>,
    max_w: f32,
) -> f32 {
    if capsule {
        pill(c, body, media, level, playing, now, accent, line, max_w)
    } else {
        classic(c, body, media, level, playing, now, accent, line, max_w)
    }
}

#[allow(clippy::too_many_arguments)]
fn pill(
    c: &mut impl Canvas,
    body: Rect,
    media: &MediaSession,
    level: f32,
    playing: bool,
    now: f64,
    accent: Color,
    line: Option<&LyricView>,
    max_w: f32,
) -> f32 {
    let max_w = max_w.max(MIN_W);
    let cy = body.center().y;
    glow(c, body, accent, level);
    let art = Rect::new(body.x + ART_INSET, cy - ART / 2.0, ART, ART);
    draw_art(c, media, art, ART_R, lerp(PAUSED_ART, 1.0, level));
    let eq_x = body.right() - EQ_RIGHT - EQ_W;
    equalizer(c, eq_x, cy, accent, level, level > 0.0 || playing, now);
    let (want, capped) = match line {
        Some(view) => (
            lyric_line(
                c,
                body,
                view,
                art.right() + TEXT_CLEAR,
                eq_x - TEXT_CLEAR,
                lerp(PAUSED_TEXT, 1.0, level),
                max_w - SIDES,
            ),
            max_w,
        ),
        None => (
            middle(
                c,
                body,
                media,
                art.right() + TEXT_CLEAR,
                eq_x - TEXT_CLEAR,
                lerp(PAUSED_TEXT, 1.0, level),
            ),
            max_w,
        ),
    };
    fit(want, capped)
}

#[allow(clippy::too_many_arguments)]
fn classic(
    c: &mut impl Canvas,
    body: Rect,
    media: &MediaSession,
    level: f32,
    playing: bool,
    now: f64,
    accent: Color,
    line: Option<&LyricView>,
    max_w: f32,
) -> f32 {
    let max_w = max_w.max(MIN_W);
    let cy = body.center().y;
    let art = Rect::new(body.x + C_ART_INSET, cy - C_ART / 2.0, C_ART, C_ART);
    draw_art(c, media, art, ART_R, lerp(PAUSED_ART, 1.0, level));
    let eq = Rect::new(body.right() - C_EQ_RIGHT, cy - C_EQ_H / 2.0, C_EQ_W, C_EQ_H);
    classic_equalizer(c, eq, accent, level > 0.0 || playing, now);
    // The song shows in Classic too: the reference only peeks a new track,
    // but a title-less pill read as broken next to the other themes. A sung
    // line takes the middle, centred as in the reference.
    let (want, capped) = match line {
        Some(view) => (
            lyric_line(
                c,
                body,
                view,
                art.right() + C_TEXT_GAP,
                eq.x - C_TEXT_GAP,
                lerp(PAUSED_TEXT, 1.0, level),
                max_w - SIDES,
            ),
            max_w,
        ),
        None => (
            classic_text(
                c,
                body,
                media,
                art.right() + C_TEXT_GAP,
                eq.x - C_TEXT_GAP,
                lerp(PAUSED_TEXT, 1.0, level),
            ),
            max_w,
        ),
    };
    fit(want, capped)
}

/// The line being sung, centred in the pill and cut where the art and the
/// bars are. The same word layout as the page (`draw_words`): the current
/// line fills word by word, the previous one glides out and fades.
fn fit_line_words(
    c: &mut impl Canvas,
    words: &[String],
    fills: &[f32],
    style: &TextStyle,
    max_w: f32,
) -> (Vec<String>, Vec<f32>, f32) {
    let space = c.measure(" ", style, f32::INFINITY).0;
    let ell = "\u{2026}";
    let ell_w = c.measure(ell, style, f32::INFINITY).0;
    let widths: Vec<f32> = words
        .iter()
        .map(|w| c.measure(w, style, f32::INFINITY).0)
        .collect();
    let total = widths.iter().sum::<f32>() + space * words.len().saturating_sub(1) as f32;
    if total <= max_w {
        return (words.to_vec(), fills.to_vec(), total);
    }
    let mut out_w = Vec::new();
    let mut out_f = Vec::new();
    let mut used = 0.0f32;
    let limit = (max_w - ell_w).max(0.0);
    for (i, word) in words.iter().enumerate() {
        let ww = widths[i];
        let add = if out_w.is_empty() { ww } else { space + ww };
        if used + add > limit {
            if out_w.is_empty() {
                let mut keep = String::new();
                let mut kw = 0.0f32;
                for ch in word.chars() {
                    let mut cand = keep.clone();
                    cand.push(ch);
                    let cw = c.measure(&cand, style, f32::INFINITY).0;
                    if cw > limit {
                        break;
                    }
                    keep = cand;
                    kw = cw;
                }
                if !keep.is_empty() {
                    out_w.push(keep);
                    out_f.push(fills.get(i).copied().unwrap_or(1.0));
                    used = kw;
                }
            }
            break;
        }
        out_w.push(word.clone());
        out_f.push(fills.get(i).copied().unwrap_or(1.0));
        used += add;
    }
    out_w.push(ell.to_string());
    out_f.push(0.0);
    let width = used + if used > 0.0 { space } else { 0.0 } + ell_w;
    (out_w, out_f, width)
}

#[allow(clippy::too_many_arguments)]
fn draw_pill_row(
    c: &mut impl Canvas,
    x0: f32,
    clip_w: f32,
    max_w: f32,
    base_cy: f32,
    rise: f32,
    alpha: f32,
    expand: f32,
    words: &[(String, f32)],
    bg: &[(String, f32)],
    style: &TextStyle,
    bg_style: &TextStyle,
) -> f32 {
    let mut want: f32 = 0.0;
    if !words.is_empty() {
        let raw_words: Vec<String> = words.iter().map(|(word, _)| word.clone()).collect();
        let raw_fills: Vec<f32> = words.iter().map(|(_, fill)| *fill).collect();
        let (out, fills, width) = fit_line_words(c, &raw_words, &raw_fills, style, max_w);
        want = want.max(width);
        let rows = vec![(0..out.len()).collect::<Vec<usize>>()];
        let yy = base_cy + rise - 10.0;
        c.with_alpha(alpha, |c| {
            crate::pages::media::draw_words(
                c,
                Rect::new(x0, yy, clip_w.max(width), 20.0),
                yy,
                20.0,
                &out,
                &fills,
                &rows,
                style.size,
                1.0,
            );
        });
    }
    if expand > 0.01 && !bg.is_empty() {
        let raw_words: Vec<String> = bg.iter().map(|(word, _)| word.clone()).collect();
        let raw_fills: Vec<f32> = bg.iter().map(|(_, fill)| *fill).collect();
        let (out, fills, width) = fit_line_words(c, &raw_words, &raw_fills, bg_style, max_w);
        want = want.max(width);
        let rows = vec![(0..out.len()).collect::<Vec<usize>>()];
        let yy = base_cy + rise + 18.0 * expand - 10.0;
        c.with_alpha(alpha * 0.78 * expand, |c| {
            crate::pages::media::draw_words(
                c,
                Rect::new(x0, yy, clip_w.max(width), 20.0),
                yy,
                20.0,
                &out,
                &fills,
                &rows,
                bg_style.size,
                1.0,
            );
        });
    }
    want
}

#[allow(clippy::too_many_arguments)]
fn lyric_line(
    c: &mut impl Canvas,
    body: Rect,
    view: &LyricView,
    x0: f32,
    x1: f32,
    alpha: f32,
    max_w: f32,
) -> f32 {
    let style = TextStyle::body().weight(Weight::Semibold);
    let bg_style = TextStyle::new(12.0).weight(Weight::Medium);
    let clip_w = (x1 - x0).max(0.0);
    let expand = ((body.h - H) / (H_TWO - H)).clamp(0.0, 1.0);
    let base_cy = body.center().y - 9.0 * expand;
    c.clip(Rect::new(x0, body.y, clip_w, body.h));
    if let Some(progress) = view.dots {
        let cx = x0 + clip_w / 2.0;
        c.with_alpha(alpha, |c| {
            for k in 0..3i32 {
                let f = (progress * 3.0 - k as f32).clamp(0.0, 1.0);
                let a = 0.35 + 0.65 * f;
                c.fill_circle(
                    notch_core::geom::Point::new(cx + (k as f32 - 1.0) * 8.0, base_cy),
                    2.2,
                    palette::TEXT.with_alpha((a * 255.0).round() as u8),
                );
            }
        });
        c.unclip();
        return 44.0;
    }
    let k = view.transition.clamp(0.0, 1.0);
    let ease = |x: f32| 1.0 - (1.0 - x).powi(3);
    let changing = !view.prev_words.is_empty() && k < 1.0;
    let (a_in, rise_in, a_out, rise_out) = if changing {
        let come = ease(((k - 0.25) / 0.75).clamp(0.0, 1.0));
        let gone = (k / 0.5).min(1.0);
        (
            come,
            4.0 * (1.0 - come),
            (1.0 - gone) * (1.0 - gone),
            -4.0 * ease(gone),
        )
    } else {
        (1.0, 0.0, 0.0, 0.0)
    };
    let mut want: f32 = 0.0;
    if changing && a_out > 0.004 {
        want = want.max(draw_pill_row(
            c,
            x0,
            clip_w,
            max_w,
            base_cy,
            rise_out,
            alpha * a_out,
            expand,
            &view.prev_words,
            &view.prev_bg,
            &style,
            &bg_style,
        ));
    }
    want = want.max(draw_pill_row(
        c,
        x0,
        clip_w,
        max_w,
        base_cy,
        rise_in,
        alpha * a_in,
        expand,
        &view.words,
        &view.bg,
        &style,
        &bg_style,
    ));
    c.unclip();
    want
}

fn middle(
    c: &mut impl Canvas,
    body: Rect,
    media: &MediaSession,
    x0: f32,
    x1: f32,
    alpha: f32,
) -> f32 {
    let (main, rest) = song(media);
    if main.is_empty() {
        return 0.0;
    }
    let main_st = TextStyle::body().weight(Weight::Semibold);
    let rest_st = TextStyle::body().color(palette::TEXT_DIM);
    let rest = rest_with_separator(rest);
    let mw = c.measure(main, &main_st, 10_000.0).0;
    let rw = if rest.is_empty() {
        0.0
    } else {
        c.measure(&rest, &rest_st, 10_000.0).0
    };
    let shown = if rw > 0.0 && (rw <= AREA_W || AREA_W >= ARTIST_MIN) {
        rw.min(AREA_W)
    } else {
        0.0
    };
    let avail = (x1 - x0).max(0.0);
    c.clip(Rect::new(x0, body.y, avail, body.h));
    c.with_alpha(alpha, |c| {
        if mw + shown > avail {
            // No room for the whole title: keep its start and cut the end
            // with an ellipsis. The artist is dropped first; centering the
            // whole line here cut the first letters inside the capsule.
            c.text(main, Rect::new(x0, body.y, avail, body.h), &main_st);
        } else {
            let x = body.center().x - (mw + shown) / 2.0;
            c.text(main, Rect::new(x, body.y, mw + 2.0, body.h), &main_st);
            if shown > 0.0 {
                let w = if shown < rw { shown } else { rw + 2.0 };
                c.text(&rest, Rect::new(x + mw, body.y, w, body.h), &rest_st);
            }
        }
    });
    c.unclip();
    mw.min(AREA_W) + shown
}

/// Classic's song: the title first, the artist after it while there is room
/// for more than an ellipsis (`activities.rs:542-568`). Left-aligned after
/// the art, so it reads from where the eye lands rather than floating. The
/// width both words ask for is returned (measured whole, not clipped).
fn classic_text(
    c: &mut impl Canvas,
    body: Rect,
    media: &MediaSession,
    x0: f32,
    x1: f32,
    alpha: f32,
) -> f32 {
    let (main, rest) = song(media);
    if main.is_empty() {
        return 0.0;
    }
    let main_st = TextStyle::body().weight(Weight::Semibold);
    let rest_st = TextStyle::body().color(palette::TEXT_DIM);
    let rest = rest_with_separator(rest);
    let tw = c.measure(main, &main_st, 10_000.0).0;
    let rw = if rest.is_empty() {
        0.0
    } else {
        c.measure(&rest, &rest_st, 10_000.0).0
    };
    let avail = (x1 - x0).max(0.0);
    c.with_alpha(alpha, |c| {
        if tw >= avail {
            c.text(main, Rect::new(x0, body.y, avail, body.h), &main_st);
            return;
        }
        c.text(main, Rect::new(x0, body.y, tw + 2.0, body.h), &main_st);
        let room = avail - tw;
        if !rest.is_empty() && room >= 32.0 {
            c.text(&rest, Rect::new(x0 + tw, body.y, room, body.h), &rest_st);
        }
    });
    tw + rw
}

/// `(title, artist)`, the artist when the title is empty; the player name
/// when both are (`MediaSession::line`'s order, measured here apart).
fn song(media: &MediaSession) -> (&str, &str) {
    let title = media.title.trim();
    let artist = media.artist.trim();
    match (title.is_empty(), artist.is_empty()) {
        (false, _) => (title, artist),
        (true, false) => (artist, ""),
        (true, true) => (media.player.trim(), ""),
    }
}

fn rest_with_separator(rest: &str) -> String {
    if rest.is_empty() {
        String::new()
    } else {
        format!(" \u{b7} {rest}")
    }
}

fn draw_art(c: &mut impl Canvas, media: &MediaSession, r: Rect, radius: f32, alpha: f32) {
    c.with_alpha(alpha, |c| match &media.art {
        Some(art) => {
            let img = crate::canvas::Image {
                w: art.w,
                h: art.h,
                rgba: &art.rgba,
            };
            c.push_outline_mask(&crate::themes::pill::segments(r, radius));
            c.image_smooth(&img, r);
            c.pop_mask();
        }
        None => {
            c.fill_rrect(r, radius, palette::SURFACE_HOVER);
            icons::draw(
                c,
                Icon::Music,
                r.inset(4.0),
                Color::rgba(255, 255, 255, 217),
            );
        }
    });
}

fn equalizer(c: &mut impl Canvas, x: f32, cy: f32, color: Color, level: f32, moving: bool, t: f64) {
    let s = c.scale().max(0.1);
    for (i, still) in BARS_STILL.iter().enumerate() {
        let k = if moving { bounce(i, t) } else { *still };
        let h = BAR_LOW + (BAR_HIGH - BAR_LOW) * k * level;
        let bx = ((x + i as f32 * (BAR_W + BAR_GAP)) * s).round() / s;
        c.fill_rrect(Rect::new(bx, cy - h / 2.0, BAR_W, h), BAR_W / 2.0, color);
    }
}

/// Classic's bars: four walls filling the box, each on its own sine
/// (`activities.rs:494-505`). Paused they stand at a quarter height.
fn classic_equalizer(c: &mut impl Canvas, r: Rect, color: Color, playing: bool, t: f64) {
    let bw = (r.w - C_BAR_GAP * (BARS as f32 - 1.0)) / BARS as f32;
    for i in 0..BARS {
        let phase = t * (5.0 + i as f64 * 1.3) + i as f64 * 1.7;
        let amp = if playing {
            0.35 + 0.65 * (0.5 + 0.5 * phase.sin()) as f32
        } else {
            0.25
        };
        let h = (r.h * amp).max(3.0);
        let x = r.x + i as f32 * (bw + C_BAR_GAP);
        c.fill_rrect(Rect::new(x, r.center().y - h / 2.0, bw, h), bw / 2.0, color);
    }
}

/// How high bar `i` stands at `t` (0..1 of its range): two waves a bar at
/// rates that never line up, so the bars don't fall into one rhythm
/// (`pill/media.rs:400-410`).
fn bounce(i: usize, t: f64) -> f32 {
    const SLOW: [(f64, f64); BARS] = [(8.2, 0.0), (10.6, 1.9), (7.4, 3.7), (9.5, 5.3)];
    const FAST: [(f64, f64); BARS] = [(13.3, 2.4), (15.8, 0.7), (12.1, 4.6), (14.6, 1.3)];
    let ((a, p), (b, q)) = (SLOW[i], FAST[i]);
    (0.5 + 0.3 * (a * t + p).sin() + 0.2 * (b * t + q).sin()).clamp(0.0, 1.0) as f32
}

/// The album's colour rising along the bottom edge (`pill/media.rs:414-444`):
/// one row of device pixels at a time, its alpha growing to the edge, each
/// row as wide as the capsule is there.
fn glow(c: &mut impl Canvas, body: Rect, color: Color, level: f32) {
    let a = GLOW_ALPHA * level;
    if a <= 0.004 {
        return;
    }
    let s = c.scale().max(0.1);
    let px = ((GLOW_BAND * s / GLOW_ROWS as f32).ceil()).max(1.0);
    let rows = ((GLOW_BAND * s / px).round() as usize).clamp(1, GLOW_ROWS);
    let row = px / s;
    let bottom = (body.bottom() * s).round() / s;
    let (r, cy) = (body.h / 2.0, body.center().y);
    for i in 0..rows {
        let (y1, y0) = (bottom - i as f32 * row, bottom - (i + 1) as f32 * row);
        let dy = (y0 - cy).abs().max((y1 - cy).abs());
        let t = 1.0 - (i as f32 + 0.5) / rows as f32;
        let alpha = a * t * t;
        if dy > r || alpha < 0.002 {
            continue;
        }
        let dx = r - (r * r - dy * dy).max(0.0).sqrt();
        c.fill_rect(
            Rect::new(body.x + dx, y0, body.w - 2.0 * dx, row),
            color.with_alpha((alpha * 255.0) as u8),
        );
    }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t.clamp(0.0, 1.0)
}

#[cfg(test)]
fn fit_for_test(w: f32, max: f32) -> f32 {
    fit(w, max)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::Seg;
    use notch_core::geom::Point;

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
        fn path(&mut self, _: &[Seg], _: Option<Color>, _: Option<(Color, f32)>) {}
        fn fill_path_stops(&mut self, _: &[Seg], _: f32, _: f32, _: &[(f32, Color)]) {}
        fn push_shape_mask(&mut self, _: Rect, _: f32, _: f32) {}
        fn push_outline_mask(&mut self, _: &[Seg]) {}
        fn pop_mask(&mut self) {}
        fn clip(&mut self, _: Rect) {}
        fn unclip(&mut self) {}
        fn translate(&mut self, _: f32, _: f32) {}
        fn reset_transform(&mut self) {}
        fn scale_about(&mut self, _: Point, _: f32) {}
        fn text(&mut self, _: &str, _: Rect, _: &TextStyle) {}
        fn measure(&mut self, s: &str, _: &TextStyle, _: f32) -> (f32, f32) {
            (s.chars().count() as f32 * 7.0, 16.0)
        }
        fn image(&mut self, _: &crate::canvas::Image<'_>, _: Rect) {}
    }

    #[test]
    fn a_long_pill_line_is_ellipsised_to_fit() {
        let mut c = Measurer;
        let style = TextStyle::body().weight(Weight::Semibold);
        let words = vec![
            "one".to_string(),
            "two".to_string(),
            "three".to_string(),
            "four".to_string(),
        ];
        let fills = vec![1.0; words.len()];
        let (all, _, total) = fit_line_words(&mut c, &words, &fills, &style, 500.0);
        assert_eq!(all, words);
        assert!(total <= 500.0);
        let (cut, fills, width) = fit_line_words(&mut c, &words, &fills, &style, 70.0);
        assert_eq!(cut, vec!["one", "two", "\u{2026}"]);
        assert_eq!(fills.len(), cut.len());
        assert!(width <= 70.0, "{width}");
    }

    #[test]
    fn the_pill_fits_its_text_in_steps() {
        assert_eq!(fit_for_test(0.0, 300.0), MIN_W);
        assert_eq!(fit_for_test(200.0, 300.0), 288.0);
        assert_eq!(fit_for_test(153.0, 300.0), 248.0);
        assert_eq!(fit_for_test(1_000.0, 300.0), 300.0);
    }

    #[test]
    fn bars_stay_in_range() {
        for i in 0..BARS {
            for n in 0..2_000 {
                let k = bounce(i, n as f64 / 60.0);
                assert!((0.0..=1.0).contains(&k));
            }
        }
    }

    #[test]
    fn a_long_song_keeps_all_its_width() {
        // Measured against the fixed area, not the pill's own clip: a narrow
        // pill must still ask to grow to its words (the artist is not cut
        // for want of room).
        assert_eq!(fit_for_test(AREA_W, 300.0), 300.0);
    }
}
