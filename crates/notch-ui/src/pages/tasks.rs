//! The Tasks page: a quick to-do list (`poni/src/pages/tasks.rs`).
//!
//! The list's first row is the input (a plus in the checkbox column); the
//! four rows under it are the tasks, open first and today's done sinking to
//! the bottom, with a hover-only delete. The footer shows today's progress
//! and either "Clear done" or a short-lived "Undo". Scrolling is by wheel.
//!
//! The reference glides rows and fades them in; this build draws the settled
//! state (`shortcut: no row glide/pop/fade, add it with the animation layer
//! if it ever matters`).

use notch_core::geom::{palette, Color, Point, Rect};
use std::collections::HashMap;

use notch_core::todo::{TaskList, MAX_TASKS};

use crate::canvas::{Align, Canvas, TextStyle, Weight};
use crate::pages::content_rect;
use crate::text_field::TextField;

pub const H: f32 = 200.0;
/// The input row and the rows under it.
pub const INPUT_H: f32 = 34.0;
pub const ROW_H: f32 = 31.0;
/// Exactly four rows are visible.
pub const LIST_TOP: f32 = 44.0;
pub const LIST_H: f32 = 4.0 * ROW_H;
pub const FOOTER_H: f32 = 28.0;
/// Checkbox column centre and the text column, from the page's left edge.
const MARK_X: f32 = 18.0;
const TEXT_X: f32 = 36.0;
const MARK_R: f32 = 8.0;
/// The field's caret and the delete mark.
const DELETE_W: f32 = 24.0;
const CLEAR_W: f32 = 86.0;
const UNDO_W: f32 = 66.0;
const PASTE_W: f32 = 54.0;
const PASTE_H: f32 = 22.0;
pub const GLIDE_RATE: f32 = 16.0;
pub const APPEAR_S: f64 = 0.32;
pub const POP_S: f64 = 0.32;

/// What the page draws.
pub struct View<'a> {
    pub field: &'a TextField,
    pub focus: bool,
    pub tasks: &'a TaskList,
    pub scroll: f32,
    /// The task under the pointer.
    pub hover: Option<u64>,
    pub hover_delete: bool,
    pub hover_input: bool,
    /// A removal is still undoable.
    pub undo: bool,
    /// The local day's first Unix second.
    pub day_start: i64,
    pub progress: f32,
    pub rows_y: Option<&'a HashMap<u64, f32>>,
    pub appeared: Option<&'a HashMap<u64, f64>>,
    pub toggled: Option<(u64, f64)>,
    pub now: f64,
}

pub fn spring_curve(elapsed: f32, response: f32, damping: f32) -> f32 {
    let t = elapsed.max(0.0);
    let omega = 2.0 * std::f32::consts::PI / response.max(0.01);
    if damping < 0.999 {
        let z = damping.max(0.01);
        let wd = omega * (1.0 - z * z).max(0.0).sqrt();
        let e = (-z * omega * t).exp();
        1.0 - e * ((wd * t).cos() + (z * omega / wd) * (wd * t).sin())
    } else {
        let z = damping.max(1.0);
        let e = (-z * omega * t).exp();
        1.0 - e * (1.0 + z * omega * t)
    }
}

pub fn caret_visible(now: f64) -> bool {
    (now % 1.0) < 0.5
}

/// A press on the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Input,
    Paste,
    Toggle(u64),
    Delete(u64),
    ClearDone,
    Undo,
}

pub struct Layout {
    pub input: Rect,
    pub paste: Rect,
    pub view: Rect,
    pub footer: Rect,
    pub clear: Option<Rect>,
    pub undo: Option<Rect>,
    /// Task id and its row, scrolled; rows outside the viewport are kept so
    /// a press on a half row still finds it.
    pub rows: Vec<(u64, Rect)>,
    pub visible_rows: usize,
}

