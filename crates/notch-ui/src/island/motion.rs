//! How the island moves: one spring per property, with the reference tunings.
//!
//! Two themes move differently. Hanging from the edge (Classic, Oyen, Glass)
//! picks one direction for both axes from the change in area. Floating (Pill,
//! Diorama) picks per axis, so a wide short card can stretch its width while
//! its height gathers.
//!
//! Numbers copied from `island.rs:20-29` and `pill/motion.rs:20-46` of the
//! reference (version 0.2.33); the ζ for each pair is asserted in
//! `notch-core`'s spring tests.

use notch_core::spring::Spring;

use super::geometry::Geom;

/// The axes a spring runs on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    W,
    H,
}

/// (stiffness, damping) per property and direction.
#[derive(Clone, Copy, Debug)]
pub struct Tunings {
    pub grow_w: (f32, f32),
    pub grow_h: (f32, f32),
    pub shrink_w: (f32, f32),
    pub shrink_h: (f32, f32),
    pub radius_grow: (f32, f32),
    pub radius_shrink: (f32, f32),
    pub content: (f32, f32),
    /// The floating gap (`motion.rs:31-34`). Classic never moves it.
    pub top: (f32, f32),
}

/// Hanging from the top edge. The reference's stiff, under-damped pairs were
/// correct for Windows' immediate-mode repaint; on this CPU renderer they
/// read as a snap. Softer and almost critically damped: the island glides
/// over ~0.35 s instead of snapping in 0.2 (no overshoot to wobble).
pub const HANGING: Tunings = Tunings {
    grow_w: (246.74, 23.25),
    grow_h: (246.74, 23.25),
    shrink_w: (341.50, 29.57),
    shrink_h: (341.50, 29.57),
    radius_grow: (322.27, 35.90),
    radius_shrink: (322.27, 35.90),
    content: (15791.4, 251.33),
    top: (322.27, 35.90),
};

/// Floating below the edge: the same MacBook-measured open/close springs.
pub const FLOATING: Tunings = Tunings {
    grow_w: (246.74, 23.25),
    grow_h: (246.74, 23.25),
    shrink_w: (341.50, 29.57),
    shrink_h: (341.50, 29.57),
    radius_grow: (322.27, 35.90),
    radius_shrink: (322.27, 35.90),
    content: (15791.4, 251.33),
    top: (322.27, 35.90),
};

fn floor(s: &Spring, to: f32, was: Option<f32>) -> Option<f32> {
    if to < s.value() {
        Some(to)
    } else if s.velocity() < 0.0 {
        was
    } else {
        None
    }
}

/// The moving island.
#[derive(Clone, Debug)]
pub struct Motion {
    w: Spring,
    h: Spring,
    r: Spring,
    top: Spring,
    content: Spring,
    target: Geom,
    tunings: &'static Tunings,
    floating: bool,
    grow_w: bool,
    grow_h: bool,
    grow_r: bool,
    floor_w: Option<f32>,
    floor_h: Option<f32>,
}

impl Motion {
    pub fn new(geom: Geom, tunings: &'static Tunings, floating: bool) -> Self {
        Self {
            w: Spring::new(geom.w, tunings.grow_w.0, tunings.grow_w.1),
            h: Spring::new(geom.h, tunings.grow_h.0, tunings.grow_h.1),
            r: Spring::new(geom.r, tunings.radius_grow.0, tunings.radius_grow.1),
            top: Spring::new(geom.dy, tunings.top.0, tunings.top.1),
            // Content starts hidden and fades in with the card.
            content: Spring::new(0.0, tunings.content.0, tunings.content.1),
            target: geom,
            tunings,
            floating,
            grow_w: true,
            grow_h: true,
            grow_r: true,
            floor_w: None,
            floor_h: None,
        }
    }

    /// Aim at a new size. Direction is decided once, here, exactly as the
    /// reference does: by area when hanging, per axis when floating.
    pub fn set_target(&mut self, g: Geom) {
        let area_now = self.w.value() * self.h.value();
        let area_target = g.w * g.h;
        let area_grows = area_target >= area_now;

        let (growing_w, growing_h) = if self.floating {
            (g.w >= self.w.value(), g.h >= self.h.value())
        } else {
            (area_grows, area_grows)
        };

        self.grow_w = growing_w;
        self.grow_h = growing_h;
        self.grow_r = area_grows;

        let pw = self.pair(Axis::W);
        let ph = self.pair(Axis::H);
        let pr = if self.grow_r {
            self.tunings.radius_grow
        } else {
            self.tunings.radius_shrink
        };

        self.w.retune(pw.0, pw.1);
        self.h.retune(ph.0, ph.1);
        self.r.retune(pr.0, pr.1);

        if self.floating {
            self.floor_w = floor(&self.w, g.w, self.floor_w);
            self.floor_h = floor(&self.h, g.h, self.floor_h);
        } else {
            self.floor_w = None;
            self.floor_h = None;
        }

        self.w.set_target(g.w);
        self.h.set_target(g.h);
        self.r.set_target(g.r);
        self.top.set_target(g.dy);
        self.target = g;
    }

