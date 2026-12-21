//! One notification from the desktop's notification bus, as the island
//! shows it. No D-Bus detail lives here.

use crate::geom::Color;

/// The chat apps' own colours, for the notice's disc (the reference's three).
pub const WHATSAPP: Color = Color::rgb(0x25, 0xD3, 0x66);
pub const TELEGRAM: Color = Color::rgb(0x2A, 0xAB, 0xEE);
pub const PHONE_LINK: Color = Color::rgb(0x00, 0x78, 0xD4);

/// What the daemon reports; the app adds the deadline and the words to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    /// The replacement id the sender got from `Notify`.
    pub id: u32,
    /// The app that sent it (`app_name`), when it named one.
    pub app: String,
    /// The sender's `desktop-entry`, else its name (the icon's key).
    pub app_id: String,
    pub summary: String,
    pub body: String,
    /// 0 low, 1 normal, 2 critical (`hints["urgency"]`).
    pub urgency: u8,
    /// The sender's `desktop-entry`, when it named one ("Open" in the app).
    pub launch: Option<String>,
    /// How many notices this app showed in the grouping window, this one
    /// included (1 when it came alone). The island shows the newest; the
    /// badge counts the stack.
    pub count: u32,
}

impl Notice {
    /// The line a notice leads with when it has no second line of its own.
    pub fn title(&self) -> &str {
        let summary = self.summary.trim();
        if summary.is_empty() {
            self.app.trim()
        } else {
            summary
        }
    }

    /// The dim line under the title: the words, else the app.
    pub fn subtitle(&self) -> &str {
        let body = self.body.trim();
        if body.is_empty() {
            self.app.trim()
        } else {
            body
        }
    }
}

/// The notice's colour for a chat app (None: the island's own colour).
pub fn app_color(app_id: &str, app: &str) -> Option<Color> {
    let id = app_id.to_ascii_lowercase();
    let name = app.to_lowercase();
    if id.contains("whatsapp") || name.contains("whatsapp") {
        Some(WHATSAPP)
    } else if id.contains("telegram") || name.contains("telegram") {
        Some(TELEGRAM)
    } else if id.contains("yourphone") || name.contains("phone link") {
        Some(PHONE_LINK)
    } else {
        None
    }
}

/// What a notice says: who it's from and the message. The app itself is
/// named by the icon at the left, as iOS does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Said {
    pub title: String,
    pub subtitle: String,
    /// The chat app's own colour, decided once here rather than every frame.
    pub color: Option<Color>,
}

/// The glyph a notice falls back to when the app has no icon of its own
/// (`appicon`): a shape chosen from what the app is, never its initial.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Glyph {
    Chat,
    Browser,
    Music,
    Camera,
    Terminal,
    Mail,
    Download,
    Game,
    Calendar,
    System,
    /// The Focus timer's phase ended (a break starts).
    Timer,
    /// The Focus timer's phase ended (back to focus).
    Coffee,
    /// A prayer's time came.
    Moon,
    App,
}

impl Notice {
    /// The fallback glyph for this notice. The app's own name and id decide
    /// most of it; a screenshot or a download also reads from the words,
    /// because those senders (a screen capture tool, `notify-send`) often
    /// name no app at all.
    pub fn glyph(&self) -> Glyph {
        let app = format!("{} {}", self.app_id, self.app).to_ascii_lowercase();
        let all = format!("{app} {}", self.summary).to_ascii_lowercase();
        let has = |hay: &str, words: &[&str]| words.iter().any(|w| hay.contains(w));
        if has(
            &app,
            &[
                "whatsapp",
                "telegram",
                "discord",
                "signal",
                "slack",
                "element",
                "matrix",
                "messenger",
                "chat",
                "sms",
                "imessage",
                "wechat",
            ],
        ) {
            Glyph::Chat
        } else if has(
            &app,
            &[
                "firefox",
                "chrome",
                "chromium",
                "zen",
                "brave",
                "opera",
                "vivaldi",
                "safari",
                "librewolf",
                "browser",
            ],
        ) {
            Glyph::Browser
        } else if has(
            &app,
            &[
                "spotify",
                "music",
                "cider",
                "rhythmbox",
                "lollypop",
                "audacious",
            ],
        ) {
            Glyph::Music
        } else if has(
            &app,
            &[
                "terminal",
                "kitty",
                "alacritty",
                "konsole",
                "wezterm",
                "tmux",
            ],
        ) {
            Glyph::Terminal
        } else if has(
            &app,
            &[
                "mail",
                "thunderbird",
                "evolution",
                "gmail",
                "outlook",
                "inbox",
            ],
        ) {
            Glyph::Mail
        } else if has(&app, &["steam", "lutris", "heroic", "game"]) {
            Glyph::Game
        } else if has(&app, &["calendar", "reminder", "agenda"]) {
            Glyph::Calendar
        } else if has(
            &all,
            &[
                "screenshot",
                "screen capture",
                "screen-capture",
                "camera",
                "photo",
            ],
        ) {
            Glyph::Camera
        } else if has(
            &all,
            &["download", "torrent", "transmission", "qbittorrent"],
        ) {
            Glyph::Download
        } else if has(
            &app,
            &[
                "update",
                "software",
                "package",
                "battery",
                "power",
                "network",
                "bluetooth",
                "volume",
                "wifi",
                "system",
            ],
        ) {
            Glyph::System
        } else if has(&app, &["break"]) {
            Glyph::Coffee
        } else if has(&app, &["prayer", "sholat", "adzan"]) {
            Glyph::Moon
        } else if has(&app, &["focus", "pomodoro"]) {
            Glyph::Timer
        } else {
            Glyph::App
        }
    }
}

