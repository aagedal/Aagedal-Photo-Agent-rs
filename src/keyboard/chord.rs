//! Canonical keyboard chords, shared with the SwiftUI app.
//!
//! SwiftUI stores a shortcut as `{key, modifiers}` where `modifiers` is the
//! `KeyboardShortcutModifiers` option set (command = 1, option = 2, control = 4, shift = 8) and
//! `key` is a lowercase character or one of a few names (`delete`, `return`, `left`, `f5`…).
//! This module uses exactly that form, so profiles and `.apkeys` files are the same data on
//! every platform.
//!
//! Physical keys map to canonical modifiers per platform ([`canonical_modifiers`]):
//!
//! | Physical key | macOS | Linux / Windows |
//! |---|---|---|
//! | ⌘ / Ctrl | command | command (Ctrl) |
//! | ⌥ / Alt | option | option (Alt) |
//! | ⌃ / Super (Win) | control | control (Super) |
//! | ⇧ | shift | shift |
//!
//! Control is never folded into Command on macOS.

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// The platform whose physical keys are being mapped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyOs {
    Mac,
    Other,
}

impl KeyOs {
    /// The platform this binary was built for.
    pub const fn current() -> Self {
        if cfg!(target_os = "macos") {
            KeyOs::Mac
        } else {
            KeyOs::Other
        }
    }
}

/// SwiftUI's `KeyboardShortcutModifiers` option set.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct KeyMods(u8);

impl KeyMods {
    pub const NONE: KeyMods = KeyMods(0);
    pub const COMMAND: KeyMods = KeyMods(1 << 0);
    pub const OPTION: KeyMods = KeyMods(1 << 1);
    pub const CONTROL: KeyMods = KeyMods(1 << 2);
    pub const SHIFT: KeyMods = KeyMods(1 << 3);
    const ALL_BITS: u8 = 0b1111;

    /// Builds the set from its raw value, dropping unknown bits (as SwiftUI's
    /// `normalizedFromStorage` does).
    pub const fn from_bits(bits: i64) -> KeyMods {
        KeyMods((bits as u8) & Self::ALL_BITS)
    }

    pub const fn bits(self) -> u8 {
        self.0
    }

    pub const fn new(command: bool, option: bool, control: bool, shift: bool) -> KeyMods {
        let mut bits = 0u8;
        if command {
            bits |= 1;
        }
        if option {
            bits |= 2;
        }
        if control {
            bits |= 4;
        }
        if shift {
            bits |= 8;
        }
        KeyMods(bits)
    }

    pub const fn contains(self, other: KeyMods) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn union(self, other: KeyMods) -> KeyMods {
        KeyMods(self.0 | other.0)
    }

    pub const fn without(self, other: KeyMods) -> KeyMods {
        KeyMods(self.0 & !other.0)
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub const fn command(self) -> bool {
        self.contains(Self::COMMAND)
    }
    pub const fn option(self) -> bool {
        self.contains(Self::OPTION)
    }
    pub const fn control(self) -> bool {
        self.contains(Self::CONTROL)
    }
    pub const fn shift(self) -> bool {
        self.contains(Self::SHIFT)
    }

    /// Number of modifiers in the set.
    pub const fn count(self) -> u32 {
        self.0.count_ones()
    }

    /// The modifiers as macOS menus show them (`⌃⌥⇧⌘`).
    pub fn mac_symbols(self) -> String {
        let mut s = String::new();
        if self.control() {
            s.push('⌃');
        }
        if self.option() {
            s.push('⌥');
        }
        if self.shift() {
            s.push('⇧');
        }
        if self.command() {
            s.push('⌘');
        }
        s
    }
}

impl std::ops::BitOr for KeyMods {
    type Output = KeyMods;
    fn bitor(self, rhs: KeyMods) -> KeyMods {
        self.union(rhs)
    }
}

impl Serialize for KeyMods {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u8(self.0)
    }
}

impl<'de> Deserialize<'de> for KeyMods {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = i64::deserialize(deserializer)?;
        Ok(KeyMods::from_bits(raw))
    }
}

