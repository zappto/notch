//! The settings the island keeps between runs: theme, the clock's shape, the
//! hover delays and the card's width.
//!
//! Plain `key = value` lines, no dependency (the reference uses JSON; this
//! build stays self-contained). The parser is tolerant: an unknown key is
//! kept and written back, a bad value falls back to that field's default, and
//! [`Settings::sanitized`] clamps what it reads (`settings.rs:365-410`).

use crate::themes::Theme;
use notch_core::pomodoro::PomodoroConfig;
pub use notch_core::prayer::PrayerFollow;
use std::collections::BTreeMap;

pub const SETTINGS_VERSION: u32 = 1;

/// What the resting island shows (`settings.rs:20-29`). Eyes/Status need
/// features this build does not have yet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IdleStyle {
    #[default]
    Clock,
    /// A small blank capsule.
    Minimal,
    /// An invisible strip at the top edge that still takes the pointer.
    Hidden,
    /// Pill's status bar: volume, date and time, battery (`pill/status.rs`).
    Status,
}

impl IdleStyle {
    pub fn name(self) -> &'static str {
        match self {
            IdleStyle::Clock => "clock",
            IdleStyle::Minimal => "minimal",
            IdleStyle::Hidden => "hidden",
            IdleStyle::Status => "status",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            IdleStyle::Clock => "Clock",
            IdleStyle::Minimal => "Minimal",
            IdleStyle::Hidden => "Hidden",
            IdleStyle::Status => "Status",
        }
    }

    /// The looks a theme offers in its picker (`pill/status.rs:64-73`):
    /// Status is Pill's own; the other themes draw the clock for it.
    pub fn looks(theme: Theme) -> &'static [IdleStyle] {
        const PILL: [IdleStyle; 4] = [
            IdleStyle::Clock,
            IdleStyle::Minimal,
            IdleStyle::Hidden,
            IdleStyle::Status,
        ];
        const OTHERS: [IdleStyle; 3] = [IdleStyle::Clock, IdleStyle::Minimal, IdleStyle::Hidden];
        if theme == Theme::Pill {
            &PILL
        } else {
            &OTHERS
        }
    }

    /// The look `theme` actually draws for this style (`pill/status.rs:76-84`).
    pub fn shown(self, theme: Theme) -> IdleStyle {
        if self == IdleStyle::Status && theme != Theme::Pill {
            IdleStyle::Clock
        } else {
            self
        }
    }

    pub fn from_name(name: &str) -> Option<IdleStyle> {
        match name.trim().to_ascii_lowercase().as_str() {
            "clock" => Some(IdleStyle::Clock),
            "minimal" => Some(IdleStyle::Minimal),
            "hidden" => Some(IdleStyle::Hidden),
            "status" => Some(IdleStyle::Status),
            _ => None,
        }
    }
}

/// What plays when a prayer's time comes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PrayerSound {
    Adzan,
    #[default]
    Tone,
    Silent,
}

