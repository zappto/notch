//! How the island paints in each theme: its ground, its ink and its accents
//! (`poni-core/src/look.rs`, MIT; see THIRD-PARTY-NOTICES.md).
//!
//! Pages draw in one vocabulary, Classic's: a black ground, white content at
//! some opacity, and a few accents. A [`Look`] maps that vocabulary onto its
//! own colours as the canvas paints, so every page follows the theme without
//! knowing about it.
//!
//! * Greys (white, black and everything between, at any opacity) are read as
//!   "white at that brightness over the black island" and repainted between
//!   the look's ground and ink.
//! * The palette's accents swap for the look's own, with a deeper shade for
//!   text so small coloured labels stay readable on a light ground.
//! * Anything else (album-art colours, the Diorama picture) is left alone.
//!
//! Diorama has two looks, a day and a night: cream paper with slate ink while
//! the sun is up, the night sky's indigo with cream ink and the lit window's
//! gold once it sets, so the whole island turns with the picture in its
//! resting pill.

use notch_core::geom::{palette, Color};

use crate::themes::Theme;

/// An accent and what a look paints instead: `fill` for shapes, `text` for
/// coloured text and icons.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Swap {
    pub from: Color,
    pub fill: Color,
    pub text: Color,
}

/// The raised frame the Diorama theme sets its ground in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    /// Its face, where the light neither catches it nor turns away.
    pub face: Color,
    /// Toward the light (its top) and away from it (its bottom).
    pub lit: Color,
    pub unlit: Color,
    /// What its shadow on the pane darkens toward.
    pub shade: Color,
    /// The island's drop shadow: black by day, the window's warm glow at
    /// night.
    pub shadow: Color,
}

#[derive(Debug, PartialEq)]
pub struct Look {
    /// The island's fill: what Classic paints black.
    pub ground: Color,
    /// Content: what Classic paints white.
    pub ink: Color,
    /// The theme's own accent; `None` keeps the classic blue.
    pub accent: Option<Color>,
    /// The hairline around the island.
    pub border: Color,
    /// Light ground with dark content.
    pub light: bool,
    /// A raised frame round the ground, as the Diorama picture has.
    pub frame: Option<Frame>,
    swaps: &'static [Swap],
}

/// Glass: the reference's dark glass (`GLASS_DARK`), a translucent ground.
pub const GLASS: Look = Look {
    ground: crate::themes::glass::GROUND,
    ink: Color::WHITE,
    accent: None,
    border: crate::themes::glass::RIM,
    light: false,
    frame: None,
    swaps: &[],
};

pub const CLASSIC: Look = Look {
    ground: Color::BLACK,
    ink: Color::WHITE,
    accent: None,
    border: palette::BORDER,
    light: false,
    frame: None,
    swaps: &[],
};

/// Pill paints exactly as Classic does, in a floating capsule.
pub const PILL: Look = Look {
    ground: Color::BLACK,
    ink: Color::WHITE,
    accent: None,
    border: Color::rgba(255, 255, 255, 26),
    light: false,
    frame: None,
    swaps: &[],
};

/// The Diorama theme's own accent: the roof's indigo.
pub const DIORAMA_ACCENT: Color = Color::rgb(0x4C, 0x58, 0xA8);
/// The lit window's gold.
const WINDOW_LIGHT: Color = Color::rgb(0xFF, 0xD7, 0x6A);
const WINDOW_GLOW: Color = Color::rgb(0xE9, 0xAE, 0x3A);

