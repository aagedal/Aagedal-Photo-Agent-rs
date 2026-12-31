//! SwiftUI's metadata validation (Models/MetadataValidation.swift): versioned validation
//! profiles, their eight requirement types, the rule engine Deadline preflight runs, and the two
//! profiles SwiftUI resolves references against ("Photo Agent Default" and
//! "IPTC-IIM Compatibility").
//!
//! JSON follows SwiftUI's public contract: `{"type": "required", "field": "title"}`. The
//! synthesized `{"required": {"field": "title"}}` shape is accepted on read.

use crate::newer_format::NewerFormatError;
use std::collections::BTreeMap;
use std::sync::LazyLock;

use anyhow::{Result, anyhow, bail};
use serde_json::{Map, Value, json};

use crate::metadata::{DigitalSourceType, PhotoMetadata};

pub const PROFILE_SCHEMA: i64 = 2;

/// `MetadataValidationProfile.currentRequirements` id.
pub const DEFAULT_PROFILE_ID: &str = "605C608F-D256-4A31-A986-51EB878FA699";
/// `MetadataValidationProfile.iptcIIMCompatibility` id.
pub const IIM_PROFILE_ID: &str = "B6CBF166-6A36-4A9D-B4BB-E1CC0A6783E5";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Severity {
    Information,
    Warning,
    Blocker,
}

impl Severity {
    pub fn raw(self) -> &'static str {
        match self {
            Self::Information => "information",
            Self::Warning => "warning",
            Self::Blocker => "blocker",
        }
    }

    pub fn from_raw(raw: &str) -> Option<Self> {
        [Self::Information, Self::Warning, Self::Blocker]
            .into_iter()
            .find(|s| s.raw() == raw)
    }

    fn rank(self) -> u8 {
        match self {
            Self::Blocker => 0,
            Self::Warning => 1,
            Self::Information => 2,
        }
    }
}

/// `MetadataValidationRequirement`. Fields are `MetadataFieldID` raw values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Requirement {
    Required { field: String },
    MinimumLength { field: String, count: i64 },
    MaximumLength { field: String, count: i64 },
    MaximumUtf8Bytes { field: String, count: i64 },
    Pattern { field: String, expression: String },
    AllowedValues { field: String, values: Vec<String> },
    Requires { field: String, when_present: String },
    ForbidsPlaceholder { field: String },
}

impl Requirement {
    pub fn field(&self) -> &str {
        match self {
            Self::Required { field }
            | Self::MinimumLength { field, .. }
            | Self::MaximumLength { field, .. }
            | Self::MaximumUtf8Bytes { field, .. }
            | Self::Pattern { field, .. }
            | Self::AllowedValues { field, .. }
            | Self::Requires { field, .. }
            | Self::ForbidsPlaceholder { field } => field,
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Self::Required { .. } => "required",
            Self::MinimumLength { .. } => "minimumLength",
            Self::MaximumLength { .. } => "maximumLength",
            Self::MaximumUtf8Bytes { .. } => "maximumUTF8Bytes",
            Self::Pattern { .. } => "pattern",
            Self::AllowedValues { .. } => "allowedValues",
            Self::Requires { .. } => "requires",
            Self::ForbidsPlaceholder { .. } => "forbidsPlaceholder",
        }
    }

