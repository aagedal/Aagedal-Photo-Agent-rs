use crate::metadata::{
    CreatorContactInfo, DigitalSourceType, LocationInfo, PhotoMetadata, TechnicalMeta,
};
use chrono::{Local, NaiveDate, NaiveDateTime};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Quick-reference entry for the `{}` Variable Picker UI.
#[derive(Debug, Clone, Copy)]
pub struct VariableDoc {
    pub token: &'static str,
    pub label: &'static str,
    pub category: &'static str,
    pub example: &'static str,
}

pub const VARIABLE_CATALOG: &[VariableDoc] = &[
    VariableDoc {
        token: "{dateCaptured:YYYY-MM-DD}",
        label: "Capture Date (ISO)",
        category: "Date",
        example: "2026-06-19",
    },
    VariableDoc {
        token: "{dateCaptured:DD.MM.YYYY}",
        label: "Capture Date (EU)",
        category: "Date",
        example: "19.06.2026",
    },
    VariableDoc {
        token: "{dateCreated:YYYYMMDD}",
        label: "Date Created (Compact)",
        category: "Date",
        example: "20260619",
    },
    VariableDoc {
        token: "{date:YYYY-MM-DD}",
        label: "Today's Date",
        category: "Date",
        example: "2026-12-13",
    },
    VariableDoc {
        token: "{year}",
        label: "Capture Year",
        category: "Date",
        example: "2026",
    },
    VariableDoc {
        token: "{persons}",
        label: "Persons Shown (L→R)",
        category: "People",
        example: "Anna Berg, Jonathan Holm",
    },
    VariableDoc {
        token: "{personsLeftToRight}",
        label: "Persons (from left)",
        category: "People",
        example: "From left: Anna Berg and Jonathan Holm",
    },
    VariableDoc {
        token: "{city}",
        label: "City",
        category: "Location",
        example: "Oslo",
    },
    VariableDoc {
        token: "{country}",
        label: "Country",
        category: "Location",
        example: "Norway",
    },
    VariableDoc {
        token: "{sublocation}",
        label: "Sublocation / Venue",
        category: "Location",
        example: "Stortinget",
    },
    VariableDoc {
        token: "{filename}",
        label: "File Name",
        category: "File",
        example: "EED_7735.CR3",
    },
    VariableDoc {
        token: "{filenameNoExt}",
        label: "File Stem",
        category: "File",
        example: "EED_7735",
    },
    VariableDoc {
        token: "{folder}",
        label: "Folder Name",
        category: "File",
        example: "TestImages",
    },
    VariableDoc {
        token: "{camera}",
        label: "Camera Model",
        category: "Camera",
        example: "Canon EOS R1",
    },
    VariableDoc {
        token: "{lens}",
        label: "Lens",
        category: "Camera",
        example: "RF24-70mm F2.8 L IS USM",
    },
    VariableDoc {
        token: "{focalLength}",
        label: "Focal Length",
        category: "Camera",
        example: "46 mm",
    },
    VariableDoc {
        token: "{aperture}",
        label: "Aperture",
        category: "Camera",
        example: "f/5",
    },
    VariableDoc {
        token: "{shutter}",
        label: "Shutter Speed",
        category: "Camera",
        example: "1/125 s",
    },
    VariableDoc {
        token: "{iso}",
        label: "ISO",
        category: "Camera",
        example: "400",
    },
    VariableDoc {
        token: "{seq:3}",
        label: "Sequence Number",
        category: "Batch",
        example: "001",
    },
    VariableDoc {
        token: "{creator}",
        label: "Creator",
        category: "IPTC",
        example: "Truls Aagedal",
    },
    VariableDoc {
        token: "{copyright}",
        label: "Copyright",
        category: "IPTC",
        example: "Truls Aagedal / TV 2",
    },
];

/// Context used to expand `{variable}` tokens for a specific photo during batch application or export.
pub struct VariableContext<'a> {
    pub photo_path: &'a Path,
    pub metadata: &'a PhotoMetadata,
    pub technical: &'a TechnicalMeta,
    pub custom_vars: &'a BTreeMap<String, String>,
    pub sequence_index: usize,
}

