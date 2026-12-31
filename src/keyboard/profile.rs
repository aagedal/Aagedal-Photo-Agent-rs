//! Shortcut profiles: SwiftUI's `KeyboardShortcutProfile`, presets, reserved chords and
//! validation (`Models/KeyboardShortcutProfile.swift`), ported rule for rule.
//!
//! Platform differences are explicit: functions whose result depends on the platform take a
//! [`KeyOs`], so tests cover macOS and Linux / Windows on any host.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::chord::{KeyChord, KeyMods, KeyOs, NAVIGATION_KEYS};
use super::command::{Command, CullingAction, chord};
use crate::l10n::tr;

/// Each command has a shortcut and an alternate.
pub const SLOT_COUNT: usize = 2;

/// A command's stored shortcuts by command id (SwiftUI `savedForm`).
pub type SavedForm = BTreeMap<String, Vec<KeyChord>>;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Binding {
    pub command: Command,
    pub chord: KeyChord,
}

impl Binding {
    pub fn new(command: Command, chord: KeyChord) -> Self {
        Self { command, chord }
    }
}

/// Two commands sharing one chord; neither runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    pub chord: KeyChord,
    pub commands: Vec<Command>,
}

/// Every command's shortcuts, up to two each and in order. The first menu-safe one is the
/// key the menu shows; key handling accepts any of them. A command's shortcuts stay compact,
/// so clearing the first promotes the second.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    pub bindings: Vec<Binding>,
}

impl Profile {
    pub fn new(name: impl Into<String>, bindings: Vec<Binding>) -> Self {
        Self {
            name: name.into(),
            bindings,
        }
    }

    /// The command a chord runs; `None` when no command or more than one has it.
    pub fn command_for(&self, chord: &KeyChord) -> Option<Command> {
        let mut found: Option<Command> = None;
        for b in self.bindings.iter().filter(|b| b.chord == *chord) {
            match found {
                None => found = Some(b.command),
                Some(c) if c == b.command => {}
                Some(_) => return None,
            }
        }
        found
    }

    pub fn chord_for(&self, command: Command) -> Option<&KeyChord> {
        self.bindings.iter().find(|b| b.command == command).map(|b| &b.chord)
    }

    pub fn chords_for(&self, command: Command) -> Vec<KeyChord> {
        self.bindings
            .iter()
            .filter(|b| b.command == command)
            .map(|b| b.chord.clone())
            .collect()
    }

    pub fn chord_in_slot(&self, command: Command, slot: usize) -> Option<KeyChord> {
        self.chords_for(command).into_iter().nth(slot)
    }

    /// The command that runs a chord, and which of that command's shortcuts it is.
    pub fn assignment(&self, chord: &KeyChord) -> Option<(Command, usize)> {
        let command = self.bindings.iter().find(|b| b.chord == *chord)?.command;
        let slot = self.chords_for(command).iter().position(|c| c == chord)?;
        Some((command, slot))
    }

    /// The command each chord runs. A chord that two commands share is left out.
    pub fn commands_by_chord(&self) -> HashMap<KeyChord, Command> {
        let mut result: HashMap<KeyChord, Command> = HashMap::new();
        let mut shared: HashSet<KeyChord> = HashSet::new();
        for b in &self.bindings {
            if let Some(existing) = result.get(&b.chord)
                && *existing != b.command
            {
                shared.insert(b.chord.clone());
            }
            result.insert(b.chord.clone(), b.command);
        }
        for chord in shared {
            result.remove(&chord);
        }
        result
    }

    pub fn conflicts(&self) -> Vec<Conflict> {
        let mut grouped: BTreeMap<KeyChord, Vec<Command>> = BTreeMap::new();
        for b in &self.bindings {
            let list = grouped.entry(b.chord.clone()).or_default();
            if !list.contains(&b.command) {
                list.push(b.command);
            }
        }
        let mut out: Vec<Conflict> = grouped
            .into_iter()
            .filter(|(_, cmds)| cmds.len() > 1)
            .map(|(chord, mut commands)| {
                commands.sort_by_key(|c| c.id());
                Conflict { chord, commands }
            })
            .collect();
        out.sort_by(|a, b| {
            a.chord
                .display_name_for(KeyOs::Mac)
                .cmp(&b.chord.display_name_for(KeyOs::Mac))
                .then_with(|| {
                    let ak: String = a.commands.iter().map(|c| c.id()).collect();
                    let bk: String = b.commands.iter().map(|c| c.id()).collect();
                    ak.cmp(&bk)
                })
        });
        out
    }

    /// The other command (or this command's other slot) that already uses `chord`.
    pub fn conflict(&self, chord: &KeyChord, command: Command, slot: usize) -> Option<Command> {
        let (found, found_slot) = self.assignment(chord)?;
        let target = slot.min(self.chords_for(command).len());
        if found == command && found_slot == target {
            None
        } else {
            Some(found)
        }
    }

