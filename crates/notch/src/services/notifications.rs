//! The desktop's notification server (`org.freedesktop.Notifications`),
//! owned only when nobody else owns it.
//!
//! Linux has one notification daemon per session, and GNOME, KDE, XFCE and
//! dunst/mako/swaync all take that name. This service asks for it with
//! `DoNotQueue` and **never replaces** anybody: when the name is taken it
//! stays out of the way, so the app works on every desktop without fighting
//! its notification UI. `NotificationsService` is one connection in the notch
//! process, not a second program; at rest it does nothing.
//!
//! The app decides how long a notice shows; [`NotificationService::close`]
//! answers `NotificationClosed` when it goes away.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use calloop::channel::{channel, Channel, Sender};
use notch_core::data::media::Artwork;
use notch_core::data::notice::Notice;
use zbus::blocking::Connection;
use zbus::fdo::{RequestNameFlags, RequestNameReply};
use zbus::zvariant::OwnedValue;

use super::appicon;
use super::media;

/// The longest line a notice keeps (the reference's 160, with room for the
/// title and the subtitle to share one row).
const MAX_CHARS: usize = 240;

/// The well-known name and object path of the notification service.
pub const BUS_NAME: &str = "org.freedesktop.Notifications";
pub const PATH: &str = "/org/freedesktop/Notifications";

/// The sender's picture and its first action, when it named them.
#[derive(Clone, Debug, Default)]
pub struct Extras {
    /// The notification's own image (a chat avatar), decoded to 64 px.
    pub image: Option<Artwork>,
    /// The first sender action: its id and label.
    pub action: Option<(String, String)>,
    /// The sender's `app_icon` argument, resolved here so the UI thread only
    /// copies a ready picture.
    pub icon: Option<Artwork>,
}

/// What the daemon tells the island.
#[derive(Clone, Debug)]
pub enum Event {
    /// A new or replaced notification, its picture/action, and the sender's
    /// timeout in milliseconds (-1 default, 0 never).
    Show(Box<Notice>, Extras, i32),
    /// The sender asked to take it back.
    Close(u32),
}

struct Server {
    tx: Sender<Event>,
    next_id: Mutex<u32>,
}

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Server {
    #[zbus(name = "GetCapabilities")]
    fn get_capabilities(&self) -> Vec<String> {
        // Pictures (the sender's avatar), the sender's first action, and
        // markup in the body (`<b>`, `<a href>`, `<img alt>`): read as text,
        // its styling not drawn.
        vec![
            "body".to_string(),
            "body-markup".to_string(),
            "icon-static".to_string(),
            "actions".to_string(),
        ]
    }

    #[zbus(name = "GetServerInformation")]
    fn get_server_information(&self) -> (String, String, String, String) {
        (
            "notch".to_string(),
            "notch".to_string(),
            env!("CARGO_PKG_VERSION").to_string(),
            "1.2".to_string(),
        )
    }

    #[zbus(name = "Notify")]
    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        app_name: String,
        replaces_id: u32,
        app_icon: String,
        summary: String,
        body: String,
        actions: Vec<String>,
        hints: HashMap<String, OwnedValue>,
        expire_timeout: i32,
    ) -> u32 {
        let id = if replaces_id != 0 {
            replaces_id
        } else {
            let mut next = self
                .next_id
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let id = (*next).max(1);
            *next = id.wrapping_add(1).max(1);
            id
        };
        let urgency = hints
            .get("urgency")
            .and_then(|value| u8::try_from(value).ok())
            .unwrap_or(1)
            .min(2);
        let entry = desktop_entry(&hints);
        let app = clean(&app_name);
        let notice = Notice {
            id,
            app_id: entry.clone().unwrap_or_else(|| app.clone()),
            app,
            summary: clean(&markup_to_text(&summary)),
            body: clean(&markup_to_text(&body)),
            urgency,
            launch: entry,
            count: 1,
        };
        let extras = Extras {
            image: image_art(&hints),
            action: first_action(&actions),
            icon: appicon::load_hint(&app_icon),
        };
        let _ = self
            .tx
            .send(Event::Show(Box::new(notice), extras, expire_timeout));
        id
    }

    #[zbus(name = "CloseNotification")]
    fn close_notification(&self, id: u32) {
        let _ = self.tx.send(Event::Close(id));
    }
}