/// Resolve all `{variable}` and `{variable:format}` tokens in `input`.
pub fn resolve_variables(input: &str, ctx: &VariableContext<'_>) -> String {
    if !input.contains('{') {
        return input.to_string();
    }
    static TOKEN_RE: OnceLock<Regex> = OnceLock::new();
    let re = TOKEN_RE
        .get_or_init(|| Regex::new(r"\{([A-Za-z0-9_]+)(?::([^}]+))?\}").expect("valid regex"));

    re.replace_all(input, |caps: &regex::Captures<'_>| {
        let name = caps.get(1).map(|m| m.as_str()).unwrap_or("");
        let fmt = caps.get(2).map(|m| m.as_str());

        if let Some(val) = eval_variable(name, fmt, ctx) {
            val
        } else {
            // Preserve unrecognized tokens verbatim so user can spot typos
            caps.get(0).map(|m| m.as_str()).unwrap_or("").to_string()
        }
    })
    .into_owned()
}

fn eval_variable(name: &str, fmt: Option<&str>, ctx: &VariableContext<'_>) -> Option<String> {
    // Check user-defined custom variables first (case-insensitive match)
    if let Some(val) = ctx.custom_vars.get(name) {
        return Some(val.clone());
    }
    if let Some((_, val)) = ctx
        .custom_vars
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
    {
        return Some(val.clone());
    }

    let captured_dt = parse_photo_datetime(
        ctx.metadata
            .date_created
            .as_deref()
            .or(ctx.technical.captured.as_deref()),
    );
    let now_dt = Local::now().naive_local();

    match name.to_ascii_lowercase().as_str() {
        "date" | "today" => Some(format_datetime(now_dt, fmt.unwrap_or("YYYY-MM-DD"))),
        "datecreated" | "datecaptured" | "captured" => {
            let dt = captured_dt.unwrap_or(now_dt);
            Some(format_datetime(dt, fmt.unwrap_or("YYYY-MM-DD")))
        }
        "year" => {
            let dt = captured_dt.unwrap_or(now_dt);
            Some(dt.format("%Y").to_string())
        }
        "month" => {
            let dt = captured_dt.unwrap_or(now_dt);
            Some(dt.format("%m").to_string())
        }
        "day" => {
            let dt = captured_dt.unwrap_or(now_dt);
            Some(dt.format("%d").to_string())
        }
        "filename" => Some(
            ctx.photo_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string(),
        ),
        "filenamenoext" | "stem" => Some(
            ctx.photo_path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string(),
        ),
        "ext" => Some(
            ctx.photo_path
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_uppercase(),
        ),
        "folder" => Some(
            ctx.photo_path
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string(),
        ),
        "camera" => Some(ctx.technical.camera.clone().unwrap_or_default()),
        "lens" => Some(ctx.technical.lens.clone().unwrap_or_default()),
        "iso" => Some(
            ctx.technical
                .iso
                .map(|v| v.to_string())
                .unwrap_or_default(),
        ),
        "shutter" => Some(ctx.technical.shutter.clone().unwrap_or_default()),
        "aperture" => Some(ctx.technical.aperture.clone().unwrap_or_default()),
        "focallength" => Some(ctx.technical.focal_length.clone().unwrap_or_default()),
        "persons" | "personshown" => Some(ctx.metadata.person_shown.join(", ")),
        "personslefttoright" => Some(format_persons_sentence(&ctx.metadata.person_shown)),
        "personscount" => Some(ctx.metadata.person_shown.len().to_string()),
        "city" => Some(ctx.metadata.location_created.city.clone()),
        "state" => Some(ctx.metadata.location_created.state.clone()),
        "country" => Some(ctx.metadata.location_created.country.clone()),
        "countrycode" => Some(ctx.metadata.location_created.country_code.clone()),
        "sublocation" | "location" => Some(ctx.metadata.location_created.sublocation.clone()),
        "headline" => Some(ctx.metadata.headline.clone()),
        "creator" => Some(ctx.metadata.creators_semicolon()),
        "copyright" => Some(ctx.metadata.copyright.clone()),
        "keywords" => Some(ctx.metadata.keywords.join(", ")),
        "seq" | "sequence" => {
            let width = fmt.and_then(|f| f.parse::<usize>().ok()).unwrap_or(1);
            Some(format!("{:0width$}", ctx.sequence_index))
        }
        _ => None,
    }
}