    fn from_parts(kind: &str, o: &Map<String, Value>) -> Result<Self> {
        let field = known_field(o.get("field"))?;
        let count = || {
            o.get("count")
                .and_then(Value::as_i64)
                .ok_or_else(|| anyhow!("The {kind} requirement needs a count."))
        };
        Ok(match kind {
            "required" => Self::Required { field },
            "minimumLength" => Self::MinimumLength {
                field,
                count: count()?,
            },
            "maximumLength" => Self::MaximumLength {
                field,
                count: count()?,
            },
            "maximumUTF8Bytes" => Self::MaximumUtf8Bytes {
                field,
                count: count()?,
            },
            "pattern" => Self::Pattern {
                field,
                expression: o
                    .get("expression")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow!("The pattern requirement needs an expression."))?
                    .to_string(),
            },
            "allowedValues" => Self::AllowedValues {
                field,
                values: o
                    .get("values")
                    .and_then(Value::as_array)
                    .ok_or_else(|| anyhow!("The allowedValues requirement needs values."))?
                    .iter()
                    .map(|v| {
                        v.as_str()
                            .map(str::to_string)
                            .ok_or_else(|| anyhow!("values must be strings"))
                    })
                    .collect::<Result<_>>()?,
            },
            "requires" => Self::Requires {
                field,
                when_present: known_field(o.get("whenPresent"))?,
            },
            "forbidsPlaceholder" => Self::ForbidsPlaceholder { field },
            other => bail!("Unknown validation requirement type {other}."),
        })
    }

    pub fn from_json(value: &Value) -> Result<Self> {
        let o = value
            .as_object()
            .ok_or_else(|| anyhow!("A validation requirement must be an object."))?;
        if let Some(kind) = o.get("type").and_then(Value::as_str) {
            return Self::from_parts(kind, o);
        }
        // Swift's synthesized associated-value layout, from early development builds.
        for (kind, nested) in o {
            if let Some(nested) = nested.as_object() {
                return Self::from_parts(kind, nested);
            }
        }
        bail!("A validation requirement must contain a type.")
    }

    pub fn to_json(&self) -> Value {
        let mut o = Map::new();
        o.insert("type".into(), json!(self.kind()));
        o.insert("field".into(), json!(self.field()));
        match self {
            Self::MinimumLength { count, .. }
            | Self::MaximumLength { count, .. }
            | Self::MaximumUtf8Bytes { count, .. } => {
                o.insert("count".into(), json!(count));
            }
            Self::Pattern { expression, .. } => {
                o.insert("expression".into(), json!(expression));
            }
            Self::AllowedValues { values, .. } => {
                o.insert("values".into(), json!(values));
            }
            Self::Requires { when_present, .. } => {
                o.insert("whenPresent".into(), json!(when_present));
            }
            Self::Required { .. } | Self::ForbidsPlaceholder { .. } => {}
        }
        Value::Object(o)
    }
}

fn known_field(value: Option<&Value>) -> Result<String> {
    let raw = value
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("A validation requirement needs a field."))?;
    if field_display_name(raw).is_none() {
        bail!("Unknown metadata field {raw}.");
    }
    Ok(raw.to_string())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub id: String,
    pub severity: Severity,
    pub requirement: Requirement,
    pub message: Option<String>,
}

impl Rule {
    pub fn from_json(value: &Value) -> Result<Self> {
        let o = value
            .as_object()
            .ok_or_else(|| anyhow!("A validation rule must be an object."))?;
        Ok(Self {
            id: o
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow!("A validation rule needs an id."))?
                .to_string(),
            severity: o
                .get("severity")
                .and_then(Value::as_str)
                .and_then(Severity::from_raw)
                .ok_or_else(|| anyhow!("A validation rule needs a severity."))?,
            requirement: Requirement::from_json(
                o.get("requirement")
                    .ok_or_else(|| anyhow!("A validation rule needs a requirement."))?,
            )?,
            message: o.get("message").and_then(Value::as_str).map(str::to_string),
        })
    }

    pub fn to_json(&self) -> Value {
        let mut o = Map::new();
        o.insert("id".into(), json!(self.id));
        o.insert("severity".into(), json!(self.severity.raw()));
        o.insert("requirement".into(), self.requirement.to_json());
        if let Some(message) = &self.message {
            o.insert("message".into(), json!(message));
        }
        Value::Object(o)
    }
}

/// `MetadataValidationProfile` (schema 2; schema 1 is read and upgraded).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidationProfile {
    /// Swift `uuidString` (uppercase).
    pub id: String,
    pub name: String,
    pub rules: Vec<Rule>,
}

