use crate::metadata::ColorLabel;
use crate::templates::app_config_dir;
use anyhow::{Result, anyhow};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

/// Active UI view mode used to disambiguate context-sensitive keyboard shortcuts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortcutContext {
    Browser,
    Loupe,
    Compare,
    Caption,
    Faces,
    Edit,
}

/// Platform-agnostic keystroke modifiers extracted from GPUI `KeyDownEvent`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ShortcutModifiers {
    /// Cmd on macOS or Ctrl on Linux/Windows.
    pub primary: bool,
    /// Explicit Control key (⌃ on macOS, Ctrl on Linux/Windows) for `Control + 1..9` template shortcuts.
    pub control: bool,
    pub shift: bool,
    pub alt: bool,
}

/// High-level semantic action resolved from a keyboard shortcut.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortcutAction {
    // Navigation & selection
    NavLeft { extend: bool },
    NavRight { extend: bool },
    NavUp { extend: bool },
    NavDown { extend: bool },
    NavFirst,
    NavLast,
    SelectAll,
    DeselectOthers,

    // View modes
    ToggleLoupe,
    OpenEdit,
    OpenBrowser,
    OpenCaption,
    ToggleCompare,
    SwapCompareCandidate,
    Escape,

    // Culling, ratings, labels & safe trash
    SetRating(u8),
    SetColor(ColorLabel),
    ToggleRejectFlag,
    FilterMinRating(u8),
    FilterColor(ColorLabel),
    ClearFilters,
    ToggleAutoAdvance,
    TrashSelection,
    Undo,
    Redo,

    // Metadata, templates & variables
    Save,
    SaveAndExpandVariables,
    CopyMetadata,
    PasteMetadata,
    CopyPreviousMetadata,
    FixNextMetadataIssue,
    CopyImagePaths,
    CopyEdits,
    PasteEdits,
    FocusSearch,
    FocusHeadline,
    FocusAddKeyword,
    FocusAddPerson,
    ToggleTemplatesDrawer,
    ToggleVariablesDrawer,
    ToggleKeywordsDrawer,
    ToggleTeamsDrawer,
    ToggleMetadataToolsDrawer,
    ToggleRenameDrawer,
    ToggleExportDrawer,
    ToggleIngestDrawer,
    ToggleUploadDrawer,
    OpenQuickTemplateModal,
    ApplyTemplateShortcut(u8),
    ApplyTemplateSlot(usize),

    // Editing, geometry, zoom & export
    RotateCcw,
    RotateCw,
    ToggleBeforeAfter,
    ToggleBeforeAfterSplit,
    ToggleClippingOverlay,
    ToggleHdrVisualize,
    ToggleWbEyedropper,
    ToggleCropTool,
    AutoTone,
    AutoDraftBatch,
    ResetEdits,
    ToggleBrushErase,
    ToggleZoom,
    ZoomInOrGridLarger,
    ZoomOutOrGridSmaller,
    ExportSelection,

    // Workspace, panels & folder
    ToggleSidebar,
    ToggleInspector,
    ToggleInfoHud,
    ToggleFaceUi,
    ToggleExpandedFaceView,
    CycleScopeMode,
    CycleSortField,
    ToggleSortDirection,
    SortBySimilarity,
    NewTab,
    CloseTab,
    OpenFolder,
    RefreshFolder,
    OpenSettings,
    OpenTemplateEditor,
    ToggleShortcutsHelp,
    Quit,
}

/// Serializable keyboard chord used by customizable primary & alternate shortcuts.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct KeyChord {
    pub key: String,
    #[serde(default)]
    pub primary: bool,
    #[serde(default)]
    pub control: bool,
    #[serde(default)]
    pub shift: bool,
    #[serde(default)]
    pub alt: bool,
}

impl KeyChord {
    pub fn new(key: &str, primary: bool, control: bool, shift: bool, alt: bool) -> Self {
        Self {
            key: key.trim().to_ascii_lowercase(),
            primary,
            control,
            shift,
            alt,
        }
    }

    pub fn normalized(&self) -> Self {
        Self {
            key: self.key.trim().to_ascii_lowercase(),
            primary: self.primary,
            control: self.control,
            shift: self.shift,
            alt: self.alt,
        }
    }

    pub fn matches(&self, key: &str, mods: ShortcutModifiers) -> bool {
        self.key.eq_ignore_ascii_case(key)
            && self.primary == mods.primary
            && self.control == mods.control
            && self.shift == mods.shift
            && self.alt == mods.alt
    }

    #[allow(dead_code)]
    pub fn display_label(&self) -> String {
        let mut s = String::new();
        if self.control {
            s.push('⌃');
        }
        if self.alt {
            s.push('⌥');
        }
        if self.shift {
            s.push('⇧');
        }
        if self.primary {
            #[cfg(target_os = "macos")]
            s.push('⌘');
            #[cfg(not(target_os = "macos"))]
            s.push_str("Ctrl+");
        }
        s.push_str(&self.key.to_ascii_uppercase());
        s
    }
}

/// Primary + optional Alternate shortcut pair for a single command ID.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandBinding {
    pub primary: Option<KeyChord>,
    pub alternate: Option<KeyChord>,
}

/// Built-in read-only shortcut presets (plus user Custom profile).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ShortcutPresetKind {
    #[default]
    PhotoAgent,
    PhotoMechanic,
    AdobeBridge,
    Custom,
}

impl ShortcutPresetKind {
    pub const BUILTINS: [ShortcutPresetKind; 3] = [
        Self::PhotoAgent,
        Self::PhotoMechanic,
        Self::AdobeBridge,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::PhotoAgent => "Photo Agent (Default)",
            Self::PhotoMechanic => "Photo Mechanic-like",
            Self::AdobeBridge => "Adobe Bridge-like",
            Self::Custom => "Custom",
        }
    }
}

