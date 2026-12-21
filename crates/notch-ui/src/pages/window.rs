//! The Settings window (`settings_window.rs` of the reference): the island's
//! last row, Advanced settings, opens it in a window of its own.
//!
//! The reference has thirteen sections; this build has the five its settings
//! actually fill — Appearance, Island, Pop-ups, Fan and About. Sections for
//! services this build does not run yet (add-ons, AI, the Oyenza account) are
//! not drawn as dead rows: they arrive with the features behind them.

use notch_core::data::fan::{self, FanState};
use notch_core::geom::{palette, Color, Point, Rect};

use crate::canvas::{Canvas, TextStyle, Weight};
use crate::pages::prayer;
use crate::pages::settings::{self as settings_page, Control as IslandControl};
use crate::settings::{IdleStyle, Settings};
use crate::themes::Theme;

/// The card, in DIPs (`settings_window.rs:37-38`).
pub const CARD_W: f32 = 840.0;
pub const CARD_H: f32 = 580.0;
/// The sidebar and the content column (`settings_window.rs:39-47`).
const SIDEBAR_W: f32 = 220.0;
const PAD: f32 = 28.0;
const TITLE_Y: f32 = 22.0;
const NAV_Y: f32 = 64.0;
const NAV_H: f32 = 32.0;
const NAV_GAP: f32 = 2.0;
/// Rows: one line each (`settings_window.rs:50-52`).
const CONTENT_Y: f32 = 92.0;
const ROW_H: f32 = 44.0;
const PICKER_H: f32 = 26.0;
const PICKER_W: f32 = 300.0;
const STEP_BTN: f32 = 28.0;
const STEP_VALUE_W: f32 = 76.0;
/// The window's own surfaces: darker than the island, so the rows read.
const SHELL: Color = Color::rgb(0x11, 0x11, 0x14);
const PANEL: Color = Color::rgb(0x18, 0x18, 0x1D);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Appearance,
    Island,
    Addons,
    Focus,
    Prayer,
    Popups,
    Fan,
    About,
}

impl Section {
    pub const ALL: [Section; 8] = [
        Section::Appearance,
        Section::Island,
        Section::Addons,
        Section::Focus,
        Section::Prayer,
        Section::Popups,
        Section::Fan,
        Section::About,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Section::Appearance => "Appearance",
            Section::Island => "Island",
            Section::Addons => "Add-ons",
            Section::Focus => "Focus",
            Section::Prayer => "Prayer times",
            Section::Popups => "Pop-ups",
            Section::Fan => "Fan",
            Section::About => "About",
        }
    }

    /// Prayer times has a section only while the add-on is on and loaded.
    pub fn shown(self, prayer_on: bool) -> bool {
        self != Section::Prayer || prayer_on
    }
}

/// What the Add-ons section says about the install worker.
#[derive(Clone, Copy, Debug, Default)]
pub struct AddonView<'a> {
    pub installing: bool,
    pub error: Option<&'a str>,
}

