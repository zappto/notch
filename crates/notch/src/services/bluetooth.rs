//! Bluetooth connect/disconnect pop-ups from BlueZ (`org.bluez` over D-Bus).
//!
//! The reference watches Windows' device endpoints and reports audio gear
//! only; this reads BlueZ's object tree the same way (`services/bluetooth.rs`
//! of the reference):
//!
//! * the first reading is silence — devices already connected are not news;
//! * a change has to hold for [`SETTLE`] before it is reported, so a headset
//!   that drops and comes back shows nothing;
//! * only audio gear pops up (an `audio-*` icon); phones, mice, keyboards and
//!   watches stay quiet. A device that does not say what it is still pops up,
//!   with the plain Bluetooth glyph;
//! * the battery is read from BlueZ's `Battery1` interface when the device
//!   reports one.
//!
//! Nothing polls. One thread blocks on BlueZ's signals, one waits for the
//! settle and reads the tree again after a change; at rest both block in a
//! `recv` and cost no CPU.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use calloop::channel::{channel, Channel};
use zbus::blocking::{Connection, MessageIterator};
use zbus::message::Type;
use zbus::zvariant::{OwnedObjectPath, OwnedValue};
use zbus::MatchRule;

/// A change waits this long before it is reported (`services/bluetooth.rs`).
const SETTLE: Duration = Duration::from_secs(3);
/// BlueZ names audio gear with an icon starting like this.
const AUDIO_ICON: &str = "audio-";
/// A device that never told us its name is still worth a line.
const FALLBACK_NAME: &str = "Bluetooth device";

/// What the island shows: a device arrived or left.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub name: String,
    pub connected: bool,
    pub battery: Option<u8>,
    /// Audio gear (or unknown) — the pop-up carries headphones instead of
    /// the plain Bluetooth glyph.
    pub audio: bool,
}

/// The part of a BlueZ device the pop-up needs.
#[derive(Clone, Debug, PartialEq)]
struct Device {
    name: String,
    connected: bool,
    /// `Some(false)`: known not to be audio gear. `None`: it did not say, so
    /// it still pops up.
    audio: Option<bool>,
    battery: Option<u8>,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Snapshot {
    /// Keyed by the object path, which BlueZ gives one per device (a
    /// dual-mode headset is one object, so it cannot pop up twice).
    devices: BTreeMap<String, Device>,
}

type Objects = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;

enum Wake {
    Changed,
    Stop,
}

pub struct BluetoothService {
    wake: mpsc::Sender<Wake>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    /// The signal reader. It is left to the process exit (a D-Bus read has no
    /// timeout); this service lives as long as the app.
    signals: Option<JoinHandle<()>>,
}

/// Start watching. `None` when BlueZ is not on the bus: the app then runs
/// without Bluetooth pop-ups, as it did before this lane.
pub fn start() -> Option<(BluetoothService, Channel<Event>)> {
    let conn = Connection::system().ok()?;
    let objects = managed_objects(&conn)?;
    let (out, channel) = channel::<Event>();
    let (tx, rx) = mpsc::channel::<Wake>();
    let stop = Arc::new(AtomicBool::new(false));

    let signal_conn = conn.clone();
    let signal_tx = tx.clone();
    let signals = thread::Builder::new()
        .name("bluez-signals".into())
        .spawn(move || {
            let Ok(builder) = MatchRule::builder()
                .msg_type(Type::Signal)
                .sender("org.bluez")
            else {
                return;
            };
            let Ok(messages) =
                MessageIterator::for_match_rule(builder.build(), &signal_conn, Some(1))
            else {
                return;
            };
            for _ in messages {
                if signal_tx.send(Wake::Changed).is_err() {
                    break;
                }
            }
        })
        .ok();

    let worker_stop = Arc::clone(&stop);
    let worker = thread::Builder::new()
        .name("bluez".into())
        .spawn(move || {
            // What was last reported (the initial reading, silently).
            let mut emitted = snapshot(&objects);
            loop {
                match rx.recv() {
                    Ok(Wake::Stop) | Err(_) => break,
                    Ok(Wake::Changed) => {}
                }
                let until = Instant::now() + SETTLE;
                let mut stopping = false;
                loop {
                    let left = until.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        break;
                    }
                    match rx.recv_timeout(left) {
                        Ok(Wake::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                            stopping = true;
                            break;
                        }
                        Ok(Wake::Changed) => {}
                        Err(mpsc::RecvTimeoutError::Timeout) => break,
                    }
                }
                if stopping || worker_stop.load(Ordering::Relaxed) {
                    break;
                }
                let Some(objects) = managed_objects(&conn) else {
                    continue;
                };
                let next = snapshot(&objects);
                for event in events(&emitted, &next) {
                    if out.send(event).is_err() {
                        return;
                    }
                }
                emitted = next;
            }
        })
        .ok()?;

    Some((
        BluetoothService {
            wake: tx,
            stop,
            worker: Some(worker),
            signals,
        },
        channel,
    ))
}