/// Maps the physical modifier keys of a GPUI event to canonical modifiers for this platform.
pub fn canonical_modifiers(m: &gpui::Modifiers) -> KeyMods {
    canonical_modifiers_for(KeyOs::current(), m)
}

/// [`canonical_modifiers`] for an explicit platform (used by tests on every host).
pub fn canonical_modifiers_for(os: KeyOs, m: &gpui::Modifiers) -> KeyMods {
    match os {
        // ⌘ → command, ⌃ → control. Never fold one into the other.
        KeyOs::Mac => KeyMods::new(m.platform, m.alt, m.control, m.shift),
        // Ctrl → command; Super / Windows key → control.
        KeyOs::Other => KeyMods::new(m.control, m.alt, m.platform, m.shift),
    }
}

/// Keys known by name rather than by the character they type (SwiftUI's names).
pub const NAVIGATION_KEYS: [&str; 8] = [
    "left", "right", "up", "down", "home", "end", "pageup", "pagedown",
];
pub const FUNCTION_KEYS: [&str; 12] = [
    "f1", "f2", "f3", "f4", "f5", "f6", "f7", "f8", "f9", "f10", "f11", "f12",
];
const OTHER_NAMED_KEYS: [&str; 6] = ["delete", "forwarddelete", "return", "escape", "space", "tab"];

/// Converts a GPUI key name (`Keystroke::key`) to SwiftUI's name for the same key.
pub fn swift_key_from_gpui(key: &str) -> String {
    match key {
        "backspace" => "delete".to_string(),
        "delete" => "forwarddelete".to_string(),
        "enter" => "return".to_string(),
        other => normalize_key(other),
    }
}

/// Converts a SwiftUI key name to the GPUI key name used in key bindings.
pub fn gpui_key_from_swift(key: &str) -> String {
    match key {
        "delete" => "backspace".to_string(),
        "forwarddelete" => "delete".to_string(),
        "return" => "enter".to_string(),
        other => other.to_string(),
    }
}

/// SwiftUI `KeyboardShortcutChord(key:)`: control characters become names, everything else is
/// lowercased.
fn normalize_key(key: &str) -> String {
    match key {
        "\r" | "\u{3}" => "return".to_string(),
        "\u{7f}" | "\u{8}" => "delete".to_string(),
        "\u{f728}" => "forwarddelete".to_string(),
        "\u{1b}" | "esc" => "escape".to_string(),
        " " => "space".to_string(),
        "\t" | "\u{19}" => "tab".to_string(),
        other => other.to_lowercase(),
    }
}

/// One key plus canonical modifiers, serialized exactly like SwiftUI's `KeyboardShortcutChord`
/// (`{"key": "s", "modifiers": 1}`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct KeyChord {
    pub key: String,
    pub modifiers: KeyMods,
}

impl KeyChord {
    /// A chord from a SwiftUI key name (or typed character) and modifiers.
    pub fn new(key: &str, modifiers: KeyMods) -> Self {
        KeyChord {
            key: normalize_key(key),
            modifiers,
        }
    }

    pub fn bare(key: &str) -> Self {
        Self::new(key, KeyMods::NONE)
    }

    /// The chord of a GPUI keystroke, with platform-canonical modifiers.
    pub fn from_keystroke(ks: &gpui::Keystroke) -> Self {
        Self::from_keystroke_for(KeyOs::current(), ks)
    }

    pub fn from_keystroke_for(os: KeyOs, ks: &gpui::Keystroke) -> Self {
        KeyChord {
            key: swift_key_from_gpui(&ks.key),
            modifiers: canonical_modifiers_for(os, &ks.modifiers),
        }
    }

    /// Files and stored data bypass the initializer; normalize as a key press would.
    pub fn normalized_from_storage(&self) -> Self {
        KeyChord {
            key: normalize_key(&self.key),
            modifiers: KeyMods::from_bits(self.modifiers.bits() as i64),
        }
    }

