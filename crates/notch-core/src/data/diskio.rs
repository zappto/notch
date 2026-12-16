//! `/proc/diskstats`: bytes read and written across the machine's whole disks.
//!
//! One line per block device; only the whole disks (`/sys/block`) are summed,
//! so a disk and its partitions aren't counted twice. The kernel's sector
//! count is in 512-byte units by definition; throughput is the difference
//! between two reads.

use std::collections::HashSet;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counters {
    /// Bytes read since boot.
    pub read: u64,
    /// Bytes written since boot.
    pub written: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rate {
    pub read_bps: f64,
    pub write_bps: f64,
}

/// Sum the counters of the devices that are whole disks in `whole`.
pub fn parse(text: &str, whole: &HashSet<String>) -> Counters {
    let mut out = Counters::default();

    for line in text.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        // major minor name reads merged sectors_read ms writes merged sectors_written ...
        if fields.len() < 10 || !whole.contains(fields[2]) {
            continue;
        }
        let read: u64 = fields[5].parse().unwrap_or(0);
        let written: u64 = fields[9].parse().unwrap_or(0);
        out.read = out.read.saturating_add(read.saturating_mul(512));
        out.written = out.written.saturating_add(written.saturating_mul(512));
    }

    out
}

pub fn read() -> Option<Counters> {
    let text = std::fs::read_to_string("/proc/diskstats").ok()?;
    Some(parse(&text, &whole_disks()))
}

/// The names of the whole block devices this machine has.
pub fn whole_disks() -> HashSet<String> {
    std::fs::read_dir("/sys/block")
        .map(|entries| {
            entries
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}

/// Throughput between two reads taken `dt` seconds apart.
pub fn rate(prev: &Counters, next: &Counters, dt: f64) -> Option<Rate> {
    if dt <= 0.0 {
        return None;
    }
    Some(Rate {
        read_bps: next.read.saturating_sub(prev.read) as f64 / dt,
        write_bps: next.written.saturating_sub(prev.written) as f64 / dt,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATS: &str = "\
 259       0 nvme0n1 120938 200 4096000 1200 88000 100 2048000 800 0 0 0
 259       1 nvme0n1p1 118000 190 4000000 1100 87000 90 2000000 700 0 0 0
   8       0 sda 10 0 2048 4 20 0 4096 6 0 0 0
   7       0 loop0 1 0 8 0 2 0 16 0 0 0 0
";

    fn whole(names: &[&str]) -> HashSet<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn whole_disks_are_summed_and_partitions_are_not_double_counted() {
        let c = parse(STATS, &whole(&["nvme0n1", "sda", "loop0"]));
        // nvme0n1 4096000 + sda 2048 + loop0 8 sectors, ×512.
        assert_eq!(c.read, (4_096_000 + 2_048 + 8) * 512);
        assert_eq!(c.written, (2_048_000 + 4_096 + 16) * 512);
    }

    #[test]
    fn a_partition_alone_counts_for_nothing() {
        let c = parse(STATS, &whole(&["nvme0n1p1"]));
        assert_eq!(c.read, 4_000_000 * 512);
        assert_eq!(c.written, 2_000_000 * 512);
    }

    #[test]
    fn throughput_is_the_delta_over_time() {
        let a = Counters {
            read: 1_000,
            written: 500,
        };
        let b = Counters {
            read: 3_000,
            written: 2_500,
        };
        let r = rate(&a, &b, 2.0).unwrap();
        assert!((r.read_bps - 1_000.0).abs() < 0.01);
        assert!((r.write_bps - 1_000.0).abs() < 0.01);
        assert!(rate(&a, &b, 0.0).is_none());
    }
}
