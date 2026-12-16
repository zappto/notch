//! Tema: satu folder per tema, semuanya menggambar dari state yang sama.
//!
//! `classic/` dan `pill/` ada; `diorama/`, `glass/`, `oyen/` menyusul.
//!
//! Aturan: sebuah tema tidak menambah data dan tidak mengubah state; ia hanya
//! memetakan `core::look` + geometri ke operasi gambar. Kalau sebuah tema butuh
//! data baru, itu tanda datanya milik island, bukan tema.
//!
//! Tema `pill` punya tata letak sendiri (idle, kartu terbuka) sehingga ia
//! tumbuh sebagai subfolder, bukan satu berkas.

use crate::island::{Tunings, FLOATING, HANGING};

pub mod classic;
pub mod glass;
pub mod pill;

/// Which island this build draws. The reference defaults to Classic
/// (`settings.rs:269`, test `theme_defaults_to_classic`); the settings file
/// (`settings.conf`) picks another.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Theme {
    #[default]
    Classic,
    Pill,
    /// Pill's floating island with a pixel-art place in its resting pill
    /// (`themes/diorama`).
    Diorama,
    /// Classic's notch as a translucent pane, blurred by the compositor.
    Glass,
}

impl Theme {
    /// The name the Settings page shows.
    pub fn title(self) -> &'static str {
        match self {
            Theme::Classic => "Classic",
            Theme::Pill => "Pill",
            Theme::Diorama => "Diorama",
            Theme::Glass => "Glass",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Theme::Classic => "classic",
            Theme::Pill => "pill",
            Theme::Diorama => "diorama",
            Theme::Glass => "glass",
        }
    }

    /// The theme named by `NOTCH_THEME` (or the settings file later); an
    /// unknown name leaves the default.
    pub fn from_name(name: &str) -> Option<Theme> {
        match name.trim().to_ascii_lowercase().as_str() {
            "classic" => Some(Theme::Classic),
            "pill" => Some(Theme::Pill),
            "diorama" => Some(Theme::Diorama),
            "glass" => Some(Theme::Glass),
            _ => None,
        }
    }

    /// Pill floats below the screen's top edge; Classic hangs from it.
    pub fn floating(self) -> bool {
        matches!(self, Theme::Pill | Theme::Diorama)
    }

    pub fn tunings(self) -> &'static Tunings {
        if self.floating() {
            &FLOATING
        } else {
            &HANGING
        }
    }

    /// How far the body sits below the top edge while it rests open/closed.
    pub fn top_gap(self) -> f32 {
        if self.floating() {
            pill::TOP_GAP
        } else {
            0.0
        }
    }

    /// The open card's corner radius (`expanded.rs:20-23`).
    pub fn open_radius(self) -> f32 {
        if self.floating() {
            pill::OPEN_RADIUS
        } else {
            30.0
        }
    }

    /// The Pill header's tabs start this much further in than Classic's
    /// (`expanded.rs:25-27`).
    pub fn header_inset(self) -> f32 {
        if self.floating() {
            4.0
        } else {
            0.0
        }
    }

    /// Room the surface keeps beside and below the body, for the shadow
    /// (`shape.rs:10-14`).
    pub fn margin(self) -> f32 {
        if self.floating() {
            pill::MARGIN
        } else {
            0.0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reference_default_is_classic() {
        assert_eq!(Theme::default(), Theme::Classic);
        assert!(!Theme::default().floating());
    }

    #[test]
    fn names_round_trip() {
        for theme in [Theme::Classic, Theme::Pill, Theme::Diorama, Theme::Glass] {
            assert_eq!(Theme::from_name(theme.name()), Some(theme));
        }
        assert_eq!(Theme::from_name(" Pill\n"), Some(Theme::Pill));
        assert_eq!(Theme::from_name("glass"), Some(Theme::Glass));
    }

    #[test]
    fn the_two_themes_differ_where_the_reference_does() {
        assert_eq!(Theme::Classic.top_gap(), 0.0);
        assert_eq!(Theme::Pill.top_gap(), 8.0);
        assert_eq!(Theme::Classic.open_radius(), 30.0);
        assert_eq!(Theme::Pill.open_radius(), 40.0);
        assert_eq!(Theme::Classic.header_inset(), 0.0);
        assert_eq!(Theme::Pill.header_inset(), 4.0);
        assert!(!Theme::Classic.floating() && Theme::Pill.floating());
    }
}
