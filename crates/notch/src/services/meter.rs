//! GPU utilisation and package power, read off the UI thread.
//!
//! The first NVML call loads the driver library and initialises it: about
//! twenty milliseconds. On the UI thread that was the hitch felt at every
//! open (the reader is released while the card is shut, so the next open pays
//! it again). The worker pays it instead; the page gets the numbers a moment
//! later.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use calloop::channel::{channel, Channel};
use notch_core::data::gpu::Gpu;
use notch_core::data::power;

use crate::services::gpu::GpuReader;

pub struct Reading {
    pub gpu: Option<Gpu>,
    pub power_w: Option<f32>,
}

enum Job {
    Read,
    Release,
}

pub struct MeterService {
    tx: mpsc::Sender<Job>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

pub fn start() -> (MeterService, Channel<Reading>) {
    let (tx, rx) = mpsc::channel::<Job>();
    let (out, channel) = channel::<Reading>();
    let stop = Arc::new(AtomicBool::new(false));
    let worker_stop = Arc::clone(&stop);
    let thread = thread::Builder::new()
        .name("gpu-meter".into())
        .spawn(move || {
            let mut gpu = GpuReader::default();
            let mut meter = power::Meter::default();
            while !worker_stop.load(Ordering::Relaxed) {
                match rx.recv_timeout(Duration::from_millis(250)) {
                    Ok(Job::Read) => {
                        let reading = Reading {
                            gpu: gpu.read(),
                            power_w: meter.sample(),
                        };
                        if out.send(reading).is_err() {
                            return;
                        }
                    }
                    // Free the driver library while the card is closed.
                    Ok(Job::Release) => gpu = GpuReader::default(),
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                }
            }
        })
        .ok();
    (MeterService { tx, stop, thread }, channel)
}

impl MeterService {
    pub fn read(&self) {
        let _ = self.tx.send(Job::Read);
    }

    pub fn release(&self) {
        let _ = self.tx.send(Job::Release);
    }
}

impl Drop for MeterService {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