    /// Why `chord` cannot be the command's shortcut in `slot`, including conflicts.
    pub fn validation_error(
        &self,
        chord: &KeyChord,
        command: Command,
        slot: usize,
        os: KeyOs,
    ) -> Option<String> {
        if slot >= SLOT_COUNT {
            return Some(tr!("Each command has a shortcut and an alternate.").to_string());
        }
        if let Some(error) = validation_error(chord, command, os) {
            return Some(error);
        }
        if let Some(other) = self.conflict(chord, command, slot) {
            return Some(if other == command {
                tr!("Already this command’s other shortcut.").to_string()
            } else {
                tr!("Already assigned to %@.", other.title())
            });
        }
        None
    }

    /// Sets one shortcut without validation. `None` clears the slot, and a slot past the
    /// command's last shortcut adds one.
    pub fn set(&mut self, chord: Option<KeyChord>, command: Command, slot: usize) {
        let mut list = self.chords_for(command);
        if slot < list.len() {
            match chord {
                Some(c) => list[slot] = c,
                None => {
                    list.remove(slot);
                }
            }
        } else if let Some(c) = chord {
            list.push(c);
        }
        // Keep a command's bindings together where they were, so profiles stay readable.
        let position = self
            .bindings
            .iter()
            .position(|b| b.command == command)
            .unwrap_or(self.bindings.len());
        self.bindings.retain(|b| b.command != command);
        let at = position.min(self.bindings.len());
        let new: Vec<Binding> = list
            .into_iter()
            .take(SLOT_COUNT)
            .map(|c| Binding::new(command, c))
            .collect();
        self.bindings.splice(at..at, new);
    }

    /// Removes a shortcut from whichever command has it.
    pub fn unassign(&mut self, chord: &KeyChord) {
        if let Some((command, slot)) = self.assignment(chord) {
            self.set(None, command, slot);
        }
    }

    /// Every command's shortcuts by command id, unbound commands included (SwiftUI
    /// `savedForm`, plus the Rust-only commands).
    pub fn saved_form(&self) -> SavedForm {
        let mut saved: SavedForm = Command::ALL
            .iter()
            .map(|c| (c.id().to_string(), Vec::new()))
            .collect();
        for b in &self.bindings {
            saved.entry(b.command.id().to_string()).or_default().push(b.chord.clone());
        }
        saved
    }

    /// What is stored: every SwiftUI command (as SwiftUI writes it), and Rust-only commands
    /// only where they differ from their defaults. A profile without Rust-only changes is
    /// stored exactly as SwiftUI would store it.
    pub fn storage_form(&self, os: KeyOs) -> SavedForm {
        let mut saved = self.saved_form();
        saved.retain(|id, chords| match Command::from_id(id) {
            Some(c) if !c.is_swift() => *chords != c.default_chords(os),
            _ => true,
        });
        saved
    }

    /// Rebuilds a profile from saved choices. Commands absent from `saved` (such as ones added
    /// since it was written) take their `defaults` unless a saved choice already uses them;
    /// saved shortcuts that are invalid, surplus or already in use are left out and counted.
    pub fn restoring(saved: &SavedForm, name: &str, defaults: &Profile, os: KeyOs) -> (Profile, usize) {
        let mut profile = Profile::new(name, Vec::new());
        let mut rejected = 0;
        for &command in Command::ALL {
            for stored in saved.get(command.id()).map(Vec::as_slice).unwrap_or(&[]) {
                let chord = stored.normalized_from_storage();
                let slot = profile.chords_for(command).len();
                if slot < SLOT_COUNT && profile.validation_error(&chord, command, slot, os).is_none() {
                    profile.set(Some(chord), command, slot);
                } else {
                    rejected += 1;
                }
            }
        }
        // New or changed defaults must not erase a custom map: a command whose default is
        // already in use stays unbound.
        for &command in Command::ALL {
            if saved.contains_key(command.id()) {
                continue;
            }
            for chord in defaults.chords_for(command) {
                if profile.assignment(&chord).is_none() {
                    let slot = profile.chords_for(command).len();
                    profile.set(Some(chord), command, slot);
                }
            }
        }
        (profile, rejected)
    }

    /// The chord a menu item shows for a culling action: the first unambiguous Command chord
    /// with a single-character key (bare culling keys stay with the focus-aware router).
    pub fn menu_chord_for_culling(&self, action: CullingAction) -> Option<KeyChord> {
        self.bindings
            .iter()
            .find(|b| {
                b.command.culling_action() == Some(action)
                    && b.chord.modifiers.command()
                    && b.chord.key.chars().count() == 1
                    && self.command_for(&b.chord) == Some(b.command)
            })
            .map(|b| b.chord.clone())
    }

