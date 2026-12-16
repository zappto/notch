//! The System page's charts, as the reference draws them (`system.rs:1214-1410`):
//! a boxed grid, a line with a gradient area under it, bars, and a two-sided
//! chart for rates. Numbers copied from the reference, not guessed.

use notch_core::geom::{Color, Point, Rect};

use crate::canvas::{Canvas, Seg};

pub const BOX_R: f32 = 6.0;
/// The chart box's wash and its quarter lines (`system.rs:73-78`).
pub const BOX_C: Color = Color::rgba(255, 255, 255, 15);
pub const GRID_C: Color = Color::rgba(255, 255, 255, 18);
/// The hairline beside a section title (`system.rs:78`).
pub const RULE_C: Color = Color::rgba(255, 255, 255, 31);

/// How the area under a line fills.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fill {
    /// Strongest at the top of the chart, faint at its floor (Stats' gradient).
    Gradient,
    /// One faint wash, for a chip's sparkline.
    Faint,
}

/// The box and its three quarter lines (`chart_box`, `system.rs:1214-1220`).
pub fn chart_box(c: &mut impl Canvas, r: Rect) {
    c.fill_rrect(r, BOX_R, BOX_C);
    for i in 1..4 {
        let y = (r.y + r.h * i as f32 / 4.0).round();
        c.line(
            Point::new(r.x + 4.0, y),
            Point::new(r.right() - 4.0, y),
            GRID_C,
            1.0,
        );
    }
}

/// A series rising from the box's floor, newest at the right edge; a gap
/// (NaN) splits the line instead of drawing a false zero (`system.rs:1233-1268`).
pub fn plot(c: &mut impl Canvas, values: &[f32], top: f32, color: Color, r: Rect, fill: Fill) {
    plot_from(c, values, top, color, r, fill, false);
}

/// Like [`plot`]; `down` hangs the series from the top of `r` instead.
pub fn plot_from(
    c: &mut impl Canvas,
    values: &[f32],
    top: f32,
    color: Color,
    r: Rect,
    fill: Fill,
    down: bool,
) {
    if values.is_empty() || top <= 0.0 || r.w < 2.0 || r.h < 2.0 {
        return;
    }
    let step = r.w / (super::history::HISTORY_LEN - 1) as f32;
    let x0 = r.right() - (values.len() - 1) as f32 * step;
    let base = if down { r.y } else { r.bottom() };
    let y = |v: f32| {
        let k = (v / top).clamp(0.0, 1.0) * (r.h - 1.0);
        if down {
            base + k
        } else {
            base - k
        }
    };

    let mut i = 0;
    while i < values.len() {
        if !values[i].is_finite() {
            i += 1;
            continue;
        }
        let start = i;
        while i < values.len() && values[i].is_finite() {
            i += 1;
        }
        let run = &values[start..i];
        let xs = |k: usize| x0 + (start + k) as f32 * step;
        if run.len() == 1 {
            c.fill_circle(Point::new(xs(0), y(run[0])), 1.5, color);
            continue;
        }

        let line: Vec<Seg> = run
            .iter()
            .enumerate()
            .map(|(k, v)| {
                let p = Point::new(xs(k), y(*v));
                if k == 0 {
                    Seg::MoveTo(p)
                } else {
                    Seg::LineTo(p)
                }
            })
            .collect();
        let mut area = line.clone();
        area.push(Seg::LineTo(Point::new(xs(run.len() - 1), base)));
        area.push(Seg::LineTo(Point::new(xs(0), base)));
        area.push(Seg::Close);

        // Kept to its box: a stroke's cap may otherwise reach past the last point.
        c.clip(Rect::new(r.x - 1.0, r.y - 1.0, r.w + 2.0, r.h + 2.0));
        match fill {
            Fill::Faint => c.path(&area, Some(color.with_alpha(56)), None),
            // Stats' fill: strongest at the far edge of the chart, 0.7 → 0.3.
            Fill::Gradient => c.fill_path_stops(
                &area,
                if down { r.bottom() } else { r.y },
                base,
                &[(0.0, color.with_alpha(178)), (1.0, color.with_alpha(76))],
            ),
        }
        c.path(&line, None, Some((color, 1.5)));
        c.unclip();
    }
}

