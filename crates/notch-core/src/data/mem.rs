//! `/proc/meminfo`: how much memory this machine has, in kilobytes.
//!
//! The kernel reports `MemTotal`, `MemFree`, `MemAvailable`, `Buffers`,
//! `Cached`, and the swap pair; everything here is in KiB, exactly as written.

/// One `/proc/meminfo` read, in KiB.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reading {
    pub total: u64,
    pub free: u64,
    /// What a new program can still get without swapping (the useful "free").
    pub available: u64,
    pub buffers: u64,
    pub cached: u64,
    /// `SReclaimable`: kernel caches that can be handed back.
    pub sreclaimable: u64,
    /// `Shmem`: tmpfs and shared memory, already inside Cached.
    pub shmem: u64,
    pub swap_total: u64,
    pub swap_free: u64,
}

impl Reading {
    /// Memory in use: everything the kernel cannot hand out.
    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.available)
    }

    /// `used / total`, in `0..=1`.
    pub fn used_fraction(&self) -> f32 {
        if self.total == 0 {
            return 0.0;
        }
        self.used() as f32 / self.total as f32
    }

    pub fn swap_used(&self) -> u64 {
        self.swap_total.saturating_sub(self.swap_free)
    }

    /// Everything the kernel keeps as cache: page cache, buffers and the
    /// reclaimable slabs. The page shows it as one part.
    pub fn cached_total(&self) -> u64 {
        self.cached + self.buffers + self.sreclaimable
    }

    /// In use and not cache: the closest Linux has to Windows' "App".
    pub fn app(&self) -> u64 {
        self.used().saturating_sub(self.cached_total())
    }
}

/// Parse `/proc/meminfo`. `None` when `MemTotal` is missing or unreadable.
pub fn parse(meminfo: &str) -> Option<Reading> {
    let mut r = Reading::default();
    let mut saw_total = false;

    for line in meminfo.lines() {
        let mut fields = line.split_whitespace();
        let Some(name) = fields.next() else { continue };
        let Some(value) = fields.next().and_then(|v| v.parse::<u64>().ok()) else {
            continue;
        };

        match name {
            "MemTotal:" => {
                r.total = value;
                saw_total = true;
            }
            "MemFree:" => r.free = value,
            "MemAvailable:" => r.available = value,
            "Buffers:" => r.buffers = value,
            "Cached:" => r.cached = value,
            "SwapTotal:" => r.swap_total = value,
            "SwapFree:" => r.swap_free = value,
            _ => {}
        }
    }

    saw_total.then_some(r)
}

/// Read and parse `/proc/meminfo` on this machine.
pub fn read() -> Option<Reading> {
    parse(&std::fs::read_to_string("/proc/meminfo").ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The first lines of this machine's `/proc/meminfo`.
    const FIXTURE: &str = "\
MemTotal:       15582248 kB
MemFree:         5293972 kB
MemAvailable:    7578060 kB
Buffers:              24 kB
Cached:          2342120 kB
SwapCached:         1892 kB
Active:          3745136 kB
Inactive:        4427784 kB
SwapTotal:      16777212 kB
SwapFree:       15000000 kB
";

    #[test]
    fn parses_the_fields_we_show() {
        let r = parse(FIXTURE).unwrap();
        assert_eq!(r.total, 15_582_248);
        assert_eq!(r.free, 5_293_972);
        assert_eq!(r.available, 7_578_060);
        assert_eq!(r.buffers, 24);
        assert_eq!(r.cached, 2_342_120);
        assert_eq!(r.swap_total, 16_777_212);
        assert_eq!(r.swap_free, 15_000_000);
    }

    #[test]
    fn used_is_total_minus_available() {
        let r = parse(FIXTURE).unwrap();
        assert_eq!(r.used(), 15_582_248 - 7_578_060);
        let f = r.used_fraction();
        assert!((0.51..0.52).contains(&f), "used fraction {f}");
        assert_eq!(r.swap_used(), 1_777_212);
    }

    #[test]
    fn a_file_without_total_is_not_a_reading() {
        assert!(parse("MemFree: 1 kB\n").is_none());
    }

    #[test]
    fn this_machine_reports_memory() {
        let r = read().expect("/proc/meminfo is readable on Linux");
        assert!(r.total > 0);
        assert!(r.available <= r.total);
    }
}
