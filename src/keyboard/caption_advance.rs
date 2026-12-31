//! Caption advance shortcuts (SwiftUI `CaptionAdvanceShortcutRegistry`), stored under
//! `captionAdvanceShortcuts.v1`. They stay active while a text field owns focus, so they are
//! kept apart from the profile. Assigning a chord to one command takes it from the other.

use serde_json::Value;

use super::chord::{KeyChord, KeyMods, KeyOs};
use crate::swift_defaults::{DefaultsValue, SwiftDefaults};

pub const STORAGE_KEY: &str = "captionAdvanceShortcuts.v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AdvanceCommand {
    SaveAndNext,
    WriteAndNext,
}

impl AdvanceCommand {
    pub const ALL: [AdvanceCommand; 2] = [AdvanceCommand::SaveAndNext, AdvanceCommand::WriteAndNext];

    pub fn raw_value(self) -> &'static str {
        match self {
            AdvanceCommand::SaveAndNext => "saveAndNext",
            AdvanceCommand::WriteAndNext => "writeAndNext",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            AdvanceCommand::SaveAndNext => tr!("Save & Next"),
            AdvanceCommand::WriteAndNext => tr!("Write & Next"),
        }
    }

    fn from_raw(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.raw_value() == raw)
    }
}

fn ret(mods: KeyMods) -> KeyChord {
    KeyChord::new("return", mods)
}

/// The chords the editor offers. Linux and Windows replace ⌃ (Super) with Ctrl.
pub fn editable_choices(os: KeyOs) -> Vec<KeyChord> {
    match os {
        KeyOs::Mac => vec![
            ret(KeyMods::CONTROL),
            ret(KeyMods::CONTROL | KeyMods::OPTION),
            ret(KeyMods::COMMAND | KeyMods::OPTION),
            ret(KeyMods::COMMAND | KeyMods::SHIFT),
        ],
        KeyOs::Other => vec![
            ret(KeyMods::COMMAND),
            ret(KeyMods::COMMAND | KeyMods::OPTION),
            ret(KeyMods::COMMAND | KeyMods::SHIFT),
        ],
    }
}