/// Customizable shortcut profile supporting primary + alternate chords per command and `.apkeys`
/// import/export with conflict & reserved-chord validation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShortcutProfile {
    pub version: u32,
    pub preset: ShortcutPresetKind,
    pub name: String,
    pub bindings: BTreeMap<String, CommandBinding>,
}

impl Default for ShortcutProfile {
    fn default() -> Self {
        Self::from_preset(ShortcutPresetKind::PhotoAgent)
    }
}

/// Guard against macOS/system-reserved chords (e.g. `Cmd+Q`, `Ctrl+F1..F8`, bare `F11`).
pub fn is_reserved_chord(chord: &KeyChord) -> bool {
    let k = chord.key.trim().to_ascii_lowercase();
    if k.is_empty() {
        return true;
    }
    if chord.primary && !chord.alt && !chord.shift && k == "q" {
        return true;
    }
    if !chord.primary && !chord.alt && !chord.shift && !chord.control && k == "f11" {
        return true;
    }
    if chord.control && matches!(k.as_str(), "f1" | "f2" | "f3" | "f4" | "f5" | "f6" | "f7" | "f8") {
        return true;
    }
    if chord.primary && k == "f5" {
        return true;
    }
    false
}

impl ShortcutProfile {
    pub fn from_preset(preset: ShortcutPresetKind) -> Self {
        let mut bindings = BTreeMap::new();
        match preset {
            ShortcutPresetKind::PhotoAgent | ShortcutPresetKind::Custom => {
                bindings.insert(
                    "auto_draft".to_string(),
                    CommandBinding {
                        primary: Some(KeyChord::new("a", true, false, true, false)),
                        alternate: None,
                    },
                );
                bindings.insert(
                    "new_tab".to_string(),
                    CommandBinding {
                        primary: Some(KeyChord::new("t", true, false, false, true)),
                        alternate: None,
                    },
                );
                bindings.insert(
                    "close_tab".to_string(),
                    CommandBinding {
                        primary: Some(KeyChord::new("w", true, false, false, false)),
                        alternate: None,
                    },
                );
            }
            ShortcutPresetKind::PhotoMechanic => {
                // Photo Mechanic-familiar alternate chords alongside defaults
                bindings.insert(
                    "open_caption".to_string(),
                    CommandBinding {
                        primary: Some(KeyChord::new("i", true, false, false, false)),
                        alternate: Some(KeyChord::new("m", true, false, true, false)),
                    },
                );
                bindings.insert(
                    "toggle_ingest".to_string(),
                    CommandBinding {
                        primary: Some(KeyChord::new("g", true, false, false, false)),
                        alternate: Some(KeyChord::new("i", true, false, true, false)),
                    },
                );
                bindings.insert(
                    "auto_draft".to_string(),
                    CommandBinding {
                        primary: Some(KeyChord::new("a", true, false, true, false)),
                        alternate: None,
                    },
                );
                bindings.insert(
                    "new_tab".to_string(),
                    CommandBinding {
                        primary: Some(KeyChord::new("t", true, false, false, true)),
                        alternate: None,
                    },
                );
                bindings.insert(
                    "close_tab".to_string(),
                    CommandBinding {
                        primary: Some(KeyChord::new("w", true, false, false, false)),
                        alternate: None,
                    },
                );
            }
            ShortcutPresetKind::AdobeBridge => {
                bindings.insert(
                    "toggle_loupe".to_string(),
                    CommandBinding {
                        primary: Some(KeyChord::new("space", false, false, false, false)),
                        alternate: Some(KeyChord::new("return", false, false, false, false)),
                    },
                );
                bindings.insert(
                    "toggle_rename".to_string(),
                    CommandBinding {
                        primary: Some(KeyChord::new("r", true, false, true, false)),
                        alternate: Some(KeyChord::new("f2", false, false, false, false)),
                    },
                );
                bindings.insert(
                    "auto_draft".to_string(),
                    CommandBinding {
                        primary: Some(KeyChord::new("a", true, false, true, false)),
                        alternate: None,
                    },
                );
                bindings.insert(
                    "new_tab".to_string(),
                    CommandBinding {
                        primary: Some(KeyChord::new("t", true, false, false, true)),
                        alternate: None,
                    },
                );
                bindings.insert(
                    "close_tab".to_string(),
                    CommandBinding {
                        primary: Some(KeyChord::new("w", true, false, false, false)),
                        alternate: None,
                    },
                );
            }
        }
        Self {
            version: 1,
            preset,
            name: preset.label().to_string(),
            bindings,
        }
    }

    /// Normalize chords and drop reserved or duplicate bindings, returning the count dropped.
    pub fn sanitize(&mut self) -> usize {
        let mut seen: HashSet<KeyChord> = HashSet::new();
        let mut dropped = 0usize;
        for binding in self.bindings.values_mut() {
            for slot in [&mut binding.primary, &mut binding.alternate] {
                if let Some(ch) = slot.take() {
                    let norm = ch.normalized();
                    if is_reserved_chord(&norm) || !seen.insert(norm.clone()) {
                        dropped += 1;
                    } else {
                        *slot = Some(norm);
                    }
                }
            }
        }
        dropped
    }

    /// Look up a command ID matching `(key, mods)` across primary and alternate bindings.
    pub fn match_action(&self, key: &str, mods: ShortcutModifiers) -> Option<ShortcutAction> {
        for (cmd_id, binding) in &self.bindings {
            let hit = binding
                .primary
                .as_ref()
                .map(|c| c.matches(key, mods))
                .unwrap_or(false)
                || binding
                    .alternate
                    .as_ref()
                    .map(|c| c.matches(key, mods))
                    .unwrap_or(false);
            if hit && let Some(act) = command_id_to_action(cmd_id) {
                return Some(act);
            }
        }
        None
    }
}

