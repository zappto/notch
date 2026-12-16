//! The Downloads page's model: the links the person asked for, where each
//! stands, and what yt-dlp's lines mean. Pure, so the parsing and the
//! two-part progress are tested without a process.

use std::time::{SystemTime, UNIX_EPOCH};

use super::media::Artwork;

/// The longest link the field takes.
pub const LINK_MAX: usize = 2048;
/// How many downloads run at once; the rest wait their turn.
pub const AT_ONCE: usize = 2;

/// Video (picture and sound) or the sound alone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Video,
    Audio,
}

impl Mode {
    pub fn title(self) -> &'static str {
        match self {
            Mode::Video => "Video",
            Mode::Audio => "Sound",
        }
    }
}

/// What one line of yt-dlp's output says.
#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    /// Bytes so far of the part being fetched (`total` None while unknown).
    Progress {
        status: String,
        done: u64,
        total: Option<u64>,
        speed: Option<f64>,
        eta_s: Option<u64>,
    },
    /// A step after the bytes are in (merging, extracting sound).
    Stage { name: String, status: String },
    /// The item's picture (a video thumbnail), before its first byte.
    Thumb(String),
    /// The finished file.
    Done { path: String },
    /// yt-dlp gave up on this item.
    Error(String),
}

/// Where a download stands.
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// Waiting for a free place ([`AT_ONCE`]).
    Queued,
    /// yt-dlp is reading the link.
    Starting,
    Downloading {
        done: u64,
        total: Option<u64>,
        speed: Option<f64>,
        eta_s: Option<u64>,
    },
    /// The bytes are in; yt-dlp is joining or tidying the file.
    Finishing,
    Done {
        path: String,
    },
    Failed(String),
    Stopped,
}

impl State {
    /// Still to finish: queued, starting, downloading or finishing.
    pub fn live(&self) -> bool {
        matches!(
            self,
            State::Queued | State::Starting | State::Downloading { .. } | State::Finishing
        )
    }

    /// Its yt-dlp runs: starting, downloading or finishing.
    pub fn running(&self) -> bool {
        matches!(
            self,
            State::Starting | State::Downloading { .. } | State::Finishing
        )
    }
}

/// One download the person asked for.
#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    pub id: u64,
    pub url: String,
    pub mode: Mode,
    /// The file's name once yt-dlp finished; the link's host until then.
    pub title: Option<String>,
    pub state: State,
    /// When it was asked for (unix seconds).
    pub added: i64,
    /// The item's thumbnail, fetched once its URL is known.
    pub preview: Option<Artwork>,
}

impl Job {
    pub fn new(id: u64, url: String, mode: Mode) -> Self {
        Self {
            id,
            url,
            mode,
            title: None,
            state: State::Queued,
            added: now(),
            preview: None,
        }
    }

    /// The name the row shows: the finished file's stem, else the link's host.
    pub fn label(&self) -> String {
        self.title
            .clone()
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| host(&self.url))
    }

    /// The line under the title.
    pub fn status_line(&self) -> String {
        match &self.state {
            State::Queued => "Waiting its turn".into(),
            State::Starting => "Reading the link\u{2026}".into(),
            State::Downloading {
                done,
                total,
                speed,
                eta_s,
            } => {
                let mut line = match total {
                    Some(total) if *total > 0 => {
                        format!("{} of {}", fmt_bytes(*done), fmt_bytes(*total))
                    }
                    _ => fmt_bytes(*done),
                };
                if let Some(speed) = speed.filter(|speed| *speed > 0.0) {
                    line.push_str(&format!(" \u{00b7} {}/s", fmt_bytes(speed as u64)));
                }
                if let Some(eta) = eta_s.filter(|eta| *eta > 0) {
                    line.push_str(&format!(" \u{00b7} {} left", fmt_time(eta)));
                }
                line
            }
            State::Finishing => "Finishing the file\u{2026}".into(),
            State::Done { .. } => "Saved".into(),
            State::Failed(said) => said.clone(),
            State::Stopped => "Stopped".into(),
        }
    }
}

