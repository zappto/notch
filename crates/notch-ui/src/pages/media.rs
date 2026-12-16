//! The Music page (`pages/media.rs:294-583`): album art, the track's words, a
//! seekable progress bar, times and transport controls. Lyrics are E6: the
//! page takes the full width with no right column yet.
//!
//! The geometry is the reference's own (104-DIP art, rows on its 20-DIP
//! rhythm, a 44-DIP play button), but the page is 148 DIP tall and the card
//! 216, so it no longer leaves the space the lyrics column would need.
//! Everything is derived from the card's body, so what is drawn and what a
//! press hits are the same rectangles.

use notch_core::data::media::{Controls, MediaSession};
use notch_core::geom::{palette, Color, Point, Rect};
use notch_core::lrc::Lyrics;

use crate::canvas::{Align, Canvas, TextStyle, Weight};
use crate::icons::{self, Icon};
use crate::pages::content_rect;

/// Content height with a session (`pages/media.rs:41`).
pub const H: f32 = 148.0;
const ART: f32 = 104.0;
/// The player's icon sits in a square notch at the cover's corner: no
/// background of its own, the cover simply ends at the notch's edges.
const NOTCH: f32 = 32.0;
/// The notch's inner (top-left) corner is rounded; the rest stay square.
const NOTCH_R: f32 = 6.0;
const BADGE_ICON: f32 = 27.0;
const ART_RADIUS: f32 = 14.0;
const GAP_ART: f32 = 16.0;
const TITLE_Y: f32 = -6.0;
const TITLE_H: f32 = 22.0;
const ARTIST_Y: f32 = 16.0;
const BAR_Y: f32 = 52.0;
const BAR_H: f32 = 4.0;
const BAR_HIT: f32 = 7.0;
const TIMES_Y: f32 = 61.0;
const TIMES_H: f32 = 14.0;
const CONTROLS_CY: f32 = 108.0;
const PLAY_D: f32 = 44.0;
const SIDE_BTN: f32 = 38.0;
const CONTROL_ICON: f32 = 20.0;
const SPACING_MIN: f32 = 40.0;
const SPACING_MAX: f32 = 60.0;
/// The lyrics column (`pages/media.rs:56-60`): a share of the content,
/// enough middle left for the words and the controls.
const LYRICS_SHARE: f32 = 0.42;
const GAP_LYRICS: f32 = 20.0;
const MIN_LYRICS_W: f32 = 110.0;
const MIN_MID_W: f32 = 176.0;
const LYRIC_ROW: f32 = 22.0;
/// Lyric rows above and below the scroll position (the reference's
/// `ROWS_ABOVE`/`ROWS_BELOW`, trimmed to what the column shows).
const LYRIC_ROWS: i32 = 3;
/// Rows fade out over this much of the column's top/bottom edge.
const LYRIC_EDGE: f32 = 30.0;
const LYRIC_MIN: f32 = 13.0;
const LYRIC_MAX: f32 = 16.0;
/// Background vocals sit smaller under their line (Apple's x-bg inset).
const LYRIC_BG_MAX: f32 = 11.0;

/// Where the page's controls sit, in the card's space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    /// The seek bar with its comfortable hit band.
    pub bar: Rect,
    pub prev: Rect,
    pub play: Rect,
    pub next: Rect,
    /// The lyrics column, when the page has one.
    pub lyrics: Option<Rect>,
}

/// What a press on the page asks for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hit {
    /// A fraction of the track: the press landed on the bar.
    Seek(f32),
    Prev,
    PlayPause,
    Next,
}

/// The lyrics column's width, when there is room for one.
fn lyrics_width(content_w: f32) -> Option<f32> {
    let w = (content_w * LYRICS_SHARE)
        .min(content_w - ART - GAP_ART - GAP_LYRICS - MIN_MID_W)
        .max(0.0);
    (w >= MIN_LYRICS_W).then_some(w.round())
}

