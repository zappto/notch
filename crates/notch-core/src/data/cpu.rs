//! `/proc/stat`: the CPU's time counters, and the load between two reads.
//!
//! The kernel counts time in USER_HZ ticks per CPU (and one aggregate line).
//! A single read says nothing; load is always a difference between two reads.

/// One line of `/proc/stat`: the tick counters for a CPU.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Times {
    pub user: u64,
    pub nice: u64,
    pub system: u64,
    pub idle: u64,
    pub iowait: u64,
    pub irq: u64,
    pub softirq: u64,
    pub steal: u64,
}

impl Times {
    pub fn total(&self) -> u64 {
        self.user
            + self.nice
            + self.system
            + self.idle
            + self.iowait
            + self.irq
            + self.softirq
            + self.steal
    }

    /// Time not spent idle (iowait counts as idle: the CPU is waiting, not busy).
    pub fn busy(&self) -> u64 {
        self.total().saturating_sub(self.idle + self.iowait)
    }
}

/// Counters at one instant: the aggregate line and one entry per core.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub all: Times,
    pub cores: Vec<Times>,
}

/// Load between two snapshots, as fractions in `0..=1`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Usage {
    pub load: f32,
    pub user: f32,
    pub system: f32,
    pub cores: Vec<f32>,
}

/// The warmest temperature of the CPU package, in °C, from `hwmon`
/// (`coretemp`, `k10temp`, `zenpower`, `cpu_thermal`). `None` when the
/// machine reports none: the page then says so instead of inventing a value.
pub fn temperature() -> Option<f32> {
    const CPU_SENSORS: &[&str] = &["coretemp", "k10temp", "zenpower", "cpu_thermal"];

    for entry in std::fs::read_dir("/sys/class/hwmon").ok()?.flatten() {
        let name = std::fs::read_to_string(entry.path().join("name")).unwrap_or_default();
        if !CPU_SENSORS.contains(&name.trim()) {
            continue;
        }
        let mut warmest: Option<f32> = None;
        for file in std::fs::read_dir(entry.path()).ok()?.flatten() {
            let name = file.file_name();
            let name = name.to_string_lossy();
            if !name.starts_with("temp") || !name.ends_with("_input") {
                continue;
            }
            let Some(milli) = read_number(file.path()) else {
                continue;
            };
            let c = (milli / 1000.0) as f32;
            if (0.0..200.0).contains(&c) {
                warmest = Some(warmest.map_or(c, |w| w.max(c)));
            }
        }
        if warmest.is_some() {
            return warmest;
        }
    }
    None
}

/// The current CPU speed in MHz, from `cpufreq`, else `/proc/cpuinfo`.
pub fn mhz() -> Option<u32> {
    if let Some(khz) = read_number("/sys/devices/system/cpu/cpu0/cpufreq/scaling_cur_freq") {
        return Some((khz / 1000.0) as u32);
    }
    let info = std::fs::read_to_string("/proc/cpuinfo").ok()?;
    parse_cpuinfo_mhz(&info)
}

/// The rated base speed in MHz, where the kernel exposes it.
pub fn base_mhz() -> Option<u32> {
    read_number("/sys/devices/system/cpu/cpu0/cpufreq/base_frequency")
        .map(|khz| (khz / 1000.0) as u32)
}

/// Seconds since boot (`/proc/uptime`).
pub fn uptime_s() -> Option<u64> {
    let text = std::fs::read_to_string("/proc/uptime").ok()?;
    parse_uptime(&text)
}

pub fn parse_uptime(text: &str) -> Option<u64> {
    let seconds: f64 = text.split_whitespace().next()?.parse().ok()?;
    Some(seconds as u64)
}

/// `cpu MHz : 3400.000` from `/proc/cpuinfo`, rounded to whole MHz.
pub fn parse_cpuinfo_mhz(text: &str) -> Option<u32> {
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        if key.trim() != "cpu MHz" {
            continue;
        }
        let mhz: f64 = value.trim().parse().ok()?;
        return Some(mhz.round() as u32);
    }
    None
}

fn read_number(path: impl AsRef<std::path::Path>) -> Option<f64> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// Parse `/proc/stat`. `None` when the aggregate line is missing or short.
pub fn parse(stat: &str) -> Option<Snapshot> {
    let mut snapshot = Snapshot::default();
    let mut saw_all = false;

    for line in stat.lines() {
        let mut fields = line.split_whitespace();
        let Some(name) = fields.next() else { continue };
        if !name.starts_with("cpu") {
            continue;
        }

        let mut n = [0u64; 8];
        let mut count = 0;
        for (i, slot) in n.iter_mut().enumerate() {
            match fields.next().and_then(|v| v.parse::<u64>().ok()) {
                Some(v) => {
                    *slot = v;
                    count = i + 1;
                }
                None => break,
            }
        }
        if count < 4 {
            continue;
        }

        let times = Times {
            user: n[0],
            nice: n[1],
            system: n[2],
            idle: n[3],
            iowait: n[4],
            irq: n[5],
            softirq: n[6],
            steal: n[7],
        };

        if name == "cpu" {
            snapshot.all = times;
            saw_all = true;
        } else if name[3..].chars().all(|c| c.is_ascii_digit()) {
            snapshot.cores.push(times);
        }
    }

    saw_all.then_some(snapshot)
}

