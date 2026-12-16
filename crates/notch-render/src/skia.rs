//! The tiny-skia backend for [`Canvas`].
//!
//! One pixmap, one transform, one optional mask. Everything the UI draws goes
//! through here, in DIPs; the transform folds the output scale in once.
//!
//! Clipping and shape masks share a single mask stack: `clip`, `push_shape_mask`
//! and `push_outline_mask` each push, and `unclip`/`pop_mask` each pop. Pair
//! them in order.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use notch_core::geom::{Color, Point, Rect};
use notch_ui::canvas::{Canvas, Image, Seg, TextStyle};
use notch_ui::look::{self, Look};
use tiny_skia::{
    FillRule, FilterQuality, GradientStop, LineCap, LineJoin, LinearGradient, Mask, Paint, Path,
    PathBuilder, Pattern, Pixmap, SpreadMode, Stroke, Transform,
};

use crate::path;
use crate::text::Text;

/// Where a content layer lands: the body it is clipped to, the scale and drop
/// of the morph, and the group opacity (`app.rs:3898-3903`).
#[derive(Clone, Copy, Debug)]
pub struct LayerFit {
    pub body: Rect,
    pub radius: f32,
    pub shoulder: f32,
    /// A floating island (Pill) clips to a rounded rect, not the notch.
    pub floating: bool,
    pub pivot: Point,
    pub scale: f32,
    pub drop: f32,
    pub opacity: f32,
}

pub struct SkiaCanvas {
    pixmap: Pixmap,
    scale: f32,
    /// The colours pages ask for are mapped through this as they paint
    /// (`look.rs`): Classic paints them as they are, Diorama turns the card
    /// cream by day and indigo at night.
    look: &'static Look,
    transform: Transform,
    /// Group alpha, from [`Canvas::with_alpha`].
    alpha: f32,
    mask: Option<Mask>,
    masks: Vec<Option<Mask>>,
    /// Shared with the content layer, so a second canvas costs no second
    /// font system or shaping cache (the open card's layer used to double
    /// both, ~30 MB and a slower first open).
    text: Rc<RefCell<Text>>,
    /// Converted smooth images (album art) keyed by their bytes, so the
    /// equalizer's ambient frames don't rebuild a pixmap every frame.
    smooth: HashMap<(usize, u32, u32, u64), Rc<Pixmap>>,
}

impl SkiaCanvas {
    /// A canvas of `width`×`height` device pixels at `scale` device pixels per DIP.
    pub fn new(width: u32, height: u32, scale: f32) -> Option<Self> {
        Some(Self {
            pixmap: Pixmap::new(width, height)?,
            scale: scale.max(0.1),
            look: look::classic(),
            transform: Transform::identity(),
            alpha: 1.0,
            mask: None,
            masks: Vec::new(),
            text: Rc::new(RefCell::new(Text::new())),
            smooth: HashMap::new(),
        })
    }

    /// A canvas that shapes text through the same font system and cache.
    pub fn with_text(width: u32, height: u32, scale: f32, text: Rc<RefCell<Text>>) -> Option<Self> {
        Some(Self {
            pixmap: Pixmap::new(width, height)?,
            scale: scale.max(0.1),
            transform: Transform::identity(),
            alpha: 1.0,
            mask: None,
            masks: Vec::new(),
            look: look::classic(),
            text,
            smooth: HashMap::new(),
        })
    }

    /// The font system and shaping cache, for another canvas to share.
    pub fn text_handle(&self) -> Rc<RefCell<Text>> {
        Rc::clone(&self.text)
    }

    pub fn pixmap(&self) -> &Pixmap {
        &self.pixmap
    }

    pub fn into_pixmap(self) -> Pixmap {
        self.pixmap
    }

    /// Wipe the canvas to transparent, ready for a new frame.
    pub fn clear(&mut self) {
        self.pixmap.fill(tiny_skia::Color::TRANSPARENT);
    }

