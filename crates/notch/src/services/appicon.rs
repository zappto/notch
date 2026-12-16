//! The app's own icon, for the notice's left end: the `Icon=` of the sender's
//! desktop file, looked up in the XDG icon dirs and decoded once per app.
//! Without it the notice draws the app's initial instead.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use notch_core::data::media::Artwork;

use super::media::average_colour;

/// The icon for a notice: the sender's desktop-entry id, then the app's name
/// (as an id, then matched against every desktop file's `Name`/`WMClass`).
/// PNG and SVG are both read; `None` lets the notice draw its fallback glyph.
pub fn load(app_id: &str, app_name: &str) -> Option<Artwork> {
    for id in [app_id, app_name] {
        if let Some(art) = icon_name(id).and_then(|name| icon_art(&name)) {
            return Some(art);
        }
    }
    for app in [app_name, app_id] {
        if let Some(art) = icon_name_by_name(app).and_then(|name| icon_art(&name)) {
            return Some(art);
        }
    }
    None
}

/// The sender's `app_icon` argument: a path or an icon name, in any context.
pub(crate) fn load_hint(hint: &str) -> Option<Artwork> {
    let hint = hint.trim();
    if hint.is_empty() {
        return None;
    }
    if hint.contains('/') {
        return icon_art(hint);
    }
    icon_art(hint).or_else(|| load_named(hint, None))
}

/// An icon name to its picture: PNG straight, SVG through `rsvg-convert`.
fn icon_art(name: &str) -> Option<Artwork> {
    let path = icon_file(name)?;
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("svg"))
    {
        return render_svg(&path);
    }
    decode(&std::fs::read(path).ok()?)
}

/// An icon named by a tray item (`IconName`), looked up where tray icons
/// live: the item's own `IconThemePath`, then the hicolor contexts (status,
/// apps, devices, actions) and `pixmaps`. SVG is not decoded; `None` lets the
/// page draw the item's initial instead.
pub(crate) fn load_named(name: &str, theme_path: Option<&str>) -> Option<Artwork> {
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    let path = named_file(name, theme_path)?;
    // A tray item chooses the name; refuse a huge file before reading it.
    let meta = std::fs::metadata(&path).ok()?;
    if meta.len() > 8 << 20 {
        return None;
    }
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("svg"))
    {
        return render_svg(&path);
    }
    decode(&std::fs::read(path).ok()?)
}

/// An SVG tray icon, rendered to a 64 px PNG by the desktop's own
/// `rsvg-convert` (no SVG decoder in this build). Without the tool the row
/// falls back to the item's initial.
fn render_svg(path: &Path) -> Option<Artwork> {
    let output = Command::new("rsvg-convert")
        .args(["-w", "64", "-h", "64"])
        .arg(path)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    decode(&output.stdout)
}

const TRAY_SIZES: [&str; 7] = [
    "128x128", "96x96", "64x64", "48x48", "32x32", "24x24", "22x22",
];
const TRAY_CONTEXTS: [&str; 4] = ["status", "apps", "devices", "actions"];

/// The PNG for a tray icon name, the item's own theme path first.
fn named_file(name: &str, theme_path: Option<&str>) -> Option<PathBuf> {
    if name.contains('/') {
        let path = PathBuf::from(name);
        return path.is_file().then_some(path);
    }
    if let Some(theme) = theme_path.map(PathBuf::from) {
        if let Some(path) = file_in(&theme, name) {
            return Some(path);
        }
        for size in TRAY_SIZES {
            for context in TRAY_CONTEXTS {
                if let Some(path) = file_in(&theme.join("hicolor").join(size).join(context), name) {
                    return Some(path);
                }
            }
        }
    }
    for dir in data_dirs() {
        for size in TRAY_SIZES {
            for context in TRAY_CONTEXTS {
                if let Some(path) =
                    file_in(&dir.join("icons/hicolor").join(size).join(context), name)
                {
                    return Some(path);
                }
            }
        }
        if let Some(path) = file_in(&dir.join("pixmaps"), name) {
            return Some(path);
        }
    }
    None
}

