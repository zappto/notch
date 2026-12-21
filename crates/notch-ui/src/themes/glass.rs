//! Glass: Classic's notch as a pane of dark glass over a frosted copy of what
//! is behind it.
//!
//! The compositor's own background blur (`ext-background-effect-v1`) only
//! sees the wallpaper behind a layer surface, never the windows; over a dark
//! wallpaper that left the pane black. So the island copies its own rectangle
//! from the screen (`wlr-screencopy`), blurs and tints it here, the way the
//! reference does on Windows (`poni/src/glass.rs`): the blurred screen shows
//! through, the tint deepens only as far as white ink needs, and the rim and
//! glow sit on top. Without a copy the pane is a see-through tint.

use crate::canvas::{Canvas, Image};
use crate::island::geometry::{notch_border_segments, notch_segments};
use crate::island::SHOULDER;
use notch_core::geom::{Color, Rect};

/// The see-through tint when there is no screen copy (a bright window behind
/// keeps white ink readable).
pub const GROUND: Color = Color::rgba(0, 0, 0, 209);
/// Resting glass sits on a bright strip of screen: extra smoke, gone by the
/// time the island has opened (`mac/glass.rs` `SMALL_SMOKE`).
pub const SMOKE: Color = Color::rgba(0, 0, 0, 71);
pub const SMOKE_FULL_H: f32 = 40.0;
pub const SMOKE_NONE_H: f32 = 72.0;
/// The lit rim: a white hairline all the way round the pane.
pub const RIM: Color = Color::rgba(255, 255, 255, 150);
/// The soft light just inside the edge.
pub const GLOW: Color = Color::rgba(255, 255, 255, 22);
/// How much the frost boosts colour: Apple's glass is vivid, not grey.
const SATURATION: f32 = 1.45;
/// Blur radius of the frost (DIPs), near the reference's heavy frost.
const FROST_RADIUS: usize = 10;
/// Contrast the tint aims for: the 4.5:1 text needs, with room for the rim.
const TEXT_CONTRAST: f32 = 4.8;
/// The least and most the frost is tinted toward black.
const TINT_MIN: f32 = 0.34;
const TINT_MAX: f32 = 0.85;

/// A frosted copy of the screen behind the island, already at DIP size.
pub struct Frost {
    pub w: u32,
    pub h: u32,
    /// Straight RGBA, top-down.
    pub rgba: Vec<u8>,
    /// The black overlay that keeps white ink readable over this backdrop.
    pub tint: u8,
}

impl Frost {
    pub fn image(&self) -> Image<'_> {
        Image {
            w: self.w,
            h: self.h,
            rgba: &self.rgba,
        }
    }
}

/// How much of [`SMOKE`] the glass at `h` takes: all of it at the resting
/// height, none once the card is open.
pub fn smoke(h: f32) -> f32 {
    ((SMOKE_NONE_H - h) / (SMOKE_NONE_H - SMOKE_FULL_H)).clamp(0.0, 1.0)
}

/// Frost a screenshot of the island's rectangle: `px` is `w`×`h` device
/// pixels (`stride` bytes a row, BGRA or BGRX) at `scale` device pixels per
/// DIP. `hole` is the island's own body in DIPs inside that rectangle (it was
/// in the screenshot): it is filled from what surrounds it, so the island
/// never blurs itself.
pub fn frost(
    px: &[u8],
    stride: usize,
    w: u32,
    h: u32,
    scale: f32,
    hole: Option<Rect>,
) -> Option<Frost> {
    let step = scale.round().max(1.0) as usize;
    let (dw, dh) = (w as usize / step, h as usize / step);
    if dw == 0 || dh == 0 || stride < w as usize * 4 {
        return None;
    }
    let mut rgba = vec![0u8; dw * dh * 4];
    for y in 0..dh {
        for x in 0..dw {
            let (mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32);
            for sy in 0..step {
                let py = y * step + sy;
                if py >= h as usize {
                    break;
                }
                for sx in 0..step {
                    let px_x = x * step + sx;
                    if px_x >= w as usize {
                        break;
                    }
                    let o = py * stride + px_x * 4;
                    if o + 2 < px.len() {
                        b += px[o] as u32;
                        g += px[o + 1] as u32;
                        r += px[o + 2] as u32;
                        n += 1;
                    }
                }
            }
            let o = (y * dw + x) * 4;
            let n = n.max(1);
            rgba[o] = (r / n) as u8;
            rgba[o + 1] = (g / n) as u8;
            rgba[o + 2] = (b / n) as u8;
            rgba[o + 3] = 255;
        }
    }
    if let Some(hole) = hole {
        patch(&mut rgba, dw, dh, hole);
    }
    saturate(&mut rgba);
    box_blur(&mut rgba, dw, dh, FROST_RADIUS);
    let tint = tint_for(median_luminance(&rgba));
    Some(Frost {
        w: dw as u32,
        h: dh as u32,
        rgba,
        tint,
    })
}

