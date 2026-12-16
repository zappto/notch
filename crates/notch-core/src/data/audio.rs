//! The default audio sink's volume, without keeping state.
//!
//! PipeWire's WirePlumber and PulseAudio both expose it through tools the
//! desktop already has: `wpctl` (WirePlumber) and `pactl` (libpulse). This
//! module only parses their answers; the event watcher lives in the app's
//! `services::volume`.

/// The sink's level and mute, as last read.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Volume {
    /// Whether a sink answered at all.
    pub known: bool,
    /// 0..=1 (Sink volume can exceed 1; the bar just clamps what it draws).
    pub level: f32,
    pub muted: bool,
}

/// `wpctl get-volume @DEFAULT_AUDIO_SINK@`:
/// `Volume: 0.31` or `Volume: 0.31 [MUTED]`.
pub fn parse_wpctl(text: &str) -> Option<Volume> {
    let line = text.lines().next()?;
    let rest = line.strip_prefix("Volume:")?;
    let level: f32 = rest.split_whitespace().next()?.parse().ok()?;
    (level.is_finite()).then_some(Volume {
        known: true,
        level: level.max(0.0),
        muted: text.contains("[MUTED]"),
    })
}

/// `pactl get-sink-volume` + `pactl get-sink-mute`:
/// `Volume: front-left: 20316 /  31% / -30.00 dB, ...` and `Mute: no`.
pub fn parse_pactl(volume: &str, mute: &str) -> Option<Volume> {
    let line = volume.lines().next()?;
    let rest = line.strip_prefix("Volume:")?;
    let first = rest.split(',').next()?;
    // `front-left: 20316 /  31% / -30.00 dB`: the percentage is the honest
    // number (the raw value depends on the sink's volume steps).
    let percent = first.split('/').nth(1)?.trim();
    let level: f32 = percent.trim_end_matches('%').trim().parse().ok()?;
    (level.is_finite()).then_some(Volume {
        known: true,
        level: (level / 100.0).clamp(0.0, 4.0),
        muted: mute.trim().eq_ignore_ascii_case("Mute: yes"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wpctl_reads_the_level_and_the_mute() {
        assert_eq!(
            parse_wpctl("Volume: 0.31\n"),
            Some(Volume {
                known: true,
                level: 0.31,
                muted: false
            })
        );
        assert_eq!(
            parse_wpctl("Volume: 1.00 [MUTED]\n").map(|v| (v.level, v.muted)),
            Some((1.0, true))
        );
        assert_eq!(parse_wpctl("no sink"), None);
    }

    #[test]
    fn pactl_reads_the_percentage_and_the_mute() {
        assert_eq!(
            parse_pactl(
                "Volume: front-left: 20316 /  31% / -30.00 dB,   front-right: 20316 /  31% / -30.00 dB\n",
                "Mute: no\n"
            )
            .map(|v| (v.level, v.muted)),
            Some((0.31, false))
        );
        assert_eq!(
            parse_pactl(
                "Volume: front-left: 65536 / 100% / 0.00 dB\n",
                "Mute: yes\n"
            )
            .map(|v| (v.level, v.muted)),
            Some((1.0, true))
        );
        assert_eq!(
            parse_pactl("Volume: mono: 0 / 0%\n", "Mute: no").map(|v| v.level),
            Some(0.0)
        );
        assert_eq!(parse_pactl("", ""), None);
    }
}