/// `name.png` before `name.svg` in one directory.
fn file_in(dir: &Path, name: &str) -> Option<PathBuf> {
    for ext in ["png", "svg"] {
        let path = dir.join(format!("{name}.{ext}"));
        if path.is_file() {
            return Some(path);
        }
    }
    None
}

/// The `Icon=` line of the sender's desktop file, trying the id as given, in
/// lowercase, and with spaces as dashes (files are not always named the way
/// the app calls itself).
fn icon_name(app_id: &str) -> Option<String> {
    let id = app_id.trim().trim_end_matches(".desktop");
    if id.is_empty() {
        return None;
    }
    let lower = id.to_lowercase();
    let mut names = vec![id.to_string(), lower.clone(), lower.replace(' ', "-")];
    names.dedup();
    for dir in data_dirs() {
        for name in &names {
            let Ok(text) =
                std::fs::read_to_string(dir.join("applications").join(format!("{name}.desktop")))
            else {
                continue;
            };
            if let Some(icon) = desktop_icon(&text) {
                return Some(icon);
            }
        }
    }
    None
}

/// `Icon=` from a desktop file's text.
fn desktop_icon(text: &str) -> Option<String> {
    for line in text.lines() {
        if let Some(value) = line.trim().strip_prefix("Icon=") {
            let value = value.trim();
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

/// The icon of a desktop file whose `Name`, localized `Name[..]` or
/// `StartupWMClass` is exactly `app`. Only files whose name shares a word
/// with the app are read, so this stays a handful of files, not the whole
/// applications folder.
fn icon_name_by_name(app: &str) -> Option<String> {
    let app = app.trim();
    if app.len() < 2 {
        return None;
    }
    let want = app.to_lowercase();
    let tokens: Vec<String> = want
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| t.len() >= 3)
        .map(str::to_string)
        .collect();
    if tokens.is_empty() {
        return None;
    }
    let mut read = 0;
    for dir in data_dirs() {
        let Ok(entries) = std::fs::read_dir(dir.join("applications")) else {
            continue;
        };
        for entry in entries.flatten() {
            let file = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if !file.ends_with(".desktop") || !tokens.iter().any(|t| file.contains(t)) {
                continue;
            }
            read += 1;
            if read > 60 {
                return None;
            }
            let Ok(text) = std::fs::read_to_string(entry.path()) else {
                continue;
            };
            if desktop_matches(&text, &want) {
                if let Some(icon) = desktop_icon(&text) {
                    return Some(icon);
                }
            }
        }
    }
    None
}

/// Whether a desktop file names `app` in `Name`, `Name[xx]` or
/// `StartupWMClass`.
fn desktop_matches(text: &str, app: &str) -> bool {
    for line in text.lines() {
        let line = line.trim();
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if (key == "Name" || key == "StartupWMClass" || key.starts_with("Name["))
            && value.trim().to_lowercase() == app
        {
            return true;
        }
    }
    false
}

/// The picture for an icon name: the biggest hicolor size first (PNG before
/// SVG), then the scalable folder, then `pixmaps`.
fn icon_file(name: &str) -> Option<PathBuf> {
    let name = name.trim();
    if name.contains('/') {
        let path = PathBuf::from(name);
        return path.is_file().then_some(path);
    }
    for dir in data_dirs() {
        for size in ["128x128", "96x96", "64x64", "48x48", "32x32"] {
            if let Some(path) = file_in(&dir.join("icons/hicolor").join(size).join("apps"), name) {
                return Some(path);
            }
        }
        if let Some(path) = file_in(&dir.join("icons/hicolor/scalable/apps"), name) {
            return Some(path);
        }
        if let Some(path) = file_in(&dir.join("pixmaps"), name) {
            return Some(path);
        }
    }
    None
}

/// The data dirs, plus where Flatpak and Snap export their desktop files and
/// icons: an app installed that way keeps its icon there, not in `/usr/share`.
fn data_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let home = std::env::var_os("HOME").map(PathBuf::from);
    match std::env::var_os("XDG_DATA_HOME") {
        Some(home) => dirs.push(PathBuf::from(home)),
        None => {
            if let Some(home) = &home {
                dirs.push(home.join(".local/share"));
            }
        }
    }
    if let Some(home) = &home {
        dirs.push(home.join(".local/share/flatpak/exports/share"));
    }
    dirs.push(PathBuf::from("/var/lib/flatpak/exports/share"));
    dirs.push(PathBuf::from("/var/lib/snapd/desktop"));
    let sys = std::env::var_os("XDG_DATA_DIRS")
        .map(|d| d.to_string_lossy().into_owned())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    dirs.extend(sys.split(':').filter(|d| !d.is_empty()).map(PathBuf::from));
    dirs
}

pub(crate) fn decode(bytes: &[u8]) -> Option<Artwork> {
    // The file can be named by a tray item, so cap what the decoder may
    // allocate: 8 MB of compressed PNG can otherwise ask for gigabytes.
    let mut reader = image::io::Reader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::io::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(32 << 20);
    reader.limits(limits);
    let image = reader.decode().ok()?;
    // 64 px is twice the 32-DIP tile, enough at 2× and cheap to keep. Small
    // icons are left alone rather than blown up.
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
        accent: average_colour(&rgba),
        rgba: std::sync::Arc::new(rgba),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blank_id_has_no_icon() {
        assert_eq!(icon_name("  "), None);
        assert_eq!(icon_name(".desktop"), None);
    }

    #[test]
    fn an_unknown_icon_name_is_none() {
        assert_eq!(icon_file("no-such-icon-name-here"), None);
        assert_eq!(icon_file("/definitely/not/here.png"), None);
    }

    #[test]
    fn an_svg_tray_icon_renders_when_the_tool_is_installed() {
        // blueman's app mark ships only as SVG in hicolor/scalable/apps.
        let Some(path) = named_file("blueman", None) else {
            return;
        };
        if path
            .extension()
            .is_none_or(|ext| !ext.eq_ignore_ascii_case("svg"))
        {
            return;
        }
        if std::process::Command::new("rsvg-convert")
            .arg("--version")
            .output()
            .is_err()
        {
            return;
        }
        let art = load_named("blueman", None).expect("the SVG renders");
        assert!(art.w > 0 && art.h > 0);
        assert_eq!(art.rgba.len() as u32, art.w * art.h * 4);
    }

    #[test]
    fn a_desktop_file_matches_its_name_and_wmclass() {
        let text =
            "[Desktop Entry]\nName=Zen Browser\nName[de]=Zen\nStartupWMClass=zen\nIcon=zen\n";
        assert!(desktop_matches(text, "zen browser"));
        assert!(desktop_matches(text, "zen"));
        assert!(!desktop_matches(text, "firefox"));
    }

    #[test]
    fn a_notice_app_finds_an_icon_by_its_name() {
        // Flatpak ids and display names rarely match the file name; the name
        // scan is what covers them. A machine without these simply skips.
        let Some(art) = load("zen", "Zen Browser") else {
            return;
        };
        assert!(art.w > 0 && art.h > 0);
    }

    #[test]
    fn an_installed_apps_icon_decodes() {
        // Any installed app proves the desktop-file → PNG → RGBA path; a
        // machine without these simply skips.
        let Some(name) = icon_name("zen").or_else(|| icon_name("spotify")) else {
            return;
        };
        let Some(path) = icon_file(&name) else { return };
        let art = decode(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(art.rgba.len() as u32, art.w * art.h * 4);
    }
}
