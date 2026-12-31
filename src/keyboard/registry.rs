//! The live keymap plus named presets (SwiftUI `KeyboardShortcutProfileRegistry`), stored in
//! the SwiftUI app's `keyboardShortcutProfile.v1` defaults key with SwiftUI's schema, and
//! `.apkeys` preset files (SwiftUI `KeyboardShortcutUserPreset`).
//!
//! The built-in presets are read-only; the current shortcuts may differ from the active preset
//! ("Modified") until saved or reverted.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::apple_json;
use super::chord::{KeyChord, KeyMods, KeyOs, swift_key_from_gpui};
use super::command::Command;
use super::profile::{self, Preset, Profile, SLOT_COUNT, SavedForm};
use crate::swift_defaults::{DefaultsValue, SwiftDefaults};

/// The defaults key SwiftUI stores the shortcut document under.
pub const STORAGE_KEY: &str = "keyboardShortcutProfile.v1";
const SCHEMA_VERSION: i64 = 3;
const DEFAULT_PRESET_NAME: &str = "Photo Agent";
const MIGRATED_PRESET_NAME: &str = "Custom";
/// Name of the preset made from an earlier Rust build's `shortcuts.json`.
const RUST_MIGRATED_PRESET_NAME: &str = "Custom (earlier Rust version)";

/// Where the registry stores its document.
pub enum Store {
    /// The SwiftUI app's preferences ([`crate::swift_defaults::shared`]).
    Shared,
    /// A specific store (tests, or a JSON file).
    Owned(SwiftDefaults),
}

impl Store {
    fn defaults(&self) -> &SwiftDefaults {
        match self {
            Store::Shared => crate::swift_defaults::shared(),
            Store::Owned(d) => d,
        }
    }
}

/// A named keymap that can be saved, switched to and shared as a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserPreset {
    pub name: String,
    /// Every command's shortcuts by command id.
    pub shortcuts: SavedForm,
}

#[derive(Serialize, Deserialize)]
struct Document {
    #[serde(rename = "schemaVersion")]
    schema_version: i64,
    #[serde(rename = "activePresetName")]
    active_preset_name: String,
    current: SavedForm,
    presets: Vec<UserPreset>,
}

/// Schema 1 and 2: one editable "custom" list beside fixed presets.
#[derive(Deserialize)]
struct LegacyDocument {
    #[serde(rename = "schemaVersion")]
    schema_version: i64,
    #[serde(rename = "selectedPreset")]
    selected_preset: String,
    #[serde(rename = "customBindings")]
    custom_bindings: Vec<LegacyBinding>,
}

#[derive(Deserialize)]
struct LegacyBinding {
    command: String,
    chord: KeyChord,
}

pub struct Registry {
    store: Store,
    os: KeyOs,
    selected: Profile,
    active_preset_name: String,
    presets: Vec<UserPreset>,
    /// Saved shortcuts this version could not use when the shortcuts were loaded. Loading
    /// saves the shortcuts without them, and the note lasts until the shortcuts next change.
    skipped_on_load: usize,
    skipped_on_load_preset: String,
    /// Bumped on every change, so observers can rebuild menus and key bindings.
    generation: u64,
}

impl Registry {
    /// Loads the shared registry (SwiftUI's preferences, or the JSON store when
    /// [`crate::app_paths::DATA_DIR_ENV`] is set), migrating an earlier Rust `shortcuts.json`
    /// once.
    pub fn load_shared() -> Registry {
        let mut registry = Registry::load(Store::Shared, KeyOs::current());
        registry.migrate_legacy_rust_file(&Self::legacy_rust_file_path());
        registry
    }

    /// Where earlier Rust builds kept `shortcuts.json`: the Rust state dir, which follows
    /// [`crate::app_paths::DATA_DIR_ENV`] like every other Rust settings file.
    fn legacy_rust_file_path() -> PathBuf {
        crate::app_paths::rust_state_dir().join("shortcuts.json")
    }

    pub fn load(store: Store, os: KeyOs) -> Registry {
        let base = Preset::PhotoAgent.profile(os);
        let data = store.defaults().data(STORAGE_KEY);
        let mut registry = Registry {
            store,
            os,
            selected: base.clone(),
            active_preset_name: DEFAULT_PRESET_NAME.to_string(),
            presets: Vec::new(),
            skipped_on_load: 0,
            skipped_on_load_preset: String::new(),
            generation: 0,
        };
        let Some(data) = data else {
            return registry;
        };
        if let Ok(doc) = serde_json::from_slice::<Document>(&data)
            && doc.schema_version == SCHEMA_VERSION
        {
            let mut names: Vec<String> = Preset::ALL.iter().map(|p| p.display_name().to_string()).collect();
            registry.presets = doc
                .presets
                .into_iter()
                .filter(|p| {
                    if names.contains(&p.name) {
                        false
                    } else {
                        names.push(p.name.clone());
                        true
                    }
                })
                .collect();
            let active = if names.contains(&doc.active_preset_name) {
                doc.active_preset_name
            } else {
                DEFAULT_PRESET_NAME.to_string()
            };
            let (profile, rejected) = Profile::restoring(&doc.current, &active, &base, os);
            registry.active_preset_name = active.clone();
            registry.selected = profile;
            if rejected > 0 {
                registry.persist();
                registry.skipped_on_load = rejected;
                registry.skipped_on_load_preset = active;
            }
        } else if let Ok(legacy) = serde_json::from_slice::<LegacyDocument>(&data)
            && (1..=2).contains(&legacy.schema_version)
        {
            let (saved, migrated_rejected) =
                migrated_saved_form(&legacy.custom_bindings, legacy.schema_version, os);
            let (custom, restored_rejected) = Profile::restoring(&saved, MIGRATED_PRESET_NAME, &base, os);
            let custom_preset = UserPreset {
                name: MIGRATED_PRESET_NAME.to_string(),
                shortcuts: custom.storage_form(os),
            };
            if let Some(preset) = Preset::from_raw_value(&legacy.selected_preset) {
                // Keep earlier customisations reachable even while a built-in preset was chosen.
                registry.presets = if custom.saved_form() == base.saved_form() {
                    Vec::new()
                } else {
                    vec![custom_preset]
                };
                registry.active_preset_name = preset.display_name().to_string();
                registry.selected = preset.profile(os);
            } else {
                registry.presets = vec![custom_preset];
                registry.active_preset_name = MIGRATED_PRESET_NAME.to_string();
                registry.selected = custom;
            }
            registry.persist();
            registry.skipped_on_load = migrated_rejected + restored_rejected;
            registry.skipped_on_load_preset = MIGRATED_PRESET_NAME.to_string();
        }
        registry
    }

