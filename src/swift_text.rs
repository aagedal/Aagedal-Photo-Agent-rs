//! Foundation string semantics shared by the SwiftUI-compatible stores: Unicode
//! normalization, `folding(options: [.caseInsensitive, .diacriticInsensitive,
//! .widthInsensitive])`, `CharacterSet.controlCharacters` and whitespace trimming.

#![allow(dead_code)] // Consumers (stores, rename drawer, deadline preflight) land in later commits.

use std::borrow::Cow;

/// Unicode normalization forms (`precomposedStringWithCanonicalMapping` and friends).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NormalizationForm {
    Nfc,
    Nfd,
    Nfkc,
    Nfkd,
}

pub fn normalize(s: &str, form: NormalizationForm) -> String {
    if s.is_ascii() {
        return s.to_string();
    }
    let out: Cow<str> = match form {
        NormalizationForm::Nfc => {
            icu_normalizer::ComposingNormalizerBorrowed::new_nfc().normalize(s)
        }
        NormalizationForm::Nfkc => {
            icu_normalizer::ComposingNormalizerBorrowed::new_nfkc().normalize(s)
        }
        NormalizationForm::Nfd => {
            icu_normalizer::DecomposingNormalizerBorrowed::new_nfd().normalize(s)
        }
        NormalizationForm::Nfkd => {
            icu_normalizer::DecomposingNormalizerBorrowed::new_nfkd().normalize(s)
        }
    };
    out.into_owned()
}

fn is_combining_mark(c: char) -> bool {
    matches!(c,
        '\u{0300}'..='\u{036F}' | '\u{0483}'..='\u{0489}' | '\u{0591}'..='\u{05BD}'
        | '\u{0610}'..='\u{061A}' | '\u{064B}'..='\u{065F}' | '\u{0E31}' | '\u{0E34}'..='\u{0E3A}'
        | '\u{1AB0}'..='\u{1AFF}' | '\u{1DC0}'..='\u{1DFF}' | '\u{20D0}'..='\u{20FF}'
        | '\u{3099}'..='\u{309A}' | '\u{FE20}'..='\u{FE2F}')
}

/// `String.folding(options: [.caseInsensitive, .diacriticInsensitive, .widthInsensitive],
/// locale: en_US_POSIX)`, the key SwiftUI uses for unique names and sorting.
pub fn fold_case_diacritic_width(s: &str) -> String {
    normalize(s, NormalizationForm::Nfd)
        .chars()
        .filter(|c| !is_combining_mark(*c))
        .map(|c| match c {
            '\u{FF01}'..='\u{FF5E}' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
            '\u{3000}' => ' ',
            _ => c,
        })
        .flat_map(char::to_lowercase)
        .collect()
}

/// `CharacterSet.controlCharacters`: general categories Cc and Cf.
pub fn is_control_character(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{00AD}' | '\u{0600}'..='\u{0605}' | '\u{061C}' | '\u{06DD}' | '\u{070F}'
            | '\u{0890}'..='\u{0891}' | '\u{08E2}' | '\u{180E}' | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206F}'
            | '\u{FEFF}' | '\u{FFF9}'..='\u{FFFB}' | '\u{110BD}' | '\u{110CD}'
            | '\u{13430}'..='\u{1343F}' | '\u{1BCA0}'..='\u{1BCA3}' | '\u{1D173}'..='\u{1D17A}'
            | '\u{E0001}' | '\u{E0020}'..='\u{E007F}')
}

/// `trimmingCharacters(in: .whitespacesAndNewlines)`.
pub fn trim_whitespace(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || c == '\u{0085}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folding_ignores_case_diacritics_and_width() {
        assert_eq!(
            fold_case_diacritic_width("Ångström ＷＩＤＥ"),
            "angstrom wide"
        );
        assert_eq!(
            fold_case_diacritic_width("Café"),
            fold_case_diacritic_width("CAFE")
        );
        assert!(is_control_character('\u{200D}'));
        assert!(is_control_character('\n'));
        assert!(!is_control_character('a'));
        assert_eq!(normalize("e\u{301}", NormalizationForm::Nfc), "é");
        assert_eq!(trim_whitespace("\u{2003} x \n"), "x");
    }
}
