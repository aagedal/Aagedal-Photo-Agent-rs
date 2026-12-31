//! IANA time zones for Foundation-compatible date formatting, without a tz crate.
//!
//! SwiftUI resolves `TimeZone(identifier:)` against the system tz database. This module reads
//! the same TZif files (`/usr/share/zoneinfo`, or `$TZDIR`) and evaluates the POSIX TZ footer for
//! instants after the last listed transition (modern "slim" zoneinfo files depend on it).
//! Without a zoneinfo directory (Windows), only UTC-like identifiers resolve.

#![allow(dead_code)] // Consumers (stores, rename drawer, deadline preflight) land in later commits.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// A parsed time zone: transitions plus the footer rule.
#[derive(Debug, Clone, PartialEq)]
pub struct TimeZone {
    pub identifier: String,
    transitions: Vec<i64>,
    transition_types: Vec<usize>,
    types: Vec<i32>,
    footer: Option<PosixRule>,
}

impl TimeZone {
    /// A fixed UTC zone.
    pub fn utc() -> Self {
        Self::fixed("UTC", 0)
    }

    fn fixed(identifier: &str, offset: i32) -> Self {
        Self {
            identifier: identifier.to_string(),
            transitions: Vec::new(),
            transition_types: Vec::new(),
            types: vec![offset],
            footer: None,
        }
    }

    /// `TimeZone(identifier:)`: `None` when the identifier is unknown.
    pub fn named(identifier: &str) -> Option<Arc<Self>> {
        static CACHE: OnceLock<Mutex<HashMap<String, Option<Arc<TimeZone>>>>> = OnceLock::new();
        let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
        if let Some(hit) = cache.lock().ok().and_then(|c| c.get(identifier).cloned()) {
            return hit;
        }
        let resolved = Self::load(identifier).map(Arc::new);
        if let Ok(mut c) = cache.lock() {
            c.insert(identifier.to_string(), resolved.clone());
        }
        resolved
    }

    fn load(identifier: &str) -> Option<Self> {
        if !is_safe_identifier(identifier) {
            return None;
        }
        if let Some(dir) = zoneinfo_dir()
            && let Ok(bytes) = std::fs::read(dir.join(identifier))
            && let Some(mut zone) = parse_tzif(&bytes)
        {
            zone.identifier = identifier.to_string();
            return Some(zone);
        }
        matches!(
            identifier,
            "UTC" | "GMT" | "Etc/UTC" | "Etc/GMT" | "Zulu" | "Universal"
        )
        .then(|| Self::fixed(identifier, 0))
    }

    /// Seconds east of UTC at the UTC instant `t` (Unix seconds).
    pub fn offset_at(&self, t: i64) -> i32 {
        if self.transitions.is_empty() || t < self.transitions[0] {
            if self.transitions.is_empty()
                && let Some(rule) = &self.footer
            {
                return rule.offset_at(t);
            }
            return self.types.first().copied().unwrap_or(0);
        }
        let last = *self.transitions.last().unwrap();
        if t >= last
            && let Some(rule) = &self.footer
        {
            return rule.offset_at(t);
        }
        let i = match self.transitions.binary_search(&t) {
            Ok(i) => i,
            Err(i) => i - 1,
        };
        self.transition_types
            .get(i)
            .and_then(|&ty| self.types.get(ty))
            .copied()
            .unwrap_or(0)
    }
}

/// True when `identifier` names a time zone Foundation would accept.
pub fn is_valid_identifier(identifier: &str) -> bool {
    TimeZone::named(identifier).is_some()
}

/// The system time zone's IANA identifier (`TimeZone.current.identifier`): `$TZ` when it names
/// a zone, else the `/etc/localtime` link target. `None` when neither resolves.
pub fn local_identifier() -> Option<String> {
    if let Ok(tz) = std::env::var("TZ") {
        let tz = tz.trim_start_matches(':');
        if is_valid_identifier(tz) {
            return Some(tz.to_string());
        }
    }
    let target = std::fs::read_link("/etc/localtime").ok()?;
    let target = target.to_string_lossy();
    let (_, identifier) = target.split_once("zoneinfo/")?;
    is_valid_identifier(identifier).then(|| identifier.to_string())
}

