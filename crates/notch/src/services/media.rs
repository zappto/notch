//! Now playing, through `playerctl`'s MPRIS follow stream.
//!
//! One thread runs `playerctl -a -F -f … metadata`, which prints a line
//! whenever any player's metadata changes. Every player's latest session is
//! kept and one is sent to the UI through a calloop channel: the one playing
//! (sticking with the shown one while it plays), else the shown one, else any
//! — the reference's own rule. `playerctld` is not used: it followed the most
//! recently *updated* player, so a paused browser could take the island from
//! a playing one. A player that stays silent (some do not announce the
//! position moving) is read once more by [`MediaService::refresh`], which the
//! app asks for only after ten quiet seconds.
//!
//! `playerctl` exits when no player is running. The thread then waits a few
//! seconds and tries again, so a player started after the island is still
//! picked up (the reference watches the session list for this).
//!
//! Position is the player's own `Position` at the moment of the line, in
//! microseconds; the page interpolates it while playing (MPRIS sends no
//! position signal).

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use calloop::channel::{channel, Channel, Sender};
use notch_core::geom::Color;

/// The separator for the format line. A unit separator cannot appear in a
/// title, artist or album name in practice.
const SEP: char = '\u{1f}';
/// A length or position beyond a day is a player's "unknown" sentinel
/// (Chromium sends `i64::MAX` as `mpris:length`), not a real span.
const MAX_SPAN_US: i64 = 24 * 60 * 60 * 1_000_000;

fn sane_span(us: i64) -> i64 {
    if (0..=MAX_SPAN_US).contains(&us) {
        us
    } else {
        0
    }
}
/// How long to wait before looking for a player again after `playerctl` ends.
const RETRY: Duration = Duration::from_secs(3);

pub use notch_core::data::media::{Artwork, Controls, MediaSession, Playback};

fn parse_playback(text: &str) -> Playback {
    match text.trim() {
        "Playing" => Playback::Playing,
        "Paused" => Playback::Paused,
        _ => Playback::Stopped,
    }
}

/// Parse one `playerctl` format line (`metadata.rs`'s fields, in this order).
pub fn parse_line(line: &str) -> Option<MediaSession> {
    let mut parts = line.split(SEP);
    let name = parts.next()?.trim();
    // `playerInstance` is the name playerctl addresses by, instance included
    // (`firefox.instance_1_1708`); a player without one reports the name.
    let instance = parts.next().unwrap_or("").trim();
    let player = if instance.is_empty() {
        name.to_string()
    } else {
        instance.to_string()
    };
    if player.is_empty() {
        return None;
    }
    let status = parse_playback(parts.next()?);
    let title = parts.next().unwrap_or("").to_string();
    let artist = parts.next().unwrap_or("").to_string();
    let album = parts.next().unwrap_or("").to_string();
    let art = parts.next().unwrap_or("").trim();
    let position_us = sane_span(parts.next().unwrap_or("0").parse().unwrap_or(0.0) as i64);
    let length_us = sane_span(parts.next().unwrap_or("0").parse().unwrap_or(0.0) as i64);
    Some(MediaSession {
        player,
        status,
        title,
        artist,
        album,
        art_url: (!art.is_empty()).then(|| art.to_string()),
        position_us,
        length_us,
        controls: Controls::default(),
        art: None,
    })
}

/// The player's own MPRIS flags, one read per metadata line, on the service's
/// own thread. A player that does not answer keeps every button on.
fn read_controls(bus: &zbus::blocking::Connection, player: &str) -> Controls {
    // playerctl names a player by its bus name without the MPRIS prefix.
    let dest = format!("org.mpris.MediaPlayer2.{player}");
    let Ok(proxy) = zbus::blocking::Proxy::new(
        bus,
        dest.as_str(),
        "/org/mpris/MediaPlayer2",
        "org.mpris.MediaPlayer2.Player",
    ) else {
        return Controls::default();
    };
    let flag = |name: &str| proxy.get_property::<bool>(name).unwrap_or(false);
    Controls {
        prev: flag("CanGoPrevious"),
        next: flag("CanGoNext"),
        play_pause: flag("CanPlay") || flag("CanPause"),
        seek: flag("CanSeek"),
    }
}