pub fn layout(body: Rect, lyrics: bool) -> Layout {
    let c = content_rect(body);
    let lyr_w = lyrics.then(|| lyrics_width(c.w)).flatten();
    let mid_x = c.x + ART + GAP_ART;
    let mid_w = (c.w - ART - GAP_ART - lyr_w.map_or(0.0, |w| w + GAP_LYRICS)).max(0.0);
    let cx = mid_x + mid_w / 2.0;
    let cy = c.y + CONTROLS_CY;
    let spacing = ((mid_w - SIDE_BTN) / 2.0).clamp(SPACING_MIN, SPACING_MAX);
    Layout {
        bar: Rect::new(mid_x, c.y + BAR_Y - BAR_HIT, mid_w, BAR_H + 2.0 * BAR_HIT),
        prev: Rect::from_center(Point::new(cx - spacing, cy), SIDE_BTN, SIDE_BTN),
        play: Rect::from_center(Point::new(cx, cy), PLAY_D, PLAY_D),
        next: Rect::from_center(Point::new(cx + spacing, cy), SIDE_BTN, SIDE_BTN),
        lyrics: lyr_w.map(|w| Rect::new(c.right() - w, c.y, w, c.h)),
    }
}

pub fn hit(body: Rect, at: Point, lyrics: bool, controls: Controls) -> Option<Hit> {
    let l = layout(body, lyrics);
    if controls.seek && l.bar.contains(at) {
        return Some(Hit::Seek(
            ((at.x - l.bar.x) / l.bar.w.max(1.0)).clamp(0.0, 1.0),
        ));
    }
    if controls.prev && l.prev.contains(at) {
        return Some(Hit::Prev);
    }
    if controls.play_pause && l.play.contains(at) {
        return Some(Hit::PlayPause);
    }
    if controls.next && l.next.contains(at) {
        return Some(Hit::Next);
    }
    None
}

/// Draw the page; `seek` is the fraction under the pointer while dragging.
#[allow(clippy::too_many_arguments)]
pub fn draw(
    c: &mut impl Canvas,
    body: Rect,
    media: Option<&MediaSession>,
    position_us: i64,
    seek: Option<f32>,
    lyrics: Option<&Lyrics>,
    lyrics_note: Option<&str>,
    badge: Option<&notch_core::data::media::Artwork>,
    lyric_scroll: f32,
    lyric_time: f64,
) -> Vec<(usize, Rect)> {
    let Some(m) = media else {
        empty(c, body);
        return Vec::new();
    };
    let content = content_rect(body);
    let art = Rect::new(content.x, content.y, ART, ART);
    draw_art(c, m, art);
    // The icon floats in the scooped corner: no box, no background — its own
    // transparent pixels show whatever is behind it.
    let notch = Rect::new(art.right() - NOTCH, art.bottom() - NOTCH, NOTCH, NOTCH);
    // The icon keeps its place in the notch at the cover's corner.
    let icon_rect = Rect::from_center(notch.center(), BADGE_ICON, BADGE_ICON);
    match badge {
        Some(badge_art) => {
            let img = crate::canvas::Image {
                w: badge_art.w,
                h: badge_art.h,
                rgba: &badge_art.rgba,
            };
            c.push_outline_mask(&crate::themes::pill::segments(icon_rect, BADGE_ICON / 2.0));
            c.image_smooth(&img, icon_rect);
            c.pop_mask();
        }
        None => {
            let app = app_label(&m.player);
            let initial = app
                .chars()
                .next()
                .map(|ch| ch.to_uppercase().collect::<String>())
                .unwrap_or_else(|| "?".into());
            c.fill_circle(icon_rect.center(), BADGE_ICON / 2.0, palette::SURFACE_HOVER);
            c.text_centered(
                &initial,
                icon_rect,
                &TextStyle::new(12.0)
                    .weight(Weight::Semibold)
                    .align(Align::Center)
                    .color(palette::TEXT),
            );
        }
    }

    let show_lyrics = lyrics.is_some() || lyrics_note.is_some();
    let lyr_w = show_lyrics.then(|| lyrics_width(content.w)).flatten();
    let mid_x = content.x + ART + GAP_ART;
    let mid_w = (content.w - ART - GAP_ART - lyr_w.map_or(0.0, |w| w + GAP_LYRICS)).max(0.0);
    let mut rows = Vec::new();
    if let Some(w) = lyr_w {
        let col = Rect::new(content.right() - w, content.y, w, content.h);
        match (lyrics, lyrics_note) {
            (Some(lyrics), _) => rows = draw_lyrics(c, col, lyrics, lyric_scroll, lyric_time),
            (None, Some(note)) => draw_lyrics_note(c, col, note),
            (None, None) => {}
        }
    }
    let title = match m.title.trim() {
        "" => "Unknown title",
        title => title,
    };
    let artist = match m.artist.trim() {
        "" => m.album.trim(),
        artist => artist,
    };
    let accent = m
        .art
        .as_ref()
        .map(|art| art.accent)
        .unwrap_or(palette::ACCENT);
    let playing = m.status == notch_core::data::media::Playback::Playing;

    c.text(
        title,
        Rect::new(mid_x, content.y + TITLE_Y, mid_w, TITLE_H),
        &TextStyle::headline(),
    );
    if !artist.is_empty() {
        c.text(
            artist,
            Rect::new(mid_x, content.y + ARTIST_Y, mid_w, 18.0),
            &TextStyle::body().color(palette::TEXT_DIM),
        );
    }

    let length = m.length_us.max(0);
    // Without a length the player still has a position: the elapsed clock
    // runs and the track stays quiet. Clamping to a zero length would pin
    // the clock at 0:00 and freeze the page.
    let position = seek
        .filter(|_| length > 0)
        .map(|f| (f64::from(f) * length as f64).round() as i64)
        .unwrap_or(position_us)
        .max(0);
    let bar = Rect::new(mid_x, content.y + BAR_Y, mid_w, BAR_H);
    if length > 0 {
        progress(c, bar, fraction(position, length), accent, playing);
    } else {
        // Unknown length (some browser players never send `mpris:length`):
        // the reference draws a quiet, inert track.
        c.fill_rrect(bar, BAR_H / 2.0, palette::TRACK.with_alpha(26));
    }
    times(c, mid_x, content.y + TIMES_Y, mid_w, position, length);

    let l = layout(body, lyr_w.is_some());
    // A control the player does not offer is drawn inert and takes no input
    // (`pages/media.rs:546-585`).
    let can = m.controls;
    control(
        c,
        l.prev,
        Icon::Prev,
        if can.prev {
            palette::TEXT
        } else {
            palette::DISABLED
        },
    );
    control(
        c,
        l.next,
        Icon::Next,
        if can.next {
            palette::TEXT
        } else {
            palette::DISABLED
        },
    );
    // The play button: a disc in the album's colour (white when there is no
    // art), carrying the opposite glyph; grey when the player has no say.
    let glyph = if playing { Icon::Pause } else { Icon::Play };
    let glyph_rect = Rect::from_center(l.play.center(), CONTROL_ICON, CONTROL_ICON);
    if can.play_pause {
        c.fill_circle(l.play.center(), PLAY_D / 2.0, accent);
        icons::draw(c, glyph, glyph_rect, ink_on(accent));
    } else {
        c.fill_circle(l.play.center(), PLAY_D / 2.0, palette::SURFACE);
        icons::draw(c, glyph, glyph_rect, palette::DISABLED);
    }
    rows
}