    /// Composite a page rendered at 1:1 in `layer` over the island body,
    /// scaled about `pivot` and dropped by `dy` (DIPs), at `opacity`
    /// (`gfx.rs:2099-2146`): the whole content, text included, moves as one
    /// picture instead of being re-hinted at every scale.
    pub fn draw_layer(&mut self, layer: &Pixmap, fit: &LayerFit) {
        let segs = if fit.floating {
            notch_ui::themes::pill::segments(fit.body, fit.radius)
        } else {
            notch_ui::island::geometry::notch_segments(fit.body, fit.radius, fit.shoulder)
        };
        let Some(path) = path::build(&segs) else {
            return;
        };
        let k = fit.scale;
        // Layer pixel u → DIP: k·u + (1−k)·pivot + k·body (+ drop). The path
        // transform applies the output scale afterwards.
        let ox = (1.0 - k) * fit.pivot.x + k * fit.body.x;
        let oy = (1.0 - k) * fit.pivot.y + k * fit.body.y + fit.drop;
        let shader = Pattern::new(
            layer.as_ref(),
            SpreadMode::Pad,
            FilterQuality::Bilinear,
            fit.opacity,
            Transform::from_row(k, 0.0, 0.0, k, ox, oy),
        );
        let paint = Paint {
            shader,
            anti_alias: true,
            ..Paint::default()
        };
        self.pixmap.fill_path(
            &path,
            &paint,
            FillRule::Winding,
            self.t(),
            self.mask.as_ref(),
        );
    }

    /// The DIP→device transform in force.
    fn t(&self) -> Transform {
        self.transform
            .post_concat(Transform::from_scale(self.scale, self.scale))
    }

    fn fill(&mut self, path: &Path, c: Color) {
        let t = self.t();
        let paint = self.solid(c);
        self.pixmap
            .fill_path(path, &paint, FillRule::Winding, t, self.mask.as_ref());
    }

    fn stroke(&mut self, path: &Path, c: Color, width: f32) {
        let t = self.t();
        let paint = self.solid(c);
        let stroke = Stroke {
            width: width.max(0.0),
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        self.pixmap
            .stroke_path(path, &paint, &stroke, t, self.mask.as_ref());
    }

    /// Intersect the current mask with `path` (or start one).
    fn push_path_mask(&mut self, path: &Path) {
        let t = self.t();
        match self.mask.as_mut() {
            Some(m) => m.intersect_path(path, FillRule::Winding, true, t),
            None => {
                let (w, h) = (self.pixmap.width(), self.pixmap.height());
                if let Some(mut m) = Mask::new(w, h) {
                    m.fill_path(path, FillRule::Winding, true, t);
                    self.mask = Some(m);
                }
            }
        }
    }

    fn restore_mask(&mut self) {
        self.mask = self.masks.pop().flatten();
    }

    fn text_origin(&self, r: Rect) -> (Point, f32) {
        let t = self.t();
        let mut p = tiny_skia::Point::from_xy(r.x, r.y);
        t.map_point(&mut p);
        (Point::new(p.x, p.y), t.get_scale().0)
    }
}

impl Canvas for SkiaCanvas {
    fn scale(&self) -> f32 {
        self.scale
    }

    fn fill_rect(&mut self, r: Rect, c: Color) {
        if let Some(rect) = tiny_skia::Rect::from_xywh(r.x, r.y, r.w.max(0.0), r.h.max(0.0)) {
            let mut b = PathBuilder::new();
            b.push_rect(rect);
            if let Some(p) = b.finish() {
                self.fill(&p, c);
            }
        }
    }

    fn fill_rrect(&mut self, r: Rect, radius: f32, c: Color) {
        if let Some(p) = path::rrect(r, radius) {
            self.fill(&p, c);
        }
    }

    fn stroke_rrect(&mut self, r: Rect, radius: f32, c: Color, width: f32) {
        if let Some(p) = path::rrect(r, radius) {
            self.stroke(&p, c, width);
        }
    }

    fn fill_circle(&mut self, c: Point, radius: f32, color: Color) {
        let mut b = PathBuilder::new();
        b.push_circle(c.x, c.y, radius.max(0.0));
        if let Some(p) = b.finish() {
            self.fill(&p, color);
        }
    }

    fn stroke_circle(&mut self, c: Point, radius: f32, color: Color, width: f32) {
        let mut b = PathBuilder::new();
        b.push_circle(c.x, c.y, radius.max(0.0));
        if let Some(p) = b.finish() {
            self.stroke(&p, color, width);
        }
    }