    pub fn is_function_key(&self) -> bool {
        FUNCTION_KEYS.contains(&self.key.as_str())
    }

    pub fn is_navigation_key(&self) -> bool {
        NAVIGATION_KEYS.contains(&self.key.as_str())
    }

    pub fn is_named_key(&self) -> bool {
        self.is_function_key()
            || self.is_navigation_key()
            || OTHER_NAMED_KEYS.contains(&self.key.as_str())
    }

    /// A single typed character, such as "k", "1", "ø" or ",".
    pub fn is_character_key(&self) -> bool {
        let mut chars = self.key.chars();
        match (chars.next(), chars.next()) {
            (Some(c), None) => {
                !c.is_whitespace() && !c.is_control() && !('\u{F700}'..='\u{F8FF}').contains(&c)
            }
            _ => false,
        }
    }

    /// Whether the chord's key is a single letter (Unicode letters included).
    pub fn is_letter(&self) -> bool {
        self.is_character_key() && self.key.chars().all(char::is_alphabetic)
    }

    /// macOS menus compare key equivalents with the typed character, so Shift with a digit or
    /// punctuation never matches a menu item.
    pub fn menu_can_match(&self) -> bool {
        !(self.modifiers.shift() && self.is_character_key() && self.key.to_uppercase() == self.key)
    }

    /// SwiftUI's `keyLabel`.
    pub fn mac_key_label(&self) -> String {
        match self.key.as_str() {
            "return" => "↩".into(),
            "delete" => "⌫".into(),
            "forwarddelete" => "⌦".into(),
            "escape" => "⎋".into(),
            "space" => tr!("Space").into(),
            "tab" => "⇥".into(),
            "left" => "←".into(),
            "right" => "→".into(),
            "up" => "↑".into(),
            "down" => "↓".into(),
            "home" => "↖".into(),
            "end" => "↘".into(),
            "pageup" => "⇞".into(),
            "pagedown" => "⇟".into(),
            other => other.to_uppercase(),
        }
    }

    fn other_key_label(&self) -> String {
        match self.key.as_str() {
            "return" => "Enter".into(),
            "delete" => "Backspace".into(),
            "forwarddelete" => "Delete".into(),
            "escape" => "Esc".into(),
            "space" => tr!("Space").into(),
            "tab" => "Tab".into(),
            "left" => "←".into(),
            "right" => "→".into(),
            "up" => "↑".into(),
            "down" => "↓".into(),
            "home" => "Home".into(),
            "end" => "End".into(),
            "pageup" => "PgUp".into(),
            "pagedown" => "PgDn".into(),
            other => other.to_uppercase(),
        }
    }

    /// The chord as this platform's users read it: `⌃⌥⇧⌘K` on macOS, `Ctrl+Alt+Shift+K`
    /// elsewhere.
    pub fn display_name(&self) -> String {
        self.display_name_for(KeyOs::current())
    }

    pub fn display_name_for(&self, os: KeyOs) -> String {
        match os {
            KeyOs::Mac => format!("{}{}", self.modifiers.mac_symbols(), self.mac_key_label()),
            KeyOs::Other => {
                let mut parts: Vec<&str> = Vec::new();
                if self.modifiers.command() {
                    parts.push("Ctrl");
                }
                if self.modifiers.option() {
                    parts.push("Alt");
                }
                if self.modifiers.shift() {
                    parts.push("Shift");
                }
                if self.modifiers.control() {
                    parts.push(if cfg!(target_os = "windows") { "Win" } else { "Super" });
                }
                let key = self.other_key_label();
                if parts.is_empty() {
                    key
                } else {
                    format!("{}+{}", parts.join("+"), key)
                }
            }
        }
    }

