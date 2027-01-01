//! Left-to-right name lists in captions: the caption language, the words around a list of names
//! ("Fra venstre:", "A, B og C"), and the photographer's custom phrase from
//! Settings > Metadata > Variables > Left-to-Right Names, stored under SwiftUI's preference keys.
//!
//! Mirrors SwiftUI c143b45c: `CaptionNameListStyle`, `CaptionConfirmedPersonFormatter`
//! (`Models/CaptionWorkspaceSpeedTools.swift`) and `DescriptionAssistantLanguage.captionDefault()`
//! (`Models/DescriptionAssistantRequest.swift`).

use crate::structured_import::canonical_keyword_key;
use std::collections::HashSet;

/// The language captions are written in: the Description Assistant's caption language
/// (`descriptionAssistant.language`; while the assistant is hidden it's chosen under
/// Left-to-Right Names), otherwise the system language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CaptionLanguage {
    Bokmal,
    Nynorsk,
    English,
}

impl CaptionLanguage {
    pub const ALL: [Self; 3] = [Self::Bokmal, Self::Nynorsk, Self::English];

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

/// SwiftUI `UserDefaultsKeys.captionDirectionPhrase`.
pub const DIRECTION_PHRASE_KEY: &str = "captionNameList.directionPhrase";
/// SwiftUI `UserDefaultsKeys.captionNameConjunction`.
pub const CONJUNCTION_KEY: &str = "captionNameList.conjunction";
/// SwiftUI `UserDefaultsKeys.descriptionAssistantLanguage` (raw values "Bokmål", "Nynorsk",
/// "English").
pub const DESCRIPTION_ASSISTANT_LANGUAGE_KEY: &str = "descriptionAssistant.language";

/// The Left-to-Right Names preferences, read from the SwiftUI app's preference keys so both
/// apps share them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CaptionNameListSettings {
    /// Custom direction phrase; empty follows the caption language.
    pub direction_phrase: String,
    /// Custom word before the last name; empty follows the caption language.
    pub conjunction: String,
    /// The Description Assistant's caption language, when one was chosen.
    pub caption_language: Option<CaptionLanguage>,
}

impl CaptionLanguage {
    /// SwiftUI's `DescriptionAssistantLanguage` raw value (also the English label).
    pub fn raw_value(self) -> &'static str {
        match self {
            Self::Bokmal => "Bokmål",
            Self::Nynorsk => "Nynorsk",
            Self::English => "English",
        }
    }

    /// Saves the caption language where SwiftUI's picker does, so both apps follow it.
    pub fn save(self) -> anyhow::Result<()> {
        crate::swift_defaults::shared().set_string(DESCRIPTION_ASSISTANT_LANGUAGE_KEY, self.raw_value())
    }

    /// SwiftUI's `DescriptionAssistantLanguage` raw value.
    pub fn from_raw_value(raw: &str) -> Option<Self> {
        match raw {
            "Bokmål" => Some(Self::Bokmal),
            "Nynorsk" => Some(Self::Nynorsk),
            "English" => Some(Self::English),
            _ => None,
        }
    }
}

/// The current preferences. Unit tests never read the user's real preferences.
pub fn current_settings() -> CaptionNameListSettings {
    if cfg!(test) {
        return CaptionNameListSettings {
            caption_language: Some(CaptionLanguage::English),
            ..Default::default()
        };
    }
    let defaults = crate::swift_defaults::shared();
    CaptionNameListSettings {
        direction_phrase: defaults.string(DIRECTION_PHRASE_KEY).unwrap_or_default(),
        conjunction: defaults.string(CONJUNCTION_KEY).unwrap_or_default(),
        caption_language: defaults
            .string(DESCRIPTION_ASSISTANT_LANGUAGE_KEY)
            .as_deref()
            .and_then(CaptionLanguage::from_raw_value),
    }
}

/// Saves the custom phrase and conjunction the way SwiftUI's `@AppStorage` text fields do.
pub fn save_custom_words(direction_phrase: &str, conjunction: &str) {
    let defaults = crate::swift_defaults::shared();
    let _ = defaults.set_string(DIRECTION_PHRASE_KEY, direction_phrase);
    let _ = defaults.set_string(CONJUNCTION_KEY, conjunction);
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

    #[test]
    fn description_assistant_language_uses_swift_raw_values() {
        assert_eq!(CaptionLanguage::from_raw_value("Bokmål"), Some(CaptionLanguage::Bokmal));
        assert_eq!(CaptionLanguage::from_raw_value("Nynorsk"), Some(CaptionLanguage::Nynorsk));
        assert_eq!(CaptionLanguage::from_raw_value("English"), Some(CaptionLanguage::English));
        assert_eq!(CaptionLanguage::from_raw_value("nb"), None);
        for lang in [CaptionLanguage::Bokmal, CaptionLanguage::Nynorsk, CaptionLanguage::English] {
            assert_eq!(CaptionLanguage::from_raw_value(lang.label()), Some(lang));
        }
    }

}
