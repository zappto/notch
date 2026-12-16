//! The CPU package's power draw, from RAPL (`/sys/class/powercap/intel-rapl:0`).
//!
//! The counter is in microjoules and wraps at `max_energy_range_uj`; wattage is
//! a difference over time. Reading `energy_uj` usually needs root, so this is
//! `None` on an ordinary user account — the page says so instead of guessing.

use std::path::{Path, PathBuf};
use std::time::Instant;

const RAPL: &str = "/sys/class/powercap/intel-rapl:0";

/// Watts from two counter reads, `dt` seconds apart, tolerating one wrap.
pub fn watts(previous: u64, now: u64, max: u64, dt: f64) -> Option<f32> {
    if dt <= 0.0 || max == 0 {
        return None;
    }
    let delta = if now >= previous {
        now - previous
    } else {
        max.saturating_sub(previous).saturating_add(now)
    };
    Some((delta as f64 / 1e6 / dt) as f32)
}

fn read_number(path: &Path) -> Option<u64> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// The counter and its wrap point, when the kernel lets us read them.
pub fn energy(dir: &Path) -> Option<(u64, u64)> {
    let now = read_number(&dir.join("energy_uj"))?;
    let max = read_number(&dir.join("max_energy_range_uj")).unwrap_or(u64::MAX);
    Some((now, max))
}

/// A meter that turns successive counter reads into watts.
#[derive(Default)]
pub struct Meter {
    last: Option<(u64, Instant)>,
    max: u64,
}

impl Meter {
    /// The package's draw since the previous call; `None` on the first call,
    /// when the counter cannot be read, or when the kernel hides it.
    pub fn sample(&mut self) -> Option<f32> {
        let dir = PathBuf::from(RAPL);
        let (energy, max) = energy(&dir)?;
        self.max = max;

        let now = Instant::now();
        let out = self.last.map(|(prev, at)| {
            let dt = now.duration_since(at).as_secs_f64();
            watts(prev, energy, max, dt)
        });
        self.last = Some((energy, now));
        out.flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_difference_is_watts() {
        // 1 000 000 µJ in 1 s = 1 W.
        let w = watts(1_000_000, 2_000_000, u64::MAX, 1.0).unwrap();
        assert!((w - 1.0).abs() < 1e-6);
    }

    #[test]
    fn a_wrap_counts_once() {
        let max = 10_000_000;
        // From 9 to 1 across the wrap: 2 units, not a huge negative.
        let w = watts(9_000_000, 2_000_000, max, 1.0).unwrap();
        assert!((w - 3.0).abs() < 1e-6);
    }

    #[test]
    fn no_time_means_no_watts() {
        assert!(watts(1, 2, 10, 0.0).is_none());
        assert!(watts(1, 2, 0, 1.0).is_none(), "a wrap point is required");
    }

    #[test]
    fn this_machine_reads_rapl_when_permitted() {
        // Root-only in practice; either way, no panic.
        let mut meter = Meter::default();
        let _ = meter.sample();
    }
}