    fn line(&mut self, a: Point, b: Point, c: Color, width: f32) {
        let mut pb = PathBuilder::new();
        pb.move_to(a.x, a.y);
        pb.line_to(b.x, b.y);
        if let Some(p) = pb.finish() {
            self.stroke(&p, c, width);
        }
    }

    fn arc(&mut self, c: Point, radius: f32, start: f32, sweep: f32, color: Color, width: f32) {
        let cubics = path::circle_arc(c, radius, start, sweep);
        if cubics.is_empty() {
            return;
        }
        let begin = start * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
        let mut b = PathBuilder::new();
        b.move_to(c.x + radius * begin.cos(), c.y + radius * begin.sin());
        for (d0, d1, end) in cubics {
            b.cubic_to(d0.x, d0.y, d1.x, d1.y, end.x, end.y);
        }
        if let Some(p) = b.finish() {
            self.stroke(&p, color, width);
        }
    }

    fn ring(
        &mut self,
        c: Point,
        radius: f32,
        width: f32,
        progress: f32,
        track: Color,
        fill: Color,
    ) {
        self.stroke_circle(c, radius, track, width);
        let sweep = progress.clamp(0.0, 1.0);
        if sweep > 0.0 {
            self.arc(c, radius, 0.0, sweep, fill, width);
        }
    }

    fn path(&mut self, segs: &[Seg], fill: Option<Color>, stroke: Option<(Color, f32)>) {
        let Some(p) = path::build(segs) else { return };
        if let Some(c) = fill {
            self.fill(&p, c);
        }
        if let Some((c, w)) = stroke {
            self.stroke(&p, c, w);
        }
    }

    fn fill_path(&mut self, segs: &[Seg], c: Color) {
        if let Some(p) = path::build(segs) {
            self.fill(&p, c);
        }
    }

    fn fill_path_stops(&mut self, segs: &[Seg], y0: f32, y1: f32, stops: &[(f32, Color)]) {
        let Some(p) = path::build(segs) else { return };
        let stops: Vec<GradientStop> = stops
            .iter()
            .map(|&(at, c)| {
                let c = self.look.paint(c);
                let a = (c.a as f32 * self.alpha) as u8;
                GradientStop::new(at.clamp(0.0, 1.0), skia_color(c.with_alpha(a)))
            })
            .collect();
        let x = p.bounds().left();
        // The gradient is in the path's own space (DIPs): tiny-skia transforms
        // a paint's shader by the same transform it gives the path, so passing
        // the device transform here would scale it twice.
        let Some(shader) = LinearGradient::new(
            tiny_skia::Point::from_xy(x, y0),
            tiny_skia::Point::from_xy(x, y1),
            stops,
            SpreadMode::Pad,
            Transform::identity(),
        ) else {
            return;
        };
        let paint = Paint {
            shader,
            anti_alias: true,
            ..Paint::default()
        };
        self.pixmap
            .fill_path(&p, &paint, FillRule::Winding, self.t(), self.mask.as_ref());
    }

    fn push_shape_mask(&mut self, body: Rect, radius: f32, shoulder: f32) {
        let segs = notch_ui::island::geometry::notch_segments(body, radius, shoulder);
        if let Some(p) = path::build(&segs) {
            self.masks.push(self.mask.clone());
            self.push_path_mask(&p);
        }
    }

    fn push_outline_mask(&mut self, segs: &[Seg]) {
        if let Some(p) = path::build(segs) {
            self.masks.push(self.mask.take());
            self.push_path_mask(&p);
        }
    }

    fn pop_mask(&mut self) {
        self.restore_mask();
    }

    fn clip(&mut self, r: Rect) {
        if let Some(p) = path::rrect(r, 0.0) {
            self.masks.push(self.mask.clone());
            self.push_path_mask(&p);
        }
    }

    fn unclip(&mut self) {
        self.restore_mask();
    }

    fn translate(&mut self, dx: f32, dy: f32) {
        self.transform = self.transform.pre_translate(dx, dy);
    }

    fn reset_transform(&mut self) {
        self.transform = Transform::identity();
    }

    fn scale_about(&mut self, p: Point, s: f32) {
        self.transform = self
            .transform
            .pre_translate(p.x, p.y)
            .pre_scale(s, s)
            .pre_translate(-p.x, -p.y);
    }

