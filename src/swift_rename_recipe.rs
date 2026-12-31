//! SwiftUI's batch-rename recipe (`Models/BatchRenameRecipe.swift`) and its deterministic
//! renderer (`Utilities/BatchRenameRecipeRenderer.swift`).
//!
//! JSON follows Swift's synthesized `Codable` layout for enums with associated values:
//! `{"literal": {"_0": "-"}}`, `{"token": {"_0": {"sequence": {"_0": {...}}}}}`,
//! `{"capture": {"fallback": "none"}}`, `{"empty": {}}`. A recipe is evaluated in a fixed
//! order: components → substitutions → case → whitespace → sanitization → Unicode.

#![allow(dead_code)] // Consumers (stores, rename drawer, deadline preflight) land in later commits.

use std::collections::HashMap;

use anyhow::{Result, anyhow, bail};
use chrono::{DateTime, Utc};
use serde_json::{Map, Value, json};

use crate::swift_text::{NormalizationForm, is_control_character, normalize, trim_whitespace};

pub const RECIPE_SCHEMA_VERSION: i64 = 1;
pub const MAXIMUM_PADDING: i64 = 16;
pub const MAXIMUM_MAGNITUDE: i64 = 1_000_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MetadataField {
    Title,
    Creator,
    CreatorJobTitle,
    JobId,
    Event,
    City,
    Country,
    CountryCode,
    CameraMake,
    CameraModel,
    CameraSerial,
    Rating,
    ColorLabel,
}

impl MetadataField {
    pub const ALL: [Self; 13] = [
        Self::Title,
        Self::Creator,
        Self::CreatorJobTitle,
        Self::JobId,
        Self::Event,
        Self::City,
        Self::Country,
        Self::CountryCode,
        Self::CameraMake,
        Self::CameraModel,
        Self::CameraSerial,
        Self::Rating,
        Self::ColorLabel,
    ];

    pub fn raw(self) -> &'static str {
        match self {
            Self::Title => "title",
            Self::Creator => "creator",
            Self::CreatorJobTitle => "creatorJobTitle",
            Self::JobId => "jobID",
            Self::Event => "event",
            Self::City => "city",
            Self::Country => "country",
            Self::CountryCode => "countryCode",
            Self::CameraMake => "cameraMake",
            Self::CameraModel => "cameraModel",
            Self::CameraSerial => "cameraSerial",
            Self::Rating => "rating",
            Self::ColorLabel => "colorLabel",
        }
    }

    pub fn from_raw(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|f| f.raw() == raw)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureFallback {
    None,
    FileCreation,
    FileModification,
}

impl CaptureFallback {
    pub const ALL: [Self; 3] = [Self::None, Self::FileCreation, Self::FileModification];

