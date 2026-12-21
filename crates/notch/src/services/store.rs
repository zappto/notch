//! `settings.conf`: load with recovery, save atomically.
//!
//! Follows the reference's store rules (`store.rs:1-20`): a damaged file is
//! moved aside and the last good backup is used; a file that exists but
//! cannot be read right now is left alone and must not be saved over. Saving
//! writes `<name>.tmp`, flushes it, keeps the old file as `<stem>.bak.conf`
//! and renames the temp file over the target.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use notch_ui::settings::Settings;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadOutcome {
    /// Nothing on disk yet: the defaults are in force.
    New,
    Loaded,
    /// The file was damaged; the `.bak` copy answered.
    Recovered,
    /// Damaged, and the backup was no better: the defaults are in force.
    Corrupt,
    /// The file exists but could not be read (permissions, a directory, a
    /// stalled mount): leave it alone, do not save over it.
    Unreadable,
}

impl LoadOutcome {
    /// Whether saving may replace the file.
    pub fn writable(self) -> bool {
        !matches!(self, LoadOutcome::Unreadable)
    }
}

/// `$XDG_CONFIG_HOME/notch/settings.conf`, else `~/.config/notch/settings.conf`.
pub fn path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(base.join("notch").join("settings.conf"))
}

pub fn load() -> (Settings, LoadOutcome) {
    match path() {
        Some(path) => load_at(&path),
        None => (Settings::default(), LoadOutcome::New),
    }
}

pub fn load_at(path: &Path) -> (Settings, LoadOutcome) {
    match fs::read_to_string(path) {
        Ok(text) => (Settings::parse(&text), LoadOutcome::Loaded),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (Settings::default(), LoadOutcome::New),
        Err(e) if e.kind() == io::ErrorKind::InvalidData => recover(path),
        Err(_) => (Settings::default(), LoadOutcome::Unreadable),
    }
}

/// A file that is not UTF-8 (or is otherwise unusable) is moved aside; the
/// `.bak` copy answers when it parses.
fn recover(path: &Path) -> (Settings, LoadOutcome) {
    move_aside(path);
    if let Ok(text) = fs::read_to_string(backup(path)) {
        return (Settings::parse(&text), LoadOutcome::Recovered);
    }
    (Settings::default(), LoadOutcome::Corrupt)
}

/// Move the damaged file to `<stem>.corrupt-<unix>.conf`; failures leave it
/// where it is (never destroy the person's file to tidy up).
fn move_aside(path: &Path) {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let _ = fs::rename(path, sibling(path, &format!(".corrupt-{stamp}")));
}

/// Save `settings` durably and atomically.
pub fn save(settings: &Settings) -> io::Result<()> {
    match path() {
        Some(path) => save_at(&path, settings),
        None => Err(io::Error::new(
            io::ErrorKind::NotFound,
            "no config directory",
        )),
    }
}

pub fn save_at(path: &Path, settings: &Settings) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);

    let mut file = File::create(&tmp)?;
    file.write_all(settings.write().as_bytes())?;
    file.sync_all()?;
    drop(file);

    // Best effort: the old file remains the fallback if the new one is bad.
    let _ = fs::copy(path, backup(path));
    fs::rename(&tmp, path)
}

/// `$XDG_STATE_HOME/notch/focus.tsv`, else `~/.local/state/notch/focus.tsv`.
/// Sessions are state, not settings: they grow and are pruned, and a damaged
/// file only loses the counts, never the person's settings.
pub fn focus_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state"))
        })?;
    Some(base.join("notch").join("focus.tsv"))
}

/// Completed focus sessions per local day (`YYYY-MM-DD<TAB>count`), the old
/// ones dropped. A line that does not parse is ignored.
pub fn load_focus() -> std::collections::BTreeMap<String, u32> {
    focus_path()
        .map(|path| load_focus_at(&path))
        .unwrap_or_default()
}