/// Fill `hole` (DIPs, in the image's own coordinates) with a mirror of the
/// rows just under it: the island's own body was in the screenshot, and a
/// mirrored strip blurs into the rest instead of leaving a flat patch.
fn patch(rgba: &mut [u8], w: usize, h: usize, hole: Rect) {
    let x0 = hole.x.max(0.0) as usize;
    let x1 = (hole.right().ceil() as usize).min(w);
    let y0 = hole.y.max(0.0) as usize;
    let y1 = (hole.bottom().ceil() as usize).min(h);
    if x1 <= x0 || y1 <= y0 || y1 >= h {
        return;
    }
    for y in y0..y1 {
        let src = (y1 + (y1 - 1 - y)).min(h - 1);
        for x in x0..x1 {
            let (s, d) = (src * w * 4 + x * 4, (y * w + x) * 4);
            let px = [rgba[s], rgba[s + 1], rgba[s + 2]];
            rgba[d..d + 3].copy_from_slice(&px);
        }
    }
}

/// Pull every pixel away from its own luminance, the reference's vivid glass.
fn saturate(rgba: &mut [u8]) {
    for px in rgba.chunks_exact_mut(4) {
        let l = 0.2126 * px[0] as f32 + 0.7152 * px[1] as f32 + 0.0722 * px[2] as f32;
        for c in &mut px[..3] {
            let v = l + (*c as f32 - l) * SATURATION;
            *c = v.clamp(0.0, 255.0) as u8;
        }
    }
}

/// Three box passes, a close enough Gaussian, rows then columns.
fn box_blur(px: &mut [u8], w: usize, h: usize, radius: usize) {
    if radius == 0 || w == 0 || h == 0 {
        return;
    }
    let mut tmp = vec![0u8; px.len()];
    for _ in 0..3 {
        blur_rows(px, &mut tmp, w, h, radius);
        blur_cols(&tmp, px, w, h, radius);
    }
}

fn blur_rows(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    for y in 0..h {
        let row = y * w;
        for c in 0..3 {
            let mut sum: u32 = 0;
            let mut count: u32 = 0;
            for x in 0..=r.min(w - 1) {
                sum += src[(row + x) * 4 + c] as u32;
                count += 1;
            }
            for x in 0..w {
                dst[(row + x) * 4 + c] = (sum / count.max(1)) as u8;
                let out = x as isize - r as isize;
                let add = x + r + 1;
                if out >= 0 {
                    sum -= src[(row + out as usize) * 4 + c] as u32;
                    count -= 1;
                }
                if add < w {
                    sum += src[(row + add) * 4 + c] as u32;
                    count += 1;
                }
            }
        }
        for x in 0..w {
            dst[(row + x) * 4 + 3] = 255;
        }
    }
}

fn blur_cols(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    for x in 0..w {
        for c in 0..3 {
            let mut sum: u32 = 0;
            let mut count: u32 = 0;
            for y in 0..=r.min(h - 1) {
                sum += src[(y * w + x) * 4 + c] as u32;
                count += 1;
            }
            for y in 0..h {
                dst[(y * w + x) * 4 + c] = (sum / count.max(1)) as u8;
                let out = y as isize - r as isize;
                let add = y + r + 1;
                if out >= 0 {
                    sum -= src[(out as usize * w + x) * 4 + c] as u32;
                    count -= 1;
                }
                if add < h {
                    sum += src[(add * w + x) * 4 + c] as u32;
                    count += 1;
                }
            }
        }
        for y in 0..h {
            dst[(y * w + x) * 4 + 3] = 255;
        }
    }
}

/// The median luminance (0..=1) of the frost, from a 256-bin histogram.
fn median_luminance(rgba: &[u8]) -> f32 {
    let mut bins = [0u32; 256];
    let mut n = 0u32;
    for px in rgba.chunks_exact(4) {
        let l = 0.2126 * px[0] as f32 + 0.7152 * px[1] as f32 + 0.0722 * px[2] as f32;
        bins[(l as usize).min(255)] += 1;
        n += 1;
    }
    if n == 0 {
        return 0.0;
    }
    let half = n.div_ceil(2);
    let mut seen = 0u32;
    for (i, k) in bins.iter().enumerate() {
        seen += k;
        if seen >= half {
            return i as f32 / 255.0;
        }
    }
    0.0
}

