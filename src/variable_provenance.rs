//! Tracked metadata variable provenance, conditional non-empty affixes, configurable list
//! variable separators, and single-pass span-tracking variable resolution.
//!
//! Mirrors SwiftUI PRs #162, #163, #164, and #165 (`VariableProvenance`,
//! `VariableListSeparatorSettings`, `VariableAffixSettingsStore`, and `VariableSpanResolver`).
//!
//! Provenance is persisted strictly in `<folder>/.photo_metadata/<filename>.meta.json` and is
//! never written into embedded IPTC or `.xmp` files. That file is SwiftUI's `MetadataSidecar`:
//! it is edited through [`crate::metadata_sidecar::modify`], and the in-memory model here
//! (UTF-8 byte offsets, Rust field keys, Unix seconds) is converted to SwiftUI's
//! `MetadataVariableProvenance` shape (UTF-16 offsets, `MetadataFieldID` keys, ISO-8601 dates)
//! at that boundary.

use crate::metadata::{PhotoMetadata, TechnicalMeta};
use crate::sports_match_variables::SportsMatchVariables;
use crate::structured_import::canonical_keyword_key;
use crate::templates::{
    VariableContext, VariableResolutionOptions, app_config_dir, resolve_variables_with_options,
};
use chrono::Utc;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::OnceLock;

/// A new id in SwiftUI's `UUID().uuidString` form: SwiftUI decodes span, snapshot and affix
/// rule ids as `UUID`, so anything else makes it reject the whole record.
fn next_uid(_kind: &str) -> String {
    crate::metadata_sidecar::new_uuid_string()
}

// ---------------------------------------------------------------------------
// 1. Configurable List Variable Separators (PR #163 & #164)
// ---------------------------------------------------------------------------

/// Configures how list-based metadata variables (`{persons}`, `{persons:title}`,
/// `{persons:titleFirst}`, `{persons:titleAfter}`, and `{keywords}`) join multiple values.
/// Spaces are preserved literally in all separator fields so users can write `", "`, `"; "`,
/// `" og "`, `" and "`, etc.
///
/// Encoded like SwiftUI's `VariableListSeparatorSettings` (camelCase, missing keys default);
/// the snake_case names earlier Rust builds wrote are still accepted.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct VariableListSeparatorSettings {
    /// Separator between items for `{persons}`, `{persons:title}`, and `{persons:titleFirst}`.
    #[serde(alias = "person_separator")]
    pub person_separator: String,
    /// Optional separator between the second-to-last and last item for people lists (e.g. `" og "` or `" and "`).
    #[serde(alias = "person_final_separator")]
    pub person_final_separator: String,
    /// Separator between items for `{persons:titleAfter}` (defaults to `"; "` because each titled item contains a comma).
    #[serde(alias = "person_title_after_separator")]
    pub person_title_after_separator: String,
    /// Optional final separator for `{persons:titleAfter}`.
    #[serde(alias = "person_title_after_final_separator")]
    pub person_title_after_final_separator: String,
    /// When true (default), `{persons:titleAfter}` falls back to `person_separator` / `person_final_separator`
    /// if none of the people on the photo have a title in Structured Person Shown.
    #[serde(alias = "person_title_after_fallback_to_person_separator")]
    pub person_title_after_fallback_to_person_separator: bool,
    /// Separator between items for `{keywords}`.
    #[serde(alias = "keyword_separator")]
    pub keyword_separator: String,
    /// Optional final separator for `{keywords}`.
    #[serde(alias = "keyword_final_separator")]
    pub keyword_final_separator: String,
}

impl Default for VariableListSeparatorSettings {
    fn default() -> Self {
        Self {
            person_separator: ", ".to_string(),
            person_final_separator: String::new(),
            person_title_after_separator: "; ".to_string(),
            person_title_after_final_separator: String::new(),
            person_title_after_fallback_to_person_separator: true,
            keyword_separator: ", ".to_string(),
            keyword_final_separator: String::new(),
        }
    }
}

impl VariableListSeparatorSettings {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn join(&self, items: &[String], separator: &str, final_separator: &str) -> String {
        match items.len() {
            0 => String::new(),
            1 => items[0].clone(),
            2 => {
                let last = if final_separator.is_empty() {
                    separator
                } else {
                    final_separator
                };
                format!("{}{last}{}", items[0], items[1])
            }
            n => {
                let last = if final_separator.is_empty() {
                    separator
                } else {
                    final_separator
                };
                let head = items[..n - 1].join(separator);
                format!("{head}{last}{}", items[n - 1])
            }
        }
    }

    pub fn format_persons(&self, names: &[String]) -> String {
        self.join(names, &self.person_separator, &self.person_final_separator)
    }

    pub fn format_person_titles(
        &self,
        names: &[String],
        titles_by_canonical_name: &HashMap<String, String>,
    ) -> String {
        let titles: Vec<String> = names
            .iter()
            .filter_map(|n| lookup_title(n, titles_by_canonical_name))
            .collect();
        self.join(
            &titles,
            &self.person_separator,
            &self.person_final_separator,
        )
    }

    pub fn format_persons_title_first(
        &self,
        names: &[String],
        titles_by_canonical_name: &HashMap<String, String>,
    ) -> String {
        let formatted: Vec<String> = names
            .iter()
            .map(|name| {
                if let Some(title) = lookup_title(name, titles_by_canonical_name) {
                    format!("{title} {name}")
                } else {
                    name.clone()
                }
            })
            .collect();
        self.join(
            &formatted,
            &self.person_separator,
            &self.person_final_separator,
        )
    }

    pub fn format_persons_title_after(
        &self,
        names: &[String],
        titles_by_canonical_name: &HashMap<String, String>,
    ) -> String {
        let mut any_had_title = false;
        let formatted: Vec<String> = names
            .iter()
            .map(|name| {
                if let Some(title) = lookup_title(name, titles_by_canonical_name) {
                    any_had_title = true;
                    format!("{name}, {title}")
                } else {
                    name.clone()
                }
            })
            .collect();
        if any_had_title || !self.person_title_after_fallback_to_person_separator {
            self.join(
                &formatted,
                &self.person_title_after_separator,
                &self.person_title_after_final_separator,
            )
        } else {
            self.join(
                &formatted,
                &self.person_separator,
                &self.person_final_separator,
            )
        }
    }

    pub fn format_keywords(&self, keywords: &[String]) -> String {
        self.join(
            keywords,
            &self.keyword_separator,
            &self.keyword_final_separator,
        )
    }
}

fn lookup_title(name: &str, map: &HashMap<String, String>) -> Option<String> {
    let key = canonical_keyword_key(name);
    if key.is_empty() {
        return None;
    }
    let raw = map.get(&key)?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// `UserDefaultsKeys.variableListSeparators`: JSON `Data`, removed when default. Synced.
pub const LIST_SEPARATORS_KEY: &str = "variableListSeparators";
/// `UserDefaultsKeys.variableAffixRules`: JSON `Data` array, removed when empty. Synced.
pub const AFFIX_RULES_KEY: &str = "variableAffixRules";
const LEGACY_LIST_SEPARATORS_FILE: &str = "variable_list_separators.json";
const LEGACY_AFFIX_RULES_FILE: &str = "variable_affix_rules.json";

/// Reads a file earlier Rust builds wrote, once: it is renamed to `<name>.migrated` after its
/// contents reach the SwiftUI defaults, so clearing the setting later does not bring it back.
fn take_legacy_settings_file<T: serde::de::DeserializeOwned>(
    legacy_dir: &Path,
    name: &str,
    store: impl FnOnce(&T) -> anyhow::Result<()>,
) -> Option<T> {
    let path = legacy_dir.join(name);
    let value: T = serde_json::from_str(&std::fs::read_to_string(&path).ok()?).ok()?;
    if store(&value).is_ok() {
        let _ = std::fs::rename(&path, legacy_dir.join(format!("{name}.migrated")));
    }
    Some(value)
}

pub fn load_variable_list_separators() -> VariableListSeparatorSettings {
    load_variable_list_separators_from(crate::swift_defaults::shared(), &app_config_dir())
}

fn load_variable_list_separators_from(
    defaults: &crate::swift_defaults::SwiftDefaults,
    legacy_dir: &Path,
) -> VariableListSeparatorSettings {
    if defaults.get(LIST_SEPARATORS_KEY).is_some() {
        return defaults.json(LIST_SEPARATORS_KEY).unwrap_or_default();
    }
    take_legacy_settings_file(legacy_dir, LEGACY_LIST_SEPARATORS_FILE, |s| {
        save_variable_list_separators_to(defaults, s)
    })
    .unwrap_or_default()
}

pub fn save_variable_list_separators(settings: &VariableListSeparatorSettings) {
    let _ = save_variable_list_separators_to(crate::swift_defaults::shared(), settings);
}

fn save_variable_list_separators_to(
    defaults: &crate::swift_defaults::SwiftDefaults,
    settings: &VariableListSeparatorSettings,
) -> anyhow::Result<()> {
    if settings.is_default() {
        defaults.remove(LIST_SEPARATORS_KEY)
    } else {
        defaults.set_json(LIST_SEPARATORS_KEY, settings)
    }
}

// ---------------------------------------------------------------------------
// 2. Conditional Non-Empty Variable Prefixes & Suffixes (PR #162 & #165)
// ---------------------------------------------------------------------------

/// Common variable tokens offered in Settings -> Metadata -> Variables quick pickers.
pub const SUGGESTED_AFFIX_TOKENS: &[&str] = &[
    "{persons}",
    "{persons:title}",
    "{persons:titleFirst}",
    "{persons:titleAfter}",
    "{field:city}",
    "{field:country}",
    "{field:sublocation}",
    "{field:provinceState}",
    "{field:event}",
    "{field:headline}",
    "{gps:city}",
    "{gps:country}",
    "{gps}",
    "{voiceMemoTranscript}",
    "(number)",
    "{match}",
    "{team1}",
    "{team2}",
    "{teamCategory}",
    "{keywords}",
    "{date}",
    "{dateCreated}",
    "{dateCaptured}",
    "{filename}",
    "{initials}",
];

/// A conditional non-empty prefix and/or suffix attached to a metadata variable token.
/// Affixes are emitted ONLY when the variable resolves to a non-empty value, and apply to
/// prose fields (`description` and `extended_description`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct VariableAffixRule {
    pub id: String,
    pub variable_token: String,
    pub prefix: String,
    pub suffix: String,
    pub is_enabled: bool,
}

impl Default for VariableAffixRule {
    fn default() -> Self {
        Self {
            id: next_uid("affix"),
            variable_token: String::new(),
            prefix: String::new(),
            suffix: String::new(),
            is_enabled: true,
        }
    }
}

impl VariableAffixRule {
    pub fn new(
        variable_token: impl Into<String>,
        prefix: impl Into<String>,
        suffix: impl Into<String>,
    ) -> Self {
        Self {
            id: next_uid("affix"),
            variable_token: variable_token.into(),
            prefix: prefix.into(),
            suffix: suffix.into(),
            is_enabled: true,
        }
    }

    /// Normalizes a variable token so case/formatting variants (e.g. `{field:City}` vs `{field:city}`,
    /// `{number}` vs `(number)`) resolve to the same affix rule.
    pub fn canonical_token(raw: &str) -> String {
        let trimmed = raw.trim();
        if trimmed == "{number}" || trimmed == "(number)" {
            return "(number)".to_string();
        }
        if let Some(inner) = trimmed
            .strip_prefix("{field:")
            .and_then(|s| s.strip_suffix('}'))
        {
            let norm: String = inner
                .chars()
                .filter(|c| !matches!(c, ' ' | '-' | '_'))
                .flat_map(|c| c.to_lowercase())
                .collect();
            return format!("{{field:{norm}}}");
        }
        trimmed.to_string()
    }

