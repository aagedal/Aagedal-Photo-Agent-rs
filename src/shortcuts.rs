use crate::metadata::ColorLabel;
use crate::templates::app_config_dir;
use anyhow::{Result, anyhow};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

/// Active UI view mode used to disambiguate context-sensitive keyboard shortcuts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortcutContext {
    Planning,
    Browser,
    Loupe,
    Compare,
    Caption,
    Deliver,
    Analysis,
    Faces,
    Edit,
}

/// Canonical keystroke modifiers (SwiftUI's `KeyboardShortcutModifiers`) of a GPUI key event.
///
/// Build these with [`ShortcutModifiers::from_gpui`], never by hand from `gpui::Modifiers`:
/// Control is never folded into Command on macOS.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ShortcutModifiers {
    /// Canonical Command: ⌘ on macOS, Ctrl on Linux/Windows.
    pub primary: bool,
    /// Canonical Control: ⌃ on macOS, Super / Windows key on Linux/Windows.
    pub control: bool,
    pub shift: bool,
    /// Option on macOS, Alt elsewhere.
    pub alt: bool,
}

impl ShortcutModifiers {
    /// The platform-canonical modifiers of a GPUI event (see [`crate::keyboard::chord`]).
    pub fn from_gpui(m: &gpui::Modifiers) -> Self {
        Self::from_mods(crate::keyboard::canonical_modifiers(m))
    }

    pub fn from_mods(m: crate::keyboard::KeyMods) -> Self {
        Self {
            primary: m.command(),
            control: m.control(),
            shift: m.shift(),
            alt: m.option(),
        }
    }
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
    /// SwiftUI ⌃⇧P: append the previous photo's people to Person Shown only.
    CopyPreviousPeopleOnly,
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
    ToggleMaskOverlay,
    CycleMaskOverlayStyle,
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
        "open_edit" => Some(ShortcutAction::OpenEdit),
        "open_browser" => Some(ShortcutAction::OpenBrowser),
        "toggle_compare" => Some(ShortcutAction::ToggleCompare),
        "toggle_loupe" => Some(ShortcutAction::ToggleLoupe),
        "toggle_auto_advance" => Some(ShortcutAction::ToggleAutoAdvance),
        "toggle_reject" => Some(ShortcutAction::ToggleRejectFlag),
        "trash_selection" => Some(ShortcutAction::TrashSelection),
        "toggle_ingest" => Some(ShortcutAction::ToggleIngestDrawer),
        "toggle_upload" => Some(ShortcutAction::ToggleUploadDrawer),
        "toggle_rename" => Some(ShortcutAction::ToggleRenameDrawer),
        "toggle_export" => Some(ShortcutAction::ToggleExportDrawer),
        "toggle_templates" => Some(ShortcutAction::ToggleTemplatesDrawer),
        "toggle_keywords" => Some(ShortcutAction::ToggleKeywordsDrawer),
        "toggle_teams" => Some(ShortcutAction::ToggleTeamsDrawer),
        "toggle_face_view" => Some(ShortcutAction::ToggleExpandedFaceView),
        "auto_tone" => Some(ShortcutAction::AutoTone),
        "toggle_before_after" => Some(ShortcutAction::ToggleBeforeAfter),
        "toggle_clipping" => Some(ShortcutAction::ToggleClippingOverlay),
        "toggle_mask_overlay" => Some(ShortcutAction::ToggleMaskOverlay),
        "cycle_mask_overlay_style" => Some(ShortcutAction::CycleMaskOverlayStyle),
        "toggle_crop" => Some(ShortcutAction::ToggleCropTool),
        "toggle_wb_eyedropper" => Some(ShortcutAction::ToggleWbEyedropper),
        "cycle_scope" => Some(ShortcutAction::CycleScopeMode),
        "new_tab" => Some(ShortcutAction::NewTab),
        "close_tab" => Some(ShortcutAction::CloseTab),
        _ => None,
    }
}

/// Visual color category for keycaps in the interactive keyboard layout map.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortcutCategory {
    Navigation,
    Culling,
    Metadata,
    Editing,
    Workspace,
}

impl ShortcutCategory {
    pub const ALL: [Self; 5] = [
        Self::Navigation,
        Self::Culling,
        Self::Metadata,
        Self::Editing,
        Self::Workspace,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Navigation => "Navigation",
            Self::Culling => "Culling",
            Self::Metadata => "Metadata",
            Self::Editing => "Editing",
            Self::Workspace => "Workspace",
        }
    }

    pub fn fill_hex(self) -> u32 {
        match self {
            Self::Navigation => 0x1e3a5f,
            Self::Culling => 0x5c3a14,
            Self::Metadata => 0x194632,
            Self::Editing => 0x3b225c,
            Self::Workspace => 0x16424a,
        }
    }

    pub fn border_hex(self) -> u32 {
        match self {
            Self::Navigation => 0x3b82f6,
            Self::Culling => 0xf59e0b,
            Self::Metadata => 0x10b981,
            Self::Editing => 0xa855f7,
            Self::Workspace => 0x06b6d4,
        }
    }
}

/// Physical keyboard geometry selectable in the interactive Shortcut Manager.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KeyboardLayoutKind {
    #[default]
    Ansi,
    Iso,
}

impl KeyboardLayoutKind {
    pub const ALL: [Self; 2] = [Self::Ansi, Self::Iso];