    /// The GPUI keystroke source (`"cmd-shift-s"`) that a key binding for this chord uses on
    /// `os`. `None` when GPUI cannot express the key.
    pub fn gpui_keystroke_for(&self, os: KeyOs) -> Option<String> {
        if self.key.is_empty() || self.key.chars().any(char::is_whitespace) {
            return None;
        }
        let m = self.modifiers;
        let mut parts: Vec<&str> = Vec::new();
        match os {
            KeyOs::Mac => {
                if m.control() {
                    parts.push("ctrl");
                }
                if m.option() {
                    parts.push("alt");
                }
                if m.shift() {
                    parts.push("shift");
                }
                if m.command() {
                    parts.push("cmd");
                }
            }
            KeyOs::Other => {
                if m.command() {
                    parts.push("ctrl");
                }
                if m.option() {
                    parts.push("alt");
                }
                if m.shift() {
                    parts.push("shift");
                }
                if m.control() {
                    parts.push("super");
                }
            }
        }
        let key = gpui_key_from_swift(&self.key);
        let mut source = parts.join("-");
        if !source.is_empty() {
            source.push('-');
        }
        source.push_str(&key);
        Some(source)
    }

    /// Parses a compact spec such as `"cmd-shift-s"`, `"ctrl-opt-delete"` or `"x"` (SwiftUI
    /// key names, canonical modifier names). Used for built-in tables and tests.
    pub fn parse(spec: &str) -> Option<KeyChord> {
        let spec = spec.trim();
        if spec.is_empty() {
            return None;
        }
        // The key itself may be "-", so split off modifiers from the left.
        let mut mods = KeyMods::NONE;
        let mut rest = spec;
        loop {
            let Some((head, tail)) = rest.split_once('-') else {
                break;
            };
            if tail.is_empty() {
                break;
            }
            let m = match head.to_ascii_lowercase().as_str() {
                "cmd" | "command" => KeyMods::COMMAND,
                "opt" | "option" | "alt" => KeyMods::OPTION,
                "ctrl" | "control" => KeyMods::CONTROL,
                "shift" => KeyMods::SHIFT,
                _ => break,
            };
            mods = mods | m;
            rest = tail;
        }
        Some(KeyChord::new(rest, mods))
    }
}