    pub fn canonical_key(&self) -> String {
        Self::canonical_token(&self.variable_token)
    }

    #[allow(dead_code)]
    pub fn has_any_affix(&self) -> bool {
        !self.prefix.is_empty() || !self.suffix.is_empty()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EffectiveAffix {
    pub prefix: String,
    pub suffix: String,
    pub is_custom: bool,
}

/// Resolves the effective conditional prefix/suffix for a token.
/// Per-field/template overrides take precedence over global Settings rules, including when
/// an override is disabled (which explicitly suppresses a global rule for that field).
pub fn effective_affixes(
    token: &str,
    overrides: Option<&[VariableAffixRule]>,
    global_rules: &[VariableAffixRule],
) -> EffectiveAffix {
    let canonical = VariableAffixRule::canonical_token(token);
    if let Some(ov) = overrides
        && let Some(m) = ov.iter().find(|r| r.canonical_key() == canonical)
    {
        if m.is_enabled {
            return EffectiveAffix {
                prefix: m.prefix.clone(),
                suffix: m.suffix.clone(),
                is_custom: true,
            };
        } else {
            return EffectiveAffix {
                prefix: String::new(),
                suffix: String::new(),
                is_custom: true,
            };
        }
    }
    if let Some(m) = global_rules
        .iter()
        .find(|r| r.is_enabled && r.canonical_key() == canonical)
    {
        return EffectiveAffix {
            prefix: m.prefix.clone(),
            suffix: m.suffix.clone(),
            is_custom: false,
        };
    }
    EffectiveAffix::default()
}

/// SwiftUI's `VariableAffixRule` encoding (`id` is a `UUID`).
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SwiftAffixRule {
    id: String,
    variable_token: String,
    prefix: String,
    suffix: String,
    is_enabled: bool,
}

impl From<&VariableAffixRule> for SwiftAffixRule {
    fn from(rule: &VariableAffixRule) -> Self {
        Self {
            id: sidecar_id(&rule.id),
            variable_token: rule.variable_token.clone(),
            prefix: rule.prefix.clone(),
            suffix: rule.suffix.clone(),
            is_enabled: rule.is_enabled,
        }
    }
}

impl From<SwiftAffixRule> for VariableAffixRule {
    fn from(rule: SwiftAffixRule) -> Self {
        Self {
            id: rule.id,
            variable_token: rule.variable_token,
            prefix: rule.prefix,
            suffix: rule.suffix,
            is_enabled: rule.is_enabled,
        }
    }
}

pub fn load_variable_affix_rules() -> Vec<VariableAffixRule> {
    load_variable_affix_rules_from(crate::swift_defaults::shared(), &app_config_dir())
}

fn load_variable_affix_rules_from(
    defaults: &crate::swift_defaults::SwiftDefaults,
    legacy_dir: &Path,
) -> Vec<VariableAffixRule> {
    if defaults.get(AFFIX_RULES_KEY).is_some() {
        // Like SwiftUI, an undecodable value reads as no rules.
        return defaults
            .json::<Vec<SwiftAffixRule>>(AFFIX_RULES_KEY)
            .unwrap_or_default()
            .into_iter()
            .map(VariableAffixRule::from)
            .collect();
    }
    take_legacy_settings_file(legacy_dir, LEGACY_AFFIX_RULES_FILE, |rules: &Vec<VariableAffixRule>| {
        save_variable_affix_rules_to(defaults, rules)
    })
    .unwrap_or_default()
}

pub fn save_variable_affix_rules(rules: &[VariableAffixRule]) {
    let _ = save_variable_affix_rules_to(crate::swift_defaults::shared(), rules);
}

fn save_variable_affix_rules_to(
    defaults: &crate::swift_defaults::SwiftDefaults,
    rules: &[VariableAffixRule],
) -> anyhow::Result<()> {
    if rules.is_empty() {
        defaults.remove(AFFIX_RULES_KEY)
    } else {
        let encoded: Vec<SwiftAffixRule> = rules.iter().map(SwiftAffixRule::from).collect();
        defaults.set_json(AFFIX_RULES_KEY, &encoded)
    }
}

// ---------------------------------------------------------------------------
// 3. Tracked Variable Provenance Model (PR #162 & #165)
// ---------------------------------------------------------------------------

/// Snapshot of GPS coordinates at the time `{gps:city}` / `{gps:country}` was resolved so
/// staleness can be detected instantly without issuing network geocode requests.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct VariableProvenanceCoordinate {
    pub latitude: f64,
    pub longitude: f64,
}

impl VariableProvenanceCoordinate {
    pub fn matches(&self, other: Option<Self>, tolerance: f64) -> bool {
        let Some(other) = other else { return false };
        (self.latitude - other.latitude).abs() <= tolerance
            && (self.longitude - other.longitude).abs() <= tolerance
    }
}

/// Tracks one resolved variable occurrence inside a metadata field.
/// `location` and `length` are UTF-8 byte offsets in the field's clean text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VariableProvenanceSpan {
    pub id: String,
    pub location: usize,
    pub length: usize,
    pub variable_token: String,
    pub prefix: String,
    pub suffix: String,
    pub has_custom_affixes: bool,
    pub resolved_value: String,
    pub rendered_text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_coordinate: Option<VariableProvenanceCoordinate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template_name: Option<String>,
    pub resolved_at_unix: i64,
}

impl Default for VariableProvenanceSpan {
    fn default() -> Self {
        Self {
            id: next_uid("span"),
            location: 0,
            length: 0,
            variable_token: String::new(),
            prefix: String::new(),
            suffix: String::new(),
            has_custom_affixes: false,
            resolved_value: String::new(),
            rendered_text: String::new(),
            source_coordinate: None,
            template_name: None,
            resolved_at_unix: Utc::now().timestamp(),
        }
    }
}

impl VariableProvenanceSpan {
    pub fn end_location(&self) -> usize {
        self.location.saturating_add(self.length)
    }

    pub fn is_empty_anchor(&self) -> bool {
        self.length == 0
    }
}

/// Live variable provenance state for one tracked field.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FieldVariableProvenance {
    pub last_resolved_text: String,
    pub spans: Vec<VariableProvenanceSpan>,
}

impl FieldVariableProvenance {
    pub fn new(last_resolved_text: String, mut spans: Vec<VariableProvenanceSpan>) -> Self {
        spans.sort_by_key(|s| (s.location, s.length));
        Self {
            last_resolved_text,
            spans,
        }
    }

    /// True when `current_text` matches `last_resolved_text` and every span slices cleanly
    /// and matches `rendered_text`.
    pub fn is_valid(&self, current_text: &str) -> bool {
        if current_text != self.last_resolved_text {
            return false;
        }
        let len = current_text.len();
        let mut prev_end = 0usize;
        for span in &self.spans {
            let end = span.end_location();
            if span.location < prev_end
                || end > len
                || !current_text.is_char_boundary(span.location)
                || !current_text.is_char_boundary(end)
            {
                return false;
            }
            if &current_text[span.location..end] != span.rendered_text {
                return false;
            }
            prev_end = end;
        }
        true
    }

    /// Aligns provenance to `current_text`, tolerating leading/trailing whitespace normalization
    /// performed by EXIF/XMP serializers without mistaking it for an external edit.
    /// Returns `None` if any non-whitespace content differs (genuine external edit).
    pub fn normalized_for_authoritative_text(&self, current_text: &str) -> Option<Self> {
        if self.is_valid(current_text) {
            return Some(self.clone());
        }

        if current_text.is_empty() {
            if !self.last_resolved_text.chars().all(char::is_whitespace) {
                return None;
            }
            let adjusted: Vec<VariableProvenanceSpan> = self
                .spans
                .iter()
                .filter_map(|span| {
                    if span.is_empty_anchor() || span.rendered_text.chars().all(char::is_whitespace)
                    {
                        let mut copy = span.clone();
                        copy.location = 0;
                        copy.length = 0;
                        copy.rendered_text.clear();
                        Some(copy)
                    } else {
                        None
                    }
                })
                .collect();
            if adjusted.is_empty() {
                return None;
            }
            let cand = Self::new(String::new(), adjusted);
            return cand.is_valid("").then_some(cand);
        }

        let match_start = self.last_resolved_text.find(current_text)?;
        let match_end = match_start + current_text.len();
        let leading = &self.last_resolved_text[..match_start];
        let trailing = &self.last_resolved_text[match_end..];
        if !leading.chars().all(char::is_whitespace) || !trailing.chars().all(char::is_whitespace) {
            return None;
        }

        let lead_shift = match_start as isize;
        let new_len = current_text.len() as isize;
        let mut adjusted = Vec::with_capacity(self.spans.len());

        for span in &self.spans {
            let mut copy = span.clone();
            if copy.is_empty_anchor() {
                let shifted = (copy.location as isize - lead_shift).clamp(0, new_len) as usize;
                if !current_text.is_char_boundary(shifted) {
                    return None;
                }
                copy.location = shifted;
                adjusted.push(copy);
            } else {
                let raw_start = copy.location as isize - lead_shift;
                let raw_end = copy.end_location() as isize - lead_shift;
                let clamped_start = raw_start.clamp(0, new_len);
                let clamped_end = raw_end.clamp(clamped_start, new_len);
                let trimmed_prefix = (clamped_start - raw_start) as usize;
                let trimmed_suffix = (raw_end - clamped_end) as usize;

                if trimmed_prefix > 0 {
                    if !copy.rendered_text.is_char_boundary(trimmed_prefix.min(copy.rendered_text.len())) {
                        return None;
                    }
                    let cut = &copy.rendered_text[..trimmed_prefix.min(copy.rendered_text.len())];
                    if !cut.chars().all(char::is_whitespace) {
                        return None;
                    }
                }
                if trimmed_suffix > 0 {
                    let cut_start = copy.rendered_text.len().saturating_sub(trimmed_suffix);
                    if !copy.rendered_text.is_char_boundary(cut_start) {
                        return None;
                    }
                    let cut = &copy.rendered_text[cut_start..];
                    if !cut.chars().all(char::is_whitespace) {
                        return None;
                    }
                }

                let cs = clamped_start as usize;
                let ce = clamped_end as usize;
                if !current_text.is_char_boundary(cs) || !current_text.is_char_boundary(ce) {
                    return None;
                }
                copy.location = cs;
                copy.length = ce - cs;
                copy.rendered_text = current_text[cs..ce].to_string();
                adjusted.push(copy);
            }
        }

        let cand = Self::new(current_text.to_string(), adjusted);
        cand.is_valid(current_text).then_some(cand)
    }

    /// Updates spans for an exact in-app text edit (`old_text` -> `new_text`):
    /// - Edits strictly outside a span shift its range cleanly.
    /// - Edits touching inside a non-empty span detach that span (manual edits are never overwritten).
    /// - Deleting across a span or empty anchor drops its binding.
    #[cfg(test)]
    pub fn apply_text_change(&mut self, old_text: &str, new_text: &str) {
        self.apply_text_change_with_slot(old_text, new_text, None);
    }