pub fn layout(body: Rect, view: &View<'_>) -> Layout {
    let area = content_rect(body);
    let input = Rect::new(area.x, area.y, area.w, INPUT_H);
    let paste = Rect::new(
        input.right() - 6.0 - PASTE_W,
        input.center().y - PASTE_H / 2.0,
        PASTE_W,
        PASTE_H,
    );
    let list = Rect::new(area.x, area.y + LIST_TOP, area.w, LIST_H);
    let footer = Rect::new(area.x, area.y + H - FOOTER_H, area.w, FOOTER_H);
    let items = view.tasks.display_order(view.day_start);
    let rows: Vec<(u64, Rect)> = items
        .iter()
        .enumerate()
        .map(|(i, task)| {
            let target = i as f32 * ROW_H;
            let y = view
                .rows_y
                .and_then(|rows| rows.get(&task.id))
                .copied()
                .unwrap_or(target);
            (
                task.id,
                Rect::new(area.x, list.y + y - view.scroll, area.w, ROW_H),
            )
        })
        .collect();
    let (done, _) = view.tasks.today_progress(view.day_start);
    let clear = (done > 0 && !view.undo).then(|| {
        Rect::new(
            footer.right() - CLEAR_W,
            footer.center().y - 10.0,
            CLEAR_W,
            20.0,
        )
    });
    let undo = view.undo.then(|| {
        Rect::new(
            footer.right() - UNDO_W,
            footer.center().y - 10.0,
            UNDO_W,
            20.0,
        )
    });
    let visible_rows = rows
        .iter()
        .filter(|(_, r)| r.bottom() > list.y && r.y < list.bottom())
        .count();
    Layout {
        input,
        paste,
        view: list,
        footer,
        clear,
        undo,
        rows,
        visible_rows,
    }
}

pub fn delete_rect(row: Rect) -> Rect {
    Rect::new(row.right() - DELETE_W, row.y, DELETE_W, row.h)
}

/// The highest scroll the list accepts.
pub fn max_scroll(body: Rect, view: &View<'_>) -> f32 {
    let count = view.tasks.display_order(view.day_start).len() as f32;
    let list = layout(body, view).view;
    (count * ROW_H - list.h).max(0.0)
}

pub fn hit(body: Rect, view: &View<'_>, at: Point) -> Option<Hit> {
    let layout = layout(body, view);
    if layout.paste.contains(at) {
        return Some(Hit::Paste);
    }
    if layout.input.contains(at) {
        return Some(Hit::Input);
    }
    if let Some(r) = layout.undo {
        if r.contains(at) {
            return Some(Hit::Undo);
        }
    }
    if let Some(r) = layout.clear {
        if r.contains(at) {
            return Some(Hit::ClearDone);
        }
    }
    if !layout.view.contains(at) {
        return None;
    }
    for (id, row) in &layout.rows {
        if row.contains(at) {
            let delete = delete_rect(*row);
            let fully_visible = row.y >= layout.view.y && row.bottom() <= layout.view.bottom();
            if view.hover == Some(*id) && fully_visible && delete.contains(at) {
                return Some(Hit::Delete(*id));
            }
            return Some(Hit::Toggle(*id));
        }
    }
    None
}

