//! The text written to `xmp:Label` for each colour label (SwiftUI PR #188,
//! `Models/ColorLabelNames.swift`).
//!
//! Photo Mechanic writes the colour names (`Red`, `Yellow`, …) and Adobe Bridge writes
//! `Select`, `Second`, `Approved`, `Review` and `To Do` for the first five; both use `Cyan`,
//! `Brown` and `Trash` for the rest. Like Bridge, every name can be changed in Settings.
//! Reading always recognizes both apps' names as well as the custom ones.
//!
//! The names live in SwiftUI's preferences under `colorLabelNames`
//! (`[ColorLabel.rawValue: String]`; absent = Photo Mechanic names), so both apps write the
//! same labels. Rust keeps a process-wide copy ([`current`]) that every XMP read and write
//! uses; [`reload`] refreshes it from the shared store.

use std::collections::BTreeMap;
use std::sync::RwLock;

use super::model::ColorLabel;
use crate::swift_defaults::{DefaultsValue, SwiftDefaults};

/// SwiftUI `UserDefaultsKeys.colorLabelNames`. Not iCloud-synced.
pub const COLOR_LABEL_NAMES_KEY: &str = "colorLabelNames";

/// The labels that carry a name, in Photo Mechanic's colour-class order.
pub const NAMED_LABELS: [ColorLabel; 8] = [
    ColorLabel::Red,
    ColorLabel::Yellow,
    ColorLabel::Green,
    ColorLabel::Blue,
    ColorLabel::Purple,
    ColorLabel::Cyan,
    ColorLabel::Brown,
    ColorLabel::Trash,
];

/// SwiftUI `ColorLabelNames.maximumLength` (in characters).
pub const MAXIMUM_LENGTH: usize = 64;

/// SwiftUI `ColorLabel.rawValue`, the key in the stored dictionary.
fn raw_value(label: ColorLabel) -> &'static str {
    label.display_name()
}

fn index_of(label: ColorLabel) -> Option<usize> {
    NAMED_LABELS.iter().position(|l| *l == label)
}

/// SwiftUI `ColorLabelNamePreset`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorLabelNamePreset {
    PhotoMechanic,
    Bridge,
}

impl ColorLabelNamePreset {
    pub const DEFAULT: ColorLabelNamePreset = ColorLabelNamePreset::PhotoMechanic;
    pub const ALL: [ColorLabelNamePreset; 2] = [Self::PhotoMechanic, Self::Bridge];

    /// Product names; not localized (SwiftUI shows them `verbatim`).
    pub fn display_name(self) -> &'static str {
        match self {
            Self::PhotoMechanic => "Photo Mechanic",
            Self::Bridge => "Adobe Bridge",
        }
    }

    /// Persisted interoperability values; never localized.
    pub fn name(self, label: ColorLabel) -> Option<&'static str> {
        let bridge = self == Self::Bridge;
        Some(match label {
            ColorLabel::Red => if bridge { "Select" } else { "Red" },
            ColorLabel::Yellow => if bridge { "Second" } else { "Yellow" },
            ColorLabel::Green => if bridge { "Approved" } else { "Green" },
            ColorLabel::Blue => if bridge { "Review" } else { "Blue" },
            ColorLabel::Purple => if bridge { "To Do" } else { "Purple" },
            ColorLabel::Cyan => "Cyan",
            ColorLabel::Brown => "Brown",
            ColorLabel::Trash => "Trash",
            ColorLabel::None | ColorLabel::Orange | ColorLabel::Pink => return None,
        })
    }

    pub fn names(self) -> ColorLabelNames {
        ColorLabelNames(NAMED_LABELS.map(|l| self.name(l).unwrap_or_default().to_string()))
    }
}

/// One name per [`NAMED_LABELS`] entry (SwiftUI's `[ColorLabel: String]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColorLabelNames([String; 8]);

