//! The local wall clock, formatted the way the reference does
//! (`poni-core/src/datetime.rs:83-103`): "13:57" and "Sat 24 Oct".
//!
//! The offset comes from the machine's own `/etc/localtime` (a TZif file), so
//! no unsafe code and no extra crate is needed; a file we cannot parse is
//! `None` (the clock hides itself) rather than a guessed UTC time.

use std::time::{SystemTime, UNIX_EPOCH};

pub const WEEKDAY_SHORT: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
pub const MONTH_SHORT: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Local {
    pub year: i32,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
}

impl Local {
    /// The machine's local wall clock.
    pub fn now() -> Option<Local> {
        let unix = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs() as i64;
        Self::at(unix, local_offset_seconds(unix)?)
    }

    /// The wall clock at a Unix second plus a UTC offset, in seconds.
    pub fn at(unix: i64, offset: i64) -> Option<Local> {
        let local = unix.checked_add(offset)?;
        let days = local.div_euclid(86_400);
        let seconds = local.rem_euclid(86_400);
        let (year, month, day) = civil_from_days(days);
        Some(Local {
            year,
            month,
            day,
            hour: (seconds / 3600) as u8,
            minute: (seconds % 3600 / 60) as u8,
        })
    }

    /// A key that changes once a minute, for "did the clock change?".
    pub fn minute_key(&self) -> u32 {
        let days = days_from_civil(self.year, self.month, self.day);
        (days as u32) * 1440 + self.hour as u32 * 60 + self.minute as u32
    }

    /// "13:57" or "7:05 PM" (`fmt_clock`, `datetime.rs:93-103`).
    pub fn clock(&self, use_24h: bool) -> String {
        if use_24h {
            format!("{:02}:{:02}", self.hour, self.minute)
        } else {
            let hour = match self.hour % 12 {
                0 => 12,
                h => h,
            };
            let suffix = if self.hour < 12 { "AM" } else { "PM" };
            format!("{}:{:02} {suffix}", hour, self.minute)
        }
    }

    /// "Sat 24 Oct" (`fmt_date_short`, `datetime.rs:83-90`).
    pub fn date_short(&self) -> String {
        let weekday = weekday_from_days(days_from_civil(self.year, self.month, self.day));
        let month = MONTH_SHORT[(self.month.clamp(1, 12) - 1) as usize];
        format!("{} {} {}", WEEKDAY_SHORT[weekday as usize], self.day, month)
    }
}

impl Local {
    /// The Unix second of this local date's midnight. The machine's current
    /// UTC offset is used: a DST change between now and midnight can be off
    /// by an hour, which only shifts "today" at the edge of the day.
    pub fn day_start_unix(&self) -> Option<i64> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs() as i64;
        let offset = local_offset_seconds(now)?;
        Some(days_from_civil(self.year, self.month, self.day) * 86_400 - offset)
    }
}

/// The machine's current UTC offset in whole minutes (for timezone
/// suggestions; `None` when `/etc/localtime` cannot be read).
pub fn local_offset_minutes() -> Option<i32> {
    let unix = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs() as i64;
    Some((local_offset_seconds(unix)? / 60) as i32)
}

/// "25:00": whole seconds to the ceil, minutes with at least two digits.
pub fn fmt_countdown(secs: f64) -> String {
    let s = secs.max(0.0).ceil() as u64;
    format!("{:02}:{:02}", s / 60, s % 60)
}

