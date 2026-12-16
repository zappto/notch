//! The damped spring, the only animation primitive.
//!
//! A spring keeps its momentum when the target changes mid-flight, which is
//! what makes the island feel alive instead of tweened. Integration is
//! semi-implicit Euler with fixed sub-steps, so a long frame (a hitch, a
//! resume from sleep) can never blow it up.
//!
//! The tunings are not here: they belong to the island (see
//! `notch_ui::island::motion`). This module only guarantees that a given
//! (stiffness, damping) pair behaves like a mass-1 spring.

/// Longest frame the integrator will accept, in seconds. Anything longer is
/// treated as this much time: a stall should not teleport the animation.
const MAX_DT: f32 = 0.1;

/// Fixed integration sub-step. At 240 Hz the stiffest spring here (1200) is
/// still far from its stability limit.
const SUBSTEP: f32 = 1.0 / 240.0;

/// Damping coefficient that gives the requested damping ratio for `stiffness`
/// on a mass-1 spring: `ζ = 1` is critical (no overshoot), `ζ < 1` overshoots.
pub fn damping_for(zeta: f32, stiffness: f32) -> f32 {
    2.0 * zeta * stiffness.sqrt()
}

/// A one-dimensional spring.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    value: f32,
    velocity: f32,
    target: f32,
    stiffness: f32,
    damping: f32,
}

impl Spring {
    /// A spring resting at `value`.
    pub const fn new(value: f32, stiffness: f32, damping: f32) -> Self {
        Self {
            value,
            velocity: 0.0,
            target: value,
            stiffness,
            damping,
        }
    }

    pub const fn value(&self) -> f32 {
        self.value
    }

    pub const fn velocity(&self) -> f32 {
        self.velocity
    }

    pub const fn target(&self) -> f32 {
        self.target
    }

    /// Aim at a new value, keeping whatever momentum it has.
    pub fn set_target(&mut self, target: f32) {
        self.target = target;
    }

    /// Change stiffness/damping mid-flight, keeping value and velocity.
    pub fn retune(&mut self, stiffness: f32, damping: f32) {
        self.stiffness = stiffness;
        self.damping = damping;
    }

    /// Jump to `value` with no motion.
    pub fn snap(&mut self, value: f32) {
        self.value = value;
        self.target = value;
        self.velocity = 0.0;
    }

    /// Advance by `dt` seconds. A settled spring is pinned to its target, so
    /// it neither drifts nor asks for another frame.
    pub fn step(&mut self, dt: f32) {
        self.step_eps(dt, 0.05);
    }

    pub fn step_eps(&mut self, dt: f32, eps: f32) {
        if self.is_settled_eps(eps) {
            self.pin();
            return;
        }

        let mut remaining = dt.clamp(0.0, MAX_DT);
        while remaining > 0.0 {
            let h = remaining.min(SUBSTEP);
            let force = -self.stiffness * (self.value - self.target) - self.damping * self.velocity;
            self.velocity += force * h;
            self.value += self.velocity * h;
            remaining -= h;
        }

        if self.is_settled_eps(eps) {
            self.pin();
        }
    }

    pub fn land(&mut self, floor: f32) {
        if self.value < floor {
            self.value = floor;
            self.velocity = 0.0;
        }
    }

    /// Close enough (0.05 units) and nearly still: the default for sizes.
    pub fn is_settled(&self) -> bool {
        self.is_settled_eps(0.05)
    }

    /// The same test with an explicit tolerance, for springs that live in
    /// 0..1 (opacity, progress) where 0.05 is far too coarse.
    pub fn is_settled_eps(&self, eps: f32) -> bool {
        (self.value - self.target).abs() < eps && self.velocity.abs() < eps * 4.0
    }

