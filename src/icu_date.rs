//! `DateFormatter` patterns (ICU/UTS #35) for the `en_US_POSIX` locale and Gregorian calendar,
//! as SwiftUI's `POSIXDateFormatters.format(_:dateFormat:timeZone:gregorian:)` renders them.
//!
//! Covers the fields filename recipes use (era, years, week-years, quarters, months, weeks,
//! days, weekdays, periods, hours, minutes, seconds, fractions and GMT/ISO zone offsets).
//! Quoted text (`'T'`, `''`) and non-letters pass through. `en_US_POSIX` weeks start on Sunday
//! and week 1 is the week containing January 1.

#![allow(dead_code)] // Consumers (stores, rename drawer, deadline preflight) land in later commits.

use crate::swift_tz::{TimeZone, days_from_civil, days_in_month};

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const WEEKDAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

/// Local calendar fields of one instant.
#[derive(Debug, Clone, Copy)]
struct Fields {
    year: i64,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
    nanos: u32,
    /// 0 = Sunday.
    weekday: u32,
    /// 1-based.
    day_of_year: u32,
    offset: i32,
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + if month <= 2 { 1 } else { 0 }, month, day)
}

fn fields(unix_seconds: i64, nanos: u32, offset: i32) -> Fields {
    let local = unix_seconds + offset as i64;
    let days = local.div_euclid(86_400);
    let secs = local.rem_euclid(86_400) as u32;
    let (year, month, day) = civil_from_days(days);
    Fields {
        year,
        month,
        day,
        hour: secs / 3600,
        minute: secs / 60 % 60,
        second: secs % 60,
        nanos,
        weekday: (days + 4).rem_euclid(7) as u32,
        day_of_year: (days - days_from_civil(year, 1, 1) + 1) as u32,
        offset,
    }
}

impl Fields {
    /// `(week of year, week-based year)` with Sunday-first weeks and minimal days 1.
    fn week_of_year(&self) -> (u32, i64) {
        let days = days_from_civil(self.year, self.month, self.day);
        let next_jan1 = days_from_civil(self.year + 1, 1, 1);
        let next_jan1_wd = (next_jan1 + 4).rem_euclid(7);
        if days >= next_jan1 - next_jan1_wd {
            return (1, self.year + 1);
        }
        let jan1 = days_from_civil(self.year, 1, 1);
        let jan1_wd = (jan1 + 4).rem_euclid(7);
        (((days - jan1 + jan1_wd) / 7 + 1) as u32, self.year)
    }

    fn week_of_month(&self) -> u32 {
        let first = days_from_civil(self.year, self.month, 1);
        let first_wd = (first + 4).rem_euclid(7) as u32;
        (self.day - 1 + first_wd) / 7 + 1
    }
}

fn padded(value: i64, width: usize) -> String {
    if value < 0 {
        format!("-{:0width$}", -value, width = width)
    } else {
        format!("{value:0width$}")
    }
}

fn year_text(year: i64, count: usize) -> String {
    if count == 2 {
        padded(year.rem_euclid(100), 2)
    } else {
        padded(year, count)
    }
}

fn gmt_offset(offset: i32, long: bool) -> String {
    if offset == 0 {
        return "GMT".to_string();
    }
    let sign = if offset < 0 { '-' } else { '+' };
    let abs = offset.unsigned_abs();
    let (h, m, s) = (abs / 3600, abs / 60 % 60, abs % 60);
    if long {
        if s > 0 {
            format!("GMT{sign}{h:02}:{m:02}:{s:02}")
        } else {
            format!("GMT{sign}{h:02}:{m:02}")
        }
    } else if m == 0 && s == 0 {
        format!("GMT{sign}{h}")
    } else {
        format!("GMT{sign}{h}:{m:02}")
    }
}

/// ISO 8601 offsets for `x`/`X`. `zulu` prints `Z` for zero.
fn iso_offset(offset: i32, count: usize, zulu: bool) -> String {
    if zulu && offset == 0 {
        return "Z".to_string();
    }
    let sign = if offset < 0 { '-' } else { '+' };
    let abs = offset.unsigned_abs();
    let (h, m, s) = (abs / 3600, abs / 60 % 60, abs % 60);
    match count {
        1 if m == 0 => format!("{sign}{h:02}"),
        1 | 2 => format!("{sign}{h:02}{m:02}"),
        3 => format!("{sign}{h:02}:{m:02}"),
        4 if s > 0 => format!("{sign}{h:02}{m:02}{s:02}"),
        4 => format!("{sign}{h:02}{m:02}"),
        _ if s > 0 => format!("{sign}{h:02}:{m:02}:{s:02}"),
        _ => format!("{sign}{h:02}:{m:02}"),
    }
}