fn is_safe_identifier(identifier: &str) -> bool {
    !identifier.is_empty()
        && identifier.len() <= 128
        && !identifier.starts_with('/')
        && !identifier
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
        && identifier
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '-' | '+'))
}

fn zoneinfo_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("TZDIR").map(PathBuf::from)
        && dir.is_dir()
    {
        return Some(dir);
    }
    [
        "/usr/share/zoneinfo",
        "/var/db/timezone/zoneinfo",
        "/usr/lib/zoneinfo",
    ]
    .iter()
    .map(Path::new)
    .find(|p| p.is_dir())
    .map(Path::to_path_buf)
}

// ---------------------------------------------------------------------------------------------
// TZif (RFC 8536)
// ---------------------------------------------------------------------------------------------

fn be_i32(b: &[u8]) -> i32 {
    i32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

fn be_i64(b: &[u8]) -> i64 {
    i64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
}

struct Counts {
    isut: usize,
    isstd: usize,
    leap: usize,
    time: usize,
    typ: usize,
    chars: usize,
}

fn header(b: &[u8]) -> Option<(u8, Counts)> {
    if b.len() < 44 || &b[0..4] != b"TZif" {
        return None;
    }
    let c = |i: usize| be_i32(&b[20 + i * 4..]) as usize;
    Some((
        b[4],
        Counts {
            isut: c(0),
            isstd: c(1),
            leap: c(2),
            time: c(3),
            typ: c(4),
            chars: c(5),
        },
    ))
}

fn parse_tzif(bytes: &[u8]) -> Option<TimeZone> {
    let (version, v1) = header(bytes)?;
    let v1_len = v1.time * 5 + v1.typ * 6 + v1.chars + v1.leap * 8 + v1.isstd + v1.isut;
    let (data, counts, time_size, rest) = if version >= b'2' {
        let second = bytes.get(44 + v1_len..)?;
        let (_, c) = header(second)?;
        let len = c.time * 9 + c.typ * 6 + c.chars + c.leap * 12 + c.isstd + c.isut;
        let data = second.get(44..44 + len)?;
        let rest = second.get(44 + len..).unwrap_or(&[]);
        (data, c, 8usize, rest)
    } else {
        (bytes.get(44..44 + v1_len)?, v1, 4usize, &[][..])
    };
    let mut pos = 0;
    let mut transitions = Vec::with_capacity(counts.time);
    for _ in 0..counts.time {
        let t = if time_size == 8 {
            be_i64(&data[pos..])
        } else {
            be_i32(&data[pos..]) as i64
        };
        transitions.push(t);
        pos += time_size;
    }
    let transition_types: Vec<usize> = data[pos..pos + counts.time]
        .iter()
        .map(|&b| b as usize)
        .collect();
    pos += counts.time;
    let mut types = Vec::with_capacity(counts.typ);
    for _ in 0..counts.typ {
        types.push(be_i32(&data[pos..]));
        pos += 6;
    }
    let footer = std::str::from_utf8(rest)
        .ok()
        .map(|s| s.trim_matches('\n'))
        .filter(|s| !s.is_empty())
        .and_then(PosixRule::parse);
    if types.is_empty() {
        return None;
    }
    Some(TimeZone {
        identifier: String::new(),
        transitions,
        transition_types,
        types,
        footer,
    })
}

// ---------------------------------------------------------------------------------------------
// POSIX TZ strings, e.g. `CET-1CEST,M3.5.0,M10.5.0/3`
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
enum RuleDate {
    /// `Jn`: 1...365, February 29 never counted.
    Julian1(u16),
    /// `n`: 0...365, counting February 29.
    Julian0(u16),
    /// `Mm.w.d`.
    Month { month: u8, week: u8, weekday: u8 },
}

#[derive(Debug, Clone, PartialEq)]
struct PosixRule {
    /// Seconds east of UTC.
    std_offset: i32,
    dst: Option<DstRule>,
}

#[derive(Debug, Clone, PartialEq)]
struct DstRule {
    offset: i32,
    start: RuleDate,
    start_time: i32,
    end: RuleDate,
    end_time: i32,
}

impl PosixRule {
    fn parse(s: &str) -> Option<Self> {
        let mut p = Parser {
            s: s.as_bytes(),
            i: 0,
        };
        p.name()?;
        let std_offset = -p.offset()?;
        if p.done() {
            return Some(Self {
                std_offset,
                dst: None,
            });
        }
        p.name()?;
        let dst_offset = if p.peek().is_some_and(|c| c != b',') {
            -p.offset()?
        } else {
            std_offset + 3600
        };
        if p.done() {
            // No rule: the US default (M3.2.0,M11.1.0).
            return Some(Self {
                std_offset,
                dst: Some(DstRule {
                    offset: dst_offset,
                    start: RuleDate::Month {
                        month: 3,
                        week: 2,
                        weekday: 0,
                    },
                    start_time: 7200,
                    end: RuleDate::Month {
                        month: 11,
                        week: 1,
                        weekday: 0,
                    },
                    end_time: 7200,
                }),
            });
        }
        p.expect(b',')?;
        let start = p.date()?;
        let start_time = if p.eat(b'/') { p.offset()? } else { 7200 };
        p.expect(b',')?;
        let end = p.date()?;
        let end_time = if p.eat(b'/') { p.offset()? } else { 7200 };
        Some(Self {
            std_offset,
            dst: Some(DstRule {
                offset: dst_offset,
                start,
                start_time,
                end,
                end_time,
            }),
        })
    }

    fn offset_at(&self, t: i64) -> i32 {
        let Some(dst) = &self.dst else {
            return self.std_offset;
        };
        let year = year_of(t + self.std_offset as i64);
        let start = day_start(year, dst.start) + dst.start_time as i64 - self.std_offset as i64;
        let end = day_start(year, dst.end) + dst.end_time as i64 - dst.offset as i64;
        let in_dst = if start < end {
            t >= start && t < end
        } else {
            !(t >= end && t < start)
        };
        if in_dst { dst.offset } else { self.std_offset }
    }
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }
    fn done(&self) -> bool {
        self.i >= self.s.len()
    }
    fn eat(&mut self, c: u8) -> bool {
        if self.peek() == Some(c) {
            self.i += 1;
            true
        } else {
            false
        }
    }
    fn expect(&mut self, c: u8) -> Option<()> {
        self.eat(c).then_some(())
    }
    fn name(&mut self) -> Option<()> {
        if self.eat(b'<') {
            while self.peek()? != b'>' {
                self.i += 1;
            }
            self.i += 1;
            return Some(());
        }
        let start = self.i;
        while self.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
            self.i += 1;
        }
        (self.i - start >= 3).then_some(())
    }
    fn number(&mut self) -> Option<i32> {
        let start = self.i;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.i += 1;
        }
        std::str::from_utf8(&self.s[start..self.i])
            .ok()?
            .parse()
            .ok()
    }
    /// `[+-]hh[:mm[:ss]]` in seconds (POSIX sign: positive is west).
    fn offset(&mut self) -> Option<i32> {
        let sign = if self.eat(b'-') {
            -1
        } else {
            self.eat(b'+');
            1
        };
        let mut secs = self.number()? * 3600;
        if self.eat(b':') {
            secs += self.number()? * 60;
            if self.eat(b':') {
                secs += self.number()?;
            }
        }
        Some(sign * secs)
    }
    fn date(&mut self) -> Option<RuleDate> {
        if self.eat(b'J') {
            return Some(RuleDate::Julian1(self.number()? as u16));
        }
        if self.eat(b'M') {
            let month = self.number()? as u8;
            self.expect(b'.')?;
            let week = self.number()? as u8;
            self.expect(b'.')?;
            let weekday = self.number()? as u8;
            return Some(RuleDate::Month {
                month,
                week,
                weekday,
            });
        }
        Some(RuleDate::Julian0(self.number()? as u16))
    }
}