impl Drop for BluetoothService {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.wake.send(Wake::Stop);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        self.signals.take();
    }
}

fn managed_objects(conn: &Connection) -> Option<Objects> {
    let reply = conn
        .call_method(
            Some("org.bluez"),
            "/",
            Some("org.freedesktop.DBus.ObjectManager"),
            "GetManagedObjects",
            &(),
        )
        .ok()?;
    reply.body().deserialize().ok()
}

/// The devices in BlueZ's tree, with the fields the pop-up paints.
fn snapshot(objects: &Objects) -> Snapshot {
    let mut snap = Snapshot::default();
    for (path, interfaces) in objects {
        let Some(device) = interfaces.get("org.bluez.Device1") else {
            continue;
        };
        let connected = device
            .get("Connected")
            .and_then(|v| bool::try_from(v).ok())
            .unwrap_or(false);
        let name = ["Alias", "Name"]
            .iter()
            .find_map(|key| device.get(*key))
            .and_then(|v| <&str>::try_from(v).ok())
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| FALLBACK_NAME.to_string());
        let audio = device
            .get("Icon")
            .and_then(|v| <&str>::try_from(v).ok())
            .map(|icon| icon.starts_with(AUDIO_ICON));
        let battery = interfaces
            .get("org.bluez.Battery1")
            .and_then(|battery| battery.get("Percentage"))
            .and_then(|v| u8::try_from(v).ok());
        snap.devices.insert(
            path.as_str().to_string(),
            Device {
                name,
                connected,
                audio,
                battery,
            },
        );
    }
    snap
}

/// The connect/disconnect news between two readings, in order. A device that
/// is known not to be audio gear is left out (`services/bluetooth.rs`).
fn events(prev: &Snapshot, next: &Snapshot) -> Vec<Event> {
    let mut out = Vec::new();
    for (path, device) in &next.devices {
        let was_connected = prev.devices.get(path).is_some_and(|was| was.connected);
        if device.connected && !was_connected && device.audio != Some(false) {
            out.push(Event {
                name: device.name.clone(),
                connected: true,
                battery: device.battery,
                audio: device.audio.unwrap_or(false),
            });
        }
    }
    for (path, was) in &prev.devices {
        let still_connected = next
            .devices
            .get(path)
            .is_some_and(|device| device.connected);
        if was.connected && !still_connected && was.audio != Some(false) {
            out.push(Event {
                name: was.name.clone(),
                connected: false,
                battery: None,
                audio: was.audio.unwrap_or(false),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(name: &str, connected: bool, audio: Option<bool>, battery: Option<u8>) -> Device {
        Device {
            name: name.into(),
            connected,
            audio,
            battery,
        }
    }

    fn snapshot(devices: &[(&str, Device)]) -> Snapshot {
        Snapshot {
            devices: devices
                .iter()
                .map(|(path, device)| ((*path).to_string(), device.clone()))
                .collect(),
        }
    }

    #[test]
    fn the_first_reading_is_not_news() {
        let connected = snapshot(&[(
            "/org/bluez/hci0/dev_AA",
            device("Buds", true, Some(true), Some(80)),
        )]);
        assert!(events(&connected, &connected).is_empty());
    }

    #[test]
    fn a_headset_that_arrives_and_leaves_is_one_event_each() {
        let idle = snapshot(&[("/d", device("Buds", false, Some(true), None))]);
        let playing = snapshot(&[("/d", device("Buds", true, Some(true), Some(72)))]);
        assert_eq!(
            events(&idle, &playing),
            [Event {
                name: "Buds".into(),
                connected: true,
                battery: Some(72),
                audio: true
            }]
        );
        assert_eq!(
            events(&playing, &idle),
            [Event {
                name: "Buds".into(),
                connected: false,
                battery: None,
                audio: true
            }]
        );
    }

    #[test]
    fn a_keyboard_or_mouse_stays_quiet() {
        let idle = snapshot(&[("/k", device("Mouse", false, Some(false), None))]);
        let on = snapshot(&[("/k", device("Mouse", true, Some(false), None))]);
        assert!(events(&idle, &on).is_empty());
    }

    #[test]
    fn a_device_that_does_not_say_what_it_is_still_pops_up() {
        let idle = snapshot(&[("/x", device("Thing", false, None, None))]);
        let on = snapshot(&[("/x", device("Thing", true, None, None))]);
        let evs = events(&idle, &on);
        assert_eq!(evs.len(), 1);
        assert_eq!(evs[0].name, "Thing");
        assert!(!evs[0].audio, "the plain Bluetooth glyph");
    }

    #[test]
    fn a_removed_device_counts_as_a_disconnect() {
        let on = snapshot(&[("/x", device("Buds", true, Some(true), None))]);
        let gone = Snapshot::default();
        assert_eq!(events(&on, &gone).len(), 1);
        assert!(!events(&on, &gone)[0].connected);
    }
}
