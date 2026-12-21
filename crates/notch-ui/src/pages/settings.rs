//! The everyday settings, behind the header's gear, and their advanced page.
//!
//! The reference keeps everyday settings in the island (`pages/settings.rs`)
//! and every setting in a window (`settings_window.rs`); this build has no
//! second window, so "Advanced settings" opens a second page with the
//! reference's Island section (when it opens, when it closes, how wide).
//!
//! Everyday page: the THEME and IDLE LOOK pickers side by side under their
//! labels, the switches this build actually has (24-hour clock, keep the
//! System page's history), the version, and Advanced settings.

use notch_core::geom::{palette, Color, Point, Rect};

use crate::canvas::{Align, Canvas, TextStyle, Weight};
use crate::icons::{self, Icon};
use crate::pages::content_rect;
use crate::settings::{IdleStyle, PrayerFollow, PrayerSound, Settings};
use crate::themes::Theme;

/// The reference's page is 254 DIP tall (`pages/settings.rs:36-52`).
const TITLE_GAP: f32 = 6.0;
const LABEL_H: f32 = 14.0;
const PICKER_H: f32 = 28.0;
const COL_GAP: f32 = 24.0;
const ROW_H: f32 = 28.0;
const SWITCH_W: f32 = 30.0;
const SWITCH_H: f32 = 18.0;
const KNOB: f32 = 2.0;
const ADVANCED_ICON: f32 = 15.0;
const BACK_W: f32 = 96.0;

/// The choices each picker offers, in reference order.
pub(crate) const THEMES: [Theme; 4] = [Theme::Classic, Theme::Pill, Theme::Diorama, Theme::Glass];
/// The advanced page's choices (`settings_window.rs:486-508`).
pub(crate) const OPENS: [(u32, &str); 3] = [(120, "Quick"), (220, "Normal"), (450, "Slow")];
pub(crate) const CLOSES: [(u32, &str); 3] = [(0, "At once"), (400, "Short"), (1000, "Long")];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Control {
    Theme(Theme),
    IdleStyle(IdleStyle),
    Use24h(bool),
    SystemHistory(bool),
    OpenAdvanced,
    Back,
    HoverDelay(u32),
    CollapseDelay(u32),
    Width(i32),
    /// Shift the lyrics by this many milliseconds.
    LyricsOffset(i32),
    /// Show synced lyrics (the tray menu toggles it; no page control yet).
    Lyrics(bool),
    /// Find a signed-in Apple Music in the browsers and keep its token.
    AppleConnect,
    AppleDisconnect,
    /// Try YouTube Music when nothing timed is found.
    LyricsYoutube(bool),
    /// A pronunciation line under kana/Korean lyrics.
    LyricsRomanize(bool),
    /// Hide the island while a fullscreen window is focused.
    ToggleHideFullscreen,
    /// Prayer times: picker, switches, countdown step and add-on.
    PrayerFollow(PrayerFollow),
    PrayerSound(PrayerSound),
    PrayerPause(bool),
    PrayerCountdown(i32),
    AddonSholat(bool),
    AddonMarkets(bool),
    ReadQuran,
    /// Focus timer: step a length (minutes) or flip an auto-start switch.
    FocusMin(i32),
    ShortBreak(i32),
    LongBreak(i32),
    LongEvery(i32),
    AutoBreaks(bool),
    AutoFocus(bool),
    Sounds(bool),
    HudVolume(bool),
    HudPower(bool),
    HudBluetooth(bool),
}

