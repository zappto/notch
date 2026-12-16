//! Battery: what `/sys/class/power_supply/BAT*` reports.
//!
//! Charge is a percentage; power draw is `power_now` when the kernel gives it,
//! otherwise `current_now × voltage_now` (microamps × microvolts = picowatts).

use std::path::Path;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status {
    Charging,
    Discharging,
    Full,
    /// Plugged in, held at a charge limit (`Not charging`).
    NotCharging,
    #[default]
    Unknown,
}

impl Status {
    pub fn word(self) -> &'static str {
        match self {
            Status::Charging => "charging",
            Status::Discharging => "on battery",
            Status::Full => "full",
            Status::NotCharging => "not charging",
            Status::Unknown => "",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Battery {
    /// 0..=100.
    pub capacity: f32,
    pub status: Status,
    /// Watts, when the kernel reports them.
    pub watts: Option<f32>,
    /// Whether the machine is on the adapter.
    pub on_ac: bool,
    /// Full-charge and design capacity, in mWh, when the kernel reports them.
    pub full_mwh: Option<f64>,
    pub design_mwh: Option<f64>,
    /// Charge cycles the battery has been through.
    pub cycles: Option<u32>,
    /// Seconds until empty while discharging.
    pub time_left_s: Option<u64>,
}

impl Battery {
    /// Full charge against design: how much of the cell is left.
    pub fn health(&self) -> Option<f32> {
        let (full, design) = (self.full_mwh?, self.design_mwh?);
        (design > 0.0).then(|| (full / design).clamp(0.0, 1.0) as f32)
    }
}

pub fn parse_capacity(text: &str) -> Option<f32> {
    let value: f32 = text.trim().parse().ok()?;
    (0.0..=100.0).contains(&value).then_some(value)
}

pub fn parse_status(text: &str) -> Status {
    match text.trim() {
        "Charging" => Status::Charging,
        "Discharging" => Status::Discharging,
        "Full" => Status::Full,
        "Not charging" => Status::NotCharging,
        _ => Status::Unknown,
    }
}

/// Time from the charge counter: µAh / µA is hours.
pub fn time_left_charge(charge_uah: f64, current_ua: f64) -> Option<u64> {
    if charge_uah <= 0.0 || current_ua <= 0.0 {
        return None;
    }
    seconds(charge_uah / current_ua)
}

/// Time from the energy counter: µWh / µW is hours.
pub fn time_left_energy(energy_uwh: f64, power_uw: f64) -> Option<u64> {
    if energy_uwh <= 0.0 || power_uw <= 0.0 {
        return None;
    }
    seconds(energy_uwh / power_uw)
}

/// The kernel's estimate first, then charge over current; only while
/// discharging, and only a plausible span.
pub fn time_left(
    status: Status,
    charge_uah: Option<f64>,
    current_ua: Option<f64>,
    kernel: Option<u64>,
) -> Option<u64> {
    if status != Status::Discharging {
        return None;
    }
    if let Some(kernel) = kernel.filter(|v| (1..=86_400).contains(v)) {
        return Some(kernel);
    }
    time_left_charge(charge_uah?, current_ua?.abs())
}

fn seconds(hours: f64) -> Option<u64> {
    let seconds = (hours * 3600.0).round() as u64;
    (1..=86_400).contains(&seconds).then_some(seconds)
}

/// The first battery this machine has, if any (a desktop has none).
pub fn read() -> Option<Battery> {
    let entries = std::fs::read_dir("/sys/class/power_supply").ok()?;

    for entry in entries.flatten() {
        let name = entry.file_name();
        if !name.to_string_lossy().starts_with("BAT") {
            continue;
        }
        let base = entry.path();
        let capacity = std::fs::read_to_string(base.join("capacity"))
            .ok()
            .and_then(|s| parse_capacity(&s))?;
        let status = std::fs::read_to_string(base.join("status"))
            .map(|s| parse_status(&s))
            .unwrap_or_default();

        return Some(Battery {
            capacity,
            status,
            watts: read_watts(&base),
            on_ac: !matches!(status, Status::Discharging | Status::Unknown),
            full_mwh: energy_mwh(&base, "energy_full", "charge_full", "voltage_now"),
            design_mwh: energy_mwh(
                &base,
                "energy_full_design",
                "charge_full_design",
                "voltage_min_design",
            ),
            cycles: number(&base.join("cycle_count")).map(|v| v as u32),
            time_left_s: time_left(
                status,
                number(&base.join("charge_now")),
                number(&base.join("current_now")),
                number(&base.join("time_to_empty_now")).map(|v| v as u64),
            )
            .or_else(|| {
                // Some packs report only the energy counter; the existing
                // watts figure is current × voltage.
                if status != Status::Discharging {
                    return None;
                }
                let energy = number(&base.join("energy_now"))?;
                let power = f64::from(read_watts(&base)?) * 1e6;
                time_left_energy(energy, power)
            }),
        });
    }

    None
}

/// A cell's energy in mWh: `energy_*` (µWh) when the kernel has it, else the
/// charge (`charge_*`, µAh) times a voltage (µV) — many ThinkPads report only
/// the charge pair. `1 µAh × 1 µV = 1e-12 Wh`, so the product is `/1e9` mWh.
fn energy_mwh(base: &Path, energy: &str, charge: &str, voltage: &str) -> Option<f64> {
    if let Some(uw) = number(&base.join(energy)) {
        return Some(uw / 1000.0);
    }
    let charged = number(&base.join(charge))?;
    let volts = number(&base.join(voltage)).or_else(|| number(&base.join("voltage_now")))?;
    Some(charge_mwh(charged, volts))
}

fn charge_mwh(charge_uah: f64, volts_uv: f64) -> f64 {
    charge_uah * volts_uv / 1e9
}

fn read_watts(base: &Path) -> Option<f32> {
    if let Some(uw) = number(&base.join("power_now")) {
        return Some((uw / 1e6) as f32);
    }
    let current = number(&base.join("current_now"))?;
    let voltage = number(&base.join("voltage_now"))?;
    Some(((current * voltage) / 1e12) as f32)
}

fn number(path: &Path) -> Option<f64> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capacity_is_a_percentage() {
        assert_eq!(parse_capacity("91\n"), Some(91.0));
        assert_eq!(parse_capacity("0"), Some(0.0));
        assert_eq!(parse_capacity("101"), None);
        assert_eq!(parse_capacity("nonsense"), None);
    }

    #[test]
    fn time_left_from_charge_and_current() {
        assert_eq!(time_left_charge(3_467_000.0, 1_200_000.0), Some(10_401));
        assert_eq!(
            time_left(
                Status::Discharging,
                Some(3_467_000.0),
                Some(1_200_000.0),
                None
            ),
            Some(10_401)
        );
        assert_eq!(
            time_left(Status::Discharging, None, None, Some(500)),
            Some(500)
        );
    }

    #[test]
    fn time_left_from_energy_and_power() {
        assert_eq!(time_left_energy(60_000_000.0, 20_000_000.0), Some(10_800));
    }

    #[test]
    fn no_time_when_not_discharging() {
        assert_eq!(
            time_left(Status::Charging, Some(1.0), Some(1.0), None),
            None
        );
        assert_eq!(
            time_left(Status::NotCharging, Some(1.0), Some(1.0), Some(500)),
            None
        );
    }

    #[test]
    fn statuses_map_to_words() {
        assert_eq!(parse_status("Charging\n"), Status::Charging);
        assert_eq!(parse_status("Discharging"), Status::Discharging);
        assert_eq!(parse_status("Not charging"), Status::NotCharging);
        assert_eq!(parse_status("Full"), Status::Full);
        assert_eq!(parse_status("???"), Status::Unknown);
        assert_eq!(Status::NotCharging.word(), "not charging");
    }

    #[test]
    fn charge_and_voltage_make_energy_when_the_kernel_has_no_energy_file() {
        // 4.278 Ah × 16.46 V ≈ 70.4 Wh (this machine's BAT1).
        let mwh = charge_mwh(4_278_000.0, 16_460_000.0);
        assert!((mwh - 70_416.0).abs() < 1.0, "{mwh}");
    }

    #[test]
    fn this_machine_reports_its_battery_when_it_has_one() {
        // A desktop has none; when there is one, its charge is a percentage.
        if let Some(b) = read() {
            assert!((0.0..=100.0).contains(&b.capacity));
            if let Some(health) = b.health() {
                assert!((0.0..=1.0).contains(&health), "{health}");
            }
        }
    }
}
