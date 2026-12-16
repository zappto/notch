//! Fan speeds from hwmon: every `fan*_input`, with its `fan*_label` when the
//! driver provides one. Read-only; the curve lives with the hardware.

/// One fan, as hwmon names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fan {
    /// `cpu_fan`, `gpu_fan`, or whatever the driver wrote; empty when none.
    pub label: String,
    pub rpm: u32,
}

/// The line the page shows: the first two fans, short labels.
pub fn labels(fans: &[Fan]) -> String {
    match fans {
        [] => String::new(),
        [one] => format!("{} {} RPM", short_label(&one.label), one.rpm),
        [a, b, rest @ ..] => {
            let mut line = format!(
                "{} {} · {} {}",
                short_label(&a.label),
                a.rpm,
                short_label(&b.label),
                b.rpm
            );
            if !rest.is_empty() {
                line.push_str(&format!(" +{}", rest.len()));
            }
            line.push_str(" RPM");
            line
        }
    }
}

/// `cpu_fan`/`gpu_fan` as the page names them; anything else is "Fan", so
/// the row's label stays a `&'static str`.
pub fn short_label(label: &str) -> &'static str {
    match label {
        "cpu_fan" => "CPU",
        "gpu_fan" => "GPU",
        other if other.eq_ignore_ascii_case("cpu") => "CPU",
        other if other.eq_ignore_ascii_case("gpu") => "GPU",
        _ => "Fan",
    }
}

/// Every fan the kernel exposes, in hwmon order.
pub fn read() -> Vec<Fan> {
    let Ok(entries) = std::fs::read_dir("/sys/class/hwmon") else {
        return Vec::new();
    };
    let mut dirs: Vec<_> = entries.flatten().map(|entry| entry.path()).collect();
    dirs.sort();
    let mut out = Vec::new();
    for dir in dirs {
        let Ok(files) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut names: Vec<String> = files
            .flatten()
            .filter_map(|file| file.file_name().into_string().ok())
            .filter(|name| name.starts_with("fan") && name.ends_with("_input"))
            .collect();
        names.sort();
        for name in names {
            let Some(rpm) = std::fs::read_to_string(dir.join(&name))
                .ok()
                .and_then(|text| text.trim().parse::<u32>().ok())
            else {
                continue;
            };
            let label_file = name.replace("_input", "_label");
            let label = std::fs::read_to_string(dir.join(label_file))
                .map(|text| text.trim().to_string())
                .unwrap_or_default();
            out.push(Fan { label, rpm });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fan(label: &str, rpm: u32) -> Fan {
        Fan {
            label: label.into(),
            rpm,
        }
    }

    #[test]
    fn labels_the_first_two_fans() {
        let a = vec![fan("cpu_fan", 3400), fan("gpu_fan", 3400)];
        assert_eq!(labels(&a), "CPU 3400 · GPU 3400 RPM");
        assert_eq!(labels(&[]), "");
        assert_eq!(labels(&[fan("cpu_fan", 3300)]), "CPU 3300 RPM");
    }
}