pub fn apply(settings: &mut Settings, control: Control) {
    match control {
        Control::Theme(theme) => settings.theme = theme,
        Control::IdleStyle(style) => settings.idle_style = style,
        Control::Use24h(on) => settings.use_24h = on,
        Control::SystemHistory(on) => settings.system_history = on,
        Control::HoverDelay(ms) => settings.hover_delay_ms = ms.clamp(80, 1000),
        Control::CollapseDelay(ms) => settings.collapse_delay_ms = ms.min(1000),
        Control::Width(delta) => {
            settings.expanded_width = (settings.expanded_width + delta as f32).clamp(480.0, 900.0);
        }
        Control::LyricsOffset(delta) => {
            settings.lyrics_offset_ms = (settings.lyrics_offset_ms + delta).clamp(-5000, 5000);
        }
        Control::Lyrics(on) => settings.lyrics = on,
        Control::LyricsYoutube(on) => settings.lyrics_youtube = on,
        Control::LyricsRomanize(on) => settings.lyrics_romanize = on,
        Control::ToggleHideFullscreen => {
            settings.hide_in_fullscreen = !settings.hide_in_fullscreen;
        }
        Control::PrayerFollow(follow) => settings.prayer.follow = follow,
        Control::PrayerSound(sound) => settings.prayer.sound = sound,
        Control::PrayerPause(on) => settings.prayer.pause_music = on,
        Control::PrayerCountdown(d) => {
            let v = settings.prayer.remind_before_min;
            let by = if (d < 0 && v <= 5) || (d > 0 && v < 5) {
                1
            } else {
                5
            };
            settings.prayer.remind_before_min = (v as i64 + i64::from(d) * by).clamp(0, 60) as u32;
        }
        Control::AddonSholat(on) => settings.set_addon("sholat", on),
        Control::AddonMarkets(on) => settings.set_addon("markets", on),
        Control::FocusMin(d) => {
            settings.pomodoro.focus_min =
                (settings.pomodoro.focus_min as i32 + d).clamp(1, 180) as u32;
        }
        Control::ShortBreak(d) => {
            settings.pomodoro.short_break_min =
                (settings.pomodoro.short_break_min as i32 + d).clamp(1, 60) as u32;
        }
        Control::LongBreak(d) => {
            settings.pomodoro.long_break_min =
                (settings.pomodoro.long_break_min as i32 + d).clamp(1, 120) as u32;
        }
        Control::LongEvery(d) => {
            settings.pomodoro.long_every =
                (settings.pomodoro.long_every as i32 + d).clamp(0, 12) as u32;
        }
        Control::AutoBreaks(on) => settings.pomodoro.auto_start_breaks = on,
        Control::AutoFocus(on) => settings.pomodoro.auto_start_focus = on,
        Control::Sounds(on) => settings.sounds = on,
        Control::HudVolume(on) => settings.hud_volume = on,
        Control::HudPower(on) => settings.hud_power = on,
        Control::HudBluetooth(on) => settings.hud_bluetooth = on,
        Control::AppleConnect
        | Control::AppleDisconnect
        | Control::OpenAdvanced
        | Control::Back
        | Control::ReadQuran => {}
    }
}

// ------------------------------------------------------------------ drawing