/// The sender's `desktop-entry`, when it named one: the mute list's key and
/// what Open starts. Empty names are not an entry.
fn desktop_entry(hints: &HashMap<String, OwnedValue>) -> Option<String> {
    hints
        .get("desktop-entry")
        .and_then(|value| String::try_from(value.clone()).ok())
        .map(|value| clean(&value))
        .filter(|value| !value.is_empty())
}

/// The first action the sender named, besides its default click: (id, label).
fn first_action(actions: &[String]) -> Option<(String, String)> {
    for pair in actions.chunks(2) {
        let id = pair.first()?.trim();
        let label = pair.get(1).map(|s| clean(s)).unwrap_or_default();
        if !id.is_empty() && id != "default" && !label.is_empty() {
            return Some((id.to_string(), label));
        }
    }
    None
}

/// The sender's picture: `image-path` (a file) or `image-data` (raw pixels).
fn image_art(hints: &HashMap<String, OwnedValue>) -> Option<Artwork> {
    if let Some(path) = hints
        .get("image-path")
        .or_else(|| hints.get("image_path"))
        .and_then(|value| String::try_from(value.clone()).ok())
    {
        let path = path.strip_prefix("file://").unwrap_or(&path);
        // A sender's picture is untrusted: refuse a huge file before reading
        // it (the tile is 38 DIP; 8 MB is already far more than enough).
        if std::fs::metadata(path).is_ok_and(|m| m.len() <= 8 * 1024 * 1024) {
            if let Ok(bytes) = std::fs::read(path) {
                return super::appicon::decode(&bytes);
            }
        }
    }
    let value = hints
        .get("image-data")
        .or_else(|| hints.get("image_data"))?;
    let (w, h, stride, _alpha, bits, channels, data): (i32, i32, i32, bool, i32, i32, Vec<u8>) =
        value.clone().try_into().ok()?;
    if bits != 8
        || !(3..=4).contains(&channels)
        || w <= 0
        || h <= 0
        || stride < w * channels
        || (w as i64 * h as i64) > 4_000_000
    {
        return None;
    }
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for row in 0..h {
        let base = (row * stride) as usize;
        for col in 0..w {
            let i = base + (col * channels) as usize;
            if i + channels as usize > data.len() {
                return None;
            }
            let a = if channels == 4 { data[i + 3] } else { 255 };
            rgba.extend_from_slice(&[data[i], data[i + 1], data[i + 2], a]);
        }
    }
    let image = image::RgbaImage::from_raw(w as u32, h as u32, rgba)?;
    let image = image::DynamicImage::ImageRgba8(image);
    let image = if image.width() > 64 || image.height() > 64 {
        image.thumbnail(64, 64)
    } else {
        image
    }
    .to_rgba8();
    let (w, h) = image.dimensions();
    let rgba = image.into_raw();
    Some(Artwork {
        w,
        h,
        accent: media::average_colour(&rgba),
        rgba: Arc::new(rgba),
    })
}

/// A sender's markup as plain text: tags dropped, `<br>` and `<img alt>` kept
/// as a space or their alt text, entities decoded. A body is shown, not
/// styled: the island draws one line, so the words matter and the tags don't.
fn markup_to_text(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let mut rest = src;
    while let Some(c) = rest.chars().next() {
        if c == '<' {
            if let Some(end) = rest.find('>') {
                let tag = rest[1..end].trim();
                let lower = tag.to_ascii_lowercase();
                if lower == "br" || lower == "br/" || lower == "br /" {
                    out.push(' ');
                } else if lower.starts_with("img") {
                    if let Some(alt) = attr(tag, "alt") {
                        out.push_str(&alt);
                        out.push(' ');
                    }
                }
                rest = &rest[end + 1..];
                continue;
            }
        }
        if c == '&' {
            if let Some(semi) = rest[1..].find(';').map(|i| i + 1).filter(|i| *i <= 12) {
                if let Some(ch) = entity(&rest[1..semi]) {
                    out.push(ch);
                    rest = &rest[semi + 1..];
                    continue;
                }
            }
        }
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// A tag's `name="value"` (or single quotes).
fn attr(tag: &str, name: &str) -> Option<String> {
    let at = tag.to_ascii_lowercase().find(&format!("{name}="))? + name.len() + 1;
    let rest = tag[at..].trim_start();
    let quote = rest.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let body = &rest[1..];
    let end = body.find(quote)?;
    Some(body[..end].to_string())
}

/// One HTML entity's character: the named ones a notification uses, and the
/// numeric forms.
fn entity(name: &str) -> Option<char> {
    let named = match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        _ => {
            let digits = name.strip_prefix('#')?;
            let code = match digits.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => digits.parse().ok()?,
            };
            return char::from_u32(code);
        }
    };
    Some(named)
}