/// How far the bar is filled; `None` while no size is known.
pub fn percent(done: u64, total: Option<u64>) -> Option<f32> {
    let total = total.filter(|total| *total > 0)?;
    Some((done as f32 / total as f32).clamp(0.0, 1.0))
}

/// Two parts (picture, then sound) as one bar that never goes backwards.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Parts {
    base: u64,
    last_done: u64,
    last_total: Option<u64>,
}

impl Parts {
    /// Feed one progress line; returns the whole download's bytes.
    pub fn apply(&mut self, done: u64, total: Option<u64>) -> (u64, Option<u64>) {
        // A new part starts when the bytes go back while the size changes
        // (the second stream of a video, after the first finished).
        if done < self.last_done && total != self.last_total {
            self.base += self.last_total.unwrap_or(self.last_done);
        }
        self.last_done = done;
        self.last_total = total;
        (self.base + done, total.map(|total| self.base + total))
    }
}

/// A link the field can take, trimmed; `None` for anything but http(s).
pub fn link_in(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() || text.len() > LINK_MAX {
        return None;
    }
    let lower = text.to_ascii_lowercase();
    (lower.starts_with("http://") || lower.starts_with("https://")).then(|| text.to_string())
}

/// The link's host without its scheme, credentials, `www.`/`m.` or port.
pub fn host(url: &str) -> String {
    let rest = url.split("://").nth(1).unwrap_or(url);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority.rsplit('@').next().unwrap_or(authority);
    let host = host.split(':').next().unwrap_or(host);
    host.trim_start_matches("www.")
        .trim_start_matches("m.")
        .to_string()
}

/// The row badge: the host's first letter or digit, capitalised.
pub fn badge(host: &str) -> char {
    host.chars()
        .find(|ch| ch.is_alphanumeric())
        .map(|ch| ch.to_ascii_uppercase())
        .unwrap_or('?')
}