impl Default for ColorLabelNames {
    fn default() -> Self {
        ColorLabelNamePreset::DEFAULT.names()
    }
}

/// SwiftUI `ColorLabelNames.ValidationProblem`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValidationProblem {
    Empty(ColorLabel),
    TooLong(ColorLabel),
    Duplicate(ColorLabel, ColorLabel),
}

impl ValidationProblem {
    pub fn message(self) -> String {
        match self {
            Self::Empty(label) => tr!("Enter a name for %@.", label.localized_name()),
            Self::TooLong(label) => tr!("The name for %@ is too long.", label.localized_name()),
            Self::Duplicate(first, second) => tr!(
                "%@ and %@ can't use the same name.",
                first.localized_name(),
                second.localized_name()
            ),
        }
    }
}

/// Case-, space-, hyphen- and underscore-insensitive key used to match label text
/// (SwiftUI `ColorLabel.normalizedLabelKey`).
pub fn normalized_label_key(value: &str) -> String {
    value
        .trim()
        .to_lowercase()
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-' && *c != '_')
        .collect()
}

fn clean(value: &str) -> &str {
    value.trim()
}

impl ColorLabelNames {
    /// The name for `label`; `None` for no label and the legacy Rust labels.
    pub fn get(&self, label: ColorLabel) -> Option<&str> {
        index_of(label).map(|i| self.0[i].as_str())
    }

    pub fn set(&mut self, label: ColorLabel, name: impl Into<String>) {
        if let Some(i) = index_of(label) {
            self.0[i] = name.into();
        }
    }

    /// The label whose name matches `value` (by [`normalized_label_key`]).
    pub fn label_for(&self, value: &str) -> Option<ColorLabel> {
        let key = normalized_label_key(value);
        if key.is_empty() {
            return None;
        }
        NAMED_LABELS
            .iter()
            .zip(&self.0)
            .find(|(_, name)| normalized_label_key(name) == key)
            .map(|(label, _)| *label)
    }

    fn cleaned(&self) -> Self {
        Self(self.0.clone().map(|n| clean(&n).to_string()))
    }

    /// SwiftUI `ColorLabelNames.validationProblem`.
    pub fn validation_problem(&self) -> Option<ValidationProblem> {
        let mut seen: Vec<(String, ColorLabel)> = Vec::new();
        for (label, name) in NAMED_LABELS.iter().copied().zip(&self.0) {
            let name = clean(name);
            if name.is_empty() {
                return Some(ValidationProblem::Empty(label));
            }
            if name.chars().count() > MAXIMUM_LENGTH || name.chars().any(char::is_control) {
                return Some(ValidationProblem::TooLong(label));
            }
            let key = normalized_label_key(name);
            if key.is_empty() {
                return Some(ValidationProblem::Empty(label));
            }
            if let Some((_, other)) = seen.iter().find(|(k, _)| *k == key) {
                return Some(ValidationProblem::Duplicate(*other, label));
            }
            seen.push((key, label));
        }
        None
    }

    /// The preset these names match exactly, or `None` for a custom set.
    pub fn matching_preset(&self) -> Option<ColorLabelNamePreset> {
        let cleaned = self.cleaned();
        ColorLabelNamePreset::ALL.into_iter().find(|p| p.names() == cleaned)
    }

    /// SwiftUI `ColorLabelNames.resolved(stored:)`: the stored names over the default preset,
    /// or the default preset when the result would be empty or ambiguous.
    pub fn resolved(stored: Option<&BTreeMap<String, String>>) -> Self {
        let defaults = Self::default();
        let Some(stored) = stored else {
            return defaults;
        };
        let mut names = defaults.clone();
        for (i, label) in NAMED_LABELS.iter().enumerate() {
            if let Some(value) = stored.get(raw_value(*label)) {
                names.0[i] = clean(value).to_string();
            }
        }
        // A tampered or partial store must never write an empty or ambiguous label.
        if names.validation_problem().is_none() { names } else { defaults }
    }