const PRAYER_SOUNDS: [&str; 3] = ["Adzan", "Tone", "Silent"];
const PRAYER_FOLLOWS: [&str; 2] = ["Kemenag", "Muhammadiyah (KHGT)"];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Control {
    Section(Section),
    Setting(IslandControl),
    /// A fan preset from the helper's own list.
    Fan(&'static str),
}

// ------------------------------------------------------------------ geometry

fn content_x() -> f32 {
    SIDEBAR_W + PAD
}

fn content_w() -> f32 {
    CARD_W - content_x() - PAD
}

fn nav_rect(i: usize) -> Rect {
    Rect::new(
        PAD,
        NAV_Y + i as f32 * (NAV_H + NAV_GAP),
        SIDEBAR_W - 2.0 * PAD,
        NAV_H,
    )
}

fn row_rect(y: f32) -> Rect {
    Rect::new(content_x(), y, content_w(), ROW_H)
}

fn picker_rect(row: Rect) -> Rect {
    Rect::new(
        row.right() - PICKER_W,
        row.center().y - PICKER_H / 2.0,
        PICKER_W,
        PICKER_H,
    )
}

fn action_rect(row: Rect) -> Rect {
    Rect::new(row.right() - 100.0, row.center().y - 13.0, 100.0, 26.0)
}

fn stepper_rects(row: Rect) -> (Rect, Rect, Rect) {
    let total = 2.0 * STEP_BTN + 2.0 * 6.0 + STEP_VALUE_W;
    let x = row.right() - total;
    let y = row.center().y - PICKER_H / 2.0;
    (
        Rect::new(x, y, STEP_BTN, PICKER_H),
        Rect::new(x + STEP_BTN + 6.0, y, STEP_VALUE_W, PICKER_H),
        Rect::new(
            x + STEP_BTN + 6.0 + STEP_VALUE_W + 6.0,
            y,
            STEP_BTN,
            PICKER_H,
        ),
    )
}

// ------------------------------------------------------------------ drawing

/// Draw the window at `size` DIPs (the compositor may make it larger than
/// the card: the shell fills the extra room, the content stays top-left).
pub fn draw(
    c: &mut impl Canvas,
    settings: &Settings,
    section: Section,
    size: (f32, f32),
    fan: Option<&FanState>,
    prayer_on: bool,
    addons: AddonView<'_>,
) {
    let section = if section.shown(prayer_on) {
        section
    } else {
        Section::Addons
    };
    c.fill_rect(Rect::new(0.0, 0.0, size.0, size.1), SHELL);
    c.fill_rect(Rect::new(0.0, 0.0, SIDEBAR_W, size.1), PANEL);

    c.text(
        "Settings",
        Rect::new(PAD, TITLE_Y, SIDEBAR_W - 2.0 * PAD, 28.0),
        &TextStyle::new(18.0)
            .weight(Weight::Semibold)
            .color(palette::TEXT),
    );
    for (i, item) in Section::ALL
        .iter()
        .filter(|item| item.shown(prayer_on))
        .enumerate()
    {
        let r = nav_rect(i);
        if *item == section {
            c.fill_rrect(r, 8.0, palette::SURFACE);
        }
        c.text_centered(
            item.title(),
            Rect::new(r.x + 10.0, r.y, r.w - 10.0, r.h),
            &TextStyle::body().color(if *item == section {
                palette::TEXT
            } else {
                palette::TEXT_DIM
            }),
        );
    }

    c.text(
        section.title(),
        Rect::new(content_x(), TITLE_Y, content_w(), 28.0),
        &TextStyle::new(20.0)
            .weight(Weight::Semibold)
            .color(palette::TEXT),
    );

    match section {
        Section::Appearance => {
            let mut y = CONTENT_Y;
            let row = row_rect(y);
            title(c, row, "Theme");
            settings_page::picker(
                c,
                picker_rect(row),
                &settings_page::THEMES.map(Theme::title),
                settings_page::THEMES
                    .iter()
                    .position(|t| *t == settings.theme)
                    .unwrap_or(0),
            );
            y += ROW_H;
            let row = row_rect(y);
            title(c, row, "Idle look");
            settings_page::picker(
                c,
                picker_rect(row),
                &IdleStyle::looks(settings.theme)
                    .iter()
                    .map(|style| style.title())
                    .collect::<Vec<_>>(),
                IdleStyle::looks(settings.theme)
                    .iter()
                    .position(|style| *style == settings.idle_style.shown(settings.theme))
                    .unwrap_or(0),
            );
            y += ROW_H;
            settings_page::switch_row(c, row_rect(y), "24-hour clock", settings.use_24h);
        }
        Section::Island => {
            let mut y = CONTENT_Y;
            let row = row_rect(y);
            title(c, row, "Opens after");
            settings_page::picker(
                c,
                picker_rect(row),
                &settings_page::OPENS.map(|(_, name)| name),
                settings_page::OPENS
                    .iter()
                    .position(|(ms, _)| *ms == settings.hover_delay_ms)
                    .unwrap_or(1),
            );
            y += ROW_H;
            let row = row_rect(y);
            title(c, row, "Closes");
            settings_page::picker(
                c,
                picker_rect(row),
                &settings_page::CLOSES.map(|(_, name)| name),
                settings_page::CLOSES
                    .iter()
                    .position(|(ms, _)| *ms == settings.collapse_delay_ms)
                    .unwrap_or(1),
            );
            y += ROW_H;
            let row = row_rect(y);
            title(c, row, "Width when open");
            let (minus, value, plus) = stepper_rects(row);
            step_button(c, minus, "-");
            c.fill_rrect(value, 8.0, palette::SURFACE);
            c.text_centered(
                &format!("{:.0}", settings.expanded_width),
                value,
                &TextStyle::body()
                    .tabular(true)
                    .align(crate::canvas::Align::Center)
                    .color(palette::TEXT),
            );
            step_button(c, plus, "+");
            y += ROW_H;
            let row = row_rect(y);
            title(c, row, "Lyrics timing");
            let (minus, value, plus) = stepper_rects(row);
            step_button(c, minus, "-");
            c.fill_rrect(value, 8.0, palette::SURFACE);
            c.text_centered(
                &settings_page::lyrics_offset_text(settings.lyrics_offset_ms),
                value,
                &TextStyle::body()
                    .tabular(true)
                    .align(crate::canvas::Align::Center)
                    .color(palette::TEXT),
            );
            step_button(c, plus, "+");
            y += ROW_H;
            settings_page::switch_row(
                c,
                row_rect(y),
                "Keep System page history",
                settings.system_history,
            );
        }
        Section::Addons => {
            let row = row_rect(CONTENT_Y);
            settings_page::switch_row(c, row, "Prayer times", settings.addon_on("sholat"));
            let markets_row = row_rect(CONTENT_Y + ROW_H);
            settings_page::switch_row(c, markets_row, "Markets", settings.addon_on("markets"));
            c.text(
                "Stocks, currency rates and crypto from Yahoo Finance (delayed).",
                Rect::new(markets_row.x, markets_row.y + ROW_H, markets_row.w, 22.0),
                &TextStyle::footnote().color(palette::TEXT_DIM),
            );
            let (status, color) = if addons.installing {
                (
                    "Downloading the add-on files…".to_string(),
                    palette::TEXT_DIM,
                )
            } else if let Some(error) = addons.error {
                (format!("Download failed: {error}"), palette::RED)
            } else if prayer_on {
                (
                    "Installed — today's times and reminders are on.".to_string(),
                    palette::TEXT_DIM,
                )
            } else if settings.addon_on("sholat") {
                (
                    "Waiting for the add-on files.".to_string(),
                    palette::TEXT_DIM,
                )
            } else {
                (
                    "Today's times for your city and a reminder in the island (~1 MB).".to_string(),
                    palette::TEXT_DIM,
                )
            };
            c.text(
                &status,
                Rect::new(row.x, row.y + 2.0 * ROW_H + 22.0, row.w, 24.0),
                &TextStyle::footnote().color(color),
            );
        }
        Section::Prayer => {
            let mut y = CONTENT_Y;
            let row = row_rect(y);
            title(c, row, "Follow");
            settings_page::picker(
                c,
                picker_rect(row),
                &PRAYER_FOLLOWS,
                prayer::follow_index(settings.prayer.follow),
            );
            y += ROW_H;
            let row = row_rect(y);
            title(c, row, "Sound");
            settings_page::picker(
                c,
                picker_rect(row),
                &PRAYER_SOUNDS,
                prayer::sound_index(settings.prayer.sound),
            );
            y += ROW_H;
            settings_page::switch_row(
                c,
                row_rect(y),
                "Pause music for the adzan",
                settings.prayer.pause_music,
            );
            y += ROW_H;
            let row = row_rect(y);
            title(c, row, "Countdown before each prayer");
            let (minus, value, plus) = stepper_rects(row);
            step_button(c, minus, "-");
            c.fill_rrect(value, 8.0, palette::SURFACE);
            let count = if settings.prayer.remind_before_min == 0 {
                "Off".to_string()
            } else {
                format!("{} min", settings.prayer.remind_before_min)
            };
            c.text_centered(
                &count,
                value,
                &TextStyle::body()
                    .tabular(true)
                    .align(crate::canvas::Align::Center)
                    .color(palette::TEXT),
            );
            step_button(c, plus, "+");
            y += ROW_H;
            let row = row_rect(y);
            title(c, row, "Read Quran");
            let open = action_rect(row);
            c.fill_rrect(open, 8.0, palette::SURFACE);
            c.text_centered(
                "Open",
                open,
                &TextStyle::body()
                    .weight(Weight::Medium)
                    .align(crate::canvas::Align::Center)
                    .color(palette::TEXT),
            );
            y += ROW_H;
            c.text(
                "Pick a place by hand on the island's Prayer page.",
                Rect::new(content_x(), y + 4.0, content_w(), 20.0),
                &TextStyle::footnote().color(palette::TEXT_FAINT),
            );
        }
        Section::Focus => {
            let mut y = CONTENT_Y;
            for (label, minutes) in [
                ("Focus", settings.pomodoro.focus_min),
                ("Short break", settings.pomodoro.short_break_min),
                ("Long break", settings.pomodoro.long_break_min),
            ] {
                let row = row_rect(y);
                title(c, row, label);
                let (minus, value, plus) = stepper_rects(row);
                step_button(c, minus, "-");
                c.fill_rrect(value, 8.0, palette::SURFACE);
                c.text_centered(
                    &format!("{minutes} min"),
                    value,
                    &TextStyle::body()
                        .tabular(true)
                        .align(crate::canvas::Align::Center)
                        .color(palette::TEXT),
                );
                step_button(c, plus, "+");
                y += ROW_H;
            }
            let row = row_rect(y);
            title(c, row, "Long break every");
            let (minus, value, plus) = stepper_rects(row);
            step_button(c, minus, "-");
            c.fill_rrect(value, 8.0, palette::SURFACE);
            c.text_centered(
                &format!("{}", settings.pomodoro.long_every),
                value,
                &TextStyle::body()
                    .tabular(true)
                    .align(crate::canvas::Align::Center)
                    .color(palette::TEXT),
            );
            step_button(c, plus, "+");
            y += ROW_H;
            settings_page::switch_row(
                c,
                row_rect(y),
                "Start breaks automatically",
                settings.pomodoro.auto_start_breaks,
            );
            y += ROW_H;
            settings_page::switch_row(
                c,
                row_rect(y),
                "Start focus automatically",
                settings.pomodoro.auto_start_focus,
            );
            y += ROW_H;
            settings_page::switch_row(c, row_rect(y), "Sounds", settings.sounds);
        }
        Section::Popups => {
            // The reference's three switches, over its group caption
            // (`settings_window.rs:520-527`) — this window has no caption row.
            let mut y = CONTENT_Y;
            for (label, on) in [
                ("Volume", settings.hud_volume),
                ("Charger and battery", settings.hud_power),
                ("Bluetooth", settings.hud_bluetooth),
            ] {
                settings_page::switch_row(c, row_rect(y), label, on);
                y += ROW_H;
            }
        }
        Section::Fan => {
            let row = row_rect(CONTENT_Y);
            title(c, row, "Fan profile");
            match fan.filter(|state| state.available) {
                Some(state) => {
                    let names = ["Auto", "Silent", "Balanced", "Cool", "Max"];
                    let active = fan::PRESETS
                        .iter()
                        .position(|preset| *preset == state.preset)
                        .unwrap_or(0);
                    settings_page::picker(c, picker_rect(row), &names, active);
                    if state.error {
                        c.text(
                            "Fan helper failed",
                            row_rect(CONTENT_Y + ROW_H),
                            &TextStyle::footnote().color(palette::TEXT_FAINT),
                        );
                    }
                }
                None => c.text(
                    "Fan helper not found",
                    picker_rect(row),
                    &TextStyle::footnote().color(palette::TEXT_FAINT),
                ),
            }
        }
        Section::About => {
            let version = env!("CARGO_PKG_VERSION");
            let mut y = CONTENT_Y;
            for (label, value) in [
                ("Version", version),
                ("Licence", "MIT"),
                ("From", "Oyenya Studio's Diorama and icons (MIT)"),
            ] {
                let row = row_rect(y);
                title(c, row, label);
                c.text_centered(
                    value,
                    Rect::new(row.right() - PICKER_W, row.y, PICKER_W, row.h),
                    &TextStyle::body().color(palette::TEXT_DIM),
                );
                y += ROW_H;
            }
        }
    }
}

fn title(c: &mut impl Canvas, row: Rect, label: &str) {
    c.text_centered(
        label,
        Rect::new(row.x, row.y, row.w - PICKER_W - 20.0, row.h),
        &TextStyle::body().color(palette::TEXT),
    );
}

fn step_button(c: &mut impl Canvas, r: Rect, glyph: &str) {
    c.fill_rrect(r, 8.0, palette::SURFACE);
    c.text_centered(
        glyph,
        r,
        &TextStyle::body()
            .weight(Weight::Semibold)
            .align(crate::canvas::Align::Center)
            .color(palette::TEXT),
    );
}

// ------------------------------------------------------------------ hit

pub fn hit(
    settings: &Settings,
    section: Section,
    at: Point,
    fan: Option<&FanState>,
    prayer_on: bool,
) -> Option<Control> {
    for (i, item) in Section::ALL
        .iter()
        .filter(|item| item.shown(prayer_on))
        .enumerate()
    {
        if nav_rect(i).contains(at) {
            return Some(Control::Section(*item));
        }
    }
    let section = if section.shown(prayer_on) {
        section
    } else {
        Section::Addons
    };
    match section {
        Section::Appearance => {
            let mut y = CONTENT_Y;
            if let Some(i) =
                settings_page::segment_at(picker_rect(row_rect(y)), settings_page::THEMES.len(), at)
            {
                return Some(Control::Setting(IslandControl::Theme(
                    settings_page::THEMES[i],
                )));
            }
            y += ROW_H;
            let idles = IdleStyle::looks(settings.theme);
            if let Some(i) = settings_page::segment_at(picker_rect(row_rect(y)), idles.len(), at) {
                return Some(Control::Setting(IslandControl::IdleStyle(idles[i])));
            }
            y += ROW_H;
            if settings_page::switch_hit(row_rect(y), at) {
                return Some(Control::Setting(IslandControl::Use24h(!settings.use_24h)));
            }
        }
        Section::Island => {
            let mut y = CONTENT_Y;
            if let Some(i) =
                settings_page::segment_at(picker_rect(row_rect(y)), settings_page::OPENS.len(), at)
            {
                return Some(Control::Setting(IslandControl::HoverDelay(
                    settings_page::OPENS[i].0,
                )));
            }
            y += ROW_H;
            if let Some(i) =
                settings_page::segment_at(picker_rect(row_rect(y)), settings_page::CLOSES.len(), at)
            {
                return Some(Control::Setting(IslandControl::CollapseDelay(
                    settings_page::CLOSES[i].0,
                )));
            }
            y += ROW_H;
            let (minus, _, plus) = stepper_rects(row_rect(y));
            if minus.contains(at) {
                return Some(Control::Setting(IslandControl::Width(-20)));
            }
            if plus.contains(at) {
                return Some(Control::Setting(IslandControl::Width(20)));
            }
            y += ROW_H;
            let (minus, _, plus) = stepper_rects(row_rect(y));
            if minus.contains(at) {
                return Some(Control::Setting(IslandControl::LyricsOffset(-100)));
            }
            if plus.contains(at) {
                return Some(Control::Setting(IslandControl::LyricsOffset(100)));
            }
            y += ROW_H;
            if settings_page::switch_hit(row_rect(y), at) {
                return Some(Control::Setting(IslandControl::SystemHistory(
                    !settings.system_history,
                )));
            }
        }
        Section::Addons => {
            if settings_page::switch_hit(row_rect(CONTENT_Y), at) {
                return Some(Control::Setting(IslandControl::AddonSholat(
                    !settings.addon_on("sholat"),
                )));
            }
            if settings_page::switch_hit(row_rect(CONTENT_Y + ROW_H), at) {
                return Some(Control::Setting(IslandControl::AddonMarkets(
                    !settings.addon_on("markets"),
                )));
            }
        }
        Section::Prayer => {
            let mut y = CONTENT_Y;
            if let Some(i) =
                settings_page::segment_at(picker_rect(row_rect(y)), PRAYER_FOLLOWS.len(), at)
            {
                return Some(Control::Setting(IslandControl::PrayerFollow(
                    prayer::follow_at(i),
                )));
            }
            y += ROW_H;
            if let Some(i) =
                settings_page::segment_at(picker_rect(row_rect(y)), PRAYER_SOUNDS.len(), at)
            {
                return Some(Control::Setting(IslandControl::PrayerSound(
                    prayer::sound_at(i),
                )));
            }
            y += ROW_H;
            if settings_page::switch_hit(row_rect(y), at) {
                return Some(Control::Setting(IslandControl::PrayerPause(
                    !settings.prayer.pause_music,
                )));
            }
            y += ROW_H;
            let (minus, _, plus) = stepper_rects(row_rect(y));
            if minus.contains(at) {
                return Some(Control::Setting(IslandControl::PrayerCountdown(-1)));
            }
            if plus.contains(at) {
                return Some(Control::Setting(IslandControl::PrayerCountdown(1)));
            }
            y += ROW_H;
            if action_rect(row_rect(y)).contains(at) {
                return Some(Control::Setting(IslandControl::ReadQuran));
            }
        }
        Section::Focus => {
            let mut y = CONTENT_Y;
            for (minus, plus) in [
                (IslandControl::FocusMin(-1), IslandControl::FocusMin(1)),
                (IslandControl::ShortBreak(-1), IslandControl::ShortBreak(1)),
                (IslandControl::LongBreak(-1), IslandControl::LongBreak(1)),
                (IslandControl::LongEvery(-1), IslandControl::LongEvery(1)),
            ] {
                let (m, _, p) = stepper_rects(row_rect(y));
                if m.contains(at) {
                    return Some(Control::Setting(minus));
                }
                if p.contains(at) {
                    return Some(Control::Setting(plus));
                }
                y += ROW_H;
            }
            if settings_page::switch_hit(row_rect(y), at) {
                return Some(Control::Setting(IslandControl::AutoBreaks(
                    !settings.pomodoro.auto_start_breaks,
                )));
            }
            y += ROW_H;
            if settings_page::switch_hit(row_rect(y), at) {
                return Some(Control::Setting(IslandControl::AutoFocus(
                    !settings.pomodoro.auto_start_focus,
                )));
            }
            y += ROW_H;
            if settings_page::switch_hit(row_rect(y), at) {
                return Some(Control::Setting(IslandControl::Sounds(!settings.sounds)));
            }
        }
        Section::Popups => {
            let mut y = CONTENT_Y;
            if settings_page::switch_hit(row_rect(y), at) {
                return Some(Control::Setting(IslandControl::HudVolume(
                    !settings.hud_volume,
                )));
            }
            y += ROW_H;
            if settings_page::switch_hit(row_rect(y), at) {
                return Some(Control::Setting(IslandControl::HudPower(
                    !settings.hud_power,
                )));
            }
            y += ROW_H;
            if settings_page::switch_hit(row_rect(y), at) {
                return Some(Control::Setting(IslandControl::HudBluetooth(
                    !settings.hud_bluetooth,
                )));
            }
        }
        Section::Fan => {
            if fan.is_some_and(|state| state.available) {
                let i = settings_page::segment_at(picker_rect(row_rect(CONTENT_Y)), 5, at)?;
                return Some(Control::Fan(fan::PRESETS[i]));
            }
        }
        Section::About => {}
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The window without a fan helper, for the sections that do not need one.
    fn hit(settings: &Settings, section: Section, at: Point) -> Option<Control> {
        super::hit(settings, section, at, None, false)
    }

    #[test]
    fn the_nav_rows_pick_their_sections() {
        let settings = Settings::default();
        for (i, item) in Section::ALL
            .iter()
            .filter(|item| item.shown(false))
            .enumerate()
        {
            assert_eq!(
                hit(&settings, Section::Appearance, nav_rect(i).center()),
                Some(Control::Section(*item))
            );
        }
        assert!(!Section::Prayer.shown(false));
        let all: Vec<Section> = Section::ALL
            .iter()
            .copied()
            .filter(|item| item.shown(true))
            .collect();
        let i = all
            .iter()
            .position(|item| *item == Section::Prayer)
            .unwrap();
        assert_eq!(
            super::hit(
                &settings,
                Section::Appearance,
                nav_rect(i).center(),
                None,
                true
            ),
            Some(Control::Section(Section::Prayer))
        );
    }

    #[test]
    fn the_appearance_rows_hit_their_controls() {
        let settings = Settings::default();
        let theme = picker_rect(row_rect(CONTENT_Y));
        assert_eq!(
            hit(
                &settings,
                Section::Appearance,
                settings_page::segment(theme, settings_page::THEMES.len(), 1).center()
            ),
            Some(Control::Setting(IslandControl::Theme(Theme::Pill)))
        );
        let idle = picker_rect(row_rect(CONTENT_Y + ROW_H));
        assert_eq!(
            hit(
                &settings,
                Section::Appearance,
                settings_page::segment(idle, 3, 2).center()
            ),
            Some(Control::Setting(IslandControl::IdleStyle(
                IdleStyle::Hidden
            )))
        );
        let switch = settings_page::switch_rect(row_rect(CONTENT_Y + 2.0 * ROW_H));
        assert_eq!(
            hit(&settings, Section::Appearance, switch.center()),
            Some(Control::Setting(IslandControl::Use24h(!settings.use_24h)))
        );
    }

    #[test]
    fn the_island_width_steps_both_ways() {
        let settings = Settings::default();
        let row = row_rect(CONTENT_Y + 2.0 * ROW_H);
        let (minus, _, plus) = stepper_rects(row);
        assert_eq!(
            hit(&settings, Section::Island, minus.center()),
            Some(Control::Setting(IslandControl::Width(-20)))
        );
        assert_eq!(
            hit(&settings, Section::Island, plus.center()),
            Some(Control::Setting(IslandControl::Width(20)))
        );
    }

    #[test]
    fn the_popup_switches_hit_their_settings() {
        let settings = Settings::default();
        for (row, expected) in [
            (0.0, IslandControl::HudVolume(!settings.hud_volume)),
            (ROW_H, IslandControl::HudPower(!settings.hud_power)),
            (
                2.0 * ROW_H,
                IslandControl::HudBluetooth(!settings.hud_bluetooth),
            ),
        ] {
            let switch = settings_page::switch_rect(row_rect(CONTENT_Y + row));
            assert_eq!(
                hit(&settings, Section::Popups, switch.center()),
                Some(Control::Setting(expected))
            );
        }
    }

    #[test]
    fn the_fan_presets_hit_the_helper() {
        let settings = Settings::default();
        let state = FanState {
            available: true,
            preset: "auto".into(),
            auto: true,
            error: false,
        };
        let segments = picker_rect(row_rect(CONTENT_Y));
        for (i, preset) in fan::PRESETS.iter().enumerate() {
            let seg = settings_page::segment(segments, fan::PRESETS.len(), i);
            assert_eq!(
                super::hit(&settings, Section::Fan, seg.center(), Some(&state), false),
                Some(Control::Fan(preset))
            );
        }
        let off = FanState {
            available: false,
            ..state
        };
        let seg = settings_page::segment(segments, fan::PRESETS.len(), 2);
        assert_eq!(
            super::hit(&settings, Section::Fan, seg.center(), Some(&off), false),
            None
        );
    }

    #[test]
    fn the_prayer_and_addon_rows_hit_their_controls() {
        let mut settings = Settings::default();
        let switch = settings_page::switch_rect(row_rect(CONTENT_Y));
        assert_eq!(
            hit(&settings, Section::Addons, switch.center()),
            Some(Control::Setting(IslandControl::AddonSholat(true)))
        );
        let markets = settings_page::switch_rect(row_rect(CONTENT_Y + ROW_H));
        assert_eq!(
            hit(&settings, Section::Addons, markets.center()),
            Some(Control::Setting(IslandControl::AddonMarkets(true)))
        );
        settings.set_addon("sholat", true);
        let follow = picker_rect(row_rect(CONTENT_Y));
        assert_eq!(
            super::hit(
                &settings,
                Section::Prayer,
                settings_page::segment(follow, PRAYER_FOLLOWS.len(), 1).center(),
                None,
                true
            ),
            Some(Control::Setting(IslandControl::PrayerFollow(
                prayer::follow_at(1)
            )))
        );
        let sound = picker_rect(row_rect(CONTENT_Y + ROW_H));
        assert_eq!(
            super::hit(
                &settings,
                Section::Prayer,
                settings_page::segment(sound, PRAYER_SOUNDS.len(), 0).center(),
                None,
                true
            ),
            Some(Control::Setting(IslandControl::PrayerSound(
                prayer::sound_at(0)
            )))
        );
        let pause = settings_page::switch_rect(row_rect(CONTENT_Y + 2.0 * ROW_H));
        assert_eq!(
            super::hit(&settings, Section::Prayer, pause.center(), None, true),
            Some(Control::Setting(IslandControl::PrayerPause(
                !settings.prayer.pause_music
            )))
        );
        let (minus, _, plus) = stepper_rects(row_rect(CONTENT_Y + 3.0 * ROW_H));
        assert_eq!(
            super::hit(&settings, Section::Prayer, minus.center(), None, true),
            Some(Control::Setting(IslandControl::PrayerCountdown(-1)))
        );
        assert_eq!(
            super::hit(&settings, Section::Prayer, plus.center(), None, true),
            Some(Control::Setting(IslandControl::PrayerCountdown(1)))
        );
        let read = action_rect(row_rect(CONTENT_Y + 4.0 * ROW_H));
        assert_eq!(
            super::hit(&settings, Section::Prayer, read.center(), None, true),
            Some(Control::Setting(IslandControl::ReadQuran))
        );
    }

    #[test]
    fn a_click_between_rows_hits_nothing() {
        let settings = Settings::default();
        let between = Point::new(content_x() + content_w() / 2.0, CONTENT_Y + ROW_H - 2.0);
        assert_eq!(hit(&settings, Section::About, between), None);
    }
}