/// Bytes as the page writes them (`1.2 MB`).
pub fn fmt_bytes(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1000.0 && unit + 1 < UNITS.len() {
        value /= 1000.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// Seconds as `m:ss`.
pub fn fmt_time(seconds: u64) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// yt-dlp's progress line, one per report (`--progress-template`).
const PROGRESS: &str = concat!(
    "download:dl:%(progress.status)s %(progress.downloaded_bytes|0)s ",
    "%(progress.total_bytes|0)s %(progress.total_bytes_estimate|0)s ",
    "%(progress.speed|0)s %(progress.eta|0)s"
);
/// The step after the download (`--progress-template`).
const STEP: &str = "postprocess:pp:%(progress.postprocessor)s %(progress.status)s";
/// The finished file, once it is where it stays.
const DONE: &str = "after_move:done:%(filepath)s";
/// The item's picture, before the first byte.
const THUMB: &str = "before_dl:thumb:%(thumbnail)s";

/// The name a video is saved under: its title (cut to keep the path short)
/// and yt-dlp's id for it, so two videos of one title stay apart.
const VIDEO_NAME: &str = "%(title).150B [%(id).50B].%(ext)s";
/// The sound alone gets a name of its own: a sound-only file can be an .mp4
/// too, and under the video's name yt-dlp would take a video of the same
/// link already in the folder for it.
const AUDIO_NAME: &str = "%(title).150B [%(id).50B] (audio).%(ext)s";
/// The best picture that plays everywhere: H.264, AAC.
const VIDEO_SORT: &str = "vcodec:h264,vext,lang,quality,res,fps,hdr:12,acodec:aac";
/// The sound alone: a sound-only format, AAC first; else the smallest MP4.
const AUDIO_SORT: &str = "lang,vext,+res,acodec:aac";

/// The arguments for one download (the program itself not included).
pub fn args(url: &str, mode: Mode, folder: &str, ffmpeg: Option<&str>) -> Vec<String> {
    let mut args: Vec<String> = [
        // No config file or plugin of the person's own yt-dlp.
        "--ignore-config",
        // One video per link: the one it points at, or a playlist's first.
        "--no-playlist",
        "--playlist-items",
        "1",
        // Plain lines for a pipe: no colour or cursor codes, UTF-8.
        "--color",
        "never",
        "--newline",
        "--encoding",
        "utf-8",
        // Keep yt-dlp's own lines; a progress line at most five times a second.
        "--no-simulate",
        "--no-quiet",
        "--progress",
        "--progress-delta",
        "0.2",
        "--progress-template",
        PROGRESS,
        "--progress-template",
        STEP,
        "--print",
        DONE,
        "--print",
        THUMB,
        // Today's date on the file; a stopped download carries on from .part.
        "--no-mtime",
        "--continue",
        // The installed yt-dlp finds Node for YouTube's JavaScript.
        "--js-runtimes",
        "node",
        "-P",
        &format!("home:{folder}"),
    ]
    .into_iter()
    .map(String::from)
    .collect();
    if let Some(ffmpeg) = ffmpeg {
        args.push("--ffmpeg-location".into());
        args.push(ffmpeg.to_string());
    }
    match mode {
        Mode::Video => args.extend(
            [
                "-o",
                VIDEO_NAME,
                "-f",
                "bv*+ba/b",
                "-S",
                VIDEO_SORT,
                // Joined into the first container that holds both codecs.
                "--merge-output-format",
                "mp4/webm/mkv",
            ]
            .map(String::from),
        ),
        Mode::Audio => {
            args.extend(["-o", AUDIO_NAME, "-f", "ba/b", "-S", AUDIO_SORT].map(String::from))
        }
    }
    // A link that starts with `-` is a link, not an option.
    args.push("--".into());
    args.push(url.to_string());
    args
}

/// What one line of yt-dlp's stdout/stderr says; `None` for the rest.
pub fn parse(line: &str) -> Option<Line> {
    let line = line.trim_end_matches(['\r', '\n']).trim();
    if let Some(rest) = line.strip_prefix("dl:") {
        let mut fields = rest.split_whitespace();
        let status = fields.next()?.to_string();
        let done = number(fields.next()).unwrap_or(0);
        let total = number(fields.next()).unwrap_or(0);
        let estimate = number(fields.next()).unwrap_or(0);
        let speed = fields.next().and_then(|value| value.parse::<f64>().ok());
        let eta = number(fields.next());
        let total = if total > 0 {
            Some(total)
        } else if estimate > 0 {
            Some(estimate)
        } else {
            None
        };
        return Some(Line::Progress {
            status,
            done,
            total,
            speed: speed.filter(|speed| *speed > 0.0),
            eta_s: eta.filter(|eta| *eta > 0),
        });
    }
    if let Some(rest) = line.strip_prefix("pp:") {
        let mut fields = rest.split_whitespace();
        let name = fields.next().unwrap_or("").to_string();
        let status = fields.next().unwrap_or("").to_string();
        return Some(Line::Stage { name, status });
    }
    if let Some(rest) = line.strip_prefix("thumb:") {
        let url = rest.trim();
        if url.is_empty() || url == "NA" {
            return None;
        }
        return Some(Line::Thumb(url.to_string()));
    }
    if let Some(rest) = line.strip_prefix("done:") {
        let path = rest.trim();
        if !path.is_empty() {
            return Some(Line::Done {
                path: path.to_string(),
            });
        }
        return None;
    }
    if let Some(rest) = line.strip_prefix("ERROR:") {
        let said = rest.trim();
        let said = if said.is_empty() {
            "The download failed"
        } else {
            said
        };
        let said: String = said.chars().take(160).collect();
        return Some(Line::Error(said));
    }
    None
}

fn number(field: Option<&str>) -> Option<u64> {
    field.and_then(|value| value.parse().ok())
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_progress_line_keeps_its_bytes_and_speed() {
        let line = parse("dl:downloading 1048576 4194304 0 2097152.0 3").expect("progress");
        assert_eq!(
            line,
            Line::Progress {
                status: "downloading".into(),
                done: 1_048_576,
                total: Some(4_194_304),
                speed: Some(2_097_152.0),
                eta_s: Some(3),
            }
        );
    }

    #[test]
    fn an_unknown_size_falls_back_to_the_estimate() {
        let line = parse("dl:downloading 10 0 250 0 0").expect("progress");
        let Line::Progress { total, .. } = line else {
            panic!("progress");
        };
        assert_eq!(total, Some(250));
    }

    #[test]
    fn a_thumbnail_line_is_read() {
        assert_eq!(
            parse("thumb:https://i.ytimg.com/vi/x/hqdefault.jpg"),
            Some(Line::Thumb("https://i.ytimg.com/vi/x/hqdefault.jpg".into()))
        );
        assert_eq!(parse("thumb:"), None);
        assert_eq!(parse("thumb:NA"), None);
    }

    #[test]
    fn a_step_and_the_finished_path_are_read() {
        assert_eq!(
            parse("pp:Merger started"),
            Some(Line::Stage {
                name: "Merger".into(),
                status: "started".into()
            })
        );
        assert_eq!(
            parse("done:/home/me/Downloads/Clip [abc].mp4"),
            Some(Line::Done {
                path: "/home/me/Downloads/Clip [abc].mp4".into()
            })
        );
    }

    #[test]
    fn an_error_line_is_kept_short() {
        let long = format!("ERROR: {}", "x".repeat(400));
        let Line::Error(said) = parse(&long).expect("error") else {
            panic!("error");
        };
        assert_eq!(said.chars().count(), 160);
        assert_eq!(
            parse("ERROR:"),
            Some(Line::Error("The download failed".into()))
        );
    }

    #[test]
    fn two_parts_make_one_bar_that_never_goes_back() {
        let mut parts = Parts::default();
        assert_eq!(parts.apply(50, Some(100)), (50, Some(100)));
        assert_eq!(parts.apply(100, Some(100)), (100, Some(100)));
        // The sound starts: 0 of 50, after the picture's 100.
        assert_eq!(parts.apply(0, Some(50)), (100, Some(150)));
        assert_eq!(parts.apply(25, Some(50)), (125, Some(150)));
    }

    #[test]
    fn only_http_links_get_in() {
        assert_eq!(
            link_in("  https://example.com/watch?v=1 "),
            Some("https://example.com/watch?v=1".into())
        );
        assert_eq!(
            link_in("http://example.com"),
            Some("http://example.com".into())
        );
        assert_eq!(link_in("ftp://example.com"), None);
        assert_eq!(link_in("example.com"), None);
        assert_eq!(link_in(""), None);
        assert_eq!(link_in(&format!("https://{}", "x".repeat(LINK_MAX))), None);
    }

    #[test]
    fn the_host_drops_the_noise_and_the_badge_names_it() {
        assert_eq!(host("https://www.YouTube.com/watch?v=1"), "YouTube.com");
        assert_eq!(
            host("https://user:pass@m.example.org:8443/a"),
            "example.org"
        );
        assert_eq!(badge("youtube.com"), 'Y');
        assert_eq!(badge("123.example"), '1');
        assert_eq!(badge(""), '?');
    }

    #[test]
    fn the_arguments_pick_the_mode() {
        let video = args(
            "https://e.test/v",
            Mode::Video,
            "/tmp/d",
            Some("/usr/bin/ffmpeg"),
        );
        assert!(video.contains(&"bv*+ba/b".to_string()));
        assert!(video.contains(&"mp4/webm/mkv".to_string()));
        assert_eq!(video.last().map(String::as_str), Some("https://e.test/v"));
        let audio = args("https://e.test/v", Mode::Audio, "/tmp/d", None);
        assert!(audio.contains(&"ba/b".to_string()));
        assert!(!audio.contains(&"mp4/webm/mkv".to_string()));
        assert!(audio.contains(&"home:/tmp/d".to_string()));
    }

    #[test]
    fn bytes_and_percent_read_like_the_page() {
        assert_eq!(fmt_bytes(999), "999 B");
        assert_eq!(fmt_bytes(1_500_000), "1.5 MB");
        assert_eq!(percent(1, Some(4)), Some(0.25));
        assert_eq!(percent(1, None), None);
        assert_eq!(fmt_time(83), "1:23");
    }
}