impl ValidationProfile {
    pub fn from_json(value: &Value) -> Result<Self> {
        let o = value
            .as_object()
            .ok_or_else(|| anyhow!("A validation profile must be an object."))?;
        match o.get("schemaVersion").and_then(Value::as_i64) {
            Some(v) if v > PROFILE_SCHEMA => {
                return Err(NewerFormatError::new("metadata validation profile", v).into());
            }
            Some(v) if v > 0 => {}
            _ => bail!("The metadata validation profile has no valid schema version."),
        }
        Ok(Self {
            id: o
                .get("id")
                .and_then(Value::as_str)
                .and_then(|s| uuid::Uuid::parse_str(s).ok())
                .map(|u| u.to_string().to_ascii_uppercase())
                .ok_or_else(|| anyhow!("A validation profile needs a UUID id."))?,
            name: o
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow!("A validation profile needs a name."))?
                .to_string(),
            rules: o
                .get("rules")
                .and_then(Value::as_array)
                .ok_or_else(|| anyhow!("A validation profile needs rules."))?
                .iter()
                .map(Rule::from_json)
                .collect::<Result<_>>()?,
        })
    }

    pub fn to_json(&self) -> Value {
        json!({
            "schemaVersion": PROFILE_SCHEMA,
            "id": self.id,
            "name": self.name,
            "rules": self.rules.iter().map(Rule::to_json).collect::<Vec<_>>(),
        })
    }
}

// ---------------------------------------------------------------------------------------------
// Fields
// ---------------------------------------------------------------------------------------------

/// `MetadataFieldID.displayName`.
pub fn field_display_name(raw: &str) -> Option<&'static str> {
    crate::iptc_json::HISTORY_FIELDS
        .iter()
        .find(|(key, _)| *key == raw)
        .map(|(_, name)| *name)
}

/// Every `MetadataFieldID` raw value in `allCases` order.
pub fn all_fields() -> impl Iterator<Item = &'static str> {
    crate::iptc_json::HISTORY_FIELDS.iter().map(|(key, _)| *key)
}

/// `MetadataFieldID.editorFields` (the default caption field order).
pub const EDITOR_FIELDS: [&str; 32] = [
    "title",
    "description",
    "extendedDescription",
    "keywords",
    "personShown",
    "organisationShownName",
    "organisationShownCode",
    "copyright",
    "creator",
    "rightsUsageTerms",
    "webStatementOfRights",
    "digitalImageGUID",
    "imageSupplierImageID",
    "imageSupplier",
    "jobId",
    "dateCreated",
    "urgency",
    "sceneCode",
    "subjectCode",
    "mediaTopic",
    "genre",
    "creatorJobTitle",
    "descriptionWriter",
    "credit",
    "source",
    "city",
    "sublocation",
    "provinceState",
    "country",
    "countryCode",
    "event",
    "instructions",
];

fn scalar<'a>(field: &str, m: &'a PhotoMetadata) -> Option<&'a str> {
    Some(match field {
        "title" => &m.headline,
        "description" => &m.description,
        "extendedDescription" => &m.extended_description,
        "creatorJobTitle" => &m.creator_job_title,
        "descriptionWriter" => &m.caption_writer,
        "credit" => &m.credit,
        "copyright" => &m.copyright,
        "rightsUsageTerms" => &m.rights_usage_terms,
        "webStatementOfRights" => &m.web_statement,
        "digitalImageGUID" => &m.digital_image_guid,
        "imageSupplierImageID" => &m.image_supplier_image_id,
        "jobId" => &m.job_id,
        "dateCreated" => m.date_created.as_deref().unwrap_or(""),
        "city" => &m.location_created.city,
        "sublocation" => &m.location_created.sublocation,
        "provinceState" => &m.location_created.state,
        "country" => &m.location_created.country,
        "countryCode" => &m.location_created.country_code,
        "event" => &m.event,
        "instructions" => &m.instructions,
        "source" => &m.source,
        _ => return None,
    })
}

fn list<'a>(field: &str, m: &'a PhotoMetadata) -> Option<&'a [String]> {
    Some(match field {
        "keywords" => &m.keywords,
        "personShown" => &m.person_shown,
        "organisationShownName" => &m.organisation_in_image,
        "organisationShownCode" => &m.organisation_in_image_code,
        "sceneCode" => &m.scene,
        "subjectCode" => &m.subject_code,
        "creator" => &m.creators,
        _ => return None,
    })
}

