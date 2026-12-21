//! Loading and installing add-on data files in the user's data directory.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;

use calloop::channel::{channel, Channel, Sender};
use notch_core::addons::Addon;
use notch_core::prayer::PlaceList;

pub fn addons_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share"))
        })?;
    Some(base.join("notch").join("addons"))
}

pub fn load_places(addon: &Addon) -> Option<PlaceList> {
    let file = addon.find_file("places.json")?;
    let path = addons_dir()?.join(addon.id).join(addon.tag).join(file.name);
    let bytes = fs::read(path).ok()?;
    if !file.matches(&bytes) {
        return None;
    }
    let text = std::str::from_utf8(&bytes).ok()?;
    PlaceList::parse(text).ok()
}

pub fn adzan_path() -> Option<PathBuf> {
    let addon = &notch_core::addons::PRAYER_TIMES;
    let file = addon.find_file("adzan.m4a")?;
    let path = addons_dir()?.join(addon.id).join(addon.tag).join(file.name);
    let reader = fs::File::open(&path).ok()?;
    file.matches_read(reader).then_some(path)
}

/// One install attempt, answered by the worker thread.
#[derive(Debug)]
pub enum Event {
    Installed { id: u64, result: Result<(), String> },
}

pub fn start() -> (Sender<Event>, Channel<Event>) {
    channel()
}

/// Download and verify a pinned add-on's files off the UI thread. Existing
/// valid files are kept, so a retry only fetches what is missing.
pub fn install_async(id: u64, tx: Sender<Event>) {
    let failed = tx.clone();
    let spawned = thread::Builder::new()
        .name("addon-install".into())
        .spawn(move || {
            let result = install_prayer();
            let _ = tx.send(Event::Installed { id, result });
        });
    if let Err(e) = spawned {
        let _ = failed.send(Event::Installed {
            id,
            result: Err(format!("add-on worker: {e}")),
        });
    }
}

fn install_prayer() -> Result<(), String> {
    let addon = &notch_core::addons::PRAYER_TIMES;
    let dir = addons_dir()
        .ok_or_else(|| "no add-on folder".to_string())?
        .join(addon.id)
        .join(addon.tag);
    fs::create_dir_all(&dir).map_err(|e| format!("create folder: {e}"))?;
    for file in addon.files {
        let path = dir.join(file.name);
        if let Ok(reader) = fs::File::open(&path) {
            if file.matches_read(reader) {
                continue;
            }
        }
        let tmp = dir.join(format!(".{}.part", file.name));
        let status = Command::new("curl")
            .args([
                "-fsSL",
                "--proto",
                "=https",
                "--connect-timeout",
                "15",
                "--max-time",
                "120",
                "--retry",
                "2",
                "-o",
            ])
            .arg(&tmp)
            .arg(file.url(addon))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|e| format!("curl: {e}"))?;
        if !status.success() {
            let _ = fs::remove_file(&tmp);
            return Err(format!("could not download {}", file.name));
        }
        let verified = fs::File::open(&tmp)
            .map(|reader| file.matches_read(reader))
            .unwrap_or(false);
        if !verified {
            let _ = fs::remove_file(&tmp);
            return Err(format!("{} failed verification", file.name));
        }
        fs::rename(&tmp, &path).map_err(|e| format!("save {}: {e}", file.name))?;
    }
    Ok(())
}
