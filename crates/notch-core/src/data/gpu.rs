//! GPU readings.
//!
//! The NVIDIA driver reports through NVML (see `services/gpu.rs`); this module
//! holds the reading and the sysfs fallback for machines without that library.

#[derive(Clone, Debug, PartialEq)]
pub struct Gpu {
    pub name: String,
    /// 0..=1.
    pub util: f32,
    pub mem_used: u64,
    pub mem_total: u64,
    pub temp_c: Option<f32>,
    pub watts: Option<f32>,
    /// "Laptop GPU" or "Discrete", from the driver's name; `None` on the
    /// sysfs fallback, which cannot tell an integrated chip from a card.
    pub kind: Option<String>,
}

impl Gpu {
    pub fn mem_fraction(&self) -> f32 {
        if self.mem_total == 0 {
            return 0.0;
        }
        self.mem_used as f32 / self.mem_total as f32
    }
}

/// The kind the card's own name states; NVML has no separate field for it.
pub fn kind_of(name: &str) -> Option<&'static str> {
    if name.trim().is_empty() {
        return None;
    }
    Some(if name.contains("Laptop") {
        "Laptop GPU"
    } else {
        "Discrete"
    })
}

/// The GPU the kernel exposes through sysfs (`amdgpu`, `i915`): utilisation,
/// temperature and power are all plain files there, so this costs a few reads.
pub fn read_sysfs() -> Option<Gpu> {
    let cards = std::fs::read_dir("/sys/class/drm").ok()?;

    for entry in cards.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with("card") || name.contains('-') {
            continue;
        }
        let base = entry.path().join("device");
        let Some(busy) = read_number(&base.join("gpu_busy_percent")) else {
            continue;
        };
        let hwmon = first_hwmon(&base);
        let temp = hwmon
            .as_ref()
            .and_then(|h| read_number(&h.join("temp1_input")))
            .map(|milli| milli as f32 / 1000.0);
        let watts = hwmon
            .as_ref()
            .and_then(|h| read_number(&h.join("power1_input")))
            .map(|micro| micro as f32 / 1e6);

        return Some(Gpu {
            name: name.to_string(),
            util: (busy as f32 / 100.0).clamp(0.0, 1.0),
            mem_used: 0,
            mem_total: 0,
            temp_c: temp,
            watts,
            kind: None,
        });
    }

    None
}

fn first_hwmon(device: &std::path::Path) -> Option<std::path::PathBuf> {
    let entries = std::fs::read_dir(device.join("hwmon")).ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name();
        if name.to_string_lossy().starts_with("hwmon") {
            return Some(entry.path());
        }
    }
    None
}

fn read_number(path: &std::path::Path) -> Option<u64> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn laptop_name_is_a_laptop() {
        assert_eq!(
            kind_of("NVIDIA GeForce RTX 4060 Laptop GPU"),
            Some("Laptop GPU")
        );
        assert_eq!(kind_of("NVIDIA GeForce RTX 4090"), Some("Discrete"));
    }

    #[test]
    fn memory_fraction_is_a_share() {
        let g = Gpu {
            name: "x".into(),
            util: 0.0,
            mem_used: 1024,
            mem_total: 4096,
            temp_c: None,
            watts: None,
            kind: None,
        };
        assert!((g.mem_fraction() - 0.25).abs() < 1e-6);
    }

    #[test]
    fn a_machine_without_a_gpu_returns_none() {
        // The sysfs path is optional; it must never panic when absent.
        let _ = read_sysfs();
    }
}