/// The two sides of a rate chart: `up` above the middle line, `down` below,
/// on one scale (`system.rs:1270-1285`).
pub struct Mirror<'a> {
    pub up: &'a [f32],
    pub up_c: Color,
    pub down: &'a [f32],
    pub down_c: Color,
    pub label: &'a str,
    pub faint: Color,
}

/// Two rate series around the middle of `r`, with the scale in the corner.
pub fn mirrored(c: &mut impl Canvas, r: Rect, m: &Mirror<'_>) {
    let inner = r.inset_xy(1.0, 2.0);
    let peak = nice_ceiling(peak(m.up).max(peak(m.down)));
    let mid = (inner.y + inner.h / 2.0).round();
    c.line(
        Point::new(r.x + 4.0, mid),
        Point::new(r.right() - 4.0, mid),
        Color::rgba(255, 255, 255, 36),
        1.0,
    );
    plot_from(
        c,
        m.up,
        peak,
        m.up_c,
        Rect::new(inner.x, inner.y, inner.w, mid - inner.y),
        Fill::Gradient,
        false,
    );
    plot_from(
        c,
        m.down,
        peak,
        m.down_c,
        Rect::new(inner.x, mid, inner.w, inner.bottom() - mid),
        Fill::Gradient,
        true,
    );
    c.text(
        m.label,
        Rect::new(r.x + 6.0, r.y + 3.0, r.w - 12.0, 12.0),
        &crate::canvas::TextStyle::new(9.5).color(m.faint),
    );
}

/// One bar per value, rising from the bottom of the box, each in its own grey
/// track (`bar_chart`, `system.rs:1303-1330`).
pub fn bar_chart(c: &mut impl Canvas, r: Rect, bars: &[(f32, Color)]) {
    c.fill_rrect(r, BOX_R, BOX_C);
    if bars.is_empty() {
        return;
    }
    let n = bars.len();
    let inner = r.inset_xy(6.0, 5.0);
    let gap = if n > 24 { 1.0 } else { 2.0 };
    let bw = ((inner.w - gap * (n - 1) as f32) / n as f32).max(1.0);

    for (i, _) in bars.iter().enumerate() {
        let x = inner.x + i as f32 * (bw + gap);
        c.fill_rect(
            Rect::new(x, inner.y, bw, inner.h),
            Color::rgba(255, 255, 255, 26),
        );
    }
    for (i, &(v, color)) in bars.iter().enumerate() {
        let h = (v.clamp(0.0, 1.0) * inner.h).max(1.5);
        let x = inner.x + i as f32 * (bw + gap);
        c.fill_rect(Rect::new(x, inner.bottom() - h, bw, h), color);
    }
}

/// A few wide bars with their names under them (the GPU's engines,
/// `system.rs:1333-1349`).
pub fn labelled_bars(c: &mut impl Canvas, r: Rect, bars: &[(f32, Color, &str)]) {
    c.fill_rrect(r, BOX_R, BOX_C);
    let cells = r.inset_xy(8.0, 4.0).columns(bars.len().max(1), 8.0);
    let style = crate::canvas::TextStyle::new(9.5)
        .color(notch_core::geom::palette::TEXT_DIM)
        .align(crate::canvas::Align::Center);
    for (&(v, color, name), cell) in bars.iter().zip(cells) {
        let (track, label) = cell.split_bottom(13.0);
        let bar = Rect::new(track.center().x - 7.0, track.y + 2.0, 14.0, track.h - 2.0);
        c.fill_rrect(bar, 3.0, notch_core::geom::palette::TRACK);
        let h = (v.clamp(0.0, 1.0) * bar.h).max(2.0);
        c.fill_rrect(Rect::new(bar.x, bar.bottom() - h, bar.w, h), 3.0, color);
        c.text(name, label, &style);
    }
}

