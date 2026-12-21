//! The Focus page: a Pomodoro timer (`poni/src/pages/focus.rs`).
//!
//! Left: a progress ring in the phase's colour with the countdown inside and
//! the wall-clock end while running (or "Paused", or the phase's name at
//! rest). Right: the phase picker while idle, the phase and its length while
//! a session runs, Start/Pause/Resume as the page's one tinted action beside
//! Reset and Skip, then today's completed sessions and the long-break cycle
//! as dots.

use notch_core::datetime::{fmt_countdown, Local};
use notch_core::geom::{palette, Color, Point, Rect};
use notch_core::pomodoro::{Phase, Pomodoro};

use crate::canvas::{Align, Canvas, TextStyle, Weight};
use crate::pages::content_rect;
use crate::pages::settings::picker;

/// The page's own height (`focus.rs:20`).
pub const H: f32 = 144.0;
const RING_R: f32 = 54.0;
const RING_W: f32 = 7.0;
/// Gap between the ring and the controls column.
const COLUMN_GAP: f32 = 30.0;
const CHIP_H: f32 = 28.0;
const BUTTON_H: f32 = 30.0;
const STATS_H: f32 = 16.0;
const ROW_GAP: f32 = 12.0;
const BTN_GAP: f32 = 8.0;
/// One width for Start/Pause/Resume, so the primary never jumps.
const TOGGLE_W: f32 = 112.0;
const RESET_W: f32 = 78.0;
const SKIP_W: f32 = 66.0;
/// The phase picker never stretches across a wide card.
const SEG_MAX_W: f32 = 330.0;
const DOT: f32 = 3.2;

/// Duration of the ring's rewind / colour change after a reset, skip or
/// phase switch (reference `RING_TWEEN_S`).
pub const RING_TWEEN_S: f64 = 0.45;
/// When the page hasn't been drawn for this long, show the current state
/// without tweening.
const STALE_S: f64 = 1.0;

/// What the ring showed last frame, so a backwards jump (reset, skip, a
/// finished phase) or a colour change can be tweened instead of snapping.
#[derive(Clone, Copy, Debug)]
pub struct RingTween {
    last_draw: f64,
    last_target: f32,
    last_color: Color,
    shown: f32,
    shown_color: Color,
    from: f32,
    from_color: Color,
    start: f64,
}

impl RingTween {
    pub fn new() -> Self {
        Self::default()
    }

    /// Progress and colour to draw this frame, plus whether a tween is
    /// running (the app asks for another frame while it is).
    pub fn state(&mut self, now: f64, target: f32, color: Color) -> (f32, Color, bool) {
        if now - self.last_draw > STALE_S {
            self.start = f64::NEG_INFINITY;
        } else if target + 0.01 < self.last_target || color != self.last_color {
            self.from = self.shown;
            self.from_color = self.shown_color;
            self.start = now;
        }
        let t = ((now - self.start) / RING_TWEEN_S).clamp(0.0, 1.0) as f32;
        let (progress, shown_color, moving) = if t < 1.0 {
            let e = ease_out_cubic(t);
            (
                self.from + (target - self.from) * e,
                Color::lerp(self.from_color, color, e),
                true,
            )
        } else {
            (target, color, false)
        };
        self.last_draw = now;
        self.last_target = target;
        self.last_color = color;
        self.shown = progress;
        self.shown_color = shown_color;
        (progress, shown_color, moving)
    }
}

impl Default for RingTween {
    fn default() -> Self {
        Self {
            last_draw: f64::NEG_INFINITY,
            last_target: 0.0,
            last_color: palette::ORANGE,
            shown: 0.0,
            shown_color: palette::ORANGE,
            from: 0.0,
            from_color: palette::ORANGE,
            start: f64::NEG_INFINITY,
        }
    }
}

fn ease_out_cubic(t: f32) -> f32 {
    let u = 1.0 - t.clamp(0.0, 1.0);
    1.0 - u * u * u
}

