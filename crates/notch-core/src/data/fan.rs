//! The machine's fan presets and which one the firmware is running.
//!
//! On this class of laptop the curves live in an `asus_custom_fan_curve`
//! hwmon: `pwm1_enable` is 1 for a curve someone wrote and 2 for the
//! firmware's own automatic one. The preset itself is kept by the local
//! helper in `/etc/tuf-power.conf`; a curve switched back to automatic makes
//! the stored name stale, so the effective state is `auto`.

/// The local helper the machine installs; its `sudo -n` rule is part of the
/// setup.
pub const HELPER: &str = "/usr/local/bin/tuf-power";

/// The helper's presets, in its own order.
pub const PRESETS: [&str; 5] = ["auto", "silent", "balanced", "cool", "max"];

/// What the window shows and what a click may set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FanState {
    /// The local helper was found; without it the picker is not drawn.
    pub available: bool,
    /// The effective preset: `auto` while the firmware runs its own curve.
    pub preset: String,
    /// `pwm1_enable == 2`: the curve is the firmware's, not the helper's.
    pub auto: bool,
    /// The last apply did not finish cleanly (spawn, exit code or timeout).
    pub error: bool,
}

/// The helper is installed and runnable; without it there is no picker.
pub fn helper_available() -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(HELPER)
        .map(|meta| meta.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

/// The picker's capitalised name for a preset.
pub fn preset_title(preset: &str) -> &'static str {
    match preset {
        "auto" => "Auto",
        "silent" => "Silent",
        "balanced" => "Balanced",
        "cool" => "Cool",
        "max" => "Max",
        _ => "Auto",
    }
}

/// The preset the helper last stored, from its `key=value` file.
pub fn conf_preset(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let value = line.trim().strip_prefix("fan=")?;
        let value = value.trim();
        (!value.is_empty()).then(|| value.to_string())
    })
}

pub fn valid(preset: &str) -> bool {
    PRESETS.contains(&preset)
}

/// The effective state. `pwm1_enable == 2` means the firmware curve is on,
/// so the stored name is not what runs.
pub fn state_of(pwm1_enable: Option<u32>, conf: Option<&str>, available: bool) -> FanState {
    if pwm1_enable == Some(2) {
        return FanState {
            available,
            preset: "auto".into(),
            auto: true,
            error: false,
        };
    }
    let preset = conf
        .filter(|preset| valid(preset))
        .unwrap_or("auto")
        .to_string();
    FanState {
        available,
        auto: false,
        preset,
        error: false,
    }
}

/// `pwm1_enable` of the custom-curve hwmon, when the driver exposes it.
pub fn curve_pwm1_enable() -> Option<u32> {
    let entries = std::fs::read_dir("/sys/class/hwmon").ok()?;
    for entry in entries.flatten() {
        let dir = entry.path();
        let Ok(name) = std::fs::read_to_string(dir.join("name")) else {
            continue;
        };
        if name.trim() != "asus_custom_fan_curve" {
            continue;
        }
        return std::fs::read_to_string(dir.join("pwm1_enable"))
            .ok()
            .and_then(|text| text.trim().parse().ok());
    }
    None
}

/// The helper's stored settings file (world-readable).
pub fn conf_text() -> Option<String> {
    std::fs::read_to_string("/etc/tuf-power.conf").ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conf_preset_is_read() {
        assert_eq!(conf_preset("battery=80\nfan=max\n"), Some("max".into()));
        assert_eq!(conf_preset("battery=80\n"), None);
    }

    #[test]
    fn only_known_presets_apply() {
        assert!(!valid("turbo"));
        assert!(valid("balanced"));
    }

    #[test]
    fn a_switched_curve_reads_auto() {
        let s = state_of(Some(2), Some("max"), true);
        assert!(s.auto && s.preset == "auto");
        let s = state_of(Some(1), Some("cool"), true);
        assert!(!s.auto && s.preset == "cool");
        let s = state_of(None, None, false);
        assert!(!s.auto && s.preset == "auto" && !s.available);
    }
}