fn draw_art(c: &mut impl Canvas, m: &MediaSession, r: Rect) {
    c.push_outline_mask(&art_path(r, ART_RADIUS, NOTCH));
    match m.art.as_ref() {
        Some(art) => {
            let img = crate::canvas::Image {
                w: art.w,
                h: art.h,
                rgba: &art.rgba,
            };
            c.image_smooth(&img, r);
        }
        None => {
            c.fill_rrect(r, ART_RADIUS, palette::SURFACE_HOVER);
            icons::draw(c, Icon::Music, r.inset(34.0), palette::TEXT_FAINT);
        }
    }
    c.pop_mask();
}

/// The cover's outline: rounded, with a square notch cut from the
/// bottom-right corner; only the notch's inner (top-left) corner is rounded.
fn art_path(r: Rect, radius: f32, notch: f32) -> Vec<crate::canvas::Seg> {
    use crate::canvas::Seg;
    let rad = radius.min(r.h / 2.0).min(r.w / 2.0).max(0.0);
    let n = notch.min(r.w).min(r.h).max(0.0);
    let nr = NOTCH_R.min(n / 2.0);
    let (x0, y0, x1, y1) = (r.x, r.y, r.right(), r.bottom());
    let arc = |rad: f32, sweep: bool, to: Point| Seg::ArcTo {
        rx: rad,
        ry: rad,
        rotation: 0.0,
        large: false,
        sweep,
        to,
    };
    vec![
        Seg::MoveTo(Point::new(x0 + rad, y0)),
        Seg::LineTo(Point::new(x1 - rad, y0)),
        arc(rad, true, Point::new(x1, y0 + rad)),
        Seg::LineTo(Point::new(x1, y1 - n)),
        Seg::LineTo(Point::new(x1 - n + nr, y1 - n)),
        arc(nr, false, Point::new(x1 - n, y1 - n + nr)),
        Seg::LineTo(Point::new(x1 - n, y1)),
        Seg::LineTo(Point::new(x0 + rad, y1)),
        arc(rad, true, Point::new(x0, y1 - rad)),
        Seg::LineTo(Point::new(x0, y0 + rad)),
        arc(rad, true, Point::new(x0 + rad, y0)),
        Seg::Close,
    ]
}

