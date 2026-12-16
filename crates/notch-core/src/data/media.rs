//! One reading of an MPRIS player, shared by the service, the app and the
//! pages. No D-Bus or process detail lives here.

use std::sync::Arc;

use super::super::geom::Color;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Playback {
    Playing,
    Paused,
    Stopped,
}

/// The album art, decoded once per URL and shared across position updates.
#[derive(Clone, Debug)]
pub struct Artwork {
    pub w: u32,
    pub h: u32,
    /// Straight RGBA, top-down.
    pub rgba: Arc<Vec<u8>>,
    /// The average opaque colour, for the equalizer and glow.
    pub accent: Color,
}

impl PartialEq for Artwork {
    fn eq(&self, other: &Self) -> bool {
        // Position lines repeat the same picture; comparing megabytes of
        // pixels every second would be waste. A new decode is a new Arc.
        self.w == other.w && self.h == other.h && Arc::ptr_eq(&self.rgba, &other.rgba)
    }
}

/// What a player lets the island do, from its own MPRIS flags
/// (`CanGoPrevious`, `CanGoNext`, `CanPlay`/`CanPause`, `CanSeek`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Controls {
    pub prev: bool,
    pub next: bool,
    pub play_pause: bool,
    pub seek: bool,
}

impl Default for Controls {
    /// Every button on: a player that does not answer keeps what it had.
    fn default() -> Self {
        Self {
            prev: true,
            next: true,
            play_pause: true,
            seek: true,
        }
    }
}

impl Controls {
    /// What the island offers for a track of `length_us`: seeking needs a
    /// known length (streams report `CanSeek` and no length).
    pub fn offered(self, length_us: i64) -> Self {
        Self {
            seek: self.seek && length_us > 0,
            ..self
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MediaSession {
    /// The MPRIS name, e.g. `firefox.instance_1_61`.
    pub player: String,
    pub status: Playback,
    pub title: String,
    /// `xesam:artist`, joined by playerctl when the player reports several.
    pub artist: String,
    pub album: String,
    /// A `file://` or `http(s)://` picture, when the player has one.
    pub art_url: Option<String>,
    /// The player's own position and track length, microseconds.
    pub position_us: i64,
    pub length_us: i64,
    /// Which transport controls this player allows.
    pub controls: Controls,
    /// Decoded from `art_url`; `None` while loading or when there is none.
    pub art: Option<Artwork>,
}

impl MediaSession {
    /// "Title · artist" (or the artist, or the player, when the title is
    /// missing), the one line the collapsed pill names.
    pub fn line(&self) -> String {
        let title = self.title.trim();
        let artist = self.artist.trim();
        match (title.is_empty(), artist.is_empty()) {
            (false, false) => format!("{title} · {artist}"),
            (false, true) => title.to_string(),
            (true, false) => artist.to_string(),
            (true, true) => self.player.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seeking_needs_a_known_length() {
        let all = Controls::default();
        let played = all.offered(240_000_000);
        assert_eq!(played, all);
        // A stream: the player allows seeking, but there is nothing to seek.
        assert!(!all.offered(0).seek);
        assert!(all.offered(0).next);
        // A player that reports no seeking stays without it.
        let none = Controls { seek: false, ..all };
        assert!(!none.offered(240_000_000).seek);
    }
}