fn load_focus_at(path: &Path) -> std::collections::BTreeMap<String, u32> {
    let mut out = std::collections::BTreeMap::new();
    let Ok(text) = fs::read_to_string(path) else {
        return out;
    };
    for line in text.lines() {
        let Some((day, count)) = line.split_once('\t') else {
            continue;
        };
        let day = day.trim();
        let Ok(count) = count.trim().parse::<u32>() else {
            continue;
        };
        if day.len() == 10 && count > 0 {
            out.insert(day.to_string(), count);
        }
    }
    prune_focus(&mut out);
    out
}

/// Keep a year of days, so the file cannot grow forever.
fn prune_focus(map: &mut std::collections::BTreeMap<String, u32>) {
    let Some(now) = notch_core::datetime::Local::now() else {
        return;
    };
    let cutoff = notch_core::datetime::days_from_civil(now.year, now.month, now.day) - 366;
    let (year, month, day) = notch_core::datetime::civil_from_days(cutoff);
    let cutoff = format!("{year:04}-{month:02}-{day:02}");
    map.retain(|key, _| key.as_str() >= cutoff.as_str());
}

/// Write the sessions atomically; the old file stays if the write fails.
pub fn save_focus(sessions: &std::collections::BTreeMap<String, u32>) -> io::Result<()> {
    let Some(path) = focus_path() else {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "no state directory",
        ));
    };
    save_focus_at(&path, sessions)
}

fn save_focus_at(
    path: &Path,
    sessions: &std::collections::BTreeMap<String, u32>,
) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut text = String::new();
    for (day, count) in sessions {
        text.push_str(&format!("{day}\t{count}\n"));
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let mut file = File::create(&tmp)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    drop(file);
    fs::rename(&tmp, path)
}

/// `$XDG_STATE_HOME/notch/focus.state.tsv`, else `~/.local/state/notch/focus.state.tsv`.
pub fn focus_state_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state"))
        })?;
    Some(base.join("notch").join("focus.state.tsv"))
}

fn unix_now_f64() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// The saved Pomodoro state and the wall time elapsed since it was written.
pub fn load_focus_state() -> Option<(notch_core::pomodoro::PomodoroSnapshot, f64)> {
    let path = focus_state_path()?;
    load_focus_state_at(&path, unix_now_f64())
}

fn load_focus_state_at(
    path: &Path,
    now_unix: f64,
) -> Option<(notch_core::pomodoro::PomodoroSnapshot, f64)> {
    use notch_core::pomodoro::{Phase, PomodoroSnapshot, SavedRun};
    let text = fs::read_to_string(path).ok()?;
    let mut phase = None;
    let mut run = None;
    let mut remaining: Option<f64> = None;
    let mut cycle_done = 0u32;
    let mut saved_at: Option<f64> = None;
    for line in text.lines() {
        let Some((key, value)) = line.trim().split_once('\t') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        match key {
            "version" => {
                if value != "1" {
                    return None;
                }
            }
            "phase" => phase = Some(value.to_string()),
            "run" => run = Some(value.to_string()),
            "remaining" => remaining = Some(value.parse().ok()?),
            "cycle_done" => cycle_done = value.parse().ok()?,
            "saved_at" => saved_at = Some(value.parse().ok()?),
            _ => {}
        }
    }
    let phase = match phase?.as_str() {
        "focus" => Phase::Focus,
        "short_break" => Phase::ShortBreak,
        "long_break" => Phase::LongBreak,
        _ => return None,
    };
    let remaining = remaining.unwrap_or(0.0);
    if !remaining.is_finite() || remaining < 0.0 {
        return None;
    }
    let run = match run?.as_str() {
        "idle" => SavedRun::Idle,
        "running" => SavedRun::Running { remaining },
        "paused" => SavedRun::Paused { remaining },
        _ => return None,
    };
    let saved_at = saved_at?;
    if !saved_at.is_finite() {
        return None;
    }
    let elapsed = (now_unix - saved_at).max(0.0);
    Some((
        PomodoroSnapshot {
            phase,
            run,
            cycle_done,
        },
        elapsed,
    ))
}

