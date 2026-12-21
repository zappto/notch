//! The Downloads page: a link from the clipboard, Video or Sound, and the
//! list of downloads with their progress and buttons.
//!
//! The island has no keyboard input, so the field is filled by Paste (and by
//! the clipboard once when the page opens); everything else is the
//! reference's layout (`pages/downloads.rs`).

use crate::text_field::TextField;
use notch_core::data::downloads::{self, percent, Job, Mode, State};
use notch_core::geom::{palette, Color, Rect};

use crate::canvas::{Align, Canvas, Image, TextStyle, Weight};
use crate::icons::{self, Icon};
use crate::pages::content_rect;
use crate::themes::pill;

/// The page's height, like the System page's.
pub const H: f32 = 256.0;

const FIELD_H: f32 = 34.0;
const NOTE_H: f32 = 16.0;
const ROW_H: f32 = 45.0;
const BADGE: f32 = 36.0;
const TEXT_X: f32 = 48.0;
const BAR_H: f32 = 3.0;
const BUTTON_H: f32 = 20.0;
const GAP: f32 = 6.0;
const PASTE_W: f32 = 56.0;
const PICK_W: f32 = 54.0;
const DOWNLOAD_W: f32 = 86.0;
const CLEAR_W: f32 = 96.0;
const LINK_CHARS: usize = 44;

/// What the page shows; the app fills it.
#[derive(Clone, Copy)]
pub struct View<'a> {
    pub field: &'a TextField,
    pub focus: bool,
    pub mode: Mode,
    pub jobs: &'a [Job],
    pub note: Option<&'a str>,
    pub scroll: f32,
    /// yt-dlp is installed (true until the check says otherwise).
    pub tools: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Stop,
    Open,
    Folder,
    Remove,
}

/// Where a press lands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Field,
    /// The row's body (a finished file drags out from here).
    RowBody(usize),
    Paste,
    Mode(Mode),
    Start,
    Row(usize, Button),
    ClearDone,
}

pub struct RowRect {
    pub rect: Rect,
    pub buttons: Vec<(Button, Rect)>,
}

pub struct Layout {
    pub content: Rect,
    pub field: Rect,
    pub paste: Rect,
    pub video: Rect,
    pub audio: Rect,
    pub download: Rect,
    pub note: Option<Rect>,
    pub viewport: Rect,
    pub rows: Vec<RowRect>,
    pub clear: Option<Rect>,
    pub empty: Rect,
}

pub fn layout(body: Rect, view: &View<'_>) -> Layout {
    let content = content_rect(body);
    let field_w =
        (content.w - (PASTE_W + GAP + PICK_W * 2.0 + 2.0 + GAP + DOWNLOAD_W + GAP)).max(60.0);
    let field = Rect::new(content.x, content.y, field_w, FIELD_H);
    let paste = Rect::new(field.right() + GAP, content.y, PASTE_W, FIELD_H);
    let video = Rect::new(paste.right() + GAP, content.y, PICK_W, FIELD_H);
    let audio = Rect::new(video.right() + 2.0, content.y, PICK_W, FIELD_H);
    let download = Rect::new(audio.right() + GAP, content.y, DOWNLOAD_W, FIELD_H);
    let note = view
        .note
        .map(|_| Rect::new(content.x, content.y + FIELD_H + 4.0, content.w, NOTE_H));
    let list_top = content.y + FIELD_H + if note.is_some() { 8.0 + NOTE_H } else { 8.0 };

    let terminal = view.jobs.iter().any(|job| !job.state.live());
    let clear = terminal.then(|| {
        Rect::new(
            content.right() - CLEAR_W,
            content.bottom() - BUTTON_H - 2.0,
            CLEAR_W,
            BUTTON_H,
        )
    });
    let viewport = Rect::new(
        content.x,
        list_top,
        content.w,
        (clear.map_or(content.bottom(), |clear| clear.y - 2.0) - list_top).max(0.0),
    );
    let rows = view
        .jobs
        .iter()
        .enumerate()
        .map(|(index, job)| {
            let y = viewport.y + index as f32 * ROW_H - view.scroll;
            let mut buttons = Vec::new();
            let mut x = content.right();
            let mut button = |width: f32, kind: Button| {
                x -= width;
                buttons.push((
                    kind,
                    Rect::new(x, y + (ROW_H - BUTTON_H) / 2.0, width, BUTTON_H),
                ));
                x -= 4.0;
            };
            match &job.state {
                State::Done { .. } => {
                    button(26.0, Button::Remove);
                    button(48.0, Button::Folder);
                    button(40.0, Button::Open);
                }
                state if state.live() => button(52.0, Button::Stop),
                _ => button(26.0, Button::Remove),
            }
            RowRect {
                rect: Rect::new(content.x, y, content.w, ROW_H),
                buttons,
            }
        })
        .collect();
    Layout {
        content,
        field,
        paste,
        video,
        audio,
        download,
        note,
        viewport,
        rows,
        clear,
        empty: viewport,
    }
}