/// `MetadataFieldID.isEmpty(in:)`.
pub fn is_empty(field: &str, m: &PhotoMetadata) -> bool {
    if let Some(text) = scalar(field, m) {
        return text.is_empty();
    }
    if let Some(values) = list(field, m) {
        return values.is_empty();
    }
    match field {
        "digitalSourceType" => m.digital_source_type.uri().is_none(),
        "urgency" => m.urgency.is_none(),
        "mediaTopic" => m.media_topics.is_empty(),
        "genre" => m.genres.is_empty(),
        "imageSupplier" => m.image_suppliers.is_empty(),
        _ => true,
    }
}

/// `MetadataFieldID.textValue(in:)` (repeatable fields joined with ", ").
pub fn text_value(field: &str, m: &PhotoMetadata) -> Option<String> {
    if let Some(text) = scalar(field, m) {
        return Some(text.to_string());
    }
    if let Some(values) = list(field, m) {
        return Some(values.join(", "));
    }
    match field {
        "digitalSourceType" => m.digital_source_type.uri().map(str::to_string),
        "urgency" => m.urgency.map(|u| u.to_string()),
        "mediaTopic" => Some(term_ids(&m.media_topics).join(", ")),
        "genre" => Some(term_ids(&m.genres).join(", ")),
        "imageSupplier" => (!m.image_suppliers.is_empty())
            .then(|| serde_json::to_string(&m.image_suppliers).unwrap_or_default()),
        _ => None,
    }
}

fn term_ids(terms: &[crate::metadata::CvTerm]) -> Vec<String> {
    terms.iter().map(|t| t.cv_term_id.clone()).collect()
}

/// `MetadataValidationEngine.validationValues(for:in:)`.
fn validation_values(field: &str, m: &PhotoMetadata) -> Vec<String> {
    if let Some(values) = list(field, m) {
        return values.to_vec();
    }
    match field {
        "mediaTopic" => term_ids(&m.media_topics),
        "genre" => term_ids(&m.genres),
        _ => text_value(field, m).into_iter().collect(),
    }
}

// ---------------------------------------------------------------------------------------------
// Engine
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidationIssue {
    pub rule_id: String,
    pub field: String,
    pub severity: Severity,
    pub message: String,
    pub detail: Option<String>,
}

static PLACEHOLDER: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(
        r"\{(?:date(?::[^{}]+)?|dateCreated(?::[^{}]+)?|dateCaptured(?::[^{}]+)?|filename|initials|persons(?::(?:titleFirst|titleAfter|title))?|keywords|gps(?::(?:city|country))?|latitude|longitude|seq(?::\d+)?|field:[^{}]+)\}|\{(?:voiceMemoTranscript|number)\}|\(number\)",
    )
    .expect("placeholder pattern")
});

/// `MetadataTemplatePlaceholderDetector.containsPlaceholder`, including the match variables
/// (`{team1}`, `{team2}`, `{match}`, `{teamCategory…}`, SwiftUI PR #189).
pub fn contains_placeholder(value: &str) -> bool {
    PLACEHOLDER.is_match(value)
        || crate::sports_match_variables::SportsMatchVariables::contains_token(value)
}

/// True when any value of `field` still holds a template placeholder (preflight's check).
pub fn field_contains_placeholder(field: &str, m: &PhotoMetadata) -> bool {
    validation_values(field, m)
        .iter()
        .any(|v| contains_placeholder(v))
}

fn normalize_allowed(field: &str, candidate: &str) -> String {
    let trimmed = candidate.trim();
    match field {
        "digitalSourceType" => DigitalSourceType::from_uri_or_label(trimmed)
            .uri()
            .map(str::to_string)
            .unwrap_or_else(|| trimmed.to_string()),
        "sceneCode" => {
            let code = [
                "http://cv.iptc.org/newscodes/scene/",
                "https://cv.iptc.org/newscodes/scene/",
                "scn:",
            ]
            .iter()
            .find_map(|prefix| trimmed.strip_prefix(prefix))
            .unwrap_or(trimmed);
            if code.len() == 6 && code.chars().all(|c| c.is_ascii_digit()) {
                code.to_string()
            } else {
                trimmed.to_string()
            }
        }
        _ => trimmed.to_string(),
    }
}