fn format_persons_sentence(persons: &[String]) -> String {
    match persons.len() {
        0 => String::new(),
        1 => persons[0].clone(),
        2 => format!("From left: {} and {}", persons[0], persons[1]),
        _ => {
            let head = &persons[..persons.len() - 1];
            let last = &persons[persons.len() - 1];
            format!("From left: {}, and {}", head.join(", "), last)
        }
    }
}

fn parse_photo_datetime(raw: Option<&str>) -> Option<NaiveDateTime> {
    let s = raw?.trim();
    if s.is_empty() {
        return None;
    }
    // Strip timezone offset suffix if present (e.g. "+0200" or "Z")
    let clean = s.split('+').next().unwrap_or(s).trim_end_matches('Z').trim();
    for fmt in [
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M:%S",
        "%Y:%m:%d %H:%M:%S",
        "%Y-%m-%d %H:%M",
        "%Y-%m-%dT%H:%M",
    ] {
        if let Ok(dt) = NaiveDateTime::parse_from_str(clean, fmt) {
            return Some(dt);
        }
    }
    for fmt in ["%Y-%m-%d", "%Y:%m:%d", "%Y%m%d"] {
        if let Ok(d) = NaiveDate::parse_from_str(&clean[..clean.len().min(10)], fmt) {
            return d.and_hms_opt(0, 0, 0);
        }
    }
    None
}

fn format_datetime(dt: NaiveDateTime, pattern: &str) -> String {
    // Support human-friendly Photo Mechanic / Aagedal Photo Agent date tokens
    let mut out = pattern.to_string();
    out = out.replace("YYYY", "%Y");
    out = out.replace("yyyy", "%Y");
    out = out.replace("YY", "%y");
    out = out.replace("MM", "%m");
    out = out.replace("DD", "%d");
    out = out.replace("dd", "%d");
    out = out.replace("HH", "%H");
    out = out.replace("mm", "%M");
    out = out.replace("ss", "%S");
    dt.format(&out).to_string()
}

/// How a template field merges with existing photo metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum FieldApplyMode {
    #[default]
    Replace,
    Append,
    SkipIfEmpty,
}

/// Reusable IPTC/XMP metadata template supporting `{variable}` interpolation.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MetadataTemplate {
    pub name: String,
    pub headline: String,
    pub description: String,
    pub keywords: Vec<String>,
    pub append_keywords: bool,
    pub creators: Vec<String>,
    pub copyright: String,
    pub rights_usage_terms: String,
    pub credit: String,
    pub source: String,
    pub location_created: LocationInfo,
    pub contact: CreatorContactInfo,
    pub digital_source_type: DigitalSourceType,
    pub description_mode: FieldApplyMode,
}

impl MetadataTemplate {
    pub fn from_metadata(name: String, meta: &PhotoMetadata) -> Self {
        Self {
            name,
            headline: meta.headline.clone(),
            description: meta.description.clone(),
            keywords: meta.keywords.clone(),
            append_keywords: true,
            creators: meta.creators.clone(),
            copyright: meta.copyright.clone(),
            rights_usage_terms: meta.rights_usage_terms.clone(),
            credit: meta.credit.clone(),
            source: meta.source.clone(),
            location_created: meta.location_created.clone(),
            contact: meta.contact.clone(),
            digital_source_type: meta.digital_source_type,
            description_mode: FieldApplyMode::Replace,
        }
    }