    /// [`Self::apply_text_change`] with SwiftUI's `emptyAnchorInsertionIndex`. `slot` is
    /// `(byte offset, index)`: a pure insertion at that offset keeps the first `index` empty
    /// anchors there on the left and shifts the rest right. Without it every anchor at the
    /// insertion point shifts right.
    ///
    /// After a pure deletion, returns the deletion start and how many empty anchors were already
    /// there. That is the slot to type into next (SwiftUI `postDeleteAnchorSlot`), so deleting
    /// and retyping keeps the anchors on their original sides.
    pub fn apply_text_change_with_slot(
        &mut self,
        old_text: &str,
        new_text: &str,
        slot: Option<(usize, usize)>,
    ) -> Option<(usize, usize)> {
        if old_text == new_text {
            return None;
        }
        if !self.is_valid(old_text) {
            self.spans.clear();
            self.last_resolved_text = new_text.to_string();
            return None;
        }

        // Compute minimal single char-boundary UTF-8 diff range between old_text and new_text.
        let mut prefix = 0usize;
        for (a, b) in old_text.chars().zip(new_text.chars()) {
            if a == b {
                prefix += a.len_utf8();
            } else {
                break;
            }
        }
        let old_rem = &old_text[prefix..];
        let new_rem = &new_text[prefix..];
        let mut suffix = 0usize;
        for (a, b) in old_rem.chars().rev().zip(new_rem.chars().rev()) {
            if a == b {
                suffix += a.len_utf8();
            } else {
                break;
            }
        }

        let edit_start = prefix;
        let edit_end = old_text.len() - suffix;
        let edit_len = edit_end - edit_start;
        let repl_len = new_text.len() - prefix - suffix;
        let delta = repl_len as isize - edit_len as isize;
        let is_pure_insertion = edit_len == 0 && repl_len > 0;
        let insertion_index = slot.filter(|(at, _)| *at == edit_start).map(|(_, index)| index);
        let post_delete_slot = (edit_len > 0 && repl_len == 0).then(|| {
            let here = self
                .spans
                .iter()
                .filter(|s| s.is_empty_anchor() && s.location == edit_start)
                .count();
            (edit_start, here)
        });
        let mut stack_index = 0usize;

        let mut updated = Vec::with_capacity(self.spans.len());
        for span in &self.spans {
            let mut copy = span.clone();
            if copy.is_empty_anchor() {
                let anchor = copy.location;
                if edit_len > 0 && edit_start < anchor && edit_end > anchor {
                    // Deleted across anchor — drop binding.
                    continue;
                } else if is_pure_insertion && anchor == edit_start {
                    // The caret sat after the first `insertion_index` anchors here.
                    let index = stack_index;
                    stack_index += 1;
                    if insertion_index.is_none_or(|left| index >= left) {
                        copy.location = (anchor as isize + delta).max(0) as usize;
                    }
                    updated.push(copy);
                } else if edit_end <= anchor {
                    copy.location = (anchor as isize + delta).max(0) as usize;
                    updated.push(copy);
                } else {
                    updated.push(copy);
                }
            } else {
                let start = copy.location;
                let end = copy.end_location();
                if edit_end <= start {
                    copy.location = (start as isize + delta).max(0) as usize;
                    updated.push(copy);
                } else if edit_start >= end {
                    updated.push(copy);
                } else {
                    // Overlap with manual edit — detach binding so manual edits are protected.
                    continue;
                }
            }
        }

        self.spans = updated
            .into_iter()
            .filter(|s| {
                let e = s.end_location();
                e <= new_text.len()
                    && new_text.is_char_boundary(s.location)
                    && new_text.is_char_boundary(e)
                    && &new_text[s.location..e] == s.rendered_text
            })
            .collect();
        self.last_resolved_text = new_text.to_string();
        post_delete_slot
    }

    pub fn detach_span(&mut self, id: &str) -> bool {
        let before = self.spans.len();
        self.spans.retain(|s| s.id != id);
        self.spans.len() != before
    }

    /// Moves an empty anchor to byte offset `target` without changing the text (SwiftUI
    /// `moveEmptyAnchor`). The target is clamped to the text and snapped out of the interior of
    /// a non-empty span to its nearer boundary. The anchor goes after the spans before the
    /// target and after anchors already there, but before a non-empty span starting there.
    /// Returns whether it moved.
    pub fn move_empty_anchor(&mut self, id: &str, target: usize, current_text: &str) -> bool {
        if !self.is_valid(current_text) {
            return false;
        }
        let Some(index) = self.spans.iter().position(|s| s.id == id) else {
            return false;
        };
        if !self.spans[index].is_empty_anchor() {
            return false;
        }
        let mut target = target.min(current_text.len());
        while !current_text.is_char_boundary(target) {
            target -= 1;
        }
        if let Some(span) = self
            .spans
            .iter()
            .find(|s| s.id != id && !s.is_empty_anchor() && s.location < target && target < s.end_location())
        {
            target = if target - span.location <= span.end_location() - target {
                span.location
            } else {
                span.end_location()
            };
        }
        if self.spans[index].location == target {
            return false;
        }
        let mut moving = self.spans.remove(index);
        moving.location = target;
        // Insert by hand: `new` would re-sort, and the order among co-located anchors matters.
        let insert_at = self
            .spans
            .iter()
            .position(|s| {
                if s.location != target {
                    s.location > target
                } else {
                    !s.is_empty_anchor()
                }
            })
            .unwrap_or(self.spans.len());
        self.spans.insert(insert_at, moving);
        true
    }

    /// Swaps an empty anchor with the co-located empty anchor before (`direction < 0`) or
    /// after it, or else moves it one grapheme that way (SwiftUI `nudgeEmptyAnchor`, which
    /// steps by composed character sequence). Returns whether anything changed.
    pub fn nudge_empty_anchor(&mut self, id: &str, direction: i32, current_text: &str) -> bool {
        use unicode_segmentation::UnicodeSegmentation;
        if direction == 0 || !self.is_valid(current_text) {
            return false;
        }
        let Some(index) = self.spans.iter().position(|s| s.id == id) else {
            return false;
        };
        if !self.spans[index].is_empty_anchor() {
            return false;
        }
        let location = self.spans[index].location;
        let neighbour = if direction < 0 { index.checked_sub(1) } else { Some(index + 1) };
        if let Some(n) = neighbour
            && self
                .spans
                .get(n)
                .is_some_and(|s| s.is_empty_anchor() && s.location == location)
        {
            self.spans.swap(index, n);
            return true;
        }
        let target = if direction < 0 {
            if location == 0 {
                return false;
            }
            current_text[..location]
                .grapheme_indices(true)
                .next_back()
                .map_or(0, |(i, _)| i)
        } else {
            if location >= current_text.len() {
                return false;
            }
            location
                + current_text[location..]
                    .graphemes(true)
                    .next()
                    .map_or(0, str::len)
        };
        self.move_empty_anchor(id, target, current_text)
    }
}

/// Snapshot retained in sidecar history when a tracked field is overwritten externally.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VariableProvenanceHistoryEntry {
    pub id: String,
    pub timestamp_unix: i64,
    pub reason: String,
    pub field_key: String,
    pub previous_text: String,
    pub previous_provenance: FieldVariableProvenance,
}

impl Default for VariableProvenanceHistoryEntry {
    fn default() -> Self {
        Self {
            id: next_uid("hist"),
            timestamp_unix: Utc::now().timestamp(),
            reason: String::new(),
            field_key: String::new(),
            previous_text: String::new(),
            previous_provenance: FieldVariableProvenance::default(),
        }
    }
}

/// App-sidecar container for tracked variable provenance on one photo.
/// Stored ONLY in `<folder>/.photo_metadata/<filename>.meta.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MetadataVariableProvenance {
    pub schema_version: u32,
    pub fields: BTreeMap<String, FieldVariableProvenance>,
    pub history_snapshots: Vec<VariableProvenanceHistoryEntry>,
}

impl Default for MetadataVariableProvenance {
    fn default() -> Self {
        Self {
            schema_version: Self::CURRENT_SCHEMA_VERSION,
            fields: BTreeMap::new(),
            history_snapshots: Vec::new(),
        }
    }
}

impl MetadataVariableProvenance {
    pub const CURRENT_SCHEMA_VERSION: u32 = 1;
    pub const HISTORY_SNAPSHOT_LIMIT: usize = 20;