/// The black overlay that keeps white ink at [`TEXT_CONTRAST`] over a frost of
/// `lum` (the reference's `tint_for_contrast`, 0.34..0.85).
pub fn tint_for(lum: f32) -> u8 {
    let ok = |t: f32| contrast(1.0, (lum * (1.0 - t)).clamp(0.0, 1.0)) >= TEXT_CONTRAST;
    let (min, max) = (TINT_MIN, TINT_MAX);
    let t = if ok(min) {
        min
    } else if !ok(max) {
        max
    } else {
        let (mut lo, mut hi) = (min, max);
        for _ in 0..14 {
            let mid = (lo + hi) / 2.0;
            if ok(mid) {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        hi
    };
    (t * 255.0).round() as u8
}

/// WCAG contrast of two sRGB greys (0..=1).
fn contrast(a: f32, b: f32) -> f32 {
    let (la, lb) = (rel_lum(a), rel_lum(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

fn rel_lum(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Draw the pane: the frost (or a see-through tint), then rim and glow.
pub fn draw_body(
    c: &mut impl Canvas,
    body: Rect,
    radius: f32,
    frost: Option<&Frost>,
    surface: Rect,
) {
    let segs = notch_segments(body, radius, SHOULDER);
    c.push_outline_mask(&segs);
    match frost {
        Some(frost) => {
            c.image_smooth(&frost.image(), surface);
            c.path(&segs, Some(Color::rgba(0, 0, 0, frost.tint)), None);
        }
        None => {
            c.path(&segs, Some(GROUND), None);
            let smoke = smoke(body.h);
            if smoke > 0.004 {
                let a = (SMOKE.a as f32 * smoke).round() as u8;
                c.path(&segs, Some(SMOKE.with_alpha(a)), None);
            }
        }
    }
    // Rim and glow stay inside the outline, so nothing spills into the
    // margins the surface keeps beside the island.
    c.path(
        &notch_border_segments(body.inset(0.5), (radius - 0.5).max(0.0), SHOULDER),
        None,
        Some((RIM, 1.0)),
    );
    c.path(
        &notch_border_segments(body.inset(2.0), (radius - 2.0).max(0.0), SHOULDER),
        None,
        Some((GLOW, 5.0)),
    );
    c.pop_mask();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoked_glass_is_opaque_enough_without_a_copy() {
        let rest = 1.0 - (1.0 - f32::from(GROUND.a) / 255.0) * (1.0 - f32::from(SMOKE.a) / 255.0);
        assert!(
            rest >= 0.85,
            "resting glass hides the bar behind it: {rest}"
        );
        assert!(
            f32::from(GROUND.a) / 255.0 >= 0.80,
            "the open pane stays readable"
        );
    }

    #[test]
    fn small_glass_smokes_and_the_card_does_not() {
        assert_eq!(smoke(SMOKE_FULL_H), 1.0);
        assert_eq!(smoke(32.0), 1.0);
        assert_eq!(smoke(SMOKE_NONE_H), 0.0);
        assert_eq!(smoke(300.0), 0.0);
        let half = smoke((SMOKE_FULL_H + SMOKE_NONE_H) / 2.0);
        assert!((half - 0.5).abs() < 1e-6, "{half}");
    }

    #[test]
    fn the_tint_deepens_only_as_far_as_white_ink_needs() {
        // A dark backdrop keeps the least tint; a white one needs more.
        assert_eq!(tint_for(0.0), (TINT_MIN * 255.0).round() as u8);
        let white = tint_for(1.0);
        assert!(white > (TINT_MIN * 255.0) as u8 && white < (TINT_MAX * 255.0) as u8);
        // Every tint it picks keeps white ink at 4.8:1 on the tinted frost.
        for lum in [0.2, 0.4, 0.6, 0.8, 0.9] {
            let t = tint_for(lum) as f32 / 255.0;
            assert!(
                contrast(1.0, lum * (1.0 - t)) >= TEXT_CONTRAST - 0.1,
                "lum {lum}: {t}"
            );
        }
        // And no more than that: a little less tint would not read.
        let lum = 0.7;
        let t = tint_for(lum) as f32 / 255.0;
        assert!(contrast(1.0, lum * (1.0 - (t - 0.02))) < TEXT_CONTRAST);
    }

    #[test]
    fn the_frost_downscales_blurs_and_hides_the_island() {
        // 8x4 device pixels at scale 2 (4x2 DIP): left half black, right half
        // white, with a red block where the island was.
        let (w, h, step) = (8usize, 4usize, 2usize);
        let mut px = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let o = (y * w + x) * 4;
                let c: [u8; 3] = if x < 4 { [0, 0, 0] } else { [255, 255, 255] };
                px[o..o + 3].copy_from_slice(&c);
            }
        }
        let hole = Rect::new(0.0, 0.0, 2.0, 1.0);
        for y in 0..2 {
            for x in 0..4 {
                let o = (y * w + x) * 4;
                px[o] = 0;
                px[o + 1] = 0;
                px[o + 2] = 255;
            }
        }
        let frost = frost(&px, w * 4, w as u32, h as u32, step as f32, Some(hole)).unwrap();
        assert_eq!((frost.w, frost.h), (4, 2));
        assert_eq!(frost.rgba.len(), 4 * 2 * 4);
        // The hole mirrored the rows under it, not the red block.
        let o = 0;
        assert!(
            frost.rgba[o] < 128 && frost.rgba[o + 2] < 128,
            "{:?}",
            &frost.rgba[..4]
        );
        // The blur mixes the halves; nothing is still pure black or white.
        let mid = ((4 + 1) * 4) as usize;
        assert!(frost.rgba[mid] > 0 && frost.rgba[mid] < 255);
    }
}