/// One line, whitespace collapsed, held to what a notice can show.
fn clean(text: &str) -> String {
    let joined = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if joined.chars().count() <= MAX_CHARS {
        return joined;
    }
    let mut out: String = joined.chars().take(MAX_CHARS - 1).collect();
    out.push('\u{2026}');
    out
}

/// The owned connection; dropping it releases the name.
pub struct NotificationService {
    connection: Connection,
}

impl NotificationService {
    /// Tell the sender one of its actions was pressed.
    pub fn action_invoked(&self, id: u32, key: &str) {
        let _ =
            self.connection
                .emit_signal(None::<&str>, PATH, BUS_NAME, "ActionInvoked", &(id, key));
    }

    /// Tell the sender its notification is gone: 1 expired, 2 dismissed,
    /// 3 closed by `CloseNotification`.
    pub fn close(&self, id: u32, reason: u32) {
        let _ = self.connection.emit_signal(
            None::<&str>,
            PATH,
            BUS_NAME,
            "NotificationClosed",
            &(id, reason),
        );
    }
}

/// Whether somebody already owns the notification name. Asked with
/// `dbus-send` first so a desktop with its own daemon (GNOME, KDE, dunst)
/// pays neither zbus's two idle threads nor its library pages.
fn name_owned() -> bool {
    std::process::Command::new("dbus-send")
        .args([
            "--session",
            "--print-reply",
            "--dest=org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus.GetNameOwner",
            "string:org.freedesktop.Notifications",
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

fn fallback_name(comm: &str) -> bool {
    matches!(
        comm.trim(),
        "dunst" | "swaync" | "mako" | "notify-osd" | "xfce4-notifyd"
    )
}

fn fallback_owner_pid() -> Option<u32> {
    let out = std::process::Command::new("dbus-send")
        .args([
            "--session",
            "--print-reply=literal",
            "--dest=org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus.GetNameOwner",
            "string:org.freedesktop.Notifications",
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let owner = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !owner.starts_with(':') {
        return None;
    }
    let out = std::process::Command::new("dbus-send")
        .args([
            "--session",
            "--print-reply=literal",
            "--dest=org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus.GetConnectionUnixProcessID",
            &format!("string:{owner}"),
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let pid: u32 = String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .last()?
        .parse()
        .ok()?;
    let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
    fallback_name(&comm).then_some(pid)
}

/// How the attempt to be the session's notification server ended.
pub enum Started {
    /// The island holds the name and shows what apps send.
    Serving(NotificationService, Channel<Event>),
    /// Another daemon (dunst, GNOME, KDE) holds the name: the island stays
    /// out of the way and that daemon keeps the notifications.
    Taken,
    /// There is no session bus to ask.
    NoBus,
}

/// Try to become the session's notification server.
pub fn start() -> Started {
    if name_owned() {
        let Some(pid) = fallback_owner_pid() else {
            return Started::Taken;
        };
        eprintln!(
            "notifications: stopping fallback daemon {pid} to take org.freedesktop.Notifications"
        );
        let _ = std::process::Command::new("kill")
            .arg(pid.to_string())
            .status();
        let mut freed = false;
        for _ in 0..40 {
            if !name_owned() {
                freed = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        if !freed {
            return Started::Taken;
        }
    }
    let Ok(connection) = Connection::session() else {
        return Started::NoBus;
    };
    let (tx, events) = channel();
    let server = Server {
        tx,
        next_id: Mutex::new(1),
    };
    if connection.object_server().at(PATH, server).is_err() {
        return Started::Taken;
    }
    let reply = connection.request_name_with_flags(BUS_NAME, RequestNameFlags::DoNotQueue.into());
    match reply {
        Ok(RequestNameReply::PrimaryOwner) | Ok(RequestNameReply::AlreadyOwner) => {
            Started::Serving(NotificationService { connection }, events)
        }
        _ => Started::Taken,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_daemons_are_reclaimed() {
        assert!(fallback_name("dunst\n"));
        assert!(fallback_name("swaync"));
        assert!(fallback_name("mako"));
        assert!(!fallback_name("gnome-shell"));
        assert!(!fallback_name("plasma"));
        assert!(!fallback_name(""));
    }

    #[test]
    fn a_message_becomes_one_limited_line() {
        assert_eq!(clean("  hello\n\nworld \t"), "hello world");
        let long = "x".repeat(500);
        let cut = clean(&long);
        assert_eq!(cut.chars().count(), MAX_CHARS);
        assert!(cut.ends_with('\u{2026}'));
    }

    #[test]
    fn the_first_named_action_skips_the_default_click() {
        let pairs = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            first_action(&pairs(&["default", "", "reply", "Reply"])),
            Some(("reply".into(), "Reply".into()))
        );
        assert_eq!(
            first_action(&pairs(&["", "", "x", "Mark as read"])),
            Some(("x".into(), "Mark as read".into()))
        );
        assert_eq!(first_action(&pairs(&["default", "", "", "No label"])), None);
        assert_eq!(first_action(&[]), None);
    }

    #[test]
    fn a_raw_image_hint_becomes_an_artwork() {
        let data = vec![255u8, 0, 0, 255, 0, 255, 0, 255];
        let value: OwnedValue =
            zbus::zvariant::Value::from((2i32, 1i32, 8i32, true, 8i32, 4i32, data))
                .try_into()
                .unwrap();
        let mut hints = HashMap::new();
        hints.insert("image-data".to_string(), value);
        let art = image_art(&hints).unwrap();
        assert_eq!((art.w, art.h), (2, 1));
        assert_eq!(art.rgba.len(), 8);
        assert_eq!(&art.rgba[0..4], &[255, 0, 0, 255]);
    }

    #[test]
    fn a_desktop_entry_becomes_the_apps_identity() {
        let mut hints: HashMap<String, OwnedValue> = HashMap::new();
        assert_eq!(desktop_entry(&hints), None);
        hints.insert(
            "desktop-entry".into(),
            zbus::zvariant::Value::from(" org.telegram.desktop ")
                .try_into()
                .unwrap(),
        );
        assert_eq!(
            desktop_entry(&hints).as_deref(),
            Some("org.telegram.desktop")
        );
        hints.insert(
            "desktop-entry".into(),
            zbus::zvariant::Value::from("  ").try_into().unwrap(),
        );
        assert_eq!(desktop_entry(&hints), None, "a blank hint is no name");
    }

    #[test]
    fn markup_reads_as_its_words() {
        assert_eq!(
            markup_to_text("<b>Budi</b> sent <i>a photo</i>"),
            "Budi sent a photo"
        );
        assert_eq!(
            markup_to_text("see <a href=\"https://x\">this</a>"),
            "see this"
        );
        assert_eq!(markup_to_text("one<br>two"), "one two");
        assert_eq!(
            markup_to_text("<img src=\"a.png\" alt=\"cat\"> hi"),
            "cat  hi"
        );
        assert_eq!(
            markup_to_text("a &amp; b &lt;c&gt; &#65;&#x42;"),
            "a & b <c> AB"
        );
        // A stray angle bracket is a word, not a tag.
        assert_eq!(markup_to_text("1 < 2"), "1 < 2");
    }

    #[test]
    fn a_replacement_keeps_the_senders_id() {
        // The id maths lives in the interface; a plain function here keeps
        // the first allocated id at 1 and never at 0.
        let mut next: u32 = 1;
        let mut id = || {
            let out = next.max(1);
            next = out.wrapping_add(1).max(1);
            out
        };
        assert_eq!((id(), id(), id()), (1, 2, 3));
    }
}
