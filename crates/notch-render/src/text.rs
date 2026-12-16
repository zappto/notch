//! Text shaping and blitting with cosmic-text.
//!
//! cosmic-text shapes into a `Buffer`; swash rasterises each glyph to an alpha
//! mask; this module blends that mask into the premultiplied pixmap, clipped by
//! the canvas' mask when there is one.

use std::collections::HashMap;

use notch_core::geom::{Color, Point};
use notch_ui::canvas::{Align, TextStyle, Weight};
use tiny_skia::{Mask, Pixmap, PremultipliedColorU8};

use cosmic_text::{
    Attrs, Buffer, Family, FontSystem, Metrics, Shaping, SwashCache, SwashContent,
    Weight as CWeight,
};

/// Line spacing as a multiple of the font size.
const LINE: f32 = 1.3;

pub struct Text {
    fonts: FontSystem,
    swash: SwashCache,
    /// Shaped buffers, so a string drawn every frame (the title, the labels
    /// during an animation) is laid out once. Bounded; cleared when full.
    shaped: HashMap<Key, Buffer>,
}

/// What makes a shaped buffer reusable: the exact text and every layout input.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    text: String,
    size_bits: u32,
    weight: u8,
    align: u8,
    wrap: bool,
    width: u32,
}

impl Key {
    fn new(run: &Run<'_>) -> Self {
        Self {
            text: run.text.to_string(),
            size_bits: run.style.size.to_bits(),
            weight: match run.style.weight {
                Weight::Regular => 0,
                Weight::Medium => 1,
                Weight::Semibold => 2,
                Weight::Bold => 3,
            },
            align: match run.style.align {
                Align::Left => 0,
                Align::Center => 1,
                Align::Right => 2,
            },
            wrap: run.style.wrap,
            // A single line is shaped the same at any width; only wrapped text
            // depends on it. Keeping the width out of the key lets the island
            // reuse its labels while the card grows.
            width: if run.style.wrap {
                run.max_w.max(1.0).round() as u32
            } else {
                0
            },
        }
    }
}

/// How many shaped strings are kept before the cache is emptied.
const SHAPED_CACHE: usize = 32;

impl Default for Text {
    fn default() -> Self {
        Self::new()
    }
}

/// One run of text: what to draw, where (device pixels), and how wide it may be.
pub struct Run<'a> {
    pub text: &'a str,
    pub style: &'a TextStyle,
    /// Top-left, already in device pixels.
    pub origin: Point,
    pub max_w: f32,
}

impl Text {
    pub fn new() -> Self {
        let mut fonts = FontSystem::new();

        // Load the fallback fonts the pages use (middle dot, degree, arrows)
        // once, at startup: shaping them for the first time costs tens of
        // milliseconds, and that must not land in the middle of the open
        // animation.
        for (size, weight) in [
            (9.5, CWeight::NORMAL),
            (10.0, CWeight::NORMAL),
            (10.0, CWeight::SEMIBOLD),
            (11.0, CWeight::NORMAL),
            (11.0, CWeight::SEMIBOLD),
            (12.0, CWeight::NORMAL),
            (13.0, CWeight::NORMAL),
            (15.0, CWeight::SEMIBOLD),
            (18.0, CWeight::SEMIBOLD),
            (30.0, CWeight::NORMAL),
        ] {
            let mut probe = Buffer::new(&mut fonts, Metrics::new(size, size * LINE));
            probe.set_text(
                "System CPU Memory GPU Disk Net Battery Power · ° ↓ ↑ … 0123456789%",
                &Attrs::new().family(Family::SansSerif).weight(weight),
                Shaping::Advanced,
                None,
            );
            probe.shape_until_scroll(&mut fonts, false);
        }

        let mut text = Self {
            fonts,
            swash: SwashCache::new(),
            shaped: HashMap::new(),
        };
        // Shaping is cheap; rasterising a glyph for the first time is not
        // (~5 ms each glyph set at 18 px). Draw the page's alphabet once into
        // a throwaway pixmap so no frame of the open animation pays for it.
        text.warm();
        text
    }

