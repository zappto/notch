//! Semua I/O dunia luar: berkas, proses, D-Bus, jaringan.
//!
//! Satu submodul per layanan, dibuat saat layanan itu dikerjakan. Tiap layanan
//! berjalan di thread sendiri (atau lewat `calloop`) dan hanya berkomunikasi
//! dengan UI melalui event — tidak pernah menyentuh state bersama.
//!
//! Rencana v1: `stats` (sampler `/proc` 1 Hz), `sysmon` (halaman System),
//! `mpris` (media), `audio`, `dnd` (drag & drop), `tray` (StatusNotifierItem),
//! `notifications` (daemon `org.freedesktop.Notifications`), `downloader`
//! (yt-dlp), `market` (harga saham dari sumber bebas), `location` (GeoClue),
//! `autostart`, `secrets`.

pub mod addons;
pub mod adzan;
pub mod appicon;
pub mod apple;
pub mod bluetooth;
pub mod clipboard;
pub mod downloader;
pub mod fan;
pub mod fullscreen;
pub mod geocode;
pub mod gpu;
pub mod lyrics;
pub mod markets;
pub mod media;
pub mod meter;
pub mod notifications;
pub mod processes;
pub mod sound;
pub mod stats;
pub mod store;
pub mod tray;
pub mod trayhost;
pub mod volume;
pub mod ytmusic;