pub fn hit(layout: &Layout, at: notch_core::geom::Point) -> Option<Hit> {
    if layout.paste.contains(at) {
        return Some(Hit::Paste);
    }
    if layout.video.contains(at) {
        return Some(Hit::Mode(Mode::Video));
    }
    if layout.audio.contains(at) {
        return Some(Hit::Mode(Mode::Audio));
    }
    if layout.download.contains(at) {
        return Some(Hit::Start);
    }
    if layout.field.contains(at) {
        return Some(Hit::Field);
    }
    if let Some(clear) = layout.clear {
        if clear.contains(at) {
            return Some(Hit::ClearDone);
        }
    }
    if !layout.viewport.contains(at) {
        return None;
    }
    for (index, row) in layout.rows.iter().enumerate() {
        for (button, rect) in &row.buttons {
            if rect.contains(at) {
                return Some(Hit::Row(index, *button));
            }
        }
        if row.rect.contains(at) {
            return Some(Hit::RowBody(index));
        }
    }
    None
}

/// How far the list can scroll.
pub fn max_scroll(view: &View<'_>) -> f32 {
    let rows = view.jobs.len() as f32 * ROW_H;
    let terminal = view.jobs.iter().any(|job| !job.state.live());
    let available = H
        - FIELD_H
        - 8.0
        - if view.note.is_some() {
            NOTE_H + 8.0
        } else {
            0.0
        }
        - if terminal { BUTTON_H + 4.0 } else { 0.0 };
    (rows - available).max(0.0)
}

pub fn draw(c: &mut impl Canvas, body: Rect, view: &View<'_>) {
    let layout = layout(body, view);
    draw_field(c, &layout, view);
    if let Some(note) = view.note {
        c.text(
            note,
            layout.note.unwrap_or(layout.field),
            &TextStyle::footnote().color(palette::TEXT_DIM),
        );
    }
    if view.jobs.is_empty() {
        draw_empty(c, layout.empty);
    } else {
        c.clip(layout.viewport);
        for (index, row) in layout.rows.iter().enumerate() {
            if let Some(job) = view.jobs.get(index) {
                draw_row(c, row, job, layout.content);
            }
        }
        c.unclip();
        draw_scrollbar(c, &layout, view);
    }
    if let Some(clear) = layout.clear {
        draw_button(c, clear, "Clear finished", palette::TEXT_DIM, true);
    }
}