    /// The chord a menu item shows for an app command: the first unambiguous chord with a
    /// modifier or an F-key. On Linux and Windows, chords without Super (canonical ⌃) win,
    /// since the desktop owns Super chords.
    pub fn menu_chord(&self, command: Command, os: KeyOs) -> Option<KeyChord> {
        if command.is_culling() {
            return None;
        }
        let candidates: Vec<&KeyChord> = self
            .bindings
            .iter()
            .filter(|b| {
                b.command == command
                    && (!b.chord.modifiers.is_empty() || b.chord.is_function_key())
                    && self.command_for(&b.chord) == Some(command)
            })
            .map(|b| &b.chord)
            .collect();
        if os == KeyOs::Other
            && let Some(c) = candidates.iter().find(|c| !c.modifiers.control())
        {
            return Some((*c).clone());
        }
        candidates.first().map(|c| (*c).clone())
    }

    /// The chord to show next to a command anywhere in the UI (menus, hints, tooltips).
    pub fn display_chord(&self, command: Command, os: KeyOs) -> Option<KeyChord> {
        if command.is_culling() {
            return self.chord_for(command).cloned();
        }
        self.menu_chord(command, os).or_else(|| self.chord_for(command).cloned())
    }

    /// SwiftUI `hasDevelopForwardDeleteFallback`: in Develop, ⌦ with the modifiers of Remove
    /// Layer's ⌫ chord also removes the layer, unless that ⌦ chord is bound to something.
    pub fn has_develop_forward_delete_fallback(&self, chord: &KeyChord) -> bool {
        chord.key == "forwarddelete"
            && !self.bindings.iter().any(|b| b.chord == *chord)
            && self.command_for(&KeyChord::new("delete", chord.modifiers))
                == Some(Command::RemoveOrResetSelectedEditLayer)
    }
}

/// The culling router (SwiftUI `KeyboardShortcutRouter`): only while no text editor or IME
/// owns input, never on key repeat, and only for character or F-keys.
pub fn route_culling(
    profile: &Profile,
    chord: &KeyChord,
    text_owns_input: bool,
    is_repeat: bool,
) -> Option<CullingAction> {
    if text_owns_input || is_repeat {
        return None;
    }
    if chord.key.chars().count() != 1 && !chord.is_function_key() {
        return None;
    }
    profile.command_for(chord)?.culling_action()
}

// MARK: - Presets

/// The built-in presets (SwiftUI `KeyboardShortcutPreset`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Preset {
    PhotoAgent,
    PhotoMechanicLike,
    BridgeLike,
}

impl Preset {
    pub const ALL: [Preset; 3] = [Preset::PhotoAgent, Preset::PhotoMechanicLike, Preset::BridgeLike];

    /// The raw value SwiftUI's schema 1/2 documents stored.
    pub fn raw_value(self) -> &'static str {
        match self {
            Preset::PhotoAgent => "photoAgent",
            Preset::PhotoMechanicLike => "photoMechanicLike",
            Preset::BridgeLike => "bridgeLike",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Preset::PhotoAgent => "Photo Agent",
            Preset::PhotoMechanicLike => "Photo Mechanic-like",
            Preset::BridgeLike => "Bridge-like",
        }
    }

    /// The name shown in the UI (SwiftUI `localizedTitle`). [`Self::display_name`] stays
    /// English because presets are saved and looked up by that exact name.
    pub fn localized_title(self) -> &'static str {
        match self {
            Preset::PhotoAgent => "Photo Agent",
            Preset::PhotoMechanicLike => tr!("Photo Mechanic-like"),
            Preset::BridgeLike => tr!("Bridge-like"),
        }
    }

    /// The UI name for a saved preset name; user presets show as named.
    pub fn localized_title_for_name(name: &str) -> &str {
        Preset::named(name).map_or(name, |p| p.localized_title())
    }

    pub fn named(name: &str) -> Option<Preset> {
        Preset::ALL.into_iter().find(|p| p.display_name() == name)
    }

    pub fn from_raw_value(raw: &str) -> Option<Preset> {
        Preset::ALL.into_iter().find(|p| p.raw_value() == raw)
    }

    /// The preset's profile on `os`: culling keys, then every app command's defaults.
    pub fn profile(self, os: KeyOs) -> Profile {
        let mut bindings = match self {
            Preset::PhotoAgent => photo_agent_bindings(),
            Preset::PhotoMechanicLike => photo_mechanic_like_bindings(),
            Preset::BridgeLike => bridge_like_bindings(),
        };
        bindings.extend(application_bindings(os));
        Profile::new(self.display_name(), bindings)
    }
}

/// Every app command's default shortcuts, in command order (SwiftUI `applicationBindings`
/// plus the Rust-only commands).
pub fn application_bindings(os: KeyOs) -> Vec<Binding> {
    Command::ALL
        .iter()
        .flat_map(|&c| c.default_chords(os).into_iter().map(move |ch| Binding::new(c, ch)))
        .collect()
}