    pub fn raw(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::FileCreation => "fileCreation",
            Self::FileModification => "fileModification",
        }
    }

    fn from_raw(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|f| f.raw() == raw)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateSource {
    Capture(CaptureFallback),
    FileCreation,
    FileModification,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DateTokenSpec {
    pub source: DateSource,
    pub format: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SequenceSpec {
    pub start: i64,
    pub step: i64,
    pub padding: i64,
}

impl SequenceSpec {
    pub fn is_within_bounds(&self) -> bool {
        (0..=MAXIMUM_PADDING).contains(&self.padding)
            && self.start.unsigned_abs() <= MAXIMUM_MAGNITUDE as u64
            && self.step.unsigned_abs() <= MAXIMUM_MAGNITUDE as u64
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Token {
    OriginalFilename,
    OriginalStem,
    OriginalExtension,
    Sequence(SequenceSpec),
    Date(DateTokenSpec),
    Metadata(MetadataField),
    JobTitle,
    ImportTitle,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Component {
    Literal(String),
    Token(Token),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Substitution {
    Literal {
        find: String,
        replacement: String,
        case_sensitive: bool,
    },
    RegularExpression {
        pattern: String,
        replacement: String,
        case_insensitive: bool,
        anchors_match_lines: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaseConversion {
    Unchanged,
    Lowercase,
    Uppercase,
    TitleCase,
}

impl CaseConversion {
    pub const ALL: [Self; 4] = [
        Self::Unchanged,
        Self::Lowercase,
        Self::Uppercase,
        Self::TitleCase,
    ];

    pub fn raw(self) -> &'static str {
        match self {
            Self::Unchanged => "unchanged",
            Self::Lowercase => "lowercase",
            Self::Uppercase => "uppercase",
            Self::TitleCase => "titleCase",
        }
    }

    fn from_raw(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.raw() == raw)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WhitespaceRule {
    Preserve,
    Replace { with: String, collapse_runs: bool },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sanitization {
    pub enabled: bool,
    pub replacement: String,
    pub collapse_replacement_runs: bool,
    pub allow_hidden_files: bool,
    pub empty_filename_fallback: String,
}

impl Sanitization {
    pub fn filesystem_safe() -> Self {
        Self {
            enabled: true,
            replacement: "_".into(),
            collapse_replacement_runs: true,
            allow_hidden_files: false,
            empty_filename_fallback: "untitled".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MissingValuePolicy {
    Empty,
    Fallback(String),
    PreserveOriginal,
    Skip,
    Block,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnicodeNormalization {
    None,
    CanonicalComposed,
    CanonicalDecomposed,
    CompatibilityComposed,
    CompatibilityDecomposed,
}

impl UnicodeNormalization {
    pub const ALL: [Self; 5] = [
        Self::None,
        Self::CanonicalComposed,
        Self::CanonicalDecomposed,
        Self::CompatibilityComposed,
        Self::CompatibilityDecomposed,
    ];

    pub fn raw(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::CanonicalComposed => "canonicalComposed",
            Self::CanonicalDecomposed => "canonicalDecomposed",
            Self::CompatibilityComposed => "compatibilityComposed",
            Self::CompatibilityDecomposed => "compatibilityDecomposed",
        }
    }

    fn from_raw(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.raw() == raw)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OriginalFilenameMetadata {
    DoNotWrite,
    PreserveInXmp,
}

impl OriginalFilenameMetadata {
    pub fn raw(self) -> &'static str {
        match self {
            Self::DoNotWrite => "doNotWrite",
            Self::PreserveInXmp => "preserveInXMP",
        }
    }
}

/// `BatchRenameRecipe` (schema 1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchRenameRecipe {
    pub schema_version: i64,
    pub name: String,
    pub components: Vec<Component>,
    pub substitutions: Vec<Substitution>,
    pub case_conversion: CaseConversion,
    pub whitespace: WhitespaceRule,
    pub sanitization: Sanitization,
    pub missing_value_policy: MissingValuePolicy,
    pub unicode_normalization: UnicodeNormalization,
    pub original_filename_metadata: OriginalFilenameMetadata,
    pub time_zone_identifier: String,
}

impl BatchRenameRecipe {
    /// SwiftUI's initializer defaults.
    pub fn new(name: impl Into<String>, components: Vec<Component>) -> Self {
        Self {
            schema_version: RECIPE_SCHEMA_VERSION,
            name: name.into(),
            components,
            substitutions: Vec::new(),
            case_conversion: CaseConversion::Unchanged,
            whitespace: WhitespaceRule::Preserve,
            sanitization: Sanitization::filesystem_safe(),
            missing_value_policy: MissingValuePolicy::Block,
            unicode_normalization: UnicodeNormalization::CanonicalComposed,
            original_filename_metadata: OriginalFilenameMetadata::DoNotWrite,
            time_zone_identifier: "UTC".into(),
        }
    }

    /// `BatchRenameEditorState(sourceFilenames:)` for several files:
    /// `<Original name>-<Sequence 3>.<Extension>`.
    pub fn browser_default() -> Self {
        Self::new(
            "Browser rename",
            vec![
                Component::Token(Token::OriginalStem),
                Component::Literal("-".into()),
                Component::Token(Token::Sequence(SequenceSpec {
                    start: 1,
                    step: 1,
                    padding: 3,
                })),
                Component::Literal(".".into()),
                Component::Token(Token::OriginalExtension),
            ],
        )
    }
}

// ---------------------------------------------------------------------------------------------
// JSON (Swift synthesized Codable)
// ---------------------------------------------------------------------------------------------

fn case_of(value: &Value) -> Result<(&str, &Map<String, Value>)> {
    let object = value
        .as_object()
        .ok_or_else(|| anyhow!("expected an enum object"))?;
    if object.len() != 1 {
        bail!("an enum value must have exactly one case key");
    }
    let (key, payload) = object.iter().next().unwrap();
    let payload = payload
        .as_object()
        .ok_or_else(|| anyhow!("enum payload for {key} must be an object"))?;
    Ok((key.as_str(), payload))
}

fn unlabeled(payload: &Map<String, Value>) -> Result<&Value> {
    payload
        .get("_0")
        .ok_or_else(|| anyhow!("missing associated value"))
}

fn enc_case(name: &str, payload: Value) -> Value {
    let mut m = Map::new();
    m.insert(name.into(), payload);
    Value::Object(m)
}

fn enc_unlabeled(name: &str, value: Value) -> Value {
    enc_case(name, json!({ "_0": value }))
}

fn str_field<'a>(m: &'a Map<String, Value>, key: &str) -> Result<&'a str> {
    m.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("missing string {key}"))
}

fn int_field(m: &Map<String, Value>, key: &str) -> Result<i64> {
    m.get(key)
        .and_then(Value::as_i64)
        .ok_or_else(|| anyhow!("missing integer {key}"))
}

fn bool_or(m: &Map<String, Value>, key: &str, default: bool) -> Result<bool> {
    match m.get(key) {
        None => Ok(default),
        Some(v) => v
            .as_bool()
            .ok_or_else(|| anyhow!("{key} must be a boolean")),
    }
}

impl Token {
    fn to_json(&self) -> Value {
        match self {
            Self::OriginalFilename => enc_case("originalFilename", json!({})),
            Self::OriginalStem => enc_case("originalStem", json!({})),
            Self::OriginalExtension => enc_case("originalExtension", json!({})),
            Self::Sequence(s) => enc_unlabeled(
                "sequence",
                json!({ "start": s.start, "step": s.step, "padding": s.padding }),
            ),
            Self::Date(d) => {
                let source = match d.source {
                    DateSource::Capture(fallback) => {
                        enc_case("capture", json!({ "fallback": fallback.raw() }))
                    }
                    DateSource::FileCreation => enc_case("fileCreation", json!({})),
                    DateSource::FileModification => enc_case("fileModification", json!({})),
                };
                enc_unlabeled("date", json!({ "source": source, "format": d.format }))
            }
            Self::Metadata(f) => enc_unlabeled("metadata", json!(f.raw())),
            Self::JobTitle => enc_case("jobTitle", json!({})),
            Self::ImportTitle => enc_case("importTitle", json!({})),
        }
    }

    fn from_json(value: &Value) -> Result<Self> {
        let (key, payload) = case_of(value)?;
        Ok(match key {
            "originalFilename" => Self::OriginalFilename,
            "originalStem" => Self::OriginalStem,
            "originalExtension" => Self::OriginalExtension,
            "jobTitle" => Self::JobTitle,
            "importTitle" => Self::ImportTitle,
            "sequence" => {
                let s = unlabeled(payload)?
                    .as_object()
                    .ok_or_else(|| anyhow!("sequence"))?;
                Self::Sequence(SequenceSpec {
                    start: int_field(s, "start")?,
                    step: int_field(s, "step")?,
                    padding: int_field(s, "padding")?,
                })
            }
            "date" => {
                let d = unlabeled(payload)?
                    .as_object()
                    .ok_or_else(|| anyhow!("date"))?;
                let (source_key, source_payload) =
                    case_of(d.get("source").ok_or_else(|| anyhow!("date source"))?)?;
                let source = match source_key {
                    "capture" => DateSource::Capture(
                        CaptureFallback::from_raw(str_field(source_payload, "fallback")?)
                            .ok_or_else(|| anyhow!("unknown capture fallback"))?,
                    ),
                    "fileCreation" => DateSource::FileCreation,
                    "fileModification" => DateSource::FileModification,
                    other => bail!("unknown date source {other}"),
                };
                Self::Date(DateTokenSpec {
                    source,
                    format: str_field(d, "format")?.to_string(),
                })
            }
            "metadata" => Self::Metadata(
                unlabeled(payload)?
                    .as_str()
                    .and_then(MetadataField::from_raw)
                    .ok_or_else(|| anyhow!("unknown metadata field"))?,
            ),
            other => bail!("unknown rename token {other}"),
        })
    }
}

impl Component {
    fn to_json(&self) -> Value {
        match self {
            Self::Literal(s) => enc_unlabeled("literal", json!(s)),
            Self::Token(t) => enc_unlabeled("token", t.to_json()),
        }
    }

    fn from_json(value: &Value) -> Result<Self> {
        let (key, payload) = case_of(value)?;
        match key {
            "literal" => Ok(Self::Literal(
                unlabeled(payload)?
                    .as_str()
                    .ok_or_else(|| anyhow!("literal"))?
                    .to_string(),
            )),
            "token" => Ok(Self::Token(Token::from_json(unlabeled(payload)?)?)),
            other => bail!("unknown rename component {other}"),
        }
    }
}

impl Substitution {
    fn to_json(&self) -> Value {
        match self {
            Self::Literal {
                find,
                replacement,
                case_sensitive,
            } => enc_case(
                "literal",
                json!({ "find": find, "replacement": replacement, "caseSensitive": case_sensitive }),
            ),
            Self::RegularExpression {
                pattern,
                replacement,
                case_insensitive,
                anchors_match_lines,
            } => enc_case(
                "regularExpression",
                json!({
                    "pattern": pattern,
                    "replacement": replacement,
                    "caseInsensitive": case_insensitive,
                    "anchorsMatchLines": anchors_match_lines,
                }),
            ),
        }
    }

    fn from_json(value: &Value) -> Result<Self> {
        let (key, p) = case_of(value)?;
        match key {
            "literal" => Ok(Self::Literal {
                find: str_field(p, "find")?.to_string(),
                replacement: str_field(p, "replacement")?.to_string(),
                case_sensitive: bool_or(p, "caseSensitive", true)?,
            }),
            "regularExpression" => Ok(Self::RegularExpression {
                pattern: str_field(p, "pattern")?.to_string(),
                replacement: str_field(p, "replacement")?.to_string(),
                case_insensitive: bool_or(p, "caseInsensitive", false)?,
                anchors_match_lines: bool_or(p, "anchorsMatchLines", false)?,
            }),
            other => bail!("unknown substitution {other}"),
        }
    }
}

impl WhitespaceRule {
    fn to_json(&self) -> Value {
        match self {
            Self::Preserve => enc_case("preserve", json!({})),
            Self::Replace {
                with,
                collapse_runs,
            } => enc_case(
                "replace",
                json!({ "with": with, "collapseRuns": collapse_runs }),
            ),
        }
    }

    fn from_json(value: &Value) -> Result<Self> {
        let (key, p) = case_of(value)?;
        match key {
            "preserve" => Ok(Self::Preserve),
            "replace" => Ok(Self::Replace {
                with: str_field(p, "with")?.to_string(),
                collapse_runs: bool_or(p, "collapseRuns", true)?,
            }),
            other => bail!("unknown whitespace rule {other}"),
        }
    }
}

impl Sanitization {
    fn to_json(&self) -> Value {
        json!({
            "enabled": self.enabled,
            "replacement": self.replacement,
            "collapseReplacementRuns": self.collapse_replacement_runs,
            "allowHiddenFiles": self.allow_hidden_files,
            "emptyFilenameFallback": self.empty_filename_fallback,
        })
    }

    fn from_json(value: &Value) -> Result<Self> {
        let m = value
            .as_object()
            .ok_or_else(|| anyhow!("sanitization must be an object"))?;
        Ok(Self {
            enabled: m
                .get("enabled")
                .and_then(Value::as_bool)
                .ok_or_else(|| anyhow!("sanitization.enabled"))?,
            replacement: str_field(m, "replacement").unwrap_or("_").to_string(),
            collapse_replacement_runs: bool_or(m, "collapseReplacementRuns", true)?,
            allow_hidden_files: bool_or(m, "allowHiddenFiles", false)?,
            empty_filename_fallback: str_field(m, "emptyFilenameFallback")
                .unwrap_or("untitled")
                .to_string(),
        })
    }
}

impl MissingValuePolicy {
    fn to_json(&self) -> Value {
        match self {
            Self::Empty => enc_case("empty", json!({})),
            Self::Fallback(s) => enc_unlabeled("fallback", json!(s)),
            Self::PreserveOriginal => enc_case("preserveOriginal", json!({})),
            Self::Skip => enc_case("skip", json!({})),
            Self::Block => enc_case("block", json!({})),
        }
    }

    fn from_json(value: &Value) -> Result<Self> {
        let (key, p) = case_of(value)?;
        Ok(match key {
            "empty" => Self::Empty,
            "fallback" => Self::Fallback(
                unlabeled(p)?
                    .as_str()
                    .ok_or_else(|| anyhow!("fallback"))?
                    .to_string(),
            ),
            "preserveOriginal" => Self::PreserveOriginal,
            "skip" => Self::Skip,
            "block" => Self::Block,
            other => bail!("unknown missing-value policy {other}"),
        })
    }
}

impl BatchRenameRecipe {
    /// The recipe's JSON object (all keys, as `JSONEncoder` writes them).
    pub fn to_json(&self) -> Value {
        json!({
            "schemaVersion": self.schema_version,
            "name": self.name,
            "components": self.components.iter().map(Component::to_json).collect::<Vec<_>>(),
            "substitutions": self.substitutions.iter().map(Substitution::to_json).collect::<Vec<_>>(),
            "caseConversion": self.case_conversion.raw(),
            "whitespace": self.whitespace.to_json(),
            "sanitization": self.sanitization.to_json(),
            "missingValuePolicy": self.missing_value_policy.to_json(),
            "unicodeNormalization": self.unicode_normalization.raw(),
            "originalFilenameMetadata": self.original_filename_metadata.raw(),
            "timeZoneIdentifier": self.time_zone_identifier,
        })
    }

    /// `init(from:)`: `schemaVersion` must be 1; `name` and `components` are required; the rest
    /// fall back to SwiftUI's defaults.
    pub fn from_json(value: &Value) -> Result<Self> {
        let m = value
            .as_object()
            .ok_or_else(|| anyhow!("a rename recipe must be an object"))?;
        let version = int_field(m, "schemaVersion")?;
        if version != RECIPE_SCHEMA_VERSION {
            bail!("Unsupported batch rename recipe schema version {version}");
        }
        let components = m
            .get("components")
            .and_then(Value::as_array)
            .ok_or_else(|| anyhow!("missing components"))?
            .iter()
            .map(Component::from_json)
            .collect::<Result<Vec<_>>>()?;
        let mut recipe = Self::new(str_field(m, "name")?, components);
        if let Some(subs) = m.get("substitutions") {
            recipe.substitutions = subs
                .as_array()
                .ok_or_else(|| anyhow!("substitutions"))?
                .iter()
                .map(Substitution::from_json)
                .collect::<Result<_>>()?;
        }
        if let Some(v) = m.get("caseConversion") {
            recipe.case_conversion = v
                .as_str()
                .and_then(CaseConversion::from_raw)
                .ok_or_else(|| anyhow!("caseConversion"))?;
        }
        if let Some(v) = m.get("whitespace") {
            recipe.whitespace = WhitespaceRule::from_json(v)?;
        }
        if let Some(v) = m.get("sanitization") {
            recipe.sanitization = Sanitization::from_json(v)?;
        }
        if let Some(v) = m.get("missingValuePolicy") {
            recipe.missing_value_policy = MissingValuePolicy::from_json(v)?;
        }
        if let Some(v) = m.get("unicodeNormalization") {
            recipe.unicode_normalization = v
                .as_str()
                .and_then(UnicodeNormalization::from_raw)
                .ok_or_else(|| anyhow!("unicodeNormalization"))?;
        }
        if let Some(v) = m.get("originalFilenameMetadata") {
            recipe.original_filename_metadata = match v.as_str() {
                Some("doNotWrite") => OriginalFilenameMetadata::DoNotWrite,
                Some("preserveInXMP") => OriginalFilenameMetadata::PreserveInXmp,
                _ => bail!("originalFilenameMetadata"),
            };
        }
        if let Some(v) = m.get("timeZoneIdentifier") {
            recipe.time_zone_identifier = v
                .as_str()
                .ok_or_else(|| anyhow!("timeZoneIdentifier"))?
                .to_string();
        }
        Ok(recipe)
    }
}

// ---------------------------------------------------------------------------------------------
// Validation (`BatchRenameRecipePresetIO.validate`)
// ---------------------------------------------------------------------------------------------

/// Checks a recipe as SwiftUI does before saving. Sequence bounds only apply at the portable
/// import/export boundary (`enforce_sequence_bounds`).
pub fn validate(recipe: &BatchRenameRecipe, enforce_sequence_bounds: bool) -> Result<()> {
    if recipe.schema_version != RECIPE_SCHEMA_VERSION {
        bail!(
            "Rename recipe schema {} is not supported; this app supports {RECIPE_SCHEMA_VERSION}.",
            recipe.schema_version
        );
    }
    if trim_whitespace(&recipe.name).is_empty() {
        bail!("A rename recipe must have a name.");
    }
    if recipe.components.is_empty() {
        bail!("A rename recipe must contain at least one component.");
    }
    if !crate::swift_tz::is_valid_identifier(&recipe.time_zone_identifier) {
        bail!(
            "The rename recipe timezone is invalid: {}",
            recipe.time_zone_identifier
        );
    }
    for (index, component) in recipe.components.iter().enumerate() {
        match component {
            Component::Token(Token::Sequence(s)) if s.padding < 0 => {
                bail!(
                    "Rename component {} has negative sequence padding.",
                    index + 1
                )
            }
            Component::Token(Token::Sequence(s))
                if enforce_sequence_bounds && !s.is_within_bounds() =>
            {
                bail!(
                    "Rename component {} has a sequence start or step beyond {MAXIMUM_MAGNITUDE} or padding over {MAXIMUM_PADDING} digits.",
                    index + 1
                )
            }
            Component::Token(Token::Date(d)) if d.format.is_empty() => {
                bail!("Rename component {} has an empty date format.", index + 1)
            }
            _ => {}
        }
    }
    for (index, substitution) in recipe.substitutions.iter().enumerate() {
        if let Substitution::RegularExpression {
            pattern,
            case_insensitive,
            anchors_match_lines,
            ..
        } = substitution
            && compile_regex(pattern, *case_insensitive, *anchors_match_lines).is_none()
            && !uses_icu_only_syntax(pattern)
        {
            bail!(
                "Rename substitution {} has an invalid regular expression: {pattern}",
                index + 1
            );
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------------------------------------

/// Per-file input values (`BatchRenameContext`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RenameContext {
    pub original_filename: String,
    pub sequence_index: i64,
    pub capture_date: Option<DateTime<Utc>>,
    pub file_creation_date: Option<DateTime<Utc>>,
    pub file_modification_date: Option<DateTime<Utc>>,
    pub metadata: HashMap<MetadataField, String>,
    pub job_title: Option<String>,
    pub import_title: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Disposition {
    Rename,
    PreserveOriginal,
    Skip,
    Block,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingValue {
    pub component_index: usize,
    pub token: Token,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    InvalidRegularExpression { stage_index: usize, pattern: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Evaluation {
    pub disposition: Disposition,
    pub proposed_filename: Option<String>,
    pub missing_values: Vec<MissingValue>,
    pub problems: Vec<Problem>,
}

/// `BatchRenameRecipeRenderer.evaluate(_:context:)`.
pub fn evaluate(recipe: &BatchRenameRecipe, context: &RenameContext) -> Evaluation {
    let mut rendered = String::new();
    let mut missing_values = Vec::new();
    for (index, component) in recipe.components.iter().enumerate() {
        match component {
            Component::Literal(value) => rendered.push_str(value),
            Component::Token(token) => match resolve(token, recipe, context) {
                Some(value) => rendered.push_str(&value),
                None => {
                    missing_values.push(MissingValue {
                        component_index: index,
                        token: token.clone(),
                    });
                    if let MissingValuePolicy::Fallback(value) = &recipe.missing_value_policy {
                        rendered.push_str(value);
                    }
                }
            },
        }
    }
    if !missing_values.is_empty() {
        let early = |disposition, proposed: Option<String>| Evaluation {
            disposition,
            proposed_filename: proposed,
            missing_values: missing_values.clone(),
            problems: Vec::new(),
        };
        match recipe.missing_value_policy {
            MissingValuePolicy::PreserveOriginal => {
                return early(
                    Disposition::PreserveOriginal,
                    Some(context.original_filename.clone()),
                );
            }
            MissingValuePolicy::Skip => return early(Disposition::Skip, None),
            MissingValuePolicy::Block => return early(Disposition::Block, None),
            MissingValuePolicy::Empty | MissingValuePolicy::Fallback(_) => {}
        }
    }
    for (stage_index, substitution) in recipe.substitutions.iter().enumerate() {
        match apply_substitution(substitution, &rendered) {
            Ok(value) => rendered = value,
            Err(pattern) => {
                return Evaluation {
                    disposition: Disposition::Block,
                    proposed_filename: None,
                    missing_values,
                    problems: vec![Problem::InvalidRegularExpression {
                        stage_index,
                        pattern,
                    }],
                };
            }
        }
    }
    rendered = apply_case(recipe.case_conversion, &rendered);
    rendered = apply_whitespace(&recipe.whitespace, &rendered);
    rendered = sanitize(&rendered, &recipe.sanitization);
    rendered = match recipe.unicode_normalization {
        UnicodeNormalization::None => rendered,
        UnicodeNormalization::CanonicalComposed => normalize(&rendered, NormalizationForm::Nfc),
        UnicodeNormalization::CanonicalDecomposed => normalize(&rendered, NormalizationForm::Nfd),
        UnicodeNormalization::CompatibilityComposed => {
            normalize(&rendered, NormalizationForm::Nfkc)
        }
        UnicodeNormalization::CompatibilityDecomposed => {
            normalize(&rendered, NormalizationForm::Nfkd)
        }
    };
    Evaluation {
        disposition: Disposition::Rename,
        proposed_filename: Some(rendered),
        missing_values,
        problems: Vec::new(),
    }
}

fn nonempty(value: Option<&str>) -> Option<String> {
    value.filter(|v| !v.is_empty()).map(str::to_string)
}

/// `NSString.pathExtension` for a bare filename: the text after the last `.`, unless the dot
/// starts the name or the "extension" would be empty or contain a space.
pub fn path_extension(filename: &str) -> &str {
    let name = filename.trim_end_matches('/');
    match name.rfind('.') {
        Some(i) if i > 0 && i + 1 < name.len() && !name[i + 1..].contains(' ') => &name[i + 1..],
        _ => "",
    }
}

/// `NSString.deletingPathExtension` for a bare filename.
pub fn deleting_path_extension(filename: &str) -> &str {
    let name = filename.trim_end_matches('/');
    let ext = path_extension(name);
    if ext.is_empty() {
        name
    } else {
        &name[..name.len() - ext.len() - 1]
    }
}

fn resolve(token: &Token, recipe: &BatchRenameRecipe, context: &RenameContext) -> Option<String> {
    match token {
        Token::OriginalFilename => nonempty(Some(&context.original_filename)),
        Token::OriginalStem => nonempty(Some(deleting_path_extension(&context.original_filename))),
        Token::OriginalExtension => nonempty(Some(path_extension(&context.original_filename))),
        Token::Sequence(s) => {
            let offset = context.sequence_index.checked_mul(s.step)?;
            let value = s.start.checked_add(offset)?;
            Some(padded(value, s.padding.min(MAXIMUM_PADDING)))
        }
        Token::Date(d) => {
            let date = match d.source {
                DateSource::FileCreation => context.file_creation_date,
                DateSource::FileModification => context.file_modification_date,
                DateSource::Capture(fallback) => context.capture_date.or(match fallback {
                    CaptureFallback::None => None,
                    CaptureFallback::FileCreation => context.file_creation_date,
                    CaptureFallback::FileModification => context.file_modification_date,
                }),
            }?;
            Some(format_date(date, &d.format, &recipe.time_zone_identifier))
        }
        Token::Metadata(field) => nonempty(context.metadata.get(field).map(String::as_str)),
        Token::JobTitle => nonempty(context.job_title.as_deref()),
        Token::ImportTitle => nonempty(context.import_title.as_deref()),
    }
}

fn padded(value: i64, width: i64) -> String {
    if width <= 0 {
        return value.to_string();
    }
    let width = width as usize;
    if value < 0 {
        let digits = value.unsigned_abs().to_string();
        format!(
            "-{}{digits}",
            "0".repeat(width.saturating_sub(digits.len()))
        )
    } else {
        format!("{value:0width$}")
    }
}

/// The date token's canonical format (uppercase aliases → ICU patterns).
pub fn canonical_date_format(format: &str) -> String {
    match trim_whitespace(format).to_uppercase().as_str() {
        "YYYYMMDD" => "yyyyMMdd".into(),
        "DDMMYYYY" => "ddMMyyyy".into(),
        "YYYY-MM-DD" => "yyyy-MM-dd".into(),
        "DD-MM-YYYY" => "dd-MM-yyyy".into(),
        _ => format.to_string(),
    }
}

/// Formats `date` with a recipe date format in the recipe's time zone (UTC when unknown).
pub fn format_date(date: DateTime<Utc>, format: &str, time_zone: &str) -> String {
    let zone = crate::swift_tz::TimeZone::named(time_zone)
        .unwrap_or_else(|| std::sync::Arc::new(crate::swift_tz::TimeZone::utc()));
    crate::icu_date::format(
        date.timestamp(),
        date.timestamp_subsec_nanos(),
        &zone,
        &canonical_date_format(format),
    )
}

/// Compiles an ICU-style pattern with the Rust `regex` engine. Look-around and
/// back-references aren't supported there and are reported as invalid.
/// True for patterns `NSRegularExpression` (ICU) accepts but the `regex` crate can't run:
/// look-around, back-references, atomic groups and possessive quantifiers. Recipes using them
/// stay valid (SwiftUI saved them), but this app blocks them when rendering.
pub fn uses_icu_only_syntax(pattern: &str) -> bool {
    let chars: Vec<char> = pattern.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '\\' => {
                if let Some(&next) = chars.get(i + 1)
                    && (next.is_ascii_digit() && next != '0' || next == 'k')
                {
                    return true;
                }
                i += 2;
                continue;
            }
            '(' if chars.get(i + 1) == Some(&'?') => {
                let rest: String = chars[i + 2..].iter().take(2).collect();
                if rest.starts_with('=')
                    || rest.starts_with('!')
                    || rest.starts_with('>')
                    || rest == "<="
                    || rest == "<!"
                {
                    return true;
                }
            }
            '*' | '+' | '?' | '}' if chars.get(i + 1) == Some(&'+') => return true,
            _ => {}
        }
        i += 1;
    }
    false
}

fn compile_regex(
    pattern: &str,
    case_insensitive: bool,
    anchors_match_lines: bool,
) -> Option<regex::Regex> {
    regex::RegexBuilder::new(pattern)
        .case_insensitive(case_insensitive)
        .multi_line(anchors_match_lines)
        .build()
        .ok()
}

/// Translates an `NSRegularExpression` template (`$1`, `\$`) to a `regex` replacement.
fn translate_template(template: &str, group_count: usize) -> String {
    let chars: Vec<char> = template.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '\\' if i + 1 < chars.len() => {
                if chars[i + 1] == '$' {
                    out.push_str("$$");
                } else {
                    out.push(chars[i + 1]);
                }
                i += 2;
            }
            '$' if chars.get(i + 1).is_some_and(char::is_ascii_digit) => {
                // ICU takes as many digits as still name an existing group.
                let mut j = i + 1;
                let mut group = 0usize;
                while j < chars.len() && chars[j].is_ascii_digit() {
                    let next = group * 10 + chars[j].to_digit(10).unwrap() as usize;
                    if j > i + 1 && next > group_count {
                        break;
                    }
                    group = next;
                    j += 1;
                }
                out.push_str(&format!("${{{group}}}"));
                i = j;
            }
            '$' => {
                out.push_str("$$");
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

fn apply_substitution(
    substitution: &Substitution,
    input: &str,
) -> std::result::Result<String, String> {
    match substitution {
        Substitution::Literal {
            find,
            replacement,
            case_sensitive,
        } => {
            if find.is_empty() {
                return Ok(input.to_string());
            }
            if *case_sensitive {
                return Ok(input.replace(find.as_str(), replacement));
            }
            let re = regex::RegexBuilder::new(&regex::escape(find))
                .case_insensitive(true)
                .build()
                .map_err(|_| find.clone())?;
            Ok(re
                .replace_all(input, regex::NoExpand(replacement))
                .into_owned())
        }
        Substitution::RegularExpression {
            pattern,
            replacement,
            case_insensitive,
            anchors_match_lines,
        } => {
            let re = compile_regex(pattern, *case_insensitive, *anchors_match_lines)
                .ok_or_else(|| pattern.clone())?;
            let template = translate_template(replacement, re.captures_len().saturating_sub(1));
            Ok(re.replace_all(input, template.as_str()).into_owned())
        }
    }
}

/// Word-break classes for `capitalized` (UAX #29 as Foundation tailors it: U+002E joins only
/// numbers, colons break).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WordBreak {
    Letter,
    Numeric,
    MidLetter,
    MidNumLet,
    MidNum,
    ExtendNumLet,
    Extend,
    Other,
}

fn is_decimal_digit(c: char) -> bool {
    c.is_numeric()
        && !c.is_alphabetic()
        && !matches!(c, '\u{B2}' | '\u{B3}' | '\u{B9}' | '\u{BC}'..='\u{BE}' | '\u{2070}'..='\u{209F}'
            | '\u{2150}'..='\u{218F}' | '\u{2460}'..='\u{24FF}' | '\u{2776}'..='\u{2793}' | '\u{3248}'..='\u{325F}')
}

fn is_extend(c: char) -> bool {
    (is_control_character(c) && !c.is_control())
        || matches!(c, '\u{0300}'..='\u{036F}' | '\u{0483}'..='\u{0489}' | '\u{0591}'..='\u{05BD}'
            | '\u{0610}'..='\u{061A}' | '\u{064B}'..='\u{065F}' | '\u{0E31}' | '\u{0E34}'..='\u{0E3A}'
            | '\u{1AB0}'..='\u{1AFF}' | '\u{1DC0}'..='\u{1DFF}' | '\u{20D0}'..='\u{20FF}'
            | '\u{3099}'..='\u{309A}' | '\u{FE00}'..='\u{FE0F}' | '\u{FE20}'..='\u{FE2F}')
}

fn word_break(c: char) -> WordBreak {
    if is_extend(c) {
        return WordBreak::Extend;
    }
    if is_decimal_digit(c) {
        return WordBreak::Numeric;
    }
    if c.is_alphabetic() {
        return WordBreak::Letter;
    }
    match c {
        '\'' | '\u{2018}' | '\u{2019}' | '\u{2024}' | '\u{FE52}' | '\u{FF07}' | '\u{FF0E}' => {
            WordBreak::MidNumLet
        }
        '\u{B7}' | '\u{387}' | '\u{55F}' | '\u{5F4}' | '\u{2027}' | '\u{FE13}' | '\u{FE55}'
        | '\u{FF1A}' => WordBreak::MidLetter,
        '.' | ',' | ';' | '\u{37E}' | '\u{589}' | '\u{60C}' | '\u{60D}' | '\u{66C}' | '\u{7F8}'
        | '\u{2044}' | '\u{FE10}' | '\u{FE14}' | '\u{FE50}' | '\u{FE54}' | '\u{FF0C}'
        | '\u{FF1B}' => WordBreak::MidNum,
        '_'
        | '\u{202F}'
        | '\u{203F}'
        | '\u{2040}'
        | '\u{2054}'
        | '\u{FE33}'
        | '\u{FE34}'
        | '\u{FE4D}'..='\u{FE4F}'
        | '\u{FF3F}' => WordBreak::ExtendNumLet,
        _ => WordBreak::Other,
    }
}

/// Start indexes (in chars) of the words in `chars`.
fn word_starts(chars: &[char]) -> Vec<bool> {
    use WordBreak::*;
    let classes: Vec<WordBreak> = chars.iter().map(|&c| word_break(c)).collect();
    // Non-Extend positions; Extend characters stay with the preceding character.
    let base: Vec<usize> = (0..chars.len())
        .filter(|&i| classes[i] != Extend || i == 0)
        .collect();
    let mut starts = vec![false; chars.len()];
    for (k, &i) in base.iter().enumerate() {
        if k == 0 {
            starts[i] = true;
            continue;
        }
        let c = classes[i];
        let p = classes[base[k - 1]];
        let p2 = k.checked_sub(2).map(|j| classes[base[j]]);
        let n = base.get(k + 1).map(|&j| classes[j]);
        let joined = matches!(
            (p, c),
            (Letter, Letter)
                | (Letter, Numeric)
                | (Numeric, Letter)
                | (Numeric, Numeric)
                | (Letter | Numeric | ExtendNumLet, ExtendNumLet)
                | (ExtendNumLet, Letter | Numeric)
        ) || (p == Letter && matches!(c, MidLetter | MidNumLet) && n == Some(Letter))
            || (matches!(p, MidLetter | MidNumLet) && p2 == Some(Letter) && c == Letter)
            || (p == Numeric && matches!(c, MidNum | MidNumLet) && n == Some(Numeric))
            || (matches!(p, MidNum | MidNumLet) && p2 == Some(Numeric) && c == Numeric);
        starts[i] = !joined;
    }
    starts
}

/// Unicode titlecase of `c` (the first letter of a capitalized word).
fn titlecase(c: char, out: &mut String) {
    let special = match c {
        '\u{1C4}'..='\u{1C6}' => Some('\u{1C5}'),
        '\u{1C7}'..='\u{1C9}' => Some('\u{1C8}'),
        '\u{1CA}'..='\u{1CC}' => Some('\u{1CB}'),
        '\u{1F1}'..='\u{1F3}' => Some('\u{1F2}'),
        '\u{1F80}'..='\u{1FAF}' => char::from_u32(c as u32 | 0x8),
        '\u{1FB3}' => Some('\u{1FBC}'),
        '\u{1FC3}' => Some('\u{1FCC}'),
        '\u{1FF3}' => Some('\u{1FFC}'),
        _ => None,
    };
    if let Some(t) = special {
        out.push(t);
        return;
    }
    if c == '\u{149}' {
        out.push_str("\u{2BC}N");
        return;
    }
    let mut upper = c.to_uppercase();
    if let Some(first) = upper.next() {
        out.push(first);
        for rest in upper {
            out.extend(rest.to_lowercase());
        }
    }
}

/// `String.capitalized(with: en_US_POSIX)`: in each word the first letter or digit is
/// titlecased and every later character lowercased.
fn capitalized(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let starts = word_starts(&chars);
    let mut out = String::with_capacity(input.len());
    let mut seen_cased_start = false;
    for (i, &c) in chars.iter().enumerate() {
        if starts[i] {
            seen_cased_start = false;
        }
        if seen_cased_start {
            out.extend(c.to_lowercase());
        } else if c.is_alphanumeric() {
            titlecase(c, &mut out);
            seen_cased_start = true;
        } else {
            out.push(c);
        }
    }
    out
}

fn apply_case(conversion: CaseConversion, input: &str) -> String {
    match conversion {
        CaseConversion::Unchanged => input.to_string(),
        CaseConversion::Lowercase => input.to_lowercase(),
        CaseConversion::Uppercase => input.to_uppercase(),
        CaseConversion::TitleCase => capitalized(input),
    }
}

fn is_icu_space(c: char) -> bool {
    c.is_whitespace() || c == '\u{0085}'
}

fn apply_whitespace(rule: &WhitespaceRule, input: &str) -> String {
    let WhitespaceRule::Replace {
        with,
        collapse_runs,
    } = rule
    else {
        return input.to_string();
    };
    let mut out = String::with_capacity(input.len());
    let mut in_run = false;
    for c in input.chars() {
        if is_icu_space(c) {
            if !*collapse_runs || !in_run {
                out.push_str(with);
            }
            in_run = true;
        } else {
            out.push(c);
            in_run = false;
        }
    }
    out
}

fn is_forbidden(c: char) -> bool {
    matches!(
        c,
        '/' | '\\' | ':' | '?' | '%' | '*' | '|' | '"' | '<' | '>'
    ) || is_control_character(c)
}

fn trim_dots(mut s: String, allow_hidden: bool) -> String {
    while s.ends_with('.') {
        s.pop();
    }
    if !allow_hidden {
        while s.starts_with('.') {
            s.remove(0);
        }
    }
    s
}

fn sanitize(input: &str, rule: &Sanitization) -> String {
    if !rule.enabled {
        return input.to_string();
    }
    let safe_replacement: String = rule
        .replacement
        .chars()
        .filter(|c| !is_forbidden(*c))
        .collect();
    let safe_replacement = if safe_replacement.is_empty() {
        "_".to_string()
    } else {
        safe_replacement
    };
    let mut result = String::with_capacity(input.len());
    let mut last_was_replacement = false;
    for c in input.chars() {
        if is_forbidden(c) {
            if !rule.collapse_replacement_runs || !last_was_replacement {
                result.push_str(&safe_replacement);
            }
            last_was_replacement = true;
        } else {
            result.push(c);
            last_was_replacement = false;
        }
    }
    let result = trim_dots(
        trim_whitespace(&result).to_string(),
        rule.allow_hidden_files,
    );
    let fallback: String = rule
        .empty_filename_fallback
        .chars()
        .filter(|c| !is_forbidden(*c))
        .collect();
    let fallback = trim_dots(
        trim_whitespace(&fallback).to_string(),
        rule.allow_hidden_files,
    );
    let safe_fallback = if fallback.is_empty() || fallback == "." || fallback == ".." {
        "untitled".to_string()
    } else {
        fallback
    };
    if result.is_empty() || result == "." || result == ".." {
        safe_fallback
    } else {
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_round_trips_swift_layout() {
        let text = r#"{"caseConversion":"titleCase","components":[{"token":{"_0":{"originalStem":{}}}},{"literal":{"_0":"-"}},{"token":{"_0":{"sequence":{"_0":{"padding":3,"start":1,"step":1}}}}},{"literal":{"_0":"_"}},{"token":{"_0":{"date":{"_0":{"format":"yyyyMMdd","source":{"capture":{"fallback":"fileModification"}}}}}}},{"token":{"_0":{"date":{"_0":{"format":"YYYY-MM-DD","source":{"fileCreation":{}}}}}}},{"token":{"_0":{"date":{"_0":{"format":"yyyyMMdd","source":{"fileModification":{}}}}}}},{"token":{"_0":{"metadata":{"_0":"city"}}}},{"token":{"_0":{"jobTitle":{}}}},{"token":{"_0":{"importTitle":{}}}},{"literal":{"_0":"."}},{"token":{"_0":{"originalExtension":{}}}},{"token":{"_0":{"originalFilename":{}}}}],"missingValuePolicy":{"fallback":{"_0":"X"}},"name":"All","originalFilenameMetadata":"preserveInXMP","sanitization":{"allowHiddenFiles":false,"collapseReplacementRuns":true,"emptyFilenameFallback":"untitled","enabled":true,"replacement":"_"},"schemaVersion":1,"substitutions":[{"literal":{"caseSensitive":false,"find":"a","replacement":"b"}},{"regularExpression":{"anchorsMatchLines":false,"caseInsensitive":true,"pattern":"(\\d+)","replacement":"<$1>"}}],"timeZoneIdentifier":"Europe\/Oslo","unicodeNormalization":"canonicalDecomposed","whitespace":{"replace":{"collapseRuns":true,"with":"_"}}}"#;
        let value: Value = serde_json::from_str(text).unwrap();
        let recipe = BatchRenameRecipe::from_json(&value).unwrap();
        assert_eq!(recipe.time_zone_identifier, "Europe/Oslo");
        assert_eq!(
            recipe.missing_value_policy,
            MissingValuePolicy::Fallback("X".into())
        );
        assert_eq!(recipe.to_json(), value, "re-encodes byte-compatible JSON");
        // Minimal recipe: SwiftUI defaults for every optional key.
        let minimal = BatchRenameRecipe::from_json(&json!({
            "schemaVersion": 1, "name": "M", "components": [{"literal": {"_0": "x"}}]
        }))
        .unwrap();
        assert_eq!(minimal.missing_value_policy, MissingValuePolicy::Block);
        assert_eq!(
            minimal.unicode_normalization,
            UnicodeNormalization::CanonicalComposed
        );
        assert!(
            BatchRenameRecipe::from_json(
                &json!({"schemaVersion": 2, "name": "M", "components": []})
            )
            .is_err()
        );
    }

    #[test]
    fn icu_only_regex_syntax_is_recognized() {
        for pattern in ["(?<=a)b", "a(?!b)", "(a)\\1", "(?<n>a)\\k<n>", "(?>ab)", "a++", "a{2}+"] {
            assert!(uses_icu_only_syntax(pattern), "{pattern}");
        }
        for pattern in ["(?i)a", "(?<n>a)", "\\d+", "[+]", "a+", "\\0"] {
            assert!(!uses_icu_only_syntax(pattern), "{pattern}");
        }
        let mut recipe = BatchRenameRecipe::new("r", vec![Component::Literal("a".into())]);
        recipe.substitutions = vec![Substitution::RegularExpression {
            pattern: "(?<=a)b".into(),
            replacement: String::new(),
            case_insensitive: false,
            anchors_match_lines: false,
        }];
        assert!(validate(&recipe, true).is_ok(), "stored ICU-only patterns stay loadable");
        recipe.substitutions = vec![Substitution::RegularExpression {
            pattern: "(".into(),
            replacement: String::new(),
            case_insensitive: false,
            anchors_match_lines: false,
        }];
        assert!(validate(&recipe, true).is_err());
    }

    #[test]
    fn template_translation_handles_groups_and_escapes() {
        assert_eq!(translate_template("<$1>", 1), "<${1}>");
        assert_eq!(translate_template("$12", 1), "${1}2");
        assert_eq!(translate_template("\\$1 $x", 1), "$$1 $$x");
    }
}

/// Replays `tests/fixtures/swift_compat/rename_recipe_renders.json`, produced by compiling
/// SwiftUI's own `BatchRenameRecipe.swift` + `BatchRenameRecipeRenderer.swift` (see
/// `tests/fixtures/swift_compat/harness/README.md`).
#[cfg(test)]
mod parity_tests {
    use super::*;

    fn date(value: Option<&Value>) -> Option<DateTime<Utc>> {
        let secs = value?.as_f64()?;
        let whole = secs.floor();
        let nanos = ((secs - whole) * 1e9).round() as u32;
        DateTime::from_timestamp(whole as i64, nanos)
    }

    #[test]
    fn renders_match_swiftui_renderer() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../tests/fixtures/swift_compat/rename_recipe_renders.json"
        ))
        .unwrap();
        let recipes = fixture["recipes"].as_array().unwrap();
        let mut failures = Vec::new();
        let cases = fixture["cases"].as_array().unwrap();
        for (i, case) in cases.iter().enumerate() {
            let recipe_json = &recipes[case["r"].as_u64().unwrap() as usize];
            let recipe = BatchRenameRecipe::from_json(recipe_json).unwrap();
            assert_eq!(&recipe.to_json(), recipe_json, "case {i}: JSON round trip");
            let c = &case["context"];
            let context = RenameContext {
                original_filename: c["originalFilename"].as_str().unwrap().to_string(),
                sequence_index: c["sequenceIndex"].as_i64().unwrap(),
                capture_date: date(c.get("captureDate")),
                file_creation_date: date(c.get("fileCreationDate")),
                file_modification_date: date(c.get("fileModificationDate")),
                metadata: c["metadata"]
                    .as_object()
                    .unwrap()
                    .iter()
                    .map(|(k, v)| {
                        (
                            MetadataField::from_raw(k).unwrap(),
                            v.as_str().unwrap().to_string(),
                        )
                    })
                    .collect(),
                job_title: c
                    .get("jobTitle")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                import_title: c
                    .get("importTitle")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            };
            let e = evaluate(&recipe, &context);
            let disposition = match e.disposition {
                Disposition::Rename => "rename",
                Disposition::PreserveOriginal => "preserveOriginal",
                Disposition::Skip => "skip",
                Disposition::Block => "block",
            };
            let expected = case.get("proposedFilename").and_then(Value::as_str);
            let missing: Vec<u64> = e
                .missing_values
                .iter()
                .map(|m| m.component_index as u64)
                .collect();
            let expected_missing: Vec<u64> = case["missing"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(Value::as_u64)
                .collect();
            if disposition != case["disposition"].as_str().unwrap()
                || e.proposed_filename.as_deref() != expected
                || missing != expected_missing
                || e.problems.len() as u64 != case["problems"].as_u64().unwrap()
            {
                failures.push(format!(
                    "case {i}: {recipe_json} ctx {c}\n  swift: {} {:?}\n  rust:  {disposition} {:?}",
                    case["disposition"], expected, e.proposed_filename
                ));
            }
        }
        assert!(
            failures.is_empty(),
            "{} of {} renders differ:\n{}",
            failures.len(),
            cases.len(),
            failures.join("\n")
        );
    }
}

#[cfg(test)]
mod capitalization_tests {
    use super::capitalized;

    /// Outputs of `String.capitalized(with: Locale(identifier: "en_US_POSIX"))` on macOS 27.
    #[test]
    fn matches_foundation_word_rules() {
        let cases = [
            ("a.b", "A.B"),
            ("ab.cd", "Ab.Cd"),
            ("1.a", "1.A"),
            ("ab'cd", "Ab'cd"),
            ("1'a", "1'A"),
            ("a_b", "A_b"),
            ("a:b", "A:B"),
            ("a-b", "A-B"),
            ("a,b", "A,B"),
            ("ab·cd", "Ab·cd"),
            ("a\u{2019}b", "A\u{2019}b"),
            ("3rd", "3rd"),
            ("a3b", "A3b"),
            ("1.5x", "1.5x"),
            ("12.ab", "12.Ab"),
            ("a@b", "A@B"),
            ("it's.ok", "It's.Ok"),
            ("o'neil", "O'neil"),
            ("'ab", "'Ab"),
            ("_foo", "_Foo"),
            ("a\u{ad}b", "A\u{ad}b"),
            ("\u{200d}ab", "\u{200d}Ab"),
            ("ǆemal", "ǅemal"),
            ("ßtraße", "Sstraße"),
            ("ﬁsh", "Fish"),
            ("ŉa", "\u{2BC}Na"),
            ("hello wOrld", "Hello World"),
            ("ÖLÉ", "Ölé"),
            ("a..b", "A..B"),
            ("a'.b", "A'.B"),
            ("a\u{FF0E}b", "A\u{FF0E}b"),
            ("1\u{FF0E}2b", "1\u{FF0E}2b"),
            ("a$b", "A$B"),
            ("_a_b", "_A_b"),
            ("1_a", "1_a"),
            ("ab.\u{301}cd", "Ab.\u{301}Cd"),
            ("ᾳb", "ᾼb"),
            ("a½b", "A½B"),
            ("aⅫb", "Aⅻb"),
            ("αβ.γδ", "Αβ.Γδ"),
            ("ﾃｽﾄ.ab", "ﾃｽﾄ.Ab"),
        ];
        for (input, expected) in cases {
            assert_eq!(capitalized(input), expected, "{input:?}");
        }
    }
}