    /// Prose fields that receive conditional non-empty prefixes and suffixes.
    pub const AFFIX_FIELD_KEYS: &'static [&'static str] = &["description", "extended_description"];

    /// Non-prose tracked fields resolved BEFORE `description` / `extended_description`.
    /// Source fields (date, location, event, job_id) come BEFORE `headline` so `{field:city}`
    /// or `{field:event}` in Headline always sees freshly resolved values (PR #165).
    pub const NON_PROSE_TRACKED_FIELD_KEYS: &'static [&'static str] = &[
        "date_created",
        "city",
        "sublocation",
        "state",
        "country",
        "event",
        "job_id",
        "creator_job_title",
        "caption_writer",
        "credit",
        "copyright",
        "rights_usage_terms",
        "instructions",
        "source",
        "headline",
    ];

    pub const TRACKED_FIELD_KEYS: &'static [&'static str] = &[
        "date_created",
        "city",
        "sublocation",
        "state",
        "country",
        "event",
        "job_id",
        "creator_job_title",
        "caption_writer",
        "credit",
        "copyright",
        "rights_usage_terms",
        "instructions",
        "source",
        "headline",
        "description",
        "extended_description",
    ];

    pub fn is_affix_field(field_key: &str) -> bool {
        Self::AFFIX_FIELD_KEYS.contains(&field_key)
    }

    pub fn is_empty(&self) -> bool {
        self.fields.values().all(|f| f.spans.is_empty()) && self.history_snapshots.is_empty()
    }

    pub fn has_any_live_spans(&self) -> bool {
        self.fields.values().any(|f| !f.spans.is_empty())
    }

    pub fn field_provenance(&self, field_key: &str) -> Option<&FieldVariableProvenance> {
        self.fields.get(field_key).filter(|p| !p.spans.is_empty())
    }

    pub fn set_field_provenance(
        &mut self,
        field_key: &str,
        provenance: Option<FieldVariableProvenance>,
    ) {
        if let Some(p) = provenance
            && !p.spans.is_empty()
        {
            self.fields.insert(field_key.to_string(), p);
        } else {
            self.fields.remove(field_key);
        }
    }

    pub fn archive_snapshot(
        &mut self,
        field_key: &str,
        previous_text: String,
        previous_provenance: FieldVariableProvenance,
        reason: &str,
    ) {
        if previous_provenance.spans.is_empty() {
            return;
        }
        self.history_snapshots.push(VariableProvenanceHistoryEntry {
            id: next_uid("hist"),
            timestamp_unix: Utc::now().timestamp(),
            reason: reason.to_string(),
            field_key: field_key.to_string(),
            previous_text,
            previous_provenance,
        });
        if self.history_snapshots.len() > Self::HISTORY_SNAPSHOT_LIMIT {
            let drop_count = self.history_snapshots.len() - Self::HISTORY_SNAPSHOT_LIMIT;
            self.history_snapshots.drain(0..drop_count);
        }
    }

    /// Reconciles cached provenance against authoritative metadata loaded from file/XMP.
    /// External edits always win: modified fields have previous anchors archived into history.
    pub fn reconciling(&self, metadata: &PhotoMetadata) -> (Self, Vec<String>) {
        let mut copy = self.clone();
        let mut externally_modified = Vec::new();
        let keys: Vec<String> = copy.fields.keys().cloned().collect();
        for key in keys {
            let Some(field_prov) = copy.fields.get(&key).cloned() else {
                continue;
            };
            let authoritative = Self::field_text(&key, metadata);
            if let Some(aligned) = field_prov.normalized_for_authoritative_text(authoritative) {
                copy.fields.insert(key, aligned);
            } else {
                copy.archive_snapshot(
                    &key,
                    field_prov.last_resolved_text.clone(),
                    field_prov,
                    "External edit detected",
                );
                copy.fields.remove(&key);
                externally_modified.push(key);
            }
        }
        externally_modified.sort();
        (copy, externally_modified)
    }

    pub fn field_text<'a>(field_key: &str, metadata: &'a PhotoMetadata) -> &'a str {
        match field_key {
            "headline" => &metadata.headline,
            "description" => &metadata.description,
            "extended_description" => &metadata.extended_description,
            "creator_job_title" => &metadata.creator_job_title,
            "caption_writer" => &metadata.caption_writer,
            "credit" => &metadata.credit,
            "copyright" => &metadata.copyright,
            "rights_usage_terms" => &metadata.rights_usage_terms,
            "job_id" => &metadata.job_id,
            "date_created" => metadata.date_created.as_deref().unwrap_or(""),
            "city" => &metadata.location_created.city,
            "sublocation" => &metadata.location_created.sublocation,
            "state" => &metadata.location_created.state,
            "country" => &metadata.location_created.country,
            "event" => &metadata.event,
            "instructions" => &metadata.instructions,
            "source" => &metadata.source,
            _ => "",
        }
    }

    pub fn set_field_text(field_key: &str, text: String, metadata: &mut PhotoMetadata) {
        match field_key {
            "headline" => metadata.headline = text,
            "description" => metadata.description = text,
            "extended_description" => metadata.extended_description = text,
            "creator_job_title" => metadata.creator_job_title = text,
            "caption_writer" => metadata.caption_writer = text,
            "credit" => metadata.credit = text,
            "copyright" => metadata.copyright = text,
            "rights_usage_terms" => metadata.rights_usage_terms = text,
            "job_id" => metadata.job_id = text,
            "date_created" => {
                metadata.date_created = if text.is_empty() { None } else { Some(text) };
            }
            "city" => metadata.location_created.city = text,
            "sublocation" => metadata.location_created.sublocation = text,
            "state" => metadata.location_created.state = text,
            "country" => metadata.location_created.country = text,
            "event" => metadata.event = text,
            "instructions" => metadata.instructions = text,
            "source" => metadata.source = text,
            _ => {}
        }
    }

    pub fn field_display_name(field_key: &str) -> &'static str {
        match field_key {
            "headline" => tr!("Headline"),
            "description" => tr!("Description"),
            "extended_description" => tr!("Extended Description"),
            "creator_job_title" => tr!("Creator Job Title"),
            "caption_writer" => tr!("Caption Writer"),
            "credit" => tr!("Credit"),
            "copyright" => tr!("Copyright"),
            "rights_usage_terms" => tr!("Usage Terms"),
            "job_id" => tr!("Job ID"),
            "date_created" => tr!("Date Created"),
            "city" => tr!("City"),
            "sublocation" => tr!("Sublocation"),
            "state" => tr!("State / Province"),
            "country" => tr!("Country"),
            "event" => tr!("Event"),
            "instructions" => tr!("Instructions"),
            "source" => tr!("Source"),
            _ => tr!("Field"),
        }
    }

    pub fn normalized_for_persistence(&self) -> Option<Self> {
        let fields: BTreeMap<String, FieldVariableProvenance> = self
            .fields
            .iter()
            .filter(|(_, v)| !v.spans.is_empty())
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        if fields.is_empty() && self.history_snapshots.is_empty() {
            return None;
        }
        let start = self
            .history_snapshots
            .len()
            .saturating_sub(Self::HISTORY_SNAPSHOT_LIMIT);
        Some(Self {
            schema_version: Self::CURRENT_SCHEMA_VERSION,
            fields,
            history_snapshots: self.history_snapshots[start..].to_vec(),
        })
    }

    /// Merges field-scoped provenance updates onto existing sidecar provenance (PR #165):
    /// when `incoming` is `None` and `modified_field_keys` is non-empty, clears live spans on
    /// every modified tracked field so detached/cleared anchors are never resurrected.
    pub fn merged(
        existing: Option<&Self>,
        incoming: Option<&Self>,
        modified_field_keys: &HashSet<String>,
        resulting_metadata: Option<&PhotoMetadata>,
    ) -> Option<Self> {
        if existing.is_none() && incoming.is_none() {
            return None;
        }
        let mut result = existing.cloned().unwrap_or_default();
        if let Some(inc) = incoming {
            if modified_field_keys.is_empty() {
                result.fields = inc.fields.clone();
            } else {
                for &key in Self::TRACKED_FIELD_KEYS {
                    if modified_field_keys.contains(key) {
                        result.set_field_provenance(key, inc.fields.get(key).cloned());
                    } else if let Some(inc_field) = inc.fields.get(key)
                        && let Some(meta) = resulting_metadata
                        && inc_field.is_valid(Self::field_text(key, meta))
                    {
                        result.set_field_provenance(key, Some(inc_field.clone()));
                    }
                }
            }
            let mut seen_ids: HashSet<String> = result
                .history_snapshots
                .iter()
                .map(|h| h.id.clone())
                .collect();
            for entry in &inc.history_snapshots {
                if seen_ids.insert(entry.id.clone()) {
                    result.history_snapshots.push(entry.clone());
                }
            }
            result
                .history_snapshots
                .sort_by_key(|h| h.timestamp_unix);
            if result.history_snapshots.len() > Self::HISTORY_SNAPSHOT_LIMIT {
                let drop_count = result.history_snapshots.len() - Self::HISTORY_SNAPSHOT_LIMIT;
                result.history_snapshots.drain(0..drop_count);
            }
        } else if !modified_field_keys.is_empty() {
            for &key in Self::TRACKED_FIELD_KEYS {
                if modified_field_keys.contains(key) {
                    result.set_field_provenance(key, None);
                }
            }
        }
        result.normalized_for_persistence()
    }
}

/// Freshness of one tracked variable span relative to current photo metadata & settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VariableSpanStaleness {
    Fresh,
    Stale {
        new_raw_value: String,
        new_rendered_text: String,
    },
    StaleNeedsAsyncLookup,
}

impl VariableSpanStaleness {
    pub fn is_stale(&self) -> bool {
        !matches!(self, Self::Fresh)
    }
}

// ---------------------------------------------------------------------------
// 4. Single-Pass Span-Tracking Variable Resolver (PR #162, #163, #164, #165)
// ---------------------------------------------------------------------------

pub struct VariableSpanResolutionContext<'a> {
    pub photo_path: &'a Path,
    pub metadata: &'a PhotoMetadata,
    pub technical: &'a TechnicalMeta,
    pub custom_vars: &'a BTreeMap<String, String>,
    pub sequence_index: usize,
    pub initials: &'a str,
    pub voice_memo_transcript: Option<&'a str>,
    pub person_titles: &'a HashMap<String, String>,
    pub list_separators: &'a VariableListSeparatorSettings,
    pub global_affixes: &'a [VariableAffixRule],
    pub field_affix_overrides: Option<&'a [VariableAffixRule]>,
    pub apply_affixes: bool,
    pub template_name: Option<&'a str>,
    pub recompute_point_in_time_tokens: bool,
}

fn token_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"\{[a-zA-Z0-9_]+(?::[^}]+)?(?:\|[^}]+)?\}|\(number\)")
            .expect("valid variable token regex")
    })
}

pub struct VariableSpanResolver;

impl VariableSpanResolver {
    pub fn is_point_in_time_token(token: &str) -> bool {
        let lower = token.to_ascii_lowercase();
        lower == "{date}"
            || lower == "{today}"
            || lower.starts_with("{date:")
            || lower.starts_with("{today:")
            || lower == "{seq}"
            || lower.starts_with("{seq:")
            || lower == "{sequence}"
            || lower.starts_with("{sequence:")
    }

    /// Resolves all variable tokens in `template` left-to-right, returning clean plain text
    /// and exact UTF-8 byte-offset `FieldVariableProvenance` spans.
    pub fn resolve_template(
        template: &str,
        ctx: &VariableSpanResolutionContext<'_>,
    ) -> (String, FieldVariableProvenance) {
        let mut output = String::with_capacity(template.len() + 32);
        let mut spans = Vec::new();
        let mut cursor = 0usize;
        let now_unix = Utc::now().timestamp();

        for m in token_regex().find_iter(template) {
            if cursor < m.start() {
                output.push_str(&template[cursor..m.start()]);
            }
            let token = m.as_str();
            if let Some((raw_value, coord)) = Self::resolve_token(token, ctx) {
                let affix = if ctx.apply_affixes {
                    effective_affixes(token, ctx.field_affix_overrides, ctx.global_affixes)
                } else {
                    EffectiveAffix::default()
                };
                let rendered = if raw_value.is_empty() {
                    String::new()
                } else {
                    format!("{}{raw_value}{}", affix.prefix, affix.suffix)
                };
                let start = output.len();
                let length = rendered.len();
                output.push_str(&rendered);
                spans.push(VariableProvenanceSpan {
                    id: next_uid("span"),
                    location: start,
                    length,
                    variable_token: token.to_string(),
                    prefix: affix.prefix,
                    suffix: affix.suffix,
                    has_custom_affixes: affix.is_custom,
                    resolved_value: raw_value,
                    rendered_text: rendered,
                    source_coordinate: coord,
                    template_name: ctx.template_name.map(str::to_string),
                    resolved_at_unix: now_unix,
                });
            } else {
                // Unknown token — preserve literally.
                output.push_str(token);
            }
            cursor = m.end();
        }
        if cursor < template.len() {
            output.push_str(&template[cursor..]);
        }

        let prov = FieldVariableProvenance::new(output.clone(), spans);
        (output, prov)
    }

    /// Re-processes existing tracked spans in place AND expands any newly typed literal `{variable}`
    /// tokens in surrounding segments, leaving manual text outside spans untouched.
    pub fn reprocess(
        text: &str,
        provenance: Option<&FieldVariableProvenance>,
        ctx: &VariableSpanResolutionContext<'_>,
    ) -> (String, FieldVariableProvenance) {
        let Some(aligned) = provenance
            .and_then(|p| p.normalized_for_authoritative_text(text))
            .filter(|p| !p.spans.is_empty())
        else {
            return Self::resolve_template(text, ctx);
        };

        let mut output = String::with_capacity(text.len() + 32);
        let mut new_spans = Vec::new();
        let mut cursor = 0usize;

        for span in &aligned.spans {
            if cursor < span.location {
                let seg = &text[cursor..span.location];
                let (seg_text, seg_prov) = Self::resolve_template(seg, ctx);
                let base_offset = output.len();
                output.push_str(&seg_text);
                for mut s in seg_prov.spans {
                    s.location += base_offset;
                    new_spans.push(s);
                }
            }
            let updated = Self::reevaluate_span(span, output.len(), ctx);
            output.push_str(&updated.rendered_text);
            new_spans.push(updated);
            cursor = span.end_location();
        }

        if cursor < text.len() {
            let tail = &text[cursor..];
            let (tail_text, tail_prov) = Self::resolve_template(tail, ctx);
            let base_offset = output.len();
            output.push_str(&tail_text);
            for mut s in tail_prov.spans {
                s.location += base_offset;
                new_spans.push(s);
            }
        }

        let prov = FieldVariableProvenance::new(output.clone(), new_spans);
        (output, prov)
    }