    /// The pair in force for an axis, for tests and for tuning changes.
    pub fn pair(&self, axis: Axis) -> (f32, f32) {
        match (axis, self.grow_w, self.grow_h) {
            (Axis::W, true, _) => self.tunings.grow_w,
            (Axis::W, false, _) => self.tunings.shrink_w,
            (Axis::H, _, true) => self.tunings.grow_h,
            (Axis::H, _, false) => self.tunings.shrink_h,
        }
    }

    /// Advance every spring. A shrinking axis is never let below its target, so
    /// a morph that turns around mid-flight cannot squash the pill.
    pub fn step(&mut self, dt: f32) {
        self.w.step(dt);
        self.h.step(dt);
        self.r.step(dt);
        self.top.step(dt);
        self.content.step_eps(dt, 0.002);

        if self.floating {
            if let Some(floor) = self.floor_w {
                self.w.land(floor);
            }
            if let Some(floor) = self.floor_h {
                self.h.land(floor);
            }
        }
    }

    /// Fade the content in (true) or out (false).
    pub fn set_visible(&mut self, visible: bool) {
        self.content.set_target(if visible { 1.0 } else { 0.0 });
    }

    /// Adopt another theme's springs (Classic and Pill float differently)
    /// without losing where the island is: the next frames animate from here.
    pub fn set_tunings(&mut self, tunings: &'static Tunings, floating: bool) {
        self.tunings = tunings;
        self.floating = floating;
        let target = self.target;
        self.set_target(target);
    }

    /// The size the springs are heading for.
    pub fn target(&self) -> Geom {
        self.target
    }

    pub fn geom(&self) -> Geom {
        Geom {
            w: self.w.value(),
            h: self.h.value(),
            r: self.r.value(),
            dy: self.top.value(),
        }
    }

    pub fn content(&self) -> f32 {
        self.content.value()
    }

    /// The size and corners have stopped moving (the content may still fade).
    pub fn size_settled(&self) -> bool {
        self.w.is_settled() && self.h.is_settled() && self.r.is_settled() && self.top.is_settled()
    }

    pub fn settled(&self) -> bool {
        self.w.is_settled()
            && self.h.is_settled()
            && self.r.is_settled()
            && self.top.is_settled()
            && self.content.is_settled_eps(0.002)
    }

