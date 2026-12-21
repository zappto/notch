//! Logika dan data murni untuk island notch.
//!
//! Aturan crate ini:
//!
//! - tidak menggambar dan tidak membuka jendela;
//! - tidak memanggil D-Bus, Wayland, atau jaringan;
//! - satu-satunya I/O yang diizinkan adalah membaca berkas lokal mesin
//!   (`/proc`, `/sys`) dan menyimpan konfigurasi — dan itu pun lewat [`data`]
//!   dan [`store`], bukan tersebar di dalam model.
//!
//! Semua yang ada di sini harus bisa diuji di mesin mana pun tanpa compositor.

#![forbid(unsafe_code)]

pub mod addons;
pub mod data;
pub mod datetime;
pub mod geom;
pub mod hijri;
pub mod lrc;
pub mod markets;
pub mod model;
pub mod pomodoro;
pub mod prayer;
pub mod romanize;
pub mod spring;
pub mod text;
pub mod timeline;
pub mod todo;