    fn warm(&mut self) {
        let Some(mut pixmap) = Pixmap::new(640, 90) else {
            return;
        };
        for style in [TextStyle::headline(), TextStyle::value()] {
            let run = Run {
                text: "System CPU Memory GPU Disk Net Battery Power 0123456789% · ° ↓ ↑ …",
                style: &style.color(Color::WHITE),
                origin: Point::new(0.0, 0.0),
                max_w: 640.0,
            };
            self.draw(&mut pixmap, None, 1.0, &run);
        }
        self.shaped.clear();
    }

    /// (width, height) of `s` laid out at no more than `max_w` DIPs.
    pub fn measure(&mut self, s: &str, style: &TextStyle, max_w: f32) -> (f32, f32) {
        let key = Key {
            text: s.to_string(),
            size_bits: style.size.to_bits(),
            weight: match style.weight {
                Weight::Regular => 0,
                Weight::Medium => 1,
                Weight::Semibold => 2,
                Weight::Bold => 3,
            },
            align: match style.align {
                Align::Left => 0,
                Align::Center => 1,
                Align::Right => 2,
            },
            wrap: style.wrap,
            width: if style.wrap {
                max_w.max(1.0).round() as u32
            } else {
                0
            },
        };

        let buffer = self.take(&key, s, style, max_w);
        let mut w: f32 = 0.0;
        let mut h: f32 = 0.0;
        for run in buffer.layout_runs() {
            w = w.max(run.line_w);
            h = h.max(run.line_top + run.line_height);
        }
        self.remember(key, buffer);
        (w, h)
    }

