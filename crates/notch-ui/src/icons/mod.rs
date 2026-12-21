//! Vector icons, drawn from the reference's own SVG path data on a 24×24
//! grid (`poni/src/icons.rs`, MIT; see THIRD-PARTY-NOTICES.md).
//!
//! Stroked parts use a 2-unit round-capped stroke, filled parts are solid.
//! Only the icons this build shows are carried: the header's gear and gauge,
//! the process list's app mark, and the Advanced row's open mark.

use notch_core::geom::{Color, Point, Rect};

use crate::canvas::{Canvas, Seg};

pub mod svgpath;

/// The reference's stroke width in the 24-unit box.
const STROKE: f32 = 2.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    /// The header's Settings button.
    Gear,
    /// The System tab: a dial with its needle.
    Gauge,
    /// The Tray tab: four tiles.
    Grid,
    /// The Downloads tab: an arrow into a tray.
    Download,
    /// An app whose own icon isn't known.
    App,
    /// Advanced settings: a window opening.
    Open,
    /// The status bar: a speaker with all its waves.
    Volume,
    /// The status bar: a speaker with one wave.
    VolumeLow,
    /// The status bar: a speaker, crossed.
    VolumeMute,
    /// Charging: a bolt.
    Bolt,
    /// A battery outline (the low-battery pop-up).
    Battery,
    /// The player sent no album art.
    Music,
    /// Transport: play.
    Play,
    /// Transport: pause.
    Pause,
    /// Transport: next track.
    Next,
    /// Transport: previous track.
    Prev,
    /// Bluetooth gear that isn't audio (the Bluetooth pop-up).
    Bluetooth,
    /// A headset or earbuds (the Bluetooth pop-up).
    Headphones,
    /// A notification (the notice's disc).
    Bell,
    /// The Focus tab: a stopwatch.
    Timer,
    /// Focus: start the phase over.
    Reset,
    /// The Tasks tab: a checklist.
    ListChecks,
    /// Tasks: a checkmark.
    Check,
    /// Prayer times: a crescent moon.
    Moon,
    /// Markets: a closing line.
    Chart,
}

struct Part {
    d: &'static str,
    fill: bool,
}

const fn s(d: &'static str) -> Part {
    Part { d, fill: false }
}

const fn f(d: &'static str) -> Part {
    Part { d, fill: true }
}

macro_rules! p {
    ($($part:expr),* $(,)?) => {{
        const PARTS: &[Part] = &[$($part),*];
        PARTS
    }};
}

/// The speaker every volume mark starts from (`icons.rs:172`).
const SPEAKER: &str = "M4 9.5h3l4.5-4v13L7 14.5H4z";

