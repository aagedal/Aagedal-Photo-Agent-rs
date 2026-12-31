use crate::pdf::{PdfDocument, PdfFont, PdfPageFormat};
use anyhow::Result;
use image::RgbImage;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// A single roster player (SwiftUI `RosterPlayer`).
///
/// Serialised exactly like SwiftUI: `{"id", "number": Int, "playerName", "knownPersonID"?}`.
/// `role` and `code` are Rust-only extras (SwiftUI ignores them); any other unknown keys are
/// kept in `extra` and written back. Staff without a number live in [`Team::staff`].
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TeamMember {
    /// Stable member id (UUID string, uppercase like Foundation).
    #[serde(default)]
    pub id: String,
    /// Jersey / bib number (0…9999), kept as text in memory; serialised as an integer.
    #[serde(default, with = "roster_number_serde")]
    pub number: String,
    /// Full display name (SwiftUI `playerName`).
    #[serde(rename = "playerName", default)]
    pub name: String,
    /// Rust-only position / note (e.g. "Forward").
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub role: String,
    /// Rust-only explicit Photo Mechanic code (e.g. "haaland").
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub code: String,
    /// Known People identity (SwiftUI `knownPersonID`, a UUID), stamped when a face is confirmed
    /// for this player. Never exported in team bundles.
    #[serde(rename = "knownPersonID", default, skip_serializing_if = "Option::is_none")]
    pub known_person_id: Option<String>,
    /// Keys this build doesn't model, preserved on rewrite.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

impl TeamMember {
    /// Build a roster player with a fresh stable id.
    pub fn player(number: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            id: new_uuid(),
            number: number.into(),
            name: name.into(),
            ..Default::default()
        }
    }

    /// Numeric jersey number (0…9999), when the stored text is a plain integer.
    pub fn number_value(&self) -> Option<u32> {
        self.number
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|n| *n <= MAX_ROSTER_NUMBER)
    }

    /// Effective shortcut code for fast lookup (e.g. `nor9`).
    pub fn effective_code(&self, team_short_code: &str) -> String {
        let explicit = self.code.trim();
        if !explicit.is_empty() {
            return explicit.to_ascii_lowercase();
        }
        let sc = team_short_code.trim().to_ascii_lowercase();
        let num = self.number.trim().to_ascii_lowercase();
        if !sc.is_empty() && !num.is_empty() {
            format!("{sc}{num}")
        } else if !num.is_empty() {
            format!("#{num}")
        } else {
            String::new()
        }
    }
}

/// Largest roster number a team sheet accepts (SwiftUI `RosterTextImporter`, `0...9999`).
pub const MAX_ROSTER_NUMBER: u32 = 9999;

/// `TeamMember.number` is text in memory but an `Int` in SwiftUI's JSON.
mod roster_number_serde {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(number: &str, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_i64(number.trim().parse::<i64>().unwrap_or(0))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
        Ok(match serde_json::Value::deserialize(d)? {
            serde_json::Value::Number(n) => n
                .as_i64()
                .map(|v| v.to_string())
                .or_else(|| n.as_f64().map(|f| (f as i64).to_string()))
                .unwrap_or_default(),
            serde_json::Value::String(s) => s,
            _ => String::new(),
        })
    }
}

/// A coach, trainer, or other named person on a team sheet who wears no jersey number
/// (SwiftUI `TeamStaffMember`: `{"id", "name", "role"}`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TeamStaffMember {
    /// Stable staff id (UUID string).
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    /// Role / title (e.g. "Head coach"). Blank displays as "Coach".
    #[serde(default)]
    pub role: String,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

impl TeamStaffMember {
    pub const HEAD_COACH_ROLE: &'static str = "Head coach";
    pub const DEFAULT_ROLE: &'static str = "Coach";

    pub fn new(name: impl Into<String>, role: impl Into<String>) -> Self {
        Self {
            id: new_uuid(),
            name: name.into(),
            role: role.into(),
            extra: Default::default(),
        }
    }

    pub fn trimmed_name(&self) -> &str {
        self.name.trim()
    }

    /// The role, defaulting blank values to "Coach".
    pub fn display_role(&self) -> &str {
        let trimmed = self.role.trim();
        if trimmed.is_empty() {
            Self::DEFAULT_ROLE
        } else {
            trimmed
        }
    }
}

/// Writes a `Double` the way Foundation's `JSONEncoder` does: whole numbers without a
/// fractional part (`1`, not `1.0`), so files Rust rewrites stay byte-comparable.
pub mod swift_double {
    use serde::Serializer;

    pub fn serialize<S: Serializer>(v: &f64, s: S) -> Result<S::Ok, S::Error> {
        if v.is_finite() && v.fract() == 0.0 && v.abs() < 1e15 {
            s.serialize_i64(*v as i64)
        } else {
            s.serialize_f64(*v)
        }
    }
}

/// A configured kit colour, sRGB components 0…1 (SwiftUI `TeamKitColor` / `ColorRGB`).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct KitColor {
    #[serde(serialize_with = "swift_double::serialize")]
    pub r: f64,
    #[serde(serialize_with = "swift_double::serialize")]
    pub g: f64,
    #[serde(serialize_with = "swift_double::serialize")]
    pub b: f64,
}

impl KitColor {
    pub const fn new(r: f64, g: f64, b: f64) -> Self {
        Self { r, g, b }
    }

    pub fn from_hex(hex: u32) -> Self {
        let [r, g, b] = kit_hex_to_rgb(hex);
        Self::new(r as f64, g as f64, b as f64)
    }

    pub fn to_hex(self) -> u32 {
        kit_rgb_to_hex(self.rgb())
    }

    pub fn rgb(self) -> [f32; 3] {
        [self.r as f32, self.g as f32, self.b as f32]
    }

    pub fn from_rgb(rgb: [f32; 3]) -> Self {
        Self::new(rgb[0] as f64, rgb[1] as f64, rgb[2] as f64)
    }

    /// SwiftUI `isSameColor`: every component within 0.001.
    pub fn is_same_color(self, other: KitColor) -> bool {
        (self.r - other.r).abs() < 0.001
            && (self.g - other.g).abs() < 0.001
            && (self.b - other.b).abs() < 0.001
    }
}

impl Default for KitColor {
    /// SwiftUI's default home kit (0.2, 0.4, 0.9).
    fn default() -> Self {
        Self::new(0.2, 0.4, 0.9)
    }
}

/// The sport a team (or startlist) plays (SwiftUI `TeamSport`). Serialised with SwiftUI's raw
/// values: `football`, `handball`, `basketball`, `iceHockey`, `volleyball`, `rugby`,
/// `americanFootball`, `athletics`, `cycling`, `other`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TeamSport {
    Football,
    Handball,
    Basketball,
    IceHockey,
    Volleyball,
    Rugby,
    AmericanFootball,
    Athletics,
    Cycling,
    Other,
}

impl TeamSport {
    /// All sports in SwiftUI `CaseIterable` order (used for menus and `sports_in`).
    pub const ALL: [TeamSport; 10] = [
        TeamSport::Football,
        TeamSport::Handball,
        TeamSport::Basketball,
        TeamSport::IceHockey,
        TeamSport::Volleyball,
        TeamSport::Rugby,
        TeamSport::AmericanFootball,
        TeamSport::Athletics,
        TeamSport::Cycling,
        TeamSport::Other,
    ];

    /// SwiftUI raw value (also the serde representation).
    pub fn raw_value(self) -> &'static str {
        match self {
            Self::Football => "football",
            Self::Handball => "handball",
            Self::Basketball => "basketball",
            Self::IceHockey => "iceHockey",
            Self::Volleyball => "volleyball",
            Self::Rugby => "rugby",
            Self::AmericanFootball => "americanFootball",
            Self::Athletics => "athletics",
            Self::Cycling => "cycling",
            Self::Other => "other",
        }
    }

    pub fn from_raw_value(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.raw_value() == raw)
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Football => "Football",
            Self::Handball => "Handball",
            Self::Basketball => "Basketball",
            Self::IceHockey => "Ice hockey",
            Self::Volleyball => "Volleyball",
            Self::Rugby => "Rugby",
            Self::AmericanFootball => "American football",
            Self::Athletics => "Athletics",
            Self::Cycling => "Cycling",
            Self::Other => "Other",
        }
    }

    /// SwiftUI SF Symbol name (the Match Setup sheet draws a glyph for it for now).
    #[allow(dead_code)] // For sport icons once SF Symbols have GPUI icons.
    pub fn symbol_name(self) -> &'static str {
        match self {
            Self::Football => "soccerball",
            Self::Handball => "figure.handball",
            Self::Basketball => "basketball",
            Self::IceHockey => "hockey.puck",
            Self::Volleyball => "volleyball",
            Self::Rugby => "figure.rugby",
            Self::AmericanFootball => "football",
            Self::Athletics => "figure.run",
            Self::Cycling => "figure.outdoor.cycle",
            Self::Other => "sportscourt",
        }
    }

    /// Migrate a legacy Rust free-text `category` (or a raw value) to a sport. Matches English
    /// and Norwegian names case-insensitively; unknown categories return `None`.
    pub fn from_category(category: &str) -> Option<Self> {
        let trimmed = category.trim();
        if let Some(raw) = Self::from_raw_value(trimmed) {
            return Some(raw);
        }
        let key = trimmed.to_lowercase();
        Some(match key.as_str() {
            "football" | "fotball" | "soccer" => Self::Football,
            "handball" | "håndball" => Self::Handball,
            "basketball" | "basket" => Self::Basketball,
            "ice hockey" | "ishockey" | "icehockey" | "hockey" => Self::IceHockey,
            "volleyball" => Self::Volleyball,
            "rugby" => Self::Rugby,
            "american football" | "amerikansk fotball" => Self::AmericanFootball,
            "athletics" | "friidrett" | "track and field" => Self::Athletics,
            "cycling" | "sykkel" | "sykling" => Self::Cycling,
            "other" => Self::Other,
            _ => return None,
        })
    }
}