/// Ratings on bare 0–5, labels on bare 6–9 and X, and every label on ⌘0–⌘8 in the menu.
/// Each command has at most two keys, the bare one first.
fn photo_agent_bindings() -> Vec<Binding> {
    let mut bindings: Vec<Binding> = Command::RATINGS
        .iter()
        .enumerate()
        .map(|(i, &c)| Binding::new(c, KeyChord::bare(&i.to_string())))
        .collect();
    let bare = |c: Command| match c {
        Command::LabelRed => Some("6"),
        Command::LabelYellow => Some("7"),
        Command::LabelGreen => Some("8"),
        Command::LabelBlue => Some("9"),
        Command::LabelTrash => Some("x"),
        _ => None,
    };
    for (i, &c) in Command::LABELS.iter().enumerate() {
        if let Some(k) = bare(c) {
            bindings.push(Binding::new(c, KeyChord::bare(k)));
        }
        bindings.push(Binding::new(c, KeyChord::new(&i.to_string(), KeyMods::COMMAND)));
    }
    bindings
}

fn photo_mechanic_like_bindings() -> Vec<Binding> {
    let mut bindings: Vec<Binding> = Command::RATINGS
        .iter()
        .enumerate()
        .map(|(i, &c)| Binding::new(c, KeyChord::bare(&i.to_string())))
        .collect();
    bindings.extend(
        Command::LABELS
            .iter()
            .enumerate()
            .map(|(i, &c)| Binding::new(c, KeyChord::new(&i.to_string(), KeyMods::COMMAND))),
    );
    bindings
}

fn bridge_like_bindings() -> Vec<Binding> {
    let mut bindings: Vec<Binding> = Command::RATINGS
        .iter()
        .enumerate()
        .map(|(i, &c)| Binding::new(c, KeyChord::new(&i.to_string(), KeyMods::COMMAND)))
        .collect();
    bindings.extend(Command::LABELS.iter().enumerate().map(|(i, &c)| {
        Binding::new(c, KeyChord::new(&i.to_string(), KeyMods::COMMAND | KeyMods::OPTION))
    }));
    bindings
}

/// Chords the built-in presets ship with. They stay assignable to their own command even when
/// they predate the editor's rules (⌥V for Variable Reference, Rust's single-key commands).
fn is_builtin_binding(command: Command, chord: &KeyChord, os: KeyOs) -> bool {
    if command.is_culling() {
        return Preset::ALL.iter().any(|p| {
            p.profile(os)
                .bindings
                .iter()
                .any(|b| b.command == command && b.chord == *chord)
        });
    }
    command.default_chords(os).contains(chord)
}

// MARK: - Reserved chords and validation

/// Single-letter gestures that Develop, Full Screen and Comparison handle before any profile
/// lookup, as (key, short title, explanation).
pub const WORKSPACE_GESTURES: [(&str, &str, &str); 9] = [
    ("c", "Crop / Compare", "Develop toggles crop; Full Screen opens Comparison"),
    ("j", "Radial Mask", "Develop adds a radial mask"),
    ("b", "Brush", "Develop toggles the brush tool"),
    ("z", "Zoom", "Develop and Full Screen toggle zoom"),
    ("m", "Before / After", "Develop shows the original while held"),
    ("d", "Disable Edits", "Develop and Full Screen hide adjustments while held"),
    ("h", "Hide UI", "Full Screen hides the interface"),
    ("f", "Faces", "Full Screen shows face rectangles"),
    ("e", "Edits", "Full Screen toggles edit rendering"),
];

/// Modifier gestures listed beside [`WORKSPACE_GESTURES`] (SwiftUI `workspaceGestureSections`),
/// as (keys, short title, explanation). ⌘D (hold) is hidden once the profile gives ⌘D to a
/// command other than Duplicate, which then wins in Develop too.
pub fn modifier_gestures(profile: &Profile, os: KeyOs) -> Vec<(String, &'static str, &'static str)> {
    let mut out = Vec::new();
    let cmd_d = KeyChord::new("d", KeyMods::COMMAND);
    if matches!(profile.command_for(&cmd_d), None | Some(Command::DuplicateSelected)) {
        out.push((
            tr!("%@ (hold)", cmd_d.display_name_for(os)),
            tr!("Mute Layer"),
            tr!("Develop mutes the selected mask, or the global adjustments, while held"),
        ));
    }
    out.push((
        KeyChord::new("s", KeyMods::OPTION).display_name_for(os),
        tr!("Scaling Filter"),
        tr!("Full Screen toggles nearest-neighbour and bilinear scaling"),
    ));
    out
}