    /// Apply this template onto `target`, expanding all `{variables}` using the photo's context.
    pub fn apply_to(
        &self,
        target: &mut PhotoMetadata,
        photo_path: &Path,
        technical: &TechnicalMeta,
        custom_vars: &BTreeMap<String, String>,
        sequence_index: usize,
    ) {
        let ctx = VariableContext {
            photo_path,
            metadata: &target.clone(),
            technical,
            custom_vars,
            sequence_index,
        };

        if !self.headline.trim().is_empty() {
            target.headline = resolve_variables(&self.headline, &ctx);
        }
        if !self.description.trim().is_empty() {
            let resolved = resolve_variables(&self.description, &ctx);
            match self.description_mode {
                FieldApplyMode::Replace => target.description = resolved,
                FieldApplyMode::Append => {
                    if target.description.trim().is_empty() {
                        target.description = resolved;
                    } else {
                        target.description = format!("{} {}", target.description.trim(), resolved);
                    }
                }
                FieldApplyMode::SkipIfEmpty => {
                    if target.description.trim().is_empty() {
                        target.description = resolved;
                    }
                }
            }
        }
        if !self.keywords.is_empty() {
            if !self.append_keywords {
                target.keywords.clear();
            }
            for kw in &self.keywords {
                let resolved = resolve_variables(kw, &ctx);
                target.add_keyword(&resolved);
            }
        }
        if !self.creators.is_empty() {
            target.creators = self
                .creators
                .iter()
                .map(|c| resolve_variables(c, &ctx))
                .filter(|c| !c.trim().is_empty())
                .collect();
        }
        if !self.copyright.trim().is_empty() {
            target.copyright = resolve_variables(&self.copyright, &ctx);
        }
        if !self.rights_usage_terms.trim().is_empty() {
            target.rights_usage_terms = resolve_variables(&self.rights_usage_terms, &ctx);
        }
        if !self.credit.trim().is_empty() {
            target.credit = resolve_variables(&self.credit, &ctx);
        }
        if !self.source.trim().is_empty() {
            target.source = resolve_variables(&self.source, &ctx);
        }
        if !self.location_created.sublocation.trim().is_empty() {
            target.location_created.sublocation =
                resolve_variables(&self.location_created.sublocation, &ctx);
        }
        if !self.location_created.city.trim().is_empty() {
            target.location_created.city = resolve_variables(&self.location_created.city, &ctx);
        }
        if !self.location_created.state.trim().is_empty() {
            target.location_created.state = resolve_variables(&self.location_created.state, &ctx);
        }
        if !self.location_created.country.trim().is_empty() {
            target.location_created.country =
                resolve_variables(&self.location_created.country, &ctx);
        }
        if !self.location_created.country_code.trim().is_empty() {
            target.location_created.country_code =
                resolve_variables(&self.location_created.country_code, &ctx);
        }
        if !self.contact.is_empty() {
            target.contact = self.contact.clone();
        }
        if self.digital_source_type != DigitalSourceType::None {
            target.digital_source_type = self.digital_source_type;
        }
        target.has_saved_metadata = true;
    }
}

/// Resolve all `{variables}` already typed inside a photo's own metadata fields.
pub fn resolve_metadata_in_place(
    meta: &mut PhotoMetadata,
    photo_path: &Path,
    technical: &TechnicalMeta,
    custom_vars: &BTreeMap<String, String>,
    sequence_index: usize,
) {
    let snapshot = meta.clone();
    let ctx = VariableContext {
        photo_path,
        metadata: &snapshot,
        technical,
        custom_vars,
        sequence_index,
    };

    meta.headline = resolve_variables(&meta.headline, &ctx);
    meta.description = resolve_variables(&meta.description, &ctx);
    meta.copyright = resolve_variables(&meta.copyright, &ctx);
    meta.rights_usage_terms = resolve_variables(&meta.rights_usage_terms, &ctx);
    meta.credit = resolve_variables(&meta.credit, &ctx);
    meta.source = resolve_variables(&meta.source, &ctx);
    meta.creators = meta
        .creators
        .iter()
        .map(|c| resolve_variables(c, &ctx))
        .collect();
    meta.keywords = meta
        .keywords
        .iter()
        .map(|k| resolve_variables(k, &ctx))
        .collect();
    meta.location_created.city = resolve_variables(&meta.location_created.city, &ctx);
    meta.location_created.country = resolve_variables(&meta.location_created.country, &ctx);
    meta.location_created.sublocation = resolve_variables(&meta.location_created.sublocation, &ctx);
}

