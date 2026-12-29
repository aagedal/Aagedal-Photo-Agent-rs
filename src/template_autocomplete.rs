//! Live `{` variable autocomplete for Metadata Template text fields (SwiftUI PR #168
//! `TemplateVariableAutocomplete`): trigger detection at the caret, ranked suggestions, and
//! insertion that never duplicates an existing closing brace.
//!
//! All offsets are UTF-8 byte offsets into the field text.

use crate::templates::{VARIABLE_CATALOG, VOICE_MEMO_TRANSCRIPT_TOKEN};
use std::collections::BTreeMap;

/// Placeholder segment selected after inserting a custom-format token such as `{date:FORMAT}`.
pub const FORMAT_PLACEHOLDER: &str = "FORMAT";

/// Autocomplete-only custom-format tokens (inserted with `FORMAT` selected so the user can type
/// a pattern right away). Kept out of the shared `VARIABLE_CATALOG` because the inspector's
/// variable picker inserts tokens verbatim.
const CUSTOM_FORMAT_SUGGESTIONS: &[(&str, &str, &str, &str)] = &[
    (
        "{dateCaptured:FORMAT}",
        "Capture Date (Custom Format)",
        "Date",
        "YYYY-MM-DD · DD.MM.YYYY · HH:mm",
    ),
    (
        "{date:FORMAT}",
        "Today's Date (Custom Format)",
        "Date",
        "YYYY-MM-DD · DD.MM.YYYY · HH:mm",
    ),
];

/// Active `{query` trigger immediately before a collapsed caret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateVariableAutocompleteContext {
    /// Byte range covering the opening `{`, the typed query, and any immediately-following `}`.
    pub replace_start: usize,
    pub replace_end: usize,
    /// Text typed after `{` up to the caret.
    pub query: String,
    /// Byte offset of the opening `{` (used to remember Escape dismissals for this trigger).
    pub trigger_byte: usize,
}

/// One ranked suggestion row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateVariableSuggestion {
    pub token: String,
    pub label: String,
    pub category: String,
    pub example: String,
}

/// Result of inserting a suggestion: the new text plus the selection to apply
/// (`selection_start == selection_end` for a collapsed caret).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateVariableInsertion {
    pub text: String,
    pub selection_start: usize,
    pub selection_end: usize,
}

/// Detects an active `{query` trigger before `cursor_byte`. Returns `None` for non-collapsed
/// selections, structured JSON values, or when whitespace / `}` appears between the caret and the
/// preceding `{`.
pub fn template_variable_autocomplete_context(
    text: &str,
    cursor_byte: usize,
    has_selection: bool,
) -> Option<TemplateVariableAutocompleteContext> {
    if has_selection || cursor_byte > text.len() || !text.is_char_boundary(cursor_byte) {
        return None;
    }
    let trimmed = text.trim_start();
    if trimmed.starts_with('[') || trimmed.starts_with("{\"") {
        return None;
    }
    for (idx, ch) in text[..cursor_byte].char_indices().rev() {
        if ch == '}' || ch.is_whitespace() {
            return None;
        }
        if ch == '{' {
            let query = text[idx + 1..cursor_byte].to_string();
            let mut replace_end = cursor_byte;
            if text[cursor_byte..].starts_with('}') {
                replace_end += 1;
            }
            return Some(TemplateVariableAutocompleteContext {
                replace_start: idx,
                replace_end,
                query,
                trigger_byte: idx,
            });
        }
    }
    None
}