/// The gender category a team or start list competes in (SwiftUI `TeamCategory`, PR #189).
/// Kept as data instead of being typed into the team name ("Norge (Kvinner)"), so captions can
/// say it in the delivery language. Serialised as `women`, `men`, `mixed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TeamCategory {
    Women,
    Men,
    Mixed,
}

impl TeamCategory {
    /// SwiftUI `CaseIterable` order.
    pub const ALL: [TeamCategory; 3] = [TeamCategory::Women, TeamCategory::Men, TeamCategory::Mixed];

    /// Language codes `{teamCategory:LANG}` knows, for documentation.
    #[allow(dead_code)] // Documentation list, mirrors SwiftUI.
    pub const METADATA_LANGUAGE_CODES: [&'static str; 9] =
        ["en", "nb", "nn", "sv", "da", "de", "fr", "es", "zh"];

    pub fn raw_value(self) -> &'static str {
        match self {
            Self::Women => "women",
            Self::Men => "men",
            Self::Mixed => "mixed",
        }
    }

    pub fn from_raw_value(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.raw_value() == raw)
    }

    /// UI label in the app language.
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Women => crate::tr!("Women"),
            Self::Men => crate::tr!("Men"),
            Self::Mixed => crate::tr!("Mixed"),
        }
    }

    /// The word written into metadata by `{teamCategory}` / `{teamCategory:LANG}`. Metadata stays
    /// in the data language, not the UI language, so the language is chosen in the template.
    /// Unknown or missing languages fall back to English.
    pub fn metadata_word(self, language_code: Option<&str>) -> &'static str {
        let code = language_code
            .unwrap_or("en")
            .trim()
            .to_lowercase()
            .replace('_', "-");
        let base = code.split('-').find(|p| !p.is_empty()).unwrap_or(&code).to_string();
        let (women, men, mixed) = match base.as_str() {
            "nb" | "no" | "nn" => ("kvinner", "menn", "mixed"),
            "sv" => ("damer", "herrar", "mixed"),
            "da" => ("kvinder", "mænd", "mixed"),
            "de" => ("Frauen", "Männer", "Mixed"),
            "fr" => ("femmes", "hommes", "mixte"),
            "es" => ("mujeres", "hombres", "mixto"),
            "zh" => ("女子", "男子", "混合"),
            _ => ("women", "men", "mixed"),
        };
        match self {
            Self::Women => women,
            Self::Men => men,
            Self::Mixed => mixed,
        }
    }

    /// Recognizes a category typed at the end of a team name, e.g. "Norge (Kvinner)" or
    /// "Norway Women", returning the name without it. Only a trailing, clearly delimited word
    /// matches, so names such as "Manchester United" are never touched (SwiftUI
    /// `splitTrailingCategory`).
    pub fn split_trailing_category(name: &str) -> Option<(String, TeamCategory)> {
        const SUFFIXES: [(&str, TeamCategory); 18] = [
            ("kvinner", TeamCategory::Women),
            ("damer", TeamCategory::Women),
            ("women", TeamCategory::Women),
            ("woman", TeamCategory::Women),
            ("ladies", TeamCategory::Women),
            ("kvinder", TeamCategory::Women),
            ("frauen", TeamCategory::Women),
            ("femmes", TeamCategory::Women),
            ("menn", TeamCategory::Men),
            ("herrer", TeamCategory::Men),
            ("herrar", TeamCategory::Men),
            ("men", TeamCategory::Men),
            ("mænd", TeamCategory::Men),
            ("männer", TeamCategory::Men),
            ("hommes", TeamCategory::Men),
            ("mixed", TeamCategory::Mixed),
            ("mix", TeamCategory::Mixed),
            ("mixte", TeamCategory::Mixed),
        ];
        let trimmed = name.trim();
        // Case-folded per character so character counts line up with `trimmed`.
        let folded: Vec<char> = trimmed.chars().map(fold_char).collect();
        let chars: Vec<char> = trimmed.chars().collect();
        for (word, category) in SUFFIXES {
            for (open, close) in [("(", ")"), ("[", "]"), ("", "")] {
                let suffix = if open.is_empty() {
                    format!(" {word}")
                } else {
                    format!("{open}{word}{close}")
                };
                let suffix: Vec<char> = suffix.chars().collect();
                if !folded.ends_with(&suffix) {
                    continue;
                }
                let mut base: String = chars[..chars.len() - suffix.len()].iter().collect::<String>();
                base = base.trim().to_string();
                if base.ends_with('-') || base.ends_with('–') || base.ends_with(',') {
                    base.pop();
                    base = base.trim().to_string();
                }
                if base.is_empty() {
                    continue;
                }
                return Some((base, category));
            }
        }
        None
    }
}

/// Single-character lowercase fold (Foundation `.caseInsensitive` for the suffix check).
fn fold_char(c: char) -> char {
    let mut lower = c.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(l), None) => l,
        _ => c,
    }
}

impl TeamSport {
    /// Whether this sport is played team against team, so a match has an opponent. Athletics and
    /// cycling are individual events with one start list. `Other` (and teams whose sport was
    /// never set) counts as a team sport, matching Match Setup's default two-team mode.
    pub fn is_team_sport(self) -> bool {
        !matches!(self, Self::Athletics | Self::Cycling)
    }
}

