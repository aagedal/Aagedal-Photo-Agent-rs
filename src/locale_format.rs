//! Locale-aware date, time, number and list formatting for the UI, mirroring the Foundation
//! styles SwiftUI uses: `.formatted(date: .abbreviated, time: .shortened)`, the
//! `setLocalizedDateFormatFromTemplate` skeletons (`EEEd`, `EEEdMMM`, `EEEdMMMyyyy`, `MMMd`,
//! `yMMMM`), `Text("\(count)")` number grouping, `.list(type: .and/.or)` and file sizes.
//!
//! The patterns are CLDR's for the six UI languages (see `l10n::Language`). English follows the
//! system region: US-style ("Dec 31, 2026", "2:05 PM") for the US and a few others, otherwise
//! the international English style ("31 Dec 2026", "14:05"), as `en_NO` or `en_GB` would show.
//! The 12/24-hour choice also honours macOS's "24-hour time" setting.
//!
//! Display only: dates and numbers written to files, metadata, JSON or file names keep their
//! fixed formats.

use crate::l10n::Language;
use chrono::{Datelike, NaiveDate, Timelike};
use std::sync::OnceLock;

/// The formatting conventions for one UI language (plus the English region variant).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Locale {
    pub language: Language,
    /// English only: US-style dates (month first) instead of international English.
    pub us_english: bool,
    pub hour12: bool,
}

/// US-style English regions (CLDR `en`/`en-US` date order and 12-hour time).
const US_STYLE_REGIONS: [&str; 6] = ["US", "PH", "PR", "UM", "VI", "AS"];

impl Locale {
    pub fn new(language: Language, us_english: bool) -> Self {
        let hour12 = language == Language::English && us_english;
        Locale { language, us_english, hour12 }
    }

    /// The process's UI language with the system region and clock preferences.
    pub fn current() -> Locale {
        static CURRENT: OnceLock<Locale> = OnceLock::new();
        *CURRENT.get_or_init(|| {
            let language = crate::l10n::active_language();
            let region = system_region();
            let us_english = region.as_deref().is_none_or(|r| US_STYLE_REGIONS.contains(&r));
            let mut locale = Locale::new(language, us_english);
            match clock_override() {
                Some(ClockOverride::Force24) => locale.hour12 = false,
                Some(ClockOverride::Force12) => locale.hour12 = true,
                None => {}
            }
            locale
        })
    }

    fn intl_english(self) -> bool {
        self.language == Language::English && !self.us_english
    }
}

/// The region of the user's first preferred language (`en-NO` → `NO`), else of the system
/// locale, as Foundation's `Locale.current` combines them.
fn system_region() -> Option<String> {
    let region_of = |id: &str| {
        id.split(['.', '@'])
            .next()
            .unwrap_or("")
            .replace('_', "-")
            .split('-')
            .skip(1)
            .find(|p| p.len() == 2 && p.chars().all(|c| c.is_ascii_alphabetic()))
            .map(|p| p.to_ascii_uppercase())
    };
    #[cfg(target_os = "macos")]
    if let Some(region) = macos::global_string("AppleLocale").as_deref().and_then(region_of) {
        return Some(region);
    }
    sys_locale::get_locales().find_map(|id| region_of(&id))
}

enum ClockOverride {
    Force24,
    Force12,
}

/// macOS System Settings › General › Date & Time › "24-hour time".
fn clock_override() -> Option<ClockOverride> {
    #[cfg(target_os = "macos")]
    {
        if macos::global_bool("AppleICUForce24HourTime") == Some(true) {
            return Some(ClockOverride::Force24);
        }
        if macos::global_bool("AppleICUForce12HourTime") == Some(true) {
            return Some(ClockOverride::Force12);
        }
    }
    None
}

#[cfg(target_os = "macos")]
mod macos {
    use core_foundation::base::{CFType, TCFType};
    use core_foundation::boolean::CFBoolean;
    use core_foundation::string::CFString;
    use core_foundation_sys::preferences::{
        CFPreferencesCopyAppValue, kCFPreferencesAnyApplication,
    };