/// Write the current Pomodoro state atomically; a damaged or missing file
/// only loses the running timer, never the settings.
pub fn save_focus_state(snapshot: notch_core::pomodoro::PomodoroSnapshot) -> io::Result<()> {
    let Some(path) = focus_state_path() else {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "no state directory",
        ));
    };
    save_focus_state_at(&path, snapshot, unix_now_f64())
}

fn save_focus_state_at(
    path: &Path,
    snapshot: notch_core::pomodoro::PomodoroSnapshot,
    saved_at: f64,
) -> io::Result<()> {
    use notch_core::pomodoro::{Phase, SavedRun};
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let (run_name, remaining) = match snapshot.run {
        SavedRun::Idle => ("idle", 0.0),
        SavedRun::Running { remaining } => ("running", remaining.max(0.0)),
        SavedRun::Paused { remaining } => ("paused", remaining.max(0.0)),
    };
    let phase = match snapshot.phase {
        Phase::Focus => "focus",
        Phase::ShortBreak => "short_break",
        Phase::LongBreak => "long_break",
    };
    let text = format!(
        "version\t1\nphase\t{phase}\nrun\t{run_name}\nremaining\t{remaining:.3}\ncycle_done\t{}\nsaved_at\t{saved_at:.3}\n",
        snapshot.cycle_done
    );
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let mut file = File::create(&tmp)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    drop(file);
    fs::rename(&tmp, path)
}

/// `$XDG_STATE_HOME/notch/tasks.tsv`, else `~/.local/state/notch/tasks.tsv`.
pub fn tasks_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state"))
        })?;
    Some(base.join("notch").join("tasks.tsv"))
}

/// The saved list: `id<TAB>done<TAB>created<TAB>done_unix<TAB>text` per line.
/// A line that does not parse is ignored, and a damaged file only loses the
/// list — never the person's settings.
pub fn load_tasks() -> notch_core::todo::TaskList {
    tasks_path()
        .map(|path| load_tasks_at(&path))
        .unwrap_or_default()
}

fn load_tasks_at(path: &Path) -> notch_core::todo::TaskList {
    let mut list = notch_core::todo::TaskList::default();
    let Ok(text) = fs::read_to_string(path) else {
        return list;
    };
    for line in text.lines() {
        let mut parts = line.splitn(5, '\t');
        let (Some(id), Some(done), Some(created), Some(done_unix), Some(text)) = (
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
        ) else {
            continue;
        };
        let (Ok(id), Ok(created)) = (id.trim().parse::<u64>(), created.trim().parse::<i64>())
        else {
            continue;
        };
        let done = done.trim() == "1";
        let done_unix = (!done_unix.trim().is_empty())
            .then(|| done_unix.trim().parse::<i64>().ok())
            .flatten();
        if id == 0 || id == u64::MAX || text.trim().is_empty() {
            continue;
        }
        if list.tasks.len() >= notch_core::todo::MAX_TASKS {
            break;
        }
        if list.tasks.iter().any(|t| t.id == id) {
            continue;
        }
        list.next_id = list.next_id.max(id + 1);
        list.tasks.push(notch_core::todo::Task {
            id,
            text: text.trim().to_string(),
            done,
            created_unix: created,
            done_unix,
        });
    }
    list
}

pub fn save_tasks(list: &notch_core::todo::TaskList) -> io::Result<()> {
    let Some(path) = tasks_path() else {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "no state directory",
        ));
    };
    save_tasks_at(&path, list)
}

fn save_tasks_at(path: &Path, list: &notch_core::todo::TaskList) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut text = String::new();
    for task in &list.tasks {
        text.push_str(&format!(
            "{}\t{}\t{}\t{}\t{}\n",
            task.id,
            if task.done { 1 } else { 0 },
            task.created_unix,
            task.done_unix.map(|d| d.to_string()).unwrap_or_default(),
            task.text.replace(['\t', '\n', '\r'], " "),
        ));
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let mut file = File::create(&tmp)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    drop(file);
    fs::rename(&tmp, path)
}