/// The player's MPRIS name without its instance suffix, for the source line
/// (we do not read `Identity` yet): `firefox.instance_1_61` → `firefox`.
fn app_label(player: &str) -> &str {
    player.split('.').next().unwrap_or(player).trim()
}

fn progress(c: &mut impl Canvas, r: Rect, fraction: f32, accent: Color, playing: bool) {
    c.fill_rrect(r, r.h / 2.0, palette::TRACK);
    if fraction > 0.0 {
        let w = (r.w * fraction).max(r.h);
        c.fill_rrect(
            Rect::new(r.x, r.y, w, r.h),
            r.h / 2.0,
            if playing {
                accent
            } else {
                accent.with_alpha(160)
            },
        );
    }
}

fn times(c: &mut impl Canvas, x: f32, y: f32, w: f32, position: i64, length: i64) {
    let style = TextStyle::footnote().tabular(true).color(palette::TEXT_DIM);
    let left = fmt_time(position);
    c.text(&left, Rect::new(x, y, w, TIMES_H), &style);
    if length > 0 {
        let right = format!("\u{2212}{}", fmt_time((length - position).max(0)));
        let (rw, _) = c.measure(&right, &style, 400.0);
        c.text(&right, Rect::new(x + w - rw, y, rw, TIMES_H), &style);
    }
}

fn control(c: &mut impl Canvas, r: Rect, icon: Icon, ink: Color) {
    icons::draw(
        c,
        icon,
        Rect::from_center(r.center(), CONTROL_ICON, CONTROL_ICON),
        ink,
    );
}

/// The lyrics column: the current line in the middle, its neighbours fading
/// out with distance (`pages/media.rs:585-900` without the scroll spring and
/// the romanizations, which arrive with their own data).
/// The column while the lookup runs or finds nothing: the reference's own
/// status line (`pages/media.rs` "Finding lyrics…"/"No synced lyrics").
fn draw_lyrics_note(c: &mut impl Canvas, col: Rect, note: &str) {
    c.text(
        note,
        Rect::new(col.x, col.center().y - 9.0, col.w, 18.0),
        &TextStyle::footnote()
            .color(palette::TEXT_DIM)
            .align(Align::Center),
    );
}

/// The lyrics column (`pages/media.rs:942-1100`): the scroll sits on the
/// sung line, which is larger and brighter in the middle; its neighbours
/// dim with distance and fade at the column's edges. Lines wrap at word
/// boundaries, and the sung line fills word by word at lyric time `t`.
fn split_long_words(
    c: &mut impl Canvas,
    words: &[String],
    fills: &[f32],
    style: &TextStyle,
    max_w: f32,
) -> (Vec<String>, Vec<f32>) {
    let limit = max_w.max(1.0);
    let mut out_words = Vec::new();
    let mut out_fills = Vec::new();
    for (wi, word) in words.iter().enumerate() {
        let fill = fills.get(wi).copied().unwrap_or(1.0);
        if c.measure(word, style, f32::INFINITY).0 <= limit || word.chars().count() <= 1 {
            out_words.push(word.clone());
            out_fills.push(fill);
            continue;
        }
        let chars: Vec<char> = word.chars().collect();
        let n = chars.len();
        let mut at = 0usize;
        while at < n {
            let mut end = at + 1;
            let mut last_fit = at + 1;
            while end <= n {
                let piece: String = chars[at..end].iter().collect();
                if c.measure(&piece, style, f32::INFINITY).0 > limit {
                    break;
                }
                last_fit = end;
                end += 1;
            }
            let piece: String = chars[at..last_fit].iter().collect();
            let a = at as f32 / n as f32;
            let b = last_fit as f32 / n as f32;
            let f = ((fill - a) / (b - a).max(1e-6)).clamp(0.0, 1.0);
            out_words.push(piece);
            out_fills.push(f);
            at = last_fit;
        }
    }
    (out_words, out_fills)
}

struct PreparedLine {
    words: Vec<String>,
    fills: Vec<f32>,
    groups: Vec<Vec<usize>>,
    bg_words: Vec<String>,
    bg_fills: Vec<f32>,
    bg_groups: Vec<Vec<usize>>,
    roman_words: Vec<String>,
    roman_groups: Vec<Vec<usize>>,
}