/// `MetadataValidationEngine.validate`: issues by severity, then rule order.
pub fn validate(m: &PhotoMetadata, profile: &ValidationProfile) -> Vec<ValidationIssue> {
    let mut issues: Vec<(usize, ValidationIssue)> = profile
        .rules
        .iter()
        .enumerate()
        .filter_map(|(i, rule)| issue(rule, m).map(|issue| (i, issue)))
        .collect();
    issues.sort_by_key(|(i, issue)| (issue.severity.rank(), *i));
    issues.into_iter().map(|(_, issue)| issue).collect()
}

fn issue(rule: &Rule, m: &PhotoMetadata) -> Option<ValidationIssue> {
    let field = rule.requirement.field();
    let name = crate::l10n::tr(field_display_name(field).unwrap_or(field));
    let value = text_value(field, m).map(|v| v.trim().to_string());
    let length = |v: &str| v.chars().count() as i64;
    let make = |message: String, detail: Option<String>| ValidationIssue {
        rule_id: rule.id.clone(),
        field: field.to_string(),
        severity: rule.severity,
        message: rule.message.clone().unwrap_or(message),
        detail,
    };
    match &rule.requirement {
        Requirement::Required { .. } => {
            is_empty(field, m).then(|| make(crate::tr!("%@ is required.", name), None))
        }
        Requirement::MinimumLength { count, .. } => {
            let value = value.filter(|v| *count > 0 && !v.is_empty() && length(v) < *count)?;
            Some(make(
                crate::tr!("%@ must contain at least %lld characters.", name, count),
                Some(crate::tr!("Current length: %lld.", length(&value))),
            ))
        }
        Requirement::MaximumLength { count, .. } => {
            let value = value.filter(|v| *count >= 0 && length(v) > *count)?;
            Some(make(
                crate::tr!("%@ must contain no more than %lld characters.", name, count),
                Some(crate::tr!("Current length: %lld.", length(&value))),
            ))
        }
        Requirement::MaximumUtf8Bytes { count, .. } => {
            let sizes: Vec<i64> = validation_values(field, m)
                .iter()
                .map(|v| v.len() as i64)
                .collect();
            let largest = *sizes.iter().max()?;
            if largest <= *count {
                return None;
            }
            let over = sizes.iter().filter(|s| **s > *count).count();
            Some(make(
                crate::tr!("%@ exceeds the %lld-byte IPTC-IIM limit.", name, count),
                Some(crate::tr!(
                    "Largest UTF-8 value: %lld bytes; values over limit: %lld.",
                    largest,
                    over
                )),
            ))
        }
        Requirement::Pattern { expression, .. } => {
            let value = value.filter(|v| !v.is_empty())?;
            let Ok(regex) = regex::Regex::new(expression) else {
                // Swift's message for an unusable expression is fixed (no rule message).
                return Some(ValidationIssue {
                    rule_id: rule.id.clone(),
                    field: field.to_string(),
                    severity: rule.severity,
                    message: crate::tr!("%@ could not be validated.", name),
                    detail: Some(crate::tr!(
                        "Invalid validation expression in rule %@.",
                        rule.id
                    )),
                });
            };
            let whole = regex
                .find(&value)
                .is_some_and(|m| m.start() == 0 && m.end() == value.len());
            (!whole).then(|| {
                make(
                    crate::tr!("%@ has an invalid format.", name),
                    Some(crate::tr!("Value does not match the configured expression.").into()),
                )
            })
        }
        Requirement::AllowedValues { values, .. } => {
            let allowed: std::collections::HashSet<String> =
                values.iter().map(|v| normalize_allowed(field, v)).collect();
            let rejected = validation_values(field, m)
                .iter()
                .filter(|v| !allowed.contains(&normalize_allowed(field, v)))
                .count();
            (rejected > 0).then(|| {
                make(
                    crate::tr!("%@ contains a value outside the approved vocabulary.", name),
                    Some(crate::tr!("Rejected canonical value count: %lld.", rejected)),
                )
            })
        }
        Requirement::Requires { when_present, .. } => {
            let other = crate::l10n::tr(field_display_name(when_present).unwrap_or(when_present));
            (!is_empty(when_present, m) && is_empty(field, m))
                .then(|| make(crate::tr!("%@ is required when %@ is present.", name, other), None))
        }
        Requirement::ForbidsPlaceholder { .. } => field_contains_placeholder(field, m).then(|| {
            make(
                crate::tr!("%@ contains an unresolved template variable.", name),
                Some(crate::tr!("Resolve template variables before delivery.").into()),
            )
        }),
    }
}