/// Cross-platform config directory (`~/.config/aagedal-photo-agent` on Linux,
/// `~/Library/Application Support/aagedal-photo-agent` on macOS).
pub fn app_config_dir() -> PathBuf {
    let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
    base.join("aagedal-photo-agent")
}

pub fn load_custom_variables() -> BTreeMap<String, String> {
    let path = app_config_dir().join("variables.json");
    if let Ok(text) = std::fs::read_to_string(&path)
        && let Ok(map) = serde_json::from_str::<BTreeMap<String, String>>(&text)
    {
        return map;
    }
    let mut defaults = BTreeMap::new();
    defaults.insert("agency".to_string(), "Editorial Desk".to_string());
    defaults.insert("event".to_string(), "Press Assignment".to_string());
    defaults.insert("venue".to_string(), "Main Hall".to_string());
    defaults
}

pub fn save_custom_variables(vars: &BTreeMap<String, String>) {
    let dir = app_config_dir();
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(json) = serde_json::to_string_pretty(vars) {
        let _ = std::fs::write(dir.join("variables.json"), json);
    }
}

pub fn load_templates() -> Vec<MetadataTemplate> {
    let path = app_config_dir().join("templates.json");
    if let Ok(text) = std::fs::read_to_string(&path)
        && let Ok(list) = serde_json::from_str::<Vec<MetadataTemplate>>(&text)
        && !list.is_empty()
    {
        return list;
    }
    default_templates()
}

pub fn save_templates(templates: &[MetadataTemplate]) {
    let dir = app_config_dir();
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(json) = serde_json::to_string_pretty(templates) {
        let _ = std::fs::write(dir.join("templates.json"), json);
    }
}

pub fn default_templates() -> Vec<MetadataTemplate> {
    vec![
        MetadataTemplate {
            name: "Press / News Desk".to_string(),
            headline: "{event}".to_string(),
            description: "{dateCaptured:YYYY-MM-DD}, {city}: {personsLeftToRight}. Photo: {creator} / {agency}"
                .to_string(),
            keywords: vec!["editorial".to_string(), "news".to_string()],
            append_keywords: true,
            creators: vec![],
            copyright: "© {year} {creator} / {agency}".to_string(),
            rights_usage_terms: "Editorial use only".to_string(),
            credit: "{agency}".to_string(),
            source: "{agency}".to_string(),
            location_created: LocationInfo::default(),
            contact: CreatorContactInfo::default(),
            digital_source_type: DigitalSourceType::DigitalCapture,
            description_mode: FieldApplyMode::Replace,
        },
        MetadataTemplate {
            name: "Date & People Caption".to_string(),
            headline: String::new(),
            description: "{dateCaptured:YYYY-MM-DD} {city}: {persons}".to_string(),
            keywords: vec![],
            append_keywords: true,
            creators: vec![],
            copyright: String::new(),
            rights_usage_terms: String::new(),
            credit: String::new(),
            source: String::new(),
            location_created: LocationInfo::default(),
            contact: CreatorContactInfo::default(),
            digital_source_type: DigitalSourceType::DigitalCapture,
            description_mode: FieldApplyMode::Replace,
        },
        MetadataTemplate {
            name: "Digital Capture Tag Only".to_string(),
            headline: String::new(),
            description: String::new(),
            keywords: vec![],
            append_keywords: true,
            creators: vec![],
            copyright: String::new(),
            rights_usage_terms: String::new(),
            credit: String::new(),
            source: String::new(),
            location_created: LocationInfo::default(),
            contact: CreatorContactInfo::default(),
            digital_source_type: DigitalSourceType::DigitalCapture,
            description_mode: FieldApplyMode::SkipIfEmpty,
        },
    ]
}

