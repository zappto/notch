//! Pages that open under the island's header.
//!
//! One page so far: System. The card's height is not a constant — it is the
//! header, the page's own content and the bottom padding, exactly as the
//! reference computes it (`pages/mod.rs:46-50,317-319`). That is why the open
//! card stops being a guessed 245 and becomes 324 the moment System is real.

/// Height of the header band (the tab pills sit centred in it).
pub const HEADER_H: f32 = 50.0;

/// Horizontal padding inside the card, also used below the content.
pub const PAD: f32 = 18.0;

/// The open card's width: `expanded_width` default (`settings.rs:274`).
pub const CARD_W: f32 = 620.0;

use notch_core::geom::Rect;

/// Which page the open card shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PageKind {
    #[default]
    System,
    /// The player's page: art, words, seek bar and transport controls.
    Media,
    /// Other apps' tray items, hosted by notch.
    Tray,
    /// Links saved with yt-dlp.
    Downloads,
    /// A Pomodoro timer: focus, short break, long break.
    Focus,
    /// A quick to-do list.
    Tasks,
    /// Prayer times and the adzan, from the `sholat` add-on.
    Prayer,
    /// Stocks, currency rates and crypto from Yahoo Finance.
    Markets,
    /// Behind the header's gear: theme, idle look, switches, version, the
    /// way to the advanced page.
    Settings,
    /// What the reference keeps in its Settings window's Island section.
    SettingsAdvanced,
}

impl PageKind {
    /// Every page that exists in this build.
    pub const ALL: &'static [PageKind] = &[
        PageKind::Media,
        PageKind::Tasks,
        PageKind::Focus,
        PageKind::Prayer,
        PageKind::Markets,
        PageKind::System,
        PageKind::Tray,
        PageKind::Downloads,
    ];

    /// The header tab's words (`pages/mod.rs:163-170`).
    pub fn title(self) -> &'static str {
        match self {
            PageKind::System => "System",
            PageKind::Media => "Music",
            PageKind::Focus => "Focus",
            PageKind::Prayer => "Prayer",
            PageKind::Markets => "Markets",
            PageKind::Tasks => "Tasks",
            PageKind::Tray => "Tray",
            PageKind::Downloads => "Downloads",
            PageKind::Settings | PageKind::SettingsAdvanced => "Settings",
        }
    }

    /// The tab's icon (`pages/mod.rs:188-192`).
    pub fn icon(self) -> crate::icons::Icon {
        match self {
            PageKind::Media => crate::icons::Icon::Music,
            PageKind::Focus => crate::icons::Icon::Timer,
            PageKind::Prayer => crate::icons::Icon::Moon,
            PageKind::Markets => crate::icons::Icon::Chart,
            PageKind::Tasks => crate::icons::Icon::ListChecks,
            PageKind::Tray => crate::icons::Icon::Grid,
            PageKind::Downloads => crate::icons::Icon::Download,
            _ => crate::icons::Icon::Gauge,
        }
    }
}

/// A page's own height, without the header or the bottom padding.
pub const fn content_height(page: PageKind) -> f32 {
    match page {
        // `system.rs:39`: the module strip, dashboard and columns.
        PageKind::System => 256.0,
        // The player's page (art + words + bar + controls, no lyrics yet).
        PageKind::Media => media::H,
        // The ring, its controls and today's sessions.
        PageKind::Focus => focus::H,
        // The next prayer, today's arc and the controls.
        PageKind::Prayer => prayer::H,
        // Category strip, list and detail chart.
        PageKind::Markets => markets::H,
        // The input row, four task rows and the footer.
        PageKind::Tasks => tasks::H,
        // The tray list (five rows) and one menu level with Back.
        PageKind::Tray => tray::H,
        // The link row and four download rows.
        PageKind::Downloads => downloads::H,
        // The reference's Settings page is 254 DIP (`pages/settings.rs:36-52`);
        // the advanced page keeps the same height.
        PageKind::Settings | PageKind::SettingsAdvanced => 254.0,
    }
}

/// The open card's height for a page.
pub const fn card_height(page: PageKind) -> f32 {
    HEADER_H + content_height(page) + PAD
}

/// The header row inside the expanded island `body`: 36 DIP tall, 6 from the
/// top, its tabs allowed 6 DIP into the padding (`pages/mod.rs:55`).
pub fn header_rect(body: Rect) -> Rect {
    Rect::new(
        body.x + PAD - 6.0,
        body.y + 6.0,
        body.w - 2.0 * PAD + 12.0,
        36.0,
    )
}

/// Where a page's own content goes: under the header, above the bottom pad.
pub fn content_rect(body: Rect) -> Rect {
    Rect::new(
        body.x + PAD,
        body.y + HEADER_H,
        body.w - 2.0 * PAD,
        (body.h - HEADER_H - PAD).max(0.0),
    )
}

pub mod downloads;
pub mod focus;
pub mod header;
pub mod markets;
pub mod media;
pub mod prayer;
pub mod settings;
pub mod system;
pub mod tasks;
pub mod tray;
pub mod window;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_header_and_content_stack_inside_the_card() {
        let body = Rect::new(20.0, 0.0, 620.0, 324.0);
        let h = header_rect(body);
        let c = content_rect(body);
        assert_eq!(h, Rect::new(32.0, 6.0, 596.0, 36.0));
        assert_eq!(c, Rect::new(38.0, 50.0, 584.0, 256.0));
        assert_eq!(c.bottom() + PAD, body.bottom());
    }

    #[test]
    fn the_system_card_is_324_tall() {
        assert_eq!(content_height(PageKind::System), 256.0);
        assert_eq!(card_height(PageKind::System), 50.0 + 256.0 + 18.0);
        assert_eq!(card_height(PageKind::System), 324.0);
    }
}