fn command_id_to_action(id: &str) -> Option<ShortcutAction> {
    match id {
        "auto_draft" => Some(ShortcutAction::AutoDraftBatch),
        "open_caption" => Some(ShortcutAction::OpenCaption),
        "toggle_ingest" => Some(ShortcutAction::ToggleIngestDrawer),
        "toggle_upload" => Some(ShortcutAction::ToggleUploadDrawer),
        "toggle_rename" => Some(ShortcutAction::ToggleRenameDrawer),
        "toggle_export" => Some(ShortcutAction::ToggleExportDrawer),
        "toggle_loupe" => Some(ShortcutAction::ToggleLoupe),
        "new_tab" => Some(ShortcutAction::NewTab),
        "close_tab" => Some(ShortcutAction::CloseTab),
        _ => None,
    }
}

pub fn load_shortcut_profile() -> ShortcutProfile {
    let path = app_config_dir().join("shortcuts.json");
    if let Ok(raw) = std::fs::read_to_string(&path)
        && let Ok(mut prof) = serde_json::from_str::<ShortcutProfile>(&raw)
    {
        prof.sanitize();
        return prof;
    }
    ShortcutProfile::default()
}

pub fn save_shortcut_profile(profile: &ShortcutProfile) {
    let dir = app_config_dir();
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(json) = serde_json::to_string_pretty(profile) {
        let _ = crate::metadata::jpeg::atomic_write(&dir.join("shortcuts.json"), json.as_bytes());
    }
}

/// Export a shortcut profile to an `.apkeys` JSON file.
pub fn export_shortcut_profile_to_path(profile: &ShortcutProfile, path: &Path) -> Result<()> {
    let json = serde_json::to_string_pretty(profile)?;
    crate::metadata::jpeg::atomic_write(path, json.as_bytes())
}

/// Import and validate an `.apkeys` shortcut file (size-capped at 256 KB, rejects newer schema
/// versions, strips reserved/duplicate chords and returns `(profile, dropped_count)`).
pub fn import_shortcut_profile_from_path(path: &Path) -> Result<(ShortcutProfile, usize)> {
    let meta = std::fs::metadata(path)?;
    if meta.len() > 256 * 1024 {
        return Err(anyhow!("Shortcut preset file exceeds 256 KB limit"));
    }
    let raw = std::fs::read_to_string(path)?;
    let mut profile: ShortcutProfile = serde_json::from_str(&raw)?;
    if profile.version == 0 || profile.version > 1 {
        return Err(anyhow!(
            "Unsupported shortcut preset version: {}",
            profile.version
        ));
    }
    let dropped = profile.sanitize();
    Ok((profile, dropped))
}

/// Resolve a keystroke honoring the active `ShortcutProfile` (primary + alternate bindings) before
/// falling back to the built-in context-aware shortcut table.
pub fn resolve_shortcut_with_profile(
    key: &str,
    key_char: Option<&str>,
    mods: ShortcutModifiers,
    ctx: ShortcutContext,
    profile: &ShortcutProfile,
) -> Option<ShortcutAction> {
    if let Some(act) = profile.match_action(key, mods) {
        return Some(act);
    }
    resolve_shortcut(key, key_char, mods, ctx)
}