/// Diorama by day: the picture's cream frame round a pane of paper a little
/// lighter than it, slate ink, the roof's indigo for its accent, and the
/// place's own colours for the palette's.
pub const DIORAMA_DAY: Look = Look {
    ground: Color::rgb(0xF8, 0xF3, 0xE7),
    ink: Color::rgb(0x14, 0x17, 0x3A),
    accent: Some(DIORAMA_ACCENT),
    border: Color::rgba(0xBF, 0xB4, 0x9C, 128),
    light: true,
    frame: Some(Frame {
        face: Color::rgb(0xEF, 0xE9, 0xDB),
        lit: Color::WHITE,
        unlit: Color::rgb(0xBF, 0xB4, 0x9C),
        shade: Color::rgb(0x10, 0x14, 0x2E),
        shadow: Color::BLACK,
    }),
    swaps: &[
        Swap {
            from: DIORAMA_ACCENT,
            fill: DIORAMA_ACCENT,
            text: Color::rgb(0x3B, 0x42, 0x74),
        },
        Swap {
            from: palette::GREEN,
            fill: Color::rgb(0x6F, 0x90, 0x48),
            text: Color::rgb(0x4A, 0x6A, 0x30),
        },
        Swap {
            from: palette::ORANGE,
            fill: Color::rgb(0xE9, 0x8B, 0x2E),
            text: Color::rgb(0x9E, 0x54, 0x18),
        },
        Swap {
            from: palette::YELLOW,
            fill: Color::rgb(0xF2, 0xC2, 0x4F),
            text: Color::rgb(0x86, 0x60, 0x0E),
        },
        Swap {
            from: palette::BLUE,
            fill: Color::rgb(0x55, 0x77, 0xC8),
            text: Color::rgb(0x34, 0x50, 0x9E),
        },
        Swap {
            from: palette::RED,
            fill: Color::rgb(0xD9, 0x58, 0x4A),
            text: Color::rgb(0xB0, 0x39, 0x2D),
        },
        Swap {
            from: palette::CYAN,
            fill: Color::rgb(0x5A, 0xA2, 0xD6),
            text: Color::rgb(0x26, 0x66, 0x8F),
        },
        Swap {
            from: palette::PURPLE,
            fill: Color::rgb(0x8B, 0x5C, 0xB8),
            text: Color::rgb(0x6E, 0x3F, 0x99),
        },
        Swap {
            from: palette::PINK,
            fill: Color::rgb(0xDE, 0x5C, 0x82),
            text: Color::rgb(0xB0, 0x3A, 0x60),
        },
    ],
};

/// Diorama at night: the night frame round a pane of deep indigo, cream ink,
/// and the lit window's gold for its accent and the palette's warm colours.
pub const DIORAMA_NIGHT: Look = Look {
    ground: Color::rgb(0x1B, 0x1D, 0x40),
    ink: Color::rgb(0xFF, 0xF8, 0xE8),
    accent: Some(DIORAMA_ACCENT),
    border: Color::rgba(0x55, 0x55, 0x8A, 128),
    light: false,
    frame: Some(Frame {
        face: Color::rgb(0x2B, 0x2C, 0x56),
        lit: Color::rgb(0x55, 0x55, 0x8A),
        unlit: Color::rgb(0x11, 0x12, 0x2A),
        shade: Color::rgb(0x10, 0x14, 0x2E),
        shadow: Color::rgb(0xA3, 0x7A, 0x29),
    }),
    swaps: &[
        Swap {
            from: DIORAMA_ACCENT,
            fill: WINDOW_GLOW,
            text: WINDOW_LIGHT,
        },
        Swap {
            from: WINDOW_GLOW,
            fill: WINDOW_GLOW,
            text: WINDOW_LIGHT,
        },
        Swap {
            from: palette::ORANGE,
            fill: WINDOW_GLOW,
            text: Color::rgb(0xF2, 0xB5, 0x50),
        },
        Swap {
            from: palette::YELLOW,
            fill: WINDOW_LIGHT,
            text: WINDOW_LIGHT,
        },
        Swap {
            from: palette::BLUE,
            fill: Color::rgb(0x3D, 0x8B, 0xFF),
            text: Color::rgb(0x7A, 0xB0, 0xFF),
        },
    ],
};

/// The theme's look; Diorama picks its side of the day from `night`.
pub fn of(theme: Theme, night: bool) -> &'static Look {
    match theme {
        Theme::Classic => &CLASSIC,
        Theme::Pill => &PILL,
        Theme::Diorama => diorama(night),
        Theme::Glass => &GLASS,
    }
}

/// The Diorama look by day (`false`) or at night.
pub fn diorama(night: bool) -> &'static Look {
    if night {
        &DIORAMA_NIGHT
    } else {
        &DIORAMA_DAY
    }
}

pub fn classic() -> &'static Look {
    &CLASSIC
}

impl Look {
    /// The colour to paint for a shape the page asked to fill or stroke in `c`.
    pub fn paint(&self, c: Color) -> Color {
        self.map(c, false)
    }

    /// The colour to paint for text (and icons) the page asked for in `c`.
    pub fn paint_text(&self, c: Color) -> Color {
        self.map(c, true)
    }