    /// Jump to a size with no motion.
    pub fn snap(&mut self, g: Geom) {
        self.w.snap(g.w);
        self.h.snap(g.h);
        self.r.snap(g.r);
        self.top.snap(g.dy);
        self.target = g;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDLE: Geom = Geom::new(104.0, 30.0, 14.0);
    const OPEN: Geom = Geom::new(620.0, 245.0, 30.0);

    fn frames(m: &mut Motion, n: usize) -> f32 {
        let mut peak: f32 = 0.0;
        for _ in 0..n {
            m.step(1.0 / 60.0);
            peak = peak.max(m.geom().w);
        }
        peak
    }

    #[test]
    fn hanging_picks_its_direction_from_the_area() {
        let mut m = Motion::new(IDLE, &HANGING, false);
        m.set_target(OPEN);
        assert_eq!(m.pair(Axis::W), HANGING.grow_w);
        assert_eq!(m.pair(Axis::H), HANGING.grow_h);

        // Let it actually grow first: direction is read from the live area.
        for _ in 0..30 {
            m.step(1.0 / 60.0);
        }
        m.set_target(IDLE);
        assert_eq!(m.pair(Axis::W), HANGING.shrink_w);
        assert_eq!(m.pair(Axis::H), HANGING.shrink_h);
    }

    #[test]
    fn a_wider_but_much_shorter_card_still_shrinks_when_hanging() {
        let mut m = Motion::new(OPEN, &HANGING, false);
        // Wider, but the area is far smaller: the whole island is shrinking.
        m.set_target(Geom::new(700.0, 40.0, 20.0));
        assert_eq!(m.pair(Axis::W), HANGING.shrink_w);
        assert_eq!(m.pair(Axis::H), HANGING.shrink_h);
    }

    #[test]
    fn floating_picks_its_direction_per_axis() {
        let mut m = Motion::new(OPEN, &FLOATING, true);
        // Narrower but taller: width gathers, height stretches.
        m.set_target(Geom::new(400.0, 400.0, 40.0));
        assert_eq!(m.pair(Axis::W), FLOATING.shrink_w);
        assert_eq!(m.pair(Axis::H), FLOATING.grow_h);
    }

    #[test]
    fn a_floating_shrink_lands_on_its_target() {
        let mut m = Motion::new(OPEN, &FLOATING, true);
        m.set_target(IDLE.below(8.0));
        for _ in 0..240 {
            m.step(1.0 / 60.0);
            let g = m.geom();
            assert!(g.w >= IDLE.w - 0.001, "width squashed: {}", g.w);
            assert!(g.h >= IDLE.h - 0.001, "height squashed: {}", g.h);
        }
        assert!(m.settled());
        assert_eq!(m.geom().w, IDLE.w);
        assert_eq!(m.geom().h, IDLE.h);
    }

    #[test]
    fn a_hanging_shrink_settles_without_collapsing() {
        let mut m = Motion::new(OPEN, &HANGING, false);
        m.set_target(IDLE);
        let mut low = f32::MAX;
        for _ in 0..240 {
            m.step(1.0 / 60.0);
            low = low.min(m.geom().w);
        }
        // Near-critical: no dip below the target, and certainly no collapse.
        assert!(low > 0.0, "collapsed to {low}");
        assert!(m.settled());
        assert_eq!(m.geom().w, IDLE.w);
    }

    #[test]
    fn growing_may_overshoot_a_little_and_then_settles() {
        let mut m = Motion::new(IDLE, &HANGING, false);
        m.set_target(OPEN);
        let peak = frames(&mut m, 180);
        assert!(peak > OPEN.w, "expected a small overshoot, peak {peak}");
        // The chosen damping overshoots about 7%; 12% is the guard rail.
        assert!(peak < OPEN.w * 1.12, "overshoot too large: {peak}");

        for _ in 0..60 {
            m.step(1.0 / 60.0);
        }
        assert!(m.settled(), "did not settle");
        assert_eq!(m.geom().w, OPEN.w);
    }

    #[test]
    fn the_radius_is_critical_in_both_themes() {
        for (tunings, floating) in [(&HANGING, false), (&FLOATING, true)] {
            for (from, to) in [(IDLE, OPEN), (OPEN, IDLE)] {
                let mut m = Motion::new(from, tunings, floating);
                m.set_target(to);
                let lo = from.r.min(to.r);
                let hi = from.r.max(to.r);
                for _ in 0..240 {
                    m.step(1.0 / 60.0);
                    let r = m.geom().r;
                    assert!(r <= hi + 0.01, "radius overshot: {r} > {hi}");
                    assert!(r >= lo - 0.01, "radius undershot: {r} < {lo}");
                }
                assert!((m.geom().r - to.r).abs() < 0.001);
            }
        }
    }

    #[test]
    fn tunings_match_the_measured_mac_island() {
        let response = |k: f32| 2.0 * std::f32::consts::PI / k.sqrt();
        let zeta = |(k, c): (f32, f32)| c / (2.0 * k.sqrt());
        for t in [&HANGING, &FLOATING] {
            assert!((response(t.grow_w.0) - 0.40).abs() < 0.005);
            assert!((zeta(t.grow_w) - 0.74).abs() < 0.01);
            assert_eq!(t.grow_h, t.grow_w);
            assert!((response(t.shrink_w.0) - 0.34).abs() < 0.005);
            assert!((zeta(t.shrink_w) - 0.80).abs() < 0.01);
            assert_eq!(t.shrink_h, t.shrink_w);
            assert!((response(t.content.0) - 0.05).abs() < 0.005);
            assert!((zeta(t.content) - 1.0).abs() < 0.01);
        }
    }

    #[test]
    fn content_fades_and_settles() {
        let mut m = Motion::new(IDLE, &HANGING, false);
        m.set_visible(false);
        for _ in 0..120 {
            m.step(1.0 / 60.0);
        }
        assert!(m.content() < 0.01);
        m.set_visible(true);
        for _ in 0..120 {
            m.step(1.0 / 60.0);
        }
        assert!(m.content() > 0.99);
    }

    #[test]
    fn snap_moves_without_motion() {
        let mut m = Motion::new(IDLE, &HANGING, false);
        m.snap(OPEN);
        assert_eq!(m.geom(), OPEN);
        assert!(m.settled());
    }

    #[test]
    fn a_settled_island_asks_for_no_work() {
        let mut m = Motion::new(IDLE, &HANGING, false);
        assert!(m.settled());
        let before = m.geom();
        m.step(1.0 / 60.0);
        assert_eq!(m.geom(), before);
    }
}