    /// The longest prefix of `text` that fits `max_w` with an ellipsis after
    /// it; `None` when even the ellipsis does not.
    fn ellipsize(&mut self, text: &str, style: &TextStyle, max_w: f32) -> Option<String> {
        let chars: Vec<char> = text.chars().collect();
        if chars.is_empty() {
            return None;
        }
        let fits = |this: &mut Self, n: usize| {
            let mut candidate: String = chars[..n].iter().collect();
            candidate.push('…');
            this.measure(&candidate, style, max_w).0 <= max_w
        };
        if !fits(self, 0) {
            return None;
        }
        let (mut lo, mut hi) = (0usize, chars.len());
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            if fits(self, mid) {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        let mut out: String = chars[..lo].iter().collect();
        out.push('…');
        Some(out)
    }

    /// A shaped buffer from the cache, or a fresh one.
    fn take(&mut self, key: &Key, s: &str, style: &TextStyle, max_w: f32) -> Buffer {
        self.shaped
            .remove(key)
            .unwrap_or_else(|| self.buffer(s, style, max_w))
    }

    fn remember(&mut self, key: Key, buffer: Buffer) {
        if self.shaped.len() >= SHAPED_CACHE {
            self.shaped.clear();
        }
        self.shaped.insert(key, buffer);
    }

    /// Draw a run: its top-left at `at.origin`, in device pixels at `scale`.
    pub fn draw(&mut self, pixmap: &mut Pixmap, mask: Option<&Mask>, scale: f32, at: &Run<'_>) {
        let mut key = Key::new(at);
        let mut buffer = self.take(&key, at.text, at.style, at.max_w);

        // Align inside the run's box ourselves: a single line is shaped at its
        // natural width, so cosmic-text has no box to align within.
        let mut line_w = buffer
            .layout_runs()
            .map(|line| line.line_w)
            .fold(0.0_f32, f32::max);

        // A single line that does not fit is cut with an ellipsis, as the
        // reference's canvas does (`gfx.rs` truncation), instead of spilling
        // over its neighbour.
        if !at.style.wrap && at.max_w > 0.0 && line_w > at.max_w {
            if let Some(fitted) = self.ellipsize(at.text, at.style, at.max_w) {
                key = Key {
                    text: fitted.clone(),
                    ..Key::new(at)
                };
                buffer = self.take(&key, &fitted, at.style, at.max_w);
                line_w = buffer
                    .layout_runs()
                    .map(|line| line.line_w)
                    .fold(0.0_f32, f32::max);
            }
        }
        let dx = match at.style.align {
            Align::Left => 0.0,
            Align::Center => ((at.max_w - line_w) / 2.0).max(0.0),
            Align::Right => (at.max_w - line_w).max(0.0),
        };
        let origin = (at.origin.x + dx * scale, at.origin.y);

        for line in buffer.layout_runs() {
            for glyph in line.glyphs {
                let physical = glyph.physical((0.0, 0.0), scale);
                let Some(image) = self.swash.get_image(&mut self.fonts, physical.cache_key) else {
                    continue;
                };

                let gx = origin.0 as i32 + physical.x + image.placement.left;
                let gy = origin.1 as i32 + (line.line_y * scale) as i32 + physical.y
                    - image.placement.top;
                let (iw, ih) = (image.placement.width as i32, image.placement.height as i32);
                match image.content {
                    SwashContent::Mask => {
                        blend(pixmap, mask, gx, gy, &image.data, iw, ih, at.style.color)
                    }
                    // Colour emoji: the glyph carries its own pixels, where a
                    // mask would paint a hole (the heart in a WhatsApp title).
                    SwashContent::Color => {
                        blend_color(pixmap, mask, gx, gy, &image.data, iw, ih, at.style.color.a)
                    }
                    // Subpixel masks are not used: the surface is composited
                    // by the desktop, not the display.
                    _ => {}
                }
            }
        }

        self.remember(key, buffer);
    }

    fn buffer(&mut self, s: &str, style: &TextStyle, max_w: f32) -> Buffer {
        let mut buffer = Buffer::new(&mut self.fonts, Metrics::new(style.size, style.size * LINE));
        // Only wrapped text is laid out to a width. A single line keeps its
        // natural width and is clipped by the island instead of breaking into
        // several lines (which is what made the card look scrambled while it
        // was still growing).
        buffer.set_size(
            if style.wrap {
                Some(max_w.max(1.0))
            } else {
                None
            },
            None,
        );
        buffer.set_text(
            s,
            &Attrs::new()
                .family(Family::SansSerif)
                .weight(weight(style.weight)),
            Shaping::Advanced,
            Some(align(style.align)),
        );
        buffer.shape_until_scroll(&mut self.fonts, false);
        buffer
    }
}

fn weight(w: Weight) -> CWeight {
    match w {
        Weight::Regular => CWeight::NORMAL,
        Weight::Medium => CWeight::MEDIUM,
        Weight::Semibold => CWeight::SEMIBOLD,
        Weight::Bold => CWeight::BOLD,
    }
}

fn align(a: Align) -> cosmic_text::Align {
    match a {
        Align::Left => cosmic_text::Align::Left,
        Align::Center => cosmic_text::Align::Center,
        Align::Right => cosmic_text::Align::Right,
    }
}

/// Source-over one glyph mask onto the pixmap.
#[allow(clippy::too_many_arguments)]
fn blend(
    pixmap: &mut Pixmap,
    mask: Option<&Mask>,
    x: i32,
    y: i32,
    alpha: &[u8],
    w: i32,
    h: i32,
    color: Color,
) {
    let (pw, ph) = (pixmap.width() as i32, pixmap.height() as i32);
    let mask_data = mask.map(|m| m.data());
    let (mw, mh) = mask.map_or((0, 0), |m| (m.width() as i32, m.height() as i32));
    let pixels = pixmap.pixels_mut();

    for row in 0..h {
        let py = y + row;
        if py < 0 || py >= ph {
            continue;
        }
        for col in 0..w {
            let px = x + col;
            if px < 0 || px >= pw {
                continue;
            }
            let a = alpha[(row * w + col) as usize] as u32 * color.a as u32 / 255;
            if a == 0 {
                continue;
            }
            let a = match mask_data {
                Some(data) if px < mw && py < mh => {
                    let m = data[(py * mw + px) as usize] as u32;
                    a * m / 255
                }
                Some(_) => 0,
                None => a,
            };
            if a == 0 {
                continue;
            }

            let idx = (py * pw + px) as usize;
            let dst = pixels[idx];
            pixels[idx] = over(dst, color, a as u8);
        }
    }
}

/// Source-over for a colour glyph: its pixels are premultiplied RGBA, scaled
/// by the run's alpha and the shape mask.
#[allow(clippy::too_many_arguments)]
fn blend_color(
    pixmap: &mut Pixmap,
    mask: Option<&Mask>,
    x: i32,
    y: i32,
    rgba: &[u8],
    w: i32,
    h: i32,
    alpha: u8,
) {
    let (pw, ph) = (pixmap.width() as i32, pixmap.height() as i32);
    let mask_data = mask.map(|m| m.data());
    let (mw, mh) = mask.map_or((0, 0), |m| (m.width() as i32, m.height() as i32));
    let pixels = pixmap.pixels_mut();

    for row in 0..h {
        let py = y + row;
        if py < 0 || py >= ph {
            continue;
        }
        for col in 0..w {
            let px = x + col;
            if px < 0 || px >= pw {
                continue;
            }
            let i = ((row * w + col) * 4) as usize;
            let cov = match mask_data {
                Some(data) if px < mw && py < mh => {
                    alpha as u32 * data[(py * mw + px) as usize] as u32 / 255
                }
                Some(_) => 0,
                None => alpha as u32,
            };
            if cov == 0 {
                continue;
            }
            let idx = (py * pw + px) as usize;
            let dst = pixels[idx];
            let a = rgba[i + 3] as u32 * cov / 255;
            let inv = 255 - a;
            let mix = |src: u8, dst: u8| {
                ((src as u32 * cov / 255 + dst as u32 * inv / 255).min(255)) as u8
            };
            pixels[idx] = PremultipliedColorU8::from_rgba(
                mix(rgba[i], dst.red()),
                mix(rgba[i + 1], dst.green()),
                mix(rgba[i + 2], dst.blue()),
                mix(rgba[i + 3], dst.alpha()),
            )
            .unwrap_or(dst);
        }
    }
}

/// Source-over in integer arithmetic: this runs once per covered pixel of
/// every glyph, and the float version cost several times more.
fn over(dst: PremultipliedColorU8, color: Color, cov: u8) -> PremultipliedColorU8 {
    let a = cov as u32;
    let inv = 255 - a;
    let mix = |src: u8, dst: u8| ((src as u32 * a + dst as u32 * inv) / 255) as u8;

    PremultipliedColorU8::from_rgba(
        mix(color.r, dst.red()),
        mix(color.g, dst.green()),
        mix(color.b, dst.blue()),
        mix(255, dst.alpha()),
    )
    .unwrap_or(dst)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_colour_glyph_paints_its_own_pixels() {
        let mut pixmap = Pixmap::new(2, 1).unwrap();
        // An opaque red emoji pixel at full coverage turns the pixel red.
        let red = [200u8, 0, 0, 255];
        blend_color(&mut pixmap, None, 0, 0, &red, 1, 1, 255);
        let p = pixmap.pixels()[0];
        assert_eq!((p.red(), p.green(), p.blue(), p.alpha()), (200, 0, 0, 255));
        // Half the run's alpha leaves half the background (black) showing.
        blend_color(&mut pixmap, None, 1, 0, &red, 1, 1, 128);
        let p = pixmap.pixels()[1];
        assert!(p.red() > 90 && p.red() < 110, "red {}", p.red());
        assert_eq!(p.alpha(), 128);
    }

    #[test]
    fn measuring_gives_a_sensible_box() {
        let mut t = Text::new();
        let style = TextStyle::new(16.0);
        let (w, h) = t.measure("12:34", &style, 200.0);
        assert!(w > 10.0 && w < 200.0, "width {w}");
        assert!(h >= 16.0, "height {h}");
    }

    #[test]
    fn alignment_uses_the_boxes_width() {
        use crate::text::Align;
        let mut t = Text::new();
        let mut left = Vec::new();
        let mut right = Vec::new();
        let mut centre = Vec::new();
        for (align, out) in [
            (Align::Left, &mut left),
            (Align::Center, &mut centre),
            (Align::Right, &mut right),
        ] {
            let mut pm = Pixmap::new(240, 40).unwrap();
            let style = TextStyle::new(14.0).color(Color::WHITE).align(align);
            let run = Run {
                text: "II",
                style: &style,
                origin: Point::new(20.0, 10.0),
                max_w: 200.0,
            };
            t.draw(&mut pm, None, 1.0, &run);
            out.extend(
                pm.pixels()
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| p.alpha() > 128)
                    .map(|(i, _)| i as u32 % 240),
            );
        }
        let min = |v: &Vec<u32>| *v.iter().min().unwrap();
        assert!(min(&left) < 40, "left starts at {}", min(&left));
        assert!(min(&right) > 150, "right starts at {}", min(&right));
        let c = min(&centre);
        assert!((80..=120).contains(&c), "centre starts at {c}");
    }

