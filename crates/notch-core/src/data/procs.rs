//! The processes using the most, from `/proc/<pid>`.
//!
//! CPU is the difference between two reads of each process's time counters,
//! grouped by command name (its threads share one); memory is its resident
//! set. The kernel's userspace tick is a fixed 100 Hz on Linux (`USER_HZ`),
//! which is what `/proc` counts.

use std::collections::HashMap;

/// Rows the page lists (Stats lists eight too, `sysmon.rs:17`).
pub const TOP: usize = 8;
/// `USER_HZ`: the fixed tick both `/proc/stat` and `/proc/<pid>/stat` use.
const USER_HZ: f64 = 100.0;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Process {
    pub name: String,
    /// Share of all logical processors, 0..=1 (`sysmon.rs:290`).
    pub cpu: f32,
    /// Resident memory in bytes.
    pub rss: u64,
    /// Disk bytes this name moved per second, when the drives page asked.
    pub io_bps: u64,
}

/// One process's raw `/proc/<pid>/io` counters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Io {
    pub read: u64,
    pub write: u64,
}

#[derive(Clone, Copy, Debug, Default)]
struct Usage {
    ticks: u64,
    rss: u64,
}

/// Keeps the previous sample so CPU is a delta, and groups by command name.
#[derive(Default)]
pub struct Sampler {
    prev: Option<HashMap<String, u64>>,
    prev_io: Option<HashMap<String, Io>>,
    cores: u32,
}

impl Sampler {
    pub fn new(cores: u32) -> Self {
        Self {
            prev: None,
            prev_io: None,
            cores: cores.max(1),
        }
    }

    /// Two lists: by CPU share of the whole machine, then by resident memory.
    /// The first call has no delta yet, so its CPU list is empty.
    ///
    /// `rss` is what costs the second file per process; a page that does not
    /// list memory skips it.
    pub fn read(
        &mut self,
        dt: f64,
        rss: bool,
        io: bool,
    ) -> (Vec<Process>, Vec<Process>, Vec<Process>) {
        let (now, io_now) = scan(rss, io);
        let cpu = match &self.prev {
            Some(prev) if dt > 0.0 => {
                cpu_list(&now, prev, dt * USER_HZ * f64::from(self.cores.max(1)))
            }
            _ => Vec::new(),
        };
        self.prev = Some(now.iter().map(|(k, v)| (k.clone(), v.ticks)).collect());
        let io_list = match (&self.prev_io, &io_now) {
            (Some(prev), Some(now)) if dt > 0.0 => io_list(now, prev, dt),
            _ => Vec::new(),
        };
        if io_now.is_some() {
            self.prev_io = io_now;
        }
        (cpu, memory_list(&now), io_list)
    }
}

/// Group the processes alive now by command name.
fn scan(rss: bool, io: bool) -> (HashMap<String, Usage>, Option<HashMap<String, Io>>) {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return (HashMap::new(), None);
    };
    let mut out: HashMap<String, Usage> = HashMap::new();
    let mut io_out: HashMap<String, Io> = HashMap::new();

    for entry in entries.flatten() {
        if entry
            .file_name()
            .to_str()
            .and_then(|s| s.parse::<u32>().ok())
            .is_none()
        {
            continue;
        }
        let dir = entry.path();
        let Some(stat) = std::fs::read_to_string(dir.join("stat")).ok() else {
            continue;
        };
        let Some((name, rest)) = split_stat(&stat) else {
            continue;
        };
        let fields: Vec<&str> = rest.split_whitespace().collect();
        // After the ')' the fields start at #3 (state); utime is #14, stime #15.
        if fields.len() < 13 {
            continue;
        }
        let ticks = fields[11].parse::<u64>().unwrap_or(0) + fields[12].parse::<u64>().unwrap_or(0);
        let rss = if rss {
            std::fs::read_to_string(dir.join("status"))
                .ok()
                .and_then(|s| parse_vm_rss(&s))
                .unwrap_or(0)
        } else {
            0
        };
        if io {
            // Another user's process: ptrace rules hide the counters; the
            // list simply shows the processes this user can read.
            if let Ok(text) = std::fs::read_to_string(dir.join("io")) {
                if let Some(counts) = parse_io(&text) {
                    let entry = io_out.entry(name.clone()).or_default();
                    entry.read = entry.read.saturating_add(counts.read);
                    entry.write = entry.write.saturating_add(counts.write);
                }
            }
        }
        let usage = out.entry(name).or_default();
        usage.ticks = usage.ticks.saturating_add(ticks);
        usage.rss = usage.rss.saturating_add(rss);
    }

    (out, io.then_some(io_out))
}

/// `read_bytes`/`write_bytes` from `/proc/<pid>/io` (the disk counters, not
/// the syscall ones).
pub fn parse_io(text: &str) -> Option<Io> {
    let mut io = Io::default();
    let mut seen = false;
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value: u64 = value.trim().parse().ok()?;
        match key.trim() {
            "read_bytes" => {
                io.read = value;
                seen = true;
            }
            "write_bytes" => {
                io.write = value;
                seen = true;
            }
            _ => {}
        }
    }
    seen.then_some(io)
}

