//! The Focus page's Pomodoro timer: a state machine driven by a monotonic
//! clock in seconds supplied by the caller (`poni-core/pomodoro.rs`).
//!
//! Focus runs, then a short break; after every `long_every` completed focus
//! sessions a long break replaces the short one, and the cycle starts over.
//! A skipped phase never counts as a completed session.

/// The three phases, in the order a day runs them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Focus,
    ShortBreak,
    LongBreak,
}

impl Phase {
    pub fn label(self) -> &'static str {
        match self {
            Phase::Focus => "Focus",
            Phase::ShortBreak => "Short break",
            Phase::LongBreak => "Long break",
        }
    }

    pub fn is_break(self) -> bool {
        self != Phase::Focus
    }
}

/// The chosen lengths and the two auto-start switches.
#[derive(Clone, Debug, PartialEq)]
pub struct PomodoroConfig {
    pub focus_min: u32,
    pub short_break_min: u32,
    pub long_break_min: u32,
    /// A long break after this many focus sessions (0: never).
    pub long_every: u32,
    pub auto_start_breaks: bool,
    pub auto_start_focus: bool,
}

impl Default for PomodoroConfig {
    fn default() -> Self {
        Self {
            focus_min: 25,
            short_break_min: 5,
            long_break_min: 15,
            long_every: 4,
            auto_start_breaks: true,
            auto_start_focus: false,
        }
    }
}