    fn global_value(key: &str) -> Option<CFType> {
        let key = CFString::new(key);
        // SAFETY: CFPreferencesCopyAppValue follows the Create rule; a null result means unset.
        unsafe {
            let value =
                CFPreferencesCopyAppValue(key.as_concrete_TypeRef(), kCFPreferencesAnyApplication);
            (!value.is_null()).then(|| CFType::wrap_under_create_rule(value))
        }
    }

    pub fn global_bool(key: &str) -> Option<bool> {
        global_value(key)?.downcast::<CFBoolean>().map(bool::from)
    }

    pub fn global_string(key: &str) -> Option<String> {
        global_value(key)?.downcast::<CFString>().map(|s| s.to_string())
    }
}

// ---------------------------------------------------------------------------------------------
// CLDR names
// ---------------------------------------------------------------------------------------------

fn months_abbrev(l: Language) -> [&'static str; 12] {
    match l {
        Language::English => ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"],
        Language::Norwegian => ["jan.", "feb.", "mar.", "apr.", "mai", "jun.", "jul.", "aug.", "sep.", "okt.", "nov.", "des."],
        Language::German => ["Jan.", "Feb.", "März", "Apr.", "Mai", "Juni", "Juli", "Aug.", "Sept.", "Okt.", "Nov.", "Dez."],
        Language::French => ["janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.", "déc."],
        Language::Spanish => ["ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sept", "oct", "nov", "dic"],
        Language::ChineseSimplified => ["1月", "2月", "3月", "4月", "5月", "6月", "7月", "8月", "9月", "10月", "11月", "12月"],
    }
}

/// Stand-alone abbreviated months (a month on its own, as in a calendar column header).
fn months_abbrev_standalone(l: Language) -> [&'static str; 12] {
    match l {
        Language::Norwegian => ["jan", "feb", "mar", "apr", "mai", "jun", "jul", "aug", "sep", "okt", "nov", "des"],
        Language::German => ["Jan", "Feb", "Mär", "Apr", "Mai", "Jun", "Jul", "Aug", "Sep", "Okt", "Nov", "Dez"],
        _ => months_abbrev(l),
    }
}

fn months_wide(l: Language) -> [&'static str; 12] {
    match l {
        Language::English => ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"],
        Language::Norwegian => ["januar", "februar", "mars", "april", "mai", "juni", "juli", "august", "september", "oktober", "november", "desember"],
        Language::German => ["Januar", "Februar", "März", "April", "Mai", "Juni", "Juli", "August", "September", "Oktober", "November", "Dezember"],
        Language::French => ["janvier", "février", "mars", "avril", "mai", "juin", "juillet", "août", "septembre", "octobre", "novembre", "décembre"],
        Language::Spanish => ["enero", "febrero", "marzo", "abril", "mayo", "junio", "julio", "agosto", "septiembre", "octubre", "noviembre", "diciembre"],
        Language::ChineseSimplified => ["一月", "二月", "三月", "四月", "五月", "六月", "七月", "八月", "九月", "十月", "十一月", "十二月"],
    }
}

/// Abbreviated weekdays, Sunday first.
fn weekdays_abbrev(l: Language) -> [&'static str; 7] {
    match l {
        Language::English => ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"],
        Language::Norwegian => ["søn.", "man.", "tir.", "ons.", "tor.", "fre.", "lør."],
        Language::German => ["So.", "Mo.", "Di.", "Mi.", "Do.", "Fr.", "Sa."],
        Language::French => ["dim.", "lun.", "mar.", "mer.", "jeu.", "ven.", "sam."],
        Language::Spanish => ["dom", "lun", "mar", "mié", "jue", "vie", "sáb"],
        Language::ChineseSimplified => ["周日", "周一", "周二", "周三", "周四", "周五", "周六"],
    }
}

/// A month's stand-alone full name (month pickers), capitalised as a menu item.
pub fn month_name(month: u32) -> String {
    let l = Locale::current().language;
    capitalize_first(months_wide(l)[(month.clamp(1, 12) - 1) as usize])
}

/// A month's stand-alone abbreviation ("Dec", "des", "Dez", "12月").
pub fn month_abbrev(date: NaiveDate) -> &'static str {
    month_abbrev_number(date.month())
}

/// Month 1–12's stand-alone abbreviation.
pub fn month_abbrev_number(month: u32) -> &'static str {
    months_abbrev_standalone(Locale::current().language)[(month.clamp(1, 12) - 1) as usize]
}

