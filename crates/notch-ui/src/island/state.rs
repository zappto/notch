//! What the island is showing, and the timers that decide when it changes.
//!
//! Time is a parameter everywhere: the caller passes monotonic seconds, so the
//! whole hover policy is testable without a timer, a compositor, or a sleep.
//!
//! The delays and their defaults come from the reference (`settings.rs:272-273`:
//! dwell 220 ms, collapse immediate unless the person changes it) and the hold
//! grace from `app.rs:603`.

/// A live activity the closed island can show (`activities.rs:25-40`).
///
/// Only the ones this build has data for: a media session (`services::media`
/// later) and a downloader (`app_downloads.rs`). The reference's timer,
/// prayer, game, recording and notes are not part of this build yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activity {
    /// A player's track, in the closed pill.
    Media,
    /// The Downloader add-on's progress.
    Download,
    /// The Pomodoro timer's phase and remaining time.
    Focus,
    /// The minutes before the next prayer.
    Prayer,
}

/// What a pop-up shows (`state.rs:120-125`).
#[derive(Clone, Debug, PartialEq)]
pub enum HudKind {
    Volume {
        level: f32,
        muted: bool,
    },
    Charging {
        percent: u8,
        plugged: bool,
    },
    LowBattery {
        percent: u8,
    },
    Bluetooth {
        name: String,
        connected: bool,
        battery: Option<u8>,
        audio: bool,
    },
}

impl HudKind {
    pub fn tag(&self) -> HudTag {
        match self {
            HudKind::Volume { .. } => HudTag::Volume,
            HudKind::Charging { .. } => HudTag::Charging,
            HudKind::LowBattery { .. } => HudTag::LowBattery,
            HudKind::Bluetooth { .. } => HudTag::Bluetooth,
        }
    }
}

/// Which pop-up the island is showing (`activities.rs:43-48`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HudTag {
    Volume,
    Charging,
    Bluetooth,
    LowBattery,
}

/// What the island shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// Resting at the top edge.
    #[default]
    Idle,
    /// A live activity over the resting island.
    Activity(Activity),
    /// A pop-up (volume, charging, Bluetooth, low battery).
    Hud(HudTag),
    /// A notice alone in the island (no song to keep on top).
    Notice,
    /// Open, with a page.
    Expanded,
}

impl Mode {
    /// Whether the island is open (and so takes a collapse decision).
    pub fn is_open(self) -> bool {
        matches!(self, Mode::Expanded)
    }

    /// Whether this is one of the closed states (everything but `Expanded`).
    pub fn is_collapsed(self) -> bool {
        !self.is_open()
    }
}

/// Dwell under the pointer before opening, in seconds.
pub const DEFAULT_DWELL: f64 = 0.220;

/// Delay after the pointer leaves before closing; `0` closes on the next frame.
pub const DEFAULT_COLLAPSE_DELAY: f64 = 0.1;

/// After a press-and-hold ends, the island waits this long before closing, so
/// a click does not snap it shut under the finger.
pub const HOLD_GRACE: f64 = 0.380;

/// The hover dwell and the collapse delay, as deadlines.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HoverState {
    dwell: f64,
    collapse_delay: f64,
    entered_at: Option<f64>,
    left_at: Option<f64>,
}

impl Default for HoverState {
    fn default() -> Self {
        Self::new(DEFAULT_DWELL, DEFAULT_COLLAPSE_DELAY)
    }
}

impl HoverState {
    pub fn new(dwell: f64, collapse_delay: f64) -> Self {
        Self {
            dwell: dwell.max(0.0),
            collapse_delay: collapse_delay.max(0.0),
            entered_at: None,
            left_at: None,
        }
    }

    /// The pointer arrived over the island.
    pub fn enter(&mut self, now: f64) {
        if self.entered_at.is_none() {
            self.entered_at = Some(now);
        }
        self.left_at = None;
    }

