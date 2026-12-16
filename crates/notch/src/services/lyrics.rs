//! Synced lyrics from LRCLIB (https://lrclib.net), with a disk cache.
//!
//! One worker thread does all the work; [`LyricsService::request`] only hands
//! it the newest track and returns. The latest request wins: queued jobs are
//! replaced and a newer track's result makes an older one's drop in the app.
//!
//! Lookup: the cache (`$XDG_CACHE_HOME/notch/lyrics/<hash>.lrc`), then
//! `/api/get` with title, artist, album and duration, then `/api/search` by
//! title + artist. A sheet whose words are stamped past the track's end is
//! for a longer edit and is refused: LRCLIB's primary "Reminder" record claims
//! 219 s but ends at 3:47, twelve seconds late against the audio. Only timed
//! lyrics with a few lines are kept. Requests are
//! spaced by a second, as LRCLIB asks, and every request carries a name.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use calloop::channel::{channel, Channel, Sender};
use notch_core::data::media::MediaSession;
use notch_core::lrc::{parse_lrc, parse_ttml, Lyrics};

const API: &str = "https://lrclib.net/api";
/// The word-timed catalog (Apple-style TTML), a static GitHub file tree.
const AMLL_API: &str = "https://raw.githubusercontent.com/amll-dev/amll-ttml-db/main/am-lyrics";
const AMLL_INDEX: &str =
    "https://raw.githubusercontent.com/amll-dev/amll-ttml-db/main/am-lyrics/index.jsonl";
/// The catalog is refreshed this often.
const AMLL_INDEX_TTL_S: u64 = 7 * 24 * 60 * 60;
/// Word-timed files kept on disk.
const AMLL_KEEP: usize = 100;
/// A song that had no lyrics is not asked for again for this long.
/// A song that had no lyrics is asked for again after this long: a transient
/// network failure must not hide a sheet for a week, and LRCLIB's catalog
/// grows. The name is versioned so a fix (a new provider, a better match)
/// clears every old miss.
const MISS_TTL_S: u64 = 24 * 60 * 60;
const MISS_FILE: &str = "miss-v2.tsv";
/// LRCLIB asks apps to name themselves.
const USER_AGENT: &str = concat!("notch/", env!("CARGO_PKG_VERSION"), " (LRCLIB)");
/// At least a second between two requests.
const MIN_GAP: Duration = Duration::from_secs(1);
/// A lookup's HTTP timeout.
const TIMEOUT_S: &str = "6";
/// Stub lyric sheets (a title, a lone note) are not lyrics.
const MIN_LINES: usize = 4;
/// The disk cache is pruned to `CACHE_KEEP` once it passes `CACHE_MAX`.
const CACHE_MAX: usize = 2000;
const CACHE_KEEP: usize = 1600;

/// The identity of a track: the words. The length is *not* part of it
/// (browsers report it late, inconsistently or as an unknown sentinel, and it
/// made the same song lose its fetched lyrics when the number changed), and
/// neither is the player: a song fetched in one is the same song in the next.
/// The duration stays in the lookup query.
pub fn track_key(media: &MediaSession) -> String {
    format!(
        "{}|{}|{}",
        media.title.trim(),
        media.artist.trim(),
        album_core(&media.album)
    )
}

/// An album without the store's `" - Single"`/`" - EP"` suffix: players
/// disagree on it, and it only splits the cache.
fn album_core(album: &str) -> &str {
    let album = album.trim();
    for suffix in [" - single", " - ep"] {
        let Some(at) = album.len().checked_sub(suffix.len()) else {
            continue;
        };
        let Some(tail) = album.get(at..) else {
            continue;
        };
        if tail.eq_ignore_ascii_case(suffix) {
            return album[..at].trim_end();
        }
    }
    album
}

/// The cached lyrics for a track, for the render modes (the app asks the
/// worker instead). A sheet for a longer edit is refused here too.
pub fn cached(key: &str, duration_s: u32) -> Option<Lyrics> {
    let dir = cache_dir()?;
    if let Some(text) = read_ttml_cache(&dir, key) {
        if let Some(lyrics) = usable_ttml(&text).filter(|l| fits_lyrics(l, duration_s)) {
            return Some(lyrics);
        }
    }
    let text = read_cache(&dir, key)?;
    usable(&text).filter(|_| fits(&text, duration_s))
}

/// One track to look up. `key` identifies the track in the app, so a result
/// that arrives after a skip is dropped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrackQuery {
    pub key: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    /// Whole seconds; 0 when the player doesn't report a length.
    pub duration_s: u32,
    /// Try YouTube Music's plain lyrics when nothing timed is found.
    pub youtube: bool,
}

#[derive(Clone, Debug)]
pub struct LyricsResult {
    pub key: String,
    pub lyrics: Option<Lyrics>,
}