pub fn draw(c: &mut impl Canvas, body: Rect, view: &View<'_>) {
    let l = layout(body, view);
    let full = view.tasks.tasks.len() >= MAX_TASKS;

    c.fill_rrect(
        l.input,
        10.0,
        if view.focus {
            palette::SURFACE_HOVER
        } else if view.hover_input {
            Color::rgba(255, 255, 255, 30)
        } else {
            palette::SURFACE
        },
    );
    let plus = Point::new(l.input.x + MARK_X, l.input.center().y);
    c.line(
        Point::new(plus.x - 5.0, plus.y),
        Point::new(plus.x + 5.0, plus.y),
        palette::TEXT_DIM,
        1.6,
    );
    c.line(
        Point::new(plus.x, plus.y - 5.0),
        Point::new(plus.x, plus.y + 5.0),
        palette::TEXT_DIM,
        1.6,
    );
    let text_rect = Rect::new(
        l.input.x + TEXT_X,
        l.input.y,
        (l.paste.x - 8.0 - l.input.x - TEXT_X).max(0.0),
        l.input.h,
    );
    let blank = view.field.is_empty() && !view.field.is_composing();
    let style = TextStyle::body().color(if blank {
        if view.hover_input || view.focus {
            palette::TEXT_DIM
        } else {
            palette::TEXT_FAINT
        }
    } else {
        palette::TEXT
    });
    if blank {
        let placeholder = if full {
            "Task list is full"
        } else {
            "Add a task, Enter to save"
        };
        let shift = if view.focus { 8.0 } else { 0.0 };
        if view.focus && caret_visible(view.now) {
            c.fill_rrect(
                Rect::new(text_rect.x, text_rect.y + 9.0, 1.2, text_rect.h - 18.0),
                0.6,
                palette::TEXT,
            );
        }
        c.text(
            placeholder,
            Rect::new(
                text_rect.x + shift,
                text_rect.y,
                (text_rect.w - shift).max(0.0),
                text_rect.h,
            ),
            &style,
        );
    } else if view.focus {
        let (text, cursor) = view.field.composed();
        let (visible, caret, preedit) = input_window(
            c,
            &text,
            cursor,
            view.field.preedit_range(),
            &style,
            text_rect.w,
        );
        c.text(&visible, text_rect, &style);
        if let Some((from, to)) = preedit {
            c.fill_rrect(
                Rect::new(
                    text_rect.x + from,
                    text_rect.y + text_rect.h - 8.0,
                    (to - from).max(1.0),
                    1.5,
                ),
                0.75,
                palette::TEXT_DIM,
            );
        }
        if caret_visible(view.now) {
            let x = (text_rect.x + caret).min(text_rect.right() - 1.0);
            c.fill_rrect(
                Rect::new(x, text_rect.y + 9.0, 1.0, text_rect.h - 18.0),
                0.5,
                palette::TEXT,
            );
        }
    } else {
        c.text(view.field.text(), text_rect, &style);
    }
    c.fill_rrect(l.paste, PASTE_H / 2.0, Color::rgba(255, 255, 255, 30));
    c.text_centered(
        "Paste",
        l.paste,
        &TextStyle::new(11.0)
            .weight(Weight::Medium)
            .align(Align::Center)
            .color(palette::TEXT_DIM),
    );

    // The list.
    let items = view.tasks.display_order(view.day_start);
    if items.is_empty() {
        draw_empty(c, l.view);
    } else {
        c.clip(l.view);
        for (task, (_, row)) in items.iter().zip(&l.rows) {
            if row.bottom() <= l.view.y || row.y >= l.view.bottom() {
                continue;
            }
            let appear_elapsed = view
                .appeared
                .and_then(|map| map.get(&task.id))
                .map(|t0| view.now - *t0);
            let appear = appear_elapsed.map_or(1.0, |e| (e / APPEAR_S).clamp(0.0, 1.0) as f32);
            let appear_k = match appear_elapsed {
                Some(e) if appear < 1.0 => spring_curve(e as f32, 0.24, 0.82).min(1.0),
                _ => 1.0,
            };
            let mut shown = *row;
            if appear < 1.0 {
                shown.y += 6.0 * (1.0 - appear_k);
            }
            let pop = view.toggled.and_then(|(id, t0)| {
                (id == task.id).then(|| {
                    let elapsed = (view.now - t0) as f32;
                    if view.now - t0 >= POP_S {
                        1.0
                    } else {
                        spring_curve(elapsed, 0.24, 0.62)
                    }
                })
            });
            if appear < 1.0 {
                c.with_alpha(appear_k, |c| {
                    draw_row(
                        c,
                        shown,
                        l.view,
                        task.done,
                        &task.text,
                        view.hover == Some(task.id),
                        view.hover_delete,
                        pop,
                    );
                });
            } else {
                draw_row(
                    c,
                    shown,
                    l.view,
                    task.done,
                    &task.text,
                    view.hover == Some(task.id),
                    view.hover_delete,
                    pop,
                );
            }
        }
        c.unclip();
    }

    // The footer: today's ring and progress, then Clear done or Undo.
    let (done, total) = view.tasks.today_progress(view.day_start);
    c.ring(
        Point::new(l.footer.x + MARK_X, l.footer.center().y),
        6.0,
        2.2,
        view.progress.clamp(0.0, 1.0),
        palette::TRACK,
        palette::GREEN,
    );
    let text_right = l.undo.or(l.clear).map_or(l.footer.right(), |r| r.x - 12.0);
    let text = if full && done > 0 {
        "List is full — clear done tasks to add more".to_string()
    } else if full {
        format!("List is full ({MAX_TASKS} tasks)")
    } else if total > 0 && done == total {
        "All done for today".to_string()
    } else {
        format!("{done}/{total} done today")
    };
    let color = if full {
        palette::ORANGE
    } else if total > 0 && done == total {
        palette::GREEN
    } else {
        palette::TEXT_DIM
    };
    c.text(
        &text,
        Rect::new(
            l.footer.x + TEXT_X,
            l.footer.y,
            (text_right - l.footer.x - TEXT_X).max(0.0),
            l.footer.h,
        ),
        &TextStyle::footnote().color(color),
    );
    if let Some(r) = l.undo {
        button(c, r, "Undo", Color::rgba(255, 255, 255, 34), palette::TEXT);
    } else if let Some(r) = l.clear {
        button(c, r, "Clear done", palette::SURFACE, palette::TEXT);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_row(
    c: &mut impl Canvas,
    row: Rect,
    viewport: Rect,
    done: bool,
    text: &str,
    hovered: bool,
    delete_hovered: bool,
    pop: Option<f32>,
) {
    if hovered {
        c.fill_rrect(row, 9.0, palette::SURFACE);
    }
    let scale = 1.0 + 0.22 * (pop.unwrap_or(1.0) * std::f32::consts::PI).sin();
    let mark = Point::new(row.x + MARK_X, row.center().y);
    if done {
        c.fill_circle(mark, MARK_R * scale, palette::GREEN);
        c.line(
            Point::new(mark.x - 3.5 * scale, mark.y),
            Point::new(mark.x - 1.0 * scale, mark.y + 2.5 * scale),
            palette::TEXT,
            1.6 * scale,
        );
        c.line(
            Point::new(mark.x - 1.0 * scale, mark.y + 2.5 * scale),
            Point::new(mark.x + 4.0 * scale, mark.y - 2.5 * scale),
            palette::TEXT,
            1.6 * scale,
        );
    } else {
        c.stroke_circle(
            mark,
            (MARK_R - 0.8) * scale,
            if hovered {
                palette::TEXT_DIM
            } else {
                palette::TEXT_FAINT
            },
            1.4,
        );
    }
    let fully_visible = row.y >= viewport.y && row.bottom() <= viewport.bottom();
    let show_delete = hovered && fully_visible;
    let right = if show_delete {
        row.right() - DELETE_W - 6.0
    } else {
        row.right() - 10.0
    };
    let text_w = (right - row.x - TEXT_X).max(0.0);
    let style = TextStyle::body().color(if done {
        palette::TEXT_FAINT
    } else {
        palette::TEXT
    });
    c.text(
        text,
        Rect::new(row.x + TEXT_X, row.y, text_w, row.h),
        &style,
    );
    let sweep = pop.unwrap_or(1.0).clamp(0.0, 1.0);
    if done && text_w > 0.0 && sweep > 0.0 {
        let w = c.measure(text, &style, text_w).0.min(text_w);
        let y = row.center().y + 1.0;
        c.line(
            Point::new(row.x + TEXT_X, y),
            Point::new(row.x + TEXT_X + (w + 2.0) * sweep, y),
            palette::TEXT_FAINT,
            1.2,
        );
    }
    if show_delete {
        let ctr = Point::new(row.right() - DELETE_W / 2.0, row.center().y);
        let color = if delete_hovered {
            palette::RED
        } else {
            palette::TEXT_DIM
        };
        c.line(
            Point::new(ctr.x - 4.0, ctr.y - 4.0),
            Point::new(ctr.x + 4.0, ctr.y + 4.0),
            color,
            1.5,
        );
        c.line(
            Point::new(ctr.x + 4.0, ctr.y - 4.0),
            Point::new(ctr.x - 4.0, ctr.y + 4.0),
            color,
            1.5,
        );
    }
}

fn input_window(
    c: &mut impl Canvas,
    text: &str,
    cursor: usize,
    preedit: Option<(usize, usize)>,
    style: &TextStyle,
    w: f32,
) -> (String, f32, Option<(f32, f32)>) {
    let chars: Vec<char> = text.chars().collect();
    let cursor = cursor.min(chars.len());
    let room = (w - 6.0).max(0.0);
    let (mut lo, mut hi) = (0usize, cursor);
    while lo < hi {
        let mid = (lo + hi) / 2;
        let probe: String = chars[mid..cursor].iter().collect();
        let width = c.measure(&probe, style, f32::INFINITY).0;
        if width <= room {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    let visible: String = chars[lo..].iter().collect();
    let prefix: String = chars[lo..cursor].iter().collect();
    let caret = c.measure(&prefix, style, f32::INFINITY).0;
    let underline = preedit.and_then(|(from, to)| {
        let from = from.saturating_sub(lo).min(visible.chars().count());
        let to = to.saturating_sub(lo).min(visible.chars().count());
        if to <= from {
            return None;
        }
        let a: String = visible.chars().take(from).collect();
        let b: String = visible.chars().take(to).collect();
        let x0 = c.measure(&a, style, f32::INFINITY).0;
        let x1 = c.measure(&b, style, f32::INFINITY).0;
        Some((x0, x1))
    });
    (visible, caret, underline)
}

fn draw_empty(c: &mut impl Canvas, view: Rect) {
    let center = view.center();
    c.text_centered(
        "Nothing on your list",
        Rect::new(view.x, center.y - 16.0, view.w, 18.0),
        &TextStyle::body()
            .weight(Weight::Medium)
            .align(Align::Center)
            .color(palette::TEXT_DIM),
    );
    c.text_centered(
        "Done tasks clear at the end of the day",
        Rect::new(view.x, center.y + 4.0, view.w, 16.0),
        &TextStyle::footnote()
            .align(Align::Center)
            .color(palette::TEXT_FAINT),
    );
}

fn button(c: &mut impl Canvas, r: Rect, label: &str, fill: Color, ink: Color) {
    c.fill_rrect(r, r.h / 2.0, fill);
    c.text_centered(
        label,
        r,
        &TextStyle::new(11.0)
            .weight(Weight::Medium)
            .align(Align::Center)
            .color(ink),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use notch_core::todo::TaskList;

    fn body() -> Rect {
        Rect::new(20.0, 0.0, 620.0, H + 50.0)
    }

    fn view<'a>(tasks: &'a TaskList, field: &'a TextField) -> View<'a> {
        View {
            field,
            focus: false,
            tasks,
            scroll: 0.0,
            hover: None,
            hover_delete: false,
            hover_input: false,
            undo: false,
            day_start: 0,
            progress: 0.0,
            rows_y: None,
            appeared: None,
            toggled: None,
            now: 0.0,
        }
    }

    #[test]
    fn spring_curve_is_a_damped_spring() {
        assert_eq!(spring_curve(0.0, 0.38, 0.8), 0.0);
        let mid = spring_curve(0.15, 0.38, 0.8);
        assert!(mid > 0.0 && mid < 1.05, "{mid}");
        let mut peak: f32 = 0.0;
        for i in 0..120 {
            let v = spring_curve(i as f32 / 60.0, 0.38, 0.8);
            peak = peak.max(v);
            if i > 100 {
                assert!((v - 1.0).abs() < 0.02, "{v}");
            }
        }
        assert!(peak > 1.0 && peak < 1.05, "small overshoot: {peak}");
        let crit = (0..120)
            .map(|i| spring_curve(i as f32 / 60.0, 0.35, 1.0))
            .fold(0.0f32, f32::max);
        assert!(crit <= 1.0 + 1e-4, "critical does not overshoot: {crit}");
    }

    #[test]
    fn the_page_is_200_tall_with_four_rows() {
        assert_eq!(
            crate::pages::content_height(crate::pages::PageKind::Tasks),
            H
        );
        assert_eq!(LIST_H, 4.0 * ROW_H);
    }

    #[test]
    fn a_press_hits_the_input_checkbox_and_footer() {
        let mut tasks = TaskList::default();
        let id = tasks.add("buy milk", 1).unwrap();
        tasks.add("ship", 2);
        let field = TextField::new(200);
        let v = view(&tasks, &field);
        let b = body();
        let l = layout(b, &v);
        assert_eq!(hit(b, &v, l.input.center()), Some(Hit::Input));
        assert_eq!(hit(b, &v, l.rows[0].1.center()), Some(Hit::Toggle(id)));
        // The delete mark only exists on the hovered row.
        let row = l.rows[0].1;
        let x = Point::new(row.right() - DELETE_W / 2.0, row.center().y);
        assert_eq!(hit(b, &v, x), Some(Hit::Toggle(id)));
        let hovered = View {
            hover: Some(id),
            ..v
        };
        assert_eq!(hit(b, &hovered, x), Some(Hit::Delete(id)));
    }

    #[test]
    fn the_idle_caret_blinks_half_a_second_at_a_time() {
        assert!(caret_visible(0.0));
        assert!(caret_visible(0.49));
        assert!(!caret_visible(0.5));
        assert!(!caret_visible(0.99));
        assert!(caret_visible(1.0));
    }

    #[test]
    fn the_paste_button_takes_the_click_in_the_input_row() {
        let tasks = TaskList::default();
        let field = TextField::new(200);
        let v = view(&tasks, &field);
        let b = body();
        let l = layout(b, &v);
        assert_eq!(hit(b, &v, l.paste.center()), Some(Hit::Paste));
        assert_eq!(
            hit(b, &v, Point::new(l.input.x + 200.0, l.input.center().y)),
            Some(Hit::Input)
        );
    }

    #[test]
    fn the_delete_mark_only_works_on_a_fully_visible_row() {
        let mut tasks = TaskList::default();
        let first = tasks.add("first", 1).unwrap();
        for i in 0..6 {
            tasks.add(&format!("t{i}"), 2 + i);
        }
        let field = TextField::new(200);
        let b = body();
        let l = layout(
            b,
            &View {
                scroll: 10.0,
                hover: Some(first),
                ..view(&tasks, &field)
            },
        );
        let row = l.rows[0].1;
        let x = delete_rect(row).center();
        let v = View {
            scroll: 10.0,
            hover: Some(first),
            ..view(&tasks, &field)
        };
        assert_eq!(hit(b, &v, x), Some(Hit::Toggle(first)));
        let l = layout(b, &v);
        let full = l.rows[1].1;
        let v2 = View {
            hover: Some(l.rows[1].0),
            ..v
        };
        assert_eq!(
            hit(b, &v2, delete_rect(full).center()),
            Some(Hit::Delete(l.rows[1].0))
        );
    }

    #[test]
    fn clear_and_undo_are_offered_by_state() {
        let mut tasks = TaskList::default();
        let id = tasks.add("done", 1).unwrap();
        tasks.toggle(id, 2);
        let field = TextField::new(200);
        let v = View {
            day_start: 0,
            ..view(&tasks, &field)
        };
        let b = body();
        let l = layout(b, &v);
        assert!(l.clear.is_some());
        assert!(l.undo.is_none());
        let v = View { undo: true, ..v };
        let l = layout(b, &v);
        assert!(l.clear.is_none());
        let undo = l.undo.expect("undo");
        assert_eq!(hit(b, &v, undo.center()), Some(Hit::Undo));
    }

    #[test]
    fn a_row_sits_at_its_animated_height() {
        let mut tasks = TaskList::default();
        let id = tasks.add("a", 1).unwrap();
        let field = TextField::new(200);
        let mut rows = HashMap::new();
        rows.insert(id, 7.0f32);
        let v = View {
            rows_y: Some(&rows),
            ..view(&tasks, &field)
        };
        let b = body();
        let l = layout(b, &v);
        assert_eq!(l.rows[0].1.y, l.view.y + 7.0);
        let l = layout(b, &view(&tasks, &field));
        assert_eq!(l.rows[0].1.y, l.view.y);
    }

    #[test]
    fn scrolling_is_bounded() {
        let mut tasks = TaskList::default();
        for i in 0..10 {
            tasks.add(&format!("task {i}"), i);
        }
        let field = TextField::new(200);
        let v = View {
            scroll: 999.0,
            ..view(&tasks, &field)
        };
        let b = body();
        assert!(max_scroll(b, &v) >= 0.0);
        let v = View {
            scroll: 0.0,
            ..view(&tasks, &field)
        };
        assert_eq!(max_scroll(b, &v), 6.0 * ROW_H);
    }
}