/// A press on the page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hit {
    /// Start when idle or paused, pause while running.
    Toggle,
    Reset,
    Skip,
    Phase(Phase),
}

pub fn phase_color(phase: Phase) -> Color {
    match phase {
        Phase::Focus => palette::ORANGE,
        Phase::ShortBreak | Phase::LongBreak => palette::GREEN,
    }
}

struct Layout {
    ring: Point,
    chips: Rect,
    toggle: Rect,
    reset: Rect,
    skip: Rect,
    stats: Rect,
}

fn layout(body: Rect) -> Layout {
    let area = content_rect(body);
    let ring = Point::new(area.x + RING_R + RING_W / 2.0, area.y + area.h / 2.0);
    let x0 = ring.x + RING_R + RING_W / 2.0 + COLUMN_GAP;
    let col_w = (area.right() - x0).max(0.0);
    let total = CHIP_H + ROW_GAP + BUTTON_H + ROW_GAP + STATS_H;
    let top = ring.y - total / 2.0;
    let chips = Rect::new(x0, top, col_w.min(SEG_MAX_W), CHIP_H);
    let by = top + CHIP_H + ROW_GAP;
    let toggle = Rect::new(x0, by, TOGGLE_W, BUTTON_H);
    let reset = Rect::new(toggle.right() + BTN_GAP, by, RESET_W, BUTTON_H);
    let skip = Rect::new(reset.right() + BTN_GAP, by, SKIP_W, BUTTON_H);
    let stats = Rect::new(x0, by + BUTTON_H + ROW_GAP, col_w, STATS_H);
    Layout {
        ring,
        chips,
        toggle,
        reset,
        skip,
        stats,
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw(
    c: &mut impl Canvas,
    body: Rect,
    pomodoro: &Pomodoro,
    ring: (f32, Color),
    now: f64,
    use_24h: bool,
    clock: Option<&Local>,
    today: u32,
) {
    let l = layout(body);
    let phase = pomodoro.phase;
    let color = phase_color(phase);
    let running = pomodoro.is_running();
    let active = pomodoro.is_active();
    let paused = active && !running;

    let arc = if paused {
        ring.1.with_alpha(140)
    } else {
        ring.1
    };
    c.ring(l.ring, RING_R, RING_W, ring.0, palette::TRACK, arc);

    let remaining = pomodoro.remaining(now);
    let countdown = fmt_countdown(remaining);
    let size = if countdown.len() > 5 { 26.0 } else { 32.0 };
    c.text_centered(
        &countdown,
        Rect::new(l.ring.x - 62.0, l.ring.y - 22.0, 124.0, 36.0),
        &TextStyle::new(size)
            .weight(Weight::Semibold)
            .tabular(true)
            .align(Align::Center)
            .color(if paused {
                palette::TEXT_DIM
            } else {
                palette::TEXT
            }),
    );
    let (label, label_color) = if paused {
        ("Paused".to_string(), color)
    } else if running {
        (
            format!("until {}", end_clock(clock, remaining, use_24h)),
            palette::TEXT_DIM,
        )
    } else {
        (phase.label().to_string(), palette::TEXT_DIM)
    };
    c.text_centered(
        &label,
        Rect::new(l.ring.x - 62.0, l.ring.y + 10.0, 124.0, 16.0),
        &TextStyle::footnote()
            .align(Align::Center)
            .color(label_color),
    );

    if active {
        // Switching is only possible while idle, so a running session says
        // what it is instead of a row of dead chips.
        let minutes = (pomodoro.phase_duration(phase) / 60.0).round() as u32;
        c.text(
            &format!("{} · {minutes} min", phase.label()),
            Rect::new(l.chips.x, l.chips.y, l.chips.w, l.chips.h),
            &TextStyle::body()
                .weight(Weight::Semibold)
                .color(palette::TEXT_DIM),
        );
    } else {
        let labels = [
            format!("Focus {}", pomodoro.cfg.focus_min),
            format!("Short {}", pomodoro.cfg.short_break_min),
            format!("Long {}", pomodoro.cfg.long_break_min),
        ];
        let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
        let selected = match phase {
            Phase::Focus => 0,
            Phase::ShortBreak => 1,
            Phase::LongBreak => 2,
        };
        picker(c, l.chips, &labels, selected);
    }

    let (toggle_label, toggle_ink, toggle_fill) = if running {
        ("Pause", color, color.with_alpha(48))
    } else if paused {
        ("Resume", color, color.with_alpha(48))
    } else {
        ("Start", color, color.with_alpha(48))
    };
    button(c, l.toggle, toggle_label, toggle_fill, toggle_ink);
    if active {
        button(c, l.reset, "Reset", palette::SURFACE, palette::TEXT);
    } else {
        button(
            c,
            l.reset,
            "Reset",
            palette::SURFACE.with_alpha(120),
            palette::TEXT_FAINT,
        );
    }
    button(c, l.skip, "Skip", palette::SURFACE, palette::TEXT);

    let sessions = sessions_text(today);
    let style = TextStyle::footnote().color(palette::TEXT_DIM);
    let (w, _) = c.measure(&sessions, &style, f32::INFINITY);
    c.text(
        &sessions,
        Rect::new(l.stats.x, l.stats.y, w + 2.0, l.stats.h),
        &style,
    );
    let every = pomodoro.cfg.long_every;
    if every > 0 {
        let done = pomodoro.cycle_done.min(every);
        for i in 0..every {
            let center = Point::new(
                l.stats.x + w + 12.0 + i as f32 * (2.0 * DOT + 5.0) + DOT,
                l.stats.center().y,
            );
            if i < done {
                c.fill_circle(center, DOT, phase_color(Phase::Focus));
            } else {
                c.stroke_circle(center, DOT - 0.6, palette::TRACK, 1.2);
            }
        }
    }
}

/// The phase picker while idle, and the three buttons.
pub fn hit(body: Rect, at: Point, active: bool) -> Option<Hit> {
    let l = layout(body);
    if l.toggle.contains(at) {
        return Some(Hit::Toggle);
    }
    if active && l.reset.contains(at) {
        return Some(Hit::Reset);
    }
    if l.skip.contains(at) {
        return Some(Hit::Skip);
    }
    if !active && l.chips.contains(at) {
        let i = ((at.x - l.chips.x) / (l.chips.w / 3.0)).floor() as usize;
        return match i.min(2) {
            0 => Some(Hit::Phase(Phase::Focus)),
            1 => Some(Hit::Phase(Phase::ShortBreak)),
            _ => Some(Hit::Phase(Phase::LongBreak)),
        };
    }
    None
}

fn button(c: &mut impl Canvas, r: Rect, label: &str, fill: Color, ink: Color) {
    c.fill_rrect(r, r.h / 2.0, fill);
    c.text_centered(
        label,
        r,
        &TextStyle::new(13.0)
            .weight(Weight::Semibold)
            .align(Align::Center)
            .color(ink),
    );
}

/// "25:00" minutes, seconds to the ceil.
fn end_clock(clock: Option<&Local>, remaining: f64, use_24h: bool) -> String {
    let Some(clock) = clock else {
        return String::new();
    };
    let total = f64::from(clock.hour) * 60.0 + f64::from(clock.minute) + remaining.max(0.0) / 60.0;
    let minutes = (total.floor() as i64).rem_euclid(24 * 60);
    Local {
        hour: (minutes / 60) as u8,
        minute: (minutes % 60) as u8,
        ..*clock
    }
    .clock(use_24h)
}

pub fn sessions_text(n: u32) -> String {
    if n == 1 {
        "1 session".to_string()
    } else {
        format!("{n} sessions")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body() -> Rect {
        Rect::new(20.0, 0.0, 620.0, H + 50.0)
    }

    #[test]
    fn the_page_is_144_tall() {
        assert_eq!(
            crate::pages::content_height(crate::pages::PageKind::Focus),
            H
        );
    }

    #[test]
    fn the_ring_rewinds_and_recolours_over_the_tween() {
        let mut tween = RingTween::new();
        let (p, c, moving) = tween.state(0.0, 0.6, phase_color(Phase::Focus));
        assert!(!moving);
        assert!((p - 0.6).abs() < 1e-6);
        assert_eq!(c, phase_color(Phase::Focus));

        let (_, _, moving) = tween.state(0.1, 0.0, phase_color(Phase::Focus));
        assert!(moving);
        let mid = 0.1 + RING_TWEEN_S * 0.5;
        let (p, _, moving) = tween.state(mid, 0.0, phase_color(Phase::Focus));
        assert!(moving);
        assert!(p > 0.0 && p < 0.6);

        let (p, _, moving) = tween.state(mid + RING_TWEEN_S, 0.0, phase_color(Phase::Focus));
        assert!(!moving);
        assert!(p < 1e-5);

        let start = mid + RING_TWEEN_S + 0.1;
        let (_, _, moving) = tween.state(start, 0.2, color_key());
        assert!(moving);
        let (_, c, moving) = tween.state(start + RING_TWEEN_S * 0.5, 0.2, color_key());
        assert!(moving);
        assert_ne!(c, phase_color(Phase::Focus));
        assert_ne!(c, color_key());
        let (p, c, moving) = tween.state(start + RING_TWEEN_S, 0.2, color_key());
        assert!(!moving);
        assert!((p - 0.2).abs() < 1e-5);
        assert_eq!(c, color_key());
    }

    fn color_key() -> Color {
        phase_color(Phase::ShortBreak)
    }

    #[test]
    fn the_ring_sits_on_the_left_and_the_column_after_it() {
        let l = layout(body());
        let area = content_rect(body());
        assert_eq!(l.ring.x, area.x + RING_R + RING_W / 2.0);
        assert!(l.chips.x > l.ring.x + RING_R);
        assert!(l.stats.y > l.toggle.y);
    }

    #[test]
    fn a_press_hits_the_button_it_is_on() {
        let b = body();
        let l = layout(b);
        assert_eq!(hit(b, l.toggle.center(), false), Some(Hit::Toggle));
        assert_eq!(hit(b, l.skip.center(), false), Some(Hit::Skip));
        // Reset only works while a session is going.
        assert_eq!(hit(b, l.reset.center(), false), None);
        assert_eq!(hit(b, l.reset.center(), true), Some(Hit::Reset));
    }

    #[test]
    fn the_idle_picker_picks_the_phase_under_the_pointer() {
        let b = body();
        let l = layout(b);
        let third = l.chips.w / 3.0;
        assert_eq!(
            hit(b, Point::new(l.chips.x + 4.0, l.chips.center().y), false),
            Some(Hit::Phase(Phase::Focus))
        );
        assert_eq!(
            hit(
                b,
                Point::new(l.chips.x + third + 4.0, l.chips.center().y),
                false
            ),
            Some(Hit::Phase(Phase::ShortBreak))
        );
        assert_eq!(
            hit(
                b,
                Point::new(l.chips.x + 2.0 * third + 4.0, l.chips.center().y),
                false
            ),
            Some(Hit::Phase(Phase::LongBreak))
        );
        // A running session shows a status line there instead.
        assert_eq!(hit(b, l.chips.center(), true), None);
    }

    #[test]
    fn the_end_clock_rolls_over_midnight() {
        let clock = Local {
            year: 2026,
            month: 12,
            day: 14,
            hour: 23,
            minute: 50,
        };
        assert_eq!(end_clock(Some(&clock), 20.0 * 60.0, true), "00:10");
        assert_eq!(end_clock(Some(&clock), 5.0 * 60.0, true), "23:55");
        assert_eq!(end_clock(None, 60.0, true), "");
    }
}