impl PomodoroConfig {
    /// Keep every length inside what the page can draw and a day can hold.
    pub fn sanitized(mut self) -> PomodoroConfig {
        self.focus_min = self.focus_min.clamp(1, 180);
        self.short_break_min = self.short_break_min.clamp(1, 60);
        self.long_break_min = self.long_break_min.clamp(1, 120);
        self.long_every = self.long_every.min(12);
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RunState {
    Idle,
    Running { ends_at: f64 },
    Paused { remaining: f64 },
}

/// What a finished phase changed into.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PhaseEnded {
    pub ended: Phase,
    pub next: Phase,
    /// Whether the next phase started by itself.
    pub auto_started: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SavedRun {
    Idle,
    Running { remaining: f64 },
    Paused { remaining: f64 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PomodoroSnapshot {
    pub phase: Phase,
    pub run: SavedRun,
    pub cycle_done: u32,
}

#[derive(Clone, Debug)]
pub struct Pomodoro {
    pub cfg: PomodoroConfig,
    pub phase: Phase,
    pub run: RunState,
    /// Focus sessions completed in the current long-break cycle.
    pub cycle_done: u32,
}

impl Pomodoro {
    pub fn new(cfg: PomodoroConfig) -> Self {
        Self {
            cfg: cfg.sanitized(),
            phase: Phase::Focus,
            run: RunState::Idle,
            cycle_done: 0,
        }
    }

    /// The state to keep across a restart: the phase, how far the current
    /// run has left, and the long-break cycle count.
    pub fn snapshot(&self, now: f64) -> PomodoroSnapshot {
        let run = match self.run {
            RunState::Idle => SavedRun::Idle,
            RunState::Running { ends_at } => SavedRun::Running {
                remaining: (ends_at - now).max(0.0),
            },
            RunState::Paused { remaining } => SavedRun::Paused {
                remaining: remaining.max(0.0),
            },
        };
        PomodoroSnapshot {
            phase: self.phase,
            run,
            cycle_done: self.cycle_done,
        }
    }

    /// Restore a saved snapshot. `elapsed` is the wall time spent with the
    /// process down: a running phase keeps counting through it, and reaches
    /// zero if it would have finished; a paused phase stays paused.
    pub fn restore(cfg: PomodoroConfig, saved: PomodoroSnapshot, elapsed: f64, now: f64) -> Self {
        let mut p = Self::new(cfg);
        p.phase = saved.phase;
        p.cycle_done = saved.cycle_done;
        p.run = match saved.run {
            SavedRun::Idle => RunState::Idle,
            SavedRun::Running { remaining } => RunState::Running {
                ends_at: now + (remaining.max(0.0) - elapsed.max(0.0)).max(0.0),
            },
            SavedRun::Paused { remaining } => RunState::Paused {
                remaining: remaining.max(0.0),
            },
        };
        p
    }

    pub fn phase_duration(&self, phase: Phase) -> f64 {
        let min = match phase {
            Phase::Focus => self.cfg.focus_min,
            Phase::ShortBreak => self.cfg.short_break_min,
            Phase::LongBreak => self.cfg.long_break_min,
        };
        (min.max(1) as f64) * 60.0
    }

    pub fn remaining(&self, now: f64) -> f64 {
        match self.run {
            RunState::Idle => self.phase_duration(self.phase),
            RunState::Running { ends_at } => (ends_at - now).max(0.0),
            RunState::Paused { remaining } => remaining,
        }
    }

    /// Elapsed fraction 0..=1 of the current phase.
    pub fn progress(&self, now: f64) -> f32 {
        let total = self.phase_duration(self.phase);
        (1.0 - self.remaining(now) / total).clamp(0.0, 1.0) as f32
    }

    pub fn is_running(&self) -> bool {
        matches!(self.run, RunState::Running { .. })
    }

    pub fn is_active(&self) -> bool {
        !matches!(self.run, RunState::Idle)
    }

    pub fn start(&mut self, now: f64) {
        self.run = match self.run {
            RunState::Idle => RunState::Running {
                ends_at: now + self.phase_duration(self.phase),
            },
            RunState::Paused { remaining } => RunState::Running {
                ends_at: now + remaining,
            },
            r @ RunState::Running { .. } => r,
        };
    }

    pub fn pause(&mut self, now: f64) {
        if let RunState::Running { ends_at } = self.run {
            self.run = RunState::Paused {
                remaining: (ends_at - now).max(0.0),
            };
        }
    }

    pub fn toggle(&mut self, now: f64) {
        if self.is_running() {
            self.pause(now);
        } else {
            self.start(now);
        }
    }

    /// Stop and return to the start of the current phase.
    pub fn reset(&mut self) {
        self.run = RunState::Idle;
    }

    /// Reset everything back to a fresh focus session.
    pub fn reset_all(&mut self) {
        self.run = RunState::Idle;
        self.phase = Phase::Focus;
        self.cycle_done = 0;
    }

    /// Switch to `phase` (picked by the person), stopped at its start. Picking
    /// anything but a long break while one is due counts as skipping it, so
    /// the cycle restarts, as it does when a long break finishes.
    pub fn set_phase(&mut self, phase: Phase) {
        self.phase = phase;
        self.run = RunState::Idle;
        if phase != Phase::LongBreak
            && self.cfg.long_every > 0
            && self.cycle_done >= self.cfg.long_every
        {
            self.cycle_done = 0;
        }
    }

    fn next_phase(&self, ended: Phase, cycle_done_after: u32) -> Phase {
        match ended {
            Phase::Focus => {
                if self.cfg.long_every > 0 && cycle_done_after >= self.cfg.long_every {
                    Phase::LongBreak
                } else {
                    Phase::ShortBreak
                }
            }
            Phase::ShortBreak | Phase::LongBreak => Phase::Focus,
        }
    }

    fn advance(&mut self, now: f64, completed: bool) -> PhaseEnded {
        let ended = self.phase;
        if ended == Phase::Focus && completed {
            self.cycle_done += 1;
        }
        let next = self.next_phase(ended, self.cycle_done);
        if ended == Phase::LongBreak {
            self.cycle_done = 0;
        }
        self.phase = next;
        let auto = if next.is_break() {
            self.cfg.auto_start_breaks
        } else {
            self.cfg.auto_start_focus
        };
        self.run = if auto {
            RunState::Running {
                ends_at: now + self.phase_duration(next),
            }
        } else {
            RunState::Idle
        };
        PhaseEnded {
            ended,
            next,
            auto_started: auto,
        }
    }

    /// Jump to the next phase. Skipping a focus phase does not count as a
    /// completed session.
    pub fn skip(&mut self, now: f64) -> PhaseEnded {
        self.advance(now, false)
    }

    /// Call periodically; `Some` when a phase finished.
    pub fn tick(&mut self, now: f64) -> Option<PhaseEnded> {
        if let RunState::Running { ends_at } = self.run {
            if now >= ends_at {
                return Some(self.advance(ends_at, true));
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pomo() -> Pomodoro {
        Pomodoro::new(PomodoroConfig {
            focus_min: 25,
            short_break_min: 5,
            long_break_min: 15,
            long_every: 2,
            auto_start_breaks: true,
            auto_start_focus: false,
        })
    }

    #[test]
    fn start_pause_resume() {
        let mut p = pomo();
        assert_eq!(p.remaining(0.0), 1500.0);
        p.start(0.0);
        assert_eq!(p.remaining(100.0), 1400.0);
        p.pause(100.0);
        assert_eq!(p.remaining(500.0), 1400.0);
        p.start(500.0);
        assert_eq!(p.remaining(600.0), 1300.0);
        assert!((p.progress(600.0) - (200.0 / 1500.0) as f32).abs() < 1e-6);
    }

    #[test]
    fn cycle_to_long_break_and_back() {
        let mut p = pomo();
        p.start(0.0);
        let e = p.tick(1500.0).unwrap();
        assert_eq!(
            (e.ended, e.next, e.auto_started),
            (Phase::Focus, Phase::ShortBreak, true)
        );
        let e = p.tick(1800.0).unwrap();
        assert_eq!(e.next, Phase::Focus);
        assert!(!e.auto_started);
        assert_eq!(p.run, RunState::Idle);
        p.start(2000.0);
        let e = p.tick(3500.0).unwrap();
        assert_eq!(e.next, Phase::LongBreak);
        let e = p.tick(4400.0).unwrap();
        assert_eq!(e.ended, Phase::LongBreak);
        assert_eq!(p.cycle_done, 0);
    }

    #[test]
    fn skip_does_not_count_a_session() {
        let mut p = pomo();
        p.start(0.0);
        p.skip(10.0);
        assert_eq!(p.cycle_done, 0);
        assert_eq!(p.phase, Phase::ShortBreak);
    }

    #[test]
    fn picking_a_phase_stops_at_its_start_and_can_skip_a_due_long_break() {
        let mut p = pomo();
        p.cycle_done = 2;
        p.set_phase(Phase::Focus);
        assert_eq!(p.cycle_done, 0);
        assert_eq!(p.run, RunState::Idle);
        assert_eq!(p.remaining(0.0), 1500.0);
    }

    #[test]
    fn a_zero_long_every_never_takes_a_long_break() {
        let mut p = Pomodoro::new(PomodoroConfig {
            long_every: 0,
            ..PomodoroConfig::default()
        });
        for _ in 0..3 {
            p.start(0.0);
            let e = p.tick(1500.0).unwrap();
            assert_eq!(e.next, Phase::ShortBreak);
            p.tick(1800.0);
        }
        assert_eq!(p.cycle_done, 3);
    }

    #[test]
    fn lengths_are_clamped() {
        let cfg = PomodoroConfig {
            focus_min: 0,
            short_break_min: 0,
            long_break_min: 999,
            long_every: 99,
            ..PomodoroConfig::default()
        }
        .sanitized();
        assert_eq!(
            (
                cfg.focus_min,
                cfg.short_break_min,
                cfg.long_break_min,
                cfg.long_every
            ),
            (1, 1, 120, 12)
        );
    }

    #[test]
    fn a_snapshot_restores_running_paused_and_idle_time() {
        let mut p = pomo();
        p.start(0.0);
        p.pause(100.0);
        let paused = p.snapshot(100.0);
        let back = Pomodoro::restore(p.cfg.clone(), paused, 50.0, 0.0);
        assert_eq!(back.remaining(0.0), 1400.0);
        assert!(matches!(back.run, RunState::Paused { .. }));

        let mut p = pomo();
        p.start(0.0);
        let running = p.snapshot(100.0);
        let back = Pomodoro::restore(p.cfg.clone(), running, 400.0, 0.0);
        assert_eq!(back.remaining(0.0), 1000.0);
        assert!(back.is_running());

        let expired = Pomodoro::restore(p.cfg.clone(), running, 5000.0, 0.0);
        assert_eq!(expired.remaining(0.0), 0.0);

        let idle_p = pomo();
        let idle = Pomodoro::restore(idle_p.cfg.clone(), idle_p.snapshot(0.0), 0.0, 0.0);
        assert_eq!(idle.phase, Phase::Focus);
        assert!(!idle.is_active());
    }
}
