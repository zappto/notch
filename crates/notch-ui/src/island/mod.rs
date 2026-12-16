//! Island state, shape and motion.
//!
//! - [`geometry`] draws the silhouette, answers the hit test, and turns it into
//!   input-region rows;
//! - [`motion`] runs one spring per property with the reference tunings;
//! - [`state`] holds the mode and the hover/collapse deadlines.

pub mod geometry;
pub mod motion;
pub mod state;

pub use geometry::{
    input_rows, notch_border_segments, notch_segments, Geom, HitMask, HIT_MARGIN, SHOULDER,
};
pub use motion::{Motion, Tunings, FLOATING, HANGING};
pub use state::{
    Activity, HoverState, HudKind, HudTag, Mode, DEFAULT_COLLAPSE_DELAY, DEFAULT_DWELL, HOLD_GRACE,
};