/// Why no command may use this chord, as (short title, explanation).
pub fn reservation_entry(chord: &KeyChord, os: KeyOs) -> Option<(&'static str, String)> {
    let m = chord.modifiers;
    let key = chord.key.as_str();
    let without_shift = m.without(KeyMods::SHIFT);
    let mac = os == KeyOs::Mac;
    let r = |title: &'static str, detail: &str| Some((title, detail.to_string()));
    match key {
        "return" => {
            return r(
                tr!("Return"),
                tr!("Reserved for text entry, opening files in the default app and Caption advance shortcuts"),
            );
        }
        "space" => {
            return if without_shift.is_empty() {
                r(tr!("Full Screen / Pan"), tr!("Reserved for Full Screen and the Develop hand tool"))
            } else if mac {
                r(tr!("Input / Spotlight"), tr!("Reserved for macOS input sources and Spotlight"))
            } else {
                r(tr!("Input"), tr!("Reserved for input sources and the system launcher"))
            };
        }
        "tab" => return r(tr!("Focus"), tr!("Reserved for keyboard focus, app switching and Comparison")),
        "escape" => return r(tr!("Cancel"), tr!("Reserved for cancelling and leaving workspaces")),
        _ if NAVIGATION_KEYS.contains(&key) => {
            if without_shift.is_empty() {
                return r(tr!("Navigate"), tr!("Reserved for moving and extending the selection"));
            }
            if without_shift == KeyMods::CONTROL {
                return if mac {
                    r(tr!("Spaces"), tr!("Reserved for macOS Spaces and Mission Control"))
                } else {
                    r(tr!("Windows"), tr!("Reserved for desktop window management"))
                };
            }
            if !without_shift.control() && without_shift.count() == 1 {
                return r(tr!("Text Navigation"), tr!("Reserved for moving the insertion point in text"));
            }
        }
        "delete" | "forwarddelete" => {
            if without_shift.is_empty() || m == KeyMods::OPTION {
                return r(tr!("Delete"), tr!("Reserved for deleting text and the focused Comparison photo"));
            }
            if !mac && m == KeyMods::COMMAND | KeyMods::OPTION {
                return r(tr!("System"), tr!("Reserved for the desktop session"));
            }
        }
        "f1" | "f2" | "f3" | "f4" | "f5" | "f6" | "f7" | "f8" if mac => {
            if m == KeyMods::CONTROL {
                return r(
                    tr!("Keyboard Navigation"),
                    tr!("Reserved for macOS keyboard navigation, such as ⌃F2 for the menu bar"),
                );
            }
            if key == "f5" && (m == KeyMods::COMMAND || m == KeyMods::COMMAND | KeyMods::OPTION) {
                return r(tr!("VoiceOver"), tr!("Reserved for VoiceOver and Accessibility Shortcuts"));
            }
        }
        "f11" if m.is_empty() => {
            return if mac {
                r(tr!("Show Desktop"), tr!("Reserved for macOS Show Desktop"))
            } else {
                r(tr!("Full Screen"), tr!("Reserved for the desktop's full screen toggle"))
            };
        }
        _ => {}
    }
    if !mac && chord.is_function_key() {
        if key == "f4" && m == KeyMods::OPTION {
            return r(tr!("Close Window"), tr!("Reserved for closing windows"));
        }
        if m == KeyMods::COMMAND | KeyMods::OPTION {
            return r(tr!("Consoles"), tr!("Reserved for switching virtual consoles"));
        }
    }
    if m.command() {
        if key == "q" {
            return r(tr!("Quit"), tr!("Reserved for Quit and macOS session controls"));
        }
        if m == KeyMods::COMMAND {
            let title = match key {
                "a" => Some(tr!("Select All")),
                "c" => Some(tr!("Copy")),
                "x" => Some(tr!("Cut")),
                "v" => Some(tr!("Paste")),
                "z" => Some(tr!("Undo")),
                "w" => Some(tr!("Close")),
                "h" => Some(tr!("Hide")),
                "m" => Some(tr!("Minimize")),
                "f" => Some(tr!("Full Screen")),
                "," => Some(tr!("Settings")),
                "`" => Some(tr!("Next Window")),
                _ => None,
            };
            if let Some(title) = title {
                return r(title, tr!("Reserved for text editing, window controls or full screen"));
            }
        }
        if m == KeyMods::COMMAND | KeyMods::SHIFT {
            if key == "z" {
                return r(tr!("Redo"), tr!("Reserved for Redo"));
            }
            if key == "v" {
                return r(tr!("Paste + Crop"), tr!("Reserved for Develop paste with crop"));
            }
            if mac && ["3", "4", "5"].contains(&key) {
                return r(tr!("Screenshot"), tr!("Reserved for macOS screenshots"));
            }
        }
        // Help is ⌘? on every layout: Shift-/ on U.S. keyboards, Shift-+ on Norwegian ones.
        if key == "?" || (["/", "+"].contains(&key) && m == KeyMods::COMMAND | KeyMods::SHIFT) {
            return r(tr!("Help"), tr!("Reserved for the Help menu"));
        }
        if m == KeyMods::COMMAND | KeyMods::OPTION {
            if ["w", "h", "m"].contains(&key) {
                return r(tr!("Window"), tr!("Reserved for macOS window controls"));
            }
            if key == "d" {
                return r(tr!("Dock"), tr!("Reserved for showing and hiding the Dock"));
            }
            if key == "k" {
                return r(tr!("Shortcuts"), tr!("Opens the keyboard shortcut editor"));
            }
        }
        if m == KeyMods::COMMAND | KeyMods::CONTROL && ["f", "q"].contains(&key) {
            return r(tr!("System"), tr!("Reserved for macOS full screen and Lock Screen"));
        }
    }
    if without_shift == KeyMods::CONTROL && chord.is_character_key() && chord.key.chars().all(char::is_alphabetic) {
        return if mac {
            r(tr!("Text Editing"), tr!("Reserved for Control-key text editing, such as ⌃A and ⌃E"))
        } else {
            r(tr!("System"), tr!("Reserved for desktop shortcuts on the Super / Windows key"))
        };
    }
    if without_shift.is_empty()
        && let Some((_, title, detail)) = WORKSPACE_GESTURES.iter().find(|(k, _, _)| *k == key)
    {
        return Some((tr(*title), tr!("Reserved for a workspace gesture: %@", tr(*detail))));
    }
    if m == KeyMods::OPTION {
        if key == "s" {
            return r(tr!("Scaling"), tr!("Reserved for Full Screen’s scaling filter"));
        }
        if key == "m" {
            return r(tr!("Embedded / XMP"), tr!("Reserved for switching the embedded and XMP reference"));
        }
    }
    None
}

