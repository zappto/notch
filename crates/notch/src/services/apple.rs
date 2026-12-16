//! The Apple Music credential and the catalog calls the lyrics lookup needs.
//!
//! Apple's lyrics endpoint wants two tokens: the web player's *developer*
//! token (a JWT that ships in its JavaScript bundle) and the account's
//! *media-user-token*, which only exists after signing in. The user token is
//! kept in `apple-token` beside `settings.conf`, mode 0600; the developer
//! token is fetched from the web bundle and cached for a day. Nothing here
//! runs unless the user has connected an account.
//!
//! Lyrics are requested in Apple's TTML (`format[lyrics]=ttml`). The public
//! endpoint returns line-timed TTML; the word-timed sheets in AMLL come from
//! Apple's app, not this API.

use std::fs;
use std::io;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::lyrics::{encode, json_f64, json_string};

const API: &str = "https://amp-api.music.apple.com/v1";
const WEB: &str = "https://music.apple.com/us/browse";
const UA: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
/// Between two Apple requests: the catalog answers quickly and a track should
/// not wait a whole second the way LRCLIB asks.
const GAP: Duration = Duration::from_millis(200);
const TIMEOUT: &str = "15";
/// How long a developer token or a storefront is trusted.
const DAY_S: u64 = 24 * 60 * 60;
const TOKEN_FILE: &str = "apple-token";
/// A browser profile file larger than this is skipped (Chrome's LevelDB can
/// hold hundreds of megabytes of unrelated storage).
const MAX_SCAN: u64 = 48 * 1024 * 1024;

/// The user's `media-user-token`, from the file beside `settings.conf`.
pub fn token() -> Option<String> {
    let path = config_file(TOKEN_FILE)?;
    let text = fs::read_to_string(path).ok()?;
    let token = text.trim();
    (!token.is_empty()).then(|| token.to_string())
}

/// Store the user's token, readable by them only.
pub fn save_token(token: &str) -> io::Result<()> {
    let path = config_file(TOKEN_FILE).ok_or_else(|| io::Error::other("no config directory"))?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::write(&path, token.trim())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

pub fn clear_token() -> bool {
    config_file(TOKEN_FILE).is_some_and(|path| fs::remove_file(path).is_ok())
}

/// Find a signed-in Apple Music in a browser, check it and keep it. The
/// `Err` is a sentence for the Settings row or the terminal.
pub fn connect() -> Result<String, String> {
    let found = find_in_browsers().ok_or_else(|| {
        "no Apple Music token found — sign in at music.apple.com in a browser, then try again"
            .to_string()
    })?;
    match Apple::check(&found.token) {
        Some(storefront) => {
            save_token(&found.token).map_err(|e| format!("could not save the token: {e}"))?;
            Ok(format!("{} (Apple Music {storefront})", found.source))
        }
        None => Err(format!(
            "found a token in {} but Apple rejected it (expired?)",
            found.source
        )),
    }
}

/// Where a token was found, for the Settings row.
pub struct Found {
    pub token: String,
    pub source: String,
}

/// Look for a signed-in Apple Music in the browsers on this machine: read
/// only, local, and only the storage folders a web app keeps.
pub fn find_in_browsers() -> Option<Found> {
    for (label, root) in browser_roots() {
        if let Some(found) = scan_root(label, &root) {
            return Some(found);
        }
    }
    None
}

/// Walk a browser's profile tree, reading only its storage files (the caches
/// beside them are skipped: hundreds of megabytes, nothing to find there).
fn scan_root(label: &str, root: &std::path::Path) -> Option<Found> {
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        if depth > 4 {
            continue;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if matches!(
                    name.as_str(),
                    "Cache" | "Code Cache" | "GPUCache" | "Service Worker" | "Crashpad"
                ) {
                    continue;
                }
                stack.push((path, depth + 1));
                continue;
            }
            // Chrome's localStorage is one shared LevelDB (the origin is a
            // key inside it); Firefox keeps a directory per origin. Anything
            // else is some other site's data and is never read.
            let text = path.to_string_lossy();
            let relevant = text.contains("/Local Storage/leveldb/")
                || text.contains("/https+++music.apple.com/");
            if !relevant {
                continue;
            }
            let Some(token) = token_in_file(&path) else {
                continue;
            };
            let profile = path
                .ancestors()
                .nth(3)
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let source = if profile.is_empty() {
                label.to_string()
            } else {
                format!("{label} · {profile}")
            };
            return Some(Found { token, source });
        }
    }
    None
}