fn draw_lyrics(
    c: &mut impl Canvas,
    col: Rect,
    lyrics: &Lyrics,
    scroll: f32,
    t: f64,
) -> Vec<(usize, Rect)> {
    let n = lyrics.lines.len();
    if n == 0 {
        return Vec::new();
    }
    let mut hits = Vec::new();
    let scroll = scroll.clamp(0.0, (n - 1) as f32);
    let center = col.center().y;
    let reserve = TextStyle::new(LYRIC_MAX).weight(Weight::Semibold);
    let i0 = scroll.floor() as usize;
    let frac = scroll - i0 as f32;
    let first = i0.saturating_sub(LYRIC_ROWS as usize);
    let last = (i0 + LYRIC_ROWS as usize).min(n - 1);
    let span_end = last.max(i0 + 1).min(n - 1);
    let cue = lyrics.cue_at(t);
    let sung = match cue {
        Some(notch_core::lrc::Cue::Line(i)) => Some(i),
        _ => None,
    };
    let dots_at = match cue {
        Some(notch_core::lrc::Cue::Break(i)) => Some(i),
        _ => None,
    };
    let mut start = vec![0i32; span_end + 2];
    let mut rows = vec![1i32; span_end + 1];
    let bg_reserve = TextStyle::new(LYRIC_BG_MAX).weight(Weight::Medium);
    let mut prepared: Vec<PreparedLine> = Vec::with_capacity(span_end + 1 - first);
    for i in first..=span_end {
        let line = &lyrics.lines[i];
        let timed = (Some(i) == sung).then(|| lyrics.sung(i, t)).flatten();
        let (raw_words, raw_fills): (Vec<String>, Vec<f32>) = match timed {
            Some(w) => w.into_iter().unzip(),
            None => (
                line.text.split_whitespace().map(str::to_string).collect(),
                vec![1.0; line.text.split_whitespace().count()],
            ),
        };
        let (words, fills) = split_long_words(c, &raw_words, &raw_fills, &reserve, col.w);
        let groups = wrap_words(
            c,
            &words.iter().map(String::as_str).collect::<Vec<_>>(),
            &reserve,
            col.w,
        );
        rows[i] = groups.len().max(1) as i32;
        let mut bg_words = Vec::new();
        let mut bg_fills = Vec::new();
        let mut bg_groups = Vec::new();
        if !line.bg.is_empty() {
            let raw_bg: Vec<String> = line.bg.iter().map(|w| w.text.clone()).collect();
            let raw_bg_fills: Vec<f32> = if Some(i) == sung {
                lyrics
                    .sung_bg(i, t)
                    .map(|w| w.into_iter().map(|(_, fill)| fill).collect())
                    .unwrap_or_else(|| vec![0.0; raw_bg.len()])
            } else {
                vec![0.0; raw_bg.len()]
            };
            let (sbg, fbg) = split_long_words(c, &raw_bg, &raw_bg_fills, &bg_reserve, col.w);
            bg_groups = wrap_words(
                c,
                &sbg.iter().map(String::as_str).collect::<Vec<_>>(),
                &bg_reserve,
                col.w,
            );
            rows[i] += bg_groups.len() as i32;
            bg_words = sbg;
            bg_fills = fbg;
        }
        let mut roman_words = Vec::new();
        let mut roman_groups = Vec::new();
        if !line.roman.is_empty() {
            let raw_roman: Vec<String> =
                line.roman.split_whitespace().map(str::to_string).collect();
            let raw_fills = vec![1.0; raw_roman.len()];
            let (sroman, _) = split_long_words(c, &raw_roman, &raw_fills, &bg_reserve, col.w);
            roman_groups = wrap_words(
                c,
                &sroman.iter().map(String::as_str).collect::<Vec<_>>(),
                &bg_reserve,
                col.w,
            );
            rows[i] += roman_groups.len() as i32;
            roman_words = sroman;
        }
        start[i + 1] = start[i] + rows[i];
        prepared.push(PreparedLine {
            words,
            fills,
            groups,
            bg_words,
            bg_fills,
            bg_groups,
            roman_words,
            roman_groups,
        });
    }
    let middle_row = |i: usize| start[i] as f32 + (rows[i] as f32 - 1.0) / 2.0;
    let next = if i0 < span_end {
        middle_row(i0 + 1)
    } else {
        middle_row(i0)
    };
    let scroll_row = middle_row(i0) + (next - middle_row(i0)) * frac;
    let waiting = lyrics.synced && cue.is_none() && t < lyrics.lines[0].time_s;

    c.clip(col);
    for (offset, prep) in prepared.iter().enumerate() {
        let i = first + offset;
        let line = &lyrics.lines[i];
        let text = line.text.trim();
        if text.is_empty() {
            if Some(i) == dots_at {
                let h = rows[i] as f32 * LYRIC_ROW;
                let y = center + (middle_row(i) - scroll_row) * LYRIC_ROW - h / 2.0;
                let fade = ((t - line.time_s) / 0.25).clamp(0.0, 1.0) as f32;
                let lit = Some(lyrics.line_progress(i, t));
                draw_dots(c, col.center().x, y + LYRIC_ROW / 2.0, fade, lit);
            }
            continue;
        }
        let distance = if waiting {
            (i as f32 + 1.0 - scroll).abs()
        } else {
            (i as f32 - scroll).abs()
        };
        let reach = (1.0 - distance / 2.0).clamp(0.0, 1.0);
        let size = LYRIC_MIN + (LYRIC_MAX - LYRIC_MIN) * reach;
        let base = 0.18 + 0.82 * reach * reach;
        let h = rows[i] as f32 * LYRIC_ROW;
        let y = center + (middle_row(i) - scroll_row) * LYRIC_ROW - h / 2.0;
        hits.push((i, Rect::new(col.x, y, col.w, h)));
        let middle = y + h / 2.0;
        let edge = ((middle - col.y) / LYRIC_EDGE)
            .min((col.bottom() - middle) / LYRIC_EDGE)
            .clamp(0.0, 1.0);
        let alpha = base * edge;
        let main_h = prep.groups.len() as f32 * LYRIC_ROW;
        draw_words(
            c,
            col,
            y,
            main_h,
            &prep.words,
            &prep.fills,
            &prep.groups,
            size,
            alpha,
        );
        let mut bg_h = 0.0;
        if !prep.bg_groups.is_empty() {
            bg_h = prep.bg_groups.len() as f32 * LYRIC_ROW;
            draw_words(
                c,
                col,
                y + main_h,
                bg_h,
                &prep.bg_words,
                &prep.bg_fills,
                &prep.bg_groups,
                size * 0.72,
                alpha * 0.62,
            );
        }
        if !prep.roman_groups.is_empty() {
            let roman_fills = vec![1.0; prep.roman_words.len()];
            draw_words(
                c,
                col,
                y + main_h + bg_h,
                prep.roman_groups.len() as f32 * LYRIC_ROW,
                &prep.roman_words,
                &roman_fills,
                &prep.roman_groups,
                size * 0.66,
                alpha * 0.55,
            );
        }
    }
    c.unclip();
    hits
}