/// `<stem><suffix>.<ext>`, beside the file it belongs to.
fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = path
        .extension()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let name = if ext.is_empty() {
        format!("{stem}{suffix}")
    } else {
        format!("{stem}{suffix}.{ext}")
    };
    path.with_file_name(name)
}

fn backup(path: &Path) -> PathBuf {
    sibling(path, ".bak")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("notch-store-{stamp}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_missing_file_is_new_defaults() {
        let dir = dir();
        let path = dir.join("settings.conf");
        let (settings, outcome) = load_at(&path);
        assert_eq!(settings, Settings::default());
        assert_eq!(outcome, LoadOutcome::New);
        assert!(outcome.writable());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn saving_and_loading_round_trips() {
        let dir = dir();
        let path = dir.join("settings.conf");
        let mut settings = Settings::default();
        settings.theme = notch_ui::themes::Theme::Pill;
        settings.hover_delay_ms = 300;
        save_at(&path, &settings).unwrap();
        assert!(!path.with_extension("conf.tmp").exists(), "no temp left");

        let (loaded, outcome) = load_at(&path);
        assert_eq!(loaded, settings);
        assert_eq!(outcome, LoadOutcome::Loaded);

        // A second save keeps the previous file as the backup.
        let mut again = settings.clone();
        again.use_24h = false;
        save_at(&path, &again).unwrap();
        let backup_text = fs::read_to_string(dir.join("settings.bak.conf")).unwrap();
        assert!(backup_text.contains("use_24h = true"), "{backup_text}");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_damaged_file_is_moved_aside_and_the_backup_answers() {
        let dir = dir();
        let path = dir.join("settings.conf");
        fs::write(&path, b"\xff\xfe\x00bad").unwrap();
        fs::write(dir.join("settings.bak.conf"), "theme = diorama\n").unwrap();

        let (settings, outcome) = load_at(&path);
        assert_eq!(settings.theme, notch_ui::themes::Theme::Diorama);
        assert_eq!(outcome, LoadOutcome::Recovered);
        assert!(!path.exists(), "the damaged file moved away");
        let moved = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains(".corrupt-"))
            .count();
        assert_eq!(moved, 1);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn damage_without_a_backup_is_corrupt_and_defaults() {
        let dir = dir();
        let path = dir.join("settings.conf");
        fs::write(&path, b"\xff\xfe").unwrap();
        let (settings, outcome) = load_at(&path);
        assert_eq!(settings, Settings::default());
        assert_eq!(outcome, LoadOutcome::Corrupt);
        assert!(!path.exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_file_that_cannot_be_read_is_left_alone() {
        let dir = dir();
        let path = dir.join("settings.conf");
        // A directory where the file should be reads as an I/O error that is
        // neither NotFound nor a decoding error.
        fs::create_dir(&path).unwrap();
        let (settings, outcome) = load_at(&path);
        assert_eq!(settings, Settings::default());
        assert_eq!(outcome, LoadOutcome::Unreadable);
        assert!(!outcome.writable());
        assert!(path.is_dir(), "the entry is untouched");
        fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
mod focus_tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("notch-{name}-{}.tsv", std::process::id()))
    }

    #[test]
    fn sessions_round_trip_and_junk_lines_are_ignored() {
        let path = scratch("focus-round");
        let mut map = std::collections::BTreeMap::new();
        map.insert("2026-12-14".to_string(), 3u32);
        map.insert("2999-01-01".to_string(), 1u32);
        save_focus_at(&path, &map).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        fs::write(&path, format!("{text}junk\tline\n2026-02-30\tnotanumber\n")).unwrap();
        let back = load_focus_at(&path);
        assert_eq!(back.get("2026-12-14"), Some(&3));
        assert_eq!(back.get("2999-01-01"), Some(&1));
        assert!(back.len() >= 2);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn a_focus_state_round_trips_with_elapsed_wall_time() {
        let path = scratch("focus-state-round");
        let snapshot = notch_core::pomodoro::PomodoroSnapshot {
            phase: notch_core::pomodoro::Phase::ShortBreak,
            run: notch_core::pomodoro::SavedRun::Running { remaining: 240.0 },
            cycle_done: 2,
        };
        save_focus_state_at(&path, snapshot, 1000.0).unwrap();
        let (back, elapsed) = load_focus_state_at(&path, 1060.0).unwrap();
        assert_eq!(back, snapshot);
        assert!((elapsed - 60.0).abs() < 1e-6);
        let paused = notch_core::pomodoro::PomodoroSnapshot {
            run: notch_core::pomodoro::SavedRun::Paused { remaining: 12.5 },
            ..snapshot
        };
        save_focus_state_at(&path, paused, 1000.0).unwrap();
        let (back, _) = load_focus_state_at(&path, 999.0).unwrap();
        assert_eq!(back, paused);
        assert_eq!(load_focus_state_at(&path, 2000.0).unwrap().1, 1000.0);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn a_corrupt_focus_state_is_ignored() {
        let path = scratch("focus-state-corrupt");
        fs::write(&path, "phase\tunknown\nrun\trunning\nremaining\tnope\n").unwrap();
        assert!(load_focus_state_at(&path, 0.0).is_none());
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn a_year_old_day_is_pruned() {
        let path = scratch("focus-prune");
        fs::write(&path, "2000-01-01\t5\n2999-01-01\t2\n").unwrap();
        let back = load_focus_at(&path);
        assert!(!back.contains_key("2000-01-01"));
        assert_eq!(back.get("2999-01-01"), Some(&2));
        let _ = fs::remove_file(&path);
    }
}

#[cfg(test)]
mod task_tests {
    use super::*;
    use notch_core::todo::TaskList;

    fn scratch(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("notch-{name}-{}.tsv", std::process::id()))
    }

    #[test]
    fn tasks_round_trip() {
        let path = scratch("tasks-round");
        let mut list = TaskList::default();
        let a = list.add("buy milk", 10).unwrap();
        let b = list.add("ship it", 20).unwrap();
        list.toggle(a, 30);
        save_tasks_at(&path, &list).unwrap();
        let back = load_tasks_at(&path);
        assert_eq!(back.tasks, list.tasks);
        assert_eq!(back.next_id, b + 1);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn junk_lines_are_skipped() {
        let path = scratch("tasks-junk");
        fs::write(
            &path,
            "1\t0\t10\t\there\njunk line\n0\t0\t1\t\tno id\n2\t1\t20\t30\tdone\n",
        )
        .unwrap();
        let back = load_tasks_at(&path);
        assert_eq!(back.tasks.len(), 2);
        assert_eq!(back.tasks[1].text, "done");
        assert_eq!(back.tasks[1].done_unix, Some(30));
        assert_eq!(back.next_id, 3);
        let _ = fs::remove_file(&path);
    }
}

pub fn markets_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state"))
        })?;
    Some(base.join("notch").join("markets.tsv"))
}

pub fn load_markets() -> notch_core::markets::MarketStore {
    markets_path()
        .map(|path| load_markets_at(&path))
        .unwrap_or_default()
}

fn load_markets_at(path: &Path) -> notch_core::markets::MarketStore {
    use notch_core::markets::{Category, MarketStore, Range, Show, Watchlist};
    let mut store = MarketStore::default();
    let Ok(text) = fs::read_to_string(path) else {
        return store;
    };
    let mut seen = [false; 3];
    let idx = |c: Category| match c {
        Category::Stocks => 0,
        Category::Currency => 1,
        Category::Crypto => 2,
    };
    for line in text.lines() {
        let mut parts = line.splitn(4, '\t');
        let (Some(kind), Some(cat), Some(val)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        let Some(cat) = Category::from_key(cat.trim()) else {
            continue;
        };
        if !seen[idx(cat)] {
            seen[idx(cat)] = true;
            *store.list_mut(cat) = Watchlist {
                codes: Vec::new(),
                pick: String::new(),
                show: Show::Percent,
                range: Range::Day,
            };
        }
        let val = val.trim();
        match kind.trim() {
            "watch" => {
                if let Some(code) = notch_core::markets::normalize(cat, val) {
                    store.list_mut(cat).add(&code);
                }
            }
            "pick" => {
                if let Some(code) = notch_core::markets::normalize(cat, val) {
                    store.list_mut(cat).pick = code;
                }
            }
            "show" => {
                if let Some(show) = Show::from_key(val) {
                    store.list_mut(cat).show = show;
                }
            }
            "range" => {
                if let Some(range) = Range::from_key(val) {
                    store.list_mut(cat).range = range;
                }
            }
            _ => {}
        }
    }
    for cat in Category::ALL {
        let list = store.list_mut(cat);
        list.tidy(cat);
        if cat == Category::Stocks
            && !list.codes.iter().any(|c| c == notch_core::markets::INDEX)
            && list.pick.is_empty()
        {
            list.pick = notch_core::markets::INDEX.into();
        }
    }
    store
}

pub fn save_markets(store: &notch_core::markets::MarketStore) -> io::Result<()> {
    let Some(path) = markets_path() else {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "no state directory",
        ));
    };
    save_markets_at(&path, store)
}

fn save_markets_at(path: &Path, store: &notch_core::markets::MarketStore) -> io::Result<()> {
    use notch_core::markets::Category;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut text = String::new();
    for cat in Category::ALL {
        let list = store.list(cat);
        for code in &list.codes {
            text.push_str(&format!("watch\t{}\t{code}\n", cat.key()));
        }
        text.push_str(&format!("pick\t{}\t{}\n", cat.key(), list.pick));
        text.push_str(&format!("show\t{}\t{}\n", cat.key(), list.show.key()));
        text.push_str(&format!("range\t{}\t{}\n", cat.key(), list.range.key()));
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let mut file = File::create(&tmp)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    drop(file);
    fs::rename(&tmp, path)
}

#[cfg(test)]
mod markets_tests {
    use super::*;
    use notch_core::markets::{Category, MarketStore, Range, Show};

    #[test]
    fn markets_round_trip_and_junk_lines() {
        let dir = std::env::temp_dir().join(format!("notch-markets-test-{}", std::process::id()));
        let path = dir.join("markets.tsv");
        let mut store = MarketStore::default();
        store.stocks.add("ADRO");
        store.stocks.pick = "BBCA".into();
        store.stocks.show = Show::Cap;
        store.stocks.range = Range::Year;
        store.currency.codes.clear();
        store.currency.pick.clear();
        save_markets_at(&path, &store).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("watch\tstocks\tBBCA"));
        assert!(text.contains("pick\tstocks\tBBCA"));
        assert!(text.contains("show\tstocks\tcap"));
        assert!(text.contains("range\tstocks\t1y"));
        let back = load_markets_at(&path);
        assert_eq!(back.stocks, store.stocks);
        assert_eq!(back.currency.codes, Vec::<String>::new());
        assert_eq!(back.crypto, MarketStore::default().crypto);
        std::fs::write(
            &path,
            "junk\nwatch\tstocks\tBAD\nwatch\tstocks\tBBCA\nwatch\tstocks\tBBCA\n",
        )
        .unwrap();
        let back = load_markets_at(&path);
        assert_eq!(back.stocks.codes, vec!["BBCA".to_string()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_markets_file_uses_defaults() {
        let path =
            std::env::temp_dir().join(format!("notch-markets-none-{}.tsv", std::process::id()));
        let _ = std::fs::remove_file(&path);
        assert_eq!(load_markets_at(&path), MarketStore::default());
        assert_eq!(Category::ALL.len(), 3);
    }
}