/// Per-name I/O rates between two readings, busiest first.
pub fn io_list(now: &HashMap<String, Io>, prev: &HashMap<String, Io>, dt: f64) -> Vec<Process> {
    let mut list: Vec<Process> = now
        .iter()
        .filter_map(|(name, counts)| {
            let was = prev.get(name).copied().unwrap_or_default();
            let delta = (counts.read.saturating_sub(was.read))
                .saturating_add(counts.write.saturating_sub(was.write));
            (delta > 0).then(|| Process {
                name: name.clone(),
                cpu: 0.0,
                rss: 0,
                io_bps: (delta as f64 / dt.max(0.001)) as u64,
            })
        })
        .collect();
    list.sort_by_key(|process| std::cmp::Reverse(process.io_bps));
    list.truncate(TOP);
    list
}

/// The command name and everything after its closing bracket. The name may
/// itself contain spaces and brackets, so the last `)` is the end.
fn split_stat(stat: &str) -> Option<(String, &str)> {
    let open = stat.find('(')?;
    let close = stat.rfind(')')?;
    (close > open).then(|| (stat[open + 1..close].to_string(), &stat[close + 1..]))
}

/// `VmRSS:  123456 kB` from `/proc/<pid>/status`, in bytes.
pub fn parse_vm_rss(status: &str) -> Option<u64> {
    for line in status.lines() {
        let Some(rest) = line.strip_prefix("VmRSS:") else {
            continue;
        };
        let kb: u64 = rest.split_whitespace().next()?.parse().ok()?;
        return Some(kb.saturating_mul(1024));
    }
    None
}

fn cpu_list(now: &HashMap<String, Usage>, prev: &HashMap<String, u64>, per: f64) -> Vec<Process> {
    let mut list: Vec<Process> = now
        .iter()
        .filter_map(|(name, usage)| {
            let before = prev.get(name).copied().unwrap_or(usage.ticks);
            let delta = usage.ticks.saturating_sub(before) as f64;
            (delta > 0.0).then(|| Process {
                name: name.clone(),
                cpu: (delta / per) as f32,
                rss: usage.rss,
                io_bps: 0,
            })
        })
        .collect();
    list.sort_by(|a, b| b.cpu.total_cmp(&a.cpu));
    list.truncate(TOP);
    list
}

fn memory_list(now: &HashMap<String, Usage>) -> Vec<Process> {
    let mut list: Vec<Process> = now
        .iter()
        .filter(|(_, usage)| usage.rss > 0)
        .map(|(name, usage)| Process {
            name: name.clone(),
            cpu: 0.0,
            rss: usage.rss,
            io_bps: 0,
        })
        .collect();
    list.sort_by_key(|p| std::cmp::Reverse(p.rss));
    list.truncate(TOP);
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_with_brackets_does_not_split_the_line() {
        let (name, rest) = split_stat("123 (chrome (renderer)) S 1 2 3").unwrap();
        assert_eq!(name, "chrome (renderer)");
        assert!(rest.trim_start().starts_with('S'));
    }

    #[test]
    fn vm_rss_is_kilobytes_in_status() {
        let status = "Name:\tfirefox\nVmRSS:\t   204800 kB\nVmSwap:\t 0 kB\n";
        assert_eq!(parse_vm_rss(status), Some(204_800 * 1024));
        assert_eq!(parse_vm_rss("Name:\tx\n"), None);
    }

    #[test]
    fn cpu_is_the_delta_share_of_the_whole_machine() {
        let mut now = HashMap::new();
        now.insert(
            "a".to_string(),
            Usage {
                ticks: 200,
                rss: 10,
            },
        );
        now.insert("b".to_string(), Usage { ticks: 100, rss: 5 });
        let prev = HashMap::from([("a".to_string(), 100u64), ("b".to_string(), 100u64)]);
        // One second, two cores: a used 100 ticks = 50 % of the machine.
        let list = cpu_list(&now, &prev, 1.0 * USER_HZ * 2.0);
        assert_eq!(list.len(), 1, "b did not move");
        assert_eq!(list[0].name, "a");
        assert!((list[0].cpu - 0.5).abs() < 1e-6);
    }

    #[test]
    fn memory_is_sorted_and_capped() {
        let mut now = HashMap::new();
        for i in 0..12u64 {
            now.insert(
                format!("p{i}"),
                Usage {
                    ticks: 0,
                    rss: i * 100,
                },
            );
        }
        let list = memory_list(&now);
        assert_eq!(list.len(), TOP);
        assert_eq!(list[0].name, "p11");
        assert!(list[0].rss > list[1].rss);
    }

    #[test]
    fn io_delta_per_second() {
        let mut prev = HashMap::new();
        prev.insert(
            "chrome".to_string(),
            Io {
                read: 100,
                write: 0,
            },
        );
        let now = HashMap::from([(
            "chrome".to_string(),
            Io {
                read: 1_100,
                write: 0,
            },
        )]);
        let list = io_list(&now, &prev, 2.0);
        assert_eq!(list[0].name, "chrome");
        assert_eq!(list[0].io_bps, 500);
    }
}
