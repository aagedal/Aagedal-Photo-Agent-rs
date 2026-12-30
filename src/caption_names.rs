//! Left-to-right name lists in captions: the caption language, the words around a list of names
//! ("Fra venstre:", "A, B og C"), and the photographer's custom phrase from
//! Settings > Metadata > Variables > Left-to-Right Names.
//!
//! Mirrors SwiftUI c143b45c: `CaptionNameListStyle`, `CaptionConfirmedPersonFormatter`
//! (`Models/CaptionWorkspaceSpeedTools.swift`) and `DescriptionAssistantLanguage.captionDefault()`
//! (`Models/DescriptionAssistantRequest.swift`).

use crate::structured_import::canonical_keyword_key;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::RwLock;

/// The language captions are written in. Swift keeps it as the Description Assistant's
/// caption language; Rust has no Description Assistant yet, so the saved value in
/// [`CaptionNameListSettings::caption_language`] stays `None` and the system language is used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptionLanguage {
    Bokmal,
    Nynorsk,
    English,
}

impl CaptionLanguage {
    pub fn label(self) -> &'static str {
        match self {
            Self::Bokmal => "Bokmål",
            Self::Nynorsk => "Nynorsk",
            Self::English => "English",
        }
    }

    /// The language's own direction phrase ("Fra venstre:").
    pub fn direction_phrase(self) -> &'static str {
        match self {
            Self::Bokmal => "Fra venstre:",
            Self::Nynorsk => "Frå venstre:",
            Self::English => "From left:",
        }
    }

    /// The language's word before the last name ("og" / "and").
    pub fn conjunction(self) -> &'static str {
        match self {
            Self::English => "and",
            Self::Bokmal | Self::Nynorsk => "og",
        }
    }

    /// The first preferred language the caption tools support, otherwise English
    /// (`DescriptionAssistantLanguage.systemDefault`).
    pub fn system_default_from<S: AsRef<str>>(preferred_languages: &[S]) -> Self {
        for identifier in preferred_languages {
            let code = identifier
                .as_ref()
                .split(['-', '_', '.', '@'])
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            match code.as_str() {
                "nb" | "no" => return Self::Bokmal,
                "nn" => return Self::Nynorsk,
                "en" => return Self::English,
                _ => continue,
            }
        }
        Self::English
    }

    pub fn system_default() -> Self {
        let preferred: Vec<String> = sys_locale::get_locales().collect();
        Self::system_default_from(&preferred)
    }

    /// The saved caption language, otherwise the system's (`captionDefault()`).
    pub fn caption_default() -> Self {
        current_settings()
            .caption_language
            .unwrap_or_else(Self::system_default)
    }
}

/// Persisted Left-to-Right Names preferences (`captionNameList.directionPhrase` /
/// `captionNameList.conjunction`). Stored in `settings.json`, which device sync already carries.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CaptionNameListSettings {
    /// Custom direction phrase; empty follows the caption language.
    pub direction_phrase: String,
    /// Custom word before the last name; empty follows the caption language.
    pub conjunction: String,
    /// The Description Assistant's caption language once Rust has one. `None` = system language.
    pub caption_language: Option<CaptionLanguage>,
}

static CURRENT_SETTINGS: RwLock<Option<CaptionNameListSettings>> = RwLock::new(None);

/// Installs the settings the app loaded or the user just edited, so template variables and
/// mention rows deep in the stack format names the same way (Swift reads `UserDefaults`).
pub fn install_settings(settings: CaptionNameListSettings) {
    if let Ok(mut guard) = CURRENT_SETTINGS.write() {
        *guard = Some(settings);
    }
}

/// The installed settings. Unit tests never read the user's `settings.json`.
pub fn current_settings() -> CaptionNameListSettings {
    if let Ok(guard) = CURRENT_SETTINGS.read()
        && let Some(settings) = guard.as_ref()
    {
        return settings.clone();
    }
    if cfg!(test) {
        return CaptionNameListSettings {
            caption_language: Some(CaptionLanguage::English),
            ..Default::default()
        };
    }
    let loaded = crate::templates::load_workspace_settings().caption_name_list;
    install_settings(loaded.clone());
    loaded
}

/// The words around a list of names in a caption. They follow the caption language unless the
/// photographer wrote their own in Settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptionNameListStyle {
    pub direction_phrase: String,
    pub conjunction: String,
}

impl CaptionNameListStyle {
    pub fn new(
        language: CaptionLanguage,
        custom_direction_phrase: Option<&str>,
        custom_conjunction: Option<&str>,
    ) -> Self {
        fn custom(text: Option<&str>) -> Option<String> {
            let trimmed = text.unwrap_or("").trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        }
        Self {
            direction_phrase: custom(custom_direction_phrase)
                .unwrap_or_else(|| language.direction_phrase().to_string()),
            conjunction: custom(custom_conjunction)
                .unwrap_or_else(|| language.conjunction().to_string()),
        }
    }

    #[cfg(test)]
    pub fn for_language(language: CaptionLanguage) -> Self {
        Self::new(language, None, None)
    }

    pub fn from_settings(settings: &CaptionNameListSettings, language: CaptionLanguage) -> Self {
        Self::new(
            language,
            Some(&settings.direction_phrase),
            Some(&settings.conjunction),
        )
    }