    /// The names stored in `defaults` (SwiftUI `ColorLabelNames.current(in:)`).
    pub fn load(defaults: &SwiftDefaults) -> Self {
        Self::resolved(stored_names(defaults).as_ref())
    }

    /// Stores the names (SwiftUI `ColorLabelNames.save(_:in:)`). Invalid sets are refused, so a
    /// half-typed field can never reach a file. The default preset removes the key.
    pub fn save(&self, defaults: &SwiftDefaults) -> bool {
        if self.validation_problem().is_some() {
            return false;
        }
        let cleaned = self.cleaned();
        let value = (cleaned != ColorLabelNamePreset::DEFAULT.names()).then(|| {
            DefaultsValue::Dict(
                NAMED_LABELS
                    .iter()
                    .zip(&cleaned.0)
                    .map(|(l, n)| (raw_value(*l).to_string(), DefaultsValue::String(n.clone())))
                    .collect(),
            )
        });
        defaults.set(COLOR_LABEL_NAMES_KEY, value).is_ok()
    }
}

/// `defaults.dictionary(forKey:) as? [String: String]`: any non-string value makes the whole
/// dictionary unreadable, as in Swift.
fn stored_names(defaults: &SwiftDefaults) -> Option<BTreeMap<String, String>> {
    let DefaultsValue::Dict(dict) = defaults.get(COLOR_LABEL_NAMES_KEY)? else {
        return None;
    };
    dict.into_iter()
        .map(|(k, v)| match v {
            DefaultsValue::String(s) => Some((k, s)),
            _ => None,
        })
        .collect()
}

static CURRENT: RwLock<Option<ColorLabelNames>> = RwLock::new(None);

/// The names every XMP read and write uses now (SwiftUI `ColorLabelNames.current()`).
/// Photo Mechanic's names until [`reload`] or [`set_current`] runs.
pub fn current() -> ColorLabelNames {
    CURRENT
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .unwrap_or_default()
}

pub fn set_current(names: ColorLabelNames) {
    *CURRENT.write().unwrap_or_else(|e| e.into_inner()) = Some(names);
}

/// Re-reads the names from SwiftUI's preferences (they change when SwiftUI's Settings does).
pub fn reload() {
    set_current(ColorLabelNames::load(crate::swift_defaults::shared()));
}

/// Saves `names` to SwiftUI's preferences and makes them current. Returns false (and changes
/// nothing) for an invalid set.
pub fn save(names: &ColorLabelNames) -> bool {
    if !names.save(crate::swift_defaults::shared()) {
        return false;
    }
    set_current(names.cleaned());
    true
}