fn field(letter: char, count: usize, f: &Fields) -> String {
    let n = |v: i64| padded(v, count);
    match letter {
        'G' => match count {
            4 => if f.year > 0 {
                "Anno Domini"
            } else {
                "Before Christ"
            }
            .into(),
            5 => if f.year > 0 { "A" } else { "B" }.into(),
            _ => if f.year > 0 { "AD" } else { "BC" }.into(),
        },
        'y' => year_text(if f.year > 0 { f.year } else { 1 - f.year }, count),
        'u' => n(f.year),
        'Y' => year_text(f.week_of_year().1, count),
        'Q' | 'q' => {
            let q = (f.month - 1) / 3 + 1;
            match count {
                1 | 2 => n(q as i64),
                3 => format!("Q{q}"),
                4 => ["1st quarter", "2nd quarter", "3rd quarter", "4th quarter"][q as usize - 1]
                    .into(),
                _ => q.to_string(),
            }
        }
        'M' | 'L' => {
            let name = MONTHS[f.month as usize - 1];
            match count {
                1 | 2 => n(f.month as i64),
                3 => name[..3].into(),
                4 => name.into(),
                _ => name[..1].into(),
            }
        }
        'w' => n(f.week_of_year().0 as i64),
        'W' => n(f.week_of_month() as i64),
        'd' => n(f.day as i64),
        'D' => n(f.day_of_year as i64),
        'F' => n(((f.day - 1) / 7 + 1) as i64),
        'E' | 'e' | 'c' => {
            if letter != 'E' && count <= 2 {
                return n(f.weekday as i64 + 1);
            }
            let name = WEEKDAYS[f.weekday as usize];
            match count {
                4 => name.into(),
                5 => name[..1].into(),
                6 => name[..2].into(),
                _ => name[..3].into(),
            }
        }
        'a' | 'b' | 'B' => if f.hour < 12 { "AM" } else { "PM" }.into(),
        'h' => n(match f.hour % 12 {
            0 => 12,
            h => h,
        } as i64),
        'H' => n(f.hour as i64),
        'K' => n((f.hour % 12) as i64),
        'k' => n(if f.hour == 0 { 24 } else { f.hour } as i64),
        'm' => n(f.minute as i64),
        's' => n(f.second as i64),
        'S' => {
            let digits = format!("{:09}", f.nanos);
            if count <= 9 {
                digits[..count].to_string()
            } else {
                format!("{digits}{}", "0".repeat(count - 9))
            }
        }
        'A' => n(((f.hour * 3600 + f.minute * 60 + f.second) as i64) * 1000
            + (f.nanos / 1_000_000) as i64),
        'Z' => match count {
            4 => gmt_offset(f.offset, true),
            5 => iso_offset(f.offset, 5, true),
            _ => iso_offset(f.offset, 2, false),
        },
        'O' => gmt_offset(f.offset, count >= 4),
        'z' | 'v' | 'V' => gmt_offset(f.offset, count >= 4),
        'x' => iso_offset(f.offset, count, false),
        'X' => iso_offset(f.offset, count, true),
        _ => letter.to_string().repeat(count),
    }
}

/// Formats the UTC instant `unix_seconds` (+ `nanos`) in `zone` using the ICU `pattern`.
pub fn format(unix_seconds: i64, nanos: u32, zone: &TimeZone, pattern: &str) -> String {
    let f = fields(unix_seconds, nanos, zone.offset_at(unix_seconds));
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\'' {
            if chars.get(i + 1) == Some(&'\'') {
                out.push('\'');
                i += 2;
                continue;
            }
            i += 1;
            while i < chars.len() {
                if chars[i] == '\'' {
                    if chars.get(i + 1) == Some(&'\'') {
                        out.push('\'');
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                out.push(chars[i]);
                i += 1;
            }
            continue;
        }
        if c.is_ascii_alphabetic() {
            let mut count = 1;
            while chars.get(i + count) == Some(&c) {
                count += 1;
            }
            out.push_str(&field(c, count, &f));
            i += count;
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

/// Days in `month` of `year` (re-exported for callers building calendars).
#[allow(dead_code)]
pub fn month_length(year: i64, month: u32) -> u32 {
    days_in_month(year, month)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_common_patterns_in_utc() {
        let utc = TimeZone::utc();
        // 2025-12-31T23:59:58.123Z, a Wednesday.
        let t = days_from_civil(2025, 12, 31) * 86_400 + 86_398;
        let f = |p: &str| format(t, 123_000_000, &utc, p);
        assert_eq!(f("yyyyMMdd"), "20251231");
        assert_eq!(f("yyyy-MM-dd'T'HH:mm:ss.SSS"), "2025-12-31T23:59:58.123");
        assert_eq!(f("YYYY 'week' ww"), "2026 week 01");
        assert_eq!(
            f("EEE EEEE MMM MMMM d D"),
            "Wed Wednesday Dec December 31 365"
        );
        assert_eq!(f("h:mm a"), "11:59 PM");
        assert_eq!(f("yy QQQ 'o''clock'"), "25 Q4 o'clock");
        assert_eq!(f("Z ZZZZZ xxx"), "+0000 Z +00:00");
    }
}