/// The icon's parts, exactly as the reference draws them (`icons.rs:269-330`).
fn parts(icon: Icon) -> &'static [Part] {
    match icon {
        Icon::Gear => p![
            s("M10.25 5.22L10.43 2.63A9.5 9.5 0 0 1 13.57 2.63L13.75 5.22A7 7 0 0 1 15.55 5.97L17.52 4.27A9.5 9.5 0 0 1 19.73 6.48L18.03 8.45A7 7 0 0 1 18.78 10.25L21.37 10.43A9.5 9.5 0 0 1 21.37 13.57L18.78 13.75A7 7 0 0 1 18.03 15.55L19.73 17.52A9.5 9.5 0 0 1 17.52 19.73L15.55 18.03A7 7 0 0 1 13.75 18.78L13.57 21.37A9.5 9.5 0 0 1 10.43 21.37L10.25 18.78A7 7 0 0 1 8.45 18.03L6.48 19.73A9.5 9.5 0 0 1 4.27 17.52L5.97 15.55A7 7 0 0 1 5.22 13.75L2.63 13.57A9.5 9.5 0 0 1 2.63 10.43L5.22 10.25A7 7 0 0 1 5.97 8.45L4.27 6.48A9.5 9.5 0 0 1 6.48 4.27L8.45 5.97A7 7 0 0 1 10.25 5.22Z"),
            s("M9 12a3 3 0 1 0 6 0a3 3 0 1 0-6 0"),
        ],
        Icon::Moon => p![s("M19.77 13.9A8 8 0 1 1 10.1 4.23A7 7 0 0 0 19.77 13.9Z")],
        Icon::Chart => p![
            s("M4 17l5-5 4 3 7-8"),
            s("M4 20h16"),
        ],
        Icon::Gauge => p![
            s("M4.6 18.5A8.5 8.5 0 1 1 19.4 18.5"),
            s("M12 14.5l3.8-4.3"),
            f("M10.6 14.5a1.4 1.4 0 1 0 2.8 0a1.4 1.4 0 1 0-2.8 0"),
        ],
        Icon::Grid => p![
            f("M4 4h7v7H4zM13 4h7v7h-7zM4 13h7v7H4zM13 13h7v7h-7z"),
        ],
        Icon::Download => p![
            s("M12 3v12"),
            s("M7 10l5 5 5-5"),
            s("M5 20h14"),
        ],
        Icon::App => p![
            s("M6.5 4h11A2.5 2.5 0 0 1 20 6.5v11a2.5 2.5 0 0 1-2.5 2.5h-11A2.5 2.5 0 0 1 4 17.5v-11A2.5 2.5 0 0 1 6.5 4z"),
            s("M4 8.5h16"),
        ],
        Icon::Open => p![
            s("M14 4h6v6"),
            s("M20 4l-9 9"),
            s("M18 14v4.5a1.5 1.5 0 0 1-1.5 1.5h-11A1.5 1.5 0 0 1 4 18.5v-11A1.5 1.5 0 0 1 5.5 6H10"),
        ],
        Icon::Volume => p![
            s(SPEAKER),
            s("M15 9a4 4 0 0 1 0 6"),
            s("M17.8 6.5a7.5 7.5 0 0 1 0 11"),
        ],
        Icon::VolumeLow => p![s(SPEAKER), s("M15 9a4 4 0 0 1 0 6")],
        Icon::VolumeMute => p![
            s(SPEAKER),
            s("M16 9.5l5 5"),
            s("M21 9.5l-5 5"),
        ],
        Icon::Bolt => p![f("M13.4 2.5L5 13.6h6.2l-1.3 7.9L19 10.4h-6.3z")],
        Icon::Battery => p![
            s("M4.5 7h12A1.5 1.5 0 0 1 18 8.5v7a1.5 1.5 0 0 1-1.5 1.5h-12A1.5 1.5 0 0 1 3 15.5v-7A1.5 1.5 0 0 1 4.5 7z"),
            s("M21 10.5v3"),
        ],
        Icon::Bluetooth => p![s("M7 7.5l10 9L12 21V3l5 4.5-10 9")],
        Icon::Headphones => p![
            s("M4 18v-5a8 8 0 0 1 16 0v5"),
            s("M4 15.5A1.5 1.5 0 0 1 5.5 14H7a1 1 0 0 1 1 1v4.5a1 1 0 0 1-1 1H5.5A1.5 1.5 0 0 1 4 19z"),
            s("M20 15.5a1.5 1.5 0 0 0-1.5-1.5H17a1 1 0 0 0-1 1v4.5a1 1 0 0 0 1 1h1.5A1.5 1.5 0 0 0 20 19z"),
        ],
        Icon::Music => p![
            s("M9 18V5.5l11-2V16"),
            s("M3 18a3 3 0 1 0 6 0a3 3 0 1 0-6 0"),
            s("M14 16a3 3 0 1 0 6 0a3 3 0 1 0-6 0"),
        ],
        Icon::Play => p![f(
            "M8 5.6v12.8a1.1 1.1 0 0 0 1.7.93l10-6.4a1.1 1.1 0 0 0 0-1.86l-10-6.4A1.1 1.1 0 0 0 8 5.6z"
        )],
        Icon::Pause => p![
            f("M7.2 5h1.6a1.2 1.2 0 0 1 1.2 1.2v11.6a1.2 1.2 0 0 1-1.2 1.2H7.2A1.2 1.2 0 0 1 6 17.8V6.2A1.2 1.2 0 0 1 7.2 5z"),
            f("M15.2 5h1.6a1.2 1.2 0 0 1 1.2 1.2v11.6a1.2 1.2 0 0 1-1.2 1.2h-1.6a1.2 1.2 0 0 1-1.2-1.2V6.2A1.2 1.2 0 0 1 15.2 5z"),
        ],
        Icon::Next => p![
            f("M4.5 6.3v11.4a.9.9 0 0 0 1.4.74l8.3-5.7a.9.9 0 0 0 0-1.48L5.9 5.56a.9.9 0 0 0-1.4.74z"),
            f("M17 5.5h1.6a.9.9 0 0 1 .9.9v11.2a.9.9 0 0 1-.9.9H17a.9.9 0 0 1-.9-.9V6.4a.9.9 0 0 1 .9-.9z"),
        ],
        Icon::Prev => p![
            f("M19.5 6.3v11.4a.9.9 0 0 1-1.4.74l-8.3-5.7a.9.9 0 0 1 0-1.48l8.3-5.7a.9.9 0 0 1 1.4.74z"),
            f("M5.4 5.5H7a.9.9 0 0 1 .9.9v11.2a.9.9 0 0 1-.9.9H5.4a.9.9 0 0 1-.9-.9V6.4a.9.9 0 0 1 .9-.9z"),
        ],
        Icon::Timer => p![
            s("M4 13a8 8 0 1 0 16 0a8 8 0 1 0-16 0"),
            s("M12 9v4l2.5 2.5"),
            s("M10 2.5h4"),
            s("M19 5.5l1.5 1.5"),
        ],
        Icon::ListChecks => p![
            s("M11 6h9"),
            s("M11 12h9"),
            s("M11 18h9"),
            s("M3.5 6l1.6 1.6L8 4.7"),
            s("M3.5 12l1.6 1.6L8 10.7"),
            s("M4 18h3"),
        ],
        Icon::Check => p![s("M5 12.5l4.5 4.5L19 7.5")],
        Icon::Reset => p![
            s("M4 12a8 8 0 1 0 2.4-5.7"),
            s("M4 4v4.5h4.5"),
        ],
        Icon::Bell => p![
            s("M6 11a6 6 0 0 1 12 0v4.2l1.6 2.3H4.4L6 15.2z"),
            s("M10 20.3a2.2 2.2 0 0 0 4 0"),
        ],
    }
}