impl PrayerSound {
    pub fn name(self) -> &'static str {
        match self {
            PrayerSound::Adzan => "adzan",
            PrayerSound::Tone => "tone",
            PrayerSound::Silent => "silent",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "adzan" => Some(PrayerSound::Adzan),
            "tone" => Some(PrayerSound::Tone),
            "silent" => Some(PrayerSound::Silent),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PrayerSettings {
    /// Stable id in the add-on's place list, or `w:` for a world city.
    pub place: Option<String>,
    /// A picked world city kept as a single-line snapshot (name/lat/lng/tz).
    pub world_place: Option<String>,
    /// Let the system location pick the place when available; manual pick
    /// turns this off.
    pub follow_location: bool,
    pub sound: PrayerSound,
    /// Minutes before each prayer the island counts down (0 = no countdown).
    pub remind_before_min: u32,
    pub pause_music: bool,
    pub follow: PrayerFollow,
}

impl Default for PrayerSettings {
    fn default() -> Self {
        Self {
            place: None,
            world_place: None,
            follow_location: true,
            sound: PrayerSound::Tone,
            remind_before_min: 10,
            pause_music: true,
            follow: PrayerFollow::Kemenag,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub version: u32,
    pub theme: Theme,
    pub idle_style: IdleStyle,
    pub use_24h: bool,
    /// Delay before hover expands the island (`settings.rs:72-73`).
    pub hover_delay_ms: u32,
    /// Grace after the pointer leaves; 0 closes on the next frame.
    pub collapse_delay_ms: u32,
    /// The open card's width (`settings.rs:77-78`).
    pub expanded_width: f32,
    /// Keep the System page's minute going while the card is closed
    /// (`settings.rs:117-118`).
    pub system_history: bool,
    /// Show synced lyrics in the player's page and pill.
    pub lyrics: bool,
    /// Shift every lyric line earlier (+) or later (−), in milliseconds
    /// (`settings.rs:97`, Settings → Timing). Fine-tuning, never a sync button.
    pub lyrics_offset_ms: i32,
    /// Try YouTube Music when the timed sources have no lyrics (plain text).
    pub lyrics_youtube: bool,
    /// A pronunciation line under Japanese kana and Korean lyrics
    /// (`notch_core::romanize`); kanji waits for the readings add-on.
    pub lyrics_romanize: bool,
    /// Hide the island while the focused window is fullscreen.
    pub hide_in_fullscreen: bool,
    /// A soft system sound when a Focus phase ends.
    pub sounds: bool,
    /// The Focus page's lengths and auto-start switches.
    pub pomodoro: PomodoroConfig,
    /// Prayer times settings (the `sholat` add-on).
    pub prayer: PrayerSettings,
    /// Add-on choices by id (`sholat`, later the rest of Q11).
    pub addons: BTreeMap<String, bool>,
    /// Be the desktop's notification server when no other one owns the bus.
    pub notifications: bool,
    /// The volume, power and Bluetooth pop-ups (`settings.rs:98-100`).
    pub hud_volume: bool,
    pub hud_power: bool,
    pub hud_bluetooth: bool,
    /// The Tray page's order, by item id; unknown items keep the host's order.
    pub tray_order: Vec<String>,
    /// Keys this build does not know, kept so a newer version's choices
    /// survive a save (`settings.rs:105-110`).
    extra: Vec<(String, String)>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: SETTINGS_VERSION,
            theme: Theme::Classic,
            idle_style: IdleStyle::Clock,
            use_24h: true,
            hover_delay_ms: 220,
            collapse_delay_ms: 100,
            expanded_width: 620.0,
            system_history: true,
            lyrics: true,
            lyrics_offset_ms: 0,
            lyrics_youtube: true,
            lyrics_romanize: false,
            hide_in_fullscreen: false,
            sounds: true,
            pomodoro: PomodoroConfig::default(),
            prayer: PrayerSettings::default(),
            addons: BTreeMap::new(),
            notifications: true,
            hud_volume: true,
            hud_power: true,
            hud_bluetooth: true,
            tray_order: Vec::new(),
            extra: Vec::new(),
        }
    }
}

impl Settings {
    /// The defaults with another theme (tests and the platform's old call).
    pub fn with_theme(theme: Theme) -> Settings {
        Settings {
            theme,
            ..Settings::default()
        }
    }

    /// Read the `key = value` text. Never fails: a line it cannot use leaves
    /// that field at its default, and unknown keys are kept for the next save.
    pub fn parse(text: &str) -> Settings {
        let mut out = Settings::default();
        let mut extra = Vec::new();

        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let (key, value) = (key.trim(), value.trim());
            match key {
                "version" => {
                    if let Ok(v) = value.parse() {
                        out.version = v;
                    }
                }
                "theme" => {
                    if let Some(theme) = Theme::from_name(value) {
                        out.theme = theme;
                    }
                }
                "idle_style" => {
                    if let Some(style) = IdleStyle::from_name(value) {
                        out.idle_style = style;
                    }
                }
                "use_24h" => {
                    if let Ok(v) = value.parse() {
                        out.use_24h = v;
                    }
                }
                "system_history" => {
                    if let Ok(v) = value.parse() {
                        out.system_history = v;
                    }
                }
                "lyrics" => {
                    if let Ok(v) = value.parse() {
                        out.lyrics = v;
                    }
                }
                "lyrics_offset_ms" => {
                    if let Ok(v) = value.parse() {
                        out.lyrics_offset_ms = v;
                    }
                }
                "lyrics_youtube" => {
                    if let Ok(v) = value.parse() {
                        out.lyrics_youtube = v;
                    }
                }
                "lyrics_romanize" => {
                    if let Ok(v) = value.parse() {
                        out.lyrics_romanize = v;
                    }
                }
                "hide_in_fullscreen" => {
                    if let Ok(v) = value.parse() {
                        out.hide_in_fullscreen = v;
                    }
                }
                "sounds" => {
                    if let Ok(v) = value.parse() {
                        out.sounds = v;
                    }
                }
                "focus_min" => {
                    if let Ok(v) = value.parse() {
                        out.pomodoro.focus_min = v;
                    }
                }
                "short_break_min" => {
                    if let Ok(v) = value.parse() {
                        out.pomodoro.short_break_min = v;
                    }
                }
                "long_break_min" => {
                    if let Ok(v) = value.parse() {
                        out.pomodoro.long_break_min = v;
                    }
                }
                "long_every" => {
                    if let Ok(v) = value.parse() {
                        out.pomodoro.long_every = v;
                    }
                }
                "auto_start_breaks" => {
                    if let Ok(v) = value.parse() {
                        out.pomodoro.auto_start_breaks = v;
                    }
                }
                "auto_start_focus" => {
                    if let Ok(v) = value.parse() {
                        out.pomodoro.auto_start_focus = v;
                    }
                }
                "notifications" => {
                    if let Ok(v) = value.parse() {
                        out.notifications = v;
                    }
                }
                "hud_volume" => {
                    if let Ok(v) = value.parse() {
                        out.hud_volume = v;
                    }
                }
                "hud_power" => {
                    if let Ok(v) = value.parse() {
                        out.hud_power = v;
                    }
                }
                "hud_bluetooth" => {
                    if let Ok(v) = value.parse() {
                        out.hud_bluetooth = v;
                    }
                }
                "tray_order" => {
                    out.tray_order = value
                        .split(',')
                        .map(str::trim)
                        .filter(|id| !id.is_empty())
                        .take(64)
                        .map(String::from)
                        .collect();
                }
                "prayer_place" => {
                    out.prayer.place = (!value.is_empty()).then(|| value.to_string());
                }
                "prayer_world_place" => {
                    out.prayer.world_place = (!value.is_empty()).then(|| value.to_string());
                }
                "prayer_follow_location" => {
                    if let Ok(v) = value.parse() {
                        out.prayer.follow_location = v;
                    }
                }
                "prayer_sound" => {
                    if let Some(sound) = PrayerSound::from_name(value) {
                        out.prayer.sound = sound;
                    }
                }
                "prayer_remind_before_min" => {
                    if let Ok(v) = value.parse() {
                        out.prayer.remind_before_min = v;
                    }
                }
                "prayer_pause_music" => {
                    if let Ok(v) = value.parse() {
                        out.prayer.pause_music = v;
                    }
                }
                "prayer_follow" => match value.trim().to_ascii_lowercase().as_str() {
                    "kemenag" => out.prayer.follow = PrayerFollow::Kemenag,
                    "muhammadiyah" => out.prayer.follow = PrayerFollow::Muhammadiyah,
                    _ => {}
                },
                _ if key.starts_with("addon_") => {
                    if let Ok(v) = value.parse::<bool>() {
                        out.addons
                            .insert(key.trim_start_matches("addon_").to_string(), v);
                    }
                }
                "hover_delay_ms" => {
                    if let Ok(v) = value.parse() {
                        out.hover_delay_ms = v;
                    }
                }
                "collapse_delay_ms" => {
                    if let Ok(v) = value.parse() {
                        out.collapse_delay_ms = v;
                    }
                }
                "expanded_width" => {
                    if let Ok(v) = value.parse() {
                        out.expanded_width = v;
                    }
                }
                _ => extra.push((key.to_string(), value.to_string())),
            }
        }

        out.extra = extra;
        out.sanitized()
    }

    /// The file's text, the known keys in a stable order and the unknown ones
    /// after them.
    pub fn write(&self) -> String {
        let mut out = format!(
            "version = {}\ntheme = {}\nidle_style = {}\nuse_24h = {}\nsystem_history = {}\nlyrics = {}\nlyrics_offset_ms = {}\nlyrics_youtube = {}\nlyrics_romanize = {}\nhide_in_fullscreen = {}\nsounds = {}\nfocus_min = {}\nshort_break_min = {}\nlong_break_min = {}\nlong_every = {}\nauto_start_breaks = {}\nauto_start_focus = {}\nprayer_place = {}\nprayer_world_place = {}\nprayer_follow_location = {}\nprayer_sound = {}\nprayer_remind_before_min = {}\nprayer_pause_music = {}\nprayer_follow = {}\nnotifications = {}\nhud_volume = {}\nhud_power = {}\nhud_bluetooth = {}\nhover_delay_ms = {}\ncollapse_delay_ms = {}\nexpanded_width = {}\ntray_order = {}\n",
            self.version,
            self.theme.name(),
            self.idle_style.name(),
            self.use_24h,
            self.system_history,
            self.lyrics,
            self.lyrics_offset_ms,
            self.lyrics_youtube,
            self.lyrics_romanize,
            self.hide_in_fullscreen,
            self.sounds,
            self.pomodoro.focus_min,
            self.pomodoro.short_break_min,
            self.pomodoro.long_break_min,
            self.pomodoro.long_every,
            self.pomodoro.auto_start_breaks,
            self.pomodoro.auto_start_focus,
            self.prayer.place.as_deref().unwrap_or(""),
            self.prayer.world_place.as_deref().unwrap_or(""),
            self.prayer.follow_location,
            self.prayer.sound.name(),
            self.prayer.remind_before_min,
            self.prayer.pause_music,
            match self.prayer.follow {
                PrayerFollow::Kemenag => "kemenag",
                PrayerFollow::Muhammadiyah => "muhammadiyah",
            },
            self.notifications,
            self.hud_volume,
            self.hud_power,
            self.hud_bluetooth,
            self.hover_delay_ms,
            self.collapse_delay_ms,
            self.expanded_width,
            self.tray_order.join(","),
        );
        for (id, on) in &self.addons {
            out.push_str(&format!("addon_{id} = {on}\n"));
        }
        for (key, value) in &self.extra {
            out.push_str(&format!("{key} = {value}\n"));
        }
        out
    }

    /// Keep every field inside what the island can draw (`settings.rs:398-404`).
    pub fn sanitized(mut self) -> Settings {
        self.pomodoro = self.pomodoro.sanitized();
        self.version = self.version.max(SETTINGS_VERSION);
        self.lyrics_offset_ms = self.lyrics_offset_ms.clamp(-5000, 5000);
        if !self.expanded_width.is_finite() {
            self.expanded_width = 620.0;
        }
        self.expanded_width = self.expanded_width.clamp(480.0, 900.0);
        self.hover_delay_ms = self.hover_delay_ms.min(2000);
        self.collapse_delay_ms = self.collapse_delay_ms.min(5000);
        self.prayer.remind_before_min = self.prayer.remind_before_min.min(60);
        self
    }

    /// Seconds, as the hover state wants them.
    pub fn hover_delay_secs(&self) -> f64 {
        f64::from(self.hover_delay_ms) / 1000.0
    }

    pub fn collapse_delay_secs(&self) -> f64 {
        f64::from(self.collapse_delay_ms) / 1000.0
    }

    pub fn addon_on(&self, id: &str) -> bool {
        self.addons.get(id).copied().unwrap_or(false)
    }

    pub fn set_addon(&mut self, id: &str, on: bool) {
        self.addons.insert(id.to_string(), on);
    }

    /// Whether a key this build does not know is carried in the file.
    pub fn unknown_keys(&self) -> &[(String, String)] {
        &self.extra
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sounds_defaults_on_and_round_trips() {
        assert!(Settings::default().sounds);
        let settings = Settings::parse("sounds = false");
        assert!(!settings.sounds);
        assert!(!Settings::parse(&settings.write()).sounds);
    }

    #[test]
    fn the_tray_order_round_trips() {
        let settings = Settings {
            tray_order: vec!["spotify-client".into(), "nm-applet".into()],
            ..Settings::default()
        };
        let back = Settings::parse(&settings.write());
        assert_eq!(back.tray_order, settings.tray_order);
        assert_eq!(
            Settings::parse("tray_order = \n").tray_order,
            Vec::<String>::new()
        );
        assert_eq!(
            Settings::parse("tray_order = a, ,b\n").tray_order,
            vec!["a".to_string(), "b".to_string()]
        );
    }

    #[test]
    fn prayer_defaults_follow_location_with_a_tone_ten_minutes_before() {
        let p = Settings::default().prayer;
        assert_eq!(
            (
                p.place,
                p.follow_location,
                p.sound,
                p.remind_before_min,
                p.pause_music
            ),
            (None, true, PrayerSound::Tone, 10, true)
        );
        assert_eq!(p.follow, PrayerFollow::Kemenag);
        let s = Settings::parse(
            "prayer_place = jakarta\nprayer_follow_location = false\nprayer_sound = adzan\nprayer_remind_before_min = 600\nprayer_pause_music = false\nprayer_follow = muhammadiyah\n",
        );
        assert_eq!(s.prayer.place.as_deref(), Some("jakarta"));
        assert!(!s.prayer.follow_location);
        assert_eq!(s.prayer.sound, PrayerSound::Adzan);
        assert_eq!(s.prayer.remind_before_min, 60);
        assert!(!s.prayer.pause_music);
        assert_eq!(s.prayer.follow, PrayerFollow::Muhammadiyah);
        assert_eq!(Settings::parse(&s.write()).prayer, s.prayer);
    }

    #[test]
    fn a_world_place_snapshot_round_trips() {
        let snapshot = "v1\tEdinburgh\tScotland, United Kingdom\t55.95206\t-3.19648\tEurope/London\tmoonsighting\t0\t0\t-";
        let s = Settings::parse(&format!(
            "prayer_place = w:55.95206,-3.19648\nprayer_world_place = {snapshot}\n"
        ));
        assert_eq!(s.prayer.place.as_deref(), Some("w:55.95206,-3.19648"));
        assert_eq!(s.prayer.world_place.as_deref(), Some(snapshot));
        assert_eq!(Settings::parse(&s.write()).prayer, s.prayer);
    }

    #[test]
    fn addon_choices_round_trip() {
        let mut s = Settings::default();
        assert!(!s.addon_on("sholat"));
        s.set_addon("sholat", true);
        let back = Settings::parse(&s.write());
        assert!(back.addon_on("sholat"));
        assert!(!back.addon_on("other"));
    }

    #[test]
    fn the_defaults_are_the_references() {
        let s = Settings::default();
        assert_eq!(s.version, SETTINGS_VERSION);
        assert_eq!(s.theme, Theme::Classic);
        assert_eq!(s.idle_style, IdleStyle::Clock);
        assert!(s.use_24h && s.system_history);
        assert_eq!((s.hover_delay_ms, s.collapse_delay_ms), (220, 100));
        assert_eq!(s.expanded_width, 620.0);
    }

    #[test]
    fn a_file_round_trips() {
        let s = Settings {
            theme: Theme::Diorama,
            use_24h: false,
            hover_delay_ms: 300,
            collapse_delay_ms: 380,
            expanded_width: 700.0,
            ..Settings::default()
        };
        assert_eq!(Settings::parse(&s.write()), s);
    }

    #[test]
    fn a_bad_value_leaves_that_field_alone() {
        let text = "theme = nonsense\nuse_24h = maybe\nhover_delay_ms = x\nexpanded_width = NaN\n";
        let s = Settings::parse(text);
        assert_eq!(s.theme, Theme::Classic);
        assert_eq!(s.idle_style, IdleStyle::Clock);
        assert!(s.use_24h && s.system_history);
        assert_eq!(s.hover_delay_ms, 220);
        assert_eq!(s.expanded_width, 620.0, "non-finite falls back");
    }

    #[test]
    fn unknown_keys_are_kept_and_written_back() {
        let text = "theme = pill\nfuture_thing = 42\nother = hello world\n";
        let s = Settings::parse(text);
        assert_eq!(s.theme, Theme::Pill);
        assert_eq!(
            s.unknown_keys(),
            [
                ("future_thing".into(), "42".into()),
                ("other".into(), "hello world".into())
            ]
        );
        let again = Settings::parse(&s.write());
        assert_eq!(again, s);
    }

    #[test]
    fn the_bounds_are_clamped() {
        let s = Settings::parse(
            "expanded_width = 9999\nhover_delay_ms = 5000\ncollapse_delay_ms = 99999\n",
        );
        assert_eq!(s.expanded_width, 900.0);
        assert_eq!(s.hover_delay_ms, 2000);
        assert_eq!(s.collapse_delay_ms, 5000);

        let s = Settings::parse("expanded_width = 100\n");
        assert_eq!(s.expanded_width, 480.0);
    }

    #[test]
    fn comments_and_blank_lines_are_ignored() {
        let s = Settings::parse("# a comment\n\n   \ntheme = diorama\n");
        assert_eq!(s.theme, Theme::Diorama);
    }
}

#[cfg(test)]
mod offset_tests {
    use super::*;

    #[test]
    fn the_lyrics_offset_round_trips_and_clamps() {
        assert_eq!(
            Settings::parse("lyrics_offset_ms = 250\n").lyrics_offset_ms,
            250
        );
        assert_eq!(
            Settings::parse("lyrics_offset_ms = -9000\n").lyrics_offset_ms,
            -5000
        );
        let settings = Settings::parse("lyrics_offset_ms = 9000\n");
        assert!(settings.write().contains("lyrics_offset_ms = 5000"));
    }
}
