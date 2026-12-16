//! The readings the System page shows, taken once a second while it is open.
//!
//! CPU load is a difference between two `/proc/stat` reads, so the first sample
//! only seeds the previous one; memory is a single `/proc/meminfo` read.

use std::time::Instant;

use notch_core::data::{
    battery, cpu, diskio, disks, fan, fans, gpu::Gpu, mem, net, pressure, procs,
};

use notch_ui::pages::system;

#[derive(Default)]
pub struct Stats {
    prev_cpu: Option<cpu::Snapshot>,
    cpu: Option<cpu::Usage>,
    mem: Option<mem::Reading>,
    prev_net: Option<net::Counters>,
    net: Option<net::Counters>,
    net_rate: Option<net::Rate>,
    net_info: Option<net::Info>,
    net_ip: Option<String>,
    net_ip_key: (String, bool),
    net_ip_at: Option<Instant>,
    pressure: Option<pressure::Pressure>,
    fans: Vec<fans::Fan>,
    fan_state: Option<fan::FanState>,
    prev_disk: Option<diskio::Counters>,
    disk_rate: Option<diskio::Rate>,
    drives: Vec<disks::Drive>,
    battery: Option<battery::Battery>,
    last: Option<Instant>,
    gpu: Option<Gpu>,
    power_w: Option<f32>,
    cpu_temp_c: Option<f32>,
    cpu_mhz: Option<u32>,
    cpu_base_mhz: Option<u32>,
    uptime_s: Option<u64>,
    top_cpu: Vec<procs::Process>,
    top_mem: Vec<procs::Process>,
    top_io: Vec<procs::Process>,
    io_sampled: bool,
    /// The last minute of every module; recorded even while the card is shut,
    /// so an open shows a real minute instead of an empty chart.
    history: system::History,
}

impl Stats {
    /// Prime the counters at startup without touching the GPU: reading it
    /// would load the driver library and keep tens of megabytes mapped while
    /// the card is closed.
    pub fn seed(&mut self) {
        self.prev_cpu = cpu::read();
        self.prev_net = net::read();
        self.prev_disk = diskio::read();
        self.mem = mem::read();
        self.battery = battery::read();
        self.last = Some(Instant::now());
    }

    /// One tick of the meter. The cheap readings run always; the GPU is read
    /// only while the card is open, so the driver library is not kept mapped
    /// for a value nobody sees.
    pub fn tick(&mut self, page_open: bool, keep_history: bool, wants_ip: bool) {
        let now = Instant::now();
        let dt = self
            .last
            .map(|t| now.duration_since(t).as_secs_f64())
            .unwrap_or(0.0);
        self.last = Some(now);

        // After a long closed spell the deltas would average over minutes;
        // seed instead of reporting a fake "now".
        if dt > 5.0 {
            self.prev_cpu = None;
            self.prev_net = None;
        }

        if let Some(next) = cpu::read() {
            if let Some(prev) = &self.prev_cpu {
                // Keep the last value when there is no usable delta yet.
                if let Some(usage) = cpu::usage(prev, &next) {
                    self.cpu = Some(usage);
                }
            }
            self.prev_cpu = Some(next);
        }
        self.mem = mem::read();

        if let Some(next) = net::read() {
            if dt > 0.0 {
                if let Some(prev) = &self.prev_net {
                    if let Some(rate) = net::rate(prev, &next, dt) {
                        self.net_rate = Some(rate);
                    }
                }
            }
            self.prev_net = Some(next.clone());
            self.net = Some(next);
        }

        self.drives = disks::read();
        self.battery = battery::read();

        if let Some(disk) = diskio::read() {
            if let Some(prev) = &self.prev_disk {
                if dt > 0.0 {
                    self.disk_rate = diskio::rate(prev, &disk, dt);
                }
            }
            self.prev_disk = Some(disk);
        }

        if let Some(iface) = &self.net {
            self.net_info = net::info(&iface.iface);
            if let Some(info) = self.net_info.as_mut() {
                // One `ip` call per interface/carrier change, and at most
                // every 30 s while the link stays up.
                let key = (iface.iface.clone(), info.up);
                // The `ip` call is a short process on the UI thread; only the
                // page that shows the address pays for it.
                let stale = wants_ip
                    && (self.net_ip_key != key
                        || self.net_ip_at.is_none_or(|at| at.elapsed().as_secs() >= 30));
                if stale {
                    self.net_ip = net::address(&iface.iface);
                    self.net_ip_key = key;
                    self.net_ip_at = Some(now);
                }
                info.ipv4 = self.net_ip.clone();
            }
        }

        self.pressure = pressure::read();
        self.fans = fans::read();
        self.refresh_fan_state();

        if page_open {
            self.cpu_temp_c = cpu::temperature();
            self.cpu_mhz = cpu::mhz();
            self.cpu_base_mhz = cpu::base_mhz();
            self.uptime_s = cpu::uptime_s();
        }

        if keep_history {
            let sample = self.data();
            self.history.push(&sample);
        }
    }

    /// The GPU and power readings from `services::meter` (off the UI thread:
    /// the first NVML call costs about twenty milliseconds).
    pub fn set_meter(&mut self, gpu: Option<Gpu>, power_w: Option<f32>) {
        self.gpu = gpu;
        self.power_w = power_w;
    }

    /// The battery as the resting pill wants it: (percent, charging or on
    /// the adapter). `None` on a machine without one.
    pub fn battery_state(&self) -> Option<(u8, bool)> {
        self.battery.map(|b| {
            (
                b.capacity.min(100.0) as u8,
                b.status == battery::Status::Charging || b.on_ac,
            )
        })
    }

    /// Re-read the fan preset (after a press, without waiting for the tick).
    pub fn refresh_fan_state(&mut self) {
        let conf = fan::conf_text().and_then(|text| fan::conf_preset(&text));
        self.fan_state = Some(fan::state_of(
            fan::curve_pwm1_enable(),
            conf.as_deref(),
            fan::helper_available(),
        ));
    }

    /// The process lists from the sampler thread (`services::processes`).
    pub fn set_processes(
        &mut self,
        cpu: Vec<procs::Process>,
        mem: Vec<procs::Process>,
        io: Vec<procs::Process>,
        io_sampled: bool,
    ) {
        self.top_cpu = cpu;
        self.top_mem = mem;
        self.top_io = io;
        self.io_sampled = io_sampled;
    }

    /// A snapshot for the page, owned by the UI.
    pub fn data(&self) -> system::Data {
        system::Data {
            cpu: self.cpu.clone(),
            mem: self.mem,
            drives: self.drives.clone(),
            net: self.net.clone(),
            net_rate: self.net_rate,
            net_info: self.net_info.clone(),
            pressure: self.pressure,
            fans: self.fans.clone(),
            fan_state: self.fan_state.clone(),
            disk_rate: self.disk_rate,
            battery: self.battery,
            gpu: self.gpu.clone(),
            power_w: self.power_w,
            cpu_temp_c: self.cpu_temp_c,
            cpu_mhz: self.cpu_mhz,
            cpu_base_mhz: self.cpu_base_mhz,
            uptime_s: self.uptime_s,
            top_cpu: self.top_cpu.clone(),
            top_mem: self.top_mem.clone(),
            top_io: self.top_io.clone(),
            io_sampled: self.io_sampled,
            history: self.history.clone(),
        }
    }
}