/// Draw `icon` centred in `r` (its 24-unit box scaled to fit), in `color`.
///
/// Icons assume no outer canvas transform: pages and layers draw at identity,
/// and the transform is reset here.
pub fn draw(c: &mut impl Canvas, icon: Icon, r: Rect, color: Color) {
    let scale = r.w.min(r.h) / 24.0;
    if scale <= 0.0 {
        return;
    }
    let ox = r.x + (r.w - 24.0 * scale) / 2.0;
    let oy = r.y + (r.h - 24.0 * scale) / 2.0;
    c.translate(ox, oy);
    c.scale_about(Point::new(0.0, 0.0), scale);
    for part in parts(icon) {
        let Ok(parsed) = svgpath::parse(part.d) else {
            continue;
        };
        let segs = to_canvas(&parsed);
        if part.fill {
            c.path(&segs, Some(color), None);
        } else {
            c.path(&segs, None, Some((color, STROKE)));
        }
    }
    c.reset_transform();
}

/// The reference parser's segments in the canvas's own vocabulary
/// (quadratics become cubics; arcs take radians).
fn to_canvas(segs: &[svgpath::Seg]) -> Vec<Seg> {
    let mut out = Vec::with_capacity(segs.len());
    let mut at = Point::new(0.0, 0.0);
    let mut start = at;
    for seg in segs {
        match *seg {
            svgpath::Seg::MoveTo(x, y) => {
                at = Point::new(x, y);
                start = at;
                out.push(Seg::MoveTo(at));
            }
            svgpath::Seg::LineTo(x, y) => {
                at = Point::new(x, y);
                out.push(Seg::LineTo(at));
            }
            svgpath::Seg::CubicTo(x1, y1, x2, y2, x, y) => {
                at = Point::new(x, y);
                out.push(Seg::CubicTo(Point::new(x1, y1), Point::new(x2, y2), at));
            }
            svgpath::Seg::QuadTo(qx, qy, x, y) => {
                let q = Point::new(qx, qy);
                let p = Point::new(x, y);
                let c1 = Point::new(
                    at.x + 2.0 / 3.0 * (q.x - at.x),
                    at.y + 2.0 / 3.0 * (q.y - at.y),
                );
                let c2 = Point::new(p.x + 2.0 / 3.0 * (q.x - p.x), p.y + 2.0 / 3.0 * (q.y - p.y));
                at = p;
                out.push(Seg::CubicTo(c1, c2, p));
            }
            svgpath::Seg::ArcTo(rx, ry, rotation, large, sweep, x, y) => {
                at = Point::new(x, y);
                out.push(Seg::ArcTo {
                    rx,
                    ry,
                    rotation: rotation.to_radians(),
                    large,
                    sweep,
                    to: at,
                });
            }
            svgpath::Seg::Close => {
                at = start;
                out.push(Seg::Close);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_part_parses() {
        for icon in [
            Icon::Gear,
            Icon::Gauge,
            Icon::App,
            Icon::Open,
            Icon::Volume,
            Icon::VolumeLow,
            Icon::VolumeMute,
            Icon::Bolt,
            Icon::Battery,
            Icon::Music,
            Icon::Play,
            Icon::Pause,
            Icon::Next,
            Icon::Prev,
            Icon::Bell,
        ] {
            for part in parts(icon) {
                svgpath::parse(part.d).unwrap_or_else(|e| panic!("{icon:?}: {e:?}"));
            }
        }
    }

    #[test]
    fn a_simple_path_becomes_canvas_segments() {
        let parsed = svgpath::parse("M0 0L24 24Z").unwrap();
        let segs = to_canvas(&parsed);
        assert!(matches!(segs[0], Seg::MoveTo(p) if p.x == 0.0 && p.y == 0.0));
        assert!(matches!(segs[1], Seg::LineTo(p) if p.x == 24.0));
        assert!(matches!(segs[2], Seg::Close));
    }

    #[test]
    fn quads_become_cubics() {
        let parsed = svgpath::parse("M0 0Q12 12 24 0").unwrap();
        let segs = to_canvas(&parsed);
        assert!(matches!(segs[1], Seg::CubicTo(..)));
    }
}