// ---------------------------------------------------------------------------------------------
// Built-in profiles
// ---------------------------------------------------------------------------------------------

/// `MetadataValidationProfile.iptcIIMCompatibility`.
pub fn iptc_iim_compatibility() -> ValidationProfile {
    let rule = |id: &str, field: &str, dataset: &str, count: i64| Rule {
        id: format!("iptc-iim.{id}.maximum-utf8-bytes"),
        severity: Severity::Warning,
        requirement: Requirement::MaximumUtf8Bytes {
            field: field.into(),
            count,
        },
        message: Some(crate::tr!(
            "%@ exceeds the %lld-byte IPTC-IIM %@ limit.",
            crate::l10n::tr(field_display_name(field).unwrap_or(field)),
            count,
            dataset
        )),
    };
    ValidationProfile {
        id: IIM_PROFILE_ID.into(),
        name: "IPTC-IIM Compatibility".into(),
        rules: vec![
            rule("headline", "title", "2:105", 256),
            rule("description", "description", "2:120", 2_000),
            rule("keywords", "keywords", "2:25", 64),
            rule("creator", "creator", "2:80", 32),
            rule("creator-job-title", "creatorJobTitle", "2:85", 32),
            rule("description-writer", "descriptionWriter", "2:122", 32),
            rule("credit", "credit", "2:110", 32),
            rule("copyright", "copyright", "2:116", 128),
            rule("job-id", "jobId", "2:103", 32),
            rule("city", "city", "2:90", 32),
            rule("sublocation", "sublocation", "2:92", 32),
            rule("province-state", "provinceState", "2:95", 32),
            rule("country", "country", "2:101", 64),
            rule("country-code", "countryCode", "2:100", 3),
            rule("urgency", "urgency", "2:10", 1),
            rule("instructions", "instructions", "2:40", 256),
            rule("source", "source", "2:115", 32),
        ],
    }
}

/// `metadataRequirementLevels` values that are not `optional`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequirementLevel {
    WarnOnEmpty,
    Require,
}

/// `MetadataValidationProfile.currentRequirements(levels:minimumLengths:)`.
pub fn current_requirements(
    levels: &BTreeMap<String, RequirementLevel>,
    minimum_lengths: &BTreeMap<String, i64>,
) -> ValidationProfile {
    let mut rules = Vec::new();
    for field in all_fields() {
        let Some(level) = levels.get(field) else {
            continue;
        };
        let severity = match level {
            RequirementLevel::Require => Severity::Blocker,
            RequirementLevel::WarnOnEmpty => Severity::Warning,
        };
        rules.push(Rule {
            id: format!("legacy.required.{field}"),
            severity,
            requirement: Requirement::Required {
                field: field.into(),
            },
            message: None,
        });
        if let Some(&minimum) = minimum_lengths.get(field)
            && minimum > 0
        {
            rules.push(Rule {
                id: format!("legacy.minimumLength.{field}"),
                severity,
                requirement: Requirement::MinimumLength {
                    field: field.into(),
                    count: minimum,
                },
                message: None,
            });
        }
    }
    let allowed = |id: &str, field: &str, values: Vec<String>, message: &str| Rule {
        id: id.into(),
        severity: Severity::Blocker,
        requirement: Requirement::AllowedValues {
            field: field.into(),
            values,
        },
        message: Some(message.into()),
    };
    rules.push(allowed(
        "editorial.country-code.iso-3166-alpha-3",
        "countryCode",
        ISO_3166_ALPHA3
            .split_whitespace()
            .map(str::to_string)
            .collect(),
        crate::tr!("Country Code must be a current ISO 3166-1 alpha-3 code."),
    ));
    rules.push(allowed(
        "editorial.urgency.one-through-eight",
        "urgency",
        (1..=8).map(|n| n.to_string()).collect(),
        crate::tr!("Urgency must be a value from 1 (most urgent) through 8 (least urgent)."),
    ));
    rules.push(allowed(
        "editorial.scene-code.iptc-newscodes",
        "sceneCode",
        IPTC_SCENE_CODES
            .split_whitespace()
            .map(str::to_string)
            .collect(),
        crate::tr!("Scene Code must be a current six-digit IPTC Scene NewsCode."),
    ));
    rules.push(Rule {
        id: "editorial.web-statement-of-rights.http-url".into(),
        severity: Severity::Blocker,
        requirement: Requirement::Pattern {
            field: "webStatementOfRights".into(),
            expression: r"(?i)https?://[^\s]+".into(),
        },
        message: Some(crate::tr!("Web Statement of Rights must be an HTTP or HTTPS URL.").into()),
    });
    ValidationProfile {
        id: DEFAULT_PROFILE_ID.into(),
        name: "Photo Agent Default".into(),
        rules,
    }
}