    #[test]
    fn a_line_too_long_for_its_box_is_cut_with_an_ellipsis() {
        let mut t = Text::new();
        let (w, h) = (200u32, 30u32);
        let mut pm = Pixmap::new(w, h).unwrap();
        let style = TextStyle::new(13.0).color(Color::WHITE);
        let run = Run {
            text: "Isolated Web Content With A Very Long Name",
            style: &style,
            origin: Point::new(4.0, 4.0),
            max_w: 80.0,
        };
        t.draw(&mut pm, None, 1.0, &run);
        let over = pm
            .pixels()
            .iter()
            .enumerate()
            .any(|(i, p)| (i as u32 % w) > 86 && p.alpha() > 10);
        assert!(!over, "ink past the box");
        let last = pm
            .pixels()
            .iter()
            .enumerate()
            .filter(|(_, p)| p.alpha() > 100)
            .map(|(i, _)| i as u32 % w)
            .max()
            .expect("something drawn");
        assert!(last > 60, "ellipsized line fills most of the box: {last}");
    }

    #[test]
    fn a_single_line_is_not_wrapped_at_a_narrow_width() {
        let mut t = Text::new();
        let style = TextStyle::new(14.0);
        let long = "GPU  8% · 47°C · 821 MB / 8.6 GB and some more words";
        let (w, h) = t.measure(long, &style, 40.0);
        assert!(w > 40.0, "natural width kept: {w}");
        assert!(h < 30.0, "one line, not a paragraph: {h}");
    }