/// Stats' "used" bar: the parts end to end, the total over it, a note under
/// it (`system.rs:1355-1385`).
#[allow(clippy::too_many_arguments)]
pub fn stacked_meter(
    c: &mut impl Canvas,
    r: Rect,
    parts: &[(f32, Color)],
    left: &str,
    right: &str,
    note: &str,
) {
    use crate::canvas::TextStyle;
    c.fill_rrect(r, BOX_R, BOX_C);
    let inner = r.inset_xy(10.0, 6.0);
    let (text, rest) = inner.split_top(16.0);
    let right_style = TextStyle::footnote()
        .color(notch_core::geom::palette::TEXT_DIM)
        .align(crate::canvas::Align::Right);
    let right_w = c.measure(right, &right_style, text.w).0;
    c.text(
        right,
        Rect::new(text.right() - right_w - 2.0, text.y, right_w + 2.0, text.h),
        &right_style,
    );
    c.text(
        left,
        Rect::new(text.x, text.y, (text.w - right_w - 8.0).max(0.0), text.h),
        &TextStyle::footnote()
            .weight(crate::canvas::Weight::Semibold)
            .color(notch_core::geom::palette::TEXT),
    );
    let bar = Rect::new(rest.x, rest.y + 3.0, rest.w, 7.0);
    c.fill_rrect(bar, 3.5, notch_core::geom::palette::TRACK);
    let mut x = bar.x;
    for &(f, color) in parts {
        let w = bar.w * f.clamp(0.0, 1.0);
        if w >= 1.0 {
            c.fill_rect(Rect::new(x, bar.y, w.min(bar.right() - x), bar.h), color);
            x += w;
        }
    }
    if !note.is_empty() {
        c.text(
            note,
            Rect::new(
                rest.x,
                bar.bottom() + 2.0,
                rest.w,
                (rest.bottom() - bar.bottom() - 2.0).max(0.0),
            ),
            &TextStyle::caption().color(notch_core::geom::palette::TEXT_FAINT),
        );
    }
}

/// The largest real sample (0 when there is none).
pub fn peak(values: &[f32]) -> f32 {
    values
        .iter()
        .copied()
        .filter(|v| v.is_finite())
        .fold(0.0, f32::max)
}

/// A round top for a rate chart at or above `v`, in the units the page shows:
/// 1, 2 or 5 × 10ⁿ KB/s, MB/s, GB/s; never below 1 KB/s (`system.rs:1398-1410`).
pub fn nice_ceiling(v: f32) -> f32 {
    let v = if v.is_finite() { v.max(1024.0) } else { 1024.0 };
    let mut unit = 1024.0f32;
    while v / unit > 1000.0 && unit < 1024.0 * 1024.0 * 1024.0 {
        unit *= 1024.0;
    }
    let x = v / unit;
    let step = [1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0, 1000.0]
        .into_iter()
        .find(|s| x <= *s)
        .unwrap_or(1000.0);
    step * unit
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rate_ceiling_is_round_and_never_zero() {
        assert_eq!(nice_ceiling(0.0), 1024.0);
        assert_eq!(nice_ceiling(900.0), 1024.0);
        assert_eq!(nice_ceiling(1_500.0), 2048.0);
        assert_eq!(nice_ceiling(3_000.0), 5120.0);
        assert!((nice_ceiling(1_500_000.0) - 2.0 * 1024.0 * 1024.0).abs() < 1.0);
    }

    #[test]
    fn the_peak_ignores_gaps() {
        assert_eq!(peak(&[f32::NAN, 0.5, 0.25, f32::NAN]), 0.5);
        assert_eq!(peak(&[f32::NAN]), 0.0);
    }
}