pub fn load_favorites() -> Vec<PathBuf> {
    let path = app_config_dir().join("favorites.json");
    if let Ok(text) = std::fs::read_to_string(&path)
        && let Ok(list) = serde_json::from_str::<Vec<PathBuf>>(&text)
        && !list.is_empty()
    {
        return list;
    }
    let mut favs = Vec::new();
    if let Some(p) = dirs::picture_dir() {
        favs.push(p);
    }
    if let Some(d) = dirs::download_dir() {
        favs.push(d);
    }
    if let Some(desk) = dirs::desktop_dir() {
        favs.push(desk);
    }
    if let Some(home) = dirs::home_dir() {
        if !favs.contains(&home) {
            favs.push(home);
        }
    }
    favs
}

pub fn save_favorites(favorites: &[PathBuf]) {
    let dir = app_config_dir();
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(json) = serde_json::to_string_pretty(favorites) {
        let _ = std::fs::write(dir.join("favorites.json"), json);
    }
}

/// Hierarchical structured keyword category (Photo Mechanic / Aagedal Photo Agent style).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeywordCategory {
    pub name: String,
    pub tags: Vec<String>,
}

pub fn default_keyword_tree() -> Vec<KeywordCategory> {
    vec![
        KeywordCategory {
            name: "News".to_string(),
            tags: vec![
                "politics".to_string(),
                "parliament".to_string(),
                "press conference".to_string(),
                "breaking news".to_string(),
                "economy".to_string(),
                "demonstration".to_string(),
            ],
        },
        KeywordCategory {
            name: "Sports".to_string(),
            tags: vec![
                "football".to_string(),
                "skiing".to_string(),
                "athletics".to_string(),
                "handball".to_string(),
                "cycling".to_string(),
                "celebration".to_string(),
            ],
        },
        KeywordCategory {
            name: "Culture".to_string(),
            tags: vec![
                "concert".to_string(),
                "festival".to_string(),
                "awards".to_string(),
                "red carpet".to_string(),
                "theater".to_string(),
                "interview".to_string(),
            ],
        },
        KeywordCategory {
            name: "Editorial".to_string(),
            tags: vec![
                "editorial".to_string(),
                "feature".to_string(),
                "portrait".to_string(),
                "documentary".to_string(),
                "outdoor".to_string(),
                "night".to_string(),
            ],
        },
    ]
}

pub fn load_keyword_tree() -> Vec<KeywordCategory> {
    let path = app_config_dir().join("keyword_tree.json");
    if let Ok(text) = std::fs::read_to_string(&path)
        && let Ok(list) = serde_json::from_str::<Vec<KeywordCategory>>(&text)
        && !list.is_empty()
    {
        return list;
    }
    default_keyword_tree()
}

pub fn save_keyword_tree(tree: &[KeywordCategory]) {
    let dir = app_config_dir();
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(json) = serde_json::to_string_pretty(tree) {
        let _ = std::fs::write(dir.join("keyword_tree.json"), json);
    }
}

/// Apply a structured keyword leaf (plus its parent category if `include_parent` is true).
pub fn apply_structured_keyword(
    meta: &mut PhotoMetadata,
    category: &str,
    tag: &str,
    include_parent: bool,
) {
    if include_parent && !category.trim().is_empty() {
        meta.add_keyword(&category.to_lowercase());
    }
    meta.add_keyword(tag);
    meta.has_saved_metadata = true;
}

/// Persistent workspace & browser display preferences stored in `app_config_dir()/settings.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct WorkspaceSettings {
    pub last_dir: Option<PathBuf>,
    pub thumb_card_width: f32,
    pub thumb_fill: bool,
    pub show_filename: bool,
    pub show_format_badge: bool,
    pub show_sidebar: bool,
    pub show_inspector: bool,
    pub show_face_bar: bool,
    pub show_sidebar_scopes: bool,
    pub auto_advance: bool,
    pub sort_field: String,
    pub sort_ascending: bool,
}

impl Default for WorkspaceSettings {
    fn default() -> Self {
        Self {
            last_dir: None,
            thumb_card_width: 204.0,
            thumb_fill: false,
            show_filename: true,
            show_format_badge: false,
            show_sidebar: true,
            show_inspector: true,
            show_face_bar: true,
            show_sidebar_scopes: false,
            auto_advance: false,
            sort_field: "name".to_string(),
            sort_ascending: true,
        }
    }
}