/// The art for `url`, decoded at most once per URL. Only successes are
/// cached: a browser extension names a cover file before writing it, and the
/// next line (or the retry below) then loads the real picture. Caching the
/// miss left the note tile for the whole track.
fn cached_art(url: &Option<String>, cache: &mut Option<(String, Artwork)>) -> Option<Artwork> {
    let url = url.as_deref()?;
    if let Some((known, art)) = cache {
        if known == url {
            return Some(art.clone());
        }
    }
    let art = load_art(url)?;
    *cache = Some((url.to_string(), art.clone()));
    Some(art)
}

/// Read a cover file, giving a player a moment to finish writing it (the
/// file is named in the metadata before it lands).
fn read_cover(path: &std::path::Path) -> Option<Vec<u8>> {
    for attempt in 0..4 {
        if let Ok(bytes) = fs::read(path) {
            return Some(bytes);
        }
        if attempt < 3 {
            thread::sleep(Duration::from_millis(150));
        }
    }
    None
}

/// Load and decode a `file://` or `http(s)://` picture. The download is a
/// small one-off on a track change (a few hundred KB at most); a player that
/// names neither scheme gets the note tile.
fn load_art(url: &str) -> Option<Artwork> {
    let bytes = if let Some(path) = file_path(url) {
        read_cover(&path)?
    } else if url.starts_with("http://") || url.starts_with("https://") {
        // `curl` is already on the system; a client in this binary would add
        // TLS and HTTP weight to a program that sits on screen all day.
        let out = Command::new("curl")
            .args(["-fsSL", "--max-time", "5", "--max-filesize", "8388608", url])
            .stdin(Stdio::null())
            .output()
            .ok()?;
        out.status.success().then_some(out.stdout)?
    } else {
        return None;
    };
    decode_art(&bytes)
}

/// Decode a PNG or JPEG cover.
fn decode_art(bytes: &[u8]) -> Option<Artwork> {
    let image = image::load_from_memory(bytes).ok()?;
    // 128 px is plenty for the 20 px pill and the 72 px page; keeping large
    // cover art would cost megabytes per track. Small art is left alone
    // rather than blown up.
    let image = if image.width() > 128 || image.height() > 128 {
        image.thumbnail(128, 128)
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
        rgba: Arc::new(rgba),
    })
}

fn file_path(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file://")?;
    // `file:///path` has an empty host; `file://host/path` is not local.
    let path = rest.strip_prefix('/')?;
    let encoded = format!("/{path}");
    let mut out = Vec::with_capacity(encoded.len());
    let bytes = encoded.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    Some(PathBuf::from(String::from_utf8(out).ok()?))
}

/// The average colour of the opaque pixels; a grey cover gives a grey
/// accent, which is what the reference takes from its art too.
pub(crate) fn average_colour(rgba: &[u8]) -> Color {
    let mut sum = [0u64; 3];
    let mut n = 0u64;
    for px in rgba.chunks_exact(4) {
        if px[3] < 16 {
            continue;
        }
        sum[0] += u64::from(px[0]);
        sum[1] += u64::from(px[1]);
        sum[2] += u64::from(px[2]);
        n += 1;
    }
    if n == 0 {
        return Color::rgba(255, 255, 255, 160);
    }
    Color::rgb((sum[0] / n) as u8, (sum[1] / n) as u8, (sum[2] / n) as u8)
}

/// A transport request for the player (`commands.rs`'s `MediaCmd`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MediaCommand {
    Prev,
    PlayPause,
    Next,
    /// A position in microseconds.
    Seek(i64),
}