pub fn default_bindings(os: KeyOs) -> Vec<(AdvanceCommand, KeyChord)> {
    match os {
        KeyOs::Mac => vec![
            (AdvanceCommand::SaveAndNext, ret(KeyMods::CONTROL)),
            (AdvanceCommand::WriteAndNext, ret(KeyMods::CONTROL | KeyMods::OPTION)),
        ],
        KeyOs::Other => vec![
            (AdvanceCommand::SaveAndNext, ret(KeyMods::COMMAND)),
            (AdvanceCommand::WriteAndNext, ret(KeyMods::COMMAND | KeyMods::OPTION)),
        ],
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptionAdvance {
    bindings: Vec<(AdvanceCommand, KeyChord)>,
}

impl CaptionAdvance {
    pub fn load(defaults: &SwiftDefaults, os: KeyOs) -> Self {
        let decoded = defaults.data(STORAGE_KEY).and_then(|d| decode(&d));
        Self {
            bindings: match decoded {
                Some(pairs) => sanitized(pairs),
                None => default_bindings(os),
            },
        }
    }

    pub fn chord(&self, command: AdvanceCommand) -> Option<&KeyChord> {
        self.bindings.iter().find(|(c, _)| *c == command).map(|(_, k)| k)
    }

    /// The command a key press runs (never on repeat or during IME composition).
    pub fn resolve(&self, chord: &KeyChord, is_repeat: bool) -> Option<AdvanceCommand> {
        if is_repeat {
            return None;
        }
        let matches: Vec<AdvanceCommand> =
            self.bindings.iter().filter(|(_, k)| k == chord).map(|(c, _)| *c).collect();
        (matches.len() == 1).then(|| matches[0])
    }

    pub fn assign(&mut self, chord: KeyChord, command: AdvanceCommand, defaults: &SwiftDefaults) {
        self.bindings.retain(|(c, k)| *c != command && *k != chord);
        self.bindings.push((command, chord));
        self.persist(defaults);
    }

    pub fn unassign(&mut self, command: AdvanceCommand, defaults: &SwiftDefaults) {
        self.bindings.retain(|(c, _)| *c != command);
        self.persist(defaults);
    }

    /// Swift encodes a dictionary keyed by a non-`String` enum as a flat array of alternating
    /// keys and values: `["saveAndNext", {chord}, "writeAndNext", {chord}]`.
    fn encode(&self) -> Vec<u8> {
        let mut items: Vec<Value> = Vec::new();
        for command in AdvanceCommand::ALL {
            if let Some(chord) = self.chord(command) {
                items.push(Value::String(command.raw_value().to_string()));
                items.push(serde_json::to_value(chord).unwrap_or(Value::Null));
            }
        }
        serde_json::to_vec(&Value::Array(items)).unwrap_or_default()
    }

    fn persist(&self, defaults: &SwiftDefaults) {
        if let Err(e) = defaults.set(STORAGE_KEY, Some(DefaultsValue::data(self.encode()))) {
            eprintln!("Failed to save caption advance shortcuts: {e:#}");
        }
    }
}

/// Accepts Swift's flat-array form and, for robustness, a JSON object.
fn decode(data: &[u8]) -> Option<Vec<(AdvanceCommand, KeyChord)>> {
    let value: Value = serde_json::from_slice(data).ok()?;
    let mut out = Vec::new();
    match value {
        Value::Array(items) => {
            if items.len() % 2 != 0 {
                return None;
            }
            for pair in items.chunks(2) {
                let command = AdvanceCommand::from_raw(pair[0].as_str()?)?;
                let chord: KeyChord = serde_json::from_value(pair[1].clone()).ok()?;
                out.push((command, chord));
            }
        }
        Value::Object(map) => {
            for (k, v) in map {
                let command = AdvanceCommand::from_raw(&k)?;
                out.push((command, serde_json::from_value(v).ok()?));
            }
        }
        _ => return None,
    }
    Some(out)
}

fn sanitized(decoded: Vec<(AdvanceCommand, KeyChord)>) -> Vec<(AdvanceCommand, KeyChord)> {
    let mut seen: Vec<KeyChord> = Vec::new();
    let mut result = Vec::new();
    for command in AdvanceCommand::ALL {
        let Some((_, raw)) = decoded.iter().find(|(c, _)| *c == command) else {
            continue;
        };
        let chord = raw.normalized_from_storage();
        if seen.contains(&chord) {
            continue;
        }
        seen.push(chord.clone());
        result.push((command, chord));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(tag: &str) -> SwiftDefaults {
        let dir = std::env::temp_dir().join(format!("apa-caption-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        SwiftDefaults::json_file(dir.join("defaults.json"))
    }

    #[test]
    fn defaults_and_swift_array_encoding() {
        let defaults = store("defaults");
        let mut adv = CaptionAdvance::load(&defaults, KeyOs::Mac);
        assert_eq!(adv.chord(AdvanceCommand::SaveAndNext), Some(&ret(KeyMods::CONTROL)));
        assert_eq!(adv.resolve(&ret(KeyMods::CONTROL | KeyMods::OPTION), false), Some(AdvanceCommand::WriteAndNext));
        assert_eq!(adv.resolve(&ret(KeyMods::CONTROL), true), None);
        // Assigning one command's chord to the other takes it.
        adv.assign(ret(KeyMods::CONTROL), AdvanceCommand::WriteAndNext, &defaults);
        assert_eq!(adv.chord(AdvanceCommand::SaveAndNext), None);
        let raw: Value = serde_json::from_slice(&defaults.data(STORAGE_KEY).unwrap()).unwrap();
        assert_eq!(raw, serde_json::json!(["writeAndNext", {"key": "return", "modifiers": 4}]));
        assert_eq!(CaptionAdvance::load(&defaults, KeyOs::Mac), adv);
    }

    #[test]
    fn reads_swiftui_data_and_drops_duplicates() {
        let defaults = store("swift");
        let bytes = br#"["saveAndNext",{"key":"return","modifiers":3},"writeAndNext",{"key":"return","modifiers":3}]"#;
        defaults.set(STORAGE_KEY, Some(DefaultsValue::data(bytes.to_vec()))).unwrap();
        let adv = CaptionAdvance::load(&defaults, KeyOs::Mac);
        assert_eq!(adv.chord(AdvanceCommand::SaveAndNext), Some(&ret(KeyMods::COMMAND | KeyMods::OPTION)));
        assert_eq!(adv.chord(AdvanceCommand::WriteAndNext), None);
        assert_eq!(
            CaptionAdvance::load(&store("linux"), KeyOs::Other).chord(AdvanceCommand::SaveAndNext),
            Some(&ret(KeyMods::COMMAND))
        );
    }
}
