//! Drives: the fixed filesystems from `/proc/mounts`, sized with `statvfs`.
//!
//! One entry per device, at its shortest mount point, so a btrfs filesystem
//! mounted at `/` and again at `/home` is one drive, as `df` shows it.

use crate::text;

/// A mounted filesystem, in bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Drive {
    pub device: String,
    pub mount: String,
    pub total: u64,
    /// Bytes in use, `df`'s "Used" (total minus `f_bfree`).
    pub used: u64,
    /// Bytes an unprivileged user can still write, `df`'s "Avail".
    pub available: u64,
}

impl Drive {
    /// `used / (used + available)`, in `0..=1`, which is `df`'s capacity.
    pub fn used_fraction(&self) -> f32 {
        let whole = self.used + self.available;
        if whole == 0 {
            return 0.0;
        }
        self.used as f32 / whole as f32
    }

    /// A short label for the page: the device without `/dev/`.
    pub fn label(&self) -> &str {
        self.device.strip_prefix("/dev/").unwrap_or(&self.device)
    }
}

/// Filesystem types that are real drives on this machine.
const REAL_FS: &[&str] = &[
    "ext2", "ext3", "ext4", "xfs", "btrfs", "f2fs", "vfat", "exfat", "ntfs", "ntfs3", "zfs",
];

/// Parse `/proc/mounts` into (device, mount) pairs, one per device.
pub fn parse_mounts(mounts: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();

    for line in mounts.lines() {
        let mut fields = line.split_whitespace();
        let (Some(device), Some(mount), Some(fs)) = (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        if !device.starts_with("/dev/") || !REAL_FS.contains(&fs) {
            continue;
        }
        // The first mount of a device is its shortest (`/` before `/home`).
        if out.iter().any(|(d, _)| d == device) {
            continue;
        }
        out.push((device.to_string(), mount.to_string()));
    }

    out
}

/// Every real drive on this machine, sized.
pub fn read() -> Vec<Drive> {
    let Ok(mounts) = std::fs::read_to_string("/proc/mounts") else {
        return Vec::new();
    };

    parse_mounts(&mounts)
        .into_iter()
        .filter_map(|(device, mount)| {
            let stat = rustix::fs::statvfs(mount.as_str()).ok()?;
            let unit = if stat.f_frsize > 0 {
                stat.f_frsize
            } else {
                stat.f_bsize
            };
            let total = stat.f_blocks.saturating_mul(unit);
            let held = stat.f_bfree.saturating_mul(unit);
            Some(Drive {
                device,
                mount,
                total,
                used: total.saturating_sub(held),
                available: stat.f_bavail.saturating_mul(unit),
            })
        })
        .collect()
}

/// `"59 GB"`-style text for a byte count.
pub fn free_text(drive: &Drive) -> String {
    text::bytes(drive.available)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// This machine's `/proc/mounts`, trimmed to the real filesystems.
    const FIXTURE: &str = "\
/dev/nvme0n1p5 / btrfs rw,noatime 0 0
/dev/nvme0n1p5 /srv btrfs rw,noatime 0 0
/dev/nvme0n1p5 /home btrfs rw,noatime 0 0
/dev/nvme0n1p6 /boot vfat rw 0 0
tmpfs /tmp tmpfs rw 0 0
proc /proc proc rw 0 0
";

    #[test]
    fn one_drive_per_device_at_its_shortest_mount() {
        let drives = parse_mounts(FIXTURE);
        assert_eq!(
            drives,
            vec![
                ("/dev/nvme0n1p5".into(), "/".into()),
                ("/dev/nvme0n1p6".into(), "/boot".into()),
            ]
        );
    }

    #[test]
    fn pseudo_filesystems_are_not_drives() {
        let drives = parse_mounts("tmpfs /tmp tmpfs rw 0 0\nproc /proc proc rw 0 0\n");
        assert!(drives.is_empty());
    }

    #[test]
    fn capacity_is_df_s_capacity_column() {
        let d = Drive {
            device: "/dev/nvme0n1p5".into(),
            mount: "/".into(),
            total: 173 * 1_000_000_000,
            used: 107 * 1_000_000_000,
            available: 58 * 1_000_000_000,
        };
        // 107 / (107 + 58) = 64.8%, `df` says 65% for these numbers.
        assert!((0.64..=0.65).contains(&d.used_fraction()));
        assert_eq!(d.label(), "nvme0n1p5");
    }

    #[test]
    fn this_machine_has_a_root_drive() {
        let drives = read();
        assert!(!drives.is_empty(), "at least the root filesystem");
        let root = drives.iter().find(|d| d.mount == "/").unwrap();
        assert!(root.total > 0 && root.available <= root.total);
    }
}