    fn look(&self) -> &'static Look {
        self.look
    }

    fn set_look(&mut self, look: &'static Look) {
        self.look = look;
    }

    fn with_look(&mut self, look: &'static Look, f: impl FnOnce(&mut Self)) {
        let prev = self.look;
        self.look = look;
        f(self);
        self.look = prev;
    }

    fn text(&mut self, s: &str, r: Rect, style: &TextStyle) {
        let (mut origin, scale) = self.text_origin(r);
        if style.vcenter {
            // The reference centres every run in its box by default
            // (`gfx.rs:1489`); a run taller than the box keeps its top.
            let (_, height) = self.text.borrow_mut().measure(s, style, r.w);
            origin.y += ((r.h - height) * 0.5 * scale).max(0.0);
        }
        let mut style = *style;
        style.color = self.look.paint_text(style.color);
        style.color.a = (style.color.a as f32 * self.alpha) as u8;
        let run = crate::text::Run {
            text: s,
            style: &style,
            origin,
            max_w: r.w,
        };
        self.text
            .borrow_mut()
            .draw(&mut self.pixmap, self.mask.as_ref(), scale, &run);
    }

    fn measure(&mut self, s: &str, style: &TextStyle, max_w: f32) -> (f32, f32) {
        self.text.borrow_mut().measure(s, style, max_w)
    }

    fn image_smooth(&mut self, img: &Image<'_>, r: Rect) {
        blit_image_cached(self, img, r);
    }

    fn image(&mut self, img: &Image<'_>, r: Rect) {
        blit_image(self, img, r, FilterQuality::Nearest);
    }

    fn with_alpha(&mut self, a: f32, f: impl FnOnce(&mut Self)) {
        let prev = self.alpha;
        self.alpha = (prev * a.clamp(0.0, 1.0)).clamp(0.0, 1.0);
        f(self);
        self.alpha = prev;
    }
}

fn blit_image(c: &mut SkiaCanvas, img: &Image<'_>, r: Rect, quality: FilterQuality) {
    if img.w == 0 || img.h == 0 || r.w <= 0.0 || r.h <= 0.0 {
        return;
    }
    let Some(mut pixmap) = Pixmap::new(img.w, img.h) else {
        return;
    };
    // tiny-skia wants premultiplied pixels; the picture is straight RGBA.
    for (dst, src) in pixmap.pixels_mut().iter_mut().zip(img.rgba.chunks_exact(4)) {
        let a = src[3] as u32;
        let pm = |v: u8| (v as u32 * a / 255) as u8;
        *dst =
            tiny_skia::PremultipliedColorU8::from_rgba(pm(src[0]), pm(src[1]), pm(src[2]), src[3])
                .unwrap_or(tiny_skia::PremultipliedColorU8::TRANSPARENT);
    }

    // Image pixels -> DIPs; the path transform applies the output scale.
    let kx = r.w / img.w as f32;
    let ky = r.h / img.h as f32;
    let shader = Pattern::new(
        pixmap.as_ref(),
        SpreadMode::Pad,
        quality,
        c.alpha,
        Transform::from_row(kx, 0.0, 0.0, ky, r.x, r.y),
    );
    let paint = Paint {
        shader,
        ..Paint::default()
    };
    let mut b = PathBuilder::new();
    if let Some(rect) = tiny_skia::Rect::from_xywh(r.x, r.y, r.w, r.h) {
        b.push_rect(rect);
    } else {
        return;
    }
    let Some(path) = b.finish() else { return };
    c.pixmap
        .fill_path(&path, &paint, FillRule::Winding, c.t(), c.mask.as_ref());
}

fn skia_color(c: Color) -> tiny_skia::Color {
    tiny_skia::Color::from_rgba8(c.r, c.g, c.b, c.a)
}

/// A solid paint with the group alpha folded in.
impl SkiaCanvas {
    fn solid(&self, c: Color) -> Paint<'static> {
        let c = self.look.paint(c);
        let mut p = Paint::default();
        p.set_color(skia_color(c.with_alpha((c.a as f32 * self.alpha) as u8)));
        p.anti_alias = true;
        p
    }
}