fn capitalize_first(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

// ---------------------------------------------------------------------------------------------
// Dates
// ---------------------------------------------------------------------------------------------

/// The date skeletons the UI uses (Foundation templates / `.formatted` styles).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateStyle {
    /// `.abbreviated` / `yMMMd`: "Dec 31, 2026", "31. des. 2026", "2026年12月31日".
    Abbreviated,
    /// `.long` / `yMMMMd`: "December 31, 2026", "31. desember 2026".
    #[allow(dead_code)]
    Long,
    /// `MMMd`: "Dec 31", "31. des.", "12月31日".
    MonthDay,
    /// `EEEd`: "31 Wed", "ons. 31.", "31日周三".
    WeekdayDay,
    /// `EEEdMMM`: "Wed, Dec 31", "ons. 31. des.", "12月31日周三".
    WeekdayMonthDay,
    /// `EEEdMMMyyyy`: "Wed, Dec 31, 2026", "ons. 31. des. 2026".
    WeekdayMonthDayYear,
    /// `yMMMM`: "December 2026", "desember 2026", "2026年12月".
    MonthYear,
}

pub fn format_date_in(date: NaiveDate, style: DateStyle, loc: Locale) -> String {
    let l = loc.language;
    let d = date.day();
    let y = date.year();
    let m = date.month0() as usize;
    let mmm = months_abbrev(l)[m];
    let mmmm = months_wide(l)[m];
    let eee = weekdays_abbrev(l)[date.weekday().num_days_from_sunday() as usize];
    let month_num = m + 1;
    use DateStyle::*;
    use Language::*;
    match (style, l) {
        (Abbreviated, English) if loc.intl_english() => format!("{d} {mmm} {y}"),
        (Abbreviated, English) => format!("{mmm} {d}, {y}"),
        (Abbreviated, Norwegian | German) => format!("{d}. {mmm} {y}"),
        (Abbreviated, French | Spanish) => format!("{d} {mmm} {y}"),
        (Abbreviated | Long, ChineseSimplified) => format!("{y}年{month_num}月{d}日"),

        (Long, English) if loc.intl_english() => format!("{d} {mmmm} {y}"),
        (Long, English) => format!("{mmmm} {d}, {y}"),
        (Long, Norwegian | German) => format!("{d}. {mmmm} {y}"),
        (Long, French) => format!("{d} {mmmm} {y}"),
        (Long, Spanish) => format!("{d} de {mmmm} de {y}"),

        (MonthDay, English) if loc.intl_english() => format!("{d} {mmm}"),
        (MonthDay, English) => format!("{mmm} {d}"),
        (MonthDay, Norwegian | German) => format!("{d}. {mmm}"),
        (MonthDay, French | Spanish) => format!("{d} {mmm}"),
        (MonthDay, ChineseSimplified) => format!("{month_num}月{d}日"),

        (WeekdayDay, English) => format!("{d} {eee}"),
        (WeekdayDay, Norwegian) => format!("{eee} {d}."),
        (WeekdayDay, German) => format!("{eee}, {d}."),
        (WeekdayDay, French | Spanish) => format!("{eee} {d}"),
        (WeekdayDay, ChineseSimplified) => format!("{d}日{eee}"),

        (WeekdayMonthDay, English) if loc.intl_english() => format!("{eee} {d} {mmm}"),
        (WeekdayMonthDay, English) => format!("{eee}, {mmm} {d}"),
        (WeekdayMonthDay, Norwegian) => format!("{eee} {d}. {mmm}"),
        (WeekdayMonthDay, German) => format!("{eee}, {d}. {mmm}"),
        (WeekdayMonthDay, French) => format!("{eee} {d} {mmm}"),
        (WeekdayMonthDay, Spanish) => format!("{eee}, {d} {mmm}"),
        (WeekdayMonthDay, ChineseSimplified) => format!("{month_num}月{d}日{eee}"),

        (WeekdayMonthDayYear, English) if loc.intl_english() => format!("{eee}, {d} {mmm} {y}"),
        (WeekdayMonthDayYear, English) => format!("{eee}, {mmm} {d}, {y}"),
        (WeekdayMonthDayYear, Norwegian) => format!("{eee} {d}. {mmm} {y}"),
        (WeekdayMonthDayYear, German) => format!("{eee}, {d}. {mmm} {y}"),
        (WeekdayMonthDayYear, French) => format!("{eee} {d} {mmm} {y}"),
        (WeekdayMonthDayYear, Spanish) => format!("{eee}, {d} {mmm} {y}"),
        (WeekdayMonthDayYear, ChineseSimplified) => format!("{y}年{month_num}月{d}日{eee}"),

        (MonthYear, Spanish) => format!("{mmmm} de {y}"),
        (MonthYear, ChineseSimplified) => format!("{y}年{month_num}月"),
        (MonthYear, _) => format!("{mmmm} {y}"),
    }
}