pub fn reservation(chord: &KeyChord, os: KeyOs) -> Option<String> {
    reservation_entry(chord, os).map(|(_, detail)| detail)
}

pub fn reserved_title(chord: &KeyChord, os: KeyOs) -> Option<&'static str> {
    reservation_entry(chord, os).map(|(title, _)| title)
}

/// Why `chord` cannot run `command`, apart from conflicts with other commands.
pub fn validation_error(chord: &KeyChord, command: Command, os: KeyOs) -> Option<String> {
    // Rust-only commands keep their shipped single keys (such as M or F) even where SwiftUI
    // reserves the key for a workspace gesture: the gesture still wins in its workspace.
    if !command.is_swift() && is_builtin_binding(command, chord, os) {
        return None;
    }
    if let Some(reason) = reservation(chord, os) {
        return Some(reason);
    }
    if is_builtin_binding(command, chord, os) {
        return None;
    }
    if !chord.is_character_key() && !chord.is_named_key() {
        return Some(tr!("Use a letter, digit, punctuation, F1–F12 or a named key.").to_string());
    }
    if chord.is_function_key() {
        return None;
    }
    // The culling routers match the typed character, so named keys never reach them.
    if command.is_culling() && !chord.is_character_key() {
        return Some(tr!("Ratings and labels use a letter, digit, punctuation or F1–F12 key.").to_string());
    }
    // Bare culling keys are focus-aware: the routers skip them while text is being typed.
    if command.is_culling() && chord.is_character_key() && KeyMods::SHIFT.contains(chord.modifiers) {
        return None;
    }
    if !chord.modifiers.command() && !chord.modifiers.control() {
        return Some(if command.is_culling() {
            tr!("Use a key on its own or with Shift, Command or Control. Option alone types special characters.")
                .to_string()
        } else {
            tr!("Include Command or Control so the shortcut never interrupts typing.").to_string()
        });
    }
    None
}

pub fn can_assign(chord: &KeyChord, command: Command, os: KeyOs) -> bool {
    validation_error(chord, command, os).is_none()
}