pub fn draw(c: &mut impl Canvas, body: Rect, settings: &Settings, apple: bool) {
    let content = content_rect(body);
    let labels_y = content.y + TITLE_GAP;
    let picker_y = labels_y + LABEL_H;
    let (theme_col, idle_col) = columns(content);

    label(
        c,
        Rect::new(theme_col.x, labels_y, theme_col.w, LABEL_H),
        "THEME",
    );
    label(
        c,
        Rect::new(idle_col.x, labels_y, idle_col.w, LABEL_H),
        "IDLE LOOK",
    );
    picker(
        c,
        Rect::new(theme_col.x, picker_y, theme_col.w, PICKER_H),
        &THEMES.map(Theme::title),
        THEMES
            .iter()
            .position(|t| *t == settings.theme)
            .unwrap_or(0),
    );
    let idles = IdleStyle::looks(settings.theme);
    let idle_titles: Vec<&str> = idles.iter().map(|style| style.title()).collect();
    picker(
        c,
        Rect::new(idle_col.x, picker_y, idle_col.w, PICKER_H),
        &idle_titles,
        idles
            .iter()
            .position(|style| *style == settings.idle_style.shown(settings.theme))
            .unwrap_or(0),
    );

    let mut y = picker_y + PICKER_H + 14.0;
    switch_row(
        c,
        Rect::new(content.x, y, content.w, ROW_H),
        "24-hour clock",
        settings.use_24h,
    );
    y += ROW_H;
    switch_row(
        c,
        Rect::new(content.x, y, content.w, ROW_H),
        "Keep System page history",
        settings.system_history,
    );
    y += ROW_H;

    // The lyrics sources: the Apple account (its token) and YouTube's plain
    // fallback.
    let row = Rect::new(content.x, y, content.w, ROW_H);
    c.text(
        "Apple Music",
        Rect::new(row.x, row.y, 160.0, row.h),
        &TextStyle::body().color(palette::TEXT),
    );
    let button = apple_button_rect(row);
    c.text(
        if apple { "Connected" } else { "Disconnected" },
        Rect::new(row.x + 160.0, row.y, button.x - row.x - 170.0, row.h),
        &TextStyle::body().align(Align::Right).color(if apple {
            palette::TEXT_DIM
        } else {
            palette::TEXT_FAINT
        }),
    );
    c.fill_rrect(button, 8.0, palette::SURFACE);
    c.text_centered(
        if apple { "Disconnect" } else { "Connect" },
        button,
        &TextStyle::body()
            .weight(Weight::Medium)
            .align(Align::Center)
            .color(palette::TEXT),
    );
    y += ROW_H;
    switch_row(
        c,
        Rect::new(content.x, y, content.w, ROW_H),
        "YouTube Music lyrics",
        settings.lyrics_youtube,
    );
    y += ROW_H;
    switch_row(
        c,
        Rect::new(content.x, y, content.w, ROW_H),
        "Romanize lyrics",
        settings.lyrics_romanize,
    );
    y += ROW_H + 6.0;

    let row = Rect::new(content.x, y, content.w, ROW_H);
    c.text(
        "Advanced settings",
        Rect::new(row.x, row.y, row.w - ADVANCED_ICON - 10.0, row.h),
        &TextStyle::body()
            .weight(Weight::Medium)
            .color(palette::TEXT),
    );
    // The version sits on the same row, so the everyday page still fits its
    // card now that the lyrics rows have one more switch.
    c.text(
        &format!("Version {}", env!("CARGO_PKG_VERSION")),
        Rect::new(
            row.x + row.w * 0.35,
            row.y,
            row.w * 0.65 - ADVANCED_ICON - 12.0,
            row.h,
        ),
        &TextStyle::body()
            .align(Align::Right)
            .color(palette::TEXT_DIM),
    );
    icons::draw(
        c,
        Icon::Open,
        Rect::new(
            row.right() - ADVANCED_ICON,
            row.center().y - ADVANCED_ICON / 2.0,
            ADVANCED_ICON,
            ADVANCED_ICON,
        ),
        palette::TEXT_FAINT,
    );
}

pub fn draw_advanced(c: &mut impl Canvas, body: Rect, settings: &Settings) {
    let content = content_rect(body);
    let back = Rect::new(content.x, content.y + TITLE_GAP, BACK_W, ROW_H);
    c.fill_rrect(back, 8.0, palette::SURFACE);
    c.text_centered(
        "‹ Settings",
        back,
        &TextStyle::body()
            .weight(Weight::Medium)
            .align(Align::Center)
            .color(palette::TEXT),
    );

    let mut y = content.y + TITLE_GAP + ROW_H + 18.0;
    row_label(c, content, y, "Opens after");
    choice(
        c,
        Rect::new(content.x + 150.0, y, content.w - 150.0, PICKER_H),
        &OPENS.map(|(_, name)| name),
        OPENS
            .iter()
            .position(|(ms, _)| *ms == settings.hover_delay_ms)
            .unwrap_or(1),
    );
    y += PICKER_H + 12.0;

    row_label(c, content, y, "Closes");
    choice(
        c,
        Rect::new(content.x + 150.0, y, content.w - 150.0, PICKER_H),
        &CLOSES.map(|(_, name)| name),
        CLOSES
            .iter()
            .position(|(ms, _)| *ms == settings.collapse_delay_ms)
            .unwrap_or(1),
    );
    y += PICKER_H + 12.0;

    row_label(c, content, y, "Width when open");
    let (minus, value, plus) = width_stepper(body, y);
    step_button(c, minus, "-");
    c.fill_rrect(value, 8.0, palette::SURFACE);
    c.text_centered(
        &format!("{:.0}", settings.expanded_width),
        value,
        &TextStyle::body()
            .tabular(true)
            .align(Align::Center)
            .color(palette::TEXT),
    );
    step_button(c, plus, "+");

    y += PICKER_H + 12.0;
    row_label(c, content, y, "Lyrics timing");
    let (minus, value, plus) = width_stepper(body, y);
    step_button(c, minus, "-");
    c.fill_rrect(value, 8.0, palette::SURFACE);
    c.text_centered(
        &lyrics_offset_text(settings.lyrics_offset_ms),
        value,
        &TextStyle::body()
            .tabular(true)
            .align(Align::Center)
            .color(palette::TEXT),
    );
    step_button(c, plus, "+");

    y += PICKER_H + 12.0;
    switch_row(
        c,
        Rect::new(content.x, y, content.w, ROW_H),
        "Hide in fullscreen",
        settings.hide_in_fullscreen,
    );
}