/// The `playerctl` arguments for a request, so the shape is testable.
fn arguments(player: Option<&str>, command: MediaCommand) -> Vec<String> {
    let mut args: Vec<String> = Vec::new();
    if let Some(player) = player {
        // Without this, `playerctl` acts on its own idea of the active
        // player: pausing the island paused a paused Apple Music tab in
        // another browser instead of the Spotify song it was showing.
        args.push("--player".into());
        args.push(player.to_string());
    }
    match command {
        MediaCommand::Prev => args.push("previous".into()),
        MediaCommand::PlayPause => args.push("play-pause".into()),
        MediaCommand::Next => args.push("next".into()),
        MediaCommand::Seek(us) => {
            args.push("position".into());
            args.push(format!("{:.3}", us.max(0) as f64 / 1e6));
        }
    }
    args
}

/// Ask the player to do something. One short-lived `playerctl` per press,
/// reaped on its own thread so a click never blocks a frame.
pub fn send(player: Option<&str>, command: MediaCommand) {
    let args = arguments(player, command);
    let _ = thread::Builder::new()
        .name("media-cmd".into())
        .spawn(move || {
            let _ = Command::new("playerctl")
                .args(args)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        });
}

/// The watcher's child, so `Drop` can end it.
pub struct MediaService {
    /// A clone of the follow stream's sender, for the on-demand read.
    tx: Sender<Option<MediaSession>>,
    child: Arc<Mutex<Option<Child>>>,
    /// The player currently shown, for the on-demand read.
    current: Arc<Mutex<Option<String>>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    /// Restarts the follow stream when the player list changes: a player
    /// started or quit after `playerctl -a -F` had resolved its set.
    watchdog: Option<JoinHandle<()>>,
}

/// Start watching. The receiver may stay empty while no player runs.
pub fn start() -> (MediaService, Channel<Option<MediaSession>>) {
    let (tx, rx): (Sender<Option<MediaSession>>, Channel<Option<MediaSession>>) = channel();
    let child = Arc::new(Mutex::new(None));
    let stop = Arc::new(AtomicBool::new(false));
    let current: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let known: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let restart = Arc::new(AtomicBool::new(false));
    let watchdog = {
        let stop = Arc::clone(&stop);
        let child = Arc::clone(&child);
        let known = Arc::clone(&known);
        let restart = Arc::clone(&restart);
        thread::spawn(move || watch_players(child, known, restart, stop))
    };
    let follow_tx = tx.clone();
    let thread = {
        let child = Arc::clone(&child);
        let stop = Arc::clone(&stop);
        let current = Arc::clone(&current);
        let known = Arc::clone(&known);
        let restart = Arc::clone(&restart);
        thread::spawn(move || watch(follow_tx, child, current, known, restart, stop))
    };
    (
        MediaService {
            tx,
            child,
            current,
            stop,
            thread: Some(thread),
            watchdog: Some(watchdog),
        },
        rx,
    )
}

fn format_line() -> String {
    format!(
        "{{{{playerName}}}}{SEP}{{{{playerInstance}}}}{SEP}{{{{status}}}}{SEP}{{{{title}}}}{SEP}{{{{artist}}}}{SEP}{{{{album}}}}{SEP}{{{{mpris:artUrl}}}}{SEP}{{{{position}}}}{SEP}{{{{mpris:length}}}}"
    )
}

/// One synchronous read of a player, for the render modes (the running app
/// never calls this: it follows the stream above). `player` picks one by MPRIS
/// name; otherwise playerctl picks.
pub fn read_once(player: Option<&str>) -> Option<MediaSession> {
    let format = format_line();
    let mut command = Command::new("playerctl");
    if let Some(player) = player {
        command.args(["--player", player]);
    }
    let out = command.args(["-f", &format, "metadata"]).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let line = String::from_utf8_lossy(&out.stdout);
    let mut session = parse_line(line.trim_end_matches(['\n', '\r']))?;
    if let Ok(bus) = zbus::blocking::Connection::session() {
        session.controls = read_controls(&bus, &session.player).offered(session.length_us);
    }
    if let Some(url) = session.art_url.as_deref() {
        session.art = load_art(url);
    }
    Some(session)
}