fn image_key(img: &Image<'_>) -> (usize, u32, u32, u64) {
    let n = img.rgba.len();
    let mut sum = n as u64;
    for i in [0, 1, n / 2, n.saturating_sub(2), n.saturating_sub(1)] {
        if let Some(byte) = img.rgba.get(i) {
            sum = sum.wrapping_mul(31).wrapping_add(u64::from(*byte));
        }
    }
    (img.rgba.as_ptr() as usize, img.w, img.h, sum)
}

fn premultiplied(img: &Image<'_>) -> Option<Pixmap> {
    let mut pixmap = Pixmap::new(img.w, img.h)?;
    for (dst, src) in pixmap.pixels_mut().iter_mut().zip(img.rgba.chunks_exact(4)) {
        let a = src[3] as u32;
        let pm = |v: u8| (v as u32 * a / 255) as u8;
        *dst =
            tiny_skia::PremultipliedColorU8::from_rgba(pm(src[0]), pm(src[1]), pm(src[2]), src[3])
                .unwrap_or(tiny_skia::PremultipliedColorU8::TRANSPARENT);
    }
    Some(pixmap)
}

fn blit_pixmap(c: &mut SkiaCanvas, pixmap: &Pixmap, r: Rect, quality: FilterQuality) {
    if r.w <= 0.0 || r.h <= 0.0 {
        return;
    }
    let kx = r.w / pixmap.width() as f32;
    let ky = r.h / pixmap.height() as f32;
    let shader = Pattern::new(
        pixmap.as_ref(),
        SpreadMode::Pad,
        quality,
        c.alpha,
        Transform::from_row(kx, 0.0, 0.0, ky, r.x, r.y),
    );
    let paint = Paint {
        shader,
        ..Paint::default()
    };
    let mut b = PathBuilder::new();
    if let Some(rect) = tiny_skia::Rect::from_xywh(r.x, r.y, r.w, r.h) {
        b.push_rect(rect);
    } else {
        return;
    }
    let Some(path) = b.finish() else { return };
    c.pixmap
        .fill_path(&path, &paint, FillRule::Winding, c.t(), c.mask.as_ref());
}

fn blit_image_cached(c: &mut SkiaCanvas, img: &Image<'_>, r: Rect) {
    let key = image_key(img);
    if let Some(pixmap) = c.smooth.get(&key).cloned() {
        blit_pixmap(c, &pixmap, r, FilterQuality::Bilinear);
        return;
    }
    let Some(pixmap) = premultiplied(img) else {
        return;
    };
    let pixmap = Rc::new(pixmap);
    blit_pixmap(c, &pixmap, r, FilterQuality::Bilinear);
    if c.smooth.len() > 8 {
        c.smooth.clear();
    }
    c.smooth.insert(key, pixmap);
}

#[cfg(test)]
mod shadow_tests {
    use super::*;
    use notch_core::geom::Rect;
    use notch_ui::themes::Theme;

    #[test]
    fn a_floating_body_shadow_stays_close_to_its_body() {
        for (w, h, r) in [(240.0f32, 32.0f32, 16.0f32), (620.0, 322.0, 40.0)] {
            let (cw, ch) = ((w + 120.0) as u32, (h + 160.0) as u32);
            let mut c = SkiaCanvas::new(cw, ch, 1.0).unwrap();
            c.set_look(notch_ui::look::of(Theme::Pill, false));
            c.clear();
            notch_ui::themes::pill::draw_body(&mut c, Rect::new(60.0, 40.0, w, h), r, true, 1.0);
            let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0u32, 0u32);
            for (i, p) in c.pixmap().pixels().iter().enumerate() {
                if p.alpha() > 0 {
                    let x = i as u32 % cw;
                    let y = i as u32 / cw;
                    x0 = x0.min(x);
                    y0 = y0.min(y);
                    x1 = x1.max(x);
                    y1 = y1.max(y);
                }
            }
            assert!(x0 >= 60 - 16, "{w}x{h}: left {x0}");
            assert!(x1 <= (60.0 + w + 16.0) as u32, "{w}x{h}: right {x1}");
            assert!(y0 >= 40 - 16, "{w}x{h}: top {y0}");
            assert!(y1 <= (40.0 + h + 4.0 + 15.0) as u32, "{w}x{h}: bottom {y1}");
        }
    }
}