pub struct LyricsService {
    tx: mpsc::Sender<TrackQuery>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl LyricsService {
    /// Ask for a track. The worker keeps only the newest queued request.
    pub fn request(&self, query: TrackQuery) {
        let _ = self.tx.send(query);
    }
}

impl Drop for LyricsService {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // Wake a worker parked on `recv`; it joins after the current request.
        let _ = self.tx.send(TrackQuery {
            key: String::new(),
            title: String::new(),
            artist: String::new(),
            album: String::new(),
            duration_s: 0,
            youtube: false,
        });
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Start the worker; results come back through a calloop channel.
pub fn start() -> (LyricsService, Channel<LyricsResult>) {
    let (tx, rx) = mpsc::channel::<TrackQuery>();
    let (out, results) = channel();
    let stop = Arc::new(AtomicBool::new(false));
    let thread = {
        let stop = Arc::clone(&stop);
        thread::Builder::new()
            .name("lyrics".into())
            .spawn(move || worker(rx, out, stop))
            .ok()
    };
    (LyricsService { tx, stop, thread }, results)
}

fn worker(rx: mpsc::Receiver<TrackQuery>, out: Sender<LyricsResult>, stop: Arc<AtomicBool>) {
    let cache = cache_dir();
    let mut last = Instant::now() - MIN_GAP;
    let mut misses = misses_load(cache.as_deref());
    let mut amll_map: Option<HashMap<(String, String), String>> = None;
    let mut apple = crate::services::apple::Apple::new();
    let mut youtube = crate::services::ytmusic::YouTube::new();
    let mut pending: Option<TrackQuery> = None;
    loop {
        let mut query = match pending.take() {
            Some(query) => query,
            None => match rx.recv() {
                Ok(query) => query,
                Err(_) => break,
            },
        };
        // Skip what a newer request replaced before we even started.
        while let Ok(newer) = rx.try_recv() {
            query = newer;
        }
        if stop.load(Ordering::Relaxed) || query.key.is_empty() {
            break;
        }
        let known_miss = misses
            .get(&query.key)
            .is_some_and(|at| now_s().saturating_sub(*at) < MISS_TTL_S);
        let (lyrics, mut tier) = if known_miss {
            (None, None)
        } else {
            match load(&query, cache.as_deref(), &mut last) {
                Load::Found(lyrics, tier) => {
                    if misses.remove(&query.key).is_some() {
                        misses_save(cache.as_deref(), &misses);
                    }
                    (Some(lyrics), Some(tier))
                }
                Load::Missing => {
                    // Every provider answered: remembering it is safe.
                    misses.insert(query.key.clone(), now_s());
                    misses_save(cache.as_deref(), &misses);
                    (None, None)
                }
                // A failed request is not a verdict: no miss, so the next
                // play asks again.
                Load::Unreachable => (None, None),
            }
        };
        let key = query.key.clone();
        let synced = lyrics.as_ref().is_some_and(|l| l.synced);
        if !send(&out, &key, lyrics) {
            break;
        }
        if tier == Some(Tier::Word) {
            continue;
        }
        if let Ok(newer) = rx.try_recv() {
            pending = Some(newer);
            continue;
        }
        if let Some(upgrade) = amll_timed(&query, &mut amll_map, &mut last) {
            clear_miss(&mut misses, cache.as_deref(), &query.key);
            if !send(&out, &key, Some(upgrade)) {
                break;
            }
            continue;
        }
        if let Ok(newer) = rx.try_recv() {
            pending = Some(newer);
            continue;
        }
        if tier < Some(Tier::Apple) {
            if let Some(upgrade) = apple_lyrics(&query, &mut apple, cache.as_deref()) {
                clear_miss(&mut misses, cache.as_deref(), &query.key);
                if !send(&out, &key, Some(upgrade)) {
                    break;
                }
                tier = Some(Tier::Apple);
            }
        }
        if let Ok(newer) = rx.try_recv() {
            pending = Some(newer);
            continue;
        }
        if query.youtube && !synced && tier.is_none() {
            if let Some(upgrade) = youtube.lyrics_for(&query.title, &query.artist) {
                clear_miss(&mut misses, cache.as_deref(), &query.key);
                if !send(&out, &key, Some(upgrade)) {
                    break;
                }
            }
        }
    }
}

/// The word-timed sheet for a track, from the Apple-style catalog: the index
/// that maps words to an id, then one small file.
fn amll_timed(
    query: &TrackQuery,
    map: &mut Option<HashMap<(String, String), String>>,
    last: &mut Instant,
) -> Option<Lyrics> {
    if map.is_none() {
        *map = Some(amll_map(&amll_load_index(last)?));
    }
    let id = map
        .as_ref()?
        .get(&(normalize(&query.title), normalize(&query.artist)))?
        .clone();
    let dir = amll_dir()?.join("lyrics");
    let file = dir.join(format!("{id}.ttml"));
    if let Ok(text) = fs::read_to_string(&file) {
        let lyrics = parse_ttml(&text);
        if lyrics.lines.iter().any(|l| !l.words.is_empty()) {
            return Some(lyrics);
        }
    }
    let text = http_get(&amll_url(&id), last)?;
    let lyrics = parse_ttml(&text);
    if !lyrics.lines.iter().any(|l| !l.words.is_empty()) {
        return None;
    }
    let _ = fs::create_dir_all(&dir);
    let _ = fs::write(&file, &text);
    prune_amll(&dir);
    fits_lyrics(&lyrics, query.duration_s).then_some(lyrics)
}

fn amll_url(id: &str) -> String {
    format!("{AMLL_API}/{id}.ttml")
}

/// The catalog, from memory, a fresh copy on disk, or GitHub (one 4 MB
/// download a week).
fn amll_load_index(last: &mut Instant) -> Option<String> {
    let dir = amll_dir()?;
    let file = dir.join("index.jsonl");
    let fresh = fs::metadata(&file)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age.as_secs() < AMLL_INDEX_TTL_S);
    if fresh {
        if let Ok(text) = fs::read_to_string(&file) {
            return Some(text);
        }
    }
    match http_get_big(AMLL_INDEX, last) {
        Some(text) if text.len() > 1_000 => {
            let _ = fs::create_dir_all(&dir);
            let tmp = dir.join("index.tmp");
            if fs::write(&tmp, &text).is_ok() {
                let _ = fs::rename(&tmp, &file);
            }
            Some(text)
        }
        // An expired copy beats no lyrics.
        _ => fs::read_to_string(&file).ok(),
    }
}

fn now_s() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Songs that had no lyrics, with when that was tried.
fn misses_load(dir: Option<&Path>) -> HashMap<String, u64> {
    let Some(dir) = dir else {
        return HashMap::new();
    };
    let Ok(text) = fs::read_to_string(dir.join(MISS_FILE)) else {
        return HashMap::new();
    };
    let now = now_s();
    text.lines()
        .filter_map(|line| {
            let (key, at) = line.split_once('\t')?;
            let at: u64 = at.parse().ok()?;
            (now.saturating_sub(at) < MISS_TTL_S).then(|| (key.to_string(), at))
        })
        .collect()
}

fn misses_save(dir: Option<&Path>, misses: &HashMap<String, u64>) {
    let Some(dir) = dir else {
        return;
    };
    let mut text = String::new();
    for (key, at) in misses {
        text.push_str(key);
        text.push('\t');
        text.push_str(&at.to_string());
        text.push('\n');
    }
    let _ = fs::write(dir.join(MISS_FILE), text);
}

fn amll_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))?;
    Some(base.join("notch").join("amll"))
}