    /// The pointer left the island.
    pub fn leave(&mut self, now: f64) {
        self.entered_at = None;
        self.left_at = Some(now);
    }

    /// The pointer is not over the island and no close is pending either
    /// (a click that never became a hover, a mode change).
    pub fn cancel(&mut self) {
        self.entered_at = None;
        self.left_at = None;
    }

    /// When the island should open, if a dwell is running.
    pub fn expand_at(&self) -> Option<f64> {
        self.entered_at.map(|t| t + self.dwell)
    }

    /// When the island should close, if a leave is pending.
    pub fn collapse_at(&self) -> Option<f64> {
        self.left_at.map(|t| t + self.collapse_delay)
    }

    pub fn dwell_due(&self, now: f64) -> bool {
        self.expand_at().is_some_and(|at| now >= at)
    }

    pub fn collapse_due(&self, now: f64) -> bool {
        self.collapse_at().is_some_and(|at| now >= at)
    }

    /// Set how long the island keeps the pointer over it before closing.
    pub fn set_collapse_delay(&mut self, seconds: f64) {
        self.collapse_delay = seconds.max(0.0);
    }

    /// Set the dwell, e.g. from settings.
    pub fn set_dwell(&mut self, seconds: f64) {
        self.dwell = seconds.max(0.0);
    }

    pub fn is_hovering(&self) -> bool {
        self.entered_at.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dwell_is_220_ms_from_the_reference() {
        let mut h = HoverState::default();
        h.enter(10.0);
        assert_eq!(h.expand_at(), Some(10.220));
        assert!(!h.dwell_due(10.219));
        assert!(h.dwell_due(10.220));
    }

    #[test]
    fn leaving_before_the_dwell_cancels_it() {
        let mut h = HoverState::default();
        h.enter(10.0);
        h.leave(10.1);
        assert_eq!(h.expand_at(), None);
        assert!(!h.dwell_due(11.0));
    }

    #[test]
    fn collapse_waits_a_short_grace_by_default() {
        let mut h = HoverState::default();
        h.enter(10.0);
        h.leave(12.0);
        assert!(!h.collapse_due(12.0));
        assert!(h.collapse_due(12.1));
        assert_eq!(h.collapse_at(), Some(12.1));
    }

    #[test]
    fn a_configured_delay_waits() {
        let mut h = HoverState::new(DEFAULT_DWELL, 0.4);
        h.leave(5.0);
        assert!(!h.collapse_due(5.39));
        assert!(h.collapse_due(5.4));
    }

    #[test]
    fn coming_back_cancels_the_pending_close() {
        let mut h = HoverState::new(DEFAULT_DWELL, 0.4);
        h.leave(5.0);
        h.enter(5.1);
        assert_eq!(h.collapse_at(), None);
        let at = h.expand_at().unwrap();
        assert!((at - 5.320).abs() < 1e-9, "expand_at {at}");
        assert!(h.is_hovering());
    }

    #[test]
    fn a_second_enter_does_not_restart_the_dwell() {
        let mut h = HoverState::default();
        h.enter(1.0);
        h.enter(1.1);
        assert_eq!(h.expand_at(), Some(1.220));
    }

    #[test]
    fn cancel_clears_both_deadlines() {
        let mut h = HoverState::default();
        h.enter(1.0);
        h.leave(2.0);
        h.cancel();
        assert!(!h.dwell_due(9.0) && !h.collapse_due(9.0) && !h.is_hovering());
    }

    #[test]
    fn only_the_open_mode_takes_a_close_decision() {
        assert!(Mode::Expanded.is_open());
        assert!(!Mode::Idle.is_open());
        assert!(!Mode::Hud(HudTag::Volume).is_open());
        assert!(Mode::Activity(Activity::Media).is_collapsed());
        assert!(Mode::Hud(HudTag::Volume).is_collapsed());
        assert!(!Mode::Expanded.is_collapsed());
    }
}
