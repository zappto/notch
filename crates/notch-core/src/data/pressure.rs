//! Linux PSI (pressure stall information): how much time tasks spent waiting
//! because a resource was short, not how busy it was.
//!
//! `/proc/pressure/memory` carries two lines: `some` (at least one task was
//! stalled) and `full` (all tasks were). The `avg10` figures are percentages
//! of wall time, which is what the page's gauge shows.

/// Pressure over the last ten seconds, as fractions of wall time.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pressure {
    /// At least one task was stalled.
    pub some10: f32,
    /// Every task was stalled.
    pub full10: f32,
}

/// The `some` and `full` lines' `avg10`, as 0..1. `None` when the kernel has
/// no PSI (built without it) or the text is not what `/proc/pressure` writes.
pub fn parse(text: &str) -> Option<Pressure> {
    let mut some10 = None;
    let mut full10 = None;
    for line in text.lines() {
        let (half, rest) = line.split_once(' ')?;
        let avg = rest
            .split_whitespace()
            .find_map(|field| field.strip_prefix("avg10="))
            .and_then(|v| v.parse::<f32>().ok())?;
        let fraction = (avg / 100.0).clamp(0.0, 1.0);
        match half {
            "some" => some10 = Some(fraction),
            "full" => full10 = Some(fraction),
            _ => {}
        }
    }
    Some(Pressure {
        some10: some10?,
        full10: full10?,
    })
}

/// This machine's memory pressure, read once; `None` when the file or the
/// `some`/`full` lines are missing.
pub fn read() -> Option<Pressure> {
    parse(&std::fs::read_to_string("/proc/pressure/memory").ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_some_and_full_in_percent() {
        let text = "some avg10=1.50 avg60=0.00 avg300=0.00 total=1\n\
                    full avg10=0.25 avg60=0.00 avg300=0.00 total=0\n";
        let p = parse(text).unwrap();
        assert!((p.some10 - 0.015).abs() < 1e-6);
        assert!((p.full10 - 0.0025).abs() < 1e-6);
    }

    #[test]
    fn missing_or_garbage_is_none() {
        assert!(parse("").is_none());
        assert!(parse("some total=1").is_none());
        assert!(parse("full avg10=x").is_none());
    }
}