    /// Re-evaluates and splices a single tracked span in `text`, shifting subsequent spans cleanly.
    pub fn reprocess_single_span(
        span_id: &str,
        text: &str,
        provenance: &FieldVariableProvenance,
        ctx: &VariableSpanResolutionContext<'_>,
    ) -> Option<(String, FieldVariableProvenance)> {
        let aligned = provenance.normalized_for_authoritative_text(text)?;
        let idx = aligned.spans.iter().position(|s| s.id == span_id)?;
        let target = &aligned.spans[idx];
        let updated = Self::reevaluate_span(target, target.location, ctx);

        let mut new_text = String::with_capacity(text.len() + updated.length);
        new_text.push_str(&text[..target.location]);
        new_text.push_str(&updated.rendered_text);
        new_text.push_str(&text[target.end_location()..]);

        let delta = updated.length as isize - target.length as isize;
        let mut spans = aligned.spans;
        spans[idx] = updated;
        if delta != 0 {
            for s in &mut spans[idx + 1..] {
                s.location = (s.location as isize + delta).max(0) as usize;
            }
        }
        Some((
            new_text.clone(),
            FieldVariableProvenance::new(new_text, spans),
        ))
    }

    /// Evaluates whether one tracked span is fresh or stale relative to current metadata & settings.
    /// Tolerates EXIF/XMP outer-whitespace trimming on boundary spans (PR #165).
    pub fn evaluate_staleness(
        span: &VariableProvenanceSpan,
        ctx: &VariableSpanResolutionContext<'_>,
    ) -> VariableSpanStaleness {
        let token = span.variable_token.as_str();
        if Self::is_point_in_time_token(token) {
            return VariableSpanStaleness::Fresh;
        }

        let affix = Self::effective_affix_for_existing_span(span, ctx);

        // Match variables need the folder's match setup; without it a span keeps its value.
        if SportsMatchVariables::is_match_token(token) {
            let value = SportsMatchVariables::from_vars(ctx.custom_vars)
                .and_then(|m| m.value(token))
                .unwrap_or_else(|| span.resolved_value.clone());
            let new_rendered = if value.is_empty() {
                String::new()
            } else {
                format!("{}{value}{}", affix.prefix, affix.suffix)
            };
            return if Self::rendered_matches_existing_span(&value, &new_rendered, span, &affix) {
                VariableSpanStaleness::Fresh
            } else {
                VariableSpanStaleness::Stale { new_raw_value: value, new_rendered_text: new_rendered }
            };
        }

        if token.eq_ignore_ascii_case("{gps:city}") || token.eq_ignore_ascii_case("{gps:country}") {
            let cur_coord = match (ctx.metadata.gps_latitude, ctx.metadata.gps_longitude) {
                (Some(lat), Some(lon)) => Some(VariableProvenanceCoordinate {
                    latitude: lat,
                    longitude: lon,
                }),
                _ => None,
            };
            if let Some(coord) = cur_coord {
                if !coord.matches(span.source_coordinate, 1e-6) {
                    return VariableSpanStaleness::StaleNeedsAsyncLookup;
                }
                let new_rendered = if span.resolved_value.is_empty() {
                    String::new()
                } else {
                    format!("{}{}{}", affix.prefix, span.resolved_value, affix.suffix)
                };
                if !Self::rendered_matches_existing_span(
                    &span.resolved_value,
                    &new_rendered,
                    span,
                    &affix,
                ) {
                    return VariableSpanStaleness::Stale {
                        new_raw_value: span.resolved_value.clone(),
                        new_rendered_text: new_rendered,
                    };
                }
                return VariableSpanStaleness::Fresh;
            } else if span.resolved_value.is_empty() && span.rendered_text.is_empty() {
                return VariableSpanStaleness::Fresh;
            }
        }

        let Some((raw_value, _)) = Self::resolve_token(token, ctx) else {
            return VariableSpanStaleness::Fresh;
        };
        let new_rendered = if raw_value.is_empty() {
            String::new()
        } else {
            format!("{}{raw_value}{}", affix.prefix, affix.suffix)
        };
        if Self::rendered_matches_existing_span(&raw_value, &new_rendered, span, &affix) {
            VariableSpanStaleness::Fresh
        } else {
            VariableSpanStaleness::Stale {
                new_raw_value: raw_value,
                new_rendered_text: new_rendered,
            }
        }
    }

    /// Re-process all tracked scalar fields in dependency order (`location/date/event/jobId`
    /// before `headline`, and all non-prose fields before `description` / `extended_description`)
    /// so `{field:city}` in Headline or Description always sees freshly resolved values (PR #165).
    pub fn reprocess_metadata_with_provenance(
        metadata: &mut PhotoMetadata,
        provenance: &mut MetadataVariableProvenance,
        photo_path: &Path,
        technical: &TechnicalMeta,
        custom_vars: &BTreeMap<String, String>,
        sequence_index: usize,
        initials: &str,
        voice_memo_transcript: Option<&str>,
        person_titles: &HashMap<String, String>,
        list_separators: &VariableListSeparatorSettings,
        global_affixes: &[VariableAffixRule],
        template_name: Option<&str>,
    ) {
        let mut working = metadata.clone();
        // 1) Non-prose tracked fields (location/date/event/jobId first, then headline)
        for &key in MetadataVariableProvenance::NON_PROSE_TRACKED_FIELD_KEYS {
            let current_text = MetadataVariableProvenance::field_text(key, &working).to_string();
            let existing_prov = provenance.field_provenance(key).cloned();
            if existing_prov.is_none() && !current_text.contains('{') && !current_text.contains("(number)") {
                continue;
            }
            let ctx = VariableSpanResolutionContext {
                photo_path,
                metadata: &working,
                technical,
                custom_vars,
                sequence_index,
                initials,
                voice_memo_transcript,
                person_titles,
                list_separators,
                global_affixes,
                field_affix_overrides: None,
                apply_affixes: false,
                template_name,
                recompute_point_in_time_tokens: false,
            };
            let (new_text, new_prov) = Self::reprocess(&current_text, existing_prov.as_ref(), &ctx);
            MetadataVariableProvenance::set_field_text(key, new_text.clone(), &mut working);
            MetadataVariableProvenance::set_field_text(key, new_text, metadata);
            provenance.set_field_provenance(key, Some(new_prov));
        }

        // 2) Prose fields (description, extended_description) with conditional affixes
        for &key in MetadataVariableProvenance::AFFIX_FIELD_KEYS {
            let current_text = MetadataVariableProvenance::field_text(key, &working).to_string();
            let existing_prov = provenance.field_provenance(key).cloned();
            if existing_prov.is_none() && !current_text.contains('{') && !current_text.contains("(number)") {
                continue;
            }
            let ctx = VariableSpanResolutionContext {
                photo_path,
                metadata: &working,
                technical,
                custom_vars,
                sequence_index,
                initials,
                voice_memo_transcript,
                person_titles,
                list_separators,
                global_affixes,
                field_affix_overrides: None,
                apply_affixes: true,
                template_name,
                recompute_point_in_time_tokens: false,
            };
            let (new_text, new_prov) = Self::reprocess(&current_text, existing_prov.as_ref(), &ctx);
            MetadataVariableProvenance::set_field_text(key, new_text.clone(), &mut working);
            MetadataVariableProvenance::set_field_text(key, new_text, metadata);
            provenance.set_field_provenance(key, Some(new_prov));
        }
    }

    fn effective_affix_for_existing_span(
        span: &VariableProvenanceSpan,
        ctx: &VariableSpanResolutionContext<'_>,
    ) -> EffectiveAffix {
        if !ctx.apply_affixes {
            return EffectiveAffix::default();
        }
        if span.has_custom_affixes {
            return EffectiveAffix {
                prefix: span.prefix.clone(),
                suffix: span.suffix.clone(),
                is_custom: true,
            };
        }
        effective_affixes(
            &span.variable_token,
            ctx.field_affix_overrides,
            ctx.global_affixes,
        )
    }

    fn rendered_matches_existing_span(
        new_raw_value: &str,
        new_rendered: &str,
        span: &VariableProvenanceSpan,
        affix: &EffectiveAffix,
    ) -> bool {
        if new_rendered == span.rendered_text {
            return true;
        }
        if new_raw_value != span.resolved_value
            || affix.prefix != span.prefix
            || affix.suffix != span.suffix
        {
            return false;
        }
        new_rendered.trim() == span.rendered_text.trim()
    }

    fn reevaluate_span(
        span: &VariableProvenanceSpan,
        offset: usize,
        ctx: &VariableSpanResolutionContext<'_>,
    ) -> VariableProvenanceSpan {
        let affix = Self::effective_affix_for_existing_span(span, ctx);
        if Self::is_point_in_time_token(&span.variable_token) && !ctx.recompute_point_in_time_tokens
        {
            let rendered = if span.resolved_value.is_empty() {
                String::new()
            } else {
                format!("{}{}{}", affix.prefix, span.resolved_value, affix.suffix)
            };
            return VariableProvenanceSpan {
                id: span.id.clone(),
                location: offset,
                length: rendered.len(),
                variable_token: span.variable_token.clone(),
                prefix: affix.prefix,
                suffix: affix.suffix,
                has_custom_affixes: affix.is_custom,
                resolved_value: span.resolved_value.clone(),
                rendered_text: rendered,
                source_coordinate: span.source_coordinate,
                template_name: span.template_name.clone(),
                resolved_at_unix: span.resolved_at_unix,
            };
        }

        // A match span whose folder setup wasn't looked up keeps its value (SwiftUI PR #189).
        let not_looked_up_match = SportsMatchVariables::is_match_token(&span.variable_token)
            && SportsMatchVariables::from_vars(ctx.custom_vars).is_none();
        let resolved = if not_looked_up_match {
            Some((span.resolved_value.clone(), None))
        } else {
            Self::resolve_token(&span.variable_token, ctx)
        };
        let Some((raw_value, coord)) = resolved else {
            return VariableProvenanceSpan {
                location: offset,
                ..span.clone()
            };
        };
        let rendered = if raw_value.is_empty() {
            String::new()
        } else {
            format!("{}{raw_value}{}", affix.prefix, affix.suffix)
        };
        VariableProvenanceSpan {
            id: span.id.clone(),
            location: offset,
            length: rendered.len(),
            variable_token: span.variable_token.clone(),
            prefix: affix.prefix,
            suffix: affix.suffix,
            has_custom_affixes: affix.is_custom,
            resolved_value: raw_value,
            rendered_text: rendered,
            source_coordinate: coord.or(span.source_coordinate),
            template_name: span.template_name.clone(),
            resolved_at_unix: Utc::now().timestamp(),
        }
    }

