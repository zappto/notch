//! Open-Meteo city lookup for the Prayer place picker.
//!
//! One worker thread runs `curl` only when the picker asks (after its
//! debounce); the newest queued query wins and older results are dropped by
//! the app's search serial.

use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::{self, JoinHandle};

use calloop::channel::{channel, Channel, Sender};
use notch_core::prayer::Place;

const USER_AGENT: &str = concat!("notch/", env!("CARGO_PKG_VERSION"), " (Open-Meteo)");

pub struct Query {
    pub id: u64,
    pub text: String,
}

pub struct Event {
    pub id: u64,
    pub text: String,
    pub result: Result<Vec<Place>, String>,
}

pub struct GeocodeService {
    tx: mpsc::Sender<Query>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl GeocodeService {
    pub fn request(&self, query: Query) {
        let _ = self.tx.send(query);
    }
}

impl Drop for GeocodeService {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.tx.send(Query {
            id: 0,
            text: String::new(),
        });
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

pub fn start() -> (GeocodeService, Channel<Event>) {
    let (tx, rx) = mpsc::channel::<Query>();
    let (out, events) = channel();
    let stop = Arc::new(AtomicBool::new(false));
    let thread = {
        let stop = Arc::clone(&stop);
        thread::Builder::new()
            .name("geocode".into())
            .spawn(move || worker(rx, out, stop))
            .ok()
    };
    (GeocodeService { tx, stop, thread }, events)
}

fn worker(rx: mpsc::Receiver<Query>, out: Sender<Event>, stop: Arc<AtomicBool>) {
    while let Ok(mut query) = rx.recv() {
        while let Ok(newer) = rx.try_recv() {
            query = newer;
        }
        if stop.load(Ordering::Relaxed) {
            break;
        }
        if query.text.trim().is_empty() {
            continue;
        }
        let result = fetch(&query.text);
        let _ = out.send(Event {
            id: query.id,
            text: query.text,
            result,
        });
    }
}

fn fetch(text: &str) -> Result<Vec<Place>, String> {
    let url = notch_core::prayer::geocode::url(text);
    let out = Command::new("curl")
        .args([
            "-fsSL",
            "--connect-timeout",
            "3",
            "--max-time",
            "5",
            "-A",
            USER_AGENT,
            "--url",
            &url,
        ])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("curl: {e}"))?;
    if !out.status.success() {
        return Err("the city lookup failed".into());
    }
    notch_core::prayer::geocode::parse(&String::from_utf8_lossy(&out.stdout))
}