/// The browsers' profile roots, as (label, directory).
fn browser_roots() -> Vec<(&'static str, PathBuf)> {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return Vec::new();
    };
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(".config"));
    vec![
        ("Chrome", config.join("google-chrome")),
        ("Chromium", config.join("chromium")),
        ("Brave", config.join("BraveSoftware/Brave-Browser")),
        ("Edge", config.join("microsoft-edge")),
        ("Vivaldi", config.join("vivaldi")),
        ("Opera", config.join("opera")),
        ("Zen", config.join("zen")),
        ("Firefox", home.join(".mozilla/firefox")),
    ]
    .into_iter()
    .filter(|(_, dir)| dir.is_dir())
    .collect()
}

/// A media-user-token in one storage file: the Apple Music origin has to be
/// there too, so an unrelated `0.` string is never taken.
fn token_in_file(path: &std::path::Path) -> Option<String> {
    let size = fs::metadata(path).ok()?.len();
    if size == 0 || size > MAX_SCAN {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    if !bytes.windows(15).any(|w| w == b"music.apple.com") {
        return None;
    }
    token_in(&bytes)
}

/// The first `0.<base64>` run long enough to be an Apple token, plain or
/// UTF-16 (Firefox stores its strings as UTF-16).
fn token_in(bytes: &[u8]) -> Option<String> {
    let mut i = 0;
    while i + 4 < bytes.len() {
        if bytes[i] == b'0' && bytes[i + 1] == b'.' {
            let mut j = i + 2;
            while j < bytes.len() && is_token_byte(bytes[j]) {
                j += 1;
            }
            if j - i >= 120 {
                if let Ok(text) = std::str::from_utf8(&bytes[i..j]) {
                    return Some(text.to_string());
                }
            }
            i = j.max(i + 1);
            continue;
        }
        // UTF-16LE: `0\0.\0`, then a byte and a zero per character.
        if bytes[i] == b'0' && bytes[i + 1] == 0 && bytes[i + 2] == b'.' && bytes[i + 3] == 0 {
            let mut j = i + 4;
            let mut out = String::from("0.");
            while j + 1 < bytes.len() && bytes[j + 1] == 0 && is_token_byte(bytes[j]) {
                out.push(char::from(bytes[j]));
                j += 2;
            }
            if out.len() >= 120 {
                return Some(out);
            }
            i = j.max(i + 1);
            continue;
        }
        i += 1;
    }
    None
}

fn is_token_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'-' | b'_')
}

/// One connected Apple account, with the developer token and storefront it
/// needs cached for the worker's lifetime.
pub struct Apple {
    dev: Option<String>,
    dev_at: Option<Instant>,
    storefront: Option<String>,
    last: Instant,
}

impl Apple {
    pub fn new() -> Self {
        Self {
            dev: None,
            dev_at: None,
            storefront: None,
            last: Instant::now() - GAP,
        }
    }

    /// Whether a user token is on disk (the Settings row's "connected").
    pub fn connected() -> bool {
        token().is_some()
    }

    /// The catalog lyrics (TTML) for a track, or `None` when there is no
    /// token, the track is not in the account's storefront, or Apple has no
    /// lyrics for it.
    pub fn lyrics_for(
        &mut self,
        title: &str,
        artist: &str,
        album: &str,
        duration_s: u32,
    ) -> Option<String> {
        let user = token()?;
        let dev = self.dev_token()?;
        let storefront = self.storefront(&dev, &user)?;
        let id = self.song_id(&dev, &user, &storefront, title, artist, album, duration_s)?;
        let url = format!("{API}/catalog/{storefront}/songs/{id}/lyrics?format%5Blyrics%5D=ttml");
        let body = self.get(&url, &auth(&dev, &user))?;
        json_string(&body, "ttml")
    }

    /// Check a user token by asking for its storefront; `Some("Indonesia")`
    /// means the token works.
    pub fn check(user: &str) -> Option<String> {
        let mut apple = Self::new();
        let dev = apple.dev_token()?;
        let body = apple.get(&format!("{API}/me/storefront"), &auth(&dev, user))?;
        json_string(&body, "name")
    }

    fn storefront(&mut self, dev: &str, user: &str) -> Option<String> {
        if let Some(storefront) = &self.storefront {
            return Some(storefront.clone());
        }
        let body = self.get(&format!("{API}/me/storefront"), &auth(dev, user))?;
        let storefront = json_string(&body, "id")?;
        self.storefront = Some(storefront.clone());
        Some(storefront)
    }