/// SwiftUI decodes `category` strictly; Rust reads unknown future raw values as unset.
mod lenient_category_serde {
    use super::TeamCategory;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(category: &Option<TeamCategory>, s: S) -> Result<S::Ok, S::Error> {
        match category {
            Some(c) => s.serialize_str(c.raw_value()),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<TeamCategory>, D::Error> {
        Ok(Option::<String>::deserialize(d)?
            .as_deref()
            .and_then(TeamCategory::from_raw_value))
    }
}

/// SwiftUI decodes `sport` strictly; Rust reads unknown future raw values as unset.
mod lenient_sport_serde {
    use super::TeamSport;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(sport: &Option<TeamSport>, s: S) -> Result<S::Ok, S::Error> {
        match sport {
            Some(sp) => s.serialize_str(sp.raw_value()),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<TeamSport>, D::Error> {
        Ok(Option::<String>::deserialize(d)?
            .as_deref()
            .and_then(TeamSport::from_raw_value))
    }
}

/// Foundation's default `Date` coding: a `Double` of seconds since 2001-01-01 (Rust also reads
/// ISO 8601 text). `None` serialises as "now" because SwiftUI requires the key.
pub mod apple_date_serde {
    use chrono::{DateTime, TimeZone, Utc};
    use serde::{Deserialize, Deserializer, Serializer};

    /// Seconds between 1970-01-01 and Foundation's reference date 2001-01-01.
    pub const APPLE_REFERENCE_EPOCH: i64 = 978_307_200;

    pub fn to_apple_seconds(d: DateTime<Utc>) -> f64 {
        (d.timestamp() - APPLE_REFERENCE_EPOCH) as f64 + d.timestamp_subsec_nanos() as f64 / 1e9
    }

    pub fn from_value(v: &serde_json::Value) -> Option<DateTime<Utc>> {
        match v {
            serde_json::Value::Number(n) => {
                let secs = n.as_f64()?;
                let whole = secs.floor();
                let nanos = ((secs - whole) * 1e9).round().min(999_999_999.0) as u32;
                Utc.timestamp_opt(APPLE_REFERENCE_EPOCH + whole as i64, nanos)
                    .single()
            }
            serde_json::Value::String(s) => DateTime::parse_from_rfc3339(s)
                .ok()
                .map(|d| d.with_timezone(&Utc)),
            _ => None,
        }
    }

    pub fn serialize<S: Serializer>(d: &Option<DateTime<Utc>>, s: S) -> Result<S::Ok, S::Error> {
        super::swift_double::serialize(&to_apple_seconds(d.unwrap_or_else(Utc::now)), s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<DateTime<Utc>>, D::Error> {
        Ok(from_value(&serde_json::Value::deserialize(d)?))
    }
}

/// Generate a random RFC 4122 version-4 UUID string (uppercase, like Foundation's `UUID`).
/// No `uuid` dependency: entropy comes from `RandomState`'s per-instance random keys, the clock,
/// the process id and a counter.
pub fn new_uuid() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut words = [0u64; 2];
    for (i, w) in words.iter_mut().enumerate() {
        let mut h = RandomState::new().build_hasher();
        h.write_u128(nanos);
        h.write_u64(n);
        h.write_u32(std::process::id());
        h.write_usize(i);
        *w = h.finish();
    }
    let mut bytes = [0u8; 16];
    bytes[..8].copy_from_slice(&words[0].to_le_bytes());
    bytes[8..].copy_from_slice(&words[1].to_le_bytes());
    format_uuid_bytes(bytes)
}

/// Deterministic UUID for a legacy Rust (non-UUID) id such as `norway-mens`, so migrated teams
/// get SwiftUI-valid ids and old references (folder match setups, missions) still resolve.
pub fn uuid_for_legacy_id(id: &str) -> String {
    if is_uuid(id) {
        return id.to_ascii_uppercase();
    }
    let fnv = |seed: u64| {
        let mut h = seed;
        for b in id.as_bytes() {
            h ^= *b as u64;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        h
    };
    let mut bytes = [0u8; 16];
    bytes[..8].copy_from_slice(&fnv(0xcbf2_9ce4_8422_2325).to_le_bytes());
    bytes[8..].copy_from_slice(&fnv(0x8422_2325_cbf2_9ce4).to_le_bytes());
    format_uuid_bytes(bytes)
}

fn format_uuid_bytes(mut bytes: [u8; 16]) -> String {
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|b| format!("{b:02X}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

/// True for a canonical 8-4-4-4-12 hex UUID string.
pub fn is_uuid(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 36
        && b.iter().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => *c == b'-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// Same id, comparing UUIDs case-insensitively and mapping legacy slugs to their UUID.
pub fn ids_match(a: &str, b: &str) -> bool {
    a == b || uuid_for_legacy_id(a).eq_ignore_ascii_case(&uuid_for_legacy_id(b))
}

/// sRGB kit colour helpers: `0xRRGGBB` ⇄ `[r, g, b]` in 0…1.
pub fn kit_hex_to_rgb(hex: u32) -> [f32; 3] {
    [
        ((hex >> 16) & 0xff) as f32 / 255.0,
        ((hex >> 8) & 0xff) as f32 / 255.0,
        (hex & 0xff) as f32 / 255.0,
    ]
}

pub fn kit_rgb_to_hex(rgb: [f32; 3]) -> u32 {
    let c = |v: f32| ((v.clamp(0.0, 1.0) * 255.0).round() as u32) & 0xff;
    (c(rgb[0]) << 16) | (c(rgb[1]) << 8) | c(rgb[2])
}

/// Normalizes a user-supplied tagging key to 2–4 lowercase ASCII letters (SwiftUI
/// `Team.sanitizedTaggingKey`). Single letters are rejected so they never collide with `h`
/// (home), `a` (away), `b` (startlist) or `f` (face); longer keys are truncated to 4 letters.
pub fn sanitized_tagging_key(raw: &str) -> Option<String> {
    let letters: String = raw
        .trim()
        .to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphabetic())
        .collect();
    if letters.chars().count() < 2 {
        return None;
    }
    Some(letters.chars().take(4).collect())
}

/// A team in the Teams library (SwiftUI `Team`), one JSON file per team.
///
/// Serialised exactly as SwiftUI writes `Teams/teams/<UUID>.json` (camelCase keys, kit colours
/// as `{r,g,b}`, dates as Foundation reference seconds). `shortCode`, `organization` and
/// `defaultKeywords` are Rust-only extras SwiftUI ignores; unknown keys round-trip in `extra`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Team {
    /// UUID string (uppercase). Legacy Rust slugs are mapped with [`uuid_for_legacy_id`].
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    /// "Home kit colour".
    #[serde(rename = "primaryColor", default)]
    pub primary_color: KitColor,
    /// Optional alternate (away/change) kit.
    #[serde(rename = "secondaryColor", default, skip_serializing_if = "Option::is_none")]
    pub secondary_color: Option<KitColor>,
    /// Optional goalkeeper kit.
    #[serde(rename = "goalkeeperColor", default, skip_serializing_if = "Option::is_none")]
    pub goalkeeper_color: Option<KitColor>,
    /// Sport; `None` reads as [`TeamSport::Other`] (see [`Team::effective_sport`]).
    #[serde(default, skip_serializing_if = "Option::is_none", with = "lenient_sport_serde")]
    pub sport: Option<TeamSport>,
    /// Women / men / mixed (SwiftUI `category`, PR #189). `None` is unspecified; absent in team
    /// files written before categories existed and omitted when unset.
    #[serde(default, skip_serializing_if = "Option::is_none", with = "lenient_category_serde")]
    pub category: Option<TeamCategory>,
    /// Optional 2–4 letter `@` mention prefix (e.g. `vg` → `@vg7`).
    #[serde(rename = "taggingKey", default, skip_serializing_if = "Option::is_none")]
    pub tagging_key: Option<String>,
    /// Roster players (SwiftUI `roster`).
    #[serde(rename = "roster", default)]
    pub members: Vec<TeamMember>,
    /// Coaches and other staff (SwiftUI `staff`, omitted when empty).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub staff: Vec<TeamStaffMember>,
    /// Optional flag-like emblem shown in place of the kit-colour dot (SwiftUI `emblem`, absent
    /// in older team files and omitted when unset, so existing revisions don't change).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emblem: Option<crate::team_emblem::TeamEmblem>,
    #[serde(rename = "createdAt", default, with = "apple_date_serde")]
    pub created_at: Option<chrono::DateTime<chrono::Utc>>,
    #[serde(rename = "updatedAt", default, with = "apple_date_serde")]
    pub updated_at: Option<chrono::DateTime<chrono::Utc>>,
    /// Rust-only: Photo Mechanic `\code\` prefix (e.g. "NOR"); defaults to the tagging key.
    #[serde(rename = "shortCode", default, skip_serializing_if = "String::is_empty")]
    pub short_code: String,
    /// Rust-only: organisation stamped into IPTC `OrganisationInImage`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub organization: String,
    /// Rust-only: keywords applied with the team.
    #[serde(rename = "defaultKeywords", default, skip_serializing_if = "Vec::is_empty")]
    pub default_keywords: Vec<String>,
    /// Display label for the sport (derived from `sport`, not persisted). Rust-only; formerly
    /// named `category`, which is now SwiftUI's women/men/mixed [`Team::category`].
    #[serde(skip)]
    pub sport_label: String,
    /// Keys this build doesn't model, preserved on rewrite.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

impl Default for Team {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            primary_color: KitColor::default(),
            secondary_color: None,
            goalkeeper_color: None,
            sport: None,
            tagging_key: None,
            members: Vec::new(),
            staff: Vec::new(),
            emblem: None,
            created_at: None,
            updated_at: None,
            short_code: String::new(),
            organization: String::new(),
            default_keywords: Vec::new(),
            sport_label: String::new(),
            category: None,
            extra: Default::default(),
        }
    }
}

impl Team {
    /// A blank team with a fresh UUID and SwiftUI's default home kit (0.2, 0.4, 0.9).
    pub fn new_blank(name: impl Into<String>) -> Self {
        let now = chrono::Utc::now();
        Self {
            id: new_uuid(),
            name: name.into(),
            created_at: Some(now),
            updated_at: Some(now),
            ..Default::default()
        }
    }

    /// The sport, defaulting legacy (unset) teams to `Other`.
    pub fn effective_sport(&self) -> TeamSport {
        self.sport.unwrap_or(TeamSport::Other)
    }

    /// Named staff in display order; blank rows are dropped (SwiftUI `effectiveStaff`).
    pub fn effective_staff(&self) -> Vec<&TeamStaffMember> {
        self.staff
            .iter()
            .filter(|s| !s.trimmed_name().is_empty())
            .collect()
    }

    /// Sanitized tagging key, or `None` when unset/invalid.
    pub fn effective_tagging_key(&self) -> Option<String> {
        self.tagging_key.as_deref().and_then(sanitized_tagging_key)
    }

    /// `@` mention tag for a roster number: `<key><n>` with a custom key, else
    /// `<fallback><n>` when a fallback prefix is given (SwiftUI `mentionTag`).
    pub fn mention_tag(&self, number: u32, fallback_prefix: Option<&str>) -> Option<String> {
        if let Some(key) = self.effective_tagging_key() {
            return Some(format!("{key}{number}"));
        }
        fallback_prefix
            .filter(|p| !p.is_empty())
            .map(|p| format!("{p}{number}"))
    }

    /// Primary kit as `0xRRGGBB` (swatches, PDF).
    #[allow(dead_code)] // See KitColor::to_hex.
    pub fn kit_color_hex(&self) -> u32 {
        self.primary_color.to_hex()
    }

    /// All configured kit colours (primary, alternate, goalkeeper), SwiftUI `kitColors`.
    pub fn kit_colors(&self) -> Vec<KitColor> {
        std::iter::once(self.primary_color)
            .chain(self.secondary_color)
            .chain(self.goalkeeper_color)
            .collect()
    }

    /// Outfield kits (primary and alternate), used by the kit check.
    pub fn outfield_kit_colors(&self) -> Vec<KitColor> {
        std::iter::once(self.primary_color).chain(self.secondary_color).collect()
    }

    /// First roster player wearing `number` (SwiftUI `player(forNumber:)`).
    pub fn player_for_number(&self, number: u32) -> Option<&TeamMember> {
        self.members.iter().find(|m| m.number_value() == Some(number))
    }

    /// Roster players sorted by `(number, name)` as SwiftUI lists them.
    pub fn sorted_players(&self) -> Vec<&TeamMember> {
        let mut players: Vec<&TeamMember> = self.members.iter().collect();
        players.sort_by(|a, b| {
            parse_number_key(&a.number)
                .cmp(&parse_number_key(&b.number))
                .then_with(|| a.name.cmp(&b.name))
        });
        players
    }

    /// Display title, falling back to "Untitled Team".
    pub fn display_name(&self) -> &str {
        let t = self.name.trim();
        if t.is_empty() { "Untitled Team" } else { t }
    }

    /// Bring a team read from disk (or an old Rust file) up to the current model. Idempotent:
    /// - members without a valid 0…9999 number move to `staff` (role defaults to "Coach");
    /// - members and staff without an id get one;
    /// - `sport_label` (display only) follows `sport`.
    pub fn normalize_loaded(&mut self) {
        if self.id.trim().is_empty() {
            self.id = new_uuid();
        }
        let mut players = Vec::with_capacity(self.members.len());
        for mut m in std::mem::take(&mut self.members) {
            if m.number_value().is_none() {
                if m.name.trim().is_empty() {
                    continue;
                }
                let already = self
                    .staff
                    .iter()
                    .any(|s| s.name.trim().eq_ignore_ascii_case(m.name.trim()));
                if !already {
                    let role = if !m.role.trim().is_empty() {
                        m.role.trim().to_string()
                    } else if !m.number.trim().is_empty() {
                        m.number.trim().to_string()
                    } else {
                        TeamStaffMember::DEFAULT_ROLE.to_string()
                    };
                    self.staff.push(TeamStaffMember {
                        id: if m.id.trim().is_empty() { new_uuid() } else { m.id },
                        name: m.name.trim().to_string(),
                        role,
                        extra: Default::default(),
                    });
                }
                continue;
            }
            if m.id.trim().is_empty() {
                m.id = new_uuid();
            }
            players.push(m);
        }
        self.members = players;
        for s in &mut self.staff {
            if s.id.trim().is_empty() {
                s.id = new_uuid();
            }
        }
        if self.sport_label.trim().is_empty()
            && let Some(sport) = self.sport
        {
            self.sport_label = sport.display_name().to_string();
        }
    }

    /// Merge roster text into the players by number (SwiftUI `RosterTextImporter.merge`): an
    /// existing number keeps its id and Known People link and takes the new name. Rows without
    /// a number but with a name become staff (Rust's `Name (Head Coach)` lines); rows with an
    /// out-of-range number are skipped. Returns the number of rows applied.
    pub fn merge_roster_text(&mut self, raw: &str) -> usize {
        let mut applied = 0;
        for parsed in parse_roster_lines(raw) {
            let name = parsed.name.trim();
            if name.is_empty() {
                continue;
            }
            if parsed.number.trim().is_empty() {
                let role = if parsed.role.trim().is_empty() {
                    TeamStaffMember::DEFAULT_ROLE.to_string()
                } else {
                    parsed.role.trim().to_string()
                };
                if let Some(existing) = self
                    .staff
                    .iter_mut()
                    .find(|s| s.name.trim().eq_ignore_ascii_case(name))
                {
                    existing.role = role;
                } else {
                    self.staff.push(TeamStaffMember::new(name, role));
                }
                applied += 1;
                continue;
            }
            let Some(number) = parsed.number_value() else {
                continue;
            };
            if let Some(existing) = self
                .members
                .iter_mut()
                .find(|m| m.number_value() == Some(number))
            {
                existing.name = name.to_string();
                if !parsed.role.trim().is_empty() {
                    existing.role = parsed.role.trim().to_string();
                }
                if !parsed.code.trim().is_empty() {
                    existing.code = parsed.code.trim().to_string();
                }
            } else {
                self.members.push(TeamMember {
                    id: new_uuid(),
                    number: number.to_string(),
                    name: name.to_string(),
                    role: parsed.role.trim().to_string(),
                    code: parsed.code.trim().to_string(),
                    ..Default::default()
                });
            }
            applied += 1;
        }
        sort_roster(&mut self.members);
        applied
    }

    /// Editor save rules (SwiftUI `TeamEditorView` save): trim the name, drop players and staff
    /// with blank names, sort the roster by number.
    pub fn cleaned_for_save(&self) -> Team {
        let mut t = self.clone();
        t.name = t.name.trim().to_string();
        t.members.retain(|m| !m.name.trim().is_empty());
        for m in &mut t.members {
            m.name = m.name.trim().to_string();
            m.number = m.number.trim().to_string();
        }
        sort_roster(&mut t.members);
        t.staff.retain(|s| !s.name.trim().is_empty());
        for s in &mut t.staff {
            s.name = s.name.trim().to_string();
        }
        t
    }
}

/// Returns `incoming` with `known_person_id` links preserved from `existing` (SwiftUI
/// `Team.preservingFaceLinks`): a unique normalized-name match first (number changes keep the
/// link), then an unclaimed match on the same number (spelling fixes keep the link).
pub fn preserving_face_links(incoming: &[TeamMember], existing: &[TeamMember]) -> Vec<TeamMember> {
    let linked: Vec<&TeamMember> = existing.iter().filter(|m| m.known_person_id.is_some()).collect();
    let mut result = incoming.to_vec();
    if linked.is_empty() {
        return result;
    }
    let norm = |s: &str| s.trim().to_lowercase();
    let mut claimed: HashSet<String> = HashSet::new();
    for m in result.iter_mut().filter(|m| m.known_person_id.is_none()) {
        let key = norm(&m.name);
        if key.is_empty() {
            continue;
        }
        let matches: Vec<&&TeamMember> = linked.iter().filter(|e| norm(&e.name) == key).collect();
        if matches.len() == 1 && !claimed.contains(&matches[0].id) {
            m.known_person_id = matches[0].known_person_id.clone();
            claimed.insert(matches[0].id.clone());
        }
    }
    for m in result.iter_mut().filter(|m| m.known_person_id.is_none()) {
        let Some(n) = m.number_value() else { continue };
        if let Some(e) = linked.iter().find(|e| e.number_value() == Some(n))
            && !claimed.contains(&e.id)
        {
            m.known_person_id = e.known_person_id.clone();
            claimed.insert(e.id.clone());
        }
    }
    result
}

/// A resolved roster member along with its owning team context.
#[derive(Debug, Clone, PartialEq)]
pub struct TeamMemberMatch {
    pub team_id: String,
    pub team_name: String,
    pub team_short_code: String,
    pub organization: String,
    pub is_active_team: bool,
    pub member: TeamMember,
}

impl TeamMemberMatch {
    /// Compact label for autocomplete rows, e.g. `#9 Erling Braut Haaland (NOR)`.
    pub fn display_label(&self) -> String {
        let num = if self.member.number.trim().is_empty() {
            String::new()
        } else {
            format!("#{} ", self.member.number.trim())
        };
        let tag = if !self.team_short_code.trim().is_empty() {
            format!(" ({})", self.team_short_code.trim())
        } else if !self.team_name.trim().is_empty() {
            format!(" ({})", self.team_name.trim())
        } else {
            String::new()
        };
        format!("{num}{}{tag}", self.member.name)
    }
}

/// In-memory Teams library, persisted one file per team in SwiftUI's
/// `Teams/teams/<UUID>.json` (see `team_storage`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct TeamStore {
    pub teams: Vec<Team>,
    /// Legacy Rust "active" teams (in memory only; SwiftUI has no equivalent and the folder's
    /// match setup drives roster lookups). Kept for the bare-number lookup fallback.
    pub active_team_ids: Vec<String>,
    /// Teams deleted in memory since load; `save_team_store` writes a tombstone for each.
    #[serde(skip)]
    pub deleted_ids: Vec<String>,
    /// Ids with a tombstone on disk; new and imported teams never reuse them.
    #[serde(skip)]
    pub tombstoned_ids: HashSet<String>,
}

impl TeamStore {
    pub fn is_active(&self, team_id: &str) -> bool {
        self.active_team_ids.iter().any(|id| id == team_id)
    }

    pub fn toggle_active(&mut self, team_id: &str) -> bool {
        if let Some(pos) = self.active_team_ids.iter().position(|id| id == team_id) {
            self.active_team_ids.remove(pos);
            false
        } else {
            if self.teams.iter().any(|t| t.id == team_id) {
                self.active_team_ids.push(team_id.to_string());
                return true;
            }
            false
        }
    }

    pub fn active_teams(&self) -> Vec<&Team> {
        self.teams
            .iter()
            .filter(|t| self.is_active(&t.id))
            .collect()
    }

    /// Group all teams by sport (display name), in `TeamSport` order.
    #[allow(dead_code)] // For the Teams library's sport sections (S14).
    pub fn teams_grouped_by_sport(&self) -> Vec<(TeamSport, Vec<&Team>)> {
        TeamSport::ALL
            .into_iter()
            .filter_map(|sport| {
                let teams: Vec<&Team> = self
                    .teams
                    .iter()
                    .filter(|t| t.effective_sport() == sport)
                    .collect();
                (!teams.is_empty()).then_some((sport, teams))
            })
            .collect()
    }

    /// Team by id (UUIDs compare case-insensitively; legacy Rust slugs resolve to their
    /// migrated UUID).
    pub fn team(&self, id: &str) -> Option<&Team> {
        self.teams
            .iter()
            .find(|t| t.id == id)
            .or_else(|| self.teams.iter().find(|t| ids_match(&t.id, id)))
    }

    pub fn team_mut(&mut self, id: &str) -> Option<&mut Team> {
        let pos = self
            .teams
            .iter()
            .position(|t| t.id == id)
            .or_else(|| self.teams.iter().position(|t| ids_match(&t.id, id)))?;
        self.teams.get_mut(pos)
    }

    /// Insert or replace a team by id, stamping `updated_at` (and `created_at` when new).
    /// A team whose id was deleted (tombstoned) gets a fresh id, as SwiftUI's `upsert` does.
    /// Returns the stored id.
    pub fn upsert_team(&mut self, mut team: Team) -> String {
        let now = chrono::Utc::now();
        if team.id.trim().is_empty() || self.tombstoned_ids.contains(&team.id) {
            team.id = self.fresh_team_id();
        }
        team.updated_at = Some(now);
        if team.created_at.is_none() {
            team.created_at = Some(now);
        }
        let id = team.id.clone();
        if let Some(existing) = self.teams.iter_mut().find(|t| t.id == id) {
            *existing = team;
        } else {
            self.teams.push(team);
            self.sort_teams();
        }
        id
    }

    /// Sort teams by name, case-insensitive (SwiftUI library order).
    pub fn sort_teams(&mut self) {
        self.teams
            .sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    }

    fn fresh_team_id(&self) -> String {
        loop {
            let id = new_uuid();
            if !self.tombstoned_ids.contains(&id) && !self.teams.iter().any(|t| t.id == id) {
                return id;
            }
        }
    }

    /// Export teams as a SwiftUI-compatible `TeamLibraryBundle` JSON (camelCase,
    /// `schemaVersion: 1`, Known People links stripped).
    pub fn export_bundle_json(&self, team_ids: Option<&[String]>) -> anyhow::Result<String> {
        let teams: Vec<Team> = match team_ids {
            Some(ids) => self
                .teams
                .iter()
                .filter(|t| ids.iter().any(|id| id == &t.id))
                .cloned()
                .collect(),
            None => self.teams.clone(),
        };
        crate::team_storage::export_bundle_json(&teams, chrono::Utc::now())
    }

    /// Import a team bundle (SwiftUI `TeamLibraryBundle`, a bare team array, a single team, or
    /// the older Rust snake_case bundle) with the chosen conflict strategy.
    /// Returns `(imported_count, skipped_count)`.
    pub fn import_bundle_json(
        &mut self,
        json: &str,
        strategy: crate::team_storage::ImportConflictStrategy,
    ) -> anyhow::Result<(usize, usize)> {
        let incoming = crate::team_storage::decode_bundle_teams(json)?;
        let total = incoming.len();
        let prepared = crate::team_storage::prepare_import(
            &incoming,
            &self.teams,
            strategy,
            chrono::Utc::now(),
        );
        let imported = prepared.len();
        for team in prepared {
            self.upsert_team(team);
        }
        Ok((imported, total.saturating_sub(imported)))
    }
}

impl TeamStore {

    /// Create a new team with a fresh UUID and return its id. The sport is derived from
    /// `category`, the tagging key from `short_code`.
    #[cfg_attr(not(test), allow(dead_code))] // Its form left with the Teams drawer.
    pub fn create_team(
        &mut self,
        name: String,
        short_code: String,
        category: String,
        organization: String,
    ) -> String {
        let mut team = Team::new_blank(name.trim());
        team.id = self.fresh_team_id();
        team.short_code = short_code.trim().to_ascii_uppercase();
        team.tagging_key = sanitized_tagging_key(&team.short_code);
        team.sport = TeamSport::from_category(&category);
        team.sport_label = category.trim().to_string();
        team.organization = organization.trim().to_string();
        team.normalize_loaded();
        let id = team.id.clone();
        self.teams.push(team);
        id
    }

    /// Remove a team; `save_team_store` tombstones its file.
    pub fn delete_team(&mut self, team_id: &str) -> bool {
        let before = self.teams.len();
        self.teams.retain(|t| t.id != team_id);
        self.active_team_ids.retain(|id| id != team_id);
        let removed = self.teams.len() != before;
        if removed && !self.deleted_ids.iter().any(|id| id == team_id) {
            self.deleted_ids.push(team_id.to_string());
        }
        removed
    }

    /// Remove the staff entry at `index` (TeamsLibraryView's "Remove from staff").
    pub fn remove_staff(&mut self, team_id: &str, index: usize) -> bool {
        let Some(team) = self.team_mut(team_id) else {
            return false;
        };
        if index < team.staff.len() {
            team.staff.remove(index);
            true
        } else {
            false
        }
    }

    /// Parse multiline roster text and merge it into `team_id` by number
    /// (see [`Team::merge_roster_text`]). Returns the number of applied rows.
    pub fn import_roster_text(&mut self, team_id: &str, raw: &str) -> usize {
        match self.teams.iter_mut().find(|t| t.id == team_id) {
            Some(team) => team.merge_roster_text(raw),
            None => 0,
        }
    }

    /// Resolve a quick roster code such as `nor9`, `#9`, `9`, or an explicit member `code`.
    /// Active teams are prioritized over inactive teams.
    pub fn lookup_code(&self, raw_input: &str) -> Option<TeamMemberMatch> {
        let q = raw_input.trim();
        if q.is_empty() {
            return None;
        }
        let q_lower = q.to_ascii_lowercase();
        let bare_num = q_lower.strip_prefix('#').unwrap_or(&q_lower);
        let is_number_query =
            q.starts_with('#') || (!bare_num.is_empty() && bare_num.chars().all(|c| c.is_ascii_digit()));

        // Pass 1: active teams first, Pass 2: all other teams
        for active_only in [true, false] {
            for team in &self.teams {
                let active = self.is_active(&team.id);
                if active != active_only {
                    continue;
                }
                let sc = team.short_code.trim().to_ascii_lowercase();
                for m in &team.members {
                    // Explicit code match
                    if !m.code.trim().is_empty() && m.code.trim().eq_ignore_ascii_case(q) {
                        return Some(self.make_match(team, active, m));
                    }
                    // <short_code><number> or <short_code>-<number> or <short_code> <number>
                    let num = m.number.trim().to_ascii_lowercase();
                    if !sc.is_empty() && !num.is_empty() {
                        if q_lower == format!("{sc}{num}")
                            || q_lower == format!("{sc}-{num}")
                            || q_lower == format!("{sc} {num}")
                        {
                            return Some(self.make_match(team, active, m));
                        }
                    }
                    // Bare jersey number (`9` or `#9`) — only auto-resolve from active teams
                    // (or if there is only one team total)
                    if is_number_query
                        && !num.is_empty()
                        && num == bare_num
                        && (active || self.active_team_ids.is_empty() && self.teams.len() == 1)
                    {
                        return Some(self.make_match(team, active, m));
                    }
                }
            }
        }
        None
    }

    /// Search team members for live autocomplete (Person Shown & Face Cluster renaming).
    /// Prioritizes active teams and exact code/number prefix matches.
    pub fn search_members(&self, query: &str, limit: usize) -> Vec<TeamMemberMatch> {
        let q = query.trim().to_ascii_lowercase();
        let q_no_hash = q.strip_prefix('#').unwrap_or(&q);
        let mut scored: Vec<(u8, TeamMemberMatch)> = Vec::new();
        let mut seen_names: HashSet<String> = HashSet::new();

        for team in &self.teams {
            let active = self.is_active(&team.id);
            let sc = team.short_code.trim().to_ascii_lowercase();
            let team_name_lc = team.name.to_ascii_lowercase();
            let staff_as_members: Vec<TeamMember> = team
                .effective_staff()
                .into_iter()
                .map(|s| TeamMember {
                    id: s.id.clone(),
                    name: s.name.trim().to_string(),
                    role: s.display_role().to_string(),
                    ..Default::default()
                })
                .collect();

            for m in team.members.iter().chain(staff_as_members.iter()) {
                let name_lc = m.name.to_ascii_lowercase();
                let num_lc = m.number.trim().to_ascii_lowercase();
                let eff_code = m.effective_code(&team.short_code);

                let rank = if q.is_empty() {
                    if active { 1 } else { 5 }
                } else if !eff_code.is_empty() && eff_code == q {
                    0
                } else if !num_lc.is_empty() && num_lc == q_no_hash {
                    if active { 0 } else { 2 }
                } else if (!eff_code.is_empty() && eff_code.starts_with(&q))
                    || name_lc.starts_with(&q)
                {
                    if active { 1 } else { 3 }
                } else if name_lc.contains(&q)
                    || (!sc.is_empty() && sc.contains(&q))
                    || team_name_lc.contains(&q)
                    || m.role.to_ascii_lowercase().contains(&q)
                {
                    if active { 2 } else { 4 }
                } else {
                    continue;
                };

                let dedup_key = format!("{}::{}", team.id, name_lc);
                if seen_names.insert(dedup_key) {
                    scored.push((rank, self.make_match(team, active, m)));
                }
            }
        }

        scored.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| b.1.is_active_team.cmp(&a.1.is_active_team))
                .then_with(|| {
                    parse_number_key(&a.1.member.number).cmp(&parse_number_key(&b.1.member.number))
                })
                .then_with(|| a.1.member.name.cmp(&b.1.member.name))
        });
        scored.truncate(limit);
        scored.into_iter().map(|(_, m)| m).collect()
    }

    /// Expand Photo Mechanic-style `\code\` inline roster replacements inside captions/headlines.
    /// E.g. `\nor9\ celebrates after scoring` -> `Erling Braut Haaland celebrates after scoring`.
    pub fn expand_inline_codes(&self, input: &str) -> String {
        if !input.contains('\\') {
            return input.to_string();
        }
        let mut out = String::with_capacity(input.len());
        let mut rest = input;
        while let Some(start) = rest.find('\\') {
            out.push_str(&rest[..start]);
            let after_start = &rest[start + 1..];
            if let Some(end) = after_start.find('\\') {
                let token = &after_start[..end];
                if !token.is_empty()
                    && !token.contains('\n')
                    && let Some(matched) = self.lookup_code(token)
                {
                    out.push_str(&matched.member.name);
                } else {
                    out.push('\\');
                    out.push_str(token);
                    out.push('\\');
                }
                rest = &after_start[end + 1..];
            } else {
                out.push_str(&rest[start..]);
                return out;
            }
        }
        out.push_str(rest);
        out
    }

    /// Export a team's roster as Photo Mechanic-compatible TSV (`code\tFull Name`).
    pub fn export_team_tsv(&self, team_id: &str) -> Option<String> {
        let team = self.teams.iter().find(|t| t.id == team_id)?;
        let mut lines = Vec::with_capacity(team.members.len() + 1);
        lines.push(format!("# {} ({})", team.name, team.short_code));
        for m in &team.members {
            let code = m.effective_code(&team.short_code);
            let role_part = if m.role.trim().is_empty() {
                String::new()
            } else {
                format!("\t{}", m.role.trim())
            };
            lines.push(format!("{code}\t{}{role_part}", m.name));
        }
        for s in team.effective_staff() {
            lines.push(format!("\t{}\t{}", s.name.trim(), s.display_role()));
        }
        Some(lines.join("\n"))
    }

    fn make_match(&self, team: &Team, active: bool, member: &TeamMember) -> TeamMemberMatch {
        TeamMemberMatch {
            team_id: team.id.clone(),
            team_name: team.name.clone(),
            team_short_code: team.short_code.clone(),
            organization: team.organization.clone(),
            is_active_team: active,
            member: member.clone(),
        }
    }
}

fn parse_number_key(s: &str) -> (u8, u32, String) {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        (2, u32::MAX, String::new())
    } else if let Ok(n) = trimmed.parse::<u32>() {
        (0, n, trimmed.to_string())
    } else {
        (1, u32::MAX, trimmed.to_ascii_lowercase())
    }
}

pub fn sort_roster(members: &mut [TeamMember]) {
    members.sort_by(|a, b| {
        parse_number_key(&a.number)
            .cmp(&parse_number_key(&b.number))
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    });
}

/// Parse multiline roster text supporting common sports & editorial formats:
/// - `9\tErling Braut Haaland\tForward` (TSV / Photo Mechanic)
/// - `nor9\tErling Braut Haaland` (code-replacement TSV)
/// - `9, Erling Braut Haaland, Forward` (CSV)
/// - `9; Erling Braut Haaland; Forward` (semicolon CSV)
/// - `#9 - Erling Braut Haaland (Forward)` or `9 Erling Braut Haaland`
pub fn parse_roster_lines(raw: &str) -> Vec<TeamMember> {
    let mut out = Vec::new();
    let raw = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    for line in raw.lines() {
        let trimmed = line.trim().trim_start_matches('\u{feff}').trim();
        if trimmed.is_empty() || trimmed.starts_with("//") {
            continue;
        }
        // Treat `# ...` as comment only when followed by space or non-digit (so `#9 Name` still parses!)
        if let Some(after_hash) = trimmed.strip_prefix('#') {
            let first = after_hash.chars().next();
            if !first.map(|c| c.is_ascii_digit()).unwrap_or(false) {
                continue;
            }
        }

        // Delimited formats: TSV, CSV, or semicolon
        let delim = if trimmed.contains('\t') {
            Some('\t')
        } else if trimmed.contains(';') {
            Some(';')
        } else if trimmed.contains(',') {
            Some(',')
        } else {
            None
        };

        if let Some(sep) = delim {
            let parts: Vec<&str> = trimmed.split(sep).map(str::trim).collect();
            if parts.len() >= 2 && !parts[1].is_empty() {
                let first = parts[0].trim_start_matches('#');
                let role = parts.get(2).copied().unwrap_or("").to_string();
                let (number, code) = if !first.is_empty()
                    && first.chars().all(|c| c.is_ascii_digit())
                {
                    (first.to_string(), String::new())
                } else if !first.is_empty() && first.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
                    // Could be a Photo Mechanic code like `nor9` — extract trailing digits as number too
                    let digits: String = first
                        .chars()
                        .rev()
                        .take_while(|c| c.is_ascii_digit())
                        .collect::<String>()
                        .chars()
                        .rev()
                        .collect();
                    (digits, first.to_string())
                } else {
                    (String::new(), String::new())
                };
                out.push(TeamMember {
                    number,
                    name: parts[1].to_string(),
                    role,
                    code,
                    ..Default::default()
                });
                continue;
            }
        }

        // Space-separated format: `#9 - Erling Braut Haaland (Forward)` or `9 Erling Braut Haaland`
        let cleaned = trimmed.trim_start_matches('#').trim();
        let mut tokens = cleaned.splitn(2, char::is_whitespace);
        let first = tokens.next().unwrap_or("");
        let rest = tokens
            .next()
            .unwrap_or("")
            .trim()
            .trim_start_matches('-')
            .trim_start_matches('–')
            .trim();

        let (number, mut name_raw) = if !rest.is_empty()
            && first.len() <= 4
            && first.chars().all(|c| c.is_ascii_digit())
        {
            (first.to_string(), rest.to_string())
        } else {
            (String::new(), cleaned.to_string())
        };

        // Extract optional trailing `(Role)`
        let mut role = String::new();
        if name_raw.ends_with(')')
            && let Some(open) = name_raw.rfind('(')
        {
            let inside = name_raw[open + 1..name_raw.len() - 1].trim().to_string();
            let before = name_raw[..open].trim().to_string();
            if !before.is_empty() && !inside.is_empty() {
                role = inside;
                name_raw = before;
            }
        }

        if !name_raw.is_empty() {
            out.push(TeamMember {
                number,
                name: name_raw,
                role,
                code: String::new(),
                ..Default::default()
            });
        }
    }
    out
}