impl std::fmt::Display for KeyChord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.display_name())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mods(control: bool, alt: bool, shift: bool, platform: bool) -> gpui::Modifiers {
        gpui::Modifiers {
            control,
            alt,
            shift,
            platform,
            function: false,
        }
    }

    #[test]
    fn mac_never_folds_control_into_command() {
        let ctrl = mods(true, false, false, false);
        assert_eq!(canonical_modifiers_for(KeyOs::Mac, &ctrl), KeyMods::CONTROL);
        let cmd = mods(false, false, false, true);
        assert_eq!(canonical_modifiers_for(KeyOs::Mac, &cmd), KeyMods::COMMAND);
        let ctrl_cmd = mods(true, false, false, true);
        assert_eq!(
            canonical_modifiers_for(KeyOs::Mac, &ctrl_cmd),
            KeyMods::COMMAND | KeyMods::CONTROL
        );
        let all = mods(true, true, true, true);
        assert_eq!(canonical_modifiers_for(KeyOs::Mac, &all).bits(), 0b1111);
    }

    #[test]
    fn linux_and_windows_map_ctrl_to_command_and_super_to_control() {
        let ctrl = mods(true, false, false, false);
        assert_eq!(canonical_modifiers_for(KeyOs::Other, &ctrl), KeyMods::COMMAND);
        let sup = mods(false, false, false, true);
        assert_eq!(canonical_modifiers_for(KeyOs::Other, &sup), KeyMods::CONTROL);
        let alt_shift = mods(false, true, true, false);
        assert_eq!(
            canonical_modifiers_for(KeyOs::Other, &alt_shift),
            KeyMods::OPTION | KeyMods::SHIFT
        );
    }

    #[test]
    fn gpui_key_names_map_to_swiftui_names() {
        let ks = gpui::Keystroke::parse("cmd-backspace").unwrap();
        let chord = KeyChord::from_keystroke_for(KeyOs::Mac, &ks);
        assert_eq!(chord, KeyChord::new("delete", KeyMods::COMMAND));
        let ks = gpui::Keystroke::parse("delete").unwrap();
        assert_eq!(KeyChord::from_keystroke_for(KeyOs::Mac, &ks).key, "forwarddelete");
        let ks = gpui::Keystroke::parse("ctrl-enter").unwrap();
        assert_eq!(
            KeyChord::from_keystroke_for(KeyOs::Mac, &ks),
            KeyChord::new("return", KeyMods::CONTROL)
        );
        // Linux: Ctrl+W is canonical ⌘W.
        let ks = gpui::Keystroke::parse("ctrl-w").unwrap();
        assert_eq!(
            KeyChord::from_keystroke_for(KeyOs::Other, &ks),
            KeyChord::new("w", KeyMods::COMMAND)
        );
    }

    #[test]
    fn chords_serialize_like_swiftui() {
        let chord = KeyChord::new("S", KeyMods::COMMAND | KeyMods::SHIFT);
        assert_eq!(chord.key, "s");
        let json = serde_json::to_string(&chord).unwrap();
        assert_eq!(json, r#"{"key":"s","modifiers":9}"#);
        let back: KeyChord = serde_json::from_str(r#"{"key":"delete","modifiers":6}"#).unwrap();
        assert_eq!(back, KeyChord::new("delete", KeyMods::CONTROL | KeyMods::OPTION));
        // Unknown bits are dropped like SwiftUI's `normalizedFromStorage`.
        let odd: KeyChord = serde_json::from_str(r#"{"key":"K","modifiers":65537}"#).unwrap();
        assert_eq!(odd.normalized_from_storage(), KeyChord::new("k", KeyMods::COMMAND));
    }

    #[test]
    fn display_names_follow_platform_conventions() {
        let chord = KeyChord::parse("ctrl-opt-delete").unwrap();
        assert_eq!(chord.display_name_for(KeyOs::Mac), "⌃⌥⌫");
        let chord = KeyChord::parse("cmd-shift-w").unwrap();
        assert_eq!(chord.display_name_for(KeyOs::Mac), "⇧⌘W");
        assert_eq!(chord.display_name_for(KeyOs::Other), "Ctrl+Shift+W");
        assert_eq!(KeyChord::bare("x").display_name_for(KeyOs::Other), "X");
    }

    #[test]
    fn gpui_keystroke_sources_round_trip() {
        let chord = KeyChord::parse("cmd-shift-s").unwrap();
        assert_eq!(chord.gpui_keystroke_for(KeyOs::Mac).as_deref(), Some("shift-cmd-s"));
        assert_eq!(chord.gpui_keystroke_for(KeyOs::Other).as_deref(), Some("ctrl-shift-s"));
        let ctrl1 = KeyChord::parse("ctrl-1").unwrap();
        assert_eq!(ctrl1.gpui_keystroke_for(KeyOs::Other).as_deref(), Some("super-1"));
        let minus = KeyChord::parse("cmd--").unwrap();
        assert_eq!(minus, KeyChord::new("-", KeyMods::COMMAND));
        for os in [KeyOs::Mac, KeyOs::Other] {
            for spec in ["cmd-shift-s", "ctrl-opt-delete", "cmd-forwarddelete", "opt-v", "ctrl-return", "cmd--"] {
                let chord = KeyChord::parse(spec).unwrap();
                let source = chord.gpui_keystroke_for(os).unwrap();
                let gpui_os = match os {
                    KeyOs::Mac => gpui::OperatingSystem::Mac,
                    KeyOs::Other => gpui::OperatingSystem::Linux,
                };
                let ks = gpui::Keystroke::parse_with_os(&source, gpui_os).unwrap();
                assert_eq!(KeyChord::from_keystroke_for(os, &ks), chord, "{spec} on {os:?}");
            }
        }
    }

    #[test]
    fn menu_matching_rules() {
        assert!(KeyChord::parse("cmd-shift-r").unwrap().menu_can_match());
        assert!(!KeyChord::parse("cmd-shift-1").unwrap().menu_can_match());
        assert!(KeyChord::bare("ø").is_letter());
        assert!(!KeyChord::bare("1").is_letter());
        assert!(KeyChord::bare("f5").is_function_key());
    }
}