/// The catalog as a lookup table, normalised once per load instead of on
/// every track.
fn amll_map(index: &str) -> HashMap<(String, String), String> {
    let mut map = HashMap::new();
    for line in index.lines() {
        let Some(id) = line_id(line) else {
            continue;
        };
        let titles = meta_values(line, "musicName");
        let artists = meta_values(line, "artists");
        for title in titles {
            for artist in &artists {
                map.entry((normalize(title), normalize(artist)))
                    .or_insert_with(|| id.to_string());
            }
        }
    }
    map
}

fn line_id(line: &str) -> Option<&str> {
    let rest = line.trim_start().strip_prefix('{')?.trim_start();
    let rest = rest.strip_prefix("\"id\":\"")?;
    Some(&rest[..rest.find('"')?])
}

/// The first string of a metadata array, e.g. `["musicName",["thank u, next"]]`.
fn meta_values<'a>(line: &'a str, key: &str) -> Vec<&'a str> {
    let pattern = format!("[\"{key}\",[");
    let Some(at) = line.find(&pattern) else {
        return Vec::new();
    };
    let rest = &line[at + pattern.len()..];
    let Some(end) = rest.find(']') else {
        return Vec::new();
    };
    rest[..end]
        .split("\",\"")
        .map(|value| value.trim_matches('"'))
        .collect()
}