/// Earlier Rust builds kept a Photo Mechanic / Bridge choice in `settings.json`
/// (`xmp_label_naming`). Carry a Bridge choice over to SwiftUI's key once, unless the user
/// already chose names there, then drop the old field so it never applies again.
pub fn migrate_legacy_workspace_naming(settings_json: &std::path::Path, defaults: &SwiftDefaults) {
    let Ok(text) = std::fs::read_to_string(settings_json) else {
        return;
    };
    let Ok(serde_json::Value::Object(mut map)) = serde_json::from_str(&text) else {
        return;
    };
    let Some(old) = map.remove("xmp_label_naming") else {
        return;
    };
    if old.as_str() == Some("Bridge") && defaults.get(COLOR_LABEL_NAMES_KEY).is_none() {
        ColorLabelNamePreset::Bridge.names().save(defaults);
    }
    if let Ok(json) = serde_json::to_string_pretty(&serde_json::Value::Object(map)) {
        let _ = std::fs::write(settings_json, json);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(std::path::PathBuf);

    impl TempDir {
        fn path(&self) -> &std::path::Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn temp_defaults() -> (TempDir, SwiftDefaults) {
        let dir = TempDir(std::env::temp_dir().join(format!("apa-label-names-{}", uuid::Uuid::new_v4())));
        std::fs::create_dir_all(dir.path()).unwrap();
        let defaults = SwiftDefaults::json_file(dir.path().join("defaults.json"));
        (dir, defaults)
    }

    fn written(names: &ColorLabelNames) -> Vec<&str> {
        NAMED_LABELS.iter().map(|l| names.get(*l).unwrap()).collect()
    }

    #[test]
    fn defaults_to_photo_mechanic_names() {
        assert_eq!(
            written(&ColorLabelNames::default()),
            ["Red", "Yellow", "Green", "Blue", "Purple", "Cyan", "Brown", "Trash"]
        );
        assert_eq!(ColorLabelNamePreset::DEFAULT, ColorLabelNamePreset::PhotoMechanic);
    }

    #[test]
    fn bridge_preset_names() {
        let names = ColorLabelNamePreset::Bridge.names();
        assert_eq!(
            written(&names),
            ["Select", "Second", "Approved", "Review", "To Do", "Cyan", "Brown", "Trash"]
        );
        assert_eq!(names.matching_preset(), Some(ColorLabelNamePreset::Bridge));
        assert_eq!(
            ColorLabelNamePreset::PhotoMechanic.names().matching_preset(),
            Some(ColorLabelNamePreset::PhotoMechanic)
        );
    }

    #[test]
    fn presets_round_trip() {
        for preset in ColorLabelNamePreset::ALL {
            let names = preset.names();
            for label in NAMED_LABELS {
                assert_eq!(ColorLabel::from_metadata_label(names.get(label).unwrap(), &names), label);
            }
        }
    }

    #[test]
    fn custom_names_reading() {
        let mut names = ColorLabelNamePreset::PhotoMechanic.names();
        names.set(ColorLabel::Red, "Pick");
        names.set(ColorLabel::Green, "Approved");
        names.set(ColorLabel::Yellow, "Red");
        assert_eq!(ColorLabel::from_metadata_label("pick", &names), ColorLabel::Red);
        // Renamed labels shadow the alias with the same text, as in Bridge.
        assert_eq!(ColorLabel::from_metadata_label("Approved", &names), ColorLabel::Green);
        assert_eq!(ColorLabel::from_metadata_label("Red", &names), ColorLabel::Yellow);
        // Unclaimed aliases from either app keep working.
        assert_eq!(ColorLabel::from_metadata_label("Select", &names), ColorLabel::Red);
        assert_eq!(ColorLabel::from_metadata_label("Review", &names), ColorLabel::Blue);
    }

    #[test]
    fn validation() {
        let (_dir, defaults) = temp_defaults();
        let mut names = ColorLabelNamePreset::PhotoMechanic.names();
        names.set(ColorLabel::Blue, "   ");
        assert_eq!(names.validation_problem(), Some(ValidationProblem::Empty(ColorLabel::Blue)));
        assert!(!names.save(&defaults));

        names.set(ColorLabel::Blue, "to-do");
        names.set(ColorLabel::Purple, "To Do");
        assert_eq!(
            names.validation_problem(),
            Some(ValidationProblem::Duplicate(ColorLabel::Blue, ColorLabel::Purple))
        );
        assert!(!names.save(&defaults));

        names.set(ColorLabel::Blue, "x".repeat(MAXIMUM_LENGTH + 1));
        assert_eq!(names.validation_problem(), Some(ValidationProblem::TooLong(ColorLabel::Blue)));
        names.set(ColorLabel::Blue, "Bl\nue");
        assert_eq!(names.validation_problem(), Some(ValidationProblem::TooLong(ColorLabel::Blue)));
        assert!(defaults.get(COLOR_LABEL_NAMES_KEY).is_none());
        assert_eq!(ColorLabelNames::load(&defaults), ColorLabelNamePreset::PhotoMechanic.names());
    }

    #[test]
    fn saving() {
        let (_dir, defaults) = temp_defaults();
        assert!(ColorLabelNamePreset::Bridge.names().save(&defaults));
        assert_eq!(ColorLabelNames::load(&defaults).get(ColorLabel::Red), Some("Select"));
        assert_eq!(ColorLabelNames::load(&defaults).get(ColorLabel::None), None);
        // Stored the way SwiftUI's `[String: String]` dictionary is.
        let Some(DefaultsValue::Dict(dict)) = defaults.get(COLOR_LABEL_NAMES_KEY) else {
            panic!("expected a dictionary");
        };
        assert_eq!(dict.get("Purple"), Some(&DefaultsValue::String("To Do".into())));
        assert_eq!(dict.len(), 8);

        let mut names = ColorLabelNamePreset::Bridge.names();
        names.set(ColorLabel::Red, "  Pick  ");
        assert!(names.save(&defaults));
        assert_eq!(ColorLabelNames::load(&defaults).get(ColorLabel::Red), Some("Pick"));
        assert_eq!(ColorLabelNames::load(&defaults).matching_preset(), None);

        assert!(ColorLabelNamePreset::PhotoMechanic.names().save(&defaults));
        assert!(defaults.get(COLOR_LABEL_NAMES_KEY).is_none());
    }

    #[test]
    fn corrupt_store_falls_back() {
        let map = |pairs: &[(&str, &str)]| -> BTreeMap<String, String> {
            pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
        };
        let pm = ColorLabelNamePreset::PhotoMechanic.names();
        assert_eq!(ColorLabelNames::resolved(Some(&map(&[("Red", "")]))), pm);
        assert_eq!(ColorLabelNames::resolved(Some(&map(&[("Red", "Blue")]))), pm);
        let mut partial = pm.clone();
        partial.set(ColorLabel::Red, "Select");
        assert_eq!(ColorLabelNames::resolved(Some(&map(&[("Red", "Select")]))), partial);

        // A non-string value makes the whole dictionary unreadable, like `as? [String: String]`.
        let (_dir, defaults) = temp_defaults();
        let mut dict = BTreeMap::new();
        dict.insert("Red".to_string(), DefaultsValue::String("Pick".into()));
        dict.insert("Blue".to_string(), DefaultsValue::Int(3));
        defaults.set(COLOR_LABEL_NAMES_KEY, Some(DefaultsValue::Dict(dict))).unwrap();
        assert_eq!(ColorLabelNames::load(&defaults), pm);
    }

    #[test]
    fn migrates_a_bridge_choice_from_settings_json_once() {
        let (dir, defaults) = temp_defaults();
        let settings = dir.path().join("settings.json");
        std::fs::write(&settings, r#"{"xmp_label_naming": "Bridge", "user_initials": "TA"}"#)
            .unwrap();
        migrate_legacy_workspace_naming(&settings, &defaults);
        assert_eq!(ColorLabelNames::load(&defaults), ColorLabelNamePreset::Bridge.names());
        let text = std::fs::read_to_string(&settings).unwrap();
        assert!(!text.contains("xmp_label_naming"), "{text}");
        assert!(text.contains("\"TA\""), "{text}");

        // Switching back to Photo Mechanic later is not undone by another launch.
        assert!(ColorLabelNamePreset::PhotoMechanic.names().save(&defaults));
        migrate_legacy_workspace_naming(&settings, &defaults);
        assert!(defaults.get(COLOR_LABEL_NAMES_KEY).is_none());

        // Names already chosen in SwiftUI win over the old Rust choice.
        let mut custom = ColorLabelNamePreset::PhotoMechanic.names();
        custom.set(ColorLabel::Red, "Pick");
        assert!(custom.save(&defaults));
        std::fs::write(&settings, r#"{"xmp_label_naming": "Bridge"}"#).unwrap();
        migrate_legacy_workspace_naming(&settings, &defaults);
        assert_eq!(ColorLabelNames::load(&defaults), custom);
    }
}