/// Resolve a keystroke (when no text input is focused) into a `ShortcutAction`.
///
/// Note: Global shortcuts that also work while typing in a text field (like `Cmd/Ctrl+S`
/// and `Cmd/Ctrl+Shift+S`) are checked first in `PhotoApp::handle_key_down`, and also
/// resolved cleanly here.
pub fn resolve_shortcut(
    key: &str,
    key_char: Option<&str>,
    mods: ShortcutModifiers,
    ctx: ShortcutContext,
) -> Option<ShortcutAction> {
    let k = key.to_ascii_lowercase();
    let ch = key_char.unwrap_or("");

    // Help overlay: `?` (Shift+/) or `Cmd/Ctrl + /` or `H` (in Edit mode, `H` toggles HDR Headroom Map)
    if ch == "?"
        || (mods.primary && k == "/")
        || (!mods.primary && !mods.alt && !mods.shift && k == "h" && ctx != ShortcutContext::Edit)
        || (!mods.primary && !mods.alt && mods.shift && k == "/")
    {
        return Some(ShortcutAction::ToggleShortcutsHelp);
    }

    // Primary + Alt shortcuts (macOS Finder standard: Cmd+Option+C = Copy Pathname, Alt+Cmd+T = New Tab)
    if mods.primary && mods.alt && !mods.shift && k == "c" {
        return Some(ShortcutAction::CopyImagePaths);
    }
    if mods.primary && mods.alt && !mods.shift && k == "t" {
        return Some(ShortcutAction::NewTab);
    }

    // Control + 1..9 assigned template shortcuts (dedicated ⌃1..⌃9 on macOS, Ctrl+1..9 everywhere)
    if mods.control && !mods.alt && !mods.shift && k.len() == 1 {
        if let Some(d) = k.chars().next().and_then(|c| c.to_digit(10))
            && (1..=9).contains(&d)
        {
            return Some(ShortcutAction::ApplyTemplateShortcut(d as u8));
        }
    }

    // Primary modifier (Cmd on macOS, Ctrl on Linux/Windows) shortcuts
    if mods.primary && !mods.alt {
        return match (k.as_str(), mods.shift) {
            ("s", false) => Some(ShortcutAction::Save),
            ("s", true) => Some(ShortcutAction::SaveAndExpandVariables),
            (",", false) => Some(ShortcutAction::OpenSettings),
            ("t", false) => Some(ShortcutAction::OpenQuickTemplateModal),
            ("t", true) => Some(ShortcutAction::OpenTemplateEditor),
            ("a", false) => Some(ShortcutAction::SelectAll),
            ("a", true) => Some(ShortcutAction::AutoDraftBatch),
            ("d", false) => Some(ShortcutAction::DeselectOthers),
            ("c", false) => Some(ShortcutAction::CopyMetadata),
            ("v", false) => Some(ShortcutAction::PasteMetadata),
            ("p", true) => Some(ShortcutAction::CopyPreviousMetadata),
            ("m", true) => Some(ShortcutAction::OpenCaption),
            ("c", true) => Some(ShortcutAction::CopyEdits),
            ("v", true) => Some(ShortcutAction::PasteEdits),
            ("z", false) => Some(ShortcutAction::Undo),
            ("z", true) | ("y", false) => Some(ShortcutAction::Redo),
            ("f", false) => Some(ShortcutAction::FocusSearch),
            ("h", true) => Some(ShortcutAction::ToggleMetadataToolsDrawer),
            ("o", false) => Some(ShortcutAction::OpenFolder),
            ("w", false) => Some(ShortcutAction::CloseTab),
            ("q", false) => Some(ShortcutAction::Quit),
            ("e", false) => Some(ShortcutAction::ToggleExportDrawer),
            ("e", true) => Some(ShortcutAction::ExportSelection),
            ("i", true) => Some(ShortcutAction::ToggleIngestDrawer),
            ("u", false) => Some(ShortcutAction::ToggleUploadDrawer),
            ("r", false) => Some(ShortcutAction::RefreshFolder),
            ("r", true) => Some(ShortcutAction::ToggleRenameDrawer),
            ("1", false) => Some(ShortcutAction::ApplyTemplateSlot(0)),
            ("2", false) => Some(ShortcutAction::ApplyTemplateSlot(1)),
            ("3", false) => Some(ShortcutAction::ApplyTemplateSlot(2)),
            ("4", false) => Some(ShortcutAction::ApplyTemplateSlot(3)),
            ("5", false) => Some(ShortcutAction::ApplyTemplateSlot(4)),
            ("6", false) => Some(ShortcutAction::ApplyTemplateSlot(5)),
            ("7", false) => Some(ShortcutAction::ApplyTemplateSlot(6)),
            ("8", false) => Some(ShortcutAction::ApplyTemplateSlot(7)),
            ("9", false) => Some(ShortcutAction::ApplyTemplateSlot(8)),
            ("\\", false) => Some(ShortcutAction::ToggleSidebar),
            ("i", false) => Some(ShortcutAction::ToggleInspector),
            ("backspace", false) | ("delete", false) => Some(ShortcutAction::TrashSelection),
            ("=", _) | ("+", _) => Some(ShortcutAction::ZoomInOrGridLarger),
            ("-", _) => Some(ShortcutAction::ZoomOutOrGridSmaller),
            ("0", false) => Some(ShortcutAction::ToggleZoom),
            _ => None,
        };
    }

    // Alt / Option quick-filtering shortcuts (Alt+0..5 stars, Alt+6..9 colors, Alt+X clear filters)
    if mods.alt && !mods.primary {
        return match k.as_str() {
            "0" => Some(ShortcutAction::FilterMinRating(0)),
            "1" => Some(ShortcutAction::FilterMinRating(1)),
            "2" => Some(ShortcutAction::FilterMinRating(2)),
            "3" => Some(ShortcutAction::FilterMinRating(3)),
            "4" => Some(ShortcutAction::FilterMinRating(4)),
            "5" => Some(ShortcutAction::FilterMinRating(5)),
            "6" => Some(ShortcutAction::FilterColor(ColorLabel::Red)),
            "7" => Some(ShortcutAction::FilterColor(ColorLabel::Yellow)),
            "8" => Some(ShortcutAction::FilterColor(ColorLabel::Green)),
            "9" => Some(ShortcutAction::FilterColor(ColorLabel::Blue)),
            "x" => Some(ShortcutAction::ClearFilters),
            "n" => Some(ShortcutAction::FixNextMetadataIssue),
            "backspace" | "delete" => Some(ShortcutAction::ToggleRejectFlag),
            _ => None,
        };
    }

    // Navigation arrows (Shift extends selection in Browser)
    match k.as_str() {
        "left" => {
            return Some(ShortcutAction::NavLeft {
                extend: mods.shift && ctx == ShortcutContext::Browser,
            });
        }
        "right" => {
            return Some(ShortcutAction::NavRight {
                extend: mods.shift && ctx == ShortcutContext::Browser,
            });
        }
        "up" => {
            return Some(ShortcutAction::NavUp {
                extend: mods.shift && ctx == ShortcutContext::Browser,
            });
        }
        "down" => {
            return Some(ShortcutAction::NavDown {
                extend: mods.shift && ctx == ShortcutContext::Browser,
            });
        }
        "home" => return Some(ShortcutAction::NavFirst),
        "end" => return Some(ShortcutAction::NavLast),
        "escape" => return Some(ShortcutAction::Escape),
        _ => {}
    }

    // Shift-modified bare shortcuts (extended color labels, auto-advance, sort direction)
    if mods.shift && !mods.primary && !mods.alt {
        match (k.as_str(), ch) {
            ("0", _) | (_, ")") => return Some(ShortcutAction::SetColor(ColorLabel::None)),
            ("6", _) | (_, "^") => return Some(ShortcutAction::SetColor(ColorLabel::Orange)),
            ("7", _) | (_, "&") => return Some(ShortcutAction::SetColor(ColorLabel::Cyan)),
            ("8", _) | (_, "*") => return Some(ShortcutAction::SetColor(ColorLabel::Purple)),
            ("9", _) | (_, "(") => return Some(ShortcutAction::SetColor(ColorLabel::Pink)),
            ("a", _) => return Some(ShortcutAction::ToggleAutoAdvance),
            ("c", _) => return Some(ShortcutAction::OpenCaption),
            ("x", _) => return Some(ShortcutAction::ToggleRejectFlag),
            ("s", _) => return Some(ShortcutAction::ToggleSortDirection),
            ("k", _) => return Some(ShortcutAction::ToggleKeywordsDrawer),
            ("t", _) => return Some(ShortcutAction::ToggleTeamsDrawer),
            ("f", _) => return Some(ShortcutAction::ToggleExpandedFaceView),
            ("v", _) => return Some(ShortcutAction::SortBySimilarity),
            ("i", _) => return Some(ShortcutAction::ToggleInspector),
            ("w", _) if ctx == ShortcutContext::Edit => {
                return Some(ShortcutAction::ToggleWbEyedropper);
            }
            ("\\", _) | (_, "|") if ctx == ShortcutContext::Edit => {
                return Some(ShortcutAction::ToggleBeforeAfterSplit);
            }
            ("=", _) | ("+", _) | (_, "+") => return Some(ShortcutAction::ZoomInOrGridLarger),
            _ => {}
        }
    }

    // Bare (unmodified) photojournalism culling & editing hotkeys
    if !mods.primary && !mods.alt && !mods.shift {
        match k.as_str() {
            // Star ratings (Photo Mechanic / Bridge / Lightroom standard)
            "0" => return Some(ShortcutAction::SetRating(0)),
            "1" => return Some(ShortcutAction::SetRating(1)),
            "2" => return Some(ShortcutAction::SetRating(2)),
            "3" => return Some(ShortcutAction::SetRating(3)),
            "4" => return Some(ShortcutAction::SetRating(4)),
            "5" => return Some(ShortcutAction::SetRating(5)),

            // Color labels
            "6" => return Some(ShortcutAction::SetColor(ColorLabel::Red)),
            "7" => return Some(ShortcutAction::SetColor(ColorLabel::Yellow)),
            "8" => return Some(ShortcutAction::SetColor(ColorLabel::Green)),
            "9" => return Some(ShortcutAction::SetColor(ColorLabel::Blue)),

            // View modes
            "space" => return Some(ShortcutAction::ToggleLoupe),
            "enter" | "d" => return Some(ShortcutAction::OpenEdit),
            "g" => return Some(ShortcutAction::OpenBrowser),
            "c" => return Some(ShortcutAction::ToggleCompare),
            "tab" if ctx == ShortcutContext::Compare => {
                return Some(ShortcutAction::SwapCompareCandidate);
            }

            // Culling / Trash (in Edit mode, X flips the brush between Add and Erase)
            "x" if ctx == ShortcutContext::Edit => return Some(ShortcutAction::ToggleBrushErase),
            "x" | "delete" | "backspace" => return Some(ShortcutAction::TrashSelection),

            // Metadata focus & drawers (in Edit mode, K toggles Crop tool)
            "/" => return Some(ShortcutAction::FocusSearch),
            "m" => return Some(ShortcutAction::FocusHeadline),
            "k" if ctx == ShortcutContext::Edit => return Some(ShortcutAction::ToggleCropTool),
            "k" => return Some(ShortcutAction::FocusAddKeyword),
            "p" => return Some(ShortcutAction::FocusAddPerson),
            "t" => return Some(ShortcutAction::ToggleTemplatesDrawer),
            "v" => return Some(ShortcutAction::ToggleVariablesDrawer),

            // Geometry, zoom & editing
            "[" => return Some(ShortcutAction::RotateCcw),
            "]" => return Some(ShortcutAction::RotateCw),
            "\\" => return Some(ShortcutAction::ToggleBeforeAfter),
            "j" if ctx == ShortcutContext::Edit => return Some(ShortcutAction::ToggleClippingOverlay),
            "h" if ctx == ShortcutContext::Edit => return Some(ShortcutAction::ToggleHdrVisualize),
            "a" if ctx == ShortcutContext::Edit => return Some(ShortcutAction::AutoTone),
            "r" if ctx == ShortcutContext::Edit => return Some(ShortcutAction::ResetEdits),
            "z" => return Some(ShortcutAction::ToggleZoom),
            "=" | "+" => return Some(ShortcutAction::ZoomInOrGridLarger),
            "-" => return Some(ShortcutAction::ZoomOutOrGridSmaller),
            "e" => return Some(ShortcutAction::ToggleExportDrawer),
            "u" => return Some(ShortcutAction::ToggleUploadDrawer),
            "f2" => return Some(ShortcutAction::ToggleRenameDrawer),

            // Panels, sorting & folder
            "b" => return Some(ShortcutAction::ToggleSidebar),
            "i" => {
                return Some(match ctx {
                    ShortcutContext::Loupe | ShortcutContext::Compare => {
                        ShortcutAction::ToggleInfoHud
                    }
                    ShortcutContext::Browser
                    | ShortcutContext::Caption
                    | ShortcutContext::Faces
                    | ShortcutContext::Edit => {
                        ShortcutAction::ToggleInspector
                    }
                });
            }
            "f" => return Some(ShortcutAction::ToggleFaceUi),
            "w" => return Some(ShortcutAction::CycleScopeMode),
            "s" => return Some(ShortcutAction::CycleSortField),
            "o" => return Some(ShortcutAction::OpenFolder),
            _ => {}
        }
    }

    None
}

