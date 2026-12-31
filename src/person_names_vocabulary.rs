//! Category names used when a team is added to Person Names, in every language the app is meant
//! to support (SwiftUI `PersonNamesCategoryVocabulary.swift` @ 8fce56c6). These are data, not
//! interface text: the language of a list's categories belongs to the list, so matching always
//! checks every language and only new categories use one language.
//!
//! Sports are keyed by SwiftUI's `TeamSport` raw value (`"football"`, `"iceHockey"`, …), so the
//! Rust team model can feed them without this module depending on it.

use crate::structured_import::{StructuredKeywordNode, canonical_keyword_key, search_fold_key};
use std::collections::BTreeMap;

/// SwiftUI `UserDefaultsKeys.structuredPersonShownCategoryLanguage`: `"automatic"` or a code.
pub const CATEGORY_LANGUAGE_DEFAULTS_KEY: &str = "structuredPersonShown.categoryLanguage";
/// SwiftUI `UserDefaultsKeys.structuredPersonShownSportCategoryPaths`: a dictionary of
/// `TeamSport` raw value → category path where that sport's teams were last added.
#[allow(dead_code)] // Wave 2: the Add to Person Names team sheet.
pub const SPORT_CATEGORY_PATHS_DEFAULTS_KEY: &str = "structuredPersonShown.sportCategoryPaths";

/// SwiftUI `TeamSport` raw values, in `allCases` order.
pub const TEAM_SPORTS: [&str; 10] = [
    "football",
    "handball",
    "basketball",
    "iceHockey",
    "volleyball",
    "rugby",
    "americanFootball",
    "athletics",
    "cycling",
    "other",
];

/// A language for new Person Names categories (`PersonNamesCategoryLanguage`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CategoryLanguage {
    English,
    Norwegian,
    Swedish,
    Spanish,
    French,
    Chinese,
    Korean,
}

impl CategoryLanguage {
    pub const ALL: [Self; 7] = [
        Self::English,
        Self::Norwegian,
        Self::Swedish,
        Self::Spanish,
        Self::French,
        Self::Chinese,
        Self::Korean,
    ];

    /// The stored raw value.
    pub fn code(self) -> &'static str {
        match self {
            Self::English => "en",
            Self::Norwegian => "nb",
            Self::Swedish => "sv",
            Self::Spanish => "es",
            Self::French => "fr",
            Self::Chinese => "zh",
            Self::Korean => "ko",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|l| l.code() == code)
    }

    /// The language's own name for itself, as shown in pickers.
    pub fn display_name(self) -> &'static str {
        match self {
            Self::English => "English",
            Self::Norwegian => "Norsk",
            Self::Swedish => "Svenska",
            Self::Spanish => "Español",
            Self::French => "Français",
            Self::Chinese => "中文",
            Self::Korean => "한국어",
        }
    }

    /// Maps a language identifier such as "nb-NO", "no", "nn" or "zh-Hans".
    pub fn from_language_identifier(identifier: &str) -> Option<Self> {
        let lower = identifier.to_lowercase();
        let code = lower.split(['-', '_']).next().unwrap_or("");
        match code {
            "en" => Some(Self::English),
            "nb" | "no" | "nn" => Some(Self::Norwegian),
            "sv" => Some(Self::Swedish),
            "es" => Some(Self::Spanish),
            "fr" => Some(Self::French),
            "zh" => Some(Self::Chinese),
            "ko" => Some(Self::Korean),
            _ => None,
        }
    }

    /// The app's interface language when it is one of these, else English
    /// (SwiftUI's `interface`, from `Bundle.main.preferredLocalizations`).
    pub fn interface() -> Self {
        Self::from_language_identifier(crate::l10n::active_language().code())
            .unwrap_or(Self::English)
    }
}

/// The "New categories in" setting (`PersonNamesCategoryLanguageSetting`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CategoryLanguageSetting {
    #[default]
    Automatic,
    Fixed(CategoryLanguage),
}

impl CategoryLanguageSetting {
    pub const AUTOMATIC_STORAGE_VALUE: &'static str = "automatic";

    pub fn from_storage_value(value: &str) -> Self {
        CategoryLanguage::from_code(value).map_or(Self::Automatic, Self::Fixed)
    }