    pub fn os(&self) -> KeyOs {
        self.os
    }

    /// The current shortcuts.
    pub fn profile(&self) -> &Profile {
        &self.selected
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn active_preset_name(&self) -> &str {
        &self.active_preset_name
    }

    pub fn user_presets(&self) -> &[UserPreset] {
        &self.presets
    }

    pub fn skipped_on_load(&self) -> usize {
        self.skipped_on_load
    }

    pub fn skipped_on_load_note(&self) -> Option<String> {
        if self.skipped_on_load == 0 {
            return None;
        }
        Some(if self.skipped_on_load == 1 {
            crate::tr!(
                "1 shortcut saved in “%@” was left out because this version reserves or already uses it.",
                self.skipped_on_load_preset
            )
        } else {
            crate::tr!(
                "%lld shortcuts saved in “%@” were left out because this version reserves or already uses them.",
                self.skipped_on_load,
                self.skipped_on_load_preset
            )
        })
    }

    pub fn is_builtin_preset_active(&self) -> bool {
        Preset::named(&self.active_preset_name).is_some()
    }

    /// Every preset name, built-in first.
    pub fn preset_names(&self) -> Vec<String> {
        Preset::ALL
            .iter()
            .map(|p| p.display_name().to_string())
            .chain(self.presets.iter().map(|p| p.name.clone()))
            .collect()
    }

    pub fn preset(&self, name: &str) -> Option<&UserPreset> {
        self.presets.iter().find(|p| p.name == name)
    }

    /// The saved shortcuts of a built-in or user preset, and how many of them this version
    /// cannot use.
    pub fn saved_profile(&self, name: &str) -> Option<(Profile, usize)> {
        if let Some(preset) = Preset::named(name) {
            return Some((preset.profile(self.os), 0));
        }
        self.preset(name).map(|p| p.resolved(self.os))
    }

    pub fn is_modified(&self) -> bool {
        match self.saved_profile(&self.active_preset_name) {
            Some((profile, _)) => profile.saved_form() != self.selected.saved_form(),
            None => true,
        }
    }

    /// The current shortcuts under the active preset's name, as a shareable file holds them.
    pub fn current_preset(&self) -> UserPreset {
        UserPreset {
            name: self.active_preset_name.clone(),
            shortcuts: self.selected.storage_form(self.os),
        }
    }

    // MARK: Editing

    /// Sets one shortcut after checking reserved keys and conflicts; `None` clears the slot.
    /// Returns why the shortcut was refused.
    pub fn set(&mut self, chord: Option<KeyChord>, command: Command, slot: usize) -> Option<String> {
        if let Some(c) = &chord
            && let Some(error) = self.selected.validation_error(c, command, slot, self.os)
        {
            return Some(error);
        }
        self.selected.set(chord, command, slot);
        self.persist();
        None
    }

    /// Moves a chord from whichever command has it to `command`, once the editor confirmed.
    pub fn reassign(&mut self, chord: &KeyChord, command: Command, slot: usize) -> Option<String> {
        if let Some(error) = profile::validation_error(chord, command, self.os) {
            return Some(error);
        }
        let mut next = self.selected.clone();
        let previous = next.assignment(chord);
        next.unassign(chord);
        // Clearing an earlier slot of the same command shifts the target down by one.
        let target = match previous {
            Some((c, s)) if c == command && s < slot => slot - 1,
            _ => slot,
        };
        if let Some(error) = next.validation_error(chord, command, target, self.os) {
            return Some(error);
        }
        next.set(Some(chord.clone()), command, target);
        self.selected = next;
        self.persist();
        None
    }

    pub fn remove(&mut self, chord: &KeyChord) {
        self.selected.unassign(chord);
        self.persist();
    }

    // MARK: Presets

    /// Replaces the current shortcuts with a saved preset's. Returns how many of the preset's
    /// shortcuts were skipped as reserved or duplicated.
    pub fn apply_preset(&mut self, name: &str) -> usize {
        let Some((mut profile, rejected)) = self.saved_profile(name) else {
            return 0;
        };
        profile.name = name.to_string();
        self.active_preset_name = name.to_string();
        self.selected = profile;
        self.persist();
        rejected
    }

    /// Saves the current shortcuts as a user preset, replacing one of the same name.
    pub fn save_preset(&mut self, raw_name: &str) -> Option<String> {
        let name = raw_name.trim();
        if name.is_empty() {
            return Some(tr!("Enter a name for the preset.").to_string());
        }
        if Preset::named(name).is_some() {
            return Some(tr!("“%@” is a built-in preset. Choose another name.", name));
        }
        let preset = UserPreset {
            name: name.to_string(),
            shortcuts: self.selected.storage_form(self.os),
        };
        match self.presets.iter_mut().find(|p| p.name == name) {
            Some(existing) => *existing = preset,
            None => self.presets.push(preset),
        }
        self.active_preset_name = name.to_string();
        self.selected.name = name.to_string();
        self.persist();
        None
    }

    pub fn rename_preset(&mut self, old_name: &str, raw_name: &str) -> Option<String> {
        let name = raw_name.trim();
        let Some(index) = self.presets.iter().position(|p| p.name == old_name) else {
            return Some(tr!("Built-in presets cannot be renamed.").to_string());
        };
        if name.is_empty() {
            return Some(tr!("Enter a name for the preset.").to_string());
        }
        if name != old_name && self.preset_names().iter().any(|n| n == name) {
            return Some(tr!("A preset named “%@” already exists.", name));
        }
        self.presets[index].name = name.to_string();
        if self.active_preset_name == old_name {
            self.active_preset_name = name.to_string();
            self.selected.name = name.to_string();
        }
        self.persist();
        None
    }

    /// Deletes a user preset. The current shortcuts stay as they are, now as changes to the
    /// default preset.
    pub fn delete_preset(&mut self, name: &str) {
        if !self.presets.iter().any(|p| p.name == name) {
            return;
        }
        self.presets.retain(|p| p.name != name);
        if self.active_preset_name == name {
            self.active_preset_name = DEFAULT_PRESET_NAME.to_string();
            self.selected.name = self.active_preset_name.clone();
        }
        self.persist();
    }

    /// Adds an imported preset under a free name and switches to it. Returns the name used and
    /// how many of its shortcuts were skipped.
    pub fn import_preset(&mut self, imported: &UserPreset) -> (String, usize) {
        let names = self.preset_names();
        let mut name = imported.name.clone();
        let mut counter = 2;
        while names.contains(&name) {
            name = format!("{} {counter}", imported.name);
            counter += 1;
        }
        let (mut profile, rejected) = imported.resolved(self.os);
        self.presets.push(UserPreset {
            name: name.clone(),
            shortcuts: profile.storage_form(self.os),
        });
        profile.name = name.clone();
        self.active_preset_name = name.clone();
        self.selected = profile;
        self.persist();
        (name, rejected)
    }

    pub fn reset_to_defaults(&mut self) {
        self.apply_preset(DEFAULT_PRESET_NAME);
    }

    /// Saves the shortcuts. Every change goes through here, so it also retires the note about
    /// shortcuts left out when they were loaded.
    fn persist(&mut self) {
        self.skipped_on_load = 0;
        self.generation += 1;
        let doc = Document {
            schema_version: SCHEMA_VERSION,
            active_preset_name: self.active_preset_name.clone(),
            current: self.selected.storage_form(self.os),
            presets: self.presets.clone(),
        };
        match serde_json::to_vec(&doc) {
            Ok(bytes) => {
                if let Err(e) = self.store.defaults().set(STORAGE_KEY, Some(DefaultsValue::data(bytes))) {
                    eprintln!("Failed to save keyboard shortcuts: {e:#}");
                }
            }
            Err(e) => eprintln!("Failed to encode keyboard shortcuts: {e}"),
        }
    }

    // MARK: Earlier Rust versions

    /// Migrates an earlier Rust build's `shortcuts.json` once, then renames it to
    /// `shortcuts.json.migrated`. With no SwiftUI document yet, its shortcuts become the
    /// active preset; otherwise SwiftUI's shortcuts win and the Rust ones are kept as a preset
    /// the user can switch to. Returns a note for the user when something was migrated.
    pub fn migrate_legacy_rust_file(&mut self, path: &Path) -> Option<String> {
        let raw = std::fs::read_to_string(path).ok()?;
        let had_document = self.store.defaults().data(STORAGE_KEY).is_some();
        let migrated = legacy_rust_preset(&raw, self.os);
        let done = PathBuf::from(format!("{}.migrated", path.display()));
        if let Err(e) = std::fs::rename(path, &done) {
            eprintln!("Could not retire {}: {e}", path.display());
        }
        let (preset, builtin) = migrated?;
        let base = builtin.profile(self.os);
        let (profile, _) = preset.resolved_against(&base, self.os);
        if profile.saved_form() == base.saved_form() {
            if !had_document && builtin != Preset::PhotoAgent {
                self.apply_preset(builtin.display_name());
            }
            return None;
        }
        let names = self.preset_names();
        let mut name = preset.name.clone();
        let mut counter = 2;
        while names.contains(&name) {
            name = format!("{} {counter}", preset.name);
            counter += 1;
        }
        self.presets.push(UserPreset {
            name: name.clone(),
            shortcuts: profile.storage_form(self.os),
        });
        if had_document {
            self.persist();
            Some(tr!("Shortcuts from the earlier Rust version are saved as the preset “%@”.", name))
        } else {
            self.apply_preset(&name);
            Some(tr!("Shortcuts from the earlier Rust version are now the preset “%@”.", name))
        }
    }
}

/// Earlier versions stored a flat list with any number of keys per command. Keep at most two
/// per command, preferring one menu (⌘) chord and one other key. Version 1 predates app
/// commands, which take defaults. Keys this version cannot use are dropped and counted before
/// the trim, so a usable third key fills the slot.
fn migrated_saved_form(bindings: &[LegacyBinding], schema_version: i64, os: KeyOs) -> (SavedForm, usize) {
    let mut saved = SavedForm::new();
    let mut used: Vec<KeyChord> = Vec::new();
    let mut rejected = 0;
    for &command in Command::swift() {
        if schema_version < 2 && !command.is_culling() {
            continue;
        }
        let mut chords: Vec<KeyChord> = Vec::new();
        for b in bindings.iter().filter(|b| b.command == command.id()) {
            let chord = b.chord.normalized_from_storage();
            if chords.contains(&chord) {
                continue;
            }
            if used.contains(&chord) || profile::validation_error(&chord, command, os).is_some() {
                rejected += 1;
            } else {
                chords.push(chord);
            }
        }
        if chords.len() > SLOT_COUNT {
            let preferred: Vec<KeyChord> = [
                chords.iter().find(|c| c.modifiers.command()).cloned(),
                chords.iter().find(|c| !c.modifiers.command()).cloned(),
            ]
            .into_iter()
            .flatten()
            .collect();
            chords = if preferred.len() == SLOT_COUNT {
                chords.into_iter().filter(|c| preferred.contains(c)).collect()
            } else {
                chords.into_iter().take(SLOT_COUNT).collect()
            };
        }
        used.extend(chords.iter().cloned());
        saved.insert(command.id().to_string(), chords);
    }
    (saved, rejected)
}

// MARK: - Preset files (.apkeys)

pub const PRESET_FILE_EXTENSION: &str = "apkeys";
pub const PRESET_FILE_FORMAT: &str = "com.aagedal.photoagent.keyboard-preset";
pub const PRESET_FILE_VERSION: i64 = 1;
const PRESET_FILE_MAX_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PresetFileError {
    NotAPreset,
    NewerVersion,
    TooLarge,
    Io(String),
}

impl std::fmt::Display for PresetFileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PresetFileError::NotAPreset => f.write_str(tr!("This file is not a Photo Agent keyboard preset.")),
            PresetFileError::NewerVersion => {
                f.write_str(tr!("This keyboard preset was made by a newer version of Photo Agent."))
            }
            PresetFileError::TooLarge => f.write_str(tr!("This file is too large to be a keyboard preset.")),
            PresetFileError::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for PresetFileError {}

#[derive(Serialize, Deserialize)]
struct PresetFile {
    format: String,
    version: i64,
    name: String,
    shortcuts: SavedForm,
}

impl UserPreset {
    /// The preset's profile, and how many of its shortcuts this version cannot use.
    pub fn resolved(&self, os: KeyOs) -> (Profile, usize) {
        self.resolved_against(&Preset::PhotoAgent.profile(os), os)
    }

