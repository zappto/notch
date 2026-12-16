//! Small formatting helpers shared by pages, in the reference's units.
//!
//! Sizes and rates are binary (1 KB = 1024 B) but keep the familiar labels,
//! as Windows and the reference show them (`sysmon.rs:787-833`); percentages,
//! speeds, uptime and watts follow its formats too (`sysmon.rs:770-886`).

const KIB: f64 = 1024.0;
const MIB: f64 = KIB * 1024.0;
const GIB: f64 = MIB * 1024.0;

/// "512 MB", "9.6 GB", "212 GB", "1.8 TB".
pub fn bytes(n: u64) -> String {
    let gb = n as f64 / GIB;
    if gb >= 1000.0 {
        let tb = gb / 1024.0;
        if tb >= 10.0 {
            format!("{tb:.0} TB")
        } else {
            format!("{tb:.1} TB")
        }
    } else if gb >= 10.0 {
        format!("{gb:.0} GB")
    } else if gb >= 1.0 {
        format!("{gb:.1} GB")
    } else {
        format!("{:.0} MB", n as f64 / MIB)
    }
}

/// "0 KB/s", "4.2 KB/s", "84 KB/s", "1.2 MB/s", "1.1 GB/s".
pub fn rate(bytes_per_s: f64) -> String {
    let b = if bytes_per_s.is_finite() {
        bytes_per_s.max(0.0)
    } else {
        0.0
    };
    let kb = b / KIB;
    if kb < 0.5 {
        "0 KB/s".into()
    } else if kb < 9.95 {
        format!("{kb:.1} KB/s")
    } else if kb < 999.5 {
        format!("{kb:.0} KB/s")
    } else if b < 9.95 * MIB {
        format!("{:.1} MB/s", b / MIB)
    } else if b < 999.5 * MIB {
        format!("{:.0} MB/s", b / MIB)
    } else {
        format!("{:.1} GB/s", b / GIB)
    }
}

/// "23%".
pub fn pct(f: f32) -> String {
    format!("{}%", (f * 100.0).round().clamp(0.0, 100.0) as i32)
}

/// An app's CPU share: "0%", "4.2%", "23%".
pub fn app_cpu(f: f32) -> String {
    let p = f64::from(f.clamp(0.0, 1.0)) * 100.0;
    if p < 0.05 {
        "0%".into()
    } else if p < 9.95 {
        format!("{p:.1}%")
    } else {
        format!("{p:.0}%")
    }
}

/// "2.6 GHz", "800 MHz".
pub fn speed(mhz: u32) -> String {
    if mhz >= 1000 {
        format!("{:.1} GHz", f64::from(mhz) / 1000.0)
    } else {
        format!("{mhz} MHz")
    }
}

/// Time since boot: "3 d 4 h", "4 h 12 min", "12 min".
pub fn uptime(secs: u64) -> String {
    let mins = secs / 60;
    let (d, h, m) = (mins / 1440, mins / 60 % 24, mins % 60);
    if d > 0 {
        format!("{d} d {h} h")
    } else if h > 0 {
        format!("{h} h {m} min")
    } else {
        format!("{m} min")
    }
}

/// Battery time left: "2 h 14 min left", "35 min left".
pub fn time_left(secs: u64) -> String {
    let mins = secs / 60;
    if mins >= 60 {
        format!("{} h {} min left", mins / 60, mins % 60)
    } else {
        format!("{} min left", mins.max(1))
    }
}

/// Watts: "8.2 W", "45 W".
pub fn watts(w: f32) -> String {
    let w = f64::from(w.abs());
    if w < 9.95 {
        format!("{w:.1} W")
    } else {
        format!("{w:.0} W")
    }
}

/// A temperature: "54°".
pub fn temp(c: f32) -> String {
    format!("{}°", c.round() as i32)
}

/// A link speed in bits per second: "1 Gbps", "866 Mbps".
pub fn link(bps: u64) -> String {
    let m = bps as f64 / 1e6;
    if m >= 1000.0 {
        let g = m / 1000.0;
        if (g - g.round()).abs() < 0.05 {
            format!("{:.0} Gbps", g)
        } else {
            format!("{g:.1} Gbps")
        }
    } else {
        format!("{m:.0} Mbps")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_are_binary_with_the_familiar_labels() {
        assert_eq!(bytes(512 * 1024 * 1024), "512 MB");
        assert_eq!(bytes(15_582_248 * 1024), "15 GB");
        assert_eq!(bytes(16 * 1024 * 1024 * 1024), "16 GB");
        assert_eq!(bytes(9_600_000_000), "8.9 GB");
        assert_eq!(bytes(1_800_000_000_000), "1.6 TB");
    }

    #[test]
    fn rates_keep_the_per_second() {
        assert_eq!(rate(0.0), "0 KB/s");
        assert_eq!(rate(4_300.0), "4.2 KB/s");
        assert_eq!(rate(86_000.0), "84 KB/s");
        assert_eq!(rate(1_200_000.0), "1.1 MB/s");
        assert_eq!(rate(f64::NAN), "0 KB/s");
    }

    #[test]
    fn percentages_round_to_whole_numbers() {
        assert_eq!(pct(0.234), "23%");
        assert_eq!(pct(1.2), "100%");
        assert_eq!(app_cpu(0.0001), "0%");
        assert_eq!(app_cpu(0.042), "4.2%");
        assert_eq!(app_cpu(0.23), "23%");
    }

    #[test]
    fn the_small_formats_match_the_reference() {
        assert_eq!(speed(3400), "3.4 GHz");
        assert_eq!(speed(800), "800 MHz");
        assert_eq!(uptime(3 * 86_400 + 4 * 3600), "3 d 4 h");
        assert_eq!(uptime(4 * 3600 + 12 * 60), "4 h 12 min");
        assert_eq!(uptime(12 * 60), "12 min");
        assert_eq!(time_left(2 * 3600 + 14 * 60), "2 h 14 min left");
        assert_eq!(time_left(35 * 60), "35 min left");
        assert_eq!(watts(8.24), "8.2 W");
        assert_eq!(watts(45.0), "45 W");
        assert_eq!(temp(54.4), "54°");
        assert_eq!(link(867_000_000), "867 Mbps");
        assert_eq!(link(1_000_000_000), "1 Gbps");
    }
}
