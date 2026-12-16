//! Tampilan island: mesin keadaan, geometri, tema, aktivitas, dan halaman.
//!
//! Aturan crate ini:
//!
//! - semua gambar lewat satu kontrak `canvas::Canvas` (menyusul saat milestone
//!   pertama); tidak ada modul di sini yang menyentuh `tiny-skia`, Wayland, atau
//!   berkas;
//! - tidak membaca jam sendiri: waktu datang sebagai parameter;
//! - satu folder per fitur (`island/`, `themes/<tema>/`, `activities/<aktivitas>/`,
//!   `pages/<halaman>/`), bukan satu berkas raksasa.
//!
//! Karena backend-nya hanya trait, crate ini bisa diuji dengan canvas perekam
//! yang mencatat daftar operasi gambar, lalu dibandingkan.

#![forbid(unsafe_code)]

pub mod activities;
pub mod canvas;
pub mod icons;
pub mod island;
pub mod look;
pub mod pages;
pub mod settings;
pub mod text_field;
pub mod themes;