    pub fn storage_value(self) -> &'static str {
        match self {
            Self::Automatic => Self::AUTOMATIC_STORAGE_VALUE,
            Self::Fixed(language) => language.code(),
        }
    }

    /// Automatic picks the language whose names already appear most among the list's
    /// categories, then the interface language, then English.
    pub fn resolved(
        self,
        roots: &[StructuredKeywordNode],
        interface: CategoryLanguage,
    ) -> CategoryLanguage {
        match self {
            Self::Fixed(language) => language,
            Self::Automatic => detect_language(roots, interface).unwrap_or(interface),
        }
    }

    /// The setting as SwiftUI stored it (missing means Automatic).
    pub fn load() -> Self {
        crate::swift_defaults::shared()
            .string(CATEGORY_LANGUAGE_DEFAULTS_KEY)
            .map_or(Self::Automatic, |v| Self::from_storage_value(&v))
    }

    pub fn save(self) -> anyhow::Result<()> {
        crate::swift_defaults::shared()
            .set_string(CATEGORY_LANGUAGE_DEFAULTS_KEY, self.storage_value())
    }
}

/// Label of an option in the "New categories in" picker.
pub fn picker_option_label(
    setting: CategoryLanguageSetting,
    roots: &[StructuredKeywordNode],
) -> String {
    match setting {
        CategoryLanguageSetting::Automatic => tr!(
            "Automatic (%@)",
            setting
                .resolved(roots, CategoryLanguage::interface())
                .display_name()
        ),
        CategoryLanguageSetting::Fixed(language) => language.display_name().to_string(),
    }
}

/// SwiftUI picker label and help text: English catalog keys, shown through `tr()`.
pub const PICKER_LABEL: &str = "New categories in";
pub const PICKER_HELP: &str = "Language for categories the app creates in Person Names, such as a sport when a team is added. Automatic follows the names already in your list.";

/// The top-level sports category. The first name in each language is the one new categories
/// get; the others are also recognised.
pub fn sports_top_level(language: CategoryLanguage) -> &'static [&'static str] {
    use CategoryLanguage::*;
    match language {
        English => &["Sport", "Sports"],
        Norwegian => &["Sport", "Idrett"],
        Swedish => &["Sport", "Idrott"],
        Spanish => &["Deportes", "Deporte"],
        French => &["Sport", "Sports"],
        Chinese => &["体育", "體育", "运动"],
        Korean => &["스포츠", "체육"],
    }
}

/// Names of a sport (by `TeamSport` raw value). `"other"` and unknown sports have none: those
/// teams go straight under the top level.
pub fn sport_names(sport: &str, language: CategoryLanguage) -> &'static [&'static str] {
    use CategoryLanguage::*;
    match (sport, language) {
        ("football", English) => &["Football", "Soccer"],
        ("football", Norwegian) => &["Fotball"],
        ("football", Swedish) => &["Fotboll"],
        ("football", Spanish) => &["Fútbol"],
        ("football", French) => &["Football"],
        ("football", Chinese) => &["足球"],
        ("football", Korean) => &["축구"],
        ("handball", English) => &["Handball"],
        ("handball", Norwegian) => &["Håndball"],
        ("handball", Swedish) => &["Handboll"],
        ("handball", Spanish) => &["Balonmano"],
        ("handball", French) => &["Handball"],
        ("handball", Chinese) => &["手球"],
        ("handball", Korean) => &["핸드볼"],
        ("basketball", English) => &["Basketball"],
        ("basketball", Norwegian) => &["Basketball", "Basket"],
        ("basketball", Swedish) => &["Basket", "Basketboll"],
        ("basketball", Spanish) => &["Baloncesto"],
        ("basketball", French) => &["Basket-ball", "Basket"],
        ("basketball", Chinese) => &["篮球", "籃球"],
        ("basketball", Korean) => &["농구"],
        ("iceHockey", English) => &["Ice hockey"],
        ("iceHockey", Norwegian) => &["Ishockey"],
        ("iceHockey", Swedish) => &["Ishockey"],
        ("iceHockey", Spanish) => &["Hockey sobre hielo"],
        ("iceHockey", French) => &["Hockey sur glace"],
        ("iceHockey", Chinese) => &["冰球"],
        ("iceHockey", Korean) => &["아이스하키"],
        ("volleyball", English) => &["Volleyball"],
        ("volleyball", Norwegian) => &["Volleyball"],
        ("volleyball", Swedish) => &["Volleyboll"],
        ("volleyball", Spanish) => &["Voleibol"],
        ("volleyball", French) => &["Volley-ball"],
        ("volleyball", Chinese) => &["排球"],
        ("volleyball", Korean) => &["배구"],
        ("rugby", English) => &["Rugby"],
        ("rugby", Norwegian) => &["Rugby"],
        ("rugby", Swedish) => &["Rugby"],
        ("rugby", Spanish) => &["Rugby"],
        ("rugby", French) => &["Rugby"],
        ("rugby", Chinese) => &["橄榄球", "欖球"],
        ("rugby", Korean) => &["럭비"],
        ("americanFootball", English) => &["American football"],
        ("americanFootball", Norwegian) => &["Amerikansk fotball"],
        ("americanFootball", Swedish) => &["Amerikansk fotboll"],
        ("americanFootball", Spanish) => &["Fútbol americano"],
        ("americanFootball", French) => &["Football américain"],
        ("americanFootball", Chinese) => &["美式足球"],
        ("americanFootball", Korean) => &["미식축구"],
        ("athletics", English) => &["Athletics", "Track and field"],
        ("athletics", Norwegian) => &["Friidrett"],
        ("athletics", Swedish) => &["Friidrott"],
        ("athletics", Spanish) => &["Atletismo"],
        ("athletics", French) => &["Athlétisme"],
        ("athletics", Chinese) => &["田径", "田徑"],
        ("athletics", Korean) => &["육상"],
        ("cycling", English) => &["Cycling"],
        ("cycling", Norwegian) => &["Sykling"],
        ("cycling", Swedish) => &["Cykling"],
        ("cycling", Spanish) => &["Ciclismo"],
        ("cycling", French) => &["Cyclisme"],
        ("cycling", Chinese) => &["自行车", "自行車"],
        ("cycling", Korean) => &["사이클", "자전거"],
        _ => &[],
    }
}