pub fn format_date(date: NaiveDate, style: DateStyle) -> String {
    format_date_in(date, style, Locale::current())
}

/// Time precision: `.shortened` (hours and minutes) or `.standard` (with seconds).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeStyle {
    Shortened,
    Standard,
}

pub fn format_time_in(time: impl Timelike, style: TimeStyle, loc: Locale) -> String {
    let (h, m, s) = (time.hour(), time.minute(), time.second());
    let secs = match style {
        TimeStyle::Shortened => String::new(),
        TimeStyle::Standard => format!(":{s:02}"),
    };
    if loc.hour12 {
        let (h12, pm) = match h {
            0 => (12, false),
            1..=11 => (h, false),
            12 => (12, true),
            _ => (h - 12, true),
        };
        match loc.language {
            Language::ChineseSimplified => {
                format!("{}{h12}:{m:02}{secs}", if pm { "下午" } else { "上午" })
            }
            // CLDR puts a narrow no-break space before AM/PM.
            _ => format!("{h12}:{m:02}{secs}\u{202F}{}", if pm { "PM" } else { "AM" }),
        }
    } else {
        format!("{h:02}:{m:02}{secs}")
    }
}

pub fn format_time(time: impl Timelike, style: TimeStyle) -> String {
    format_time_in(time, style, Locale::current())
}

/// `.formatted(date: .abbreviated, time: …)`: "Dec 31, 2026 at 2:05 PM",
/// "31. des. 2026, 14:05", "31. Dez. 2026 um 14:05", "2026年12月31日 14:05".
pub fn format_date_time_in(
    dt: chrono::NaiveDateTime,
    time_style: TimeStyle,
    loc: Locale,
) -> String {
    let date = format_date_in(dt.date(), DateStyle::Abbreviated, loc);
    let time = format_time_in(dt.time(), time_style, loc);
    match loc.language {
        Language::English => format!("{date} at {time}"),
        Language::German => format!("{date} um {time}"),
        Language::French => format!("{date} à {time}"),
        Language::Norwegian | Language::Spanish => format!("{date}, {time}"),
        Language::ChineseSimplified => format!("{date} {time}"),
    }
}

pub fn format_date_time(dt: chrono::NaiveDateTime, time_style: TimeStyle) -> String {
    format_date_time_in(dt, time_style, Locale::current())
}

/// A UTC or zoned timestamp shown in the user's local time zone.
pub fn format_local_date_time<Tz: chrono::TimeZone>(
    dt: &chrono::DateTime<Tz>,
    time_style: TimeStyle,
) -> String {
    format_date_time(dt.with_timezone(&chrono::Local).naive_local(), time_style)
}

// ---------------------------------------------------------------------------------------------
// Numbers
// ---------------------------------------------------------------------------------------------

fn separators(l: Language) -> (&'static str, char) {
    match l {
        Language::English | Language::ChineseSimplified => (",", '.'),
        Language::Norwegian => ("\u{A0}", ','),
        Language::German | Language::Spanish => (".", ','),
        Language::French => ("\u{202F}", ','),
    }
}

/// Groups the digits of an unsigned integer string. Numbers under 10 000 stay ungrouped, so
/// years, pixel sizes, ISO values and jersey numbers read naturally (CLDR's
/// minimum-grouping-digits 2, which Spanish uses, applied to every language).
fn group_digits(digits: &str, group: &str) -> String {
    if digits.len() <= 4 {
        return digits.to_string();
    }
    let mut out = String::with_capacity(digits.len() + digits.len() / 3 * group.len());
    let first = digits.len() % 3;
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (i + 3 - first) % 3 == 0 {
            out.push_str(group);
        }
        out.push(ch);
    }
    out
}