// ------------------------------------------------------------------ hit

pub fn hit(body: Rect, settings: &Settings, apple: bool, at: Point) -> Option<Control> {
    let content = content_rect(body);
    let labels_y = content.y + TITLE_GAP;
    let picker_y = labels_y + LABEL_H;
    let (theme_col, idle_col) = columns(content);

    if let Some(i) = segment_at(
        Rect::new(theme_col.x, picker_y, theme_col.w, PICKER_H),
        THEMES.len(),
        at,
    ) {
        return Some(Control::Theme(THEMES[i]));
    }
    let idles = IdleStyle::looks(settings.theme);
    if let Some(i) = segment_at(
        Rect::new(idle_col.x, picker_y, idle_col.w, PICKER_H),
        idles.len(),
        at,
    ) {
        return Some(Control::IdleStyle(idles[i]));
    }

    let mut y = picker_y + PICKER_H + 14.0;
    if switch_hit(Rect::new(content.x, y, content.w, ROW_H), at) {
        return Some(Control::Use24h(!settings.use_24h));
    }
    y += ROW_H;
    if switch_hit(Rect::new(content.x, y, content.w, ROW_H), at) {
        return Some(Control::SystemHistory(!settings.system_history));
    }
    y += ROW_H;
    let row = Rect::new(content.x, y, content.w, ROW_H);
    if apple_button_rect(row).contains(at) {
        return Some(if apple {
            Control::AppleDisconnect
        } else {
            Control::AppleConnect
        });
    }
    y += ROW_H;
    if switch_hit(Rect::new(content.x, y, content.w, ROW_H), at) {
        return Some(Control::LyricsYoutube(!settings.lyrics_youtube));
    }
    y += ROW_H;
    if switch_hit(Rect::new(content.x, y, content.w, ROW_H), at) {
        return Some(Control::LyricsRomanize(!settings.lyrics_romanize));
    }
    y += ROW_H + 6.0;
    if Rect::new(content.x, y, content.w, ROW_H).contains(at) {
        return Some(Control::OpenAdvanced);
    }
    None
}

pub fn hit_advanced(body: Rect, at: Point) -> Option<Control> {
    let content = content_rect(body);
    if Rect::new(content.x, content.y + TITLE_GAP, BACK_W, ROW_H).contains(at) {
        return Some(Control::Back);
    }
    let mut y = content.y + TITLE_GAP + ROW_H + 18.0;
    if let Some(i) = segment_at(
        Rect::new(content.x + 150.0, y, content.w - 150.0, PICKER_H),
        OPENS.len(),
        at,
    ) {
        return Some(Control::HoverDelay(OPENS[i].0));
    }
    y += PICKER_H + 12.0;
    if let Some(i) = segment_at(
        Rect::new(content.x + 150.0, y, content.w - 150.0, PICKER_H),
        CLOSES.len(),
        at,
    ) {
        return Some(Control::CollapseDelay(CLOSES[i].0));
    }
    y += PICKER_H + 12.0;
    let (minus, _, plus) = width_stepper(body, y);
    if minus.contains(at) {
        return Some(Control::Width(-20));
    }
    if plus.contains(at) {
        return Some(Control::Width(20));
    }
    y += PICKER_H + 12.0;
    let (minus, _, plus) = width_stepper(body, y);
    if minus.contains(at) {
        return Some(Control::LyricsOffset(-100));
    }
    if plus.contains(at) {
        return Some(Control::LyricsOffset(100));
    }
    y += PICKER_H + 12.0;
    if switch_hit(Rect::new(content.x, y, content.w, ROW_H), at) {
        return Some(Control::ToggleHideFullscreen);
    }
    None
}