/// The load between two snapshots taken from the same machine.
pub fn usage(prev: &Snapshot, next: &Snapshot) -> Option<Usage> {
    let share = |now: &Times, before: &Times| -> Option<(f32, f32, f32)> {
        let total = now.total().checked_sub(before.total())?;
        if total == 0 {
            return None;
        }
        let d = |a: u64, b: u64| (a.saturating_sub(b)) as f32 / total as f32;
        let user = d(now.user + now.nice, before.user + before.nice);
        let system = d(
            now.system + now.irq + now.softirq + now.steal,
            before.system + before.irq + before.softirq + before.steal,
        );
        let load = (now.busy().saturating_sub(before.busy())) as f32 / total as f32;
        Some((load.clamp(0.0, 1.0), user, system))
    };

    let (load, user, system) = share(&next.all, &prev.all)?;

    let cores = next
        .cores
        .iter()
        .zip(prev.cores.iter())
        .map(|(now, before)| share(now, before).map_or(0.0, |(load, _, _)| load))
        .collect();

    Some(Usage {
        load,
        user,
        system,
        cores,
    })
}

/// Read and parse `/proc/stat` on this machine.
pub fn read() -> Option<Snapshot> {
    parse(&std::fs::read_to_string("/proc/stat").ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The first lines of this machine's `/proc/stat` (16 cores, four shown).
    const FIXTURE: &str = "\
cpu  330257 31560 134223 11145605 16051 38745 11055 0 0 0
cpu0 20991 3180 12620 683268 1324 2035 3571 0 0 0
cpu1 11192 885 3596 720609 607 640 686 0 0 0
cpu2 50960 3506 17076 645122 1708 1892 877 0 0 0
cpu3 37461 1468 7346 680867 849 3992 345 0 0 0
intr 12345 0 0
ctxt 999
";

    #[test]
    fn parses_the_aggregate_and_each_core() {
        let s = parse(FIXTURE).unwrap();
        assert_eq!(s.all.user, 330257);
        assert_eq!(s.all.idle, 11145605);
        assert_eq!(s.all.steal, 0);
        assert_eq!(s.cores.len(), 4);
        assert_eq!(s.cores[2].system, 17076);
    }

    #[test]
    fn a_line_without_cpu_counters_is_not_a_snapshot() {
        assert!(parse("intr 1 2 3\nctxt 4\n").is_none());
        assert!(parse("cpu 1 2\n").is_none(), "too few fields");
    }

    #[test]
    fn load_is_the_busy_share_of_the_delta() {
        let before = parse(FIXTURE).unwrap();
        let after = parse(
            "cpu  340257 31560 134223 11165605 16051 38745 11055 0 0 0\n\
             cpu0 20991 3180 12620 683268 1324 2035 3571 0 0 0\n\
             cpu1 11192 885 3596 720609 607 640 686 0 0 0\n\
             cpu2 50960 3506 17076 645122 1708 1892 877 0 0 0\n\
             cpu3 37461 1468 7346 680867 849 3992 345 0 0 0\n",
        )
        .unwrap();

        let u = usage(&before, &after).unwrap();
        // +10000 user and +20000 idle = 30000 total, so a third is busy.
        let third = 1.0 / 3.0;
        assert!((u.load - third).abs() < 1e-4, "load {}", u.load);
        assert!((u.user - third).abs() < 1e-4);
        assert!(u.system.abs() < 1e-4);
        assert_eq!(u.cores.len(), 4);
    }

    #[test]
    fn iowait_counts_as_idle_not_busy() {
        let before = parse("cpu 0 0 0 1000 0 0 0 0\n").unwrap();
        let after = parse("cpu 0 0 0 2000 500 0 0 0\n").unwrap();
        let u = usage(&before, &after).unwrap();
        assert!(u.load < 1e-6, "idle + iowait is not load: {}", u.load);
    }

    #[test]
    fn two_identical_snapshots_have_no_usage() {
        let s = parse(FIXTURE).unwrap();
        assert!(usage(&s, &s).is_none(), "no elapsed ticks");
    }

    #[test]
    fn this_machine_reports_cores() {
        let s = read().expect("/proc/stat is readable on Linux");
        assert!(s.all.total() > 0);
        assert!(!s.cores.is_empty());
    }
}

#[cfg(test)]
mod extra_tests {
    use super::*;

    #[test]
    fn uptime_is_the_first_seconds_of_proc_uptime() {
        assert_eq!(parse_uptime("12345.67 45678.90\n"), Some(12345));
        assert_eq!(parse_uptime("0.5 1.0"), Some(0));
        assert_eq!(parse_uptime("nonsense"), None);
    }

    #[test]
    fn the_speed_is_read_from_cpuinfo_when_cpufreq_is_missing() {
        let info = "processor\t: 0\ncpu MHz\t\t: 3400.123\n\n";
        assert_eq!(parse_cpuinfo_mhz(info), Some(3400));
        assert_eq!(parse_cpuinfo_mhz("processor : 0\n"), None);
    }
}
