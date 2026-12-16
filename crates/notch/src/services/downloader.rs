//! yt-dlp front end for the Downloads page.
//!
//! One worker thread starts `yt-dlp` per download (the page keeps at most two
//! running), reads its stdout for progress and its stderr for the error line,
//! and reports back over a calloop channel. Nothing runs at rest: no process,
//! no polling. Stop sends the whole process group a signal, so yt-dlp's own
//! ffmpeg goes with it.
//!
//! The link comes from the clipboard (`wl-paste`); the island has no keyboard
//! input. Files go to `XDG_DOWNLOAD_DIR` (else `~/Downloads`), and a stopped
//! download leaves its `.part` file so `--continue` picks it up next time.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use calloop::channel::{channel, Channel};
use notch_core::data::downloads::{self, Line, Mode, Parts};
use notch_core::data::media::Artwork;

use super::appicon;

/// What the page asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// Read the clipboard; `quiet` keeps a missing link from nagging.
    Paste {
        quiet: bool,
    },
    Start {
        id: u64,
        url: String,
        mode: Mode,
    },
    Stop {
        id: u64,
    },
    Open {
        path: String,
    },
    Folder {
        path: String,
    },
    /// Is yt-dlp installed?
    Check,
}

/// What the worker tells the page.
#[derive(Clone, Debug)]
pub enum Event {
    Link { link: Option<String>, quiet: bool },
    Tools(bool),
    Update { id: u64, update: Update },
}

/// One change to a download.
#[derive(Clone, Debug)]
pub enum Update {
    Progress {
        done: u64,
        total: Option<u64>,
        speed: Option<f64>,
        eta_s: Option<u64>,
    },
    Stage,
    /// The item's thumbnail, fetched by a short thread.
    Thumb(Artwork),
    Done {
        path: String,
    },
    Failed(String),
    Stopped,
}

/// The request sender and the event channel the platform inserts.
pub fn start() -> (Sender<Request>, Channel<Event>) {
    let (requests, worker_rx) = mpsc::channel();
    let (tx, events) = channel();
    let worker = Worker {
        tx,
        pids: Arc::new(Mutex::new(HashMap::new())),
        stopped: Arc::new(Mutex::new(HashSet::new())),
    };
    let spawned = thread::Builder::new()
        .name("downloader".into())
        .spawn(move || worker.run(worker_rx));
    if spawned.is_err() {
        // The channel still exists; the page simply never gets an answer.
    }
    (requests, events)
}

struct Worker {
    tx: calloop::channel::Sender<Event>,
    /// The process group of each running download, by job id.
    pids: Arc<Mutex<HashMap<u64, u32>>>,
    /// Jobs the person stopped, so their exit is not reported as a failure.
    stopped: Arc<Mutex<HashSet<u64>>>,
}

impl Worker {
    fn run(self, rx: Receiver<Request>) {
        for request in rx {
            self.handle(request);
        }
    }