    #[allow(clippy::too_many_arguments)]
    fn song_id(
        &mut self,
        dev: &str,
        user: &str,
        storefront: &str,
        title: &str,
        artist: &str,
        album: &str,
        duration_s: u32,
    ) -> Option<String> {
        let term = encode(format!("{title} {artist}").trim());
        let url = format!("{API}/catalog/{storefront}/search?types=songs&limit=5&term={term}");
        let body = self.get(&url, &auth(dev, user))?;
        // The search is fuzzy and its first hit may be a variant (an acoustic
        // take, a live cut): only a record whose *name* is the track's is
        // taken, and the closest length breaks a tie. Wrong lyrics are worse
        // than none.
        let mut best: Option<(i64, String)> = None;
        for song in apple_songs(&body) {
            if !same_title(&song.name, title) {
                continue;
            }
            let seconds = song.millis / 1000.0;
            let diff = if duration_s > 0 && seconds > 0.0 {
                let diff = (seconds - f64::from(duration_s)).abs();
                if diff > 6.0 {
                    continue;
                }
                (diff * 10.0) as i64
            } else {
                0
            };
            // The album breaks a tie between a single and an album cut.
            let score = diff
                + if album.trim().is_empty() || normalize(&song.album) == normalize(album) {
                    0
                } else {
                    20
                };
            if best.as_ref().is_none_or(|(b, _)| score < *b) {
                best = Some((score, song.id));
            }
        }
        best.map(|(_, id)| id)
    }

    /// The web player's developer token: in its JavaScript bundle, cached on
    /// disk for a day so a restart does not download 5 MB again.
    fn dev_token(&mut self) -> Option<String> {
        let fresh = self
            .dev_at
            .is_some_and(|at| at.elapsed() < Duration::from_secs(DAY_S));
        if let Some(dev) = &self.dev {
            if fresh {
                return Some(dev.clone());
            }
        }
        if let Some(dev) = read_fresh("apple-dev-token") {
            self.dev = Some(dev.clone());
            self.dev_at = Some(Instant::now());
            return Some(dev);
        }
        let html = self.get(WEB, &[])?;
        let bundle = bundle_path(&html)?;
        let js = self.get(&format!("https://music.apple.com{bundle}"), &[])?;
        let dev = jwt_in(&js)?;
        let _ = write_cache("apple-dev-token", &dev);
        self.dev = Some(dev.clone());
        self.dev_at = Some(Instant::now());
        Some(dev)
    }

    fn get(&mut self, url: &str, headers: &[(&str, String)]) -> Option<String> {
        let wait = GAP.saturating_sub(self.last.elapsed());
        if wait > Duration::ZERO {
            std::thread::sleep(wait);
        }
        self.last = Instant::now();
        let mut command = Command::new("curl");
        command.args([
            "-fsSL",
            "--max-time",
            TIMEOUT,
            "--compressed",
            "-A",
            UA,
            "-H",
            "Origin: https://music.apple.com",
            "-H",
            "Referer: https://music.apple.com/",
        ]);
        for (name, value) in headers {
            command.args(["-H", &format!("{name}: {value}")]);
        }
        let out = command
            .args(["--url", url])
            .stdin(Stdio::null())
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        Some(String::from_utf8_lossy(&out.stdout).into_owned())
    }
}

fn auth(dev: &str, user: &str) -> Vec<(&'static str, String)> {
    vec![
        ("Authorization", format!("Bearer {dev}")),
        ("Music-User-Token", user.to_string()),
    ]
}

/// The first `/assets/index~….js` the page loads.
fn bundle_path(html: &str) -> Option<String> {
    let at = html.find("/assets/index")?;
    let rest = &html[at..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

/// The first JWT in the bundle (base64url, two dots).
fn jwt_in(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while let Some(found) = text[i..].find("eyJ") {
        let start = i + found;
        let mut j = start;
        let mut dots = 0;
        while j < bytes.len() && (is_token_byte(bytes[j]) || bytes[j] == b'.') {
            if bytes[j] == b'.' {
                dots += 1;
            }
            j += 1;
        }
        if dots == 2 && j - start > 100 {
            return Some(text[start..j].to_string());
        }
        i = j.max(i + 1);
    }
    None
}

/// The records in a catalog search response: id, name, album, length.
struct AppleSong {
    id: String,
    name: String,
    album: String,
    millis: f64,
}

/// Read the `data` array of a search response without a JSON parser: each
/// song object starts at `{"id":"`.
fn apple_songs(body: &str) -> Vec<AppleSong> {
    let mut out = Vec::new();
    for chunk in body.split("{\"id\":\"").skip(1) {
        let Some(end) = chunk.find('"') else {
            continue;
        };
        let id = &chunk[..end];
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Some(name) = json_string(chunk, "name") else {
            continue;
        };
        out.push(AppleSong {
            id: id.to_string(),
            name,
            album: json_string(chunk, "albumName").unwrap_or_default(),
            millis: json_f64(chunk, "durationInMillis").unwrap_or(0.0),
        });
    }
    out
}

/// Lowercase, letters and digits only: the form both names are compared in.
fn normalize(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

/// A browser's title carries the site or the format after these; the track's
/// own name is what comes before them.
fn strip_site(title: &str) -> String {
    const SUFFIXES: [&str; 9] = [
        " - youtube music",
        " - youtube",
        " | spotify",
        " (official video)",
        " (official music video)",
        " (official audio)",
        " (lyric video)",
        " (lyrics)",
        " (audio)",
    ];
    let mut text = title.trim().to_lowercase();
    loop {
        let before = text.clone();
        for suffix in SUFFIXES {
            if let Some(rest) = text.strip_suffix(suffix) {
                text = rest.trim_end().to_string();
            }
        }
        if text == before {
            break;
        }
    }
    text
}

/// A title and Apple's name are the same song when their normalised forms
/// match exactly, or when the player's name only adds a site/format suffix.
fn same_title(apple: &str, player: &str) -> bool {
    let a = normalize(apple);
    let p = normalize(player);
    let stripped = normalize(&strip_site(player));
    !a.is_empty() && (a == p || a == stripped)
}

fn config_file(name: &str) -> Option<PathBuf> {
    crate::services::store::path().map(|path| path.with_file_name(name))
}

fn cache_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))?;
    Some(base.join("notch"))
}

