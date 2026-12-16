//! Backend gambar: satu-satunya crate yang menyentuh rasterisasi dan tata letak teks.
//!
//! Isi yang direncanakan:
//!
//! - `skia` — implementasi `notch_ui::canvas::Canvas` di atas `tiny-skia`;
//! - `text` — `cosmic-text` + `swash`, dengan cache bentuk huruf antar frame;
//! - `icons` — path 24×24 yang diparse sekali lalu di-cache.
//!
//! Aturan: tidak ada keputusan tata letak di sini. Backend hanya menjawab
//! "gambar bentuk ini di sini" dan "ukur teks ini"; semua posisi datang dari
//! `notch-ui`.
//!
//! Both dependencies are in place; the backend is [`SkiaCanvas`].

pub mod path;
pub mod skia;
pub mod text;

pub use skia::SkiaCanvas;