/// The notice for `notice`: who it's from and the message. None for a
/// notification with no words.
///
/// One line is the message itself: the app's name is the title then. Two
/// lines: the first is who it's from, the second the message
/// (`notifications.rs:140-173`).
pub fn compose(notice: &Notice) -> Option<Said> {
    let summary = notice.summary.trim();
    let body = notice.body.trim();
    let app = match notice.app.trim() {
        "" => "An app",
        name => name,
    };
    let (from, message) = if summary.is_empty() && body.is_empty() {
        return None;
    } else if body.is_empty() {
        (None, summary)
    } else {
        (Some(summary), body)
    };
    let color = app_color(&notice.app_id, &notice.app);
    Some(match from {
        Some(from) => Said {
            title: from.to_string(),
            subtitle: message.to_string(),
            color,
        },
        None => Said {
            title: app.to_string(),
            subtitle: message.to_string(),
            color,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notice(summary: &str, body: &str) -> Notice {
        Notice {
            id: 1,
            app: "App".into(),
            app_id: "app".into(),
            summary: summary.into(),
            body: body.into(),
            urgency: 1,
            launch: None,
            count: 1,
        }
    }
    #[test]
    fn a_notice_reads_its_fallback_glyph_from_what_it_is() {
        let mut n = notice("Screenshot captured", "You can paste the image");
        n.app = "notify-send".into();
        n.app_id = "notify-send".into();
        assert_eq!(n.glyph(), Glyph::Camera);

        n = notice("Ani", "halo");
        n.app = "Telegram".into();
        n.app_id = "org.telegram.desktop".into();
        assert_eq!(n.glyph(), Glyph::Chat);

        n = notice("Playing", "");
        n.app = "Spotify".into();
        assert_eq!(n.glyph(), Glyph::Music);

        n = notice("Update ready", "");
        n.app = "System".into();
        assert_eq!(n.glyph(), Glyph::System);

        n = notice("It's time for Ashar", "");
        n.app = "Prayer".into();
        n.app_id = "notch.prayer".into();
        assert_eq!(n.glyph(), Glyph::Moon);

        n = notice("Hello", "");
        n.app = "Something".into();
        n.app_id = "something".into();
        assert_eq!(n.glyph(), Glyph::App);
    }

    #[test]
    fn the_lines_fall_back_to_the_app() {
        assert_eq!(notice("Hi", "there").title(), "Hi");
        assert_eq!(notice("Hi", "there").subtitle(), "there");
        assert_eq!(notice("", "there").title(), "App");
        assert_eq!(notice("Hi", "").subtitle(), "App");
        assert_eq!(notice("  ", " x ").title(), "App");
    }

    #[test]
    fn a_message_shows_who_and_what() {
        let said = compose(&notice("Mom", "Dinner at 7 tonight?")).unwrap();
        assert_eq!(
            said,
            Said {
                title: "Mom".into(),
                subtitle: "Dinner at 7 tonight?".into(),
                color: None
            }
        );
        // One line is the message; the app names it.
        let said = compose(&notice("3 new messages", "")).unwrap();
        assert_eq!(
            (said.title.as_str(), said.subtitle.as_str()),
            ("App", "3 new messages")
        );
    }

    #[test]
    fn no_words_no_notice() {
        assert_eq!(compose(&notice("  ", " ")), None);
        let mut named = notice("", "");
        named.app.clear();
        assert_eq!(compose(&notice("Hi", "")).unwrap().title, "App");
        assert_eq!(compose(&named), None);
    }

    #[test]
    fn chat_apps_get_their_own_colour() {
        assert_eq!(app_color("WhatsApp", ""), Some(WHATSAPP));
        assert_eq!(
            app_color("org.telegram.desktop", "Telegram Desktop"),
            Some(TELEGRAM)
        );
        assert_eq!(app_color("", "Phone Link"), Some(PHONE_LINK));
        assert_eq!(app_color("firefox", "Firefox"), None);
    }
}
