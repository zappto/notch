//! The process list, read off the UI thread.
//!
//! Reading every `/proc/<pid>/stat` (and `status`, for resident memory) costs
//! ten to eighteen milliseconds on a busy machine. On the UI thread that was a
//! visible hitch once a second while the System page was open — every hover
//! caught one. The worker owns the sampler, reads only when the page asks, and
//! hands the two lists back through a calloop channel.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use calloop::channel::{channel, Channel, Sender};
use notch_core::data::cpu;
use notch_core::data::procs::{Process, Sampler};

/// A list of processes as the page shows it.
pub struct Reading {
    pub cpu: Vec<Process>,
    pub mem: Vec<Process>,
    pub io: Vec<Process>,
    /// The request asked for the counters (so an empty list means "no I/O",
    /// not "not sampled yet").
    pub io_sampled: bool,
}

/// The worker's doorbell. Dropping it (with the service) ends the thread at
/// its next wake.
pub struct ProcessService {
    requests: mpsc::Sender<(bool, bool)>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

pub fn start() -> (ProcessService, Channel<Reading>) {
    let (requests, rx) = mpsc::channel::<(bool, bool)>();
    let (tx, out) = channel::<Reading>();
    let stop = Arc::new(AtomicBool::new(false));
    let worker_stop = Arc::clone(&stop);
    let cores = cpu::read().map_or(1, |snapshot| snapshot.cores.len().max(1) as u32);
    let thread = thread::Builder::new()
        .name("proc-sampler".into())
        .spawn(move || worker(cores, rx, tx, worker_stop))
        .ok();
    (
        ProcessService {
            requests,
            stop,
            thread,
        },
        out,
    )
}

fn worker(
    cores: u32,
    requests: mpsc::Receiver<(bool, bool)>,
    out: Sender<Reading>,
    stop: Arc<AtomicBool>,
) {
    let mut sampler = Sampler::new(cores);
    // Prime the counters so the first request already has a delta.
    let _ = sampler.read(0.0, false, false);
    let mut last = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        match requests.recv_timeout(Duration::from_millis(250)) {
            Ok((memory, io)) => {
                let dt = last.elapsed().as_secs_f64();
                last = Instant::now();
                let (cpu, mem, io_list) = sampler.read(dt, memory, io);
                if out
                    .send(Reading {
                        cpu,
                        mem,
                        io: io_list,
                        io_sampled: io,
                    })
                    .is_err()
                {
                    return;
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
    }
}

impl ProcessService {
    /// Ask for one reading. `memory` also reads each process's resident set
    /// (the Memory page's rows); it costs another file per process.
    pub fn request(&self, memory: bool, io: bool) {
        let _ = self.requests.send((memory, io));
    }
}

impl Drop for ProcessService {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            // The worker wakes within its 250 ms receive timeout.
            let _ = thread.join();
        }
    }
}