/// Ranked suggestions for `query`: catalog variables, custom-format date tokens, then the user's
/// custom variables. `{voiceMemoTranscript}` is offered only for voice-memo compatible fields.
/// Ranking: exact token → token prefix → segment after `:` (exact, then prefix) → token substring
/// → label / category / example match; ties keep catalog order.
pub fn template_variable_suggestions(
    query: &str,
    voice_memo_compatible: bool,
    custom_vars: &BTreeMap<String, String>,
) -> Vec<TemplateVariableSuggestion> {
    let mut candidates: Vec<TemplateVariableSuggestion> = VARIABLE_CATALOG
        .iter()
        .filter(|doc| voice_memo_compatible || doc.token != VOICE_MEMO_TRANSCRIPT_TOKEN)
        .map(|doc| TemplateVariableSuggestion {
            token: doc.token.to_string(),
            label: doc.label.to_string(),
            category: doc.category.to_string(),
            example: doc.example.to_string(),
        })
        .collect();
    for (token, label, category, example) in CUSTOM_FORMAT_SUGGESTIONS {
        candidates.push(TemplateVariableSuggestion {
            token: token.to_string(),
            label: label.to_string(),
            category: category.to_string(),
            example: example.to_string(),
        });
    }
    for (key, value) in custom_vars {
        let token = format!("{{{key}}}");
        if candidates
            .iter()
            .any(|c| c.token.eq_ignore_ascii_case(&token))
        {
            continue;
        }
        candidates.push(TemplateVariableSuggestion {
            token,
            label: format!("Custom Variable ({key})"),
            category: "Custom".to_string(),
            example: value.clone(),
        });
    }

    let normalized = query.trim().to_lowercase();
    if normalized.is_empty() {
        return candidates;
    }
    let mut ranked: Vec<(u8, usize, TemplateVariableSuggestion)> = candidates
        .into_iter()
        .enumerate()
        .filter_map(|(order, c)| match_rank(&c, &normalized).map(|rank| (rank, order, c)))
        .collect();
    ranked.sort_by_key(|(rank, order, _)| (*rank, *order));
    ranked.into_iter().map(|(_, _, c)| c).collect()
}

fn match_rank(item: &TemplateVariableSuggestion, query: &str) -> Option<u8> {
    let token = item.token.to_lowercase();
    let inner = token.trim_matches(|c| matches!(c, '{' | '}' | '(' | ')'));
    if inner == query {
        return Some(0);
    }
    if inner.starts_with(query) {
        return Some(1);
    }
    if let Some((_, after_colon)) = inner.split_once(':') {
        if after_colon == query {
            return Some(2);
        }
        if after_colon.starts_with(query) {
            return Some(3);
        }
    }
    if inner.contains(query) {
        return Some(4);
    }
    if item.label.to_lowercase().contains(query)
        || item.category.to_lowercase().contains(query)
        || item.example.to_lowercase().contains(query)
    {
        return Some(5);
    }
    None
}