fn normalize(text: &str) -> String {
    text.to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn http_get_big(url: &str, last: &mut Instant) -> Option<String> {
    let wait = MIN_GAP.saturating_sub(last.elapsed());
    if wait > Duration::ZERO {
        thread::sleep(wait);
    }
    *last = Instant::now();
    let out = Command::new("curl")
        .args([
            "-fsSL",
            "--max-time",
            "90",
            "--compressed",
            "-A",
            USER_AGENT,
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

fn prune_amll(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .map(|time| (time, path))
        })
        .collect();
    if files.len() <= AMLL_KEEP {
        return;
    }
    files.sort();
    let extra = files.len() - AMLL_KEEP;
    for (_, path) in files.into_iter().take(extra) {
        let _ = fs::remove_file(path);
    }
}

/// A later provider found the song: the miss recorded before the upgrade is
/// no longer true.
fn clear_miss(misses: &mut HashMap<String, u64>, dir: Option<&Path>, key: &str) {
    if misses.remove(key).is_some() {
        misses_save(dir, misses);
    }
}

/// Hand a sheet to the island; `false` when the receiver is gone.
fn send(out: &Sender<LyricsResult>, key: &str, lyrics: Option<Lyrics>) -> bool {
    out.send(LyricsResult {
        key: key.to_string(),
        lyrics,
    })
    .is_ok()
}

/// Timed TTML (Apple's catalog) with enough lines to be worth showing.
fn usable_ttml(text: &str) -> Option<Lyrics> {
    let lyrics = parse_ttml(text);
    (lyrics.synced && lyrics.text_lines() >= MIN_LINES).then_some(lyrics)
}

/// Whether a sheet's words end inside the track.
fn fits_lyrics(lyrics: &Lyrics, duration_s: u32) -> bool {
    if duration_s == 0 {
        return true;
    }
    let last = lyrics.lines.iter().map(|l| l.time_s).fold(0.0, f64::max);
    last <= f64::from(duration_s) + 2.0
}

/// Apple's catalog lyrics for a track, cached as TTML beside the LRC sheets.
fn apple_lyrics(
    query: &TrackQuery,
    apple: &mut crate::services::apple::Apple,
    cache: Option<&Path>,
) -> Option<Lyrics> {
    if !crate::services::apple::Apple::connected() {
        return None;
    }
    let text = apple.lyrics_for(&query.title, &query.artist, &query.album, query.duration_s)?;
    let lyrics = usable_ttml(&text).filter(|l| fits_lyrics(l, query.duration_s))?;
    if let Some(dir) = cache {
        write_ttml_cache(dir, &query.key, &text);
    }
    Some(lyrics)
}

/// What a lookup produced. The difference between the last two decides
/// whether a miss may be remembered: a network failure must be tried again
/// on the next play, never remembered as "this song has no lyrics".
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Tier {
    Line,
    Apple,
    Word,
}

enum Load {
    Found(Lyrics, Tier),
    /// Every provider answered and none had the song.
    Missing,
    /// A request failed (offline, timeout, 5xx): ask again next time.
    Unreachable,
}

/// A local word-timed sheet (TTML or enhanced LRC) wins: it is better than
/// anything LRCLIB can give. Otherwise the cache, LRCLIB, then a local
/// line-level sheet.
fn amll_cached_at(root: &Path, query: &TrackQuery) -> Option<Lyrics> {
    let text = fs::read_to_string(root.join("index.jsonl")).ok()?;
    let map = amll_map(&text);
    let id = map.get(&(normalize(&query.title), normalize(&query.artist)))?;
    let ttml = fs::read_to_string(root.join("lyrics").join(format!("{id}.ttml"))).ok()?;
    let lyrics = parse_ttml(&ttml);
    (lyrics.lines.iter().any(|l| !l.words.is_empty())
        && lyrics.synced
        && lyrics.text_lines() > 0
        && fits_lyrics(&lyrics, query.duration_s))
    .then_some(lyrics)
}

fn cached_sheet(
    query: &TrackQuery,
    cache: Option<&Path>,
    amll_root: Option<&Path>,
) -> Option<(Lyrics, Tier)> {
    if let Some(root) = amll_root {
        if let Some(lyrics) = amll_cached_at(root, query) {
            return Some((lyrics, Tier::Word));
        }
    }
    let dir = cache?;
    if let Some(text) = read_ttml_cache(dir, &query.key) {
        if let Some(lyrics) = usable_ttml(&text).filter(|l| fits_lyrics(l, query.duration_s)) {
            return Some((lyrics, Tier::Apple));
        }
    }
    if let Some(text) = read_cache(dir, &query.key) {
        // A sheet written before the length check may belong to a longer
        // edit; it is fetched again below and overwrites this file.
        if let Some(lyrics) = usable(&text).filter(|_| fits(&text, query.duration_s)) {
            return Some((lyrics, Tier::Line));
        }
    }
    None
}

fn load(query: &TrackQuery, cache: Option<&Path>, last: &mut Instant) -> Load {
    if let Some(lyrics) = local_timed(query) {
        return Load::Found(lyrics, Tier::Word);
    }
    let amll = amll_dir();
    if let Some((lyrics, tier)) = cached_sheet(query, cache, amll.as_deref()) {
        return Load::Found(lyrics, tier);
    }
    match fetch(query, last) {
        Lookup::Found(text) => {
            if let Some(dir) = cache {
                write_cache(dir, &query.key, &text);
            }
            usable(&text).map_or(Load::Missing, |l| Load::Found(l, Tier::Line))
        }
        Lookup::Missing => local_any(query).map_or(Load::Missing, |l| Load::Found(l, Tier::Line)),
        Lookup::Unreachable => {
            local_any(query).map_or(Load::Unreachable, |l| Load::Found(l, Tier::Line))
        }
    }
}

/// The user's own file, either format: `<config>/lyrics/<artist> - <title>`
/// with `.ttml` or `.lrc`. A slash would make a directory; the player's words
/// are otherwise taken as they are.
fn local_dir() -> Option<PathBuf> {
    Some(crate::services::store::path()?.parent()?.join("lyrics"))
}

fn local_names(query: &TrackQuery, ext: &str) -> Vec<String> {
    let clean = |s: &str| s.trim().replace('/', "-");
    let title = clean(&query.title);
    if title.is_empty() {
        return Vec::new();
    }
    let artist = clean(&query.artist);
    let mut names = Vec::new();
    if !artist.is_empty() {
        names.push(format!("{artist} - {title}.{ext}"));
    }
    names.push(format!("{title}.{ext}"));
    names
}

/// Read a local sheet; TTML is tried before LRC.
fn local_read(query: &TrackQuery) -> Option<Lyrics> {
    let dir = local_dir()?;
    for name in local_names(query, "ttml") {
        if let Ok(text) = fs::read_to_string(dir.join(&name)) {
            let lyrics = parse_ttml(&text);
            if lyrics.synced && lyrics.text_lines() > 0 {
                return Some(lyrics);
            }
        }
    }
    for name in local_names(query, "lrc") {
        if let Ok(text) = fs::read_to_string(dir.join(&name)) {
            if let Some(lyrics) = usable(&text) {
                return Some(lyrics);
            }
            let lyrics = parse_lrc(&text);
            if lyrics.synced && lyrics.text_lines() > 0 {
                return Some(lyrics);
            }
        }
    }
    None
}

/// A local sheet carrying real word stamps, if one exists.
fn local_timed(query: &TrackQuery) -> Option<Lyrics> {
    let lyrics = local_read(query)?;
    lyrics
        .lines
        .iter()
        .any(|l| !l.words.is_empty())
        .then_some(lyrics)
}

/// The line-level local sheet, for a song nobody online has.
fn local_any(query: &TrackQuery) -> Option<Lyrics> {
    local_read(query).filter(|l| l.text_lines() >= MIN_LINES)
}

/// Timed lyrics with enough lines to be worth showing.
fn usable(text: &str) -> Option<Lyrics> {
    let lyrics = parse_lrc(text);
    (lyrics.synced && lyrics.text_lines() >= MIN_LINES).then_some(lyrics)
}

enum Lookup {
    Found(String),
    Missing,
    Unreachable,
}

fn fetch(query: &TrackQuery, last: &mut Instant) -> Lookup {
    // `/api/get` is strict about the album and duration; a player's album
    // often differs from LRCLIB's (or its length is the unknown sentinel),
    // and a 404 must not end the lookup before the search.
    // The plain get is the looser one and hits far more often; the full one
    // (album + duration) 404s whenever the player's album differs.
    let mut down = false;
    for url in [get_plain_url(query), get_url(query)] {
        match http_status(&url, last) {
            Ok(Some(body)) => {
                if let Some(text) = json_string(&body, "syncedLyrics") {
                    if usable(&text).is_some() && fits(&text, query.duration_s) {
                        return Lookup::Found(text);
                    }
                }
            }
            Ok(None) => {}
            Err(()) => down = true,
        }
    }
    match http_status(&search_url(query), last) {
        Ok(Some(body)) => match best_sheet(&body, query.duration_s) {
            Some(text) => Lookup::Found(text),
            None if down => Lookup::Unreachable,
            None => Lookup::Missing,
        },
        Ok(None) if down => Lookup::Unreachable,
        Ok(None) => Lookup::Missing,
        Err(()) => Lookup::Unreachable,
    }
}

/// Whether a sheet's words end inside the track. The primary LRCLIB record
/// for "Reminder" claims the 219 s length but stamps its last line 3:47 —
/// every line then runs twelve seconds late against the audio. A search
/// returns several records for the same words; this picks the one whose
/// length matches the player's and whose stamps do not outlast the track.
fn fits(text: &str, duration_s: u32) -> bool {
    if duration_s == 0 {
        return true;
    }
    let last = parse_lrc(text)
        .lines
        .iter()
        .map(|l| l.time_s)
        .fold(0.0, f64::max);
    last <= f64::from(duration_s) + 2.0
}

/// The best sheet from a search response: the record whose length is closest
/// to the player's, falling back to any sheet that still fits the track.
/// Records are split on the object boundary; a string can never contain it
/// unescaped, so no JSON parser is needed for the two fields read here.
fn best_sheet(body: &str, duration_s: u32) -> Option<String> {
    let mut closest: Option<(f64, String)> = None;
    let mut any = None;
    for record in body.split("},{\"id\"").map(str::to_string) {
        let Some(text) = json_string(&record, "syncedLyrics") else {
            continue;
        };
        if usable(&text).is_none() || !fits(&text, duration_s) {
            continue;
        }
        let length = json_f64(&record, "duration").unwrap_or(0.0);
        if duration_s > 0 {
            let diff = (length - f64::from(duration_s)).abs();
            if diff <= 3.0 {
                if closest.as_ref().is_none_or(|(best, _)| diff < *best) {
                    closest = Some((diff, text));
                }
                continue;
            }
        }
        if any.is_none() {
            any = Some(text);
        }
    }
    closest.map(|(_, text)| text).or(any)
}

/// A number under `"key"`; LRCLIB's duration is the only one read.
pub(crate) fn json_f64(body: &str, key: &str) -> Option<f64> {
    let pattern = format!("\"{key}\"");
    let after = body.find(&pattern)? + pattern.len();
    let rest = body[after..].trim_start();
    let rest = rest.strip_prefix(':')?.trim_start();
    let end = rest
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'))
        .unwrap_or(rest.len());
    rest[..end].parse().ok()
}

/// `/api/get` without the album and duration: the exact record when the
/// player's album or length is not LRCLIB's.
fn get_plain_url(query: &TrackQuery) -> String {
    format!(
        "{API}/get?track_name={}&artist_name={}",
        encode(&query.title),
        encode(&query.artist)
    )
}

fn get_url(query: &TrackQuery) -> String {
    let mut url = format!(
        "{API}/get?track_name={}&artist_name={}",
        encode(&query.title),
        encode(&query.artist)
    );
    if !query.album.trim().is_empty() {
        url.push_str(&format!("&album_name={}", encode(&query.album)));
    }
    if query.duration_s > 0 {
        url.push_str(&format!("&duration={}", query.duration_s));
    }
    url
}

fn search_url(query: &TrackQuery) -> String {
    format!(
        "{API}/search?track_name={}&artist_name={}",
        encode(&query.title),
        encode(&query.artist)
    )
}

/// One request, spaced from the one before it (LRCLIB politeness).
/// One request: the body on 200, `Ok(None)` when the server answered that
/// there is nothing (404), `Err(())` when the request itself failed (offline,
/// timeout, 5xx) — the difference between "no lyrics" and "ask again later".
fn http_status(url: &str, last: &mut Instant) -> Result<Option<String>, ()> {
    let wait = MIN_GAP.saturating_sub(last.elapsed());
    if wait > Duration::ZERO {
        thread::sleep(wait);
    }
    *last = Instant::now();
    let out = Command::new("curl")
        .args([
            "-sSL",
            "--max-time",
            TIMEOUT_S,
            "--compressed",
            "-A",
            USER_AGENT,
            "-w",
            "\n%{http_code}",
            "--url",
            url,
        ])
        .stdin(Stdio::null())
        .output()
        .map_err(|_| ())?;
    if !out.status.success() {
        return Err(());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let (body, code) = text.rsplit_once('\n').ok_or(())?;
    match code.trim() {
        "200" => Ok(Some(body.to_string())),
        "404" => Ok(None),
        _ => Err(()),
    }
}

fn http_get(url: &str, last: &mut Instant) -> Option<String> {
    http_status(url, last).ok().flatten()
}

/// Percent-encode everything a URL cannot carry raw (UTF-8 bytes).
pub(crate) fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.trim().bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(char::from(byte))
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/*************************** JSON, just the one field ***************************/

/// The first string value under `"key"` (skipping `null`). LRCLIB's responses
/// are flat; a full JSON parser would be more weight than the two fields
/// worth reading.
pub(crate) fn json_string(body: &str, key: &str) -> Option<String> {
    json_strings(body, key).into_iter().next()
}

/// Every string value under `"key"` in order (a search returns an array).
fn json_strings(body: &str, key: &str) -> Vec<String> {
    let pattern = format!("\"{key}\"");
    let bytes = body.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(found) = body[i..].find(&pattern) {
        let after_key = i + found + pattern.len();
        let mut j = after_key;
        while j < bytes.len() && bytes[j].is_ascii_whitespace() {
            j += 1;
        }
        if bytes.get(j) != Some(&b':') {
            i = after_key;
            continue;
        }
        j += 1;
        while j < bytes.len() && bytes[j].is_ascii_whitespace() {
            j += 1;
        }
        if body[j..].starts_with("null") {
            i = j + 4;
            continue;
        }
        if bytes.get(j) != Some(&b'"') {
            i = j;
            continue;
        }
        match decode_string(body, j + 1) {
            Some((text, end)) => {
                out.push(text);
                i = end;
            }
            None => i = j + 1,
        }
    }
    out
}

/// Decode a JSON string body starting just after its opening quote; returns
/// the text and the index just past its closing quote.
fn decode_string(body: &str, start: usize) -> Option<(String, usize)> {
    let bytes = body.as_bytes();
    let mut out = String::new();
    let mut i = start;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => return Some((out, i + 1)),
            b'\\' => {
                i += 1;
                match *bytes.get(i)? {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\u{8}'),
                    b'f' => out.push('\u{c}'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let hex = std::str::from_utf8(bytes.get(i + 1..i + 5)?).ok()?;
                        let code = u32::from_str_radix(hex, 16).ok()?;
                        i += 4;
                        // A high surrogate needs its low half; a lone one
                        // becomes U+FFFD rather than a panic.
                        let ch = if (0xD800..0xDC00).contains(&code) {
                            let pair = bytes.get(i + 1..i + 3);
                            let low = pair
                                .and_then(|p| std::str::from_utf8(p).ok())
                                .and_then(|s| u32::from_str_radix(s, 16).ok())
                                .filter(|c| (0xDC00..0xE000).contains(c));
                            match low {
                                Some(low) => {
                                    i += 6;
                                    char::from_u32(
                                        0x10000 + ((code - 0xD800) << 10) + (low - 0xDC00),
                                    )
                                }
                                None => None,
                            }
                        } else if (0xDC00..0xE000).contains(&code) {
                            None
                        } else {
                            char::from_u32(code)
                        };
                        out.push(ch.unwrap_or('\u{fffd}'));
                    }
                    _ => out.push('?'),
                }
                i += 1;
            }
            _ => {
                let ch = body[i..].chars().next()?;
                out.push(ch);
                i += ch.len_utf8();
                continue;
            }
        }
    }
    None
}

/******************************* disk cache *******************************/

fn cache_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))?;
    Some(base.join("notch").join("lyrics"))
}