/// Localizes a plain number rendered by Rust (`-12345`, `3.75`): grouping and the decimal
/// separator. Anything else (exponents, units, non-numbers) comes back unchanged.
pub fn localize_number_text_in(text: &str, loc: Locale) -> Option<String> {
    let (sign, body) = match text.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", text),
    };
    let (int_part, frac_part) = match body.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (body, None),
    };
    let all_digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !all_digits(int_part) || frac_part.is_some_and(|f| !all_digits(f)) {
        return None;
    }
    let (group, decimal) = separators(loc.language);
    let mut out = format!("{sign}{}", group_digits(int_part, group));
    if let Some(frac) = frac_part {
        out.push(decimal);
        out.push_str(frac);
    }
    Some(out)
}

/// Swaps the decimal point of every number in `text` ("+0.50", "12.5 EV (2896)") for the
/// language's separator, without grouping, as `.grouping(.never)` values show. Unchanged
/// before `l10n::init()`, so tests and the MCP helper see plain numbers.
pub fn localize_decimal_separator(text: &str) -> String {
    if !crate::l10n::is_initialized() {
        return text.to_string();
    }
    let (_, decimal) = separators(Locale::current().language);
    if decimal == '.' {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    chars
        .iter()
        .enumerate()
        .map(|(i, &c)| {
            let between_digits = c == '.'
                && i > 0
                && chars[i - 1].is_ascii_digit()
                && chars.get(i + 1).is_some_and(|n| n.is_ascii_digit());
            if between_digits { decimal } else { c }
        })
        .collect()
}

/// A count as SwiftUI's `Text("\(n)")` shows it ("12,345", "12 345", "12.345").
pub fn format_int(n: impl Into<i128>) -> String {
    let text = n.into().to_string();
    localize_number_text_in(&text, Locale::current()).unwrap_or(text)
}

/// A decimal with a fixed number of fraction digits
/// (`.number.precision(.fractionLength(n))`): "3.5", "3,5".
pub fn format_decimal(value: f64, fraction_digits: usize) -> String {
    let text = format!("{value:.fraction_digits$}");
    localize_number_text_in(&text, Locale::current()).unwrap_or(text)
}

/// A file size with the app's binary units: "%.1f MB" from 1 MiB, else "%lld KB".
pub fn format_file_size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        tr!("%.1f MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        tr!("%lld KB", bytes / 1024)
    }
}

// ---------------------------------------------------------------------------------------------
// Lists
// ---------------------------------------------------------------------------------------------

/// `.formatted(.list(type: .and))`: "a, b, and c", "a, b og c", "a、b和c".
#[allow(dead_code)]
pub fn format_list_and<S: AsRef<str>>(items: &[S]) -> String {
    format_list_in(items, true, Locale::current())
}

/// `.formatted(.list(type: .or))`: "a, b, or c", "a, b eller c", "a、b或c".
pub fn format_list_or<S: AsRef<str>>(items: &[S]) -> String {
    format_list_in(items, false, Locale::current())
}