fn draw_field(c: &mut impl Canvas, layout: &Layout, view: &View<'_>) {
    c.fill_rrect(layout.field, 10.0, palette::SURFACE);
    let text_rect = Rect::new(
        layout.field.x + 12.0,
        layout.field.y,
        layout.field.w - 20.0,
        layout.field.h,
    );
    let blank = view.field.is_empty() && !view.field.is_composing();
    let style = TextStyle::body().color(if blank {
        palette::TEXT_FAINT
    } else {
        palette::TEXT
    });
    if blank {
        c.text("Paste a link", text_rect, &style);
    } else if view.focus {
        let (start, visible, cursor) = view.field.visible_composed(LINK_CHARS);
        c.text(&visible, text_rect, &style);
        if let Some((from, to)) = view.field.preedit_range() {
            let shown = visible.chars().count();
            let from = from.saturating_sub(start).min(shown);
            let to = to.saturating_sub(start).min(shown);
            if to > from {
                let a: String = visible.chars().take(from).collect();
                let b: String = visible.chars().take(to).collect();
                let x0 = c.measure(&a, &style, f32::INFINITY).0;
                let x1 = c.measure(&b, &style, f32::INFINITY).0;
                c.fill_rrect(
                    Rect::new(
                        text_rect.x + x0,
                        text_rect.y + text_rect.h - 8.0,
                        (x1 - x0).max(1.0),
                        1.5,
                    ),
                    0.75,
                    palette::TEXT_DIM,
                );
            }
        }
        let prefix: String = visible.chars().take(cursor).collect();
        let (width, _) = c.measure(&prefix, &style, text_rect.w);
        let x = (text_rect.x + width).min(text_rect.right() - 1.0);
        c.fill_rrect(
            Rect::new(x, text_rect.y + 9.0, 1.0, text_rect.h - 18.0),
            0.5,
            palette::TEXT,
        );
    } else {
        c.text(&shorten(view.field.text(), LINK_CHARS), text_rect, &style);
    }
    draw_button(c, layout.paste, "Paste", palette::TEXT, true);
    picker(c, layout.video, "Video", view.mode == Mode::Video);
    picker(c, layout.audio, "Sound", view.mode == Mode::Audio);
    let ready = downloads::link_in(view.field.text()).is_some() && view.tools;
    c.fill_rrect(
        layout.download,
        10.0,
        if ready {
            palette::ACCENT
        } else {
            palette::SURFACE
        },
    );
    c.text_centered(
        "Download",
        layout.download,
        &TextStyle::new(11.0)
            .weight(Weight::Semibold)
            .align(Align::Center)
            .color(if ready {
                Color::WHITE
            } else {
                palette::TEXT_FAINT
            }),
    );
}

fn picker(c: &mut impl Canvas, rect: Rect, label: &str, active: bool) {
    c.fill_rrect(
        rect,
        8.0,
        if active {
            Color::rgba(255, 255, 255, 38)
        } else {
            palette::SURFACE
        },
    );
    c.text_centered(
        label,
        rect,
        &TextStyle::new(11.0)
            .weight(Weight::Semibold)
            .align(Align::Center)
            .color(if active {
                palette::TEXT
            } else {
                palette::TEXT_FAINT
            }),
    );
}

fn draw_row(c: &mut impl Canvas, row: &RowRect, job: &Job, content: Rect) {
    let badge = Rect::new(
        row.rect.x + 2.0,
        row.rect.y + (ROW_H - BADGE) / 2.0,
        BADGE,
        BADGE,
    );
    if let Some(art) = &job.preview {
        let img = Image {
            w: art.w,
            h: art.h,
            rgba: &art.rgba,
        };
        c.push_outline_mask(&pill::segments(badge, 10.0));
        c.image_smooth(&img, badge);
        c.pop_mask();
    } else {
        c.fill_rrect(badge, 10.0, palette::SURFACE_HOVER);
        let letter = downloads::badge(&downloads::host(&job.url)).to_string();
        c.text_centered(
            &letter,
            badge,
            &TextStyle::new(14.0)
                .weight(Weight::Semibold)
                .align(Align::Center)
                .color(palette::TEXT),
        );
    }
    let buttons_left = row
        .buttons
        .iter()
        .map(|(_, rect)| rect.x)
        .fold(content.right(), f32::min);
    let text_w = (buttons_left - 8.0 - (row.rect.x + TEXT_X)).max(40.0);
    c.text(
        &shorten(&job.label(), 40),
        Rect::new(row.rect.x + TEXT_X, row.rect.y + 4.0, text_w, 18.0),
        &TextStyle::body().color(palette::TEXT),
    );
    c.text(
        &job.status_line(),
        Rect::new(row.rect.x + TEXT_X, row.rect.y + 21.0, text_w, 16.0),
        &TextStyle::footnote().color(palette::TEXT_FAINT),
    );
    if let State::Downloading { done, total, .. } = &job.state {
        let track = Rect::new(row.rect.x + TEXT_X, row.rect.y + 37.0, text_w, BAR_H);
        c.fill_rrect(track, BAR_H / 2.0, palette::TRACK);
        if let Some(fraction) = percent(*done, *total) {
            c.fill_rrect(
                Rect::new(track.x, track.y, (track.w * fraction).max(BAR_H), BAR_H),
                BAR_H / 2.0,
                palette::ACCENT,
            );
        }
    }
    for (button, rect) in &row.buttons {
        let (label, enabled) = match (button, &job.state) {
            (Button::Stop, State::Queued) => ("Cancel", true),
            (Button::Stop, _) => ("Stop", true),
            (Button::Open, _) => ("Open", true),
            (Button::Folder, _) => ("Folder", true),
            (Button::Remove, _) => ("\u{00d7}", true),
        };
        draw_button(
            c,
            *rect,
            label,
            if enabled {
                palette::TEXT
            } else {
                palette::TEXT_FAINT
            },
            true,
        );
    }
}

