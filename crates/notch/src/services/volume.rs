//! Master volume: one read at start, then WirePlumber/PulseAudio's own
//! change events. Nothing polls.
//!
//! Two threads exist only while the app runs: one reads `pactl subscribe`
//! lines and drops everything but sink/server changes; the other coalesces a
//! slider's burst (60 ms of quiet) and then reads the level once. Both block
//! when nothing happens, and the child is killed on drop so no `pactl` is
//! left behind.

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use calloop::channel::{channel, Channel, Sender};
use notch_core::data::audio::{self, Volume};

/// The `wpctl`/`pactl` child, killed when the service is dropped.
pub struct VolumeService {
    child: Arc<Mutex<Option<Child>>>,
    reader: Option<JoinHandle<()>>,
    debounce: Option<JoinHandle<()>>,
}

/// Read the default sink's level once, through WirePlumber first and libpulse
/// second (`wpctl` exists only where WirePlumber runs; `pactl` works with
/// both PulseAudio and `pipewire-pulse`).
pub fn read() -> Option<Volume> {
    if let Ok(out) = Command::new("wpctl")
        .args(["get-volume", "@DEFAULT_AUDIO_SINK@"])
        .output()
    {
        if out.status.success() {
            if let Some(volume) = audio::parse_wpctl(&String::from_utf8_lossy(&out.stdout)) {
                return Some(volume);
            }
        }
    }
    let level = Command::new("pactl")
        .args(["get-sink-volume", "@DEFAULT_SINK@"])
        .output()
        .ok()?;
    if !level.status.success() {
        return None;
    }
    let mute = Command::new("pactl")
        .args(["get-sink-mute", "@DEFAULT_SINK@"])
        .output()
        .ok()?;
    audio::parse_pactl(
        &String::from_utf8_lossy(&level.stdout),
        &String::from_utf8_lossy(&mute.stdout),
    )
}

/// The initial reading plus a receiver of later ones for the calloop loop.
pub fn start() -> (VolumeService, Channel<Volume>, Option<Volume>) {
    let initial = read();
    let (tx, rx): (Sender<Volume>, Channel<Volume>) = channel();
    let child = Arc::new(Mutex::new(None));
    let (line_tx, line_rx) = mpsc::channel::<()>();
    let mut reader = None;

    if let Ok(mut pactl) = Command::new("pactl")
        .arg("subscribe")
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        let stdout = pactl.stdout.take();
        if let Ok(mut slot) = child.lock() {
            *slot = Some(pactl);
        }
        if let Some(stdout) = stdout {
            reader = Some(thread::spawn(move || {
                for line in BufReader::new(stdout).lines() {
                    let Ok(line) = line else { break };
                    // A sink's level/mute, a new default sink, a device change.
                    // `sink-input` is a player starting or stopping, not the
                    // sink's own level: playing music must not pop the HUD.
                    if (line.contains(" on sink #") || line.contains(" on server"))
                        && line_tx.send(()).is_err()
                    {
                        break;
                    }
                }
            }));
        }
    }

    let debounce = thread::spawn(move || {
        // A held volume key repeats for seconds. Waiting for silence (the old
        // 60 ms quiet rule) meant no update for the whole hold: the pop-up
        // expired and the release made it blink back. Throttle instead: read
        // at once, keep reading every 120 ms while events continue, and read
        // the final value once the key stops.
        const THROTTLE: Duration = Duration::from_millis(120);
        loop {
            if line_rx.recv().is_err() {
                return;
            }
            let mut last = Instant::now() - THROTTLE;
            loop {
                if last.elapsed() >= THROTTLE {
                    let Some(volume) = read() else { return };
                    if tx.send(volume).is_err() {
                        return;
                    }
                    last = Instant::now();
                }
                match line_rx.recv_timeout(THROTTLE) {
                    Ok(()) => {}
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        // The key stopped: make sure the last step is shown.
                        if last.elapsed() >= Duration::from_millis(10) {
                            let Some(volume) = read() else { return };
                            if tx.send(volume).is_err() {
                                return;
                            }
                        }
                        break;
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                }
            }
        }
    });

    (
        VolumeService {
            child,
            reader,
            debounce: Some(debounce),
        },
        rx,
        initial,
    )
}

impl Drop for VolumeService {
    fn drop(&mut self) {
        // Kill first: it closes the pipe, which ends the reader, which closes
        // the line channel, which ends the debounce thread.
        if let Some(mut pactl) = self.child.lock().ok().and_then(|mut slot| slot.take()) {
            let _ = pactl.kill();
            let _ = pactl.wait();
        }
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
        if let Some(debounce) = self.debounce.take() {
            let _ = debounce.join();
        }
    }
}