    /// The style captions use now: the custom words, otherwise the caption language's.
    pub fn current() -> Self {
        let settings = current_settings();
        let language = settings
            .caption_language
            .unwrap_or_else(CaptionLanguage::system_default);
        Self::from_settings(&settings, language)
    }
}

/// Unique names in first-seen (left-to-right) order: trimmed display names, deduplicated by
/// the case-insensitive, diacritic-preserving canonical key.
pub fn unique_left_to_right_names<S: AsRef<str>>(names: &[S]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for name in names {
        let trimmed = name.as_ref().trim();
        if trimmed.is_empty() {
            continue;
        }
        if seen.insert(canonical_keyword_key(trimmed)) {
            out.push(trimmed.to_string());
        }
    }
    out
}

/// `"A, B og C"` / `"A, B and C"`, or `None` without names.
pub fn joined<S: AsRef<str>>(names: &[S], style: &CaptionNameListStyle) -> Option<String> {
    let last = names.last()?.as_ref();
    if names.len() == 1 {
        return Some(last.to_string());
    }
    let head: Vec<&str> = names[..names.len() - 1].iter().map(|n| n.as_ref()).collect();
    Some(format!("{} {} {last}", head.join(", "), style.conjunction))
}

/// Names (already in left-to-right order) as prose, optionally after the direction phrase when
/// two or more distinct people are listed. `None` when there are no usable names.
pub fn format<S: AsRef<str>>(
    names: &[S],
    style: &CaptionNameListStyle,
    include_direction_prefix: bool,
) -> Option<String> {
    let names = unique_left_to_right_names(names);
    let joined = joined(&names, style)?;
    if !include_direction_prefix || names.len() < 2 {
        return Some(joined);
    }
    Some(format!("{} {joined}", style.direction_phrase))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PEOPLE: [&str; 3] = ["Anders Bakke", "Kari Hansen", "Per Olsen"];

    #[test]
    fn formatter_follows_the_caption_language() {
        let nb = CaptionNameListStyle::for_language(CaptionLanguage::Bokmal);
        let nn = CaptionNameListStyle::for_language(CaptionLanguage::Nynorsk);
        let en = CaptionNameListStyle::for_language(CaptionLanguage::English);
        assert_eq!(
            format(&PEOPLE, &nb, true).as_deref(),
            Some("Fra venstre: Anders Bakke, Kari Hansen og Per Olsen")
        );
        assert_eq!(
            format(&PEOPLE, &nn, true).as_deref(),
            Some("Frå venstre: Anders Bakke, Kari Hansen og Per Olsen")
        );
        assert_eq!(
            format(&PEOPLE, &en, true).as_deref(),
            Some("From left: Anders Bakke, Kari Hansen and Per Olsen")
        );
        assert_eq!(
            format(&PEOPLE, &nb, false).as_deref(),
            Some("Anders Bakke, Kari Hansen og Per Olsen")
        );
        assert_eq!(format(&PEOPLE[..1], &nb, true).as_deref(), Some("Anders Bakke"));
        assert_eq!(format::<&str>(&[], &nb, true), None);
    }

    #[test]
    fn custom_words_replace_the_language_and_empty_fields_follow_it() {
        let swedish = CaptionNameListStyle::new(
            CaptionLanguage::English,
            Some(" Från vänster: "),
            Some("och"),
        );
        assert_eq!(
            format(&PEOPLE, &swedish, true).as_deref(),
            Some("Från vänster: Anders Bakke, Kari Hansen och Per Olsen")
        );
        assert_eq!(
            CaptionNameListStyle::new(CaptionLanguage::Bokmal, Some("  "), Some("")),
            CaptionNameListStyle::for_language(CaptionLanguage::Bokmal)
        );
    }

    #[test]
    fn unique_names_keep_first_seen_order_and_diacritics() {
        let names = ["Kari Dale", " kari dale ", "Pål", "Pal", ""];
        assert_eq!(
            unique_left_to_right_names(&names),
            vec!["Kari Dale", "Pål", "Pal"]
        );
        // Duplicates collapse before the phrase decision, so one person gets no phrase.
        let nb = CaptionNameListStyle::for_language(CaptionLanguage::Bokmal);
        assert_eq!(
            format(&["Kari Dale", "kari dale"], &nb, true).as_deref(),
            Some("Kari Dale")
        );
    }

    #[test]
    fn system_default_maps_norwegian_variants_and_falls_back_to_english() {
        assert_eq!(
            CaptionLanguage::system_default_from(&["nb-NO", "en-US"]),
            CaptionLanguage::Bokmal
        );
        assert_eq!(
            CaptionLanguage::system_default_from(&["no"]),
            CaptionLanguage::Bokmal
        );
        assert_eq!(
            CaptionLanguage::system_default_from(&["nn_NO"]),
            CaptionLanguage::Nynorsk
        );
        assert_eq!(
            CaptionLanguage::system_default_from(&["de-DE", "en-GB"]),
            CaptionLanguage::English
        );
        assert_eq!(
            CaptionLanguage::system_default_from(&["sv-SE"]),
            CaptionLanguage::English
        );
        assert_eq!(
            CaptionLanguage::system_default_from::<&str>(&[]),
            CaptionLanguage::English
        );
    }
}