#[cfg(test)]
pub fn default_team_store() -> TeamStore {
    let nor = Team {
        id: "6F1E5D2C-3B4A-4C5D-8E6F-7A8B9C0D1E2F".to_string(),
        name: "Norway National Team".to_string(),
        short_code: "NOR".to_string(),
        sport_label: "Football".to_string(),
        organization: "Norges Fotballforbund".to_string(),
        default_keywords: vec![
            "football".to_string(),
            "norway".to_string(),
            "landslaget".to_string(),
        ],
        primary_color: KitColor::from_hex(0xdc2626),
        sport: Some(TeamSport::Football),
        members: vec![
            TeamMember {
                number: "1".into(),
                name: "Ørjan Håskjold Nyland".into(),
                role: "Goalkeeper".into(),
                code: String::new(),
                ..Default::default()
            },
            TeamMember {
                number: "8".into(),
                name: "Sander Berge".into(),
                role: "Midfielder".into(),
                code: String::new(),
                ..Default::default()
            },
            TeamMember {
                number: "9".into(),
                name: "Erling Braut Haaland".into(),
                role: "Forward".into(),
                code: String::new(),
                ..Default::default()
            },
            TeamMember {
                number: "10".into(),
                name: "Martin Ødegaard".into(),
                role: "Midfielder (C)".into(),
                code: String::new(),
                ..Default::default()
            },
            TeamMember {
                number: "11".into(),
                name: "Alexander Sørloth".into(),
                role: "Forward".into(),
                code: String::new(),
                ..Default::default()
            },
            TeamMember {
                number: "20".into(),
                name: "Antonio Nusa".into(),
                role: "Winger".into(),
                code: String::new(),
                ..Default::default()
            },
        ],
        ..Default::default()
    };

    let press = Team {
        id: "0D1E2F3A-4B5C-4D6E-9F70-8192A3B4C5D6".to_string(),
        name: "Editorial & Event VIPs".to_string(),
        short_code: "VIP".to_string(),
        sport_label: "Editorial".to_string(),
        organization: String::new(),
        default_keywords: vec!["editorial".to_string(), "press".to_string()],
        primary_color: KitColor::from_hex(0x2563eb),
        sport: Some(TeamSport::Other),
        members: vec![
            TeamMember {
                number: "1".into(),
                name: "Anna Berg".into(),
                role: "Keynote Speaker".into(),
                code: String::new(),
                ..Default::default()
            },
            TeamMember {
                number: "2".into(),
                name: "Jonathan Holm".into(),
                role: "Host".into(),
                code: String::new(),
                ..Default::default()
            },
        ],
        ..Default::default()
    };

    let mut store = TeamStore {
        teams: vec![nor, press],
        active_team_ids: vec!["6F1E5D2C-3B4A-4C5D-8E6F-7A8B9C0D1E2F".to_string()],
        ..Default::default()
    };
    for team in &mut store.teams {
        team.normalize_loaded();
    }
    store
}