    fn resolve_token(
        token: &str,
        ctx: &VariableSpanResolutionContext<'_>,
    ) -> Option<(String, Option<VariableProvenanceCoordinate>)> {
        if token == "(number)" || token == "{number}" {
            let val = ctx
                .custom_vars
                .get("number")
                .cloned()
                .unwrap_or_default();
            return Some((val, None));
        }

        let vctx = VariableContext {
            photo_path: ctx.photo_path,
            metadata: ctx.metadata,
            technical: ctx.technical,
            custom_vars: ctx.custom_vars,
            sequence_index: ctx.sequence_index,
        };
        let opts = VariableResolutionOptions {
            voice_memo_transcript: ctx.voice_memo_transcript,
            replace_missing_voice_memo_with_empty: true,
            person_titles: Some(ctx.person_titles),
            list_separators: Some(ctx.list_separators),
            user_initials: if ctx.initials.trim().is_empty() {
                None
            } else {
                Some(ctx.initials.trim())
            },
        };
        let resolved = resolve_variables_with_options(token, &vctx, &opts);
        // If resolve_variables left an unrecognized `{...}` untouched, signal unknown token.
        if resolved == token && token.starts_with('{') && token.ends_with('}') {
            return None;
        }
        let coord = if token.eq_ignore_ascii_case("{gps:city}")
            || token.eq_ignore_ascii_case("{gps:country}")
        {
            match (ctx.metadata.gps_latitude, ctx.metadata.gps_longitude) {
                (Some(latitude), Some(longitude)) => {
                    Some(VariableProvenanceCoordinate { latitude, longitude })
                }
                _ => None,
            }
        } else {
            None
        };
        Some((resolved, coord))
    }
}

// ---------------------------------------------------------------------------
// 5. Sidecar Persistence in `.photo_metadata/<filename>.meta.json` (PR #162)
// ---------------------------------------------------------------------------

/// Rust field key ↔ SwiftUI `MetadataFieldID` raw value, the keys SwiftUI's
/// `MetadataVariableProvenance.fields` and history snapshots use.
const SWIFT_FIELD_KEYS: &[(&str, &str)] = &[
    ("headline", "title"),
    ("description", "description"),
    ("extended_description", "extendedDescription"),
    ("creator_job_title", "creatorJobTitle"),
    ("caption_writer", "descriptionWriter"),
    ("credit", "credit"),
    ("copyright", "copyright"),
    ("rights_usage_terms", "rightsUsageTerms"),
    ("date_created", "dateCreated"),
    ("city", "city"),
    ("sublocation", "sublocation"),
    ("state", "provinceState"),
    ("country", "country"),
    ("event", "event"),
    ("job_id", "jobId"),
    ("instructions", "instructions"),
    ("source", "source"),
];

pub fn swift_field_key(rust_key: &str) -> Option<&'static str> {
    SWIFT_FIELD_KEYS.iter().find(|(r, _)| *r == rust_key).map(|(_, s)| *s)
}

pub fn rust_field_key(swift_key: &str) -> Option<&'static str> {
    SWIFT_FIELD_KEYS.iter().find(|(_, s)| *s == swift_key).map(|(r, _)| *r)
}

/// UTF-8 byte offset → UTF-16 units (SwiftUI's `NSRange`), clamped to a char boundary.
fn utf16_offset(text: &str, byte: usize) -> i64 {
    let mut byte = byte.min(text.len());
    while !text.is_char_boundary(byte) {
        byte -= 1;
    }
    text[..byte].encode_utf16().count() as i64
}

/// UTF-16 units → UTF-8 byte offset, clamped to the text.
fn utf8_offset(text: &str, units: i64) -> usize {
    let mut seen = 0i64;
    for (i, c) in text.char_indices() {
        if seen >= units {
            return i;
        }
        seen += c.len_utf16() as i64;
    }
    text.len()
}

fn sidecar_id(id: &str) -> String {
    if crate::metadata_sidecar::is_uuid_string(id) {
        id.to_uppercase()
    } else {
        crate::metadata_sidecar::uuid_from_seed(id)
    }
}

fn field_to_sidecar(field: &FieldVariableProvenance) -> crate::metadata_sidecar::SidecarFieldProvenance {
    use crate::metadata_sidecar::{SidecarCoordinate, SidecarFieldProvenance, SidecarProvenanceSpan};
    let text = &field.last_resolved_text;
    SidecarFieldProvenance {
        last_resolved_text: text.clone(),
        spans: field
            .spans
            .iter()
            .map(|span| {
                let location = utf16_offset(text, span.location);
                SidecarProvenanceSpan {
                    id: sidecar_id(&span.id),
                    location,
                    length: utf16_offset(text, span.end_location()) - location,
                    variable_token: span.variable_token.clone(),
                    prefix: span.prefix.clone(),
                    suffix: span.suffix.clone(),
                    has_custom_affixes: span.has_custom_affixes,
                    resolved_value: span.resolved_value.clone(),
                    rendered_text: span.rendered_text.clone(),
                    source_coordinate: span
                        .source_coordinate
                        .map(|c| SidecarCoordinate { latitude: c.latitude, longitude: c.longitude }),
                    template_name: span.template_name.clone(),
                    resolved_at: crate::metadata_sidecar::iso8601(span.resolved_at_unix),
                    extra: Default::default(),
                }
            })
            .collect(),
        extra: Default::default(),
    }
}

fn field_from_sidecar(field: &crate::metadata_sidecar::SidecarFieldProvenance) -> FieldVariableProvenance {
    let text = &field.last_resolved_text;
    let spans = field
        .spans
        .iter()
        .map(|span| {
            let start = utf8_offset(text, span.location.max(0));
            let end = utf8_offset(text, span.location.max(0) + span.length.max(0));
            VariableProvenanceSpan {
                id: span.id.clone(),
                location: start,
                length: end.saturating_sub(start),
                variable_token: span.variable_token.clone(),
                prefix: span.prefix.clone(),
                suffix: span.suffix.clone(),
                has_custom_affixes: span.has_custom_affixes,
                resolved_value: span.resolved_value.clone(),
                rendered_text: span.rendered_text.clone(),
                source_coordinate: span.source_coordinate.map(|c| VariableProvenanceCoordinate {
                    latitude: c.latitude,
                    longitude: c.longitude,
                }),
                template_name: span.template_name.clone(),
                resolved_at_unix: crate::metadata_sidecar::parse_iso8601(&span.resolved_at).unwrap_or(0),
            }
        })
        .collect();
    FieldVariableProvenance::new(text.clone(), spans)
}

/// The SwiftUI-shaped record for this provenance. Field keys become `MetadataFieldID` raw
/// values and offsets UTF-16 units.
pub fn provenance_to_sidecar(
    provenance: &MetadataVariableProvenance,
) -> crate::metadata_sidecar::SidecarVariableProvenance {
    use crate::metadata_sidecar::{SidecarProvenanceHistoryEntry, SidecarVariableProvenance};
    let key = |k: &str| swift_field_key(k).map_or_else(|| k.to_string(), str::to_string);
    SidecarVariableProvenance {
        schema_version: MetadataVariableProvenance::CURRENT_SCHEMA_VERSION as i64,
        fields: provenance
            .fields
            .iter()
            .filter(|(_, f)| !f.spans.is_empty())
            .map(|(k, f)| (key(k), field_to_sidecar(f)))
            .collect(),
        history_snapshots: provenance
            .history_snapshots
            .iter()
            .map(|h| SidecarProvenanceHistoryEntry {
                id: sidecar_id(&h.id),
                timestamp: crate::metadata_sidecar::iso8601(h.timestamp_unix),
                reason: h.reason.clone(),
                field_key: key(&h.field_key),
                previous_text: h.previous_text.clone(),
                previous_provenance: field_to_sidecar(&h.previous_provenance),
                extra: Default::default(),
            })
            .collect(),
        extra: Default::default(),
    }
}

/// This app's provenance from the SwiftUI record. Live fields this app does not track (for
/// example `webStatementOfRights`) are skipped here and kept in the file by
/// [`save_photo_provenance`].
pub fn provenance_from_sidecar(
    record: &crate::metadata_sidecar::SidecarVariableProvenance,
) -> MetadataVariableProvenance {
    let key = |k: &str| rust_field_key(k).map_or_else(|| k.to_string(), str::to_string);
    MetadataVariableProvenance {
        schema_version: MetadataVariableProvenance::CURRENT_SCHEMA_VERSION,
        fields: record
            .fields
            .iter()
            .filter_map(|(k, f)| rust_field_key(k).map(|r| (r.to_string(), field_from_sidecar(f))))
            .collect(),
        history_snapshots: record
            .history_snapshots
            .iter()
            .map(|h| VariableProvenanceHistoryEntry {
                id: h.id.clone(),
                timestamp_unix: crate::metadata_sidecar::parse_iso8601(&h.timestamp).unwrap_or(0),
                reason: h.reason.clone(),
                field_key: key(&h.field_key),
                previous_text: h.previous_text.clone(),
                previous_provenance: field_from_sidecar(&h.previous_provenance),
            })
            .collect(),
    }
}

/// Variable provenance from the photo's SwiftUI sidecar, or from the snake_case envelope older
/// Rust builds wrote.
pub fn load_photo_provenance(photo_path: &Path) -> Option<MetadataVariableProvenance> {
    let mut sidecar = crate::metadata_sidecar::load(photo_path).ok()??;
    if let Some(legacy) = sidecar.take_legacy_rust_provenance() {
        return serde_json::from_value::<MetadataVariableProvenance>(legacy)
            .ok()?
            .normalized_for_persistence();
    }
    sidecar
        .variable_provenance
        .as_ref()
        .map(provenance_from_sidecar)
        .and_then(|p| p.normalized_for_persistence())
}