    #[test]
    fn wrapping_uses_more_than_one_line() {
        let mut t = Text::new();
        let style = TextStyle::new(14.0).wrap(true);
        let (_, one) = t.measure("Hi", &style, 300.0);
        let (_, many) = t.measure("Hi there, this is a longer line of text", &style, 60.0);
        assert!(many > one, "wrapped {many} vs single {one}");
    }

    #[test]
    fn drawing_puts_ink_on_the_pixmap() {
        let mut t = Text::new();
        let mut pm = Pixmap::new(120, 40).unwrap();
        t.draw(
            &mut pm,
            None,
            1.0,
            &Run {
                text: "12:34",
                style: &TextStyle::new(18.0),
                origin: Point::new(4.0, 4.0),
                max_w: 110.0,
            },
        );
        assert!(pm.pixels().iter().any(|p| p.alpha() > 128));
    }

    #[test]
    fn a_mask_keeps_the_ink_out() {
        let mut t = Text::new();
        let mut pm = Pixmap::new(120, 40).unwrap();
        let mut mask = Mask::new(120, 40).unwrap();
        // Nothing allowed through.
        t.draw(
            &mut pm,
            Some(&mask),
            1.0,
            &Run {
                text: "12:34",
                style: &TextStyle::new(18.0),
                origin: Point::new(4.0, 4.0),
                max_w: 110.0,
            },
        );
        assert!(pm.pixels().iter().all(|p| p.alpha() == 0));

        mask.data_mut().fill(255);
        t.draw(
            &mut pm,
            Some(&mask),
            1.0,
            &Run {
                text: "12:34",
                style: &TextStyle::new(18.0),
                origin: Point::new(4.0, 4.0),
                max_w: 110.0,
            },
        );
        assert!(pm.pixels().iter().any(|p| p.alpha() > 128));
    }
}