    fn handle(&self, request: Request) {
        match request {
            Request::Paste { quiet } => {
                let link = clipboard();
                let _ = self.tx.send(Event::Link { link, quiet });
            }
            Request::Start { id, url, mode } => self.start(id, &url, mode),
            Request::Stop { id } => self.stop(id),
            Request::Open { path } => {
                let _ = Command::new("xdg-open")
                    .arg(&path)
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
            Request::Folder { path } => {
                let folder = Path::new(&path)
                    .parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| PathBuf::from(&path));
                let _ = Command::new("xdg-open")
                    .arg(folder)
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
            Request::Check => {
                let _ = self.tx.send(Event::Tools(find_ytdlp().is_some()));
            }
        }
    }

    fn start(&self, id: u64, url: &str, mode: Mode) {
        let Some(program) = find_ytdlp() else {
            self.fail(id, "yt-dlp is not installed");
            return;
        };
        let folder = download_dir();
        if std::fs::create_dir_all(&folder).is_err() {
            self.fail(id, "Cannot create the Downloads folder");
            return;
        }
        let folder = folder.to_string_lossy().into_owned();
        let ffmpeg = find_tool("ffmpeg");
        let args = downloads::args(url, mode, &folder, ffmpeg.as_deref());
        let mut command = Command::new(&program);
        command
            .args(&args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            // Its own group, so Stop reaches the ffmpeg yt-dlp starts too.
            command.process_group(0);
        }
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(e) => {
                self.fail(id, &format!("yt-dlp could not start: {e}"));
                return;
            }
        };
        let pid = child.id();
        if let Ok(mut pids) = self.pids.lock() {
            pids.insert(id, pid);
        }
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let error = Arc::new(Mutex::new(None::<String>));

        // stderr: yt-dlp's own ERROR line, kept for the failure message. Its
        // thread is joined after the process ends, so the last line is in.
        let error_reader = stderr.map(|err| {
            let slot = error.clone();
            thread::Builder::new()
                .name("yt-dlp-err".into())
                .spawn(move || {
                    for line in BufReader::new(err).lines().map_while(Result::ok) {
                        let line = line.trim();
                        if line.is_empty() {
                            continue;
                        }
                        // Keep the last word yt-dlp said; an ERROR line is
                        // the useful one, but a traceback has no prefix.
                        if let Ok(mut slot) = slot.lock() {
                            *slot = Some(line.chars().take(160).collect());
                        }
                    }
                })
        });

        // stdout: progress, steps, the finished path.
        let tx = self.tx.clone();
        let pids = self.pids.clone();
        let stopped = self.stopped.clone();
        let last_error = error.clone();
        let _ = thread::Builder::new().name("yt-dlp".into()).spawn(move || {
            let mut parts = Parts::default();
            let mut path = None;
            let mut failed = None;
            let mut thumb_started = false;
            if let Some(out) = stdout {
                for line in BufReader::new(out).lines().map_while(Result::ok) {
                    match downloads::parse(&line) {
                        Some(Line::Progress {
                            done,
                            total,
                            speed,
                            eta_s,
                            ..
                        }) => {
                            let (done, total) = parts.apply(done, total);
                            let _ = tx.send(Event::Update {
                                id,
                                update: Update::Progress {
                                    done,
                                    total,
                                    speed,
                                    eta_s,
                                },
                            });
                        }
                        Some(Line::Thumb(url)) => {
                            if !thumb_started {
                                thumb_started = true;
                                let thumb_tx = tx.clone();
                                let _ = thread::Builder::new().name("yt-dlp-thumb".into()).spawn(
                                    move || {
                                        if let Some(art) = fetch_thumb(&url) {
                                            let _ = thumb_tx.send(Event::Update {
                                                id,
                                                update: Update::Thumb(art),
                                            });
                                        }
                                    },
                                );
                            }
                        }
                        Some(Line::Stage { status, .. }) => {
                            if status == "started" {
                                let _ = tx.send(Event::Update {
                                    id,
                                    update: Update::Stage,
                                });
                            }
                        }
                        Some(Line::Done { path: done_path }) => path = Some(done_path),
                        Some(Line::Error(said)) => failed = Some(said),
                        None => {}
                    }
                }
            }
            let status = child.wait();
            if let Some(Ok(reader)) = error_reader {
                let _ = reader.join();
            }
            if let Ok(mut pids) = pids.lock() {
                pids.remove(&id);
            }
            let was_stopped = stopped
                .lock()
                .map(|mut stopped| stopped.remove(&id))
                .unwrap_or(false);
            if was_stopped {
                let _ = tx.send(Event::Update {
                    id,
                    update: Update::Stopped,
                });
                return;
            }
            let said = failed.or_else(|| last_error.lock().ok().and_then(|error| error.clone()));
            let update = match (status, path, said) {
                (Ok(status), Some(path), _) if status.success() => Update::Done { path },
                (_, _, Some(said)) => Update::Failed(said),
                (Ok(status), _, _) => Update::Failed(format!(
                    "yt-dlp failed (exit {})",
                    status.code().unwrap_or(-1)
                )),
                (Err(e), _, _) => Update::Failed(format!("yt-dlp failed: {e}")),
            };
            let _ = tx.send(Event::Update { id, update });
        });
    }

    fn stop(&self, id: u64) {
        if let Ok(mut stopped) = self.stopped.lock() {
            stopped.insert(id);
        }
        let pid = self
            .pids
            .lock()
            .ok()
            .and_then(|pids| pids.get(&id).copied());
        let Some(pid) = pid else {
            let _ = self.tx.send(Event::Update {
                id,
                update: Update::Stopped,
            });
            return;
        };
        signal(pid, "TERM");
        // A process that ignores the polite signal goes two seconds later.
        let pids = self.pids.clone();
        let _ = thread::Builder::new()
            .name("yt-dlp-stop".into())
            .spawn(move || {
                thread::sleep(Duration::from_secs(2));
                if pids.lock().ok().and_then(|pids| pids.get(&id).copied()) == Some(pid) {
                    signal(pid, "KILL");
                }
            });
    }

    fn fail(&self, id: u64, said: &str) {
        let _ = self.tx.send(Event::Update {
            id,
            update: Update::Failed(said.to_string()),
        });
    }
}