/// Load the Teams library from SwiftUI's location (`SharedLibrary::Teams`, local or iCloud),
/// migrating the legacy Rust `teams.json` once.
pub fn load_team_store() -> TeamStore {
    crate::team_storage::load_team_store_from(&crate::team_storage::library_root())
}

/// Persist changed teams (one file each, atomically) and tombstones for deleted teams. Teams
/// unchanged since they were loaded or last saved are not rewritten, so edits made meanwhile by
/// SwiftUI or the MCP server survive.
pub fn save_team_store(store: &TeamStore) {
    if let Err(e) =
        crate::team_storage::save_team_store_to(&crate::team_storage::library_root(), store)
    {
        eprintln!("Failed to save Teams library: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_multiple_roster_formats() {
        let input = "\
# Comment line
9\tErling Braut Haaland\tForward
10, Martin Ødegaard, Midfielder
#11 - Alexander Sørloth (Forward)
nor20\tAntonio Nusa\tWinger
8 Sander Berge
Ståle Solbakken (Head Coach)
";
        let members = parse_roster_lines(input);
        assert_eq!(members.len(), 6);
        assert_eq!(members[0].number, "9");
        assert_eq!(members[0].name, "Erling Braut Haaland");
        assert_eq!(members[0].role, "Forward");
        assert_eq!(members[1].number, "10");
        assert_eq!(members[1].name, "Martin Ødegaard");
        assert_eq!(members[2].number, "11");
        assert_eq!(members[2].name, "Alexander Sørloth");
        assert_eq!(members[2].role, "Forward");
        assert_eq!(members[3].number, "20");
        assert_eq!(members[3].code, "nor20");
        assert_eq!(members[4].number, "8");
        assert_eq!(members[4].name, "Sander Berge");
        assert_eq!(members[5].number, "");
        assert_eq!(members[5].name, "Ståle Solbakken");
        assert_eq!(members[5].role, "Head Coach");
    }

    #[test]
    fn lookup_search_and_inline_code_expansion_work() {
        let store = default_team_store();

        // Active team bare number + short code lookups
        let m1 = store.lookup_code("9").expect("bare number resolves on active team");
        assert_eq!(m1.member.name, "Erling Braut Haaland");
        let m2 = store.lookup_code("nor10").expect("short_code+number resolves");
        assert_eq!(m2.member.name, "Martin Ødegaard");
        let m3 = store.lookup_code("vip1").expect("inactive team short_code resolves");
        assert_eq!(m3.member.name, "Anna Berg");

        // Inline Photo Mechanic style \code\ expansion
        let expanded = store.expand_inline_codes(
            "\\nor9\\ and \\nor10\\ celebrate; \\unknown\\ stays untouched.",
        );
        assert_eq!(
            expanded,
            "Erling Braut Haaland and Martin Ødegaard celebrate; \\unknown\\ stays untouched."
        );

        // Search prioritizes active team
        let hits = store.search_members("1", 5);
        assert!(!hits.is_empty());
        assert_eq!(hits[0].team_short_code, "NOR");
        assert_eq!(hits[0].member.number, "1");
    }

    #[test]
    fn remove_staff_drops_only_the_indexed_entry() {
        let mut store = TeamStore::default();
        let tid = store.create_team("Brann".into(), "BRA".into(), "Football".into(), "".into());
        store.team_mut(&tid).unwrap().staff = vec![
            TeamStaffMember::new("Eirik Horneland", "Head coach"),
            TeamStaffMember::new("Assistant", ""),
        ];
        assert!(!store.remove_staff(&tid, 2));
        assert!(store.remove_staff(&tid, 0));
        let staff = &store.team(&tid).unwrap().staff;
        assert_eq!(staff.len(), 1);
        assert_eq!(staff[0].display_role(), TeamStaffMember::DEFAULT_ROLE);
        assert!(!store.remove_staff("missing", 0));
    }

    #[test]
    fn create_import_toggle_and_export_roundtrip() {
        let mut store = TeamStore::default();
        let tid = store.create_team(
            "Rosenborg BK".into(),
            "rbk".into(),
            "Football".into(),
            "Rosenborg Ballklub".into(),
        );
        assert_eq!(store.teams[0].short_code, "RBK");
        assert!(store.toggle_active(&tid));
        assert!(store.is_active(&tid));

        let imported = store.import_roster_text(&tid, "11, Ole Sæter, Forward\n1, Sander Tangvik, GK");
        assert_eq!(imported, 2);
        assert_eq!(store.teams[0].members[0].number, "1");
        assert_eq!(store.teams[0].members[1].number, "11");

        let tsv = store.export_team_tsv(&tid).unwrap();
        assert!(tsv.contains("rbk1\tSander Tangvik\tGK"));
        assert!(tsv.contains("rbk11\tOle Sæter\tForward"));

        assert!(store.delete_team(&tid));
        assert!(store.teams.is_empty());
        assert!(store.active_team_ids.is_empty());
    }

    #[test]
    fn parse_roster_lines_strips_utf8_bom() {
        let raw = "\u{feff}9\tErling Braut Haaland\tForward\n10\tMartin Ødegaard\tMidfielder\n";
        let members = parse_roster_lines(raw);
        assert_eq!(members.len(), 2);
        assert_eq!(members[0].number, "9");
        assert_eq!(members[0].name, "Erling Braut Haaland");
        assert_eq!(members[0].role, "Forward");
        assert_eq!(members[1].number, "10");
    }

    #[test]
    fn team_bundle_json_export_import_and_sport_grouping() {
        let mut src = TeamStore::default();
        let t1 = src.create_team(
            "Norway".to_string(),
            "NOR".to_string(),
            "Football".to_string(),
            "NFF".to_string(),
        );
        src.import_roster_text(&t1, "9\tErling Haaland\tForward");
        src.create_team(
            "Vipers".to_string(),
            "VIP".to_string(),
            "Handball".to_string(),
            "NHF".to_string(),
        );

        let grouped = src.teams_grouped_by_sport();
        let count = |sport: TeamSport| {
            grouped.iter().find(|(s, _)| *s == sport).map(|(_, v)| v.len())
        };
        assert_eq!(count(TeamSport::Football), Some(1));
        assert_eq!(count(TeamSport::Handball), Some(1));

        let json = src.export_bundle_json(None).unwrap();
        let mut dst = TeamStore::default();
        dst.create_team(
            "Norway".to_string(),
            "NOR".to_string(),
            "Football".to_string(),
            "Old".to_string(),
        );

        // Skip the team that matches by name and sport, import the new one.
        use crate::team_storage::ImportConflictStrategy;
        let (imp, skip) = dst.import_bundle_json(&json, ImportConflictStrategy::SkipExisting).unwrap();
        assert_eq!((imp, skip), (1, 1));
        assert_eq!(dst.teams.len(), 2);

        // Updating existing teams refreshes the Norway roster in place.
        let (imp2, skip2) = dst
            .import_bundle_json(&json, ImportConflictStrategy::UpdateExistingPreservingFaces)
            .unwrap();
        assert_eq!((imp2, skip2), (2, 0));
        assert_eq!(dst.teams.len(), 2);
        let norway = dst.teams.iter().find(|t| t.name == "Norway").unwrap();
        assert_eq!(norway.members.len(), 1);
        assert_eq!(norway.organization, "NFF", "a non-empty incoming organization wins");
    }

    #[test]
    fn roster_pdf_export_works() {
        let mut store = TeamStore::default();
        let home_id = store.create_team(
            "Bodø/Glimt".into(),
            "BG".into(),
            "Football".into(),
            "Eliteserien".into(),
        );
        store.teams[0].primary_color = KitColor::from_hex(0xeab308);
        let mut lines = String::new();
        for n in 1..=36 {
            lines.push_str(&format!("{n}\tPlayer {n}\tMidfielder\n"));
        }
        store.import_roster_text(&home_id, &lines);

        // Multi-page A4 2-column Roster PDF with embedded face thumbnail
        let thumb = RgbImage::from_fn(24, 24, |_, _| image::Rgb([210, 175, 145]));
        let pdf = export_team_roster_pdf(&store.teams[0], "2026-12-26", |m| {
            (m.number == "1").then(|| thumb.clone())
        })
        .unwrap();
        assert!(pdf.starts_with(b"%PDF-1.4\n"));
        let s = String::from_utf8_lossy(&pdf);
        assert!(s.contains("36 players"));
        assert!(s.contains("/Subtype /Image"));
        assert!(s.ends_with("%%EOF\n"));
    }
    /// SwiftUI `TeamCategoryTests.splitsTrailingCategory` (PR #189).
    #[test]
    fn splits_trailing_category() {
        let split = |n: &str| TeamCategory::split_trailing_category(n);
        assert_eq!(split("Norge (Kvinner)"), Some(("Norge".to_string(), TeamCategory::Women)));
        assert_eq!(split("Montenegro (Women) ").map(|s| s.1), Some(TeamCategory::Women));
        assert_eq!(split("Brann Herrer"), Some(("Brann".to_string(), TeamCategory::Men)));
        assert_eq!(split("Norway Men").map(|s| s.1), Some(TeamCategory::Men));
        assert_eq!(split("Norway Women").map(|s| s.1), Some(TeamCategory::Women));
        assert_eq!(split("Deutschland Männer").map(|s| s.1), Some(TeamCategory::Men));
        assert_eq!(split("Norge - mixed"), Some(("Norge".to_string(), TeamCategory::Mixed)));
        assert_eq!(split("Manchester United"), None);
        assert_eq!(split("Yemen"), None);
        assert_eq!(split("(Women)"), None);
    }

    /// SwiftUI `TeamCategoryTests.categoryMetadataWords`.
    #[test]
    fn category_metadata_words() {
        assert_eq!(TeamCategory::Women.metadata_word(None), "women");
        assert_eq!(TeamCategory::Women.metadata_word(Some("nb")), "kvinner");
        assert_eq!(TeamCategory::Men.metadata_word(Some("no")), "menn");
        assert_eq!(TeamCategory::Men.metadata_word(Some("nb-NO")), "menn");
        assert_eq!(TeamCategory::Men.metadata_word(Some("nb_NO")), "menn");
        assert_eq!(TeamCategory::Women.metadata_word(Some("de")), "Frauen");
        assert_eq!(TeamCategory::Mixed.metadata_word(Some("fr")), "mixte");
        assert_eq!(TeamCategory::Women.metadata_word(Some("xx")), "women");
    }

    #[test]
    fn individual_sports_have_no_opponent() {
        for sport in TeamSport::ALL {
            assert_eq!(
                sport.is_team_sport(),
                !matches!(sport, TeamSport::Athletics | TeamSport::Cycling)
            );
        }
    }
}

// =============================================================================
// Pure-Rust Roster PDF Exporter (matching SwiftUI RosterPDFExporter)
// =============================================================================

/// Render a team roster to an A4 2-column balanced PDF with team header, kit-color swatch,
/// alternating player rows, jersey numbers, names, roles, and optional embedded face thumbnails.
pub fn export_team_roster_pdf(
    team: &Team,
    exported_date: &str,
    face_thumb: impl Fn(&TeamMember) -> Option<RgbImage>,
) -> Result<Vec<u8>> {
    let mut players = team.members.clone();
    players.sort_by(|a, b| {
        let na = a.number.trim().parse::<u32>().ok();
        let nb = b.number.trim().parse::<u32>().ok();
        match (na, nb) {
            (Some(x), Some(y)) => x.cmp(&y),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => a.name.cmp(&b.name),
        }
    });

    let title = if team.name.trim().is_empty() {
        "Untitled Team"
    } else {
        team.name.trim()
    };
    let mut doc = PdfDocument::new(
        format!("{title} — Roster"),
        "Aagedal Photo Agent",
        "Aagedal Photo Agent Rust",
    );

    let margin = 48.0f32;
    let row_h = 38.0f32;
    let row_gap = 6.0f32;
    let gutter = 22.0f32;
    let pitch = row_h + row_gap;

    let ink = (0.11, 0.11, 0.12);
    let subtle = (0.45, 0.45, 0.47);
    let hairline = (0.82, 0.82, 0.84);
    let row_fill = (0.96, 0.96, 0.97);
    let row_fill_alt = (0.92, 0.92, 0.94);
    let placeholder_fill = (0.88, 0.88, 0.90);

    let swatch_rgb = (
        team.primary_color.r as f32,
        team.primary_color.g as f32,
        team.primary_color.b as f32,
    );

    let mut idx = 0usize;
    let mut is_first_page = true;

    while idx < players.len() || is_first_page {
        let page = doc.add_page(PdfPageFormat::A4);
        let (pw, ph) = doc.page_size(page);
        let content_w = pw - margin * 2.0;
        let col_w = (content_w - gutter) / 2.0;
        let mut body_top = ph - margin;

        if is_first_page {
            // Kit color swatch + bold title + subtitle + divider
            doc.fill_rounded_rect(page, margin, body_top - 22.0, 22.0, 22.0, 5.0, swatch_rgb);
            doc.stroke_rect(page, margin, body_top - 22.0, 22.0, 22.0, 0.8, hairline);
            let title_x = margin + 34.0;
            doc.draw_text(page, title, title_x, body_top - 18.0, PdfFont::Bold, 20.0, ink);
            let sub = format!(
                "{} player{}  ·  {}",
                players.len(),
                if players.len() == 1 { "" } else { "s" },
                exported_date
            );
            doc.draw_text(page, &sub, title_x, body_top - 36.0, PdfFont::Regular, 11.0, subtle);
            let line_y = body_top - 48.0;
            doc.draw_line(page, margin, line_y, margin + content_w, line_y, 1.0, hairline);
            body_top = line_y - 16.0;

            if players.is_empty() {
                doc.draw_text(
                    page,
                    "No players in this roster yet.",
                    margin,
                    body_top - 14.0,
                    PdfFont::Regular,
                    12.0,
                    subtle,
                );
            }
        }

        let cap_per_col = (((body_top - margin + row_gap) / pitch).floor() as usize).max(1);
        let count_this_page = (players.len() - idx).min(cap_per_col * 2);
        let left_rows = count_this_page.div_ceil(2);

        for k in 0..count_this_page {
            let col = if k < left_rows { 0 } else { 1 };
            let row_in_col = if col == 0 { k } else { k - left_rows };
            let x = margin + col as f32 * (col_w + gutter);
            let y_top = body_top - row_in_col as f32 * pitch;
            let y_bot = y_top - row_h;

            let bg = if row_in_col % 2 == 1 {
                row_fill_alt
            } else {
                row_fill
            };
            doc.fill_rounded_rect(page, x, y_bot, col_w, row_h, 6.0, bg);

            let inset = 5.0f32;
            let img_side = row_h - inset * 2.0;
            let img_x = x + inset;
            let img_y = y_bot + inset;

            let player = &players[idx];
            if let Some(rgb_img) = face_thumb(player)
                && let Ok(im_id) = doc.embed_rgb_image(&rgb_img, 85)
            {
                doc.draw_image_cover(page, im_id, img_x, img_y, img_side, img_side);
            } else {
                doc.fill_rounded_rect(page, img_x, img_y, img_side, img_side, 4.0, placeholder_fill);
            }

            let num_x = img_x + img_side + 8.0;
            let num_str = if player.number.trim().is_empty() {
                "—"
            } else {
                player.number.trim()
            };
            doc.draw_text(
                page,
                &format!("{num_str:>3}"),
                num_x,
                y_bot + 14.0,
                PdfFont::MonoBold,
                13.0,
                ink,
            );

            let name_x = num_x + 30.0;
            let pname = if player.name.trim().is_empty() {
                "—"
            } else {
                player.name.trim()
            };
            doc.draw_text(
                page,
                pname,
                name_x,
                if player.role.trim().is_empty() {
                    y_bot + 15.0
                } else {
                    y_bot + 20.0
                },
                PdfFont::Bold,
                11.0,
                ink,
            );
            if !player.role.trim().is_empty() {
                doc.draw_text(
                    page,
                    player.role.trim(),
                    name_x,
                    y_bot + 8.0,
                    PdfFont::Regular,
                    8.5,
                    subtle,
                );
            }
            idx += 1;
        }

        is_first_page = false;
    }

    Ok(doc.to_bytes())
}