/// Days since 1970-01-01 for a proleptic Gregorian date (H. Hinnant's
/// algorithm, as `datetime.rs:29-47`).
pub fn days_from_civil(y: i32, m: u8, d: u8) -> i64 {
    let y = if m <= 2 { y as i64 - 1 } else { y as i64 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = m as i64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

pub fn civil_from_days(z: i64) -> (i32, u8, u8) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u8;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u8;
    ((if m <= 2 { y + 1 } else { y }) as i32, m, d)
}

/// 0 = Sunday.
pub fn weekday_from_days(z: i64) -> u8 {
    (if z >= -4 {
        (z + 4) % 7
    } else {
        (z + 5) % 7 + 6
    }) as u8
}

// ------------------------------------------------------------------ timezone

const TZIF_MAGIC: &[u8; 4] = b"TZif";

#[derive(Clone, Copy)]
struct Counts {
    timecnt: usize,
    typecnt: usize,
    charcnt: usize,
    leapcnt: usize,
    isstdcnt: usize,
    isutcnt: usize,
}

fn be_u32(data: &[u8], at: usize) -> Option<u32> {
    let bytes = data.get(at..at + 4)?;
    Some(u32::from_be_bytes(bytes.try_into().ok()?))
}

fn header(data: &[u8], at: usize) -> Option<(Counts, u8)> {
    if data.get(at..at + 4)? != TZIF_MAGIC {
        return None;
    }
    let version = *data.get(at + 4)?;
    let field = |i: usize| be_u32(data, at + 20 + 4 * i).map(|v| v as usize);
    Some((
        Counts {
            isutcnt: field(0)?,
            isstdcnt: field(1)?,
            leapcnt: field(2)?,
            timecnt: field(3)?,
            typecnt: field(4)?,
            charcnt: field(5)?,
        },
        version,
    ))
}

impl Counts {
    /// The block's length after the 44-byte header, with `time_size`-byte
    /// transition times.
    fn block_len(&self, time_size: usize) -> usize {
        self.timecnt * time_size
            + self.timecnt
            + self.typecnt * 6
            + self.charcnt
            + self.leapcnt * (time_size + 4)
            + self.isstdcnt
            + self.isutcnt
    }
}

/// The UTC offset in seconds in force at `unix`, from `/etc/localtime`.
fn local_offset_seconds(unix: i64) -> Option<i64> {
    let data = std::fs::read("/etc/localtime").ok()?;
    offset_from_tzif(&data, unix)
}

fn offset_from_tzif(data: &[u8], unix: i64) -> Option<i64> {
    let (counts, version) = header(data, 0)?;
    let (mut at, mut counts, mut time_size) = (44usize, counts, 4usize);
    if version >= b'2' {
        // The 64-bit block follows the v1 one.
        at += counts.block_len(4);
        let (wide, _) = header(data, at)?;
        at += 44;
        counts = wide;
        time_size = 8;
    }
    if counts.typecnt == 0 {
        return None;
    }

    let read_time = |i: usize| -> Option<i64> {
        let p = at + i * time_size;
        match time_size {
            4 => Some(be_u32(data, p)? as i32 as i64),
            _ => Some(i64::from_be_bytes(data.get(p..p + 8)?.try_into().ok()?)),
        }
    };
    let types_at = at + counts.timecnt * time_size + counts.timecnt;
    let utoff = |index: u8| -> Option<i64> {
        let p = types_at + (index as usize) * 6;
        Some(be_u32(data, p)? as i32 as i64)
    };

    // The type in force: the last transition at or before `unix`; before the
    // first one, the first standard-time type (TZif's own rule).
    let mut offset = None;
    for i in 0..counts.timecnt {
        let when = read_time(i)?;
        if when > unix {
            break;
        }
        let index = *data.get(at + counts.timecnt * time_size + i)?;
        offset = Some(utoff(index)?);
    }
    if let Some(offset) = offset {
        return Some(offset);
    }
    for index in 0..counts.typecnt {
        let p = types_at + index * 6;
        let is_dst = *data.get(p + 4)?;
        if is_dst == 0 {
            return utoff(index as u8);
        }
    }
    utoff(0)
}

/// The UTC offset in minutes at `from`, and every later transition that
/// changes it, from a TZif file: `(utc second, offset minutes)`.
pub fn tzif_changes(data: &[u8], from: i64) -> Option<(i32, Vec<(i64, i32)>)> {
    let first = (offset_from_tzif(data, from)? / 60) as i32;
    let (counts, version) = header(data, 0)?;
    let (mut at, mut counts, mut time_size) = (44usize, counts, 4usize);
    if version >= b'2' {
        at += counts.block_len(4);
        let (wide, _) = header(data, at)?;
        at += 44;
        counts = wide;
        time_size = 8;
    }
    if counts.typecnt == 0 {
        return None;
    }
    let read_time = |i: usize| -> Option<i64> {
        let p = at + i * time_size;
        match time_size {
            4 => Some(be_u32(data, p)? as i32 as i64),
            _ => Some(i64::from_be_bytes(data.get(p..p + 8)?.try_into().ok()?)),
        }
    };
    let types_at = at + counts.timecnt * time_size + counts.timecnt;
    let utoff = |index: u8| -> Option<i32> {
        let p = types_at + (index as usize) * 6;
        Some((be_u32(data, p)? as i32) / 60)
    };
    let mut out = Vec::new();
    let mut last = first;
    for i in 0..counts.timecnt {
        let when = read_time(i)?;
        if when <= from {
            continue;
        }
        let index = *data.get(at + counts.timecnt * time_size + i)?;
        let off = utoff(index)?;
        if off != last {
            out.push((when, off));
            last = off;
        }
    }
    Some((first, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local(year: i32, month: u8, day: u8, hour: u8, minute: u8) -> Local {
        Local {
            year,
            month,
            day,
            hour,
            minute,
        }
    }
    #[test]
    fn a_countdown_ceils_to_whole_seconds() {
        assert_eq!(fmt_countdown(1500.0), "25:00");
        assert_eq!(fmt_countdown(1499.2), "25:00");
        assert_eq!(fmt_countdown(1498.0), "24:58");
        assert_eq!(fmt_countdown(0.0), "00:00");
        assert_eq!(fmt_countdown(-3.0), "00:00");
    }

    #[test]
    fn the_clock_has_the_reference_formats() {
        let t = local(2026, 10, 24, 13, 57);
        assert_eq!(t.clock(true), "13:57");
        assert_eq!(t.clock(false), "1:57 PM");
        assert_eq!(local(2026, 10, 24, 0, 5).clock(false), "12:05 AM");
        assert_eq!(local(2026, 10, 24, 12, 0).clock(false), "12:00 PM");
    }

    #[test]
    fn the_short_date_is_weekday_day_month() {
        // 2026-10-24 is a Saturday.
        assert_eq!(local(2026, 10, 24, 13, 57).date_short(), "Sat 24 Oct");
        // 2026-01-01 is a Thursday.
        assert_eq!(local(2026, 1, 1, 0, 0).date_short(), "Thu 1 Jan");
    }

    #[test]
    fn the_minute_key_changes_once_a_minute() {
        let a = local(2026, 10, 24, 13, 57);
        assert_ne!(a.minute_key(), local(2026, 10, 24, 13, 58).minute_key());
        assert_eq!(a.minute_key(), local(2026, 10, 24, 13, 57).minute_key());
    }

    #[test]
    fn a_known_second_lands_on_the_right_wall_clock() {
        // 2026-10-24 06:57:00 UTC with +07:00 (Jakarta) is 13:57.
        let t = Local::at(1_792_825_020, 7 * 3600).unwrap();
        assert_eq!(t.clock(true), "13:57");
        assert_eq!(t.date_short(), "Sat 24 Oct");
    }

    #[test]
    fn a_v1_tzif_file_gives_its_transition_offset() {
        // Header + one transition at 0 → one type with utoff +7200, no DST.
        let mut d = Vec::new();
        d.extend_from_slice(TZIF_MAGIC);
        d.push(0);
        d.extend_from_slice(&[0; 15]);
        for v in [0u32, 0, 0, 1, 1, 0] {
            d.extend_from_slice(&v.to_be_bytes());
        }
        d.extend_from_slice(&0i32.to_be_bytes()); // transition at 0
        d.push(0); // type index
        d.extend_from_slice(&7200i32.to_be_bytes());
        d.push(0); // not DST
        d.push(0); // abbreviation index
        assert_eq!(offset_from_tzif(&d, 100), Some(7200));
        // Before the first transition: the first standard type, still +7200.
        assert_eq!(offset_from_tzif(&d, -100), Some(7200));
    }

    #[test]
    fn this_machines_zone_is_readable_when_the_file_exists() {
        if let Ok(data) = std::fs::read("/etc/localtime") {
            let unix = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_secs() as i64;
            let offset = offset_from_tzif(&data, unix).expect("a parseable TZif");
            assert!(
                (-14 * 3600..=14 * 3600).contains(&offset),
                "offset {offset}"
            );
        }
    }
}