/// The item's picture, fetched once with a small, bounded request.
fn fetch_thumb(url: &str) -> Option<Artwork> {
    let url = url.trim();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return None;
    }
    let output = Command::new("curl")
        .args([
            "-fsSL",
            "--max-time",
            "10",
            "--max-filesize",
            "2097152",
            url,
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    decode_thumb(&output.stdout).map(square)
}

/// PNG/JPEG decode, then ImageMagick for the formats the `image` crate here
/// does not carry (YouTube's thumbnails are often WebP).
fn decode_thumb(bytes: &[u8]) -> Option<Artwork> {
    if let Some(art) = appicon::decode(bytes) {
        return Some(art);
    }
    let mut child = Command::new("magick")
        .arg("png:-")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    {
        use std::io::Write;
        let mut stdin = child.stdin.take()?;
        stdin.write_all(bytes).ok()?;
    }
    let output = child.wait_with_output().ok()?;
    if !output.status.success() {
        return None;
    }
    appicon::decode(&output.stdout)
}

/// A square centre crop, so a 16:9 thumbnail fills the row's tile without
/// stretching.
fn square(art: Artwork) -> Artwork {
    let side = art.w.min(art.h);
    if side == 0 || art.w == art.h {
        return art;
    }
    let x0 = (art.w - side) / 2;
    let y0 = (art.h - side) / 2;
    let mut rgba = Vec::with_capacity((side * side * 4) as usize);
    for y in 0..side {
        let start = (((y0 + y) * art.w + x0) * 4) as usize;
        rgba.extend_from_slice(&art.rgba[start..start + (side * 4) as usize]);
    }
    Artwork {
        w: side,
        h: side,
        accent: art.accent,
        rgba: Arc::new(rgba),
    }
}

/// Signal the whole process group `pid` leads, without `unsafe`: procps'
/// `kill` takes the negative pid.
fn signal(pid: u32, name: &str) {
    let _ = Command::new("kill")
        .args([format!("-{name}"), format!("-{pid}")])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// The clipboard's link, when it holds one.
fn clipboard() -> Option<String> {
    let output = Command::new("wl-paste")
        .arg("-n")
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    downloads::link_in(&text)
}

/// yt-dlp from the add-on folder first, then from `PATH`.
fn find_ytdlp() -> Option<PathBuf> {
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".local/share"));
    let addon = data.join("notch/addons/yt-dlp");
    if addon.is_file() {
        return Some(addon);
    }
    find_tool("yt-dlp").map(PathBuf::from)
}

/// A program's path on `PATH`.
fn find_tool(name: &str) -> Option<String> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|file| file.is_file())
        .map(|file| file.to_string_lossy().into_owned())
}

/// `XDG_DOWNLOAD_DIR` from `user-dirs.dirs`, else `~/Downloads`.
fn download_dir() -> PathBuf {
    let home = home();
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"))
        .join("user-dirs.dirs");
    if let Ok(text) = std::fs::read_to_string(config) {
        for line in text.lines() {
            let line = line.trim();
            if let Some(value) = line.strip_prefix("XDG_DOWNLOAD_DIR=") {
                let value = value.trim().trim_matches('"');
                if let Some(path) = value.strip_prefix("$HOME/") {
                    return home.join(path);
                }
                if !value.is_empty() {
                    return PathBuf::from(value);
                }
            }
        }
    }
    home.join("Downloads")
}

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wide_thumbnail_is_cropped_to_its_middle() {
        // 4×2: left and right columns red, middle two green.
        let mut rgba = Vec::new();
        for _y in 0..2 {
            for x in 0..4 {
                let color = if x == 0 || x == 3 {
                    [255, 0, 0, 255]
                } else {
                    [0, 255, 0, 255]
                };
                rgba.extend_from_slice(&color);
            }
        }
        let art = Artwork {
            w: 4,
            h: 2,
            accent: notch_core::geom::Color::BLACK,
            rgba: Arc::new(rgba),
        };
        let cropped = square(art);
        assert_eq!((cropped.w, cropped.h), (2, 2));
        assert_eq!(
            &*cropped.rgba,
            &[0, 255, 0, 255, 0, 255, 0, 255, 0, 255, 0, 255, 0, 255, 0, 255]
        );
    }

    #[test]
    fn the_downloads_folder_is_never_empty() {
        let dir = download_dir();
        assert!(dir.is_absolute());
    }

    #[test]
    fn a_tool_lookup_finds_the_shell() {
        assert!(find_tool("sh").is_some());
        assert_eq!(find_tool("no-such-tool-here"), None);
    }
}