fn is_leap(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

/// Days since 1970-01-01 for a proleptic Gregorian date.
pub fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = month as i64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn year_of(t: i64) -> i64 {
    let days = t.div_euclid(86_400);
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    yoe + era * 400 + if month <= 2 { 1 } else { 0 }
}

/// Local midnight (as seconds since the epoch, offset not applied) of a rule date in `year`.
fn day_start(year: i64, date: RuleDate) -> i64 {
    let jan1 = days_from_civil(year, 1, 1);
    let days = match date {
        RuleDate::Julian1(n) => {
            let n = n as i64;
            jan1 + n - 1 + if is_leap(year) && n >= 60 { 1 } else { 0 }
        }
        RuleDate::Julian0(n) => jan1 + n as i64,
        RuleDate::Month {
            month,
            week,
            weekday,
        } => {
            let first = days_from_civil(year, month as u32, 1);
            // 1970-01-01 was a Thursday (weekday 4).
            let first_wd = (first + 4).rem_euclid(7);
            let mut day = first + (weekday as i64 - first_wd).rem_euclid(7) + (week as i64 - 1) * 7;
            let month_len = days_in_month(year, month as u32) as i64;
            while day >= first + month_len {
                day -= 7;
            }
            day
        }
    };
    days * 86_400
}

pub fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ => {
            if is_leap(year) {
                29
            } else {
                28
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn posix_footer_matches_european_and_southern_rules() {
        let oslo = PosixRule::parse("CET-1CEST,M3.5.0,M10.5.0/3").unwrap();
        // 2026-03-29 01:00Z is the spring change; 2026-10-25 01:00Z the autumn one.
        let spring = days_from_civil(2026, 3, 29) * 86_400 + 3600;
        assert_eq!(oslo.offset_at(spring - 1), 3600);
        assert_eq!(oslo.offset_at(spring), 7200);
        let autumn = days_from_civil(2026, 10, 25) * 86_400 + 3600;
        assert_eq!(oslo.offset_at(autumn - 1), 7200);
        assert_eq!(oslo.offset_at(autumn), 3600);
        let sydney = PosixRule::parse("AEST-10AEDT,M10.1.0,M4.1.0/3").unwrap();
        assert_eq!(
            sydney.offset_at(days_from_civil(2026, 1, 15) * 86_400),
            11 * 3600
        );
        assert_eq!(
            sydney.offset_at(days_from_civil(2026, 7, 15) * 86_400),
            10 * 3600
        );
        let fixed = PosixRule::parse("<+0530>-5:30").unwrap();
        assert_eq!(fixed.offset_at(0), 19_800);
    }

    #[test]
    fn system_zoneinfo_resolves_named_zones() {
        if zoneinfo_dir().is_none() {
            return;
        }
        let oslo = TimeZone::named("Europe/Oslo").expect("Europe/Oslo");
        assert_eq!(oslo.offset_at(days_from_civil(2026, 7, 1) * 86_400), 7200);
        assert_eq!(oslo.offset_at(days_from_civil(2026, 1, 1) * 86_400), 3600);
        assert_eq!(oslo.offset_at(days_from_civil(2060, 7, 1) * 86_400), 7200);
        assert!(is_valid_identifier("UTC"));
        assert!(!is_valid_identifier("Mars/Olympus"));
        assert!(!is_valid_identifier("../etc/passwd"));
        assert!(!is_valid_identifier(""));
    }
}
