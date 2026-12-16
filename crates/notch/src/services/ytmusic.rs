//! YouTube Music's lyrics, through the web client's own endpoints.
//!
//! No account is needed: the search, the track's `next` page and the lyrics
//! `browse` answer a logged-out client. The lyrics are plain text (YouTube
//! only timestamps some tracks), so they are the last resort, behind the
//! timed sheets. The API key and client version come from the site and are
//! cached for a day; a change there only costs a refetch.

use std::fs;
use std::io;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use notch_core::lrc::Lyrics;

use super::lyrics::json_string;

const UA: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const WEB: &str = "https://music.youtube.com/";
const API: &str = "https://music.youtube.com/youtubei/v1";
const DAY_S: u64 = 24 * 60 * 60;

pub struct YouTube {
    key: Option<String>,
    version: Option<String>,
    at: Option<Instant>,
    last: Instant,
}

impl YouTube {
    pub fn new() -> Self {
        Self {
            key: None,
            version: None,
            at: None,
            last: Instant::now() - Duration::from_secs(1),
        }
    }

    /// The track's lyrics as plain text (no timestamps).
    pub fn lyrics_for(&mut self, title: &str, artist: &str) -> Option<Lyrics> {
        let (key, version) = self.client()?;
        let context = format!(
            r#"{{"client":{{"clientName":"WEB_REMIX","clientVersion":"{version}","hl":"en"}}}}"#
        );
        let query = format!("{title} {artist}");
        let search = self.post(
            &key,
            "search",
            &format!(
                r#"{{"context":{context},"query":{}}}"#,
                json_string_of(&query)
            ),
        )?;
        let video = first_video_id(&search)?;
        let next = self.post(
            &key,
            "next",
            &format!(r#"{{"context":{context},"videoId":"{video}"}}"#),
        )?;
        let browse = lyrics_browse_id(&next)?;
        let page = self.post(
            &key,
            "browse",
            &format!(r#"{{"context":{context},"browseId":"{browse}"}}"#),
        )?;
        let text = description_text(&page)?;
        let lyrics = Lyrics::plain(&text);
        (!lyrics.lines.iter().all(|l| l.text.is_empty())).then_some(lyrics)
    }

    /// The web client's key and version, from the site once a day.
    fn client(&mut self) -> Option<(String, String)> {
        let fresh = self
            .at
            .is_some_and(|at| at.elapsed() < Duration::from_secs(DAY_S));
        if let (Some(key), Some(version)) = (&self.key, &self.version) {
            if fresh {
                return Some((key.clone(), version.clone()));
            }
        }
        if let Some((key, version)) = read_fresh() {
            self.key = Some(key.clone());
            self.version = Some(version.clone());
            self.at = Some(Instant::now());
            return Some((key, version));
        }
        let html = self.get(WEB)?;
        let key = json_string(&html, "INNERTUBE_API_KEY")?;
        let version = json_string(&html, "INNERTUBE_CLIENT_VERSION")?;
        let _ = write_cache(&format!("{key}\n{version}"));
        self.key = Some(key.clone());
        self.version = Some(version.clone());
        self.at = Some(Instant::now());
        Some((key, version))
    }

    fn get(&mut self, url: &str) -> Option<String> {
        self.gap();
        let out = Command::new("curl")
            .args([
                "-fsSL",
                "--max-time",
                "15",
                "--compressed",
                "-A",
                UA,
                "--url",
                url,
            ])
            .stdin(Stdio::null())
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    }

    fn post(&mut self, key: &str, path: &str, body: &str) -> Option<String> {
        self.gap();
        let url = format!("{API}/{path}?key={key}&prettyPrint=false");
        let out = Command::new("curl")
            .args([
                "-fsSL",
                "--max-time",
                "15",
                "--compressed",
                "-A",
                UA,
                "-H",
                "Content-Type: application/json",
                "-H",
                "Origin: https://music.youtube.com",
                "--data-raw",
                body,
                "--url",
                &url,
            ])
            .stdin(Stdio::null())
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    }

    fn gap(&mut self) {
        let wait = Duration::from_millis(150).saturating_sub(self.last.elapsed());
        if wait > Duration::ZERO {
            std::thread::sleep(wait);
        }
        self.last = Instant::now();
    }
}

/// A JSON string literal for `text` (quotes and backslashes escaped).
fn json_string_of(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The first `"videoId"` value in a search response.
fn first_video_id(body: &str) -> Option<String> {
    let at = body.find("\"videoId\"")?;
    json_string(&body[at..], "videoId")
}

/// The lyrics page's id (`MPLYt…`) from a track's `next` response.
fn lyrics_browse_id(body: &str) -> Option<String> {
    let at = body.find("MPLYt")?;
    let rest = &body[at..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

/// The lyrics text: the description shelf's first run.
fn description_text(body: &str) -> Option<String> {
    let at = body.find("musicDescriptionShelfRenderer")?;
    json_string(&body[at..], "text")
}

fn cache_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))?;
    Some(base.join("notch"))
}

fn read_fresh() -> Option<(String, String)> {
    let path = cache_dir()?.join("ytmusic-client");
    let age = fs::metadata(&path).ok()?.modified().ok()?.elapsed().ok()?;
    if age.as_secs() >= DAY_S {
        return None;
    }
    let text = fs::read_to_string(path).ok()?;
    let (key, version) = text.split_once('\n')?;
    Some((key.trim().to_string(), version.trim().to_string()))
}

fn write_cache(text: &str) -> io::Result<()> {
    let dir = cache_dir().ok_or_else(|| io::Error::other("no cache directory"))?;
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("ytmusic-client"), text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_search_yields_its_first_video() {
        let body = r#"{"a":{"videoId":"4NRXx6U8ABQ","b":1},"c":{"videoId":"zzz"}}"#;
        assert_eq!(first_video_id(body).as_deref(), Some("4NRXx6U8ABQ"));
        assert_eq!(first_video_id("{}"), None);
    }

    #[test]
    fn the_lyrics_page_and_its_text_are_found() {
        let next = r#"{"tab":{"browseId":"MPLYt_abc-1","pageType":"X"}}"#;
        assert_eq!(lyrics_browse_id(next).as_deref(), Some("MPLYt_abc-1"));
        let page = r#"{"musicDescriptionShelfRenderer":{"description":{"runs":[{"text":"line one\nline two"}]}}}"#;
        assert_eq!(
            description_text(page).as_deref(),
            Some("line one\nline two")
        );
    }

    #[test]
    fn a_query_is_escaped_as_json() {
        assert_eq!(json_string_of(r#"a "b" \c"#), r#""a \"b\" \\c""#);
    }
}