/// Apple's three dots for a melody: bright, small, centred on the row.
fn draw_dots(c: &mut impl Canvas, x: f32, y: f32, fade: f32, lit: Option<f32>) {
    let outer = fade.clamp(0.0, 1.0);
    for k in 0..3i32 {
        let a = match lit {
            Some(p) => {
                let f = (p * 3.0 - k as f32).clamp(0.0, 1.0);
                0.35 + 0.65 * f
            }
            None => 1.0,
        };
        c.fill_circle(
            Point::new(x + (k as f32 - 1.0) * 8.0, y),
            2.2,
            palette::TEXT.with_alpha((0.95 * outer * a * 255.0).round() as u8),
        );
    }
}

/// The rows a line's words form when wrapped at `w`, decided at the largest
/// size: a line that brings the sung size wraps the same way while it is
/// still a neighbour (no sudden re-wrap when it becomes "now").
fn wrap_words(c: &mut impl Canvas, words: &[&str], style: &TextStyle, w: f32) -> Vec<Vec<usize>> {
    let space = c.measure(" ", style, f32::INFINITY).0;
    let mut rows: Vec<Vec<usize>> = vec![Vec::new()];
    let mut x = 0.0;
    for (k, word) in words.iter().enumerate() {
        let ww = c.measure(word, style, f32::INFINITY).0;
        if !rows.last().expect("one row").is_empty() && x + space + ww > w {
            rows.push(Vec::new());
            x = 0.0;
        }
        rows.last_mut().expect("a row").push(k);
        x += if x > 0.0 { space } else { 0.0 } + ww;
    }
    rows
}

