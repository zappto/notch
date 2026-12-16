//! Fan presets through the machine's own helper.
//!
//! The helper (`/usr/local/bin/tuf-power`, already allowed with `sudo -n`)
//! writes the firmware's fan curve; this only asks it for a preset and
//! reports which one is effective. Nothing here runs as root, and no preset
//! outside the helper's own list ever reaches it.

use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use notch_core::data::fan::{self, FanState};

/// An absolute sudo: a planted `sudo` earlier in `PATH` must never be run.
const SUDO: &str = "/usr/bin/sudo";
/// A local helper answers at once; a stuck one is killed, not abandoned.
const TIMEOUT: Duration = Duration::from_secs(2);

pub struct FanService {
    helper: PathBuf,
    /// One apply at a time: two writers racing the same hwmon leave the
    /// stored name and the programmed curve disagreeing.
    busy: AtomicBool,
    /// The last apply's outcome, for the window's note.
    failed: AtomicBool,
}

/// `None` when the helper is not installed: the window then has no picker.
pub fn start() -> Option<FanService> {
    fan::helper_available().then(|| FanService {
        helper: PathBuf::from(fan::HELPER),
        busy: AtomicBool::new(false),
        failed: AtomicBool::new(false),
    })
}

impl FanService {
    /// The preset the firmware is running, with the stored name only when the
    /// custom curve is the one enabled.
    pub fn state(&self) -> FanState {
        let conf = fan::conf_text().and_then(|text| fan::conf_preset(&text));
        let mut state = fan::state_of(fan::curve_pwm1_enable(), conf.as_deref(), true);
        state.error = self.failed.load(Ordering::Relaxed);
        state
    }

    /// Ask the helper for a preset; true when it exited cleanly.
    pub fn apply(&self, preset: &str) -> bool {
        if !fan::valid(preset) {
            return false;
        }
        if self.busy.swap(true, Ordering::SeqCst) {
            return false;
        }
        let (tx, rx) = mpsc::channel();
        let helper = self.helper.clone();
        let preset = preset.to_string();
        let spawned = std::thread::Builder::new()
            .name("fan".into())
            .spawn(move || {
                let ok = run(&helper, &preset);
                let _ = tx.send(ok);
            });
        let ok = spawned.is_ok()
            && rx
                .recv_timeout(TIMEOUT + Duration::from_millis(500))
                .unwrap_or(false);
        self.failed.store(!ok, Ordering::Relaxed);
        self.busy.store(false, Ordering::SeqCst);
        ok
    }
}

/// Run the helper under `sudo -n`, killing it rather than leaving a root
/// child writing the curve after the click was reported.
fn run(helper: &std::path::Path, preset: &str) -> bool {
    let mut child = match std::process::Command::new(SUDO)
        .arg("-n")
        .arg(helper)
        .args(["fan", preset])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => child,
        Err(_) => return false,
    };
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) if started.elapsed() < TIMEOUT => {
                std::thread::sleep(Duration::from_millis(25));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unknown_preset_never_reaches_the_helper() {
        let service = FanService {
            helper: PathBuf::from("/nonexistent"),
            busy: AtomicBool::new(false),
            failed: AtomicBool::new(false),
        };
        assert!(!service.apply("turbo"));
        assert!(fan::valid("balanced"));
    }
}