fn draw_button(c: &mut impl Canvas, rect: Rect, label: &str, color: Color, enabled: bool) {
    c.fill_rrect(
        rect,
        rect.h / 2.0,
        if enabled {
            palette::SURFACE_HOVER
        } else {
            palette::SURFACE
        },
    );
    c.text_centered(
        label,
        rect,
        &TextStyle::new(11.0)
            .weight(Weight::Semibold)
            .align(Align::Center)
            .color(color),
    );
}

fn draw_empty(c: &mut impl Canvas, area: Rect) {
    let icon = Rect::new(area.center().x - 14.0, area.y + 40.0, 28.0, 28.0);
    icons::draw(c, Icon::Download, icon, palette::TEXT_FAINT);
    c.text(
        "Copy a link, then press Paste.",
        Rect::new(area.x, icon.bottom() + 12.0, area.w, 20.0),
        &TextStyle::body()
            .color(palette::TEXT_DIM)
            .align(Align::Center),
    );
    c.text(
        "yt-dlp saves it to your Downloads folder.",
        Rect::new(area.x, icon.bottom() + 34.0, area.w, 20.0),
        &TextStyle::footnote()
            .color(palette::TEXT_FAINT)
            .align(Align::Center),
    );
}

fn draw_scrollbar(c: &mut impl Canvas, layout: &Layout, view: &View<'_>) {
    let max = max_scroll(view);
    if max <= 0.0 {
        return;
    }
    let viewport = layout.viewport;
    let track = Rect::new(viewport.right() - 2.0, viewport.y, 2.0, viewport.h);
    c.fill_rrect(track, 1.0, Color::rgba(255, 255, 255, 18));
    let visible = (viewport.h / (viewport.h + max)).clamp(0.12, 1.0);
    let thumb_h = (viewport.h * visible).max(24.0);
    let y = viewport.y + (viewport.h - thumb_h) * (view.scroll / max).clamp(0.0, 1.0);
    c.fill_rrect(
        Rect::new(track.x, y, 2.0, thumb_h),
        1.0,
        Color::rgba(255, 255, 255, 64),
    );
}