pub fn format_list_in<S: AsRef<str>>(items: &[S], and: bool, loc: Locale) -> String {
    use Language::*;
    let items: Vec<&str> = items.iter().map(AsRef::as_ref).collect();
    let (sep, last_two, last_many) = match (loc.language, and) {
        (English, true) => (", ", " and ", ", and "),
        (English, false) => (", ", " or ", ", or "),
        (Norwegian, true) => (", ", " og ", " og "),
        (Norwegian, false) => (", ", " eller ", " eller "),
        (German, true) => (", ", " und ", " und "),
        (German, false) => (", ", " oder ", " oder "),
        (French, true) => (", ", " et ", " et "),
        (French, false) => (", ", " ou ", " ou "),
        (Spanish, true) => (", ", " y ", " y "),
        (Spanish, false) => (", ", " o ", " o "),
        (ChineseSimplified, true) => ("、", "和", "和"),
        (ChineseSimplified, false) => ("、", "或", "或"),
    };
    match items.len() {
        0 => String::new(),
        1 => items[0].to_string(),
        2 => format!("{}{last_two}{}", items[0], items[1]),
        n => format!("{}{last_many}{}", items[..n - 1].join(sep), items[n - 1]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Language::*;

    fn d() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 31).unwrap()
    }

    #[test]
    fn abbreviated_dates_follow_cldr() {
        let cases = [
            (Locale::new(English, true), "Dec 31, 2026"),
            (Locale::new(English, false), "31 Dec 2026"),
            (Locale::new(Norwegian, false), "31. des. 2026"),
            (Locale::new(German, false), "31. Dez. 2026"),
            (Locale::new(French, false), "31 déc. 2026"),
            (Locale::new(Spanish, false), "31 dic 2026"),
            (Locale::new(ChineseSimplified, false), "2026年12月31日"),
        ];
        for (loc, want) in cases {
            assert_eq!(format_date_in(d(), DateStyle::Abbreviated, loc), want, "{loc:?}");
        }
    }

    #[test]
    fn templates_follow_cldr() {
        let nb = Locale::new(Norwegian, false);
        let us = Locale::new(English, true);
        let zh = Locale::new(ChineseSimplified, false);
        assert_eq!(format_date_in(d(), DateStyle::WeekdayDay, us), "31 Thu");
        assert_eq!(format_date_in(d(), DateStyle::WeekdayDay, nb), "tor. 31.");
        assert_eq!(format_date_in(d(), DateStyle::WeekdayMonthDay, us), "Thu, Dec 31");
        assert_eq!(format_date_in(d(), DateStyle::WeekdayMonthDay, nb), "tor. 31. des.");
        assert_eq!(format_date_in(d(), DateStyle::WeekdayMonthDay, zh), "12月31日周四");
        assert_eq!(format_date_in(d(), DateStyle::MonthDay, Locale::new(German, false)), "31. Dez.");
        assert_eq!(format_date_in(d(), DateStyle::MonthYear, Locale::new(Spanish, false)), "diciembre de 2026");
        assert_eq!(format_date_in(d(), DateStyle::Long, us), "December 31, 2026");
    }

    #[test]
    fn times_and_date_times() {
        let t = chrono::NaiveTime::from_hms_opt(14, 5, 9).unwrap();
        assert_eq!(format_time_in(t, TimeStyle::Shortened, Locale::new(English, true)), "2:05\u{202F}PM");
        assert_eq!(format_time_in(t, TimeStyle::Standard, Locale::new(German, false)), "14:05:09");
        let dt = d().and_time(t);
        assert_eq!(
            format_date_time_in(dt, TimeStyle::Shortened, Locale::new(German, false)),
            "31. Dez. 2026 um 14:05"
        );
        assert_eq!(
            format_date_time_in(dt, TimeStyle::Shortened, Locale::new(Norwegian, false)),
            "31. des. 2026, 14:05"
        );
    }

    #[test]
    fn numbers_group_from_five_digits() {
        let nb = Locale::new(Norwegian, false);
        let de = Locale::new(German, false);
        let en = Locale::new(English, true);
        assert_eq!(localize_number_text_in("2026", en).unwrap(), "2026");
        assert_eq!(localize_number_text_in("12345", en).unwrap(), "12,345");
        assert_eq!(localize_number_text_in("-1234567", de).unwrap(), "-1.234.567");
        assert_eq!(localize_number_text_in("12345.5", nb).unwrap(), "12\u{A0}345,5");
        assert_eq!(localize_number_text_in("3.75", de).unwrap(), "3,75");
        assert_eq!(localize_number_text_in("1e5", de), None);
        assert_eq!(localize_number_text_in("v1.2", de), None);
    }

    #[test]
    fn lists() {
        let items = ["A", "B", "C"];
        assert_eq!(format_list_in(&items, true, Locale::new(English, true)), "A, B, and C");
        assert_eq!(format_list_in(&items, true, Locale::new(Norwegian, false)), "A, B og C");
        assert_eq!(format_list_in(&items[..2], false, Locale::new(German, false)), "A oder B");
        assert_eq!(format_list_in(&items, true, Locale::new(ChineseSimplified, false)), "A、B和C");
    }
}
