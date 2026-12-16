//! The last minute of every reading, one sample a second.
//!
//! One fixed ring of samples: a sample costs a few stores and no allocation,
//! and the whole minute is a 2.4 KB copy when the page takes a snapshot once
//! a second. A missing reading is stored as NaN, so a chart leaves a gap
//! instead of drawing a false zero (`sysmon.rs:329-345`).

use super::{Data, Module};

/// One minute, as the reference keeps it (`sysmon.rs:14`).
pub const HISTORY_LEN: usize = 60;

#[derive(Clone, Copy, Debug)]
struct Sample {
    cpu: f32,
    gpu: f32,
    mem: f32,
    drive: f32,
    net_down: f32,
    net_up: f32,
    power: f32,
    disk_read: f32,
    disk_write: f32,
}

impl Default for Sample {
    fn default() -> Self {
        Self {
            cpu: f32::NAN,
            gpu: f32::NAN,
            mem: f32::NAN,
            drive: f32::NAN,
            net_down: f32::NAN,
            net_up: f32::NAN,
            power: f32::NAN,
            disk_read: f32::NAN,
            disk_write: f32::NAN,
        }
    }
}

impl Sample {
    fn new(data: &Data) -> Self {
        let real = |v: Option<f32>| v.filter(|v| v.is_finite()).unwrap_or(f32::NAN);
        let disk = data.disk_rate.map(|r| (r.read_bps + r.write_bps) as f32);
        Self {
            cpu: real(data.cpu.as_ref().map(|c| c.load)),
            gpu: real(data.gpu.as_ref().map(|g| g.util)),
            mem: real(data.mem.as_ref().map(|m| m.used_fraction())),
            drive: real(disk),
            net_down: real(data.net_rate.map(|r| r.rx_bps as f32)),
            net_up: real(data.net_rate.map(|r| r.tx_bps as f32)),
            power: real(data.power_w),
            disk_read: real(data.disk_rate.map(|r| r.read_bps as f32)),
            disk_write: real(data.disk_rate.map(|r| r.write_bps as f32)),
        }
    }
}

#[derive(Clone, Debug)]
pub struct History {
    rows: [Sample; HISTORY_LEN],
    /// Where the next sample goes.
    slot: usize,
    /// How many of the 60 slots hold a sample. The rest are never read.
    len: usize,
}

impl Default for History {
    fn default() -> Self {
        Self {
            rows: [Sample::default(); HISTORY_LEN],
            slot: 0,
            len: 0,
        }
    }
}

impl History {
    /// Record one reading of every series.
    pub fn push(&mut self, data: &Data) {
        self.rows[self.slot] = Sample::new(data);
        self.slot = (self.slot + 1) % HISTORY_LEN;
        self.len = (self.len + 1).min(HISTORY_LEN);
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    fn series(&self, f: fn(&Sample) -> f32) -> impl Iterator<Item = f32> + '_ {
        let start = (self.slot + HISTORY_LEN - self.len) % HISTORY_LEN;
        (0..self.len).map(move |k| f(&self.rows[(start + k) % HISTORY_LEN]))
    }

    /// One module's samples, oldest first.
    pub fn values(&self, module: Module) -> impl Iterator<Item = f32> + '_ {
        let field: fn(&Sample) -> f32 = match module {
            Module::Cpu => |s| s.cpu,
            Module::Gpu => |s| s.gpu,
            Module::Memory => |s| s.mem,
            Module::Drives => |s| s.drive,
            Module::Network => |s| s.net_down,
            Module::Power => |s| s.power,
            // Fans have no minute ring; the chip carries its own level.
            Module::Fan => |_| f32::NAN,
        };
        self.series(field)
    }

    /// Uploads, for the network's two-sided chart.
    pub fn net_up(&self) -> impl Iterator<Item = f32> + '_ {
        self.series(|s| s.net_up)
    }

    pub fn disk_read(&self) -> impl Iterator<Item = f32> + '_ {
        self.series(|s| s.disk_read)
    }

    pub fn disk_write(&self) -> impl Iterator<Item = f32> + '_ {
        self.series(|s| s.disk_write)
    }

    /// The largest real sample in the minute (0 when there is none), which is
    /// what an unlabelled rate is scaled against.
    pub fn peak(&self, module: Module) -> f32 {
        self.values(module)
            .filter(|v| v.is_finite())
            .fold(0.0, f32::max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use notch_core::data::cpu::Usage;
    use notch_core::data::net::Rate;

    fn data(load: f32) -> Data {
        Data {
            cpu: Some(Usage {
                load,
                user: load / 2.0,
                system: load / 2.0,
                cores: Vec::new(),
            }),
            ..Default::default()
        }
    }

    #[test]
    fn the_ring_keeps_the_last_minute_oldest_first() {
        let mut h = History::default();
        for i in 0..65 {
            h.push(&data(i as f32 / 100.0));
        }
        assert_eq!(h.len(), HISTORY_LEN);
        let cpu: Vec<f32> = h.values(Module::Cpu).collect();
        assert_eq!(cpu.len(), HISTORY_LEN);
        // Samples 0..5 fell out; the oldest kept is sample 5.
        assert!((cpu[0] - 0.05).abs() < 1e-6, "oldest {}", cpu[0]);
        assert!((cpu[59] - 0.64).abs() < 1e-6, "newest {}", cpu[59]);
    }

    #[test]
    fn a_short_history_is_its_own_length() {
        let mut h = History::default();
        assert!(h.is_empty());
        h.push(&data(0.5));
        h.push(&data(0.6));
        let cpu: Vec<f32> = h.values(Module::Cpu).collect();
        assert_eq!(cpu, vec![0.5, 0.6]);
    }

    #[test]
    fn a_missing_reading_leaves_a_gap_not_a_zero() {
        let mut h = History::default();
        h.push(&data(0.25));
        // No GPU reading: its series must be a hole, not 0 %.
        let gpu: Vec<f32> = h.values(Module::Gpu).collect();
        assert!(gpu[0].is_nan());
        assert_eq!(h.peak(Module::Gpu), 0.0);
    }

    #[test]
    fn up_down_and_disk_keep_their_own_series() {
        let mut h = History::default();
        h.push(&Data {
            net_rate: Some(Rate {
                rx_bps: 1_200_000.0,
                tx_bps: 80_000.0,
            }),
            ..Default::default()
        });
        assert_eq!(h.values(Module::Network).next().unwrap(), 1_200_000.0);
        assert_eq!(h.net_up().next().unwrap(), 80_000.0);
    }

    #[test]
    fn every_module_has_its_own_row() {
        for (i, m) in Module::ALL.into_iter().enumerate() {
            assert_eq!(m.index(), i, "{m:?}");
        }
    }
}