fn shorten(text: &str, max: usize) -> String {
    let mut out: String = text.chars().take(max).collect();
    if text.chars().count() > max {
        out.push('\u{2026}');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use notch_core::data::downloads::Job;

    fn job(id: u64, state: State) -> Job {
        let mut job = Job::new(id, format!("https://example.com/{id}"), Mode::Video);
        job.state = state;
        job
    }

    fn field() -> TextField {
        let mut field = TextField::default();
        field.set_text("https://example.com/watch");
        field
    }

    fn view<'a>(jobs: &'a [Job], field: &'a TextField) -> View<'a> {
        View {
            field,
            focus: false,
            mode: Mode::Video,
            jobs,
            note: None,
            scroll: 0.0,
            tools: true,
        }
    }

    fn body() -> Rect {
        Rect::new(0.0, 0.0, 620.0, 50.0 + H + 18.0)
    }

    #[test]
    fn the_link_row_fits_the_card() {
        let jobs = Vec::new();
        let field = field();
        let layout = layout(body(), &view(&jobs, &field));
        assert!(layout.download.right() <= layout.content.right() + 0.01);
        assert!(layout.field.w > 100.0);
    }

    #[test]
    fn a_press_on_the_field_focuses_it() {
        let jobs = Vec::new();
        let field = field();
        let view = view(&jobs, &field);
        let layout = layout(body(), &view);
        assert_eq!(hit(&layout, layout.field.center()), Some(Hit::Field));
    }

    #[test]
    fn a_press_finds_paste_mode_and_download() {
        let jobs = Vec::new();
        let field = field();
        let view = view(&jobs, &field);
        let layout = layout(body(), &view);
        assert_eq!(hit(&layout, layout.paste.center()), Some(Hit::Paste));
        assert_eq!(
            hit(&layout, layout.video.center()),
            Some(Hit::Mode(Mode::Video))
        );
        assert_eq!(
            hit(&layout, layout.audio.center()),
            Some(Hit::Mode(Mode::Audio))
        );
        assert_eq!(hit(&layout, layout.download.center()), Some(Hit::Start));
    }

    #[test]
    fn a_press_on_a_row_body_is_its_own_hit() {
        let jobs = vec![job(
            1,
            State::Done {
                path: "/d/a.mp4".into(),
            },
        )];
        let field = field();
        let view = view(&jobs, &field);
        let layout = layout(body(), &view);
        let body = notch_core::geom::Point::new(
            layout.rows[0].rect.x + 120.0,
            layout.rows[0].rect.center().y,
        );
        assert_eq!(hit(&layout, body), Some(Hit::RowBody(0)));
    }

    #[test]
    fn a_row_has_the_buttons_its_state_asks_for() {
        let jobs = vec![
            job(
                1,
                State::Done {
                    path: "/d/a.mp4".into(),
                },
            ),
            job(
                2,
                State::Downloading {
                    done: 1,
                    total: Some(2),
                    speed: None,
                    eta_s: None,
                },
            ),
        ];
        let field = field();
        let view = view(&jobs, &field);
        let layout = layout(body(), &view);
        let done: Vec<Button> = layout.rows[0].buttons.iter().map(|(b, _)| *b).collect();
        assert_eq!(done, vec![Button::Remove, Button::Folder, Button::Open]);
        let live: Vec<Button> = layout.rows[1].buttons.iter().map(|(b, _)| *b).collect();
        assert_eq!(live, vec![Button::Stop]);
        let (_, rect) = layout.rows[1].buttons[0];
        assert_eq!(hit(&layout, rect.center()), Some(Hit::Row(1, Button::Stop)));
    }

    #[test]
    fn a_note_moves_the_list_down() {
        let jobs = Vec::new();
        let field = field();
        let plain = layout(body(), &view(&jobs, &field));
        let mut with_note = view(&jobs, &field);
        with_note.note = Some("Copy a link first");
        let noted = layout(body(), &with_note);
        assert!(noted.viewport.y > plain.viewport.y);
        assert_eq!(
            noted.note.map(|r| r.y),
            Some(plain.content.y + FIELD_H + 4.0)
        );
    }

    #[test]
    fn a_long_list_scrolls() {
        let jobs: Vec<Job> = (0..10)
            .map(|id| {
                job(
                    id,
                    State::Done {
                        path: "/d/a".into(),
                    },
                )
            })
            .collect();
        let field = field();
        let view = view(&jobs, &field);
        assert!(max_scroll(&view) > 0.0);
        let layout = layout(body(), &view);
        assert!(layout.clear.is_some(), "finished rows offer Clear finished");
    }
}