/// Replaces the trigger range with `token`. Places the caret after the inserted token, or selects
/// the `FORMAT` placeholder inside custom-format tokens such as `{date:FORMAT}`.
pub fn apply_template_variable_suggestion(
    token: &str,
    text: &str,
    ctx: &TemplateVariableAutocompleteContext,
) -> TemplateVariableInsertion {
    let mut start = ctx.replace_start.min(text.len());
    while !text.is_char_boundary(start) {
        start -= 1;
    }
    let mut end = ctx.replace_end.clamp(start, text.len());
    while !text.is_char_boundary(end) {
        end += 1;
    }
    let mut out = String::with_capacity(text.len() + token.len());
    out.push_str(&text[..start]);
    out.push_str(token);
    out.push_str(&text[end..]);

    if let Some(pos) = token.find(FORMAT_PLACEHOLDER) {
        let sel_start = start + pos;
        return TemplateVariableInsertion {
            text: out,
            selection_start: sel_start,
            selection_end: sel_start + FORMAT_PLACEHOLDER.len(),
        };
    }
    let caret = start + token.len();
    TemplateVariableInsertion {
        text: out,
        selection_start: caret,
        selection_end: caret,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(start: usize, end: usize, query: &str) -> TemplateVariableAutocompleteContext {
        TemplateVariableAutocompleteContext {
            replace_start: start,
            replace_end: end,
            query: query.to_string(),
            trigger_byte: start,
        }
    }

    #[test]
    fn detects_brace_trigger_at_end_mid_string_and_before_closing_brace() {
        assert_eq!(
            template_variable_autocomplete_context("Photo in {", 10, false),
            Some(ctx(9, 10, ""))
        );
        assert_eq!(
            template_variable_autocomplete_context("Shot in {per on Sunday", 12, false),
            Some(ctx(8, 12, "per"))
        );
        // Existing `}` right after the caret is folded into the replacement range.
        assert_eq!(
            template_variable_autocomplete_context("By {per} today", 7, false),
            Some(ctx(3, 8, "per"))
        );
        // Multi-byte text before the trigger keeps byte offsets consistent.
        let text = "Ålesund — {per";
        assert_eq!(
            template_variable_autocomplete_context(text, text.len(), false),
            Some(ctx("Ålesund — ".len(), text.len(), "per"))
        );
    }

    #[test]
    fn closed_tokens_whitespace_selections_and_json_suppress_autocomplete() {
        assert_eq!(
            template_variable_autocomplete_context("{persons}", 9, false),
            None
        );
        assert_eq!(
            template_variable_autocomplete_context("{ persons", 9, false),
            None
        );
        assert_eq!(
            template_variable_autocomplete_context("{per", 4, true),
            None
        );
        assert_eq!(
            template_variable_autocomplete_context(r#"[{"name":"Agency"}]"#, 2, false),
            None
        );
        assert_eq!(
            template_variable_autocomplete_context("no trigger", 5, false),
            None
        );
        // Out-of-range or mid-character carets are rejected instead of panicking.
        assert_eq!(template_variable_autocomplete_context("{å", 2, false), None);
        assert_eq!(
            template_variable_autocomplete_context("{a", 99, false),
            None
        );
    }

    #[test]
    fn ranks_prefix_then_field_segment_then_description_and_filters_voice_memo() {
        let custom = BTreeMap::new();
        let persons = template_variable_suggestions("persons", true, &custom);
        assert_eq!(persons.first().map(|s| s.token.as_str()), Some("{persons}"));
        let top4: Vec<&str> = persons.iter().take(4).map(|s| s.token.as_str()).collect();
        assert!(top4.contains(&"{persons:titleFirst}"));
        assert!(top4.contains(&"{persons:titleAfter}"));

        let title_first = template_variable_suggestions("titleFirst", true, &custom);
        assert_eq!(
            title_first.first().map(|s| s.token.as_str()),
            Some("{persons:titleFirst}")
        );

        // Exact token beats segment-after-colon matches.
        let city = template_variable_suggestions("city", true, &custom);
        assert_eq!(city.first().map(|s| s.token.as_str()), Some("{city}"));

        // Label-only match ("Shutter Speed" via "speed").
        let speed = template_variable_suggestions("speed", true, &custom);
        assert_eq!(speed.first().map(|s| s.token.as_str()), Some("{shutter}"));

        let voice_ok = template_variable_suggestions("voice", true, &custom);
        assert!(
            voice_ok
                .iter()
                .any(|s| s.token == VOICE_MEMO_TRANSCRIPT_TOKEN)
        );
        let voice_blocked = template_variable_suggestions("voice", false, &custom);
        assert!(
            !voice_blocked
                .iter()
                .any(|s| s.token == VOICE_MEMO_TRANSCRIPT_TOKEN)
        );

        // Empty query lists everything (minus incompatible voice memo) in catalog order.
        let all = template_variable_suggestions("", false, &custom);
        assert_eq!(
            all.first().map(|s| s.token.as_str()),
            Some(VARIABLE_CATALOG[0].token)
        );
        assert!(all.iter().all(|s| s.token != VOICE_MEMO_TRANSCRIPT_TOKEN));
    }

    #[test]
    fn custom_variables_are_suggested_without_duplicating_catalog_tokens() {
        let mut custom = BTreeMap::new();
        custom.insert("agency".to_string(), "NTB".to_string());
        custom.insert("city".to_string(), "Overridden".to_string());
        let agency = template_variable_suggestions("age", false, &custom);
        assert_eq!(agency.first().map(|s| s.token.as_str()), Some("{agency}"));
        assert_eq!(agency[0].example, "NTB");
        let city_count = template_variable_suggestions("city", false, &custom)
            .iter()
            .filter(|s| s.token == "{city}")
            .count();
        assert_eq!(city_count, 1);
    }

    #[test]
    fn applying_replaces_trigger_without_duplicate_braces_and_selects_format() {
        let text = "Ålesund — {per} today";
        let caret = "Ålesund — {per".len();
        let c = template_variable_autocomplete_context(text, caret, false).unwrap();
        let applied = apply_template_variable_suggestion("{persons:titleFirst}", text, &c);
        assert_eq!(applied.text, "Ålesund — {persons:titleFirst} today");
        let expected_caret = "Ålesund — {persons:titleFirst}".len();
        assert_eq!(applied.selection_start, expected_caret);
        assert_eq!(applied.selection_end, expected_caret);

        let date_text = "Date: {dat";
        let dc = template_variable_autocomplete_context(date_text, date_text.len(), false).unwrap();
        let date = apply_template_variable_suggestion("{date:FORMAT}", date_text, &dc);
        assert_eq!(date.text, "Date: {date:FORMAT}");
        assert_eq!(
            &date.text[date.selection_start..date.selection_end],
            "FORMAT"
        );
    }
}