pub fn load_workspace_settings() -> WorkspaceSettings {
    let path = app_config_dir().join("settings.json");
    if let Ok(text) = std::fs::read_to_string(&path)
        && let Ok(settings) = serde_json::from_str::<WorkspaceSettings>(&text)
    {
        return settings;
    }
    WorkspaceSettings::default()
}

pub fn save_workspace_settings(settings: &WorkspaceSettings) {
    let dir = app_config_dir();
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(json) = serde_json::to_string_pretty(settings) {
        let _ = std::fs::write(dir.join("settings.json"), json);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_settings_roundtrip_and_defaults() {
        let s = WorkspaceSettings {
            last_dir: Some(PathBuf::from("/photos/2026-06-19")),
            thumb_card_width: 260.0,
            thumb_fill: true,
            show_filename: false,
            show_format_badge: true,
            show_sidebar: false,
            show_inspector: true,
            show_face_bar: false,
            show_sidebar_scopes: true,
            auto_advance: true,
            sort_field: "date".to_string(),
            sort_ascending: false,
        };
        let json = serde_json::to_string_pretty(&s).unwrap();
        let parsed: WorkspaceSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, s);

        // Partial JSON fills remaining fields with defaults
        let partial: WorkspaceSettings = serde_json::from_str(r#"{"thumb_fill": true}"#).unwrap();
        assert!(partial.thumb_fill);
        assert!(partial.show_sidebar);
        assert_eq!(partial.sort_field, "name");
    }

    #[test]
    fn variable_expansion_handles_dates_people_camera_and_custom() {
        let mut meta = PhotoMetadata {
            date_created: Some("2026-06-19 14:25:00".to_string()),
            person_shown: vec!["Anna Berg".to_string(), "Jonathan Holm".to_string()],
            creators: vec!["Truls Aagedal".to_string()],
            ..Default::default()
        };
        meta.location_created.city = "Oslo".to_string();

        let tech = TechnicalMeta {
            camera: Some("Canon EOS R1".to_string()),
            focal_length: Some("46 mm".to_string()),
            iso: Some(400),
            ..Default::default()
        };
        let mut custom = BTreeMap::new();
        custom.insert("event".to_string(), "Vixen Awards".to_string());

        let ctx = VariableContext {
            photo_path: Path::new("/tmp/TestImages/Vixen_01.jpg"),
            metadata: &meta,
            technical: &tech,
            custom_vars: &custom,
            sequence_index: 7,
        };

        let out = resolve_variables(
            "{dateCaptured:YYYY-MM-DD} {city} ({event}) #{seq:3}: {personsLeftToRight} [{camera} {focalLength}]",
            &ctx,
        );
        assert_eq!(
            out,
            "2026-06-19 Oslo (Vixen Awards) #007: From left: Anna Berg and Jonathan Holm [Canon EOS R1 46 mm]"
        );
    }

    #[test]
    fn template_application_resolves_and_appends_keywords() {
        let mut target = PhotoMetadata {
            keywords: vec!["existing".to_string()],
            person_shown: vec!["Jonathan".to_string()],
            creators: vec!["Truls Aagedal".to_string()],
            date_created: Some("2026-06-19".to_string()),
            ..Default::default()
        };
        target.location_created.city = "Oslo".to_string();

        let tpl = default_templates()[0].clone();
        let mut custom = BTreeMap::new();
        custom.insert("agency".to_string(), "TV 2".to_string());
        custom.insert("event".to_string(), "Pressekonferanse".to_string());

        tpl.apply_to(
            &mut target,
            Path::new("/photos/IMG_001.CR3"),
            &TechnicalMeta::default(),
            &custom,
            1,
        );

        assert_eq!(target.headline, "Pressekonferanse");
        assert_eq!(
            target.description,
            "2026-06-19, Oslo: Jonathan. Photo: Truls Aagedal / TV 2"
        );
        assert_eq!(target.copyright, "© 2026 Truls Aagedal / TV 2");
        assert_eq!(target.keywords, vec!["existing", "editorial", "news"]);
        assert_eq!(target.digital_source_type, DigitalSourceType::DigitalCapture);
    }
}