    pub fn label(self) -> &'static str {
        match self {
            Self::Ansi => "ANSI (US)",
            Self::Iso => "ISO (EU / Nordic)",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct KeyCapDef {
    /// Canonical lowercase key code matching GPUI `Keystroke::key` (e.g. `"a"`, `"space"`, `"left"`).
    pub code: &'static str,
    /// Display legend printed on the keycap.
    pub label: &'static str,
    /// Relative width in standard 1U keycap units (e.g. `1.0` = letter, `2.0` = backspace, `6.0` = space).
    pub width_u: f32,
}

pub fn keyboard_rows(layout: KeyboardLayoutKind) -> Vec<Vec<KeyCapDef>> {
    let k = |code: &'static str, label: &'static str, width_u: f32| KeyCapDef {
        code,
        label,
        width_u,
    };
    let row1 = vec![
        k("`", "`", 1.0),
        k("1", "1", 1.0),
        k("2", "2", 1.0),
        k("3", "3", 1.0),
        k("4", "4", 1.0),
        k("5", "5", 1.0),
        k("6", "6", 1.0),
        k("7", "7", 1.0),
        k("8", "8", 1.0),
        k("9", "9", 1.0),
        k("0", "0", 1.0),
        k("-", "-", 1.0),
        k("=", "=", 1.0),
        k("backspace", "⌫", 1.8),
    ];
    let row2 = match layout {
        KeyboardLayoutKind::Ansi => vec![
            k("tab", "Tab", 1.4),
            k("q", "Q", 1.0),
            k("w", "W", 1.0),
            k("e", "E", 1.0),
            k("r", "R", 1.0),
            k("t", "T", 1.0),
            k("y", "Y", 1.0),
            k("u", "U", 1.0),
            k("i", "I", 1.0),
            k("o", "O", 1.0),
            k("p", "P", 1.0),
            k("[", "[", 1.0),
            k("]", "]", 1.0),
            k("\\", "\\", 1.4),
        ],
        KeyboardLayoutKind::Iso => vec![
            k("tab", "Tab", 1.4),
            k("q", "Q", 1.0),
            k("w", "W", 1.0),
            k("e", "E", 1.0),
            k("r", "R", 1.0),
            k("t", "T", 1.0),
            k("y", "Y", 1.0),
            k("u", "U", 1.0),
            k("i", "I", 1.0),
            k("o", "O", 1.0),
            k("p", "P", 1.0),
            k("[", "Å/[", 1.0),
            k("]", "¨/]", 1.0),
            k("return", "↵", 1.4),
        ],
    };
    let row3 = match layout {
        KeyboardLayoutKind::Ansi => vec![
            k("escape", "Esc", 1.65),
            k("a", "A", 1.0),
            k("s", "S", 1.0),
            k("d", "D", 1.0),
            k("f", "F", 1.0),
            k("g", "G", 1.0),
            k("h", "H", 1.0),
            k("j", "J", 1.0),
            k("k", "K", 1.0),
            k("l", "L", 1.0),
            k(";", ";", 1.0),
            k("'", "'", 1.0),
            k("return", "Return", 2.15),
        ],
        KeyboardLayoutKind::Iso => vec![
            k("escape", "Esc", 1.65),
            k("a", "A", 1.0),
            k("s", "S", 1.0),
            k("d", "D", 1.0),
            k("f", "F", 1.0),
            k("g", "G", 1.0),
            k("h", "H", 1.0),
            k("j", "J", 1.0),
            k("k", "K", 1.0),
            k("l", "L", 1.0),
            k(";", "Ø/;", 1.0),
            k("'", "Æ/'", 1.0),
            k("\\", "'/\\", 1.0),
            k("return", "Return", 1.15),
        ],
    };
    let row4 = match layout {
        KeyboardLayoutKind::Ansi => vec![
            k("f2", "F2", 1.9),
            k("z", "Z", 1.0),
            k("x", "X", 1.0),
            k("c", "C", 1.0),
            k("v", "V", 1.0),
            k("b", "B", 1.0),
            k("n", "N", 1.0),
            k("m", "M", 1.0),
            k(",", ",", 1.0),
            k(".", ".", 1.0),
            k("/", "/", 1.0),
            k("up", "↑", 1.0),
            k("delete", "Del", 1.9),
        ],
        KeyboardLayoutKind::Iso => vec![
            k("f2", "F2", 1.25),
            k("<", "< >", 0.9),
            k("z", "Z", 1.0),
            k("x", "X", 1.0),
            k("c", "C", 1.0),
            k("v", "V", 1.0),
            k("b", "B", 1.0),
            k("n", "N", 1.0),
            k("m", "M", 1.0),
            k(",", ",", 1.0),
            k(".", ".", 1.0),
            k("/", "/", 1.0),
            k("up", "↑", 1.0),
            k("delete", "Del", 1.65),
        ],
    };
    let row5 = vec![
        k("home", "Home", 1.5),
        k("end", "End", 1.5),
        k("space", "Space (Loupe)", 6.8),
        k("left", "←", 1.3),
        k("down", "↓", 1.3),
        k("right", "→", 1.4),
    ];
    vec![row1, row2, row3, row4, row5]
}

#[derive(Debug, Clone, Copy)]
pub struct CustomizableCommand {
    pub id: &'static str,
    pub label: &'static str,
    pub category: ShortcutCategory,
}

pub const CUSTOMIZABLE_COMMANDS: &[CustomizableCommand] = &[
    CustomizableCommand { id: "toggle_loupe", label: "Toggle Loupe Preview", category: ShortcutCategory::Navigation },
    CustomizableCommand { id: "open_edit", label: "Open Edit / Develop", category: ShortcutCategory::Navigation },
    CustomizableCommand { id: "open_caption", label: "Open Caption Workspace", category: ShortcutCategory::Navigation },
    CustomizableCommand { id: "toggle_compare", label: "Toggle Compare Mode", category: ShortcutCategory::Navigation },
    CustomizableCommand { id: "new_tab", label: "New Browser Tab", category: ShortcutCategory::Workspace },
    CustomizableCommand { id: "close_tab", label: "Close Browser Tab", category: ShortcutCategory::Workspace },
    CustomizableCommand { id: "toggle_auto_advance", label: "Toggle Auto-Advance", category: ShortcutCategory::Culling },
    CustomizableCommand { id: "toggle_reject", label: "Toggle Reject Flag", category: ShortcutCategory::Culling },
    CustomizableCommand { id: "trash_selection", label: "Move Selection to Trash", category: ShortcutCategory::Culling },
    CustomizableCommand { id: "toggle_ingest", label: "Ingest / Import Photos", category: ShortcutCategory::Workspace },
    CustomizableCommand { id: "toggle_upload", label: "Upload / Delivery Queue", category: ShortcutCategory::Workspace },
    CustomizableCommand { id: "toggle_rename", label: "Batch Rename Drawer", category: ShortcutCategory::Workspace },
    CustomizableCommand { id: "toggle_export", label: "Export Studio Drawer", category: ShortcutCategory::Workspace },
    CustomizableCommand { id: "toggle_templates", label: "Metadata Templates Drawer", category: ShortcutCategory::Metadata },
    CustomizableCommand { id: "toggle_keywords", label: "Structured Keywords Drawer", category: ShortcutCategory::Metadata },
    CustomizableCommand { id: "toggle_teams", label: "Team Manager & Rosters", category: ShortcutCategory::Metadata },
    CustomizableCommand { id: "toggle_face_view", label: "Expanded Face Groups View", category: ShortcutCategory::Metadata },
    CustomizableCommand { id: "auto_draft", label: "Auto Draft Batch Develop", category: ShortcutCategory::Editing },
    CustomizableCommand { id: "auto_tone", label: "Auto Tone (Edit)", category: ShortcutCategory::Editing },
    CustomizableCommand { id: "toggle_before_after", label: "Before / After Original", category: ShortcutCategory::Editing },
    CustomizableCommand { id: "toggle_clipping", label: "Clipping Overlay (J)", category: ShortcutCategory::Editing },
    CustomizableCommand { id: "toggle_crop", label: "Toggle Crop Tool", category: ShortcutCategory::Editing },
    CustomizableCommand { id: "toggle_wb_eyedropper", label: "WB Eyedropper", category: ShortcutCategory::Editing },
    CustomizableCommand { id: "cycle_scope", label: "Cycle Scopes", category: ShortcutCategory::Editing },
];

/// Return `(short_keycap_label, full_description, category)` for any resolved `ShortcutAction`.
pub fn action_visual_info(action: ShortcutAction) -> (&'static str, &'static str, ShortcutCategory) {
    use ShortcutCategory::*;
    match action {
        ShortcutAction::NavLeft { .. } => ("Prev", "Previous photo", Navigation),
        ShortcutAction::NavRight { .. } => ("Next", "Next photo", Navigation),
        ShortcutAction::NavUp { .. } => ("Up", "Row up", Navigation),
        ShortcutAction::NavDown { .. } => ("Down", "Row down", Navigation),
        ShortcutAction::NavFirst => ("First", "Jump to first photo", Navigation),
        ShortcutAction::NavLast => ("Last", "Jump to last photo", Navigation),
        ShortcutAction::SelectAll => ("All", "Select all visible", Navigation),
        ShortcutAction::DeselectOthers => ("Desel", "Deselect extra photos", Navigation),
        ShortcutAction::ToggleLoupe => ("Loupe", "Toggle Loupe preview", Navigation),
        ShortcutAction::OpenEdit => ("Edit", "Open Edit / Develop", Navigation),
        ShortcutAction::OpenBrowser => ("Grid", "Return to Browser grid", Navigation),
        ShortcutAction::OpenCaption => ("Cap", "Open Caption workspace", Navigation),
        ShortcutAction::ToggleCompare => ("Cmp", "Toggle Compare mode", Navigation),
        ShortcutAction::SwapCompareCandidate => ("Swap", "Swap Select / Candidate", Navigation),
        ShortcutAction::Escape => ("Esc", "Back / close overlay", Navigation),
        ShortcutAction::SetRating(0) => ("0★", "Clear star rating", Culling),
        ShortcutAction::SetRating(1) => ("1★", "Set 1-star rating", Culling),
        ShortcutAction::SetRating(2) => ("2★", "Set 2-star rating", Culling),
        ShortcutAction::SetRating(3) => ("3★", "Set 3-star rating", Culling),
        ShortcutAction::SetRating(4) => ("4★", "Set 4-star rating", Culling),
        ShortcutAction::SetRating(_) => ("5★", "Set 5-star rating", Culling),
        ShortcutAction::SetColor(_) => ("Color", "Set color label", Culling),
        ShortcutAction::ToggleRejectFlag => ("Rej", "Toggle Reject flag", Culling),
        ShortcutAction::FilterMinRating(_) => ("Flt★", "Filter by star rating", Culling),
        ShortcutAction::FilterColor(_) => ("FltC", "Filter by color label", Culling),
        ShortcutAction::ClearFilters => ("ClrF", "Clear all filters", Culling),
        ShortcutAction::ToggleAutoAdvance => ("Adv", "Toggle Auto-Advance", Culling),
        ShortcutAction::TrashSelection => ("Trash", "Move selection to .apa_trash", Culling),
        ShortcutAction::Undo => ("Undo", "Undo last action", Workspace),
        ShortcutAction::Redo => ("Redo", "Redo last action", Workspace),
        ShortcutAction::Save => ("Save", "Save IPTC/XMP metadata", Metadata),
        ShortcutAction::SaveAndExpandVariables => ("Exp", "Save & expand {variables}", Metadata),
        ShortcutAction::CopyMetadata => ("CpM", "Copy IPTC metadata", Metadata),
        ShortcutAction::PasteMetadata => ("PsM", "Paste IPTC metadata", Metadata),
        ShortcutAction::CopyPreviousMetadata => ("PrevM", "Copy previous photo metadata", Metadata),
        ShortcutAction::CopyPreviousPeopleOnly => ("PplP", "Copy people only from previous photo", Metadata),
        ShortcutAction::FixNextMetadataIssue => ("FixM", "Jump to next missing field", Metadata),
        ShortcutAction::CopyImagePaths => ("Path", "Copy image file path(s)", Metadata),
        ShortcutAction::CopyEdits => ("CpEd", "Copy Edit adjustments", Editing),
        ShortcutAction::PasteEdits => ("PsEd", "Paste Edit adjustments", Editing),
        ShortcutAction::FocusSearch => ("Find", "Focus search bar", Navigation),
        ShortcutAction::FocusHeadline => ("Head", "Focus Headline field", Metadata),
        ShortcutAction::FocusAddKeyword => ("Kw+", "Focus Add Keyword field", Metadata),
        ShortcutAction::FocusAddPerson => ("Per+", "Focus Add Person field", Metadata),
        ShortcutAction::ToggleTemplatesDrawer => ("Tpl", "Templates drawer", Metadata),
        ShortcutAction::ToggleVariablesDrawer => ("Vars", "Variables { } drawer", Metadata),
        ShortcutAction::ToggleKeywordsDrawer => ("Keys", "Structured Keywords drawer", Metadata),
        ShortcutAction::ToggleTeamsDrawer => ("Team", "Team Manager & Rosters", Metadata),
        ShortcutAction::ToggleMetadataToolsDrawer => ("FindR", "Batch Find & Replace / Shift Time", Metadata),
        ShortcutAction::ToggleRenameDrawer => ("Ren", "Batch Rename drawer", Workspace),
        ShortcutAction::ToggleExportDrawer => ("Exp", "Export Studio drawer", Workspace),
        ShortcutAction::ToggleIngestDrawer => ("Ing", "Photo Ingest drawer", Workspace),
        ShortcutAction::ToggleUploadDrawer => ("Up", "Upload / Delivery Queue", Workspace),
        ShortcutAction::OpenQuickTemplateModal => ("QTpl", "Quick-Apply Template palette", Metadata),
        ShortcutAction::ApplyTemplateShortcut(_) | ShortcutAction::ApplyTemplateSlot(_) => ("Tpl#", "Apply template shortcut", Metadata),
        ShortcutAction::RotateCcw => ("RotL", "Rotate 90° CCW", Editing),
        ShortcutAction::RotateCw => ("RotR", "Rotate 90° CW", Editing),
        ShortcutAction::ToggleBeforeAfter => ("B/A", "Before / After Original", Editing),
        ShortcutAction::ToggleBeforeAfterSplit => ("Split", "Split Before / After wipe", Editing),
        ShortcutAction::ToggleClippingOverlay => ("Clip", "Clipping overlay", Editing),
        ShortcutAction::ToggleHdrVisualize => ("HDR", "HDR headroom heatmap", Editing),
        ShortcutAction::ToggleWbEyedropper => ("WB", "WB Eyedropper", Editing),
        ShortcutAction::ToggleCropTool => ("Crop", "Toggle Crop tool", Editing),
        ShortcutAction::AutoTone => ("Auto", "Auto Tone", Editing),
        ShortcutAction::AutoDraftBatch => ("Draft", "Auto Draft batch develop", Editing),
        ShortcutAction::ResetEdits => ("Rst", "Reset Edits", Editing),
        ShortcutAction::ToggleBrushErase => ("Eras", "Toggle Brush Add / Erase", Editing),
        ShortcutAction::ToggleMaskOverlay => ("Mask", "Toggle Mask Overlay (O)", Editing),
        ShortcutAction::CycleMaskOverlayStyle => ("MStl", "Cycle Mask Overlay Style (Shift+O)", Editing),
        ShortcutAction::ToggleZoom => ("Zoom", "Toggle 100% Zoom", Navigation),
        ShortcutAction::ZoomInOrGridLarger => ("+", "Zoom in / larger thumbs", Navigation),
        ShortcutAction::ZoomOutOrGridSmaller => ("-", "Zoom out / smaller thumbs", Navigation),
        ShortcutAction::ExportSelection => ("QExp", "Quick Export selection", Workspace),
        ShortcutAction::ToggleSidebar => ("Side", "Toggle Left Sidebar", Workspace),
        ShortcutAction::ToggleInspector => ("Insp", "Toggle Right Inspector", Workspace),
        ShortcutAction::ToggleInfoHud => ("HUD", "Toggle Info HUD", Workspace),
        ShortcutAction::ToggleFaceUi => ("Face", "Toggle Face Strip / Boxes", Metadata),
        ShortcutAction::ToggleExpandedFaceView => ("FGrp", "Expanded Face Groups view", Metadata),
        ShortcutAction::CycleScopeMode => ("Scp", "Cycle Scopes", Editing),
        ShortcutAction::CycleSortField => ("Sort", "Cycle Sort field", Workspace),
        ShortcutAction::ToggleSortDirection => ("Rev", "Reverse Sort order", Workspace),
        ShortcutAction::SortBySimilarity => ("Sim", "Sort by Visual Similarity", Workspace),
        ShortcutAction::NewTab => ("Tab+", "New Browser tab", Workspace),
        ShortcutAction::CloseTab => ("Tab×", "Close Browser tab", Workspace),
        ShortcutAction::OpenFolder => ("Open", "Open photo folder", Workspace),
        ShortcutAction::RefreshFolder => ("Refr", "Refresh folder", Workspace),
        ShortcutAction::OpenSettings => ("Pref", "Open Settings window", Workspace),
        ShortcutAction::OpenTemplateEditor => ("TplE", "Open Template Editor", Metadata),
        ShortcutAction::ToggleShortcutsHelp => ("Help", "Shortcuts cheatsheet", Workspace),
        ShortcutAction::Quit => ("Quit", "Quit application", Workspace),
    }
}

impl ShortcutProfile {
    /// Assign a custom primary key chord to `cmd_id`, validating against reserved chords and
    /// clearing any conflicting custom binding on other commands.
    pub fn set_command_binding(&mut self, cmd_id: &str, chord: KeyChord) -> Result<(), String> {
        let norm = chord.normalized();
        if is_reserved_chord(&norm) {
            return Err(format!(
                "{} is reserved by the OS and cannot be assigned",
                norm.display_label()
            ));
        }
        // Clear any existing custom binding that uses this exact chord
        for (other_id, binding) in self.bindings.iter_mut() {
            if other_id == cmd_id {
                continue;
            }
            if binding.primary.as_ref() == Some(&norm) {
                binding.primary = None;
            }
            if binding.alternate.as_ref() == Some(&norm) {
                binding.alternate = None;
            }
        }
        let entry = self.bindings.entry(cmd_id.to_string()).or_default();
        entry.primary = Some(norm);
        self.preset = ShortcutPresetKind::Custom;
        self.name = "Custom".to_string();
        Ok(())
    }

    /// Remove a custom override for `cmd_id` (falling back to default preset behavior).
    pub fn clear_command_binding(&mut self, cmd_id: &str) {
        self.bindings.remove(cmd_id);
        self.preset = ShortcutPresetKind::Custom;
        self.name = "Custom".to_string();
    }

    /// Inspect what action (if any) a key triggers under `(mods, ctx)` for the visual keyboard map.
    pub fn inspect_key_for_mods(
        &self,
        key: &str,
        mods: ShortcutModifiers,
        ctx: ShortcutContext,
    ) -> Option<(&'static str, &'static str, ShortcutCategory)> {
        let act = resolve_shortcut_with_profile(key, None, mods, ctx, self)?;
        Some(action_visual_info(act))
    }

    /// Return all modifier layers where `key` triggers an action in `ctx` (for keycap click inspector).
    pub fn all_bindings_for_key(
        &self,
        key: &str,
        ctx: ShortcutContext,
    ) -> Vec<(String, &'static str, ShortcutCategory)> {
        let layers: [(&str, ShortcutModifiers); 6] = [
            ("Bare", ShortcutModifiers::default()),
            ("⇧", ShortcutModifiers { shift: true, ..Default::default() }),
            ("⌘/Ctrl", ShortcutModifiers { primary: true, ..Default::default() }),
            ("⇧⌘/Ctrl", ShortcutModifiers { primary: true, shift: true, ..Default::default() }),
            ("⌥/Alt", ShortcutModifiers { alt: true, ..Default::default() }),
            ("⌃Ctrl", ShortcutModifiers { control: true, ..Default::default() }),
        ];
        let mut out = Vec::new();
        for (prefix, mods) in layers {
            if let Some(act) = resolve_shortcut_with_profile(key, None, mods, ctx, self) {
                let (_, desc, cat) = action_visual_info(act);
                let chord_lbl = if prefix == "Bare" {
                    key.to_ascii_uppercase()
                } else {
                    format!("{prefix} + {}", key.to_ascii_uppercase())
                };
                out.push((chord_lbl, desc, cat));
            }
        }
        out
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
    let fallback = resolve_shortcut(key, key_char, mods, ctx)?;
    // If this action is explicitly managed by `profile.bindings`, do not fire its old
    // built-in default chord after the user rebound or cleared it.
    let managed_by_profile = profile
        .bindings
        .keys()
        .any(|id| command_id_to_action(id) == Some(fallback));
    if managed_by_profile {
        None
    } else {
        Some(fallback)
    }
}

/// SwiftUI's ⌃⇧P "Copy People Only". On macOS Control is not the primary modifier, so the
/// chord is free. Elsewhere Ctrl+Shift+P is Copy Previous, so it becomes Ctrl+Alt+Shift+P.
pub fn is_copy_previous_people_only_chord(key: &str, mods: ShortcutModifiers) -> bool {
    key.eq_ignore_ascii_case("p")
        && mods.control
        && mods.shift
        && if cfg!(target_os = "macos") { !mods.alt } else { mods.alt }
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

    // Help overlay: `?` (Shift+/) or `Cmd/Ctrl + /` or `H` (in Edit, `H` toggles HDR Headroom Map; in Loupe, `H` toggles overlays)
    if !mods.control
        && (ch == "?"
            || (mods.primary && k == "/")
            || (!mods.primary
                && !mods.alt
                && !mods.shift
                && k == "h"
                && !matches!(ctx, ShortcutContext::Edit | ShortcutContext::Loupe))
            || (!mods.primary && !mods.alt && mods.shift && k == "/"))
    {
        return Some(ShortcutAction::ToggleShortcutsHelp);
    }

    // Primary + Alt shortcuts (macOS Finder standard: Cmd+Option+C = Copy Pathname, Alt+Cmd+T = New Tab)
    if mods.primary && mods.alt && !mods.shift && !mods.control && k == "c" {
        return Some(ShortcutAction::CopyImagePaths);
    }
    if mods.primary && mods.alt && !mods.shift && !mods.control && k == "t" {
        return Some(ShortcutAction::NewTab);
    }
    if mods.primary && mods.alt && !mods.shift && !mods.control && k == "e" {
        return Some(ShortcutAction::ExportSelection);
    }
    if is_copy_previous_people_only_chord(&k, mods) {
        return Some(ShortcutAction::CopyPreviousPeopleOnly);
    }

    // Control + 1..9 assigned template shortcuts (dedicated ⌃1..⌃9 on macOS, Ctrl+1..9 everywhere)
    if mods.control && !mods.primary && !mods.alt && !mods.shift && k.len() == 1 {
        if let Some(d) = k.chars().next().and_then(|c| c.to_digit(10))
            && (1..=9).contains(&d)
        {
            return Some(ShortcutAction::ApplyTemplateShortcut(d as u8));
        }
    }

    // Primary modifier (Cmd on macOS, Ctrl on Linux/Windows) shortcuts
    if mods.primary && !mods.alt && !mods.control {
        return match (k.as_str(), mods.shift) {
            ("s", false) => Some(ShortcutAction::Save),
            ("s", true) => Some(ShortcutAction::SaveAndExpandVariables),
            (",", false) => Some(ShortcutAction::OpenSettings),
            ("t", false) => Some(ShortcutAction::OpenQuickTemplateModal),
            ("t", true) => Some(ShortcutAction::OpenTemplateEditor),
            ("a", false) => Some(ShortcutAction::SelectAll),
            ("a", true) => Some(ShortcutAction::AutoDraftBatch),
            ("d", false) => Some(ShortcutAction::DeselectOthers),
            ("d", true) => Some(ShortcutAction::ToggleCompare),
            ("c", false) => Some(ShortcutAction::CopyMetadata),
            ("v", false) => Some(ShortcutAction::PasteMetadata),
            ("p", true) => Some(ShortcutAction::CopyPreviousMetadata),
            ("m", true) => Some(ShortcutAction::OpenCaption),
            ("c", true) => Some(ShortcutAction::CopyEdits),
            ("v", true) => Some(ShortcutAction::PasteEdits),
            ("z", false) => Some(ShortcutAction::Undo),
            ("z", true) | ("y", false) => Some(ShortcutAction::Redo),
            ("f", false) => Some(ShortcutAction::FocusSearch),
            ("f", true) => Some(ShortcutAction::ToggleExpandedFaceView),
            ("g", false) => Some(ShortcutAction::OpenBrowser),
            ("h", true) => Some(ShortcutAction::ToggleMetadataToolsDrawer),
            ("o", false) => Some(ShortcutAction::OpenFolder),
            ("w", false) => Some(ShortcutAction::CloseTab),
            ("q", false) => Some(ShortcutAction::Quit),
            ("e", false) => Some(ShortcutAction::OpenEdit),
            ("e", true) => Some(ShortcutAction::ToggleExportDrawer),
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
    if mods.alt && !mods.primary && !mods.control {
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

    // ⌃ chords other than the template slots belong to the system (Spaces, Mission Control)
    // and to Cocoa text editing; never treat them as app shortcuts.
    if mods.control {
        return None;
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

    // Shift-modified bare shortcuts (auto-advance, sort direction). The full label set lives
    // on ⌘0–⌘8 like SwiftUI.
    if mods.shift && !mods.primary && !mods.alt && !mods.control {
        match (k.as_str(), ch) {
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
            ("o", _) if ctx == ShortcutContext::Edit => {
                return Some(ShortcutAction::CycleMaskOverlayStyle);
            }
            ("\\", _) | (_, "|") if ctx == ShortcutContext::Edit => {
                return Some(ShortcutAction::ToggleBeforeAfterSplit);
            }
            ("=", _) | ("+", _) | (_, "+") => return Some(ShortcutAction::ZoomInOrGridLarger),
            _ => {}
        }
    }

    // Bare (unmodified) photojournalism culling & editing hotkeys
    if !mods.primary && !mods.alt && !mods.shift && !mods.control {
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

            // Within-view preview & culling actions (view changes use Cmd chords: ⌘E, ⌘G, ⇧⌘D, ⇧⌘M)
            "space"
                if matches!(
                    ctx,
                    ShortcutContext::Browser | ShortcutContext::Loupe | ShortcutContext::Compare
                ) =>
            {
                return Some(ShortcutAction::ToggleLoupe);
            }
            "tab" if ctx == ShortcutContext::Compare => {
                return Some(ShortcutAction::SwapCompareCandidate);
            }

            // Culling / Trash (in Edit mode, X flips the brush between Add and Erase)
            "x" if ctx == ShortcutContext::Edit => return Some(ShortcutAction::ToggleBrushErase),
            "x" | "delete" | "backspace" => return Some(ShortcutAction::TrashSelection),

            // Develop in-view tools (C triggers Crop in Develop; K also supported)
            "c" | "k" if ctx == ShortcutContext::Edit => return Some(ShortcutAction::ToggleCropTool),

            // Metadata focus & in-view drawers (not active in Edit so single keys stay Develop-scoped)
            "/" if ctx != ShortcutContext::Edit => return Some(ShortcutAction::FocusSearch),
            "m" if ctx != ShortcutContext::Edit => return Some(ShortcutAction::FocusHeadline),
            "k" if ctx != ShortcutContext::Edit => return Some(ShortcutAction::FocusAddKeyword),
            "p" if ctx != ShortcutContext::Edit => return Some(ShortcutAction::FocusAddPerson),
            "t" if ctx != ShortcutContext::Edit => {
                return Some(ShortcutAction::ToggleTemplatesDrawer);
            }
            "v" if ctx != ShortcutContext::Edit => {
                return Some(ShortcutAction::ToggleVariablesDrawer);
            }

            // Geometry, zoom & editing
            "[" => return Some(ShortcutAction::RotateCcw),
            "]" => return Some(ShortcutAction::RotateCw),
            "\\" => return Some(ShortcutAction::ToggleBeforeAfter),
            "j" if ctx == ShortcutContext::Edit => return Some(ShortcutAction::ToggleClippingOverlay),
            "h" if ctx == ShortcutContext::Edit => return Some(ShortcutAction::ToggleHdrVisualize),
            "h" if ctx == ShortcutContext::Loupe => return Some(ShortcutAction::ToggleInfoHud),
            "a" if ctx == ShortcutContext::Edit => return Some(ShortcutAction::AutoTone),
            "r" if ctx == ShortcutContext::Edit => return Some(ShortcutAction::ResetEdits),
            "z" => return Some(ShortcutAction::ToggleZoom),
            "=" | "+" => return Some(ShortcutAction::ZoomInOrGridLarger),
            "-" => return Some(ShortcutAction::ZoomOutOrGridSmaller),
            "e" if ctx != ShortcutContext::Edit => return Some(ShortcutAction::ToggleExportDrawer),
            "u" if ctx != ShortcutContext::Edit => return Some(ShortcutAction::ToggleUploadDrawer),
            "f2" => return Some(ShortcutAction::ToggleRenameDrawer),

            // Panels, sorting & folder
            "b" => return Some(ShortcutAction::ToggleSidebar),
            "i" => {
                return Some(match ctx {
                    ShortcutContext::Loupe | ShortcutContext::Compare => {
                        ShortcutAction::ToggleInfoHud
                    }
                    ShortcutContext::Browser
                    | ShortcutContext::Planning
                    | ShortcutContext::Caption
                    | ShortcutContext::Deliver
                    | ShortcutContext::Analysis
                    | ShortcutContext::Faces
                    | ShortcutContext::Edit => {
                        ShortcutAction::ToggleInspector
                    }
                });
            }
            "f" if ctx != ShortcutContext::Edit => return Some(ShortcutAction::ToggleFaceUi),
            "w" => return Some(ShortcutAction::CycleScopeMode),
            "s" if ctx != ShortcutContext::Edit => return Some(ShortcutAction::CycleSortField),
            "o" if ctx == ShortcutContext::Edit => return Some(ShortcutAction::ToggleMaskOverlay),
            "o" if ctx != ShortcutContext::Edit => return Some(ShortcutAction::OpenFolder),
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
                keys: "Space (Organize)",
                description: "Toggle Loupe full-screen preview",
            },
            ShortcutDoc {
                keys: "Cmd/Ctrl + E",
                description: "Open selected photo in Develop (Edit) mode",
            },
            ShortcutDoc {
                keys: "Cmd/Ctrl + Shift + D",
                description: "Toggle Side-by-Side Compare mode",
            },
            ShortcutDoc {
                keys: "Cmd/Ctrl + Shift + M",
                description: "Open Review / Caption Workspace",
            },
            ShortcutDoc {
                keys: "Cmd/Ctrl + G / Esc",
                description: "Return to Organize Grid (or close overlay)",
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
                keys: "⌘0 – ⌘8",
                description: "No label / Red / Yellow / Green / Blue / Purple / Cyan / Brown / Trash",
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
                keys: if cfg!(target_os = "macos") {
                    "Control + Shift + P"
                } else {
                    "Ctrl + Alt + Shift + P"
                },
                description: "Copy only the previous photo's people into Person Shown",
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
                keys: "C / J / Shift+W (Edit)",
                description: "Interactive Crop / Clipping Overlay / WB Eyedropper",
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
                keys: "Cmd+Shift+E / Cmd+Alt+E",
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
                keys: "H / I (Full Screen)",
                description: "Hide / Show full-screen overlays and Info HUD (I toggles Inspector in Organize)",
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

    fn gpui_mods(control: bool, alt: bool, shift: bool, platform: bool) -> gpui::Modifiers {
        gpui::Modifiers { control, alt, shift, platform, function: false }
    }

    fn canonical(os: crate::keyboard::KeyOs, m: gpui::Modifiers) -> ShortcutModifiers {
        ShortcutModifiers::from_mods(crate::keyboard::chord::canonical_modifiers_for(os, &m))
    }

    #[test]
    fn mac_control_is_never_command() {
        use crate::keyboard::KeyOs;
        let ctrl = canonical(KeyOs::Mac, gpui_mods(true, false, false, false));
        assert!(ctrl.control && !ctrl.primary);
        // ⌃E must not open Develop (it is Cocoa's end-of-line while typing).
        assert_eq!(resolve_shortcut("e", None, ctrl, ShortcutContext::Browser), None);
        // ⌃⌘S is the system sidebar toggle, not Save.
        let ctrl_cmd = canonical(KeyOs::Mac, gpui_mods(true, false, false, true));
        assert_eq!(resolve_shortcut("s", None, ctrl_cmd, ShortcutContext::Browser), None);
        // ⌃Q does not quit.
        assert_eq!(resolve_shortcut("q", None, ctrl, ShortcutContext::Browser), None);
        // ⌃1 still applies template slot 1.
        assert_eq!(
            resolve_shortcut("1", None, ctrl, ShortcutContext::Browser),
            Some(ShortcutAction::ApplyTemplateShortcut(1))
        );
    }

    #[test]
    fn recorded_control_chord_fires() {
        use crate::keyboard::KeyOs;
        let mut prof = ShortcutProfile::from_preset(ShortcutPresetKind::PhotoAgent);
        // The recorder stores canonical modifiers; the handler matches the same.
        prof.set_command_binding("toggle_compare", KeyChord::new("x", false, true, false, false))
            .unwrap();
        let pressed = canonical(KeyOs::Mac, gpui_mods(true, false, false, false));
        assert_eq!(
            resolve_shortcut_with_profile("x", None, pressed, ShortcutContext::Browser, &prof),
            Some(ShortcutAction::ToggleCompare)
        );
    }

    #[test]
    fn linux_ctrl_w_closes_tab() {
        use crate::keyboard::KeyOs;
        let prof = ShortcutProfile::from_preset(ShortcutPresetKind::PhotoAgent);
        let ctrl = canonical(KeyOs::Other, gpui_mods(true, false, false, false));
        assert!(ctrl.primary && !ctrl.control);
        assert_eq!(
            resolve_shortcut_with_profile("w", None, ctrl, ShortcutContext::Browser, &prof),
            Some(ShortcutAction::CloseTab)
        );
        // Ctrl+Shift+A (Auto Draft) and Ctrl+Alt+T (New Tab) work too.
        let ctrl_shift = canonical(KeyOs::Other, gpui_mods(true, false, true, false));
        assert_eq!(
            resolve_shortcut_with_profile("a", None, ctrl_shift, ShortcutContext::Browser, &prof),
            Some(ShortcutAction::AutoDraftBatch)
        );
        let ctrl_alt = canonical(KeyOs::Other, gpui_mods(true, true, false, false));
        assert_eq!(
            resolve_shortcut_with_profile("t", None, ctrl_alt, ShortcutContext::Browser, &prof),
            Some(ShortcutAction::NewTab)
        );
    }

    #[test]
    fn resolves_culling_ratings_and_extended_colors() {
        let bare = ShortcutModifiers::default();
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
            resolve_shortcut("h", Some("h"), bare, ShortcutContext::Loupe),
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
            Some(ShortcutAction::OpenEdit)
        );
        assert_eq!(
            resolve_shortcut("e", None, primary_shift, ShortcutContext::Browser),
            Some(ShortcutAction::ToggleExportDrawer)
        );
        assert_eq!(
            resolve_shortcut(
                "e",
                None,
                ShortcutModifiers {
                    primary: true,
                    alt: true,
                    ..Default::default()
                },
                ShortcutContext::Browser
            ),
            Some(ShortcutAction::ExportSelection)
        );
        assert_eq!(
            resolve_shortcut("g", None, primary, ShortcutContext::Edit),
            Some(ShortcutAction::OpenBrowser)
        );
        assert_eq!(
            resolve_shortcut("d", None, primary_shift, ShortcutContext::Browser),
            Some(ShortcutAction::ToggleCompare)
        );
        // Single-key shortcuts do not switch views; C in Develop triggers Crop
        assert_eq!(
            resolve_shortcut("d", Some("d"), bare, ShortcutContext::Browser),
            None
        );
        assert_eq!(
            resolve_shortcut("g", Some("g"), bare, ShortcutContext::Edit),
            None
        );
        assert_eq!(
            resolve_shortcut("c", Some("c"), bare, ShortcutContext::Browser),
            None
        );
        assert_eq!(
            resolve_shortcut("c", Some("c"), bare, ShortcutContext::Edit),
            Some(ShortcutAction::ToggleCropTool)
        );
        assert_eq!(
            resolve_shortcut("space", None, bare, ShortcutContext::Edit),
            None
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
        // ⌃⇧P on macOS (Control counts as primary there too); Ctrl+Alt+Shift+P elsewhere,
        // where Ctrl+Shift+P must stay Copy Previous.
        let control_shift = ShortcutModifiers { primary: true, control: true, shift: true, alt: false };
        let control_alt_shift = ShortcutModifiers { alt: true, ..control_shift };
        let (people_chord, copy_previous_chord) = if cfg!(target_os = "macos") {
            (control_shift, ShortcutModifiers { control: false, ..control_shift })
        } else {
            (control_alt_shift, control_shift)
        };
        assert_eq!(
            resolve_shortcut("p", None, people_chord, ShortcutContext::Caption),
            Some(ShortcutAction::CopyPreviousPeopleOnly)
        );
        assert_eq!(
            resolve_shortcut("p", None, copy_previous_chord, ShortcutContext::Browser),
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

    #[test]
    fn visual_keyboard_layouts_and_custom_rebinding_work() {
        let ansi = keyboard_rows(KeyboardLayoutKind::Ansi);
        let iso = keyboard_rows(KeyboardLayoutKind::Iso);
        assert_eq!(ansi.len(), 5);
        assert_eq!(iso.len(), 5);
        // ISO row 4 includes the extra `<>` key next to Z
        assert!(iso[3].iter().any(|k| k.code == "<"));
        assert!(!ansi[3].iter().any(|k| k.code == "<"));

        let mut prof = ShortcutProfile::from_preset(ShortcutPresetKind::PhotoAgent);
        // Bare 'e' opens Export Studio in Browser
        let info = prof
            .inspect_key_for_mods("e", ShortcutModifiers::default(), ShortcutContext::Browser)
            .expect("bare E should be bound");
        assert_eq!(info.2, ShortcutCategory::Workspace);

        // Rebind `toggle_compare` to Alt+C
        let chord = KeyChord::new("c", false, false, false, true);
        prof.set_command_binding("toggle_compare", chord.clone()).unwrap();
        assert_eq!(prof.preset, ShortcutPresetKind::Custom);
        assert_eq!(
            resolve_shortcut_with_profile(
                "c",
                None,
                ShortcutModifiers {
                    alt: true,
                    ..Default::default()
                },
                ShortcutContext::Browser,
                &prof
            ),
            Some(ShortcutAction::ToggleCompare)
        );

        // Reserved chord Cmd+Q must be rejected
        assert!(
            prof.set_command_binding("toggle_compare", KeyChord::new("q", true, false, false, false))
                .is_err()
        );

        // Develop O / Shift+O mask overlay shortcuts
        assert_eq!(
            resolve_shortcut("o", Some("o"), ShortcutModifiers::default(), ShortcutContext::Edit),
            Some(ShortcutAction::ToggleMaskOverlay)
        );
        assert_eq!(
            resolve_shortcut(
                "o",
                Some("O"),
                ShortcutModifiers {
                    shift: true,
                    ..Default::default()
                },
                ShortcutContext::Edit
            ),
            Some(ShortcutAction::CycleMaskOverlayStyle)
        );
    }
}