/// Draw one line's words on the 22-DIP grid: fully sung words are bright,
/// the word being heard is revealed left to right, the rest stay dim. The
/// rows were decided at the reserved size, so the size can animate without
/// the line re-wrapping.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_words(
    c: &mut impl Canvas,
    col: Rect,
    y: f32,
    h: f32,
    words: &[String],
    fills: &[f32],
    groups: &[Vec<usize>],
    size: f32,
    alpha: f32,
) {
    let bright = TextStyle::new(size).weight(Weight::Semibold);
    let dim = TextStyle {
        color: palette::TEXT_DIM,
        ..bright
    };
    let space = c.measure(" ", &bright, f32::INFINITY).0;
    let top = y + ((h - groups.len() as f32 * LYRIC_ROW).max(0.0)) / 2.0;
    for (r, row) in groups.iter().enumerate() {
        let widths: Vec<f32> = row
            .iter()
            .map(|k| c.measure(&words[*k], &bright, f32::INFINITY).0)
            .collect();
        let row_w: f32 = widths.iter().sum::<f32>() + space * row.len().saturating_sub(1) as f32;
        let mut px = col.x + (col.w - row_w).max(0.0) / 2.0;
        let yy = top + r as f32 * LYRIC_ROW;
        for (i, k) in row.iter().enumerate() {
            let Some(word) = words.get(*k) else {
                continue;
            };
            let ww = widths[i];
            let fill = fills.get(*k).copied().unwrap_or(1.0);
            c.with_alpha(alpha, |c| {
                if fill >= 0.995 {
                    c.text(word, Rect::new(px, yy, ww + 1.0, 20.0), &bright);
                } else {
                    c.text(word, Rect::new(px, yy, ww + 1.0, 20.0), &dim);
                    if fill > 0.0 {
                        c.clip(Rect::new(px, yy, ww * fill, 20.0));
                        c.text(word, Rect::new(px, yy, ww + 1.0, 20.0), &bright);
                        c.unclip();
                    }
                }
            });
            px += ww + space;
        }
    }
}

fn empty(c: &mut impl Canvas, body: Rect) {
    let area = content_rect(body);
    let center = area.center();
    icons::draw(
        c,
        Icon::Music,
        Rect::from_center(Point::new(center.x, center.y - 22.0), 26.0, 26.0),
        Color::rgba(255, 255, 255, 90),
    );
    c.text(
        "Nothing playing",
        Rect::new(area.x, center.y - 4.0, area.w, 20.0),
        &TextStyle::headline().align(Align::Center),
    );
    c.text(
        "Play music in Spotify, a browser or any media app",
        Rect::new(area.x, center.y + 16.0, area.w, 18.0),
        &TextStyle::footnote()
            .color(palette::TEXT_DIM)
            .align(Align::Center),
    );
}

/// Black on a light disc, white on a dark one (a cover's colour can be
/// either).
fn ink_on(background: Color) -> Color {
    let luma = 0.299 * f32::from(background.r)
        + 0.587 * f32::from(background.g)
        + 0.114 * f32::from(background.b);
    if luma < 140.0 {
        Color::WHITE
    } else {
        Color::BLACK
    }
}

fn fraction(position: i64, length: i64) -> f32 {
    if length <= 0 {
        0.0
    } else {
        (position as f64 / length as f64).clamp(0.0, 1.0) as f32
    }
}