/// Entry displayed inside the interactive Keyboard Shortcuts Cheatsheet modal.
#[derive(Debug, Clone, Copy)]
pub struct ShortcutDoc {
    pub keys: &'static str,
    pub description: &'static str,
}

#[derive(Debug, Clone, Copy)]
pub struct ShortcutGroup {
    pub title: &'static str,
    pub items: &'static [ShortcutDoc],
}

pub const SHORTCUT_GROUPS: &[ShortcutGroup] = &[
    ShortcutGroup {
        title: "Views & Navigation",
        items: &[
            ShortcutDoc {
                keys: "Space",
                description: "Toggle Loupe full-screen preview",
            },
            ShortcutDoc {
                keys: "D / Enter",
                description: "Open photo in Edit mode",
            },
            ShortcutDoc {
                keys: "C",
                description: "Toggle Side-by-Side Compare mode",
            },
            ShortcutDoc {
                keys: "Shift + C",
                description: "Open fast Caption Workspace (walkthrough & validation)",
            },
            ShortcutDoc {
                keys: "G / Esc",
                description: "Return to Browser Grid (or close overlay)",
            },
            ShortcutDoc {
                keys: "← → ↑ ↓",
                description: "Navigate photos (grid-aware in Browser)",
            },
            ShortcutDoc {
                keys: "Shift + Arrows",
                description: "Extend multi-selection in Browser",
            },
            ShortcutDoc {
                keys: "Home / End",
                description: "Jump to first / last photo",
            },
            ShortcutDoc {
                keys: "Tab (Compare)",
                description: "Promote candidate to pinned Select",
            },
        ],
    },
    ShortcutGroup {
        title: "Culling, Ratings & Trash",
        items: &[
            ShortcutDoc {
                keys: "0 – 5",
                description: "Set star rating (0 clears; saves to XMP)",
            },
            ShortcutDoc {
                keys: "6 – 9",
                description: "Set color label (Red / Yellow / Green / Blue)",
            },
            ShortcutDoc {
                keys: "Shift + 6–9 / 0",
                description: "Orange / Cyan / Purple / Pink / Clear label",
            },
            ShortcutDoc {
                keys: "Shift + A",
                description: "Toggle Auto-Advance after rating/labeling",
            },
            ShortcutDoc {
                keys: "X / Backspace",
                description: "Move selected photo(s) to reversible Trash",
            },
            ShortcutDoc {
                keys: "Cmd/Ctrl + Z",
                description: "Undo Trash restore or last Edit change",
            },
            ShortcutDoc {
                keys: "Alt + 0–5 / 6–9",
                description: "Quick-filter by min stars or color label",
            },
            ShortcutDoc {
                keys: "Alt + X",
                description: "Clear all active filters",
            },
        ],
    },
    ShortcutGroup {
        title: "Metadata, Variables & Templates",
        items: &[
            ShortcutDoc {
                keys: "Cmd/Ctrl + S",
                description: "Save IPTC/XMP metadata (or edits in Edit)",
            },
            ShortcutDoc {
                keys: "Cmd/Ctrl + Shift + H",
                description: "Batch Find & Replace / Shift Date & Time",
            },
            ShortcutDoc {
                keys: "Cmd/Ctrl + Shift + S",
                description: "Save & Expand {variables} on selection",
            },
            ShortcutDoc {
                keys: "Cmd/Ctrl + Enter",
                description: "Save Metadata & Advance to Next photo (Caption flow)",
            },
            ShortcutDoc {
                keys: "Cmd/Ctrl + Shift + P",
                description: "Copy Previous photo's metadata into current photo",
            },
            ShortcutDoc {
                keys: "Alt + N",
                description: "Jump to Next photo missing required editorial metadata",
            },
            ShortcutDoc {
                keys: "Cmd/Ctrl + C / V",
                description: "Copy / Paste IPTC metadata",
            },
            ShortcutDoc {
                keys: "Cmd/Ctrl + Alt + C",
                description: "Copy selected image file path(s) to clipboard",
            },
            ShortcutDoc {
                keys: "M / K / P",
                description: "Focus Headline / Keyword / Person input",
            },
            ShortcutDoc {
                keys: "Tab / Shift + Tab",
                description: "Next / Previous field in Metadata Inspector",
            },
            ShortcutDoc {
                keys: "/ or Cmd/Ctrl + F",
                description: "Focus metadata search bar",
            },
            ShortcutDoc {
                keys: "T / V / Shift+K / Shift+T",
                description: "Toggle Templates / Variables / Keywords / Team Manager drawer",
            },
            ShortcutDoc {
                keys: "Cmd/Ctrl + ,",
                description: "Open Settings window (General, Metadata, Templates, Keywords, Faces, Import)",
            },
            ShortcutDoc {
                keys: "Cmd/Ctrl + T / Shift+T",
                description: "Quick-Apply Template palette / Open Full Template Editor",
            },
            ShortcutDoc {
                keys: "Control + 1–9",
                description: "Apply metadata template assigned to shortcut slot ⌃1–⌃9",
            },
            ShortcutDoc {
                keys: "F2 / Cmd+Shift+R",
                description: "Open Batch Rename drawer (syncs XMP & pairs)",
            },
            ShortcutDoc {
                keys: "Cmd/Ctrl + A / D",
                description: "Select all visible / Deselect extras",
            },
        ],
    },
    ShortcutGroup {
        title: "Editing, Zoom & Export",
        items: &[
            ShortcutDoc {
                keys: "[ / ]",
                description: "Rotate 90° CCW / CW (saves to XMP)",
            },
            ShortcutDoc {
                keys: "\\ / Shift+\\",
                description: "Toggle Before / After (Full or Split Wipe in Edit)",
            },
            ShortcutDoc {
                keys: "J / K / Shift+W (Edit)",
                description: "Clipping Overlay / Interactive Crop / WB Eyedropper",
            },
            ShortcutDoc {
                keys: "Hold Q / Y / L / N (Edit)",
                description: "Speed Edit: hold + glide mouse or scroll for Exposure / Temp / Clarity / NR (Alt+key for all sliders; tap Q to pin HUD)",
            },
            ShortcutDoc {
                keys: "A (Edit)",
                description: "Auto Tone (exposure, contrast, whites/blacks)",
            },
            ShortcutDoc {
                keys: "R (Edit)",
                description: "Reset all edits to default",
            },
            ShortcutDoc {
                keys: "X (Edit)",
                description: "Invert Brush mode (Add ↔ Erase)",
            },
            ShortcutDoc {
                keys: "Cmd/Ctrl + Shift + C/V",
                description: "Copy / Paste Edit adjustments to selection",
            },
            ShortcutDoc {
                keys: "Cmd/Ctrl + Shift + Z",
                description: "Redo Edit adjustment",
            },
            ShortcutDoc {
                keys: "Z / + / -",
                description: "Toggle 100% Zoom / Zoom in-out (or Grid size)",
            },
            ShortcutDoc {
                keys: "E / Cmd+Shift+E",
                description: "Open Export Studio / Quick Export with preset",
            },
        ],
    },
    ShortcutGroup {
        title: "Workspace & Panels",
        items: &[
            ShortcutDoc {
                keys: "B / Cmd/Ctrl + \\",
                description: "Toggle Left Sidebar",
            },
            ShortcutDoc {
                keys: "I / Cmd/Ctrl + I",
                description: "Toggle Loupe HUD or Right Inspector",
            },
            ShortcutDoc {
                keys: "F / Shift+F",
                description: "Toggle Face Bar (or Loupe Boxes) / Expanded Face Group View",
            },
            ShortcutDoc {
                keys: "W",
                description: "Cycle Scopes (Waveform → Parade → Vectorscope → Histogram)",
            },
            ShortcutDoc {
                keys: "S / Shift+S / Shift+V",
                description: "Cycle Sort / Reverse order / Sort by Similarity",
            },
            ShortcutDoc {
                keys: "Cmd/Ctrl + Shift + I",
                description: "Open Photo Ingest / Import from folder or card",
            },
            ShortcutDoc {
                keys: "U / Cmd/Ctrl + U",
                description: "Open Upload & Delivery Queue (Local / FTP / FTPS / SFTP)",
            },
            ShortcutDoc {
                keys: "O / Cmd/Ctrl + R",
                description: "Open Folder / Refresh current folder",
            },
            ShortcutDoc {
                keys: "? or H",
                description: "Show / Hide this Keyboard Shortcuts sheet",
            },
            ShortcutDoc {
                keys: "Cmd/Ctrl + Q",
                description: "Quit Aagedal Photo Agent",
            },
        ],
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_culling_ratings_and_extended_colors() {
        let bare = ShortcutModifiers::default();
        let shift = ShortcutModifiers {
            shift: true,
            ..Default::default()
        };
        let alt = ShortcutModifiers {
            alt: true,
            ..Default::default()
        };

        assert_eq!(
            resolve_shortcut("3", Some("3"), bare, ShortcutContext::Loupe),
            Some(ShortcutAction::SetRating(3))
        );
        assert_eq!(
            resolve_shortcut("6", Some("6"), bare, ShortcutContext::Browser),
            Some(ShortcutAction::SetColor(ColorLabel::Red))
        );
        assert_eq!(
            resolve_shortcut("8", Some("*"), shift, ShortcutContext::Browser),
            Some(ShortcutAction::SetColor(ColorLabel::Purple))
        );
        assert_eq!(
            resolve_shortcut("4", None, alt, ShortcutContext::Browser),
            Some(ShortcutAction::FilterMinRating(4))
        );
        assert_eq!(
            resolve_shortcut("x", Some("x"), bare, ShortcutContext::Loupe),
            Some(ShortcutAction::TrashSelection)
        );
        assert_eq!(
            resolve_shortcut("x", Some("x"), bare, ShortcutContext::Edit),
            Some(ShortcutAction::ToggleBrushErase)
        );
    }

    #[test]
    fn distinguishes_modified_and_context_specific_shortcuts() {
        let primary = ShortcutModifiers {
            primary: true,
            ..Default::default()
        };
        let primary_shift = ShortcutModifiers {
            primary: true,
            shift: true,
            ..Default::default()
        };
        let bare = ShortcutModifiers::default();

        assert_eq!(
            resolve_shortcut("r", None, primary, ShortcutContext::Edit),
            Some(ShortcutAction::RefreshFolder)
        );
        assert_eq!(
            resolve_shortcut("r", Some("r"), bare, ShortcutContext::Edit),
            Some(ShortcutAction::ResetEdits)
        );
        assert_eq!(
            resolve_shortcut("r", Some("r"), bare, ShortcutContext::Browser),
            None
        );
        assert_eq!(
            resolve_shortcut("c", None, primary_shift, ShortcutContext::Browser),
            Some(ShortcutAction::CopyEdits)
        );
        assert_eq!(
            resolve_shortcut("i", Some("i"), bare, ShortcutContext::Loupe),
            Some(ShortcutAction::ToggleInfoHud)
        );
        assert_eq!(
            resolve_shortcut("i", Some("i"), bare, ShortcutContext::Browser),
            Some(ShortcutAction::ToggleInspector)
        );
        assert_eq!(
            resolve_shortcut("/", Some("?"), ShortcutModifiers { shift: true, ..Default::default() }, ShortcutContext::Browser),
            Some(ShortcutAction::ToggleShortcutsHelp)
        );
        assert_eq!(
            resolve_shortcut("1", None, primary, ShortcutContext::Browser),
            Some(ShortcutAction::ApplyTemplateSlot(0))
        );
        assert_eq!(
            resolve_shortcut("r", None, primary_shift, ShortcutContext::Browser),
            Some(ShortcutAction::ToggleRenameDrawer)
        );
        assert_eq!(
            resolve_shortcut("e", None, primary, ShortcutContext::Browser),
            Some(ShortcutAction::ToggleExportDrawer)
        );
        assert_eq!(
            resolve_shortcut("e", None, primary_shift, ShortcutContext::Browser),
            Some(ShortcutAction::ExportSelection)
        );
        assert_eq!(
            resolve_shortcut("v", None, ShortcutModifiers { shift: true, ..Default::default() }, ShortcutContext::Browser),
            Some(ShortcutAction::SortBySimilarity)
        );
        assert_eq!(
            resolve_shortcut(
                "c",
                None,
                ShortcutModifiers {
                    primary: true,
                    alt: true,
                    shift: false,
                    ..Default::default()
                },
                ShortcutContext::Browser
            ),
            Some(ShortcutAction::CopyImagePaths)
        );
        assert_eq!(
            resolve_shortcut("q", None, primary, ShortcutContext::Browser),
            Some(ShortcutAction::Quit)
        );
        // New Caption, Culling & Develop shortcuts
        assert_eq!(
            resolve_shortcut("c", None, ShortcutModifiers { shift: true, ..Default::default() }, ShortcutContext::Browser),
            Some(ShortcutAction::OpenCaption)
        );
        assert_eq!(
            resolve_shortcut("x", None, ShortcutModifiers { shift: true, ..Default::default() }, ShortcutContext::Loupe),
            Some(ShortcutAction::ToggleRejectFlag)
        );
        assert_eq!(
            resolve_shortcut("p", None, primary_shift, ShortcutContext::Caption),
            Some(ShortcutAction::CopyPreviousMetadata)
        );
        assert_eq!(
            resolve_shortcut("n", None, ShortcutModifiers { alt: true, ..Default::default() }, ShortcutContext::Caption),
            Some(ShortcutAction::FixNextMetadataIssue)
        );
        assert_eq!(
            resolve_shortcut("k", None, ShortcutModifiers::default(), ShortcutContext::Edit),
            Some(ShortcutAction::ToggleCropTool)
        );
        assert_eq!(
            resolve_shortcut("k", None, ShortcutModifiers::default(), ShortcutContext::Browser),
            Some(ShortcutAction::FocusAddKeyword)
        );
        assert_eq!(
            resolve_shortcut("j", None, ShortcutModifiers::default(), ShortcutContext::Edit),
            Some(ShortcutAction::ToggleClippingOverlay)
        );
        assert_eq!(
            resolve_shortcut("h", None, ShortcutModifiers::default(), ShortcutContext::Edit),
            Some(ShortcutAction::ToggleHdrVisualize)
        );
        assert_eq!(
            resolve_shortcut(
                "f",
                None,
                ShortcutModifiers {
                    shift: true,
                    ..Default::default()
                },
                ShortcutContext::Browser
            ),
            Some(ShortcutAction::ToggleExpandedFaceView)
        );
        assert_eq!(
            resolve_shortcut(
                "t",
                None,
                ShortcutModifiers {
                    shift: true,
                    ..Default::default()
                },
                ShortcutContext::Browser
            ),
            Some(ShortcutAction::ToggleTeamsDrawer)
        );
        assert_eq!(
            resolve_shortcut(
                "t",
                None,
                ShortcutModifiers {
                    primary: true,
                    ..Default::default()
                },
                ShortcutContext::Browser
            ),
            Some(ShortcutAction::OpenQuickTemplateModal)
        );
        assert_eq!(
            resolve_shortcut(
                "3",
                None,
                ShortcutModifiers {
                    control: true,
                    ..Default::default()
                },
                ShortcutContext::Browser
            ),
            Some(ShortcutAction::ApplyTemplateShortcut(3))
        );
    }

    #[test]
    fn shortcut_profile_presets_alternates_and_apkeys_import_hardening() {
        let pm = ShortcutProfile::from_preset(ShortcutPresetKind::PhotoMechanic);
        let primary = ShortcutModifiers {
            primary: true,
            ..Default::default()
        };
        // Photo Mechanic preset binds Cmd+G to Ingest (primary) and Cmd+Shift+I (alternate)
        assert_eq!(
            resolve_shortcut_with_profile("g", None, primary, ShortcutContext::Browser, &pm),
            Some(ShortcutAction::ToggleIngestDrawer)
        );
        assert_eq!(
            resolve_shortcut_with_profile(
                "i",
                None,
                ShortcutModifiers {
                    primary: true,
                    shift: true,
                    ..Default::default()
                },
                ShortcutContext::Browser,
                &pm
            ),
            Some(ShortcutAction::ToggleIngestDrawer)
        );

        // Sanitize drops reserved Cmd+Q and duplicate chords
        let mut custom = ShortcutProfile::from_preset(ShortcutPresetKind::Custom);
        custom.bindings.insert(
            "toggle_export".to_string(),
            CommandBinding {
                primary: Some(KeyChord::new("q", true, false, false, false)), // reserved!
                alternate: Some(KeyChord::new("a", true, false, true, false)), // duplicates auto_draft!
            },
        );
        let dropped = custom.sanitize();
        assert_eq!(dropped, 2);
        assert!(custom.bindings["toggle_export"].primary.is_none());
        assert!(custom.bindings["toggle_export"].alternate.is_none());

        // .apkeys roundtrip + version rejection
        let tmp = std::env::temp_dir().join(format!(
            "apa_shortcuts_{}.apkeys",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        export_shortcut_profile_to_path(&pm, &tmp).unwrap();
        let (reloaded, d) = import_shortcut_profile_from_path(&tmp).unwrap();
        assert_eq!(d, 0);
        assert_eq!(reloaded.preset, ShortcutPresetKind::PhotoMechanic);
        let _ = std::fs::remove_file(&tmp);
    }
}