    fn resolved_against(&self, defaults: &Profile, os: KeyOs) -> (Profile, usize) {
        Profile::restoring(&self.shortcuts, &self.name, defaults, os)
    }

    /// The `.apkeys` file bytes, identical to SwiftUI's (`JSONEncoder`, pretty-printed with
    /// sorted keys).
    pub fn file_data(&self) -> Vec<u8> {
        let file = PresetFile {
            format: PRESET_FILE_FORMAT.to_string(),
            version: PRESET_FILE_VERSION,
            name: self.name.clone(),
            shortcuts: self.shortcuts.clone(),
        };
        let value = serde_json::to_value(&file).unwrap_or_default();
        apple_json::to_pretty_sorted(&value).into_bytes()
    }

    /// Reads a SwiftUI `.apkeys` file, or a preset exported by an earlier Rust build.
    pub fn from_file_data(data: &[u8]) -> Result<UserPreset, PresetFileError> {
        let value: serde_json::Value = serde_json::from_slice(data).map_err(|_| PresetFileError::NotAPreset)?;
        if value.get("format").is_none()
            && value.get("bindings").is_some()
            && let Some((preset, _)) = legacy_rust_preset(&String::from_utf8_lossy(data), KeyOs::current())
        {
            return Ok(preset);
        }
        let file: PresetFile = serde_json::from_value(value).map_err(|_| PresetFileError::NotAPreset)?;
        if file.format != PRESET_FILE_FORMAT {
            return Err(PresetFileError::NotAPreset);
        }
        if file.version > PRESET_FILE_VERSION {
            return Err(PresetFileError::NewerVersion);
        }
        let name = file.name.trim();
        Ok(UserPreset {
            name: if name.is_empty() {
                tr!("Imported Shortcuts").to_string()
            } else {
                name.to_string()
            },
            shortcuts: file.shortcuts,
        })
    }

