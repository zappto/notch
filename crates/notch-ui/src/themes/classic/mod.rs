//! Classic: a black island hanging from the top edge, white ink, a faint
//! border. The reference's `Look::CLASSIC` (`look.rs:107-118`) with
//! `palette::ISLAND` and `palette::BORDER` (`geom.rs:173-174`).

use crate::canvas::Canvas;
use crate::island::SHOULDER;
use notch_core::geom::{Color, Rect};

/// `palette::ISLAND`: solid black.
pub const GROUND: Color = Color::rgb(0, 0, 0);
/// `palette::BORDER`: white at 0.07 opacity.
pub const BORDER: Color = Color::rgba(255, 255, 255, 18);

/// Draw the body: the notch silhouette, filled and (when asked) outlined.
///
/// The 1 DIP border costs about 3 ms to stroke at full size — two thirds of
/// the fill — so the morph skips it and the settled island draws it.
pub fn draw_body(c: &mut impl Canvas, body: Rect, radius: f32, with_border: bool) {
    let border = with_border.then_some(BORDER);
    c.notch(body, radius, SHOULDER, GROUND, border);
}