// ------------------------------------------------------------------ pieces

fn columns(content: Rect) -> (Rect, Rect) {
    let w = (content.w - COL_GAP) / 2.0;
    (
        Rect::new(content.x, content.y, w, content.h),
        Rect::new(content.x + w + COL_GAP, content.y, w, content.h),
    )
}

fn width_stepper(body: Rect, y: f32) -> (Rect, Rect, Rect) {
    let content = content_rect(body);
    let x = content.x + 150.0;
    let minus = Rect::new(x, y, 30.0, PICKER_H);
    let value = Rect::new(x + 30.0 + 6.0, y, 78.0, PICKER_H);
    let plus = Rect::new(x + 30.0 + 6.0 + 78.0 + 6.0, y, 30.0, PICKER_H);
    (minus, value, plus)
}

fn label(c: &mut impl Canvas, r: Rect, text: &str) {
    c.text(
        text,
        r,
        &TextStyle::new(10.0)
            .weight(Weight::Semibold)
            .color(palette::TEXT_FAINT),
    );
}

/// `+100 ms` / `−100 ms` / `0 ms` for the lyrics timing stepper.
pub(crate) fn lyrics_offset_text(ms: i32) -> String {
    if ms == 0 {
        "0 ms".to_string()
    } else {
        format!("{ms:+} ms")
    }
}

fn row_label(c: &mut impl Canvas, content: Rect, y: f32, text: &str) {
    c.text_centered(
        text,
        Rect::new(content.x, y, 150.0, PICKER_H),
        &TextStyle::body().color(palette::TEXT_DIM),
    );
}

pub(crate) fn picker(c: &mut impl Canvas, r: Rect, labels: &[&str], selected: usize) {
    c.fill_rrect(r, r.h / 2.0, palette::SURFACE);
    for (i, label) in labels.iter().enumerate() {
        let seg = segment(r, labels.len(), i);
        if i == selected {
            c.fill_rrect(seg, seg.h / 2.0, Color::rgba(255, 255, 255, 44));
        }
        c.text_centered(
            label,
            seg,
            &TextStyle::body()
                .align(Align::Center)
                .color(if i == selected {
                    palette::TEXT
                } else {
                    palette::TEXT_DIM
                }),
        );
    }
}

/// A choice row's picker: labels with a selection inset like the page's.
fn choice(c: &mut impl Canvas, r: Rect, labels: &[&str], selected: usize) {
    picker(c, r, labels, selected);
}

pub(crate) fn segment(track: Rect, n: usize, i: usize) -> Rect {
    let inset = 2.0;
    let w = (track.w - 2.0 * inset) / n as f32;
    Rect::new(
        track.x + inset + i as f32 * w,
        track.y + inset,
        w,
        track.h - 2.0 * inset,
    )
}

pub(crate) fn segment_at(track: Rect, n: usize, at: Point) -> Option<usize> {
    (0..n).find(|i| segment(track, n, *i).contains(at))
}

/// The Apple row's button, at the right end of the row.
fn apple_button_rect(row: Rect) -> Rect {
    const W: f32 = 104.0;
    const H: f32 = 22.0;
    Rect::new(row.right() - W, row.center().y - H / 2.0, W, H)
}

pub(crate) fn switch_row(c: &mut impl Canvas, r: Rect, label: &str, on: bool) {
    let sw = switch_rect(r);
    c.text_centered(
        label,
        Rect::new(r.x, r.y, (sw.x - 10.0 - r.x).max(0.0), r.h),
        &TextStyle::body().color(palette::TEXT),
    );
    switch(c, sw, on);
}

pub(crate) fn switch_rect(row: Rect) -> Rect {
    Rect::new(
        row.right() - SWITCH_W,
        row.center().y - SWITCH_H / 2.0,
        SWITCH_W,
        SWITCH_H,
    )
}