fn read_fresh(name: &str) -> Option<String> {
    let path = cache_dir()?.join(name);
    let age = fs::metadata(&path).ok()?.modified().ok()?.elapsed().ok()?;
    if age.as_secs() >= DAY_S {
        return None;
    }
    let text = fs::read_to_string(path).ok()?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

fn write_cache(name: &str, text: &str) -> io::Result<()> {
    let dir = cache_dir().ok_or_else(|| io::Error::other("no cache directory"))?;
    fs::create_dir_all(&dir)?;
    fs::write(dir.join(name), text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_is_a_long_base64_run_after_zero_dot() {
        let token = format!("0.{}", "A".repeat(200));
        let found = token_in(format!("junk music.apple.com {token} more").as_bytes());
        assert_eq!(found.as_deref(), Some(token.as_str()));
        // Too short to be a token.
        assert_eq!(token_in(b"0.short"), None);
        // UTF-16 storage (Firefox).
        let utf16: Vec<u8> = token.encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
        assert_eq!(token_in(&utf16).as_deref(), Some(token.as_str()));
    }

    #[test]
    fn the_developer_token_is_the_bundle_jwt() {
        let jwt = format!(
            "eyJ{}.{}.{}",
            "a".repeat(60),
            "b".repeat(60),
            "c".repeat(60)
        );
        assert_eq!(jwt_in(&format!("x={jwt};y")).as_deref(), Some(jwt.as_str()));
        assert_eq!(jwt_in("no jwt here"), None);
        assert_eq!(
            bundle_path(r#"<script src="/assets/index~abc.js"></script>"#).as_deref(),
            Some("/assets/index~abc.js")
        );
    }

    #[test]
    fn a_fuzzy_search_only_accepts_the_same_song() {
        assert!(same_title(
            "Blinding Lights",
            "Blinding Lights (Official Video)"
        ));
        assert!(same_title(
            "Blinding Lights",
            "Blinding Lights - YouTube Music"
        ));
        assert!(!same_title("Happier", "Happier Than Ever"));
        // A different take is a different song: the first search hit for
        // "Penyangkalan" is its acoustic version, and its words are not the
        // studio's.
        assert!(!same_title("Penyangkalan - Acoustic", "Penyangkalan"));
        assert!(!same_title("Blinding Lights", "Blinding Lights (Live)"));
        assert!(same_title(
            "Blinding Lights (Live)",
            "Blinding Lights (Live)"
        ));
    }

    #[test]
    fn a_search_response_yields_its_songs() {
        let body = r#"{"results":{"songs":{"data":[
            {"id":"1450330686","type":"songs","attributes":{"name":"Penyangkalan","albumName":"ghost","durationInMillis":256653}},
            {"id":"99","type":"songs","attributes":{"name":"Penyangkalan - Acoustic","albumName":"ghost","durationInMillis":250000}}
        ]}}}"#;
        let songs = apple_songs(body);
        assert_eq!(songs.len(), 2);
        assert_eq!(songs[0].id, "1450330686");
        assert_eq!(songs[0].name, "Penyangkalan");
        assert_eq!(songs[0].album, "ghost");
        assert_eq!(songs[0].millis, 256653.0);
        assert_eq!(songs[1].name, "Penyangkalan - Acoustic");
    }
}