pub fn top_level_name(language: CategoryLanguage) -> &'static str {
    sports_top_level(language)
        .first()
        .copied()
        .unwrap_or("Sport")
}

/// The sport's name for new categories, falling back to English; `None` for `"other"`.
pub fn sport_name(sport: &str, language: CategoryLanguage) -> Option<&'static str> {
    sport_names(sport, language)
        .first()
        .or_else(|| sport_names(sport, CategoryLanguage::English).first())
        .copied()
}

/// Loose key for recognising a category in any language: case, accents, width, spaces and
/// hyphens ignored, so "Basket-ball", "basketball" and "Fútbol"/"Futbol" match.
pub fn match_key(raw: &str) -> String {
    search_fold_key(raw)
        .chars()
        .map(|c| match c {
            // Fullwidth ASCII → ASCII (Foundation's width-insensitive folding).
            '\u{FF01}'..='\u{FF5E}' => {
                char::from_u32(c as u32 - 0xFEE0).map_or(c, |a| a.to_ascii_lowercase())
            }
            _ => c,
        })
        .filter(|c| c.is_alphanumeric())
        .collect()
}

/// Strict key for telling languages apart: accents kept, so "Håndball" counts as Norwegian and
/// not as English "Handball".
fn detection_key(raw: &str) -> String {
    canonical_keyword_key(raw)
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

pub fn is_top_level_name(name: &str) -> bool {
    let key = match_key(name);
    CategoryLanguage::ALL
        .iter()
        .any(|l| sports_top_level(*l).iter().any(|n| match_key(n) == key))
}

pub fn is_name_of_sport(name: &str, sport: &str) -> bool {
    let key = match_key(name);
    CategoryLanguage::ALL
        .iter()
        .any(|l| sport_names(sport, *l).iter().any(|n| match_key(n) == key))
}

/// Whether a category name is the sports top level or any sport, in any language.
pub fn is_sports_category_name(name: &str) -> bool {
    is_top_level_name(name) || TEAM_SPORTS.iter().any(|s| is_name_of_sport(name, s))
}

/// The language whose category names appear most in the list. Ties go to `preferring` when it
/// is among them, else to the first in `CategoryLanguage::ALL` order. `None` when none appear.
pub fn detect_language(
    roots: &[StructuredKeywordNode],
    preferring: CategoryLanguage,
) -> Option<CategoryLanguage> {
    fn walk(node: &StructuredKeywordNode, present: &mut std::collections::HashSet<String>) {
        if node.non_exportable || !node.children.is_empty() {
            present.insert(detection_key(&node.name));
            for synonym in &node.synonyms {
                present.insert(detection_key(synonym));
            }
        }
        for child in &node.children {
            walk(child, present);
        }
    }
    let mut present = std::collections::HashSet::new();
    for root in roots {
        walk(root, &mut present);
    }
    if present.is_empty() {
        return None;
    }
    let scores: Vec<(CategoryLanguage, usize)> = CategoryLanguage::ALL
        .iter()
        .map(|language| {
            let mut vocabulary: std::collections::HashSet<String> = sports_top_level(*language)
                .iter()
                .map(|n| detection_key(n))
                .collect();
            for sport in TEAM_SPORTS {
                vocabulary.extend(
                    sport_names(sport, *language)
                        .iter()
                        .map(|n| detection_key(n)),
                );
            }
            (*language, vocabulary.intersection(&present).count())
        })
        .collect();
    let best = scores.iter().map(|(_, s)| *s).max().unwrap_or(0);
    if best == 0 {
        return None;
    }
    let leaders: Vec<CategoryLanguage> = scores
        .iter()
        .filter(|(_, s)| *s == best)
        .map(|(l, _)| *l)
        .collect();
    if leaders.contains(&preferring) {
        Some(preferring)
    } else {
        leaders.first().copied()
    }
}

// ---------------------------------------------------------------------------
// Remembered sport categories (`structuredPersonShown.sportCategoryPaths`)
// ---------------------------------------------------------------------------

#[allow(dead_code)] // Wave 2: the Add to Person Names team sheet.
fn decode_sport_paths(
    value: Option<crate::swift_defaults::DefaultsValue>,
) -> BTreeMap<String, Vec<String>> {
    use crate::swift_defaults::DefaultsValue;
    let Some(DefaultsValue::Dict(dict)) = value else {
        return BTreeMap::new();
    };
    dict.into_iter()
        .filter_map(|(sport, path)| {
            let DefaultsValue::Array(items) = path else {
                return None;
            };
            let path: Option<Vec<String>> = items
                .into_iter()
                .map(|item| match item {
                    DefaultsValue::String(s) => Some(s),
                    _ => None,
                })
                .collect();
            path.map(|p| (sport, p))
        })
        .collect()
}

/// Where each sport's teams were last added (SwiftUI stores a plist dictionary of string arrays).
#[allow(dead_code)] // Wave 2: the Add to Person Names team sheet.
pub fn remembered_sport_paths() -> BTreeMap<String, Vec<String>> {
    decode_sport_paths(crate::swift_defaults::shared().get(SPORT_CATEGORY_PATHS_DEFAULTS_KEY))
}

/// The path to remember after a team landed at `target` (`rememberSportCategory`): the category
/// holding the team, when the last component is the team's own category. `None` leaves the
/// stored paths alone.
#[allow(dead_code)] // Wave 2: the Add to Person Names team sheet.
pub fn sport_path_to_remember(
    sport: &str,
    team_name: &str,
    target: &[String],
) -> Option<Vec<String>> {
    let key = crate::person_names_links::name_key;
    if sport == "other" || target.len() < 2 || key(target.last()?) != key(team_name.trim()) {
        return None;
    }
    Some(target[..target.len() - 1].to_vec())
}

/// Stores `path` as `sport`'s place for the next team, keeping the other sports' entries.
#[allow(dead_code)] // Wave 2: the Add to Person Names team sheet.
pub fn remember_sport_path(sport: &str, path: Vec<String>) -> anyhow::Result<()> {
    use crate::swift_defaults::DefaultsValue;
    let store = crate::swift_defaults::shared();
    let mut dict = match store.get(SPORT_CATEGORY_PATHS_DEFAULTS_KEY) {
        Some(DefaultsValue::Dict(dict)) => dict,
        _ => BTreeMap::new(),
    };
    dict.insert(
        sport.to_string(),
        DefaultsValue::Array(path.into_iter().map(DefaultsValue::String).collect()),
    );
    store.set(
        SPORT_CATEGORY_PATHS_DEFAULTS_KEY,
        Some(DefaultsValue::Dict(dict)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::swift_defaults::DefaultsValue;

    fn category(name: &str, children: Vec<StructuredKeywordNode>) -> StructuredKeywordNode {
        StructuredKeywordNode {
            name: name.to_string(),
            non_exportable: true,
            children,
            ..Default::default()
        }
    }

    fn person(name: &str) -> StructuredKeywordNode {
        StructuredKeywordNode {
            name: name.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn codes_and_identifiers_match_swiftui() {
        let codes: Vec<_> = CategoryLanguage::ALL.iter().map(|l| l.code()).collect();
        assert_eq!(codes, ["en", "nb", "sv", "es", "fr", "zh", "ko"]);
        assert_eq!(
            CategoryLanguage::from_language_identifier("nb-NO"),
            Some(CategoryLanguage::Norwegian)
        );
        assert_eq!(
            CategoryLanguage::from_language_identifier("no"),
            Some(CategoryLanguage::Norwegian)
        );
        assert_eq!(
            CategoryLanguage::from_language_identifier("nn"),
            Some(CategoryLanguage::Norwegian)
        );
        assert_eq!(
            CategoryLanguage::from_language_identifier("zh-Hans"),
            Some(CategoryLanguage::Chinese)
        );
        assert_eq!(CategoryLanguage::from_language_identifier("de"), None);
        assert_eq!(
            CategoryLanguageSetting::from_storage_value("nb"),
            CategoryLanguageSetting::Fixed(CategoryLanguage::Norwegian)
        );
        // SwiftUI stores "nb", never "no"; anything unknown reads as Automatic.
        assert_eq!(
            CategoryLanguageSetting::from_storage_value("no"),
            CategoryLanguageSetting::Automatic
        );
        assert_eq!(
            CategoryLanguageSetting::Automatic.storage_value(),
            "automatic"
        );
    }

    #[test]
    fn names_match_in_any_language_loosely() {
        assert!(is_name_of_sport("Fotball", "football"));
        assert!(is_name_of_sport("fútbol", "football"));
        assert!(is_name_of_sport("Futbol", "football"));
        assert!(is_name_of_sport("basketball", "basketball"));
        assert!(is_name_of_sport("Basket-ball", "basketball"));
        assert!(is_name_of_sport("ＦＯＯＴＢＡＬＬ", "football"));
        assert!(is_name_of_sport("Håndball", "handball"));
        assert!(!is_name_of_sport("Handball", "football"));
        assert!(is_top_level_name("Idrett"));
        assert!(is_top_level_name("스포츠"));
        assert!(is_sports_category_name("Ishockey"));
        assert!(!is_sports_category_name("Politikk"));
        assert!(sport_names("other", CategoryLanguage::English).is_empty());
        assert_eq!(sport_name("other", CategoryLanguage::Norwegian), None);
        assert_eq!(
            sport_name("iceHockey", CategoryLanguage::Spanish),
            Some("Hockey sobre hielo")
        );
        assert_eq!(top_level_name(CategoryLanguage::Spanish), "Deportes");
    }

    #[test]
    fn automatic_follows_the_list_and_ties_prefer_the_interface() {
        let norwegian = vec![category(
            "Sport",
            vec![
                category("Håndball", vec![person("Kari")]),
                category("Fotball", vec![]),
            ],
        )];
        assert_eq!(
            detect_language(&norwegian, CategoryLanguage::English),
            Some(CategoryLanguage::Norwegian)
        );
        assert_eq!(
            CategoryLanguageSetting::Automatic.resolved(&norwegian, CategoryLanguage::English),
            CategoryLanguage::Norwegian
        );
        assert_eq!(
            picker_option_label(CategoryLanguageSetting::Automatic, &norwegian),
            "Automatic (Norsk)"
        );
        // "Sport" alone is shared by en/nb/sv/fr: the interface language wins the tie.
        let shared = vec![category("Sport", vec![person("Ada")])];
        assert_eq!(
            detect_language(&shared, CategoryLanguage::English),
            Some(CategoryLanguage::English)
        );
        assert_eq!(
            detect_language(&shared, CategoryLanguage::Korean),
            Some(CategoryLanguage::English)
        );
        assert_eq!(
            detect_language(&[person("Ada")], CategoryLanguage::English),
            None
        );
        assert_eq!(
            CategoryLanguageSetting::Fixed(CategoryLanguage::French)
                .resolved(&norwegian, CategoryLanguage::English),
            CategoryLanguage::French
        );
    }

    #[test]
    fn sport_paths_decode_swiftui_plist_dictionary() {
        let mut dict = BTreeMap::new();
        dict.insert(
            "handball".to_string(),
            DefaultsValue::Array(vec![
                DefaultsValue::String("Sport".into()),
                DefaultsValue::String("Håndball".into()),
            ]),
        );
        dict.insert("broken".to_string(), DefaultsValue::Int(3));
        let paths = decode_sport_paths(Some(DefaultsValue::Dict(dict)));
        assert_eq!(paths.len(), 1);
        assert_eq!(paths["handball"], vec!["Sport", "Håndball"]);
        assert!(decode_sport_paths(None).is_empty());

        let target = vec![
            "Sport".to_string(),
            "Håndball".to_string(),
            "Kolstad".to_string(),
        ];
        assert_eq!(
            sport_path_to_remember("handball", " kolstad ", &target),
            Some(vec!["Sport".to_string(), "Håndball".to_string()])
        );
        assert_eq!(sport_path_to_remember("other", "Kolstad", &target), None);
        assert_eq!(sport_path_to_remember("handball", "Elverum", &target), None);
    }
}
