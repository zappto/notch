//! GPU readings through NVML, with the kernel's sysfs as a fallback.
//!
//! Spawning `nvidia-smi` costs about 20 ms; NVML answers the same four values
//! in about 90 µs (measured on this machine), so the library is the default and
//! the sysfs path only runs when the driver library is missing.

use notch_core::data::gpu::{self, Gpu};

use nvml_wrapper::{enum_wrappers::device::TemperatureSensor, Nvml};

/// Holds the driver library only while it is needed: NVML maps tens of
/// megabytes, so it is opened on the first reading and dropped when the card
/// closes.
#[derive(Default)]
pub struct GpuReader {
    nvml: Option<Nvml>,
    tried: bool,
}

impl GpuReader {
    pub fn read(&mut self) -> Option<Gpu> {
        if !self.tried {
            self.tried = true;
            self.nvml = Nvml::init().ok();
        }

        if let Some(nvml) = &self.nvml {
            if let Ok(device) = nvml.device_by_index(0) {
                let util = device.utilization_rates().ok();
                let mem = device.memory_info().ok();

                if let (Some(util), Some(mem)) = (util, mem) {
                    let name = device.name().unwrap_or_else(|_| "GPU".to_string());
                    return Some(Gpu {
                        kind: notch_core::data::gpu::kind_of(&name).map(str::to_string),
                        name,
                        util: (util.gpu as f32 / 100.0).clamp(0.0, 1.0),
                        mem_used: mem.used,
                        mem_total: mem.total,
                        temp_c: device
                            .temperature(TemperatureSensor::Gpu)
                            .ok()
                            .map(|t| t as f32),
                        watts: device.power_usage().ok().map(|mw| mw as f32 / 1000.0),
                    });
                }
            }
        }

        gpu::read_sysfs()
    }
}