    pub fn read_file(path: &Path) -> Result<UserPreset, PresetFileError> {
        let meta = std::fs::metadata(path).map_err(|e| PresetFileError::Io(e.to_string()))?;
        if meta.len() > PRESET_FILE_MAX_BYTES {
            return Err(PresetFileError::TooLarge);
        }
        let data = std::fs::read(path).map_err(|e| PresetFileError::Io(e.to_string()))?;
        UserPreset::from_file_data(&data)
    }

    pub fn write_file(&self, path: &Path) -> anyhow::Result<()> {
        crate::metadata::jpeg::atomic_write(path, &self.file_data())
    }

    /// SwiftUI `KeyboardShortcutPresetShareItem.fileName(for:)`.
    pub fn file_name(&self) -> String {
        let cleaned: String = self
            .name
            .chars()
            .map(|c| if matches!(c, '/' | ':' | '\\') { '-' } else { c })
            .collect();
        format!("{cleaned}.{PRESET_FILE_EXTENSION}")
    }
}

/// Converts an earlier Rust build's shortcut profile (`shortcuts.json` or its `.apkeys`
/// export) into a preset over the matching built-in preset.
fn legacy_rust_preset(raw: &str, os: KeyOs) -> Option<(UserPreset, Preset)> {
    let value: serde_json::Value = serde_json::from_str(raw).ok()?;
    let builtin = match value.get("preset").and_then(|v| v.as_str()) {
        Some("PhotoMechanic") => Preset::PhotoMechanicLike,
        Some("AdobeBridge") => Preset::BridgeLike,
        _ => Preset::PhotoAgent,
    };
    let mut profile = builtin.profile(os);
    let bindings = value.get("bindings")?.as_object()?;
    for (id, binding) in bindings {
        let Some(command) = legacy_rust_command(id) else {
            continue;
        };
        let chords: Vec<KeyChord> = ["primary", "alternate"]
            .iter()
            .filter_map(|slot| binding.get(*slot))
            .filter_map(legacy_rust_chord)
            .collect();
        if chords.is_empty() {
            continue;
        }
        let mut list: Vec<KeyChord> = Vec::new();
        for c in chords {
            if list.len() < SLOT_COUNT && !list.contains(&c) {
                list.push(c);
            }
        }
        for c in profile.chords_for(command) {
            profile.unassign(&c);
        }
        // The user chose these keys, so they move from whichever command had them.
        for c in list {
            if profile::validation_error(&c, command, os).is_none() {
                profile.unassign(&c);
                let slot = profile.chords_for(command).len();
                profile.set(Some(c), command, slot);
            }
        }
    }
    let name = match value.get("name").and_then(|v| v.as_str()) {
        Some(n) if !n.trim().is_empty() && Preset::named(n.trim()).is_none() && n.trim() != "Custom" => {
            n.trim().to_string()
        }
        _ => RUST_MIGRATED_PRESET_NAME.to_string(),
    };
    Some((
        UserPreset {
            name,
            shortcuts: profile.storage_form(os),
        },
        builtin,
    ))
}

fn legacy_rust_chord(value: &serde_json::Value) -> Option<KeyChord> {
    let key = value.get("key")?.as_str()?.trim();
    if key.is_empty() {
        return None;
    }
    let flag = |name: &str| value.get(name).and_then(|v| v.as_bool()).unwrap_or(false);
    Some(KeyChord::new(
        &swift_key_from_gpui(key),
        KeyMods::new(flag("primary"), flag("alt"), flag("control"), flag("shift")),
    ))
}

fn legacy_rust_command(id: &str) -> Option<Command> {
    Some(match id {
        "auto_draft" => Command::AutoDraft,
        "open_caption" => Command::OpenCaptionWorkspace,
        "open_edit" => Command::OpenInEditor,
        "open_browser" => Command::Organize,
        "toggle_compare" => Command::CompareTwoImages,
        "toggle_auto_advance" => Command::ToggleAutoAdvance,
        "toggle_reject" => Command::ToggleRejectFlag,
        "trash_selection" => Command::DeleteSelected,
        "toggle_ingest" => Command::ShowImport,
        "toggle_upload" => Command::UploadDrawer,
        "toggle_rename" => Command::RenameDrawer,
        "toggle_export" => Command::ExportDrawer,
        "toggle_templates" => Command::TemplatesDrawer,
        "toggle_keywords" => Command::KeywordsDrawer,
        "toggle_teams" => Command::TeamsDrawer,
        "toggle_face_view" => Command::ExpandedFaceGroups,
        "toggle_before_after" => Command::BeforeAfter,
        "cycle_scope" => Command::CycleScopes,
        "new_tab" => Command::NewBrowserTab,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keyboard::profile::c;

    fn temp_store(tag: &str) -> (Store, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "apa-keyboard-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        (Store::Owned(SwiftDefaults::json_file(dir.join("defaults.json"))), dir)
    }

    fn reopen(dir: &Path) -> Registry {
        Registry::load(Store::Owned(SwiftDefaults::json_file(dir.join("defaults.json"))), KeyOs::Mac)
    }

    fn stored(dir: &Path) -> Option<serde_json::Value> {
        let defaults = SwiftDefaults::json_file(dir.join("defaults.json"));
        defaults.data(STORAGE_KEY).map(|d| serde_json::from_slice(&d).unwrap())
    }

    fn write_raw(dir: &Path, value: serde_json::Value) {
        let defaults = SwiftDefaults::json_file(dir.join("defaults.json"));
        defaults
            .set(STORAGE_KEY, Some(DefaultsValue::data(serde_json::to_vec(&value).unwrap())))
            .unwrap();
    }

    #[test]
    fn preset_selection_and_changes_persist() {
        let (store, dir) = temp_store("persist");
        let mut first = Registry::load(store, KeyOs::Mac);
        first.apply_preset("Bridge-like");
        let mut reopened = reopen(&dir);
        assert_eq!(reopened.active_preset_name(), "Bridge-like");
        assert_eq!(reopened.profile().saved_form(), Preset::BridgeLike.profile(KeyOs::Mac).saved_form());
        assert!(!reopened.is_modified());
        let chord = c("r", "ctrl-opt");
        assert_eq!(reopened.set(Some(chord.clone()), Command::LabelRed, 1), None);
        assert!(reopened.is_modified());
        let modified = reopen(&dir);
        assert_eq!(modified.active_preset_name(), "Bridge-like");
        assert!(modified.is_modified());
        assert_eq!(modified.profile().command_for(&chord), Some(Command::LabelRed));
        // SwiftUI's document shape: schema 3 with every SwiftUI command.
        let doc = stored(&dir).unwrap();
        assert_eq!(doc["schemaVersion"], 3);
        assert_eq!(doc["activePresetName"], "Bridge-like");
        assert_eq!(doc["current"].as_object().unwrap().len(), 70);
        assert_eq!(doc["presets"], serde_json::json!([]));
    }

    #[test]
    fn occupied_chords_need_confirmed_reassignment() {
        let (store, dir) = temp_store("conflict");
        let mut registry = Registry::load(store, KeyOs::Mac);
        let original = registry.profile().clone();
        let one = c("1", "");
        assert!(registry.set(Some(one.clone()), Command::LabelYellow, 1).is_some());
        assert_eq!(registry.profile(), &original);
        assert!(stored(&dir).is_none());
        assert_eq!(registry.reassign(&one, Command::LabelYellow, 1), None);
        assert_eq!(registry.profile().command_for(&one), Some(Command::LabelYellow));
        assert!(registry.profile().chords_for(Command::RateOne).is_empty());
        assert!(registry.profile().conflicts().is_empty());
        registry.remove(&one);
        let reopened = reopen(&dir);
        assert_eq!(reopened.profile().command_for(&one), None);
        assert_eq!(reopened.profile().chords_for(Command::LabelYellow), vec![c("7", "")]);
    }

    #[test]
    fn editor_slots_replace_promote_and_reset() {
        let (store, dir) = temp_store("slots");
        let mut registry = Registry::load(store, KeyOs::Mac);
        let original = registry.profile().clone();
        let occupied = c("1", "");
        assert!(registry.set(Some(c("s", "cmd")), Command::LabelRed, 1).is_some());
        assert!(registry.set(Some(c("n", "")), Command::LabelRed, 2).is_some());
        assert_eq!(registry.profile(), &original);
        assert_eq!(registry.reassign(&occupied, Command::LabelRed, 1), None);
        assert_eq!(registry.profile().chords_for(Command::LabelRed), vec![c("6", ""), occupied.clone()]);
        assert_eq!(registry.profile().chord_for(Command::RateOne), None);
        assert_eq!(
            registry.profile().menu_chord_for_culling(crate::keyboard::command::CullingAction::ColorLabel(1)),
            None
        );
        assert_eq!(registry.set(None, Command::LabelRed, 0), None);
        assert_eq!(registry.profile().chords_for(Command::LabelRed), vec![occupied]);
        let mut reopened = reopen(&dir);
        assert_eq!(reopened.profile(), registry.profile());
        reopened.reset_to_defaults();
        assert_eq!(reopened.profile().bindings, original.bindings);
        assert!(!reopened.is_modified());
    }

    #[test]
    fn moving_a_key_between_export_and_culling_persists() {
        let (store, dir) = temp_store("cross");
        let mut registry = Registry::load(store, KeyOs::Mac);
        let chord = c("s", "cmd");
        assert!(registry.set(Some(chord.clone()), Command::RateOne, 1).is_some());
        assert_eq!(registry.reassign(&chord, Command::RateOne, 1), None);
        assert_eq!(registry.profile().chord_for(Command::RenderSelected), None);
        assert_eq!(
            registry.profile().menu_chord_for_culling(crate::keyboard::command::CullingAction::Rating(1)),
            Some(chord.clone())
        );
        let mut reopened = reopen(&dir);
        assert_eq!(reopened.profile(), registry.profile());
        assert_eq!(reopened.reassign(&chord, Command::AdvancedExportSelected, 0), None);
        assert_eq!(reopened.profile().command_for(&chord), Some(Command::AdvancedExportSelected));
        assert_eq!(reopened.profile().command_for(&c("1", "")), Some(Command::RateOne));
    }

    #[test]
    fn unassigning_never_restores_a_default() {
        let (store, dir) = temp_store("unassign");
        let mut registry = Registry::load(store, KeyOs::Mac);
        let new_chord = c("l", "cmd-shift");
        let alternate = c("f5", "");
        assert_eq!(registry.set(Some(new_chord.clone()), Command::RenderSelected, 0), None);
        assert_eq!(registry.profile().command_for(&c("s", "cmd")), None);
        assert_eq!(registry.set(Some(alternate.clone()), Command::RenderSelected, 1), None);
        assert_eq!(registry.profile().menu_chord(Command::RenderSelected, KeyOs::Mac), Some(new_chord.clone()));
        registry.remove(&new_chord);
        assert_eq!(registry.profile().menu_chord(Command::RenderSelected, KeyOs::Mac), Some(alternate.clone()));
        registry.remove(&alternate);
        let mut reopened = reopen(&dir);
        assert_eq!(reopened.profile().chord_for(Command::RenderSelected), None);
        reopened.reset_to_defaults();
        assert_eq!(reopened.profile().chord_for(Command::RenderSelected), Some(&c("s", "cmd")));
    }

    #[test]
    fn schema_one_custom_profiles_become_a_custom_preset() {
        let (_store, dir) = temp_store("v1");
        write_raw(
            &dir,
            serde_json::json!({
                "schemaVersion": 1, "selectedPreset": "custom",
                "customBindings": [{"command": "labelRed", "chord": {"key": "9", "modifiers": 0}}]
            }),
        );
        let mut migrated = reopen(&dir);
        assert_eq!(migrated.active_preset_name(), "Custom");
        assert!(migrated.preset("Custom").is_some());
        assert!(!migrated.is_modified());
        assert_eq!(migrated.profile().command_for(&c("9", "")), Some(Command::LabelRed));
        assert_eq!(migrated.profile().chord_for(Command::RateFour), None);
        assert_eq!(migrated.profile().chord_for(Command::OpenFolder), Some(&c("o", "cmd")));
        migrated.set(None, Command::RenderSelected, 0);
        assert_eq!(stored(&dir).unwrap()["schemaVersion"], 3);
        let reopened = reopen(&dir);
        assert_eq!(reopened.profile(), migrated.profile());
        assert_eq!(reopened.profile().chord_for(Command::RenderSelected), None);
        assert!(reopened.is_modified());
    }

    #[test]
    fn schema_two_keeps_two_keys_preferring_the_menu_chord() {
        let (_store, dir) = temp_store("v2");
        let mut bindings: Vec<serde_json::Value> = Preset::PhotoAgent
            .profile(KeyOs::Mac)
            .bindings
            .iter()
            .filter(|b| b.command.is_swift() && b.command != Command::LabelRed)
            .map(|b| serde_json::json!({"command": b.command.id(), "chord": b.chord}))
            .collect();
        for (k, m) in [("6", 0), ("s", 0), ("1", 1)] {
            bindings.push(serde_json::json!({"command": "labelRed", "chord": {"key": k, "modifiers": m}}));
        }
        write_raw(
            &dir,
            serde_json::json!({"schemaVersion": 2, "selectedPreset": "custom", "customBindings": bindings}),
        );
        let migrated = reopen(&dir);
        assert_eq!(migrated.profile().chords_for(Command::LabelRed), vec![c("6", ""), c("1", "cmd")]);
        // An earlier custom list survives as a preset even while a built-in one was chosen.
        write_raw(
            &dir,
            serde_json::json!({"schemaVersion": 2, "selectedPreset": "bridgeLike", "customBindings": [
                {"command": "labelRed", "chord": {"key": "r", "modifiers": 6}}
            ]}),
        );
        let builtin = reopen(&dir);
        assert_eq!(builtin.active_preset_name(), "Bridge-like");
        assert!(builtin.preset("Custom").is_some());
        assert!(!builtin.is_modified());
    }

    #[test]
    fn migration_drops_unusable_keys_before_trimming() {
        let (_store, dir) = temp_store("v2drop");
        let mut bindings: Vec<serde_json::Value> = Preset::PhotoAgent
            .profile(KeyOs::Mac)
            .bindings
            .iter()
            .filter(|b| b.command.is_swift() && b.command != Command::RateOne)
            .map(|b| serde_json::json!({"command": b.command.id(), "chord": b.chord}))
            .collect();
        for (k, m) in [("f2", 4), ("1", 0), ("q", 0)] {
            bindings.push(serde_json::json!({"command": "rateOne", "chord": {"key": k, "modifiers": m}}));
        }
        write_raw(
            &dir,
            serde_json::json!({"schemaVersion": 2, "selectedPreset": "custom", "customBindings": bindings}),
        );
        let migrated = reopen(&dir);
        assert_eq!(migrated.profile().chords_for(Command::RateOne), vec![c("1", ""), c("q", "")]);
        assert_eq!(migrated.skipped_on_load(), 1);
        assert!(migrated.skipped_on_load_note().unwrap().contains("“Custom”"));
    }

    #[test]
    fn reserved_saved_shortcuts_are_counted_once() {
        let (store, dir) = temp_store("skipped");
        let registry = Registry::load(store, KeyOs::Mac);
        assert_eq!(registry.skipped_on_load_note(), None);
        let mut current = registry.profile().storage_form(KeyOs::Mac);
        current.insert("renderSelected".into(), vec![c("f", "cmd-ctrl")]);
        write_raw(
            &dir,
            serde_json::json!({"schemaVersion": 3, "activePresetName": "Photo Agent", "current": current, "presets": []}),
        );
        let mut reopened = reopen(&dir);
        assert_eq!(reopened.skipped_on_load(), 1);
        assert!(reopened.skipped_on_load_note().is_some());
        assert!(reopened.profile().chords_for(Command::RenderSelected).is_empty());
        assert_eq!(reopen(&dir).skipped_on_load_note(), None);
        reopened.reset_to_defaults();
        assert_eq!(reopened.skipped_on_load_note(), None);
    }

    #[test]
    fn user_presets_save_switch_rename_delete_and_persist() {
        let (store, dir) = temp_store("presets");
        let mut registry = Registry::load(store, KeyOs::Mac);
        let chord = c("f7", "");
        assert_eq!(registry.set(Some(chord.clone()), Command::RenderAll, 1), None);
        assert!(registry.is_modified());
        assert!(registry.save_preset("Photo Agent").is_some());
        assert!(registry.save_preset("  ").is_some());
        assert_eq!(registry.save_preset(" Mine "), None);
        assert_eq!(registry.active_preset_name(), "Mine");
        assert!(!registry.is_modified());
        registry.apply_preset("Photo Mechanic-like");
        assert_eq!(registry.profile().command_for(&chord), None);
        registry.apply_preset("Mine");
        assert_eq!(registry.profile().command_for(&chord), Some(Command::RenderAll));
        assert!(registry.rename_preset("Photo Agent", "X").is_some());
        assert!(registry.rename_preset("Mine", "Bridge-like").is_some());
        assert_eq!(registry.rename_preset("Mine", "Ours"), None);
        assert_eq!(registry.active_preset_name(), "Ours");
        let mut reopened = reopen(&dir);
        assert_eq!(reopened.preset_names().last().map(String::as_str), Some("Ours"));
        assert_eq!(reopened.active_preset_name(), "Ours");
        reopened.delete_preset("Ours");
        assert_eq!(reopened.active_preset_name(), "Photo Agent");
        assert_eq!(reopened.profile().command_for(&chord), Some(Command::RenderAll));
        assert!(reopened.is_modified());
    }

    #[test]
    fn preset_files_round_trip_and_match_swiftui_bytes() {
        let preset = Registry::load(temp_store("file").0, KeyOs::Mac).current_preset();
        let data = preset.file_data();
        let text = String::from_utf8(data.clone()).unwrap();
        assert!(text.starts_with("{\n  \"format\" : \"com.aagedal.photoagent.keyboard-preset\",\n  \"name\" : \"Photo Agent\",\n  \"shortcuts\" : {\n    \"addNewMask\" : [\n      {\n        \"key\" : \"j\",\n        \"modifiers\" : 1\n      }\n    ],\n    \"advancedExportSelected\" : [\n\n    ],\n"));
        assert!(text.ends_with("\n  },\n  \"version\" : 1\n}"));
        assert!(!text.contains("rust."));
        let decoded = UserPreset::from_file_data(&data).unwrap();
        assert_eq!(decoded, preset);
        assert_eq!(UserPreset::from_file_data(br#"{"name":"x"}"#), Err(PresetFileError::NotAPreset));
        assert_eq!(UserPreset::from_file_data(b"not json"), Err(PresetFileError::NotAPreset));
        let newer = br#"{"format":"com.aagedal.photoagent.keyboard-preset","version":99,"name":"x","shortcuts":{}}"#;
        assert_eq!(UserPreset::from_file_data(newer), Err(PresetFileError::NewerVersion));
        let unnamed = br#"{"format":"com.aagedal.photoagent.keyboard-preset","version":1,"name":"  ","shortcuts":{}}"#;
        assert_eq!(UserPreset::from_file_data(unnamed).unwrap().name, "Imported Shortcuts");
        assert_eq!(
            UserPreset { name: "a/b:c".into(), shortcuts: SavedForm::new() }.file_name(),
            "a-b-c.apkeys"
        );
    }

    #[test]
    fn imports_report_skipped_shortcuts_and_take_free_names() {
        let (store, _dir) = temp_store("import");
        let mut registry = Registry::load(store, KeyOs::Mac);
        let json = br#"{"format":"com.aagedal.photoagent.keyboard-preset","version":1,"name":"Edited","shortcuts":{"renderAll":[{"key":"L","modifiers":1025}]}}"#;
        let preset = UserPreset::from_file_data(json).unwrap();
        let (name, rejected) = registry.import_preset(&preset);
        assert_eq!((name.as_str(), rejected), ("Edited", 0));
        assert_eq!(registry.profile().chords_for(Command::RenderAll), vec![c("l", "cmd")]);
        let mut shortcuts = SavedForm::new();
        shortcuts.insert("rateOne".into(), vec![c("q", "cmd"), c("1", "")]);
        shortcuts.insert("rateTwo".into(), vec![c("1", "")]);
        let (name, rejected) = registry.import_preset(&UserPreset { name: "Photo Agent".into(), shortcuts });
        assert_eq!(name, "Photo Agent 2");
        assert_eq!(rejected, 2);
        assert_eq!(registry.profile().chords_for(Command::RateOne), vec![c("1", "")]);
        assert_eq!(registry.profile().chord_for(Command::OpenFolder), Some(&c("o", "cmd")));
    }

    #[test]
    fn earlier_rust_shortcuts_migrate_once() {
        let (store, dir) = temp_store("rust-legacy");
        let legacy = dir.join("shortcuts.json");
        std::fs::write(
            &legacy,
            r#"{"version":1,"preset":"Custom","name":"Custom","bindings":{
                "open_caption":{"primary":{"key":"i","primary":true,"control":false,"shift":true,"alt":false},"alternate":null},
                "toggle_loupe":{"primary":{"key":"enter","primary":false,"control":false,"shift":false,"alt":false},"alternate":null}
            }}"#,
        )
        .unwrap();
        let mut registry = Registry::load(store, KeyOs::Mac);
        let note = registry.migrate_legacy_rust_file(&legacy);
        assert!(note.is_some());
        assert!(!legacy.exists());
        assert!(dir.join("shortcuts.json.migrated").exists());
        assert_eq!(registry.active_preset_name(), RUST_MIGRATED_PRESET_NAME);
        // ⇧⌘I moved from Import Photos to Caption Workspace.
        assert_eq!(registry.profile().command_for(&c("i", "cmd-shift")), Some(Command::OpenCaptionWorkspace));
        assert_eq!(registry.profile().chord_for(Command::ShowImport), None);
        // Running again does nothing.
        assert_eq!(registry.migrate_legacy_rust_file(&legacy), None);
        let reopened = reopen(&dir);
        assert_eq!(reopened.active_preset_name(), RUST_MIGRATED_PRESET_NAME);
    }

    /// The migration reads `shortcuts.json` where device sync and every other Rust settings
    /// file live, with or without the data-dir override.
    #[test]
    fn earlier_rust_shortcuts_are_looked_for_in_the_rust_state_dir() {
        assert_eq!(
            Registry::legacy_rust_file_path(),
            crate::templates::app_config_dir().join("shortcuts.json")
        );
        assert_eq!(crate::team_storage::legacy_rust_config_dir(), crate::templates::app_config_dir());
        if let Some(dir) = crate::app_paths::data_dir_override() {
            assert!(Registry::legacy_rust_file_path().starts_with(dir.join("rust-state")));
        }
    }

    #[test]
    fn uncustomized_rust_shortcuts_add_nothing() {
        let (store, dir) = temp_store("rust-default");
        let legacy = dir.join("shortcuts.json");
        std::fs::write(
            &legacy,
            r#"{"version":1,"preset":"PhotoAgent","name":"Photo Agent (Default)","bindings":{
                "auto_draft":{"primary":{"key":"a","primary":true,"control":false,"shift":true,"alt":false}},
                "new_tab":{"primary":{"key":"t","primary":true,"control":false,"shift":false,"alt":true}},
                "close_tab":{"primary":{"key":"w","primary":true,"control":false,"shift":false,"alt":false}}
            }}"#,
        )
        .unwrap();
        let mut registry = Registry::load(store, KeyOs::Mac);
        assert_eq!(registry.migrate_legacy_rust_file(&legacy), None);
        assert_eq!(registry.preset_names().len(), 3);
        assert!(stored(&dir).is_none());
    }
}
