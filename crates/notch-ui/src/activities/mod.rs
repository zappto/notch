//! Aktivitas yang tampil saat pill diam: jam, media, timer, rekaman.
//!
//! Satu folder per aktivitas, dibuat saat aktivitas itu dikerjakan. Setiap
//! aktivitas menjawab tiga hal: apakah ia layak ditampilkan sekarang, ukuran
//! yang ia minta, dan cara menggambarnya.
//!
//! Aturan: hanya satu aktivitas menggambar pada satu waktu; urutan prioritas
//! ditentukan di `island`, bukan di dalam aktivitas.

pub mod clock;
pub mod focus;
pub mod hud;
pub mod media;
pub mod notice;
pub mod prayer;
pub mod status;
pub use clock::draw as draw_resting;
pub use hud::{draw as draw_hud, size as hud_size, size_of_tag as hud_size_tag, CLASSIC_H, PILL_H};
pub use media::{
    draw as draw_media, LyricView, H as MEDIA_H, H_TWO as MEDIA_H_TWO, MIN_W as MEDIA_MIN_W,
};
pub use notice::{draw as draw_notice, H as NOTICE_H, R as NOTICE_R, W as NOTICE_W};
pub use status::{draw as draw_status, estimate as status_estimate, H as STATUS_H};