/// `chord("s", "cmd")` for tests and tables elsewhere in the crate.
#[allow(dead_code)]
pub(crate) fn c(key: &str, mods: &str) -> KeyChord {
    chord(key, mods)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OSES: [KeyOs; 2] = [KeyOs::Mac, KeyOs::Other];

    #[test]
    fn built_in_profiles_are_conflict_free_with_unique_chords() {
        for os in OSES {
            for preset in Preset::ALL {
                let profile = preset.profile(os);
                assert!(!profile.bindings.is_empty());
                assert_eq!(profile.conflicts(), vec![], "{preset:?} on {os:?}");
                let unique: HashSet<_> = profile.bindings.iter().map(|b| &b.chord).collect();
                assert_eq!(unique.len(), profile.bindings.len(), "{preset:?} on {os:?}");
                for &command in Command::ALL {
                    assert!(profile.chords_for(command).len() <= SLOT_COUNT);
                }
                // Every shipped chord passes validation on its own platform.
                for b in &profile.bindings {
                    assert!(
                        can_assign(&b.chord, b.command, os),
                        "{} {} on {os:?}: {:?}",
                        b.command.id(),
                        b.chord,
                        validation_error(&b.chord, b.command, os)
                    );
                }
            }
        }
        let pa = Preset::PhotoAgent.profile(KeyOs::Mac);
        assert_eq!(pa.chords_for(Command::LabelRed), vec![c("6", ""), c("1", "cmd")]);
        assert_eq!(pa.chords_for(Command::LabelTrash), vec![c("x", ""), c("8", "cmd")]);
        assert_eq!(pa.command_for(&c("s", "")), Some(Command::CycleSortField));
    }

    #[test]
    fn every_app_default_is_in_each_preset_and_is_its_menu_chord() {
        for preset in Preset::ALL {
            let profile = preset.profile(KeyOs::Mac);
            for &command in Command::swift() {
                if command.is_culling() {
                    continue;
                }
                assert_eq!(profile.chord_for(command).cloned(), command.swift_default_chord());
                assert_eq!(profile.menu_chord(command, KeyOs::Mac), command.swift_default_chord());
            }
        }
        // On Linux the menu shows the Ctrl+Shift alternate rather than the Super chord.
        let linux = Preset::PhotoAgent.profile(KeyOs::Other);
        assert_eq!(linux.menu_chord(Command::TemplateOne, KeyOs::Other), Some(c("1", "cmd-shift")));
        assert_eq!(
            linux.menu_chord(Command::RemoveOrResetSelectedEditLayer, KeyOs::Other),
            Some(c("delete", "cmd-shift"))
        );
    }

    #[test]
    fn conflicts_are_grouped_and_a_shared_chord_runs_neither() {
        let one = c("1", "");
        let profile = Profile::new(
            "Conflict",
            vec![
                Binding::new(Command::RateTwo, one.clone()),
                Binding::new(Command::RateOne, one.clone()),
                Binding::new(Command::RateTwo, one.clone()),
            ],
        );
        assert_eq!(profile.command_for(&one), None);
        assert_eq!(
            profile.conflicts(),
            vec![Conflict {
                chord: one,
                commands: vec![Command::RateOne, Command::RateTwo]
            }]
        );
        let profile = Profile::new(
            "Test",
            vec![
                Binding::new(Command::RateOne, c("z", "")),
                Binding::new(Command::RateTwo, c("z", "")),
                Binding::new(Command::RateThree, c("y", "")),
            ],
        );
        assert_eq!(profile.commands_by_chord().get(&c("z", "")), None);
        assert_eq!(profile.commands_by_chord().get(&c("y", "")), Some(&Command::RateThree));
    }

    #[test]
    fn culling_router_skips_text_input_repeats_and_menu_chords() {
        let profile = Preset::PhotoAgent.profile(KeyOs::Mac);
        assert_eq!(route_culling(&profile, &c("3", ""), false, false), Some(CullingAction::Rating(3)));
        assert_eq!(route_culling(&profile, &c("3", ""), true, false), None);
        assert_eq!(route_culling(&profile, &c("3", ""), false, true), None);
        assert_eq!(route_culling(&profile, &c("s", "cmd"), false, false), None);
        assert_eq!(profile.command_for(&c("s", "cmd")), Some(Command::RenderSelected));
        assert!(Command::DuplicateSelected.has_develop_context_override(&c("d", "cmd")));
        assert!(!Command::RenderSelected.has_develop_context_override(&c("d", "cmd")));
        assert!(!Command::DuplicateSelected.has_develop_context_override(&c("d", "cmd-shift")));
    }

    #[test]
    fn reserved_chords_cannot_be_assigned() {
        let os = KeyOs::Mac;
        for chord in [
            c("q", "cmd"),
            c("w", "cmd"),
            c("a", "cmd"),
            c("x", "cmd"),
            c("z", "cmd-shift"),
            c("return", "cmd-opt"),
            c("6", ""),
            c("a", "ctrl"),
            c("left", "cmd"),
            c("space", "cmd"),
            c("k", "cmd-opt"),
        ] {
            assert!(validation_error(&chord, Command::RenderSelected, os).is_some(), "{chord}");
        }
        for chord in [c("w", "cmd"), c("x", "cmd"), c("q", "cmd"), c("z", "cmd-shift")] {
            assert!(validation_error(&chord, Command::RateOne, os).is_some());
        }
        assert!(validation_error(&c("delete", "cmd"), Command::RateOne, os).is_some());
        assert!(validation_error(&c("c", ""), Command::RateOne, os).is_some());
        assert!(validation_error(&c("h", "opt"), Command::RateOne, os).is_some());
        assert_eq!(reserved_title(&c("c", ""), os), Some("Crop / Compare"));
        assert_eq!(reserved_title(&c("q", "cmd"), os), Some("Quit"));
        assert!(can_assign(&c("left", "cmd-opt"), Command::SelectNextImage, os));
        assert!(can_assign(&c("f6", ""), Command::RateTwo, os));
        assert!(can_assign(&c("ø", "cmd"), Command::RenderAll, os));
        assert!(can_assign(&c("g", ""), Command::LabelGreen, os));
        // Screenshots are reserved on macOS only, which frees Ctrl+Shift+3 elsewhere.
        assert!(!can_assign(&c("3", "cmd-shift"), Command::TemplateThree, KeyOs::Mac));
        assert!(can_assign(&c("3", "cmd-shift"), Command::TemplateThree, KeyOs::Other));
    }

    #[test]
    fn forward_delete_fallback_follows_the_remove_layer_binding() {
        let os = KeyOs::Mac;
        let mut profile = Preset::PhotoAgent.profile(os);
        let forward = c("forwarddelete", "ctrl-opt");
        assert!(profile.has_develop_forward_delete_fallback(&forward));
        assert_eq!(profile.validation_error(&forward, Command::RenderSelected, 1, os), None);
        profile.set(Some(forward.clone()), Command::RenderSelected, 1);
        assert!(!profile.has_develop_forward_delete_fallback(&forward));
        profile.unassign(&forward);
        assert!(profile.has_develop_forward_delete_fallback(&forward));
        profile.set(None, Command::RemoveOrResetSelectedEditLayer, 0);
        assert!(!profile.has_develop_forward_delete_fallback(&forward));
    }

    #[test]
    fn restoring_keeps_valid_choices_and_fills_new_commands_with_defaults() {
        let os = KeyOs::Mac;
        let base = Preset::PhotoAgent.profile(os);
        let mut saved = base.saved_form();
        // A SwiftUI-written document has no Rust-only commands.
        saved.retain(|id, _| !id.starts_with("rust."));
        saved.insert("renderSelected".into(), vec![c("f", "cmd-ctrl")]);
        saved.insert("labelRed".into(), vec![c("6", ""), c("r", "cmd-ctrl"), c("7", "")]);
        let (profile, rejected) = Profile::restoring(&saved, "Photo Agent", &base, os);
        assert_eq!(rejected, 2); // ⌃⌘F is reserved; a third chord has no slot.
        assert!(profile.chords_for(Command::RenderSelected).is_empty());
        assert_eq!(profile.chords_for(Command::LabelRed), vec![c("6", ""), c("r", "cmd-ctrl")]);
        // Rust-only commands absent from the document get their defaults.
        assert_eq!(profile.chords_for(Command::ZoomIn), vec![c("=", ""), c("=", "cmd")]);
        // A stored chord with unknown modifier bits is normalized like SwiftUI does.
        let mut odd = SavedForm::new();
        odd.insert(
            "renderAll".into(),
            vec![KeyChord { key: "L".into(), modifiers: KeyMods::from_bits(1025) }],
        );
        let (profile, rejected) = Profile::restoring(&odd, "x", &base, os);
        assert_eq!(rejected, 0);
        assert_eq!(profile.chords_for(Command::RenderAll), vec![c("l", "cmd")]);
    }

    #[test]
    fn storage_form_matches_swiftui_until_rust_only_commands_change() {
        let os = KeyOs::Mac;
        let mut profile = Preset::PhotoAgent.profile(os);
        let stored = profile.storage_form(os);
        assert_eq!(stored.len(), 70);
        assert_eq!(stored["advancedExportSelected"], Vec::<KeyChord>::new());
        profile.set(None, Command::ZoomIn, 0);
        let stored = profile.storage_form(os);
        assert_eq!(stored.len(), 71);
        assert_eq!(stored["rust.zoomIn"], vec![c("=", "cmd")]);
    }

    #[test]
    fn set_keeps_bindings_together_and_compact() {
        let mut profile = Preset::PhotoAgent.profile(KeyOs::Mac);
        let first = profile.bindings.iter().position(|b| b.command == Command::LabelRed).unwrap();
        profile.set(Some(c("r", "cmd-ctrl")), Command::LabelRed, 1);
        assert_eq!(profile.bindings[first].command, Command::LabelRed);
        assert_eq!(profile.bindings[first + 1].chord, c("r", "cmd-ctrl"));
        profile.set(None, Command::LabelRed, 0);
        assert_eq!(profile.chords_for(Command::LabelRed), vec![c("r", "cmd-ctrl")]);
        profile.set(Some(c("y", "")), Command::LabelRed, 5);
        assert_eq!(profile.chords_for(Command::LabelRed), vec![c("r", "cmd-ctrl"), c("y", "")]);
        profile.set(Some(c("u", "")), Command::LabelRed, 5);
        assert_eq!(profile.chords_for(Command::LabelRed).len(), 2);
    }
}