/// Stores variable provenance in the photo's SwiftUI sidecar without touching its other keys.
/// `None` clears the provenance only; the file itself is never deleted.
pub fn save_photo_provenance(photo_path: &Path, provenance: Option<&MetadataVariableProvenance>) {
    let normalized = provenance.and_then(|p| p.normalized_for_persistence());
    let result = crate::metadata_sidecar::modify_extension(photo_path, |sidecar| {
        let _ = sidecar.take_legacy_rust_provenance();
        let previous = sidecar.variable_provenance.take();
        let mut record = normalized.as_ref().map(provenance_to_sidecar);
        // Keep SwiftUI's live provenance for fields this app does not track.
        if let Some(previous) = previous {
            let untracked: Vec<_> = previous
                .fields
                .into_iter()
                .filter(|(k, f)| rust_field_key(k).is_none() && !f.spans.is_empty())
                .collect();
            if !untracked.is_empty() {
                let target = record.get_or_insert_with(|| crate::metadata_sidecar::SidecarVariableProvenance {
                    schema_version: MetadataVariableProvenance::CURRENT_SCHEMA_VERSION as i64,
                    fields: BTreeMap::new(),
                    history_snapshots: Vec::new(),
                    extra: Default::default(),
                });
                target.fields.extend(untracked);
            }
            if let Some(target) = record.as_mut() {
                target.extra = previous.extra;
            }
        }
        sidecar.variable_provenance = record;
    });
    if let Err(e) = result {
        eprintln!("Could not save variable provenance for {}: {e}", photo_path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sidecar_photo(tag: &str) -> std::path::PathBuf {
        crate::metadata_sidecar::tests::temp_folder(tag).join("IMG_1.jpg")
    }

    /// A description "Tromsø 🌧 · {city}" with "Bodø" resolved at the end.
    fn non_ascii_provenance() -> MetadataVariableProvenance {
        let text = "Tromsø 🌧 · Bodø".to_string();
        let location = text.find("Bodø").unwrap();
        let span = VariableProvenanceSpan {
            id: "span-1-1".to_string(),
            location,
            length: "Bodø".len(),
            variable_token: "{city}".to_string(),
            resolved_value: "Bodø".to_string(),
            rendered_text: "Bodø".to_string(),
            resolved_at_unix: 1_791_137_759,
            ..Default::default()
        };
        let field = FieldVariableProvenance::new(text.clone(), vec![span]);
        let mut provenance = MetadataVariableProvenance::default();
        provenance.fields.insert("headline".to_string(), field.clone());
        provenance.history_snapshots.push(VariableProvenanceHistoryEntry {
            id: "hist-1-2".to_string(),
            timestamp_unix: 1_791_137_700,
            reason: "replaced".to_string(),
            field_key: "caption_writer".to_string(),
            previous_text: text,
            previous_provenance: field,
        });
        provenance
    }

    #[test]
    fn template_apply_without_variables_keeps_the_swift_sidecar() {
        let photo = sidecar_photo("novars");
        let path = crate::metadata_sidecar::sidecar_path(&photo).unwrap();
        std::fs::write(&path, crate::metadata_sidecar::tests::SWIFT_FIXTURE).unwrap();

        save_photo_provenance(&photo, None);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            crate::metadata_sidecar::tests::SWIFT_FIXTURE,
            "clearing provenance that was never there must not touch the file"
        );

        save_photo_provenance(&photo, Some(&non_ascii_provenance()));
        save_photo_provenance(&photo, None);
        let after: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let before: serde_json::Value =
            serde_json::from_str(crate::metadata_sidecar::tests::SWIFT_FIXTURE).unwrap();
        for key in ["history", "imageMetadataSnapshot", "metadata", "pendingChanges", "someFutureKey", "voiceMemoTranscript"] {
            assert_eq!(after[key], before[key], "{key}");
        }
        assert!(after.get("variableProvenance").is_none());

        // No sidecar and nothing to store: no file appears.
        let bare = sidecar_photo("bare");
        save_photo_provenance(&bare, None);
        assert!(!crate::metadata_sidecar::sidecar_path(&bare).unwrap().exists());
    }

    #[test]
    fn provenance_is_stored_in_swift_shape_with_utf16_offsets() {
        let photo = sidecar_photo("utf16");
        let path = crate::metadata_sidecar::sidecar_path(&photo).unwrap();
        std::fs::write(&path, crate::metadata_sidecar::tests::SWIFT_FIXTURE).unwrap();
        let provenance = non_ascii_provenance();
        save_photo_provenance(&photo, Some(&provenance));

        let json: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let record = &json["variableProvenance"];
        assert_eq!(record["schemaVersion"], 1);
        let span = &record["fields"]["title"]["spans"][0];
        // "Tromsø 🌧 · " is 12 UTF-16 units (the emoji is a surrogate pair) but 16 UTF-8 bytes.
        assert_eq!(span["location"], 12);
        assert_eq!(span["length"], 4);
        assert_eq!(span["variableToken"], "{city}");
        assert_eq!(span["hasCustomAffixes"], false);
        assert_eq!(span["resolvedAt"], "2026-10-04T18:15:59Z");
        assert!(crate::metadata_sidecar::is_uuid_string(span["id"].as_str().unwrap()));
        let history = &record["historySnapshots"][0];
        assert_eq!(history["fieldKey"], "descriptionWriter");
        assert_eq!(history["timestamp"], "2026-10-04T18:15:00Z");
        assert_eq!(history["previousProvenance"]["spans"][0]["location"], 12);
        assert_eq!(json["someFutureKey"], "kept");

        let loaded = load_photo_provenance(&photo).unwrap();
        let field = &loaded.fields["headline"];
        let span = &field.spans[0];
        assert_eq!(&field.last_resolved_text[span.location..span.end_location()], "Bodø");
        assert_eq!(span.resolved_at_unix, 1_791_137_759);
        assert_eq!(loaded.history_snapshots[0].field_key, "caption_writer");
        assert_eq!(loaded.history_snapshots[0].timestamp_unix, 1_791_137_700);

        // Saving what was loaded keeps the ids SwiftUI already knows.
        let id = record["fields"]["title"]["spans"][0]["id"].clone();
        save_photo_provenance(&photo, Some(&loaded));
        let again: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(again["variableProvenance"]["fields"]["title"]["spans"][0]["id"], id);
    }

    #[test]
    fn swift_fields_this_app_does_not_track_survive_a_save() {
        let photo = sidecar_photo("untracked");
        let path = crate::metadata_sidecar::sidecar_path(&photo).unwrap();
        std::fs::write(
            &path,
            r#"{"schemaVersion":1,"version":1,"sourceFile":"IMG_1.jpg","pendingChanges":false,
               "variableProvenance":{"schemaVersion":1,"historySnapshots":[],"fields":{
                 "webStatementOfRights":{"lastResolvedText":"https://x","spans":[{
                   "id":"8D5E1E1E-6A8B-4E0C-9C55-2F1F7E7B0B11","location":0,"length":9,
                   "variableToken":"{url}","prefix":"","suffix":"","hasCustomAffixes":false,
                   "resolvedValue":"https://x","renderedText":"https://x",
                   "resolvedAt":"2026-10-04T18:15:59Z"}]}}}}"#,
        )
        .unwrap();
        assert!(load_photo_provenance(&photo).is_none());

        save_photo_provenance(&photo, Some(&non_ascii_provenance()));
        let json: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let fields = &json["variableProvenance"]["fields"];
        assert_eq!(fields["webStatementOfRights"]["spans"][0]["variableToken"], "{url}");
        assert!(fields["title"].is_object());

        save_photo_provenance(&photo, None);
        let json: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let fields = json["variableProvenance"]["fields"].as_object().unwrap();
        assert_eq!(fields.keys().collect::<Vec<_>>(), vec!["webStatementOfRights"]);
    }

    #[test]
    fn legacy_rust_envelope_is_read_and_rewritten_as_swift() {
        let photo = sidecar_photo("legacy");
        let path = crate::metadata_sidecar::sidecar_path(&photo).unwrap();
        let legacy = serde_json::json!({
            "schema_version": 1,
            "variable_provenance": serde_json::to_value(non_ascii_provenance()).unwrap(),
        });
        std::fs::write(&path, serde_json::to_vec_pretty(&legacy).unwrap()).unwrap();

        let loaded = load_photo_provenance(&photo).unwrap();
        assert_eq!(loaded.fields["headline"].spans[0].rendered_text, "Bodø");

        save_photo_provenance(&photo, Some(&loaded));
        let json: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(json.get("variable_provenance").is_none());
        assert!(json.get("schema_version").is_none());
        assert_eq!(json["sourceFile"], "IMG_1.jpg");
        assert_eq!(json["variableProvenance"]["fields"]["title"]["spans"][0]["location"], 12);
    }

    fn defaults_in(dir: &Path) -> crate::swift_defaults::SwiftDefaults {
        crate::swift_defaults::SwiftDefaults::json_file(dir.join("defaults.json"))
    }

    #[test]
    fn affix_rules_live_in_swift_defaults_and_migrate_once() {
        let dir = crate::metadata_sidecar::tests::temp_folder("affix-defaults");
        let defaults = defaults_in(&dir);
        std::fs::write(
            dir.join(LEGACY_AFFIX_RULES_FILE),
            r#"[{"id":"affix-1-1","variable_token":"{field:city}","prefix":"","suffix":": ","is_enabled":true}]"#,
        )
        .unwrap();

        let migrated = load_variable_affix_rules_from(&defaults, &dir);
        assert_eq!(migrated.len(), 1);
        assert!(!dir.join(LEGACY_AFFIX_RULES_FILE).exists());
        assert!(dir.join(format!("{LEGACY_AFFIX_RULES_FILE}.migrated")).exists());
        let stored: serde_json::Value = defaults.json(AFFIX_RULES_KEY).unwrap();
        let rule = &stored[0];
        assert!(crate::metadata_sidecar::is_uuid_string(rule["id"].as_str().unwrap()));
        assert_eq!(rule["variableToken"], "{field:city}");
        assert_eq!(rule["suffix"], ": ");
        assert_eq!(rule["isEnabled"], true);
        assert_eq!(rule.as_object().unwrap().len(), 5);

        // SwiftUI's own value wins, and its ids survive a save.
        let swift = r#"[{"id":"8D5E1E1E-6A8B-4E0C-9C55-2F1F7E7B0B11","variableToken":"{gps}","prefix":"(","suffix":")","isEnabled":false}]"#;
        defaults
            .set(AFFIX_RULES_KEY, Some(crate::swift_defaults::DefaultsValue::data(swift.as_bytes().to_vec())))
            .unwrap();
        let rules = load_variable_affix_rules_from(&defaults, &dir);
        assert_eq!(rules[0].id, "8D5E1E1E-6A8B-4E0C-9C55-2F1F7E7B0B11");
        assert!(!rules[0].is_enabled);
        save_variable_affix_rules_to(&defaults, &rules).unwrap();
        assert_eq!(defaults.data(AFFIX_RULES_KEY).unwrap(), swift.as_bytes());

        // Clearing removes the key, and the migrated file does not come back.
        save_variable_affix_rules_to(&defaults, &[]).unwrap();
        assert!(defaults.get(AFFIX_RULES_KEY).is_none());
        assert!(load_variable_affix_rules_from(&defaults, &dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn list_separators_live_in_swift_defaults_and_migrate_once() {
        let dir = crate::metadata_sidecar::tests::temp_folder("separator-defaults");
        let defaults = defaults_in(&dir);
        std::fs::write(
            dir.join(LEGACY_LIST_SEPARATORS_FILE),
            r#"{"person_separator":", ","person_final_separator":" og "}"#,
        )
        .unwrap();
        let migrated = load_variable_list_separators_from(&defaults, &dir);
        assert_eq!(migrated.person_final_separator, " og ");
        assert_eq!(migrated.person_title_after_separator, "; ");
        let stored: serde_json::Value = defaults.json(LIST_SEPARATORS_KEY).unwrap();
        assert_eq!(stored["personFinalSeparator"], " og ");
        assert_eq!(stored["personTitleAfterFallbackToPersonSeparator"], true);

        // SwiftUI omits nothing, but decodes missing keys as defaults; so does this.
        defaults
            .set(
                LIST_SEPARATORS_KEY,
                Some(crate::swift_defaults::DefaultsValue::data(br#"{"keywordFinalSeparator":" and "}"#.to_vec())),
            )
            .unwrap();
        let loaded = load_variable_list_separators_from(&defaults, &dir);
        assert_eq!(loaded.keyword_final_separator, " and ");
        assert_eq!(loaded.person_final_separator, "");

        save_variable_list_separators_to(&defaults, &VariableListSeparatorSettings::default()).unwrap();
        assert!(defaults.get(LIST_SEPARATORS_KEY).is_none());
        assert!(load_variable_list_separators_from(&defaults, &dir).is_default());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn anchor(token: &str, location: usize) -> VariableProvenanceSpan {
        VariableProvenanceSpan {
            location,
            variable_token: token.to_string(),
            ..Default::default()
        }
    }

    fn ids(field: &FieldVariableProvenance) -> Vec<String> {
        field.spans.iter().map(|s| s.id.clone()).collect()
    }

    /// SwiftUI `emptyAnchorCaretSlotPreservesOrder`.
    #[test]
    fn empty_anchor_caret_slot_preserves_order() {
        let a = anchor("{persons}", 0);
        let b = anchor("{field:event}", 3);
        let mut prov = FieldVariableProvenance::new("foo".to_string(), vec![a.clone(), b.clone()]);

        // Delete "foo": both anchors collapse to 0 in their original order, and the caret's
        // slot is after A, the one anchor that was already at the deletion start.
        let slot = prov.apply_text_change_with_slot("foo", "", None);
        assert_eq!(ids(&prov), vec![a.id.clone(), b.id.clone()]);
        assert_eq!(prov.spans.iter().map(|s| s.location).collect::<Vec<_>>(), vec![0, 0]);
        assert_eq!(slot, Some((0, 1)));

        // Retype "bar" between A and B: A stays at 0, B shifts to 3.
        assert_eq!(prov.apply_text_change_with_slot("", "bar", Some((0, 1))), None);
        assert_eq!(ids(&prov), vec![a.id.clone(), b.id.clone()]);
        assert_eq!(prov.spans[0].location, 0);
        assert_eq!(prov.spans[1].location, 3);

        // Type "!" after B (slot 1 at offset 3): B stays at 3.
        prov.apply_text_change_with_slot("bar", "bar!", Some((3, 1)));
        assert_eq!(prov.spans[0].location, 0);
        assert_eq!(prov.spans[1].location, 3);
        assert!(prov.is_valid("bar!"));

        // Without a slot an insertion at an anchor pushes it right, as before.
        prov.apply_text_change("bar!", "Xbar!");
        assert_eq!(prov.spans[0].location, 1);
    }

    /// SwiftUI `moveAndNudgeEmptyAnchors`.
    #[test]
    fn move_and_nudge_empty_anchors() {
        let city = VariableProvenanceSpan {
            location: 0,
            length: 4,
            variable_token: "{field:city}".to_string(),
            resolved_value: "Oslo".to_string(),
            rendered_text: "Oslo".to_string(),
            ..Default::default()
        };
        let a = anchor("{persons}", 6);
        let b = anchor("{field:event}", 6);
        let text = "Oslo: test";
        let mut prov =
            FieldVariableProvenance::new(text.to_string(), vec![city.clone(), a.clone(), b.clone()]);

        // Nudging B left swaps it with the co-located A.
        assert!(prov.nudge_empty_anchor(&b.id, -1, text));
        assert_eq!(ids(&prov), vec![city.id.clone(), b.id.clone(), a.id.clone()]);
        assert!(prov.is_valid(text));

        // Moving A into "Oslo" snaps it to the nearer boundary, 0, ahead of the city span.
        assert!(prov.move_empty_anchor(&a.id, 1, text));
        assert_eq!(prov.spans.iter().find(|s| s.id == a.id).unwrap().location, 0);
        assert_eq!(ids(&prov), vec![a.id.clone(), city.id.clone(), b.id.clone()]);
        assert!(prov.is_valid(text));

        // To the end of the text.
        assert!(prov.move_empty_anchor(&a.id, 10, text));
        assert_eq!(prov.spans.last().unwrap().id, a.id);
        assert_eq!(prov.spans.last().unwrap().location, 10);
        assert!(prov.is_valid(text));
        assert!(!prov.move_empty_anchor(&a.id, 99, text), "already at the clamped end");
    }

    #[test]
    fn nudging_steps_over_whole_graphemes() {
        // "e" + combining acute, then a flag (two regional indicators).
        let text = "e\u{301}🇳🇴";
        let a = anchor("{persons}", 0);
        let mut prov = FieldVariableProvenance::new(text.to_string(), vec![a.clone()]);
        assert!(prov.nudge_empty_anchor(&a.id, 1, text));
        assert_eq!(prov.spans[0].location, "e\u{301}".len());
        assert!(prov.nudge_empty_anchor(&a.id, 1, text));
        assert_eq!(prov.spans[0].location, text.len());
        assert!(!prov.nudge_empty_anchor(&a.id, 1, text));
        assert!(prov.nudge_empty_anchor(&a.id, -1, text));
        assert_eq!(prov.spans[0].location, "e\u{301}".len());
    }

    #[test]
    fn utf16_offsets_convert_both_ways() {
        let text = "a🌧ø";
        assert_eq!(utf16_offset(text, 0), 0);
        assert_eq!(utf16_offset(text, 1), 1);
        assert_eq!(utf16_offset(text, 5), 3);
        assert_eq!(utf16_offset(text, 3), 1, "inside the emoji clamps back");
        assert_eq!(utf16_offset(text, 99), 4);
        assert_eq!(utf8_offset(text, 3), 5);
        assert_eq!(utf8_offset(text, 4), 7);
        assert_eq!(utf8_offset(text, 99), 7);
    }

    #[test]
    fn list_separator_settings_format_people_titles_and_fallbacks() {
        let mut titles = HashMap::new();
        titles.insert(
            canonical_keyword_key("Jonas Gahr Støre"),
            "statsminister".to_string(),
        );
        titles.insert(
            canonical_keyword_key("Jørgen Oksvold"),
            "innsatsleder".to_string(),
        );

        let sep = VariableListSeparatorSettings {
            person_separator: ", ".to_string(),
            person_final_separator: " og ".to_string(),
            person_title_after_separator: "; ".to_string(),
            person_title_after_final_separator: String::new(),
            person_title_after_fallback_to_person_separator: true,
            keyword_separator: ", ".to_string(),
            keyword_final_separator: " and ".to_string(),
        };

        let people = vec![
            "Jonas Gahr Støre".to_string(),
            "Jørgen Oksvold".to_string(),
        ];
        assert_eq!(
            sep.format_persons(&people),
            "Jonas Gahr Støre og Jørgen Oksvold"
        );
        assert_eq!(
            sep.format_person_titles(&people, &titles),
            "statsminister og innsatsleder"
        );
        assert_eq!(
            sep.format_persons_title_first(&people, &titles),
            "statsminister Jonas Gahr Støre og innsatsleder Jørgen Oksvold"
        );
        assert_eq!(
            sep.format_persons_title_after(&people, &titles),
            "Jonas Gahr Støre, statsminister; Jørgen Oksvold, innsatsleder"
        );

        // When no person has a title, fallback uses person_separator / person_final_separator
        let untitled = vec!["Anna Berg".to_string(), "Ola Nordmann".to_string()];
        assert_eq!(
            sep.format_persons_title_after(&untitled, &titles),
            "Anna Berg og Ola Nordmann"
        );

        let kws = vec!["oslo".into(), "politikk".into(), "presse".into()];
        assert_eq!(sep.format_keywords(&kws), "oslo, politikk and presse");
    }

    #[test]
    fn conditional_affixes_suppress_empty_and_shift_or_detach_on_edits() {
        let mut meta = PhotoMetadata::default();
        meta.location_created.city = "Oslo".to_string();
        meta.person_shown = vec!["Jonas Gahr Støre".to_string()];
        let tech = TechnicalMeta::default();
        let custom = BTreeMap::new();
        let mut titles = HashMap::new();
        titles.insert(
            canonical_keyword_key("Jonas Gahr Støre"),
            "statsminister".to_string(),
        );
        let seps = VariableListSeparatorSettings::default();
        let rules = vec![
            VariableAffixRule::new("{field:city}", "", ": "),
            VariableAffixRule::new("{persons:titleFirst}", "Her sees ", "."),
        ];

        let ctx = VariableSpanResolutionContext {
            photo_path: Path::new("/tmp/IMG_001.CR3"),
            metadata: &meta,
            technical: &tech,
            custom_vars: &custom,
            sequence_index: 1,
            initials: "TA",
            voice_memo_transcript: None,
            person_titles: &titles,
            list_separators: &seps,
            global_affixes: &rules,
            field_affix_overrides: None,
            apply_affixes: true,
            template_name: Some("Press"),
            recompute_point_in_time_tokens: false,
        };

        let (text, mut prov) = VariableSpanResolver::resolve_template(
            "{field:city}{persons:titleFirst}",
            &ctx,
        );
        assert_eq!(text, "Oslo: Her sees statsminister Jonas Gahr Støre.");
        assert_eq!(prov.spans.len(), 2);
        assert!(prov.is_valid(&text));

        // Edit strictly before first span shifts both spans
        let shifted = format!("NORGE: {text}");
        prov.apply_text_change(&text, &shifted);
        assert_eq!(prov.spans.len(), 2);
        assert!(prov.is_valid(&shifted));

        // Edit inside second span detaches only the second span
        let edited = shifted.replace("Jonas", "J.");
        prov.apply_text_change(&shifted, &edited);
        assert_eq!(prov.spans.len(), 1);
        assert_eq!(prov.spans[0].variable_token, "{field:city}");

        // Clearing city leaves empty rendered text without orphaned ": "
        meta.location_created.city.clear();
        let ctx2 = VariableSpanResolutionContext {
            photo_path: Path::new("/tmp/IMG_001.CR3"),
            metadata: &meta,
            technical: &tech,
            custom_vars: &custom,
            sequence_index: 1,
            initials: "TA",
            voice_memo_transcript: None,
            person_titles: &titles,
            list_separators: &seps,
            global_affixes: &rules,
            field_affix_overrides: None,
            apply_affixes: true,
            template_name: Some("Press"),
            recompute_point_in_time_tokens: false,
        };
        let (reproc, prov2) = VariableSpanResolver::reprocess(&edited, Some(&prov), &ctx2);
        assert_eq!(
            reproc,
            "NORGE: Her sees statsminister J. Gahr Støre."
        );
        assert!(prov2.spans[0].is_empty_anchor());
    }

    #[test]
    fn staleness_tolerates_xmp_boundary_whitespace_trimming() {
        let mut meta = PhotoMetadata::default();
        meta.location_created.city = "Oslo".to_string();
        let tech = TechnicalMeta::default();
        let custom = BTreeMap::new();
        let titles = HashMap::new();
        let seps = VariableListSeparatorSettings::default();
        let rules = vec![VariableAffixRule::new("{field:city}", "", ", ")];

        let ctx = VariableSpanResolutionContext {
            photo_path: Path::new("/tmp/IMG_001.CR3"),
            metadata: &meta,
            technical: &tech,
            custom_vars: &custom,
            sequence_index: 1,
            initials: "TA",
            voice_memo_transcript: None,
            person_titles: &titles,
            list_separators: &seps,
            global_affixes: &rules,
            field_affix_overrides: None,
            apply_affixes: true,
            template_name: None,
            recompute_point_in_time_tokens: false,
        };
        let (text, prov) = VariableSpanResolver::resolve_template("{field:city}", &ctx);
        assert_eq!(text, "Oslo, ");
        // Simulate XMP serializer trimming trailing space -> "Oslo,"
        let aligned = prov
            .normalized_for_authoritative_text("Oslo,")
            .expect("should tolerate trailing whitespace trim");
        assert_eq!(
            VariableSpanResolver::evaluate_staleness(&aligned.spans[0], &ctx),
            VariableSpanStaleness::Fresh
        );
    }

    #[test]
    fn merged_provenance_clears_modified_fields_when_incoming_is_none() {
        let mut existing = MetadataVariableProvenance::default();
        let span = VariableProvenanceSpan {
            location: 0,
            length: 4,
            variable_token: "{city}".to_string(),
            resolved_value: "Oslo".to_string(),
            rendered_text: "Oslo".to_string(),
            ..Default::default()
        };
        existing.set_field_provenance(
            "description",
            Some(FieldVariableProvenance::new("Oslo".to_string(), vec![span])),
        );
        let modified: HashSet<String> = ["description".to_string()].into_iter().collect();
        let merged = MetadataVariableProvenance::merged(Some(&existing), None, &modified, None);
        assert!(merged.is_none());
    }
}