/// SwiftUI's requirement levels from its preferences (`MetadataRequirements.load`), falling back
/// to the legacy required set, or Headline, Description, Creator and Copyright.
pub fn current_requirements_from_preferences() -> ValidationProfile {
    let settings = crate::swift_settings::bridge();
    let mut levels = BTreeMap::new();
    if settings.has(crate::swift_settings::keys::METADATA_REQUIREMENT_LEVELS) {
        for (field, level) in settings.metadata_requirement_levels() {
            let level = match crate::swift_settings::SwiftRawEnum::raw(level) {
                "require" => RequirementLevel::Require,
                "warnOnEmpty" => RequirementLevel::WarnOnEmpty,
                _ => continue,
            };
            if field_display_name(&field).is_some() {
                levels.insert(field, level);
            }
        }
    } else {
        let legacy: Vec<String> = settings
            .json_value("requiredMetadataFields")
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_else(|| {
                ["title", "description", "creator", "copyright"]
                    .map(String::from)
                    .to_vec()
            });
        for field in legacy
            .into_iter()
            .filter(|f| field_display_name(f).is_some())
        {
            levels.insert(field, RequirementLevel::Require);
        }
    }
    current_requirements(&levels, &settings.metadata_minimum_lengths())
}

/// The profiles a deadline profile's validation reference can name (both UUID spellings work).
pub fn resolve_reference(identifier: &str) -> Option<ValidationProfile> {
    let id = uuid::Uuid::parse_str(identifier)
        .ok()?
        .to_string()
        .to_ascii_uppercase();
    match id.as_str() {
        DEFAULT_PROFILE_ID => Some(current_requirements_from_preferences()),
        IIM_PROFILE_ID => Some(iptc_iim_compatibility()),
        _ => None,
    }
}

/// `ISO3166Country.all` alpha-3 codes.
const ISO_3166_ALPHA3: &str = include_str!("metadata_validation_iso3166.txt");
/// `IPTCSceneCode.all` codes (2025.1 snapshot).
const IPTC_SCENE_CODES: &str = include_str!("metadata_validation_scene_codes.txt");

#[cfg(test)]
mod tests {
    use super::*;

    fn meta() -> PhotoMetadata {
        PhotoMetadata {
            headline: "Goal".into(),
            keywords: vec!["football".into(), "x".repeat(70)],
            ..Default::default()
        }
    }

    #[test]
    fn requirements_round_trip_both_json_shapes() {
        let explicit = json!({"type": "minimumLength", "field": "description", "count": 20});
        let legacy = json!({"minimumLength": {"field": "description", "count": 20}});
        let a = Requirement::from_json(&explicit).unwrap();
        assert_eq!(a, Requirement::from_json(&legacy).unwrap());
        assert_eq!(a.to_json(), explicit);
        assert!(Requirement::from_json(&json!({"type": "required", "field": "nope"})).is_err());
        let profile = json!({"schemaVersion": 1, "id": "605c608f-d256-4a31-a986-51eb878fa699", "name": "P",
            "rules": [{"id": "r", "severity": "warning", "requirement": explicit, "message": "Custom"}]});
        let parsed = ValidationProfile::from_json(&profile).unwrap();
        assert_eq!(parsed.id, DEFAULT_PROFILE_ID);
        assert_eq!(parsed.to_json()["schemaVersion"], 2);
        assert_eq!(parsed.to_json()["rules"][0]["message"], "Custom");
        let mut newer = profile.clone();
        newer["schemaVersion"] = json!(3);
        assert!(crate::newer_format::NewerFormatError::is(&ValidationProfile::from_json(&newer).unwrap_err()));
    }