pub(crate) fn switch_hit(row: Rect, at: Point) -> bool {
    switch_rect(row).contains(at)
}

/// The reference's switch: track white 0.16 (or the accent), knob inset 2
/// (`pages/settings.rs:697-735`).
fn switch(c: &mut impl Canvas, r: Rect, on: bool) {
    let accent = c.look().accent.unwrap_or(palette::ACCENT);
    c.fill_rrect(r, r.h / 2.0, if on { accent } else { palette::TRACK });
    let d = r.h - 2.0 * KNOB;
    let x = if on {
        r.right() - KNOB - d / 2.0
    } else {
        r.x + KNOB + d / 2.0
    };
    c.fill_circle(Point::new(x, r.center().y), d / 2.0, palette::TEXT);
}

fn step_button(c: &mut impl Canvas, r: Rect, glyph: &str) {
    c.fill_rrect(r, 8.0, palette::SURFACE);
    c.text_centered(
        glyph,
        r,
        &TextStyle::body()
            .weight(Weight::Semibold)
            .align(Align::Center)
            .color(palette::TEXT),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body() -> Rect {
        Rect::new(20.0, 0.0, 620.0, 322.0)
    }

    #[test]
    fn the_pickers_hit_their_choices() {
        let body = body();
        let content = content_rect(body);
        let (theme, idle) = columns(content);
        let y = content.y + TITLE_GAP + LABEL_H;
        let theme_track = Rect::new(theme.x, y, theme.w, PICKER_H);
        let idle_track = Rect::new(idle.x, y, idle.w, PICKER_H);
        assert_eq!(
            hit(
                body,
                &Settings::default(),
                false,
                segment(theme_track, THEMES.len(), 1).center()
            ),
            Some(Control::Theme(Theme::Pill))
        );
        assert_eq!(
            hit(
                body,
                &Settings::default(),
                false,
                segment(theme_track, THEMES.len(), 2).center()
            ),
            Some(Control::Theme(Theme::Diorama))
        );
        assert_eq!(
            hit(
                body,
                &Settings::default(),
                false,
                segment(theme_track, THEMES.len(), 3).center()
            ),
            Some(Control::Theme(Theme::Glass))
        );
        assert_eq!(
            hit(
                body,
                &Settings::default(),
                false,
                segment(idle_track, 3, 2).center()
            ),
            Some(Control::IdleStyle(IdleStyle::Hidden))
        );
    }

    #[test]
    fn the_switches_and_advanced_row_hit() {
        let body = body();
        let content = content_rect(body);
        let y = content.y + TITLE_GAP + LABEL_H + PICKER_H + 14.0;
        let settings = Settings::default();
        assert_eq!(
            hit(
                body,
                &settings,
                false,
                switch_rect(Rect::new(content.x, y, content.w, ROW_H)).center()
            ),
            Some(Control::Use24h(!settings.use_24h))
        );
        let mut y = y + ROW_H;
        assert_eq!(
            hit(
                body,
                &settings,
                false,
                switch_rect(Rect::new(content.x, y, content.w, ROW_H)).center()
            ),
            Some(Control::SystemHistory(!settings.system_history))
        );
        // The Apple row's button: Connect while no token is kept.
        y += ROW_H;
        let row = Rect::new(content.x, y, content.w, ROW_H);
        assert_eq!(
            hit(body, &settings, false, apple_button_rect(row).center()),
            Some(Control::AppleConnect)
        );
        // With a token the same button disconnects.
        assert_eq!(
            hit(body, &settings, true, apple_button_rect(row).center()),
            Some(Control::AppleDisconnect)
        );
        y += ROW_H;
        assert_eq!(
            hit(
                body,
                &settings,
                false,
                switch_rect(Rect::new(content.x, y, content.w, ROW_H)).center()
            ),
            Some(Control::LyricsYoutube(!settings.lyrics_youtube))
        );
        let advanced_y = y + ROW_H + 6.0 + ROW_H + 6.0;
        assert_eq!(
            hit(
                body,
                &settings,
                false,
                Point::new(content.x + 10.0, advanced_y + 5.0)
            ),
            Some(Control::OpenAdvanced)
        );
    }

    #[test]
    fn the_advanced_page_hit_and_apply() {
        let body = body();
        let content = content_rect(body);
        let back = Rect::new(content.x, content.y + TITLE_GAP, BACK_W, ROW_H);
        assert_eq!(hit_advanced(body, back.center()), Some(Control::Back));

        let opens_y = content.y + TITLE_GAP + ROW_H + 18.0;
        let opens = Rect::new(content.x + 150.0, opens_y, content.w - 150.0, PICKER_H);
        assert_eq!(
            hit_advanced(body, segment(opens, 3, 0).center()),
            Some(Control::HoverDelay(120))
        );
        let closes_y = opens_y + PICKER_H + 12.0;
        let closes = Rect::new(content.x + 150.0, closes_y, content.w - 150.0, PICKER_H);
        assert_eq!(
            hit_advanced(body, segment(closes, 3, 2).center()),
            Some(Control::CollapseDelay(1000))
        );
        let (minus, _, plus) = width_stepper(body, closes_y + PICKER_H + 12.0);
        assert_eq!(
            hit_advanced(body, minus.center()),
            Some(Control::Width(-20))
        );
        assert_eq!(hit_advanced(body, plus.center()), Some(Control::Width(20)));
        let offset_row = Rect::new(minus.x, minus.y + PICKER_H + 12.0, 0.0, 0.0);
        let (off_minus, _, off_plus) = width_stepper(body, offset_row.y);
        assert_eq!(
            hit_advanced(body, off_minus.center()),
            Some(Control::LyricsOffset(-100))
        );
        assert_eq!(
            hit_advanced(body, off_plus.center()),
            Some(Control::LyricsOffset(100))
        );
    }

    #[test]
    fn prayer_controls_apply_and_clamp() {
        let mut s = Settings::default();
        apply(&mut s, Control::PrayerFollow(PrayerFollow::Muhammadiyah));
        apply(&mut s, Control::PrayerSound(PrayerSound::Silent));
        apply(&mut s, Control::PrayerPause(false));
        assert_eq!(s.prayer.follow, PrayerFollow::Muhammadiyah);
        assert_eq!(s.prayer.sound, PrayerSound::Silent);
        assert!(!s.prayer.pause_music);
        apply(&mut s, Control::PrayerCountdown(-1));
        assert_eq!(s.prayer.remind_before_min, 5);
        apply(&mut s, Control::PrayerCountdown(-1));
        assert_eq!(s.prayer.remind_before_min, 4);
        apply(&mut s, Control::PrayerCountdown(-1));
        assert_eq!(s.prayer.remind_before_min, 3);
        for _ in 0..5 {
            apply(&mut s, Control::PrayerCountdown(-1));
        }
        assert_eq!(s.prayer.remind_before_min, 0);
        apply(&mut s, Control::PrayerCountdown(1));
        assert_eq!(s.prayer.remind_before_min, 1);
        for _ in 0..20 {
            apply(&mut s, Control::PrayerCountdown(1));
        }
        assert_eq!(s.prayer.remind_before_min, 60);
        apply(&mut s, Control::AddonSholat(true));
        assert!(s.addon_on("sholat"));
        apply(&mut s, Control::AddonSholat(false));
        assert!(!s.addon_on("sholat"));
    }

    #[test]
    fn applying_changes_and_clamps() {
        let mut s = Settings::default();
        apply(&mut s, Control::IdleStyle(IdleStyle::Hidden));
        assert_eq!(s.idle_style, IdleStyle::Hidden);
        apply(&mut s, Control::Use24h(false));
        assert!(!s.use_24h);
        apply(&mut s, Control::SystemHistory(false));
        assert!(!s.system_history);
        apply(&mut s, Control::HoverDelay(450));
        apply(&mut s, Control::CollapseDelay(400));
        assert_eq!((s.hover_delay_ms, s.collapse_delay_ms), (450, 400));
        apply(&mut s, Control::Width(20));
        assert_eq!(s.expanded_width, 640.0);
        for _ in 0..30 {
            apply(&mut s, Control::Width(20));
        }
        assert_eq!(s.expanded_width, 900.0);
    }
}