    fn pin(&mut self) {
        self.value = self.target;
        self.velocity = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Classic grow-width tuning (`island.rs:20`).
    const GROW_W: (f32, f32) = (420.0, 30.0);

    #[test]
    fn damping_for_reproduces_the_reference_ratios() {
        // Every pair listed in `island.rs:20-24`, checked against its ζ.
        let z = |k: f32, c: f32| c / (2.0 * k.sqrt());
        assert!((z(420.0, 30.0) - 0.73).abs() < 0.01);
        assert!((z(300.0, 26.0) - 0.75).abs() < 0.01);
        assert!((z(330.0, 33.0) - 0.91).abs() < 0.01);
        assert!((z(420.0, 38.0) - 0.93).abs() < 0.01);
        assert!((z(420.0, 41.0) - 1.00).abs() < 0.01);

        // `pill/motion.rs:20-40`, the floating theme.
        assert!((z(500.0, 32.5) - 0.73).abs() < 0.01);
        assert!((z(250.0, 23.0) - 0.73).abs() < 0.01);
        assert!((z(400.0, 36.0) - 0.90).abs() < 0.01);
        assert!((z(560.0, 43.0) - 0.91).abs() < 0.01);
        assert!((z(1200.0, 69.3) - 1.00).abs() < 0.01);
        assert!((z(150.0, 24.5) - 1.00).abs() < 0.01);
        assert!((z(300.0, 34.6) - 1.00).abs() < 0.01);

        // And that the inverse round-trips for each of them.
        for (k, c) in [
            (420.0f32, 30.0f32),
            (300.0, 26.0),
            (330.0, 33.0),
            (420.0, 38.0),
            (420.0, 41.0),
            (500.0, 32.5),
            (250.0, 23.0),
            (400.0, 36.0),
            (560.0, 43.0),
            (1200.0, 69.3),
            (150.0, 24.5),
            (300.0, 34.6),
        ] {
            let zeta = c / (2.0 * k.sqrt());
            assert!((damping_for(zeta, k) - c).abs() < 0.05, "k={k} c={c}");
        }
    }

    #[test]
    fn grow_width_settles_like_the_reference() {
        let mut s = Spring::new(120.0, GROW_W.0, GROW_W.1);
        s.set_target(720.0);

        let mut t = 0.0;
        while !s.is_settled() && t < 3.0 {
            s.step(1.0 / 60.0);
            t += 1.0 / 60.0;
        }

        assert!(s.is_settled(), "did not settle within 3 s");
        assert_eq!(s.value(), 720.0);
        assert_eq!(s.velocity(), 0.0);
        assert!(t < 1.2, "too slow: {t} s");
    }

    #[test]
    fn under_damped_springs_overshoot_a_little() {
        let mut s = Spring::new(0.0, GROW_W.0, GROW_W.1);
        s.set_target(100.0);
        let mut peak: f32 = 0.0;
        for _ in 0..180 {
            s.step(1.0 / 60.0);
            peak = peak.max(s.value());
        }
        assert!(peak > 100.0, "expected an overshoot, peak {peak}");
        assert!(peak < 115.0, "overshoot too large: {peak}");
    }

    #[test]
    fn critical_damping_never_overshoots() {
        let k = 420.0;
        let mut s = Spring::new(0.0, k, damping_for(1.0, k));
        s.set_target(1.0);
        for _ in 0..240 {
            s.step(1.0 / 60.0);
            assert!(s.value() <= 1.0 + 1e-3, "overshot to {}", s.value());
        }
    }

    #[test]
    fn a_long_frame_is_clamped_and_stays_finite() {
        let mut s = Spring::new(0.0, GROW_W.0, GROW_W.1);
        s.set_target(50.0);
        s.step(30.0);
        assert!(s.value().is_finite() && s.value().abs() < 1000.0);
    }

    #[test]
    fn zero_and_negative_dt_do_nothing() {
        let mut s = Spring::new(10.0, GROW_W.0, GROW_W.1);
        s.set_target(20.0);
        s.step(0.0);
        s.step(-1.0);
        assert_eq!(s.value(), 10.0);
        assert_eq!(s.velocity(), 0.0);
    }

    #[test]
    fn a_settled_spring_is_pinned_and_does_not_drift() {
        let mut s = Spring::new(10.0, GROW_W.0, GROW_W.1);
        s.step(1.0 / 60.0);
        assert_eq!(s.value(), 10.0);
        assert_eq!(s.velocity(), 0.0);
    }

    #[test]
    fn momentum_survives_a_target_change_mid_flight() {
        let mut s = Spring::new(0.0, GROW_W.0, GROW_W.1);
        s.set_target(100.0);
        for _ in 0..6 {
            s.step(1.0 / 60.0);
        }
        let moving = s.velocity();
        assert!(moving > 0.0);
        s.set_target(0.0);
        assert_eq!(s.velocity(), moving, "set_target must keep momentum");
    }

    #[test]
    fn an_opacity_spring_uses_its_own_tolerance() {
        let mut s = Spring::new(0.0, 700.0, 52.9);
        s.set_target(1.0);
        for _ in 0..120 {
            s.step(1.0 / 60.0);
        }
        assert!(!s.is_settled_eps(1e-3) || s.value() > 0.999);
        assert!(s.is_settled_eps(0.05));
    }
}