    #[test]
    fn engine_messages_match_swiftui() {
        let rules = vec![
            Rule {
                id: "a".into(),
                severity: Severity::Warning,
                requirement: Requirement::Required {
                    field: "city".into(),
                },
                message: None,
            },
            Rule {
                id: "b".into(),
                severity: Severity::Blocker,
                requirement: Requirement::Required {
                    field: "creator".into(),
                },
                message: None,
            },
            Rule {
                id: "c".into(),
                severity: Severity::Blocker,
                requirement: Requirement::MinimumLength {
                    field: "title".into(),
                    count: 10,
                },
                message: None,
            },
            Rule {
                id: "d".into(),
                severity: Severity::Warning,
                requirement: Requirement::MaximumUtf8Bytes {
                    field: "keywords".into(),
                    count: 64,
                },
                message: None,
            },
            Rule {
                id: "e".into(),
                severity: Severity::Blocker,
                requirement: Requirement::Requires {
                    field: "credit".into(),
                    when_present: "title".into(),
                },
                message: None,
            },
            Rule {
                id: "f".into(),
                severity: Severity::Blocker,
                requirement: Requirement::Pattern {
                    field: "title".into(),
                    expression: "[A-Z][a-z]+".into(),
                },
                message: None,
            },
            Rule {
                id: "g".into(),
                severity: Severity::Blocker,
                requirement: Requirement::Pattern {
                    field: "title".into(),
                    expression: "[a-z]+".into(),
                },
                message: Some("Lowercase only.".into()),
            },
        ];
        let profile = ValidationProfile {
            id: DEFAULT_PROFILE_ID.into(),
            name: "T".into(),
            rules,
        };
        let issues = validate(&meta(), &profile);
        let messages: Vec<_> = issues
            .iter()
            .map(|i| (i.rule_id.as_str(), i.message.as_str()))
            .collect();
        assert_eq!(
            messages,
            [
                ("b", "Creator is required."),
                ("c", "Headline must contain at least 10 characters."),
                ("e", "Credit is required when Headline is present."),
                ("g", "Lowercase only."),
                ("a", "City is required."),
                ("d", "Keywords exceeds the 64-byte IPTC-IIM limit."),
            ]
        );
        assert_eq!(issues[1].detail.as_deref(), Some("Current length: 4."));
        assert_eq!(
            issues[5].detail.as_deref(),
            Some("Largest UTF-8 value: 70 bytes; values over limit: 1.")
        );
    }

    #[test]
    fn built_in_profiles_and_placeholders() {
        let mut m = meta();
        m.location_created.country_code = "NOR".into();
        m.urgency = Some(9);
        m.scene = vec!["http://cv.iptc.org/newscodes/scene/010100".into()];
        m.web_statement = "ftp://example.com".into();
        m.description = "{persons} at {gps:city}".into();
        let levels = BTreeMap::from([("creator".to_string(), RequirementLevel::WarnOnEmpty)]);
        let issues = validate(&m, &current_requirements(&levels, &BTreeMap::new()));
        let ids: Vec<_> = issues.iter().map(|i| i.rule_id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "editorial.urgency.one-through-eight",
                "editorial.web-statement-of-rights.http-url",
                "legacy.required.creator"
            ]
        );
        assert_eq!(ISO_3166_ALPHA3.split_whitespace().count(), 249);
        assert_eq!(IPTC_SCENE_CODES.split_whitespace().count(), 24);
        assert!(field_contains_placeholder("description", &m));
        assert!(!contains_placeholder("{unknownToken} (2)"));
        assert!(contains_placeholder("Photo (number)"));
        let iim = validate(&m, &iptc_iim_compatibility());
        assert_eq!(
            iim[0].message,
            "Keywords exceeds the 64-byte IPTC-IIM 2:25 limit."
        );
        assert!(resolve_reference("b6cbf166-6a36-4a9d-b4bb-e1cc0a6783e5").is_some());
        assert!(resolve_reference("00000000-0000-4000-8000-000000000000").is_none());
    }
}
