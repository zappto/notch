//! Pembacaan keadaan mesin dari antarmuka lokal Linux.
//!
//! Satu submodul per sumber, dibuat saat sumber itu benar-benar diimplementasikan:
//!
//! | submodul | sumber |
//! |---|---|
//! | `cpu` | `/proc/stat` |
//! | `mem` | `/proc/meminfo` |
//! | `disks` | `/proc/mounts` + `statvfs` |
//! | `diskio` | `/proc/diskstats` |
//! | `fans` | `/sys/class/hwmon/*/fan*_input` |
//! | `fan` | `/etc/tuf-power.conf` + `asus_custom_fan_curve` |
//! | `procs` | `/proc/<pid>` |
//! | `net` | `/proc/net/dev` |
//! | `gpu` | `nvidia-smi` (proses sekali per sampel) |
//! | `power` | `/sys/class/powercap/intel-rapl` |
//! | `pressure` | `/proc/pressure/*` |
//! | `battery` | `/sys/class/power_supply/BAT*` |
//!
//! Aturan: fungsi di sini mengembalikan angka mentah atau struct kecil; tidak
//! menyimpan state, tidak menyentuh UI, dan tidak menebak nilai saat berkas
//! tidak ada (kembalikan `Option`, bukan nol).

pub mod audio;
pub mod battery;
pub mod cpu;
pub mod diskio;
pub mod disks;
pub mod downloads;
pub mod fan;
pub mod fans;
pub mod gpu;
pub mod media;
pub mod mem;
pub mod net;
pub mod notice;
pub mod power;
pub mod pressure;
pub mod procs;
pub mod tray;