/// `M:SS` for a position in microseconds (the reference's `fmt_duration`).
fn fmt_time(us: i64) -> String {
    let seconds = (us.max(0) / 1_000_000) as u32;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::Seg;

    fn body() -> Rect {
        Rect::new(20.0, 0.0, 620.0, 216.0)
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
    fn background_vocals_get_their_own_row_under_the_line() {
        let mut c = Measurer;
        let lyrics = notch_core::lrc::parse_lrc(
            "[00:01.00]hello (soft echo)\n[00:02.00]b\n[00:03.00]c\n[00:04.00]d",
        );
        let col = Rect::new(0.0, 0.0, 400.0, 216.0);
        let hits = draw_lyrics(&mut c, col, &lyrics, 0.0, 1.5);
        let main = hits.iter().find(|(i, _)| *i == 0).unwrap().1;
        let plain = hits.iter().find(|(i, _)| *i == 1).unwrap().1;
        assert!(main.h > plain.h, "{} vs {}", main.h, plain.h);
        assert_eq!(main.h, plain.h + LYRIC_ROW);
    }

    #[test]
    fn a_word_wider_than_the_column_is_split_and_keeps_its_fill() {
        let mut c = Measurer;
        let style = TextStyle::new(16.0);
        let words = vec!["abcdefghij".to_string()];
        let (out, fills) = split_long_words(&mut c, &words, &[0.5], &style, 21.0);
        let texts: Vec<&str> = out.iter().map(String::as_str).collect();
        assert_eq!(texts, vec!["abc", "def", "ghi", "j"]);
        assert!(fills[0] > 0.99);
        assert!((fills[1] - 2.0 / 3.0).abs() < 0.01, "{:?}", fills);
        assert!(fills[2] < 0.01);
        let groups = wrap_words(
            &mut c,
            &out.iter().map(String::as_str).collect::<Vec<_>>(),
            &style,
            21.0,
        );
        assert_eq!(groups, vec![vec![0], vec![1], vec![2], vec![3]]);
    }

    #[test]
    fn the_music_card_is_216_tall() {
        assert_eq!(
            crate::pages::card_height(crate::pages::PageKind::Media),
            216.0
        );
    }

    #[test]
    fn the_controls_sit_on_the_middle_column() {
        let l = layout(body(), false);
        let content = content_rect(body());
        let mid = content.x + ART + GAP_ART + (content.w - ART - GAP_ART) / 2.0;
        assert!((l.play.center().x - mid).abs() < 0.01);
        assert!(l.prev.center().x < l.play.center().x);
        assert!(l.next.center().x > l.play.center().x);
        assert_eq!(l.play.w, PLAY_D);
        assert_eq!(l.prev.w, SIDE_BTN);
        // The bar spans the middle column and is easier to hit than to see.
        assert!(l.bar.h > BAR_H);
        assert_eq!(l.bar.x, content.x + ART + GAP_ART);
    }

    #[test]
    fn a_press_reads_the_control_under_it() {
        let l = layout(body(), false);
        assert_eq!(
            hit(body(), l.play.center(), false, Controls::default()),
            Some(Hit::PlayPause)
        );
        assert_eq!(
            hit(body(), l.prev.center(), false, Controls::default()),
            Some(Hit::Prev)
        );
        assert_eq!(
            hit(body(), l.next.center(), false, Controls::default()),
            Some(Hit::Next)
        );
        let quarter = Point::new(l.bar.x + l.bar.w * 0.25, l.bar.center().y);
        assert!(
            matches!(hit(body(), quarter, false, Controls::default()), Some(Hit::Seek(f)) if (f - 0.25).abs() < 0.01)
        );
        assert_eq!(
            hit(body(), Point::new(0.0, 0.0), false, Controls::default()),
            None
        );
        let none = Controls {
            seek: false,
            ..Controls::default()
        };
        assert_eq!(
            hit(body(), quarter, false, none),
            None,
            "no length, no seek to compute"
        );
        // A control the player does not offer takes no press.
        let inert = Controls {
            prev: false,
            next: false,
            play_pause: false,
            ..Controls::default()
        };
        for at in [l.prev.center(), l.play.center(), l.next.center()] {
            assert_eq!(hit(body(), at, false, inert), None);
        }
    }

    #[test]
    fn a_lyrics_column_narrows_the_middle_and_shifts_the_controls() {
        let plain = layout(body(), false);
        let sung = layout(body(), true);
        assert!(sung.play.center().x < plain.play.center().x);
        assert!(lyrics_width(584.0).is_some());
        assert!(lyrics_width(300.0).is_none(), "too narrow for both columns");
    }

    #[test]
    fn times_are_minutes_and_seconds() {
        assert_eq!(fmt_time(0), "0:00");
        assert_eq!(fmt_time(83_000_000), "1:23");
        assert_eq!(fmt_time(3_725_000_000), "62:05");
        assert_eq!(fmt_time(-5), "0:00");
    }

    #[test]
    fn the_source_line_names_the_player_not_its_instance() {
        assert_eq!(app_label("firefox.instance_1_61"), "firefox");
        assert_eq!(app_label("spotify"), "spotify");
        assert_eq!(app_label(""), "");
    }

    #[test]
    fn the_play_glyph_contrasts_with_the_disc() {
        assert_eq!(ink_on(Color::rgb(20, 40, 60)), Color::WHITE);
        assert_eq!(ink_on(Color::rgb(230, 220, 180)), Color::BLACK);
    }

    #[test]
    fn progress_stays_inside_its_track() {
        assert_eq!(fraction(0, 0), 0.0);
        assert_eq!(fraction(5, 10), 0.5);
        assert_eq!(fraction(20, 10), 1.0);
    }
}