    fn map(&self, c: Color, text: bool) -> Color {
        if self.swaps.is_empty() && self.ground == Color::BLACK && self.ink == Color::WHITE {
            return c;
        }
        if c.r == c.g && c.g == c.b {
            let base = match c.r {
                0 => self.ground,
                255 => self.ink,
                v => Color::lerp(self.ground, self.ink, v as f32 / 255.0),
            };
            return base.with_alpha(c.a);
        }
        match self.swaps.iter().find(|s| same_rgb(s.from, c)) {
            Some(s) => (if text { s.text } else { s.fill }).with_alpha(c.a),
            None => c,
        }
    }
}

fn same_rgb(a: Color, b: Color) -> bool {
    a.r == b.r && a.g == b.g && a.b == b.b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classic_paints_what_it_is_given() {
        for c in [
            Color::rgba(255, 255, 255, 158),
            Color::BLACK,
            palette::GREEN,
            Color::rgb(0x12, 0x34, 0x56),
        ] {
            assert_eq!(CLASSIC.paint(c), c);
            assert_eq!(CLASSIC.paint_text(c), c);
        }
    }

    #[test]
    fn diorama_turns_greys_into_ink_on_its_pane() {
        for look in [&DIORAMA_DAY, &DIORAMA_NIGHT] {
            assert_eq!(look.paint(palette::ISLAND), look.ground);
            assert_eq!(look.paint(Color::WHITE), look.ink);
            // White at 62 % keeps its opacity, now in ink.
            assert_eq!(
                look.paint(palette::TEXT_DIM),
                look.ink.with_alpha(palette::TEXT_DIM.a)
            );
            // An opaque mid grey lands between the ground and the ink.
            let g = look.paint(Color::rgb(0x40, 0x40, 0x40));
            assert_eq!(g, Color::lerp(look.ground, look.ink, 0x40 as f32 / 255.0));
        }
    }

    #[test]
    fn diorama_swaps_its_accents() {
        assert_eq!(DIORAMA_DAY.paint(DIORAMA_ACCENT), DIORAMA_ACCENT);
        assert_eq!(DIORAMA_NIGHT.paint(DIORAMA_ACCENT), WINDOW_GLOW);
        assert_eq!(DIORAMA_NIGHT.paint_text(DIORAMA_ACCENT), WINDOW_LIGHT);
        assert_eq!(
            DIORAMA_DAY.paint(palette::GREEN),
            Color::rgb(0x6F, 0x90, 0x48)
        );
        assert_eq!(
            DIORAMA_DAY.paint_text(palette::GREEN),
            Color::rgb(0x4A, 0x6A, 0x30)
        );
        // Opacity survives the swap.
        assert_eq!(DIORAMA_DAY.paint(palette::GREEN.with_alpha(128)).a, 128);
        // Colours the look doesn't know pass through.
        let art = Color::rgb(0x7A, 0x3E, 0xE0);
        assert_eq!(DIORAMA_DAY.paint(art), art);
    }

    #[test]
    fn diorama_follows_the_sun() {
        assert_eq!(of(Theme::Diorama, false), &DIORAMA_DAY);
        assert_eq!(of(Theme::Diorama, true), &DIORAMA_NIGHT);
        assert_eq!(of(Theme::Classic, true), &CLASSIC);
        assert_eq!(of(Theme::Pill, true), &PILL);
        assert_eq!(of(Theme::Glass, true), &GLASS);
        for look in [&DIORAMA_DAY, &DIORAMA_NIGHT] {
            assert!(look.frame.is_some());
        }
        let day: &Look = &DIORAMA_DAY;
        let night: &Look = &DIORAMA_NIGHT;
        assert!(day.light && !night.light);
        // The frame is the picture's own (studio-diorama's FRAME_DAY/NIGHT).
        let (day, night) = (DIORAMA_DAY.frame.unwrap(), DIORAMA_NIGHT.frame.unwrap());
        assert_eq!(
            (day.face, day.lit, day.unlit),
            (
                Color::rgb(0xEF, 0xE9, 0xDB),
                Color::WHITE,
                Color::rgb(0xBF, 0xB4, 0x9C)
            )
        );
        assert_eq!(
            (night.face, night.lit, night.unlit),
            (
                Color::rgb(0x2B, 0x2C, 0x56),
                Color::rgb(0x55, 0x55, 0x8A),
                Color::rgb(0x11, 0x12, 0x2A)
            )
        );
    }
}
