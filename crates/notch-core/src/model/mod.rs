//! Logika per domain, murni dan dapat diuji tanpa mesin.
//!
//! Satu submodul per domain, dibuat saat domain itu dikerjakan: `diorama`
//! (piksel tema Diorama), `caffeine`, `pomodoro`, `tasks`, `shelf`, `script`,
//! `stocks` (aritmetika dan format saja — data harga bukan urusan modul ini),
//! `prayer`, `addons`.
//!
//! Tipe dasar yang dipakai semua domain (`Point`, `Rect`, `Color`, spring,
//! token `Look`, settings, store, format teks) tinggal di akar crate, bukan di
//! sini.
//!
//! Aturan: tidak membaca jam sistem sendiri. Waktu selalu diberikan pemanggil
//! sebagai parameter, supaya test bisa memakai jam palsu.