fn watch(
    tx: Sender<Option<MediaSession>>,
    child: Arc<Mutex<Option<Child>>>,
    current: Arc<Mutex<Option<String>>>,
    known: Arc<Mutex<Vec<String>>>,
    restart: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
) {
    let format = format_line();
    while !stop.load(Ordering::Relaxed) {
        restart.store(false, Ordering::Relaxed);
        let mut command = Command::new("playerctl");
        command
            .args(["-a", "-F", "-f", &format, "metadata"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let Ok(mut process) = command.spawn() else {
            break;
        };
        let Some(stdout) = process.stdout.take() else {
            break;
        };
        if let Ok(mut slot) = child.lock() {
            *slot = Some(process);
        }
        // The players this stream resolved, so the watchdog can notice a
        // player that starts or quits later (the stream does not re-scan).
        if let Ok(list) = Command::new("playerctl").arg("-l").output() {
            let mut names: Vec<String> = String::from_utf8_lossy(&list.stdout)
                .lines()
                .map(|line| line.trim().to_string())
                .filter(|line| !line.is_empty())
                .collect();
            names.sort();
            if let Ok(mut slot) = known.lock() {
                *slot = names;
            }
        }
        let mut sessions: Vec<MediaSession> = Vec::new();
        let mut shown: Option<String> = None;
        let mut last: Option<MediaSession> = None;
        let mut art: Option<(String, Artwork)> = None;
        // One session-bus connection for this stream's lifetime; without it
        // the buttons stay on.
        let bus = zbus::blocking::Connection::session().ok();
        // `playerctl -a -F` does not print every player's current state when
        // it starts (it can print one and skip the rest), so a player that
        // was already playing is missed until it next changes. Read every
        // player once, then follow the changes.
        let mut start = Command::new("playerctl");
        start
            .args(["-a", "-f", &format, "metadata"])
            .stderr(Stdio::null());
        if let Ok(out) = start.output() {
            for line in String::from_utf8_lossy(&out.stdout).lines() {
                if !ingest(
                    line,
                    &mut sessions,
                    &mut shown,
                    &mut last,
                    &mut art,
                    bus.as_ref(),
                    &current,
                    &tx,
                ) {
                    return;
                }
            }
        }
        for line in BufReader::new(stdout).lines() {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let Ok(line) = line else { break };
            if !ingest(
                &line,
                &mut sessions,
                &mut shown,
                &mut last,
                &mut art,
                bus.as_ref(),
                &current,
                &tx,
            ) {
                return;
            }
        }
        // The stream ended and the watchdog did not restart it: no player is
        // left, so the island must stop showing one.
        let restarted = restart.swap(false, Ordering::Relaxed);
        if !restarted {
            if let Ok(mut slot) = current.lock() {
                *slot = None;
            }
            if tx.send(None).is_err() {
                return;
            }
        }
        if let Ok(mut slot) = child.lock() {
            if let Some(mut process) = slot.take() {
                let _ = process.kill();
                let _ = process.wait();
            }
        }
        // A restart (a player started or quit) is rebuilt at once; only the
        // no-player case waits before looking again.
        if !restarted {
            for _ in 0..(RETRY.as_millis() / 100) {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

/// The session to show: the one playing (keeping the shown one while it
/// plays), else the shown one, else any — the reference's `pick_session`.
fn pick_session<'a>(sessions: &'a [MediaSession], shown: Option<&str>) -> Option<&'a MediaSession> {
    let playing = |s: &MediaSession| s.status == Playback::Playing;
    if let Some(name) = shown {
        if let Some(s) = sessions.iter().find(|s| s.player == name && playing(s)) {
            return Some(s);
        }
    }
    if let Some(s) = sessions.iter().find(|s| playing(s)) {
        return Some(s);
    }
    if let Some(name) = shown {
        if let Some(s) = sessions.iter().find(|s| s.player == name) {
            return Some(s);
        }
    }
    sessions.first()
}

/// Fold one `playerctl` line into the stream's view of the players and hand
/// the island the session to show. `false` means the channel is gone.
#[allow(clippy::too_many_arguments)]
fn ingest(
    line: &str,
    sessions: &mut Vec<MediaSession>,
    shown: &mut Option<String>,
    last: &mut Option<MediaSession>,
    art: &mut Option<(String, Artwork)>,
    bus: Option<&zbus::blocking::Connection>,
    current: &Arc<Mutex<Option<String>>>,
    tx: &Sender<Option<MediaSession>>,
) -> bool {
    let Some(mut session) = parse_line(line) else {
        return true;
    };
    if let Some(bus) = bus {
        session.controls = read_controls(bus, &session.player).offered(session.length_us);
    }
    session.art = cached_art(&session.art_url, art);
    if let Some(i) = sessions.iter().position(|s| s.player == session.player) {
        sessions.remove(i);
    }
    sessions.insert(0, session);
    let chosen = pick_session(sessions, shown.as_deref()).cloned();
    *shown = chosen.as_ref().map(|s| s.player.clone());
    if let Ok(mut slot) = current.lock() {
        *slot = shown.clone();
    }
    if chosen == *last {
        return true;
    }
    *last = chosen.clone();
    tx.send(chosen).is_ok()
}

/// The player list the follow stream resolved, so a player that starts or
/// quits after that is noticed: the stream is ended and rebuilt (a few
/// milliseconds) instead of missing the change. One `playerctl -l` every two
/// seconds, and only while a player exists.
fn watch_players(
    child: Arc<Mutex<Option<Child>>>,
    known: Arc<Mutex<Vec<String>>>,
    restart: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
) {
    while !stop.load(Ordering::Relaxed) {
        for _ in 0..20 {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            thread::sleep(Duration::from_millis(100));
        }
        // A failed listing is a local problem, not the player leaving.
        let Ok(out) = Command::new("playerctl").arg("-l").output() else {
            continue;
        };
        let mut now: Vec<String> = String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(|line| line.trim().to_string())
            .filter(|line| !line.is_empty())
            .collect();
        now.sort();
        let same = known.lock().map(|k| *k == now).unwrap_or(true);
        if same {
            continue;
        }
        restart.store(true, Ordering::Relaxed);
        if let Ok(mut slot) = child.lock() {
            if let Some(mut process) = slot.take() {
                let _ = process.kill();
                let _ = process.wait();
            }
        }
    }
}

impl MediaService {
    /// Read the player once more when its follow stream has gone quiet. One
    /// short-lived thread and one `playerctl`, no persistent cost.
    pub fn refresh(&self) {
        let tx = self.tx.clone();
        let player = self.current.lock().ok().and_then(|slot| slot.clone());
        let _ = thread::Builder::new()
            .name("media-refresh".into())
            .spawn(move || {
                if let Some(session) = read_once(player.as_deref()) {
                    let _ = tx.send(Some(session));
                }
            });
    }
}

impl Drop for MediaService {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(mut process) = self.child.lock().ok().and_then(|mut slot| slot.take()) {
            let _ = process.kill();
            let _ = process.wait();
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        if let Some(watchdog) = self.watchdog.take() {
            let _ = watchdog.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line() -> String {
        [
            "firefox",
            "firefox.instance_1",
            "Playing",
            "Takkan Terganti",
            "Kahitna",
            "Album",
            "file:///tmp/a.png",
            "5000000",
            "205000000",
        ]
        .join(&SEP.to_string())
    }

    fn pickable(player: &str, status: Playback) -> MediaSession {
        MediaSession {
            player: player.into(),
            status,
            title: "Song".into(),
            artist: "Artist".into(),
            album: "Album".into(),
            art_url: None,
            position_us: 0,
            length_us: 0,
            controls: Controls::default(),
            art: None,
        }
    }

    #[test]
    fn a_paused_player_does_not_take_the_island_from_a_playing_one() {
        // Newest first: the paused browser updated last, as it did live.
        let sessions = [
            pickable("firefox", Playback::Paused),
            pickable("chromium", Playback::Playing),
        ];
        let chosen = pick_session(&sessions, Some("firefox")).unwrap();
        assert_eq!(chosen.player, "chromium");
    }

    #[test]
    fn the_shown_player_keeps_the_island_while_it_plays() {
        let sessions = [
            pickable("chromium", Playback::Playing),
            pickable("firefox", Playback::Playing),
        ];
        assert_eq!(
            pick_session(&sessions, Some("chromium")).unwrap().player,
            "chromium"
        );
    }

    #[test]
    fn with_nothing_playing_the_shown_player_stays() {
        let sessions = [
            pickable("firefox", Playback::Paused),
            pickable("chromium", Playback::Paused),
        ];
        assert_eq!(
            pick_session(&sessions, Some("chromium")).unwrap().player,
            "chromium"
        );
        assert_eq!(pick_session(&sessions, None).unwrap().player, "firefox");
        assert!(pick_session(&[], None).is_none());
    }

    #[test]
    fn a_transport_request_becomes_playerctl_arguments() {
        assert_eq!(arguments(None, MediaCommand::Prev), ["previous"]);
        assert_eq!(arguments(None, MediaCommand::PlayPause), ["play-pause"]);
        assert_eq!(arguments(None, MediaCommand::Next), ["next"]);
        assert_eq!(
            arguments(None, MediaCommand::Seek(83_500_000)),
            ["position", "83.500"]
        );
        assert_eq!(
            arguments(None, MediaCommand::Seek(-5)),
            ["position", "0.000"]
        );
        // The press goes to the player the island shows, not playerctl's
        // own pick.
        assert_eq!(
            arguments(Some("spotify"), MediaCommand::PlayPause),
            ["--player", "spotify", "play-pause"]
        );
    }

    #[test]
    fn a_line_becomes_a_session() {
        let session = parse_line(&line()).unwrap();
        assert_eq!(session.player, "firefox.instance_1");
        assert_eq!(session.status, Playback::Playing);
        assert_eq!(session.title, "Takkan Terganti");
        assert_eq!(session.artist, "Kahitna");
        assert_eq!(session.art_url.as_deref(), Some("file:///tmp/a.png"));
        assert_eq!(
            (session.position_us, session.length_us),
            (5_000_000, 205_000_000)
        );
    }

    #[test]
    fn an_unknown_length_sentinel_is_not_a_day_long_track() {
        let line = format!(
            "chromium{SEP}chromium.instance_1{SEP}Playing{SEP}Song{SEP}Artist{SEP}Album{SEP}{SEP}139750054{SEP}9223372036854775807"
        );
        let session = parse_line(&line).unwrap();
        assert_eq!(session.position_us, 139_750_054);
        assert_eq!(session.length_us, 0, "i64::MAX means unknown");
        let line = format!("x{SEP}{SEP}Playing{SEP}t{SEP}a{SEP}b{SEP}{SEP}-5{SEP}-1");
        let session = parse_line(&line).unwrap();
        assert_eq!((session.position_us, session.length_us), (0, 0));
    }

    #[test]
    fn missing_fields_are_empty_not_an_error() {
        let session = parse_line(&format!("mpv{SEP}{SEP}Paused{SEP}Title")).unwrap();
        assert_eq!(session.status, Playback::Paused);
        assert_eq!(session.artist, "");
        assert_eq!(session.art_url, None);
        assert_eq!(session.position_us, 0);
    }

    #[test]
    fn the_island_follows_a_player_that_starts_playing() {
        // The follow stream can miss a player's first state; `ingest` is what
        // both the start-of-stream read and the stream feed, so the pick has
        // to move on the same rules.
        let (tx, _rx) = calloop::channel::channel();
        let current = Arc::new(Mutex::new(None));
        let (mut sessions, mut shown, mut last, mut art) = (Vec::new(), None, None, None);
        let mut feed = |line: &str| {
            assert!(ingest(
                line,
                &mut sessions,
                &mut shown,
                &mut last,
                &mut art,
                None,
                &current,
                &tx
            ));
            current.lock().unwrap().clone()
        };
        let line = |player: &str, status: &str| {
            format!("{player}{SEP}{player}{SEP}{status}{SEP}Song{SEP}Artist{SEP}Album{SEP}{SEP}0{SEP}1000")
        };
        assert_eq!(
            feed(&line("spotify", "Playing")).as_deref(),
            Some("spotify")
        );
        // A second player starts while the shown one still plays: it waits.
        assert_eq!(
            feed(&line("chromium.instance53906", "Playing")).as_deref(),
            Some("spotify")
        );
        // The shown one pauses: the other takes over.
        assert_eq!(
            feed(&line("spotify", "Paused")).as_deref(),
            Some("chromium.instance53906")
        );
    }

    #[test]
    fn the_instance_is_the_name_the_player_is_addressed_by() {
        // Firefox: `firefox` names it, `firefox.instance_1_1708` reaches it.
        let session = parse_line(&line()).unwrap();
        assert_eq!(session.player, "firefox.instance_1");
        // A player with no instance keeps its name.
        let line = format!("spotify{SEP}{SEP}Paused{SEP}Song");
        assert_eq!(parse_line(&line).unwrap().player, "spotify");
    }

    #[test]
    fn a_picture_is_decoded_and_its_colour_taken() {
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            4,
            4,
            image::Rgba([200, 100, 50, 255]),
        ))
        .write_to(&mut png, image::ImageOutputFormat::Png)
        .unwrap();
        let art = decode_art(png.get_ref()).expect("decoded");
        assert_eq!((art.w, art.h), (4, 4));
        assert_eq!(art.accent, Color::rgb(200, 100, 50));
    }

    #[test]
    fn a_tall_picture_is_shrunk_and_keeps_its_ratio() {
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            256,
            512,
            image::Rgba([10, 20, 30, 255]),
        ))
        .write_to(&mut png, image::ImageOutputFormat::Png)
        .unwrap();
        let art = decode_art(png.get_ref()).expect("decoded");
        assert_eq!((art.w, art.h), (64, 128), "the long side is 128 px");
    }

    #[test]
    fn a_cover_written_after_its_url_is_loaded_on_the_next_line() {
        let path = std::env::temp_dir().join(format!("notch-art-{}.png", std::process::id()));
        let _ = fs::remove_file(&path);
        let url = Some(format!("file://{}", path.display()));
        let mut cache = None;
        assert!(
            cached_art(&url, &mut cache).is_none(),
            "a missing file is not an answer"
        );
        // The extension finishes writing it; a later reading finds it.
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            4,
            4,
            image::Rgba([1, 2, 3, 255]),
        ))
        .write_to(&mut png, image::ImageOutputFormat::Png)
        .unwrap();
        fs::write(&path, png.get_ref()).unwrap();
        let art = cached_art(&url, &mut cache).expect("loaded once the file exists");
        assert_eq!((art.w, art.h), (4, 4));
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn a_percent_encoded_file_path_is_decoded() {
        let path = file_path("file:///tmp/a%20song.png").unwrap();
        assert_eq!(path, PathBuf::from("/tmp/a song.png"));
    }

    #[test]
    fn a_blank_player_is_not_a_session() {
        assert_eq!(parse_line(""), None);
        assert_eq!(parse_line(&format!("{SEP}{SEP}Playing{SEP}Title")), None);
    }
}