/// FNV-1a: a stable name for a track's cache file, no crate needed.
fn hash(text: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.bytes() {
        h ^= u64::from(byte);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn cache_file(dir: &Path, key: &str) -> PathBuf {
    dir.join(format!("{:016x}.lrc", hash(key)))
}

fn read_cache(dir: &Path, key: &str) -> Option<String> {
    fs::read_to_string(cache_file(dir, key)).ok()
}

/// Apple's TTML, kept apart from the LRC file (`usable` parses LRC only).
/// The `v2` marks the match-by-exact-name fix: sheets written before it may
/// be another take (the first search hit was an acoustic version).
fn ttml_file(dir: &Path, key: &str) -> PathBuf {
    dir.join(format!("{:016x}.v2.ttml", hash(key)))
}

fn read_ttml_cache(dir: &Path, key: &str) -> Option<String> {
    fs::read_to_string(ttml_file(dir, key)).ok()
}

fn write_ttml_cache(dir: &Path, key: &str, text: &str) {
    if fs::create_dir_all(dir).is_ok() {
        let _ = fs::write(ttml_file(dir, key), text);
        prune(dir);
    }
}

fn write_cache(dir: &Path, key: &str, text: &str) {
    if fs::create_dir_all(dir).is_ok() {
        let _ = fs::write(cache_file(dir, key), text);
        prune(dir);
    }
}

/// Keep the lyrics cache bounded: the oldest files go first, so a season of
/// listening does not grow a folder of one-line-per-track files forever.
fn prune(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let modified = entry.metadata().ok()?.modified().ok()?;
            Some((modified, path))
        })
        .collect();
    if files.len() <= CACHE_MAX {
        return;
    }
    files.sort_by_key(|(modified, _)| *modified);
    let drop = files.len().saturating_sub(CACHE_KEEP);
    for (_, path) in files.into_iter().take(drop) {
        let _ = fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_local_lyrics_file_is_named_after_the_words() {
        let query = TrackQuery {
            key: "k".into(),
            title: "Januari".into(),
            artist: "Glenn Fredly".into(),
            album: "Januari".into(),
            duration_s: 240,
            youtube: false,
        };
        assert_eq!(
            local_names(&query, "lrc"),
            ["Glenn Fredly - Januari.lrc", "Januari.lrc"]
        );
        let no_artist = TrackQuery {
            artist: String::new(),
            title: "A/B".into(),
            ..query.clone()
        };
        assert_eq!(local_names(&no_artist, "lrc"), ["A-B.lrc"]);
        assert_eq!(
            local_names(&query, "ttml"),
            ["Glenn Fredly - Januari.ttml", "Januari.ttml"]
        );
    }

    #[test]
    fn the_word_timed_catalog_finds_the_track() {
        let index = concat!(
            r#"{"id":"1450330686","metadata":[["album",["thank u, next"]],"#,
            r#"["artists",["Ariana Grande"]],["musicName",["thank u, next"]]]}"#,
            "\n",
            r#"{"id":"ZZZ","metadata":[["artists",["Other"]],["musicName",["thank u, next"]]]}"#,
        );
        let map = amll_map(index);
        assert_eq!(
            map.get(&("thank u, next".to_string(), "ariana grande".to_string()))
                .map(String::as_str),
            Some("1450330686")
        );
        assert_eq!(
            amll_url("1450330686"),
            "https://raw.githubusercontent.com/amll-dev/amll-ttml-db/main/am-lyrics/1450330686.ttml"
        );
        assert!(!map.contains_key(&("thank u, next".to_string(), "nobody".to_string())));
    }

    #[test]
    fn the_key_ignores_the_player_and_the_store_suffix() {
        let session = |player: &str, album: &str| MediaSession {
            player: player.into(),
            status: notch_core::data::media::Playback::Playing,
            title: "Song".into(),
            artist: "Artist".into(),
            album: album.into(),
            art_url: None,
            position_us: 0,
            length_us: 0,
            controls: Default::default(),
            art: None,
        };
        let chromium = session("chromium", "Album - Single");
        let spotify = session("spotify", "Album");
        assert_eq!(track_key(&chromium), track_key(&spotify));
        assert_eq!(track_key(&chromium), "Song|Artist|Album");
        assert_ne!(
            track_key(&chromium),
            track_key(&session("chromium", "Other"))
        );
    }

    #[test]
    fn a_query_is_percent_encoded() {
        assert_eq!(encode("Takkan Terganti"), "Takkan%20Terganti");
        assert_eq!(encode(" a&b/ç "), "a%26b%2F%C3%A7");
        assert_eq!(encode("plain-name_1.0~"), "plain-name_1.0~");
    }

    #[test]
    fn the_get_url_carries_the_track() {
        let q = TrackQuery {
            key: "k".into(),
            title: "Song".into(),
            artist: "Artist".into(),
            album: "Album".into(),
            duration_s: 201,
            youtube: false,
        };
        let url = get_url(&q);
        assert!(url.contains("track_name=Song"));
        assert!(url.contains("artist_name=Artist"));
        assert!(url.contains("album_name=Album"));
        assert!(url.contains("duration=201"));
    }

    #[test]
    fn a_plain_get_url_leaves_the_album_out() {
        let q = TrackQuery {
            key: "k".into(),
            title: "Song".into(),
            artist: "Artist".into(),
            album: "Album".into(),
            duration_s: 201,
            youtube: false,
        };
        let url = get_plain_url(&q);
        assert!(url.contains("track_name=Song"));
        assert!(url.contains("artist_name=Artist"));
        assert!(!url.contains("album_name"));
        assert!(!url.contains("duration"));
    }

    #[test]
    fn the_synced_field_is_read_from_a_flat_object() {
        let body = r#"{"id":1,"syncedLyrics":"[00:01.00]a\n[00:02.00]b","plainLyrics":"x"}"#;
        assert_eq!(
            json_string(body, "syncedLyrics").as_deref(),
            Some("[00:01.00]a\n[00:02.00]b")
        );
    }

    #[test]
    fn a_null_field_is_skipped_for_a_later_one() {
        let body = r#"{"syncedLyrics":null,"syncedLyrics":"[00:01.00]b"}"#;
        assert_eq!(
            json_string(body, "syncedLyrics").as_deref(),
            Some("[00:01.00]b")
        );
    }

    #[test]
    fn every_result_in_a_search_is_read_in_order() {
        let body = r#"[{"syncedLyrics":null},{"syncedLyrics":"one"},{"syncedLyrics":"two"}]"#;
        assert_eq!(json_strings(body, "syncedLyrics"), ["one", "two"]);
    }

    #[test]
    fn escapes_and_unicode_are_decoded() {
        let body = r#"{"syncedLyrics":"[00:01.00]say \"hi\"\\n[00:02.00]ç…\u00e9"}"#;
        let text = json_string(body, "syncedLyrics").unwrap();
        assert_eq!(text, "[00:01.00]say \"hi\"\\n[00:02.00]ç…é");
    }

    #[test]
    fn a_stub_is_not_lyrics() {
        assert!(usable("[00:01.00]a\n[00:02.00]b").is_none());
        assert!(usable("[00:01.00]a\n[00:02.00]b\n[00:03.00]c\n[00:04.00]d").is_some());
        assert!(usable("just words\nmore words").is_none(), "needs timings");
    }

    #[test]
    fn a_sheet_that_sings_past_the_end_does_not_fit() {
        // LRCLIB's primary "Reminder" record: 219 s long, but its last words
        // are stamped 3:47 — every line runs twelve seconds late.
        let late = "[00:23.30]a\n[00:26.19]b\n[00:29.37]c\n[00:32.07]d\n[03:47.58]";
        let right = "[00:11.22]a\n[00:14.29]b\n[00:17.23]c\n[00:20.42]d\n[03:35.31]";
        assert!(!fits(late, 219));
        assert!(fits(right, 219));
        assert!(fits(late, 231), "it was written for the longer edit");
        assert!(fits(late, 0), "no length known, nothing to judge");
    }

    #[test]
    fn a_search_picks_the_record_whose_length_and_end_fit_the_track() {
        let body = concat!(
            r#"[{"id":1,"duration":219,"syncedLyrics":"[00:23.30]a\n[00:26.19]b\n[00:29.37]c\n[00:32.07]d\n[03:47.58]"}"#,
            r#",{"id":2,"duration":219,"syncedLyrics":"[00:11.22]a\n[00:14.29]b\n[00:17.23]c\n[00:20.42]d\n[03:35.31]"}"#,
            r#",{"id":3,"duration":231,"syncedLyrics":"[00:23.30]a\n[00:26.19]b\n[00:29.37]c\n[00:32.07]d\n[03:47.58]"}]"#
        );
        let chosen = best_sheet(body, 219).expect("a sheet");
        assert!(chosen.starts_with("[00:11.22]"), "got {chosen:?}");
        assert!(best_sheet(body, 60).is_none(), "nothing ends inside 60 s");
    }

    #[test]
    fn cached_sheets_are_ranked_by_tier_not_by_file_kind() {
        let root = std::env::temp_dir().join(format!("notch-lyrics-tier-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let cache = root.join("lyrics");
        let amll = root.join("amll");
        let _ = fs::create_dir_all(amll.join("lyrics"));
        let _ = fs::create_dir_all(&cache);
        let query = TrackQuery {
            key: "Song|Artist|Album".into(),
            title: "Song".into(),
            artist: "Artist".into(),
            album: "Album".into(),
            duration_s: 200,
            youtube: false,
        };
        let index = r#"{"id":"42","metadata":[["artists",["Artist"]],["musicName",["Song"]]]}"#;
        fs::write(amll.join("index.jsonl"), index).unwrap();
        let ttml = |word: bool| {
            if word {
                r#"<p begin="1.0" end="2.0"><span begin="1.0" end="2.0">one</span></p><p begin="3.0" end="4.0"><span begin="3.0" end="4.0">two</span></p><p begin="5.0" end="6.0"><span begin="5.0" end="6.0">three</span></p><p begin="7.0" end="8.0"><span begin="7.0" end="8.0">four</span></p>"#
            } else {
                r#"<p begin="1.0" end="2.0">one</p><p begin="3.0" end="4.0">two</p><p begin="5.0" end="6.0">three</p><p begin="7.0" end="8.0">four</p>"#
            }
        };
        fs::write(amll.join("lyrics").join("42.ttml"), ttml(true)).unwrap();
        write_ttml_cache(&cache, &query.key, ttml(false));
        write_cache(
            &cache,
            &query.key,
            "[00:01.00]one\n[00:03.00]two\n[00:05.00]three\n[00:07.00]four\n",
        );
        let (_, tier) = cached_sheet(&query, Some(&cache), Some(&amll)).unwrap();
        assert_eq!(tier, Tier::Word);
        fs::remove_file(amll.join("lyrics").join("42.ttml")).unwrap();
        let (_, tier) = cached_sheet(&query, Some(&cache), Some(&amll)).unwrap();
        assert_eq!(tier, Tier::Apple);
        fs::remove_file(ttml_file(&cache, &query.key)).unwrap();
        let (_, tier) = cached_sheet(&query, Some(&cache), Some(&amll)).unwrap();
        assert_eq!(tier, Tier::Line);
        assert!(Tier::Line < Tier::Apple && Tier::Apple < Tier::Word);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn the_cache_keeps_a_track_under_a_stable_name() {
        let dir = std::env::temp_dir().join(format!("notch-lyrics-{}", std::process::id()));
        let key = "firefox|Song|Artist|Album|201";
        assert_eq!(cache_file(&dir, key), cache_file(&dir, key));
        assert_ne!(cache_file(&dir, key), cache_file(&dir, "other"));
        assert!(read_cache(&dir, key).is_none());
        write_cache(&dir, key, "[00:01.00]a\n");
        assert_eq!(read_cache(&dir, key).as_deref(), Some("[00:01.00]a\n"));
        let _ = fs::remove_dir_all(dir);
    }
}
