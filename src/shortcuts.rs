//! Key resolution for the main window.
//!
//! A key press resolves in this order (see [`resolve_key`]):
//! 1. Built-in gestures that SwiftUI also handles outside its profile: navigation, Space, Tab,
//!    Escape, Return, the clipboard and undo chords, and per-workspace single keys (Develop
//!    tools, loupe keys, Compare and Planning deletes).
//! 2. The user's shortcut profile ([`crate::keyboard`]), shared with the SwiftUI app.
//!
//! In Planning, Deliver and Analysis the selection is hidden, so commands that change selected
//! photos do nothing there (SwiftUI `suppressesHiddenSelectionCommand`).

use crate::keyboard::{Command, CullingAction, KeyChord, KeyMods, KeyOs, Profile};
use crate::metadata::ColorLabel;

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
    /// ⌥S in Full Screen: nearest-neighbour / bilinear scaling (`ImageScalingController`).
    ToggleScalingFilter,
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

    // Profile commands without a dedicated action above (see `crate::app::commands`).
    Run(Command),
    /// ⌥⌘K: the shortcut editor.
    OpenKeyboardShortcuts,
    /// Return in the grid: open the selected photos in their default app.
    OpenInDefaultApp,
    /// Develop single-key tools (SwiftUI workspace gestures).
    Develop(DevelopGesture),
    /// E in the loupe: show or hide develop edits.
    ToggleLoupeEdits,
}

/// Develop gestures handled before any profile lookup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DevelopGesture {
    AddBrushMask,
    AddRadialMask,
    AddGradientMask,
    BrushSmaller,
    BrushLarger,
    BrushSofter,
    BrushHarder,
    RemoveSelectedLayer,
    /// ⇧⌘V / ⌥V: paste develop settings including crop and geometry (⌘V leaves them).
    PasteWithCrop,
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
        ShortcutAction::ToggleTeamsDrawer => ("Team", "Teams Library", Metadata),
        ShortcutAction::ToggleMetadataToolsDrawer => ("FindR", "Batch Find & Replace / Shift Time", Metadata),
        ShortcutAction::ToggleRenameDrawer => ("Ren", "Batch Rename drawer", Workspace),
        ShortcutAction::ToggleExportDrawer => ("Exp", "Export Studio drawer", Workspace),
        ShortcutAction::ToggleIngestDrawer => ("Ing", "Photo Ingest drawer", Workspace),
        ShortcutAction::ToggleUploadDrawer => ("Up", "Upload / Delivery Queue", Workspace),
        ShortcutAction::OpenQuickTemplateModal => ("QTpl", "Quick-Apply Template palette", Metadata),
        ShortcutAction::ApplyTemplateShortcut(_) => ("Tpl#", "Apply template shortcut", Metadata),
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
        ShortcutAction::ToggleScalingFilter => ("Scale", "Toggle Scaling Filter", Workspace),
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
        ShortcutAction::Run(cmd) => (cmd.short_title(), cmd.title(), category_for(cmd)),
        ShortcutAction::OpenKeyboardShortcuts => ("Keys", "Keyboard Shortcuts editor", Workspace),
        ShortcutAction::OpenInDefaultApp => ("Open", "Open in default app", Workspace),
        ShortcutAction::Develop(g) => match g {
            DevelopGesture::AddBrushMask => ("Brush", "Brush mask", Editing),
            DevelopGesture::AddRadialMask => ("Radial", "Radial mask", Editing),
            DevelopGesture::AddGradientMask => ("Grad", "Gradient mask", Editing),
            DevelopGesture::BrushSmaller => ("Size−", "Smaller brush", Editing),
            DevelopGesture::BrushLarger => ("Size+", "Larger brush", Editing),
            DevelopGesture::BrushSofter => ("Soft", "Softer brush", Editing),
            DevelopGesture::BrushHarder => ("Hard", "Harder brush", Editing),
            DevelopGesture::RemoveSelectedLayer => ("−Layer", "Remove or reset selected layer", Editing),
            DevelopGesture::PasteWithCrop => ("PsCrop", "Paste develop settings with crop", Editing),
        },
        ShortcutAction::ToggleLoupeEdits => ("Edits", "Show / hide edits", Editing),
    }
}


pub fn category_for(cmd: Command) -> ShortcutCategory {
    use crate::keyboard::Category as C;
    match cmd.category() {
        C::RatingAndLabel => ShortcutCategory::Culling,
        C::Browser => ShortcutCategory::Navigation,
        C::Metadata | C::Templates => ShortcutCategory::Metadata,
        C::Develop | C::Scopes | C::Image => ShortcutCategory::Editing,
        C::File | C::Export | C::View | C::Upload => ShortcutCategory::Workspace,
    }
}

/// The action a profile command runs in `ctx`.
pub fn command_action(cmd: Command, ctx: ShortcutContext) -> ShortcutAction {
    use Command as C;
    use ShortcutAction as A;
    if let Some(action) = cmd.culling_action() {
        return match action {
            CullingAction::Rating(n) => A::SetRating(n),
            CullingAction::ColorLabel(i) => {
                A::SetColor(ColorLabel::from_shortcut_index(i as usize).unwrap_or_default())
            }
        };
    }
    if let Some(slot) = cmd.template_slot() {
        return A::ApplyTemplateShortcut(slot);
    }
    match cmd {
        C::OpenFolder | C::OpenFolderKey => A::OpenFolder,
        C::ShowImport => A::ToggleIngestDrawer,
        C::RenderSelected | C::QuickExport => A::ExportSelection,
        C::AdvancedExportSelected | C::ExportDrawer => A::ToggleExportDrawer,
        C::RenameSelected | C::RenameDrawer => A::ToggleRenameDrawer,
        C::OpenInEditor => A::OpenEdit,
        C::DeleteSelected => A::TrashSelection,
        C::RotateClockwise => A::RotateCw,
        C::RotateCounterclockwise => A::RotateCcw,
        C::AutoDraft => A::AutoDraftBatch,
        C::ResetAllEdits => A::ResetEdits,
        C::ProcessVariablesSelected => A::SaveAndExpandVariables,
        C::WriteAllPendingMetadata => A::Save,
        C::ShowTemplatePalette => A::OpenQuickTemplateModal,
        C::ShowVariableReference | C::VariablesDrawer => A::ToggleVariablesDrawer,
        C::ShowStructuredKeywords | C::KeywordsDrawer => A::ToggleKeywordsDrawer,
        C::CopyIptcMetadata => A::CopyMetadata,
        C::PasteIptcMetadata => A::PasteMetadata,
        C::OpenCaptionWorkspace | C::CaptionWorkspaceKey => A::OpenCaption,
        C::SelectPreviousImage => A::NavLeft { extend: false },
        C::SelectNextImage => A::NavRight { extend: false },
        C::UploadSelected | C::UploadDrawer => A::ToggleUploadDrawer,
        C::NewBrowserTab => A::NewTab,
        C::TemplatesDrawer => A::ToggleTemplatesDrawer,
        C::TeamsDrawer => A::ToggleTeamsDrawer,
        C::MetadataTools => A::ToggleMetadataToolsDrawer,
        C::FocusHeadline => A::FocusHeadline,
        C::FocusAddKeyword => A::FocusAddKeyword,
        C::FocusAddPerson => A::FocusAddPerson,
        C::NextMissingMetadata => A::FixNextMetadataIssue,
        C::CopyPreviousMetadata => A::CopyPreviousMetadata,
        C::CopyPreviousPeopleOnly => A::CopyPreviousPeopleOnly,
        C::TemplateEditor => A::OpenTemplateEditor,
        C::RefreshFolder => A::RefreshFolder,
        C::CopyImagePaths => A::CopyImagePaths,
        C::Organize => A::OpenBrowser,
        C::CompareTwoImages => A::ToggleCompare,
        C::FocusSearch => A::FocusSearch,
        C::CycleSortField => A::CycleSortField,
        C::ReverseSortOrder => A::ToggleSortDirection,
        C::SortBySimilarity => A::SortBySimilarity,
        C::DeselectOthers => A::DeselectOthers,
        C::ClearFilters => A::ClearFilters,
        C::FilterAllRatings => A::FilterMinRating(0),
        C::FilterOneStar => A::FilterMinRating(1),
        C::FilterTwoStars => A::FilterMinRating(2),
        C::FilterThreeStars => A::FilterMinRating(3),
        C::FilterFourStars => A::FilterMinRating(4),
        C::FilterFiveStars => A::FilterMinRating(5),
        C::FilterRed => A::FilterColor(ColorLabel::Red),
        C::FilterYellow => A::FilterColor(ColorLabel::Yellow),
        C::FilterGreen => A::FilterColor(ColorLabel::Green),
        C::FilterBlue => A::FilterColor(ColorLabel::Blue),
        C::ToggleRejectFlag => A::ToggleRejectFlag,
        C::ToggleAutoAdvance => A::ToggleAutoAdvance,
        C::ToggleSidebar => A::ToggleSidebar,
        C::ToggleInspector => match ctx {
            ShortcutContext::Loupe | ShortcutContext::Compare => A::ToggleInfoHud,
            _ => A::ToggleInspector,
        },
        C::ToggleFaces => A::ToggleFaceUi,
        C::ExpandedFaceGroups => A::ToggleExpandedFaceView,
        C::ZoomIn => A::ZoomInOrGridLarger,
        C::ZoomOut => A::ZoomOutOrGridSmaller,
        C::CycleScopes => A::CycleScopeMode,
        C::BeforeAfter => A::ToggleBeforeAfter,
        C::CopyDevelopSettings => A::CopyEdits,
        C::PasteDevelopSettings => A::PasteEdits,
        C::ShortcutsHelp => A::ToggleShortcutsHelp,
        other => A::Run(other),
    }
}

/// SwiftUI `suppressesHiddenSelectionCommand`: Planning, Deliver and Analysis hide the photo
/// selection, so commands that change selected photos must not run there.
pub fn suppressed_on_hidden_selection(cmd: Command, ctx: ShortcutContext) -> bool {
    use Command as C;
    let (planning, analysis, deliver) = (
        ctx == ShortcutContext::Planning,
        ctx == ShortcutContext::Analysis,
        ctx == ShortcutContext::Deliver,
    );
    if !(planning || analysis || deliver) {
        return false;
    }
    if cmd.is_culling() || cmd.template_slot().is_some() {
        return true;
    }
    match cmd {
        C::DeleteSelected
        | C::MoveRejectedToFolder
        | C::RotateClockwise
        | C::RotateCounterclockwise
        | C::RenameSelected
        | C::RenameDrawer
        | C::DuplicateSelected
        | C::AutoDraft
        | C::ResetAllEdits
        | C::RemoveAllIptc
        | C::ProcessVariablesSelected
        | C::ProcessVariablesAll
        | C::ShowTemplatePalette
        | C::PasteIptcMetadata
        | C::AddNewMask
        | C::RemoveOrResetSelectedEditLayer
        | C::ToggleRejectFlag
        | C::CopyPreviousMetadata
        | C::PasteDevelopSettings => true,
        C::RenderSelected
        | C::AdvancedExportSelected
        | C::RenderAll
        | C::SaveAsJpeg
        | C::SaveAsPng
        | C::RenderAndSignSelected
        | C::UploadSelected
        | C::UploadAll
        | C::OpenInEditor
        | C::CopyIptcMetadata
        | C::WriteAllPendingMetadata
        | C::QuickExport
        | C::ExportDrawer
        | C::UploadDrawer => planning || analysis,
        C::SelectPreviousImage | C::SelectNextImage => planning,
        _ => false,
    }
}

/// Rust-only single-key commands that still run in Develop, where single keys are tools.
fn runs_in_develop(cmd: Command) -> bool {
    matches!(
        cmd,
        Command::CycleScopes
            | Command::ToggleInspector
            | Command::BeforeAfter
            | Command::ZoomIn
            | Command::ZoomOut
            | Command::RenameDrawer
            | Command::ToggleSidebar
            | Command::ToggleAutoAdvance
            | Command::ToggleRejectFlag
    )
}

/// Everything [`resolve_key`] needs to know about the press and the window.
#[derive(Debug, Clone, Copy)]
pub struct ResolveContext {
    pub ctx: ShortcutContext,
    pub os: KeyOs,
    pub is_repeat: bool,
    /// A Develop brush (or AI brush) layer is selected, so `[`/`]` size the brush and X erases.
    pub brush_active: bool,
}

/// Resolves a key press when no text field owns input.
pub fn resolve_key(
    key: &str,
    key_char: Option<&str>,
    mods: ShortcutModifiers,
    kc: ResolveContext,
    profile: &Profile,
) -> Option<ShortcutAction> {
    let chord = KeyChord::new(&crate::keyboard::chord::swift_key_from_gpui(key), mods.to_key_mods());
    if let Some(action) = builtin_gesture(&chord, key_char, kc, profile) {
        return Some(action);
    }
    profile_action(&chord, kc, profile)
}

/// Resolves a key press that the focused text field didn't use. Only chords a native menu
/// would take reach the app: ⌘ or ⌃ chords and F-keys. Text editing chords (⌘A, ⌘Z…) stay with
/// the field, and culling runs only through its menu chord.
pub fn resolve_key_while_typing(
    key: &str,
    key_char: Option<&str>,
    mods: ShortcutModifiers,
    kc: ResolveContext,
    profile: &Profile,
) -> Option<ShortcutAction> {
    use ShortcutAction as A;
    let chord = KeyChord::new(&crate::keyboard::chord::swift_key_from_gpui(key), mods.to_key_mods());
    let m = chord.modifiers;
    if !(m.command() || m.control() || chord.is_function_key()) {
        return None;
    }
    match builtin_gesture(&chord, key_char, kc, profile) {
        Some(
            action @ (A::Quit
            | A::OpenSettings
            | A::OpenKeyboardShortcuts
            | A::CloseTab
            | A::ToggleShortcutsHelp),
        ) => return Some(action),
        Some(_) => return None,
        None => {}
    }
    let cmd = profile.command_for(&chord)?;
    if cmd == Command::CopyPreviousPeopleOnly && kc.is_repeat {
        return None;
    }
    if let Some(action) = cmd.culling_action()
        && profile.menu_chord_for_culling(action).as_ref() != Some(&chord)
    {
        return None;
    }
    if kc.ctx == ShortcutContext::Edit && cmd.has_develop_context_override(&chord) {
        return None;
    }
    if suppressed_on_hidden_selection(cmd, kc.ctx) {
        return None;
    }
    Some(command_action(cmd, kc.ctx))
}

/// Whether the profile binds this press to any command (in any context).
pub fn profile_knows(key: &str, mods: ShortcutModifiers, profile: &Profile) -> bool {
    let chord = KeyChord::new(&crate::keyboard::chord::swift_key_from_gpui(key), mods.to_key_mods());
    profile.command_for(&chord).is_some()
}

/// The profile's command for `chord` in this context, after SwiftUI's routing rules.
pub fn profile_command(chord: &KeyChord, kc: ResolveContext, profile: &Profile) -> Option<Command> {
    let ctx = kc.ctx;
    let cmd = profile.command_for(chord)?;
    // SwiftUI's ⌃⇧P copies people once per press, never on key repeat.
    if cmd == Command::CopyPreviousPeopleOnly && kc.is_repeat {
        return None;
    }
    if cmd.is_culling() {
        // The focus-aware culling router: never on repeat, only character or F-keys.
        crate::keyboard::profile::route_culling(profile, chord, false, kc.is_repeat)?;
    }
    if ctx == ShortcutContext::Edit {
        if cmd.has_develop_context_override(chord) {
            return None;
        }
        if !cmd.is_swift() && KeyMods::SHIFT.contains(chord.modifiers) && !runs_in_develop(cmd) {
            return None;
        }
    }
    if suppressed_on_hidden_selection(cmd, ctx) {
        return None;
    }
    Some(cmd)
}

fn profile_action(chord: &KeyChord, kc: ResolveContext, profile: &Profile) -> Option<ShortcutAction> {
    if kc.ctx == ShortcutContext::Edit && profile.has_develop_forward_delete_fallback(chord) {
        return Some(ShortcutAction::Develop(DevelopGesture::RemoveSelectedLayer));
    }
    profile_command(chord, kc, profile).map(|cmd| command_action(cmd, kc.ctx))
}

fn builtin_gesture(
    chord: &KeyChord,
    key_char: Option<&str>,
    kc: ResolveContext,
    profile: &Profile,
) -> Option<ShortcutAction> {
    use ShortcutAction as A;
    use ShortcutContext as X;
    let ctx = kc.ctx;
    let m = chord.modifiers;
    let key = chord.key.as_str();
    let cmd_only = m == KeyMods::COMMAND;
    let bare = m.is_empty();
    let shift_only = m == KeyMods::SHIFT;

    // App and window chords (SwiftUI's reserved list).
    if m.command() && key == "q" && m.without(KeyMods::SHIFT) == KeyMods::COMMAND {
        return Some(A::Quit);
    }
    if cmd_only && key == "," {
        return Some(A::OpenSettings);
    }
    if m == KeyMods::COMMAND | KeyMods::OPTION && key == "k" {
        return Some(A::OpenKeyboardShortcuts);
    }
    if cmd_only && key == "w" {
        return Some(A::CloseTab);
    }
    if cmd_only && key == "a" {
        return Some(A::SelectAll);
    }
    if cmd_only && key == "z" {
        return Some(A::Undo);
    }
    if (m == KeyMods::COMMAND | KeyMods::SHIFT && key == "z") || (kc.os == KeyOs::Other && cmd_only && key == "y") {
        return Some(A::Redo);
    }
    // Help: ⌘? (⇧⌘/ on U.S. keyboards, ⇧⌘+ on Norwegian ones) and a bare `?`.
    if key_char == Some("?") && !m.command() && !m.control() && !m.option()
        || (m.command() && (key == "?" || (m == KeyMods::COMMAND | KeyMods::SHIFT && (key == "/" || key == "+"))))
    {
        return Some(A::ToggleShortcutsHelp);
    }
    // ⌘F toggles Full Screen (the loupe) from the grid.
    if cmd_only && key == "f" && matches!(ctx, X::Browser | X::Loupe) {
        return Some(A::ToggleLoupe);
    }
    // ⌘C / ⌘V / ⇧⌘V and ⌥V copy and paste develop settings in Develop; elsewhere ⌘C / ⌘V
    // belong to the system (text fields handle them before this).
    if ctx == X::Edit {
        if cmd_only && key == "c" {
            return Some(A::CopyEdits);
        }
        if cmd_only && key == "v" {
            return Some(A::PasteEdits);
        }
        if m == KeyMods::COMMAND | KeyMods::SHIFT && key == "v" {
            return Some(A::Develop(DevelopGesture::PasteWithCrop));
        }
        if m == KeyMods::OPTION
            && key == "v"
            && profile.command_for(chord) == Some(Command::ShowVariableReference)
        {
            return Some(A::Develop(DevelopGesture::PasteWithCrop));
        }
    }

    // Navigation.
    let nav_mods = bare || shift_only;
    match key {
        "left" if nav_mods => return Some(A::NavLeft { extend: shift_only && ctx == X::Browser }),
        "right" if nav_mods => return Some(A::NavRight { extend: shift_only && ctx == X::Browser }),
        "up" if nav_mods => return Some(A::NavUp { extend: shift_only && ctx == X::Browser }),
        "down" if nav_mods => return Some(A::NavDown { extend: shift_only && ctx == X::Browser }),
        "home" if bare => return Some(A::NavFirst),
        "end" if bare => return Some(A::NavLast),
        "escape" if bare => return Some(A::Escape),
        "space" if bare && matches!(ctx, X::Browser | X::Loupe | X::Compare) => return Some(A::ToggleLoupe),
        "tab" if bare && ctx == X::Compare => return Some(A::SwapCompareCandidate),
        "return" if bare && ctx == X::Browser => return Some(A::OpenInDefaultApp),
        _ => {}
    }

    // Deletes: the focused Comparison photo, the selected Planning mission. Elsewhere a bare
    // ⌫ does nothing (Move to Trash is ⌘⌫ in the profile).
    if matches!(key, "delete" | "forwarddelete") && bare {
        return match ctx {
            X::Compare | X::Planning => Some(A::TrashSelection),
            _ => None,
        };
    }
    if ctx == X::Planning && key == "delete" && cmd_only {
        return Some(A::TrashSelection);
    }

    // The loupe (SwiftUI Full Screen): ⌘0–5 rate, ⌘⌥0–8 label, C compares, E toggles edits.
    if ctx == X::Loupe {
        if let Some(d) = key.parse::<u8>().ok().filter(|_| key.len() == 1) {
            if cmd_only && d <= 5 {
                return Some(A::SetRating(d));
            }
            if m == KeyMods::COMMAND | KeyMods::OPTION && d <= 8 {
                return ColorLabel::from_shortcut_index(d as usize).map(A::SetColor);
            }
        }
        if m == KeyMods::OPTION && key == "s" {
            return Some(A::ToggleScalingFilter);
        }
        if bare {
            match key {
                "c" => return Some(A::ToggleCompare),
                "e" => return Some(A::ToggleLoupeEdits),
                "h" => return Some(A::ToggleInfoHud),
                "z" => return Some(A::ToggleZoom),
                _ => {}
            }
        }
    }

    // Develop tools (SwiftUI workspace gestures and Develop keys).
    if ctx == X::Edit {
        if bare {
            match key {
                "a" => return Some(A::AutoTone),
                "h" => return Some(A::ToggleHdrVisualize),
                "c" | "k" => return Some(A::ToggleCropTool),
                "b" => return Some(A::Develop(DevelopGesture::AddBrushMask)),
                "j" => return Some(A::Develop(DevelopGesture::AddRadialMask)),
                "g" => return Some(A::Develop(DevelopGesture::AddGradientMask)),
                "o" => return Some(A::ToggleMaskOverlay),
                "z" => return Some(A::ToggleZoom),
                "x" if kc.brush_active => return Some(A::ToggleBrushErase),
                "[" if kc.brush_active => return Some(A::Develop(DevelopGesture::BrushSmaller)),
                "]" if kc.brush_active => return Some(A::Develop(DevelopGesture::BrushLarger)),
                _ => {}
            }
        }
        if shift_only {
            match key {
                "w" => return Some(A::ToggleWbEyedropper),
                "o" => return Some(A::CycleMaskOverlayStyle),
                "j" => return Some(A::ToggleClippingOverlay),
                "\\" => return Some(A::ToggleBeforeAfterSplit),
                "[" if kc.brush_active => return Some(A::Develop(DevelopGesture::BrushSofter)),
                "]" if kc.brush_active => return Some(A::Develop(DevelopGesture::BrushHarder)),
                _ => {}
            }
        }
    }
    None
}

/// Copy People Only: ⌃⇧P on macOS. Linux and Windows desktops own Super (canonical ⌃) chords,
/// so there it is Ctrl+Alt+Shift+P.
pub fn copy_people_only_mods(os: KeyOs) -> KeyMods {
    match os {
        KeyOs::Mac => KeyMods::CONTROL | KeyMods::SHIFT,
        KeyOs::Other => KeyMods::COMMAND | KeyMods::OPTION | KeyMods::SHIFT,
    }
}

impl ShortcutModifiers {
    pub fn to_key_mods(self) -> KeyMods {
        KeyMods::new(self.primary, self.alt, self.control, self.shift)
    }
}

/// What `key` with `mods` does in `ctx`, for the editor's keyboard map.
pub fn describe_key(
    key: &str,
    mods: ShortcutModifiers,
    ctx: ShortcutContext,
    profile: &Profile,
) -> Option<(&'static str, &'static str, ShortcutCategory)> {
    let kc = ResolveContext { ctx, os: KeyOs::current(), is_repeat: false, brush_active: true };
    let key_char = (mods.shift && key == "/").then_some("?");
    resolve_key(key, key_char, mods, kc, profile).map(action_visual_info)
}

/// Every modifier layer where `key` does something in `ctx`, for the keyboard map's inspector.
pub fn all_bindings_for_key(
    key: &str,
    ctx: ShortcutContext,
    profile: &Profile,
) -> Vec<(String, &'static str, ShortcutCategory)> {
    let layers: [KeyMods; 8] = [
        KeyMods::NONE,
        KeyMods::SHIFT,
        KeyMods::COMMAND,
        KeyMods::COMMAND | KeyMods::SHIFT,
        KeyMods::OPTION,
        KeyMods::COMMAND | KeyMods::OPTION,
        KeyMods::CONTROL,
        KeyMods::CONTROL | KeyMods::OPTION,
    ];
    let mut out = Vec::new();
    for m in layers {
        if let Some((_, desc, cat)) = describe_key(key, ShortcutModifiers::from_mods(m), ctx, profile) {
            let label = KeyChord::new(&crate::keyboard::chord::swift_key_from_gpui(key), m).display_name();
            out.push((label, desc, cat));
        }
    }
    out
}

/// Entry displayed inside the Keyboard Shortcuts cheatsheet.
#[derive(Debug, Clone)]
pub struct ShortcutDoc {
    pub keys: String,
    pub description: String,
}

#[derive(Debug, Clone)]
pub struct ShortcutGroup {
    pub title: String,
    pub items: Vec<ShortcutDoc>,
}

fn doc(keys: impl Into<String>, description: impl Into<String>) -> ShortcutDoc {
    ShortcutDoc { keys: keys.into(), description: description.into() }
}

/// The cheatsheet: the profile's shortcuts by category, then the fixed gestures.
pub fn shortcut_groups(profile: &Profile, os: KeyOs) -> Vec<ShortcutGroup> {
    use crate::keyboard::Category;
    let mut groups: Vec<ShortcutGroup> = Vec::new();
    for category in Category::ALL {
        let items: Vec<ShortcutDoc> = Command::ALL
            .iter()
            .filter(|c| c.category() == category)
            .filter_map(|&c| {
                let chords = profile.chords_for(c);
                if chords.is_empty() {
                    return None;
                }
                let keys: Vec<String> = chords.iter().map(|k| k.display_name_for(os)).collect();
                Some(doc(keys.join("  "), c.title()))
            })
            .collect();
        if !items.is_empty() {
            groups.push(ShortcutGroup { title: category.title().to_string(), items });
        }
    }
    let cmd = |k: &str, m: KeyMods| KeyChord::new(k, m).display_name_for(os);
    groups.push(ShortcutGroup {
        title: "Fixed Keys".to_string(),
        items: vec![
            doc("← → ↑ ↓  Home  End", "Move the selection (⇧ extends in the grid)"),
            doc("Space", "Full Screen loupe"),
            doc(cmd("f", KeyMods::COMMAND), "Full Screen loupe from the grid"),
            doc("Return", "Open the selected photos in their default app"),
            doc("Esc", "Back / close"),
            doc(cmd("z", KeyMods::COMMAND), "Undo"),
            doc(cmd("z", KeyMods::COMMAND | KeyMods::SHIFT), "Redo"),
            doc(cmd("a", KeyMods::COMMAND), "Select all"),
            doc(cmd("w", KeyMods::COMMAND), "Close tab, or the window"),
            doc(cmd("k", KeyMods::COMMAND | KeyMods::OPTION), "Keyboard Shortcuts editor"),
            doc(cmd("p", copy_people_only_mods(os)), "Copy only the previous photo's people"),
            doc("?", "This cheatsheet"),
            doc("Hold D / Hold M", "Hide edits / show the uncropped original (loupe, Develop)"),
        ],
    });
    groups.push(ShortcutGroup {
        title: "Full Screen & Compare".to_string(),
        items: vec![
            doc(format!("{} – {}", cmd("0", KeyMods::COMMAND), cmd("5", KeyMods::COMMAND)), "Rate (loupe)"),
            doc(
                format!(
                    "{} – {}",
                    cmd("0", KeyMods::COMMAND | KeyMods::OPTION),
                    cmd("8", KeyMods::COMMAND | KeyMods::OPTION)
                ),
                "Label (loupe)",
            ),
            doc("C", "Compare (loupe)"),
            doc("E", "Show / hide edits (loupe)"),
            doc("H / I", "Info overlay (loupe)"),
            doc(cmd("s", KeyMods::OPTION), "Toggle scaling filter (loupe)"),
            doc("Z", "Zoom"),
            doc("Tab", "Switch the focused Compare photo"),
            doc("← / →", "Replace the focused Compare photo"),
            doc("⌫", "Move the focused Compare photo to the Trash"),
        ],
    });
    groups.push(ShortcutGroup {
        title: "Develop Tools".to_string(),
        items: vec![
            doc("A", "Auto Tone"),
            doc("C / K", "Crop"),
            doc("B / J / G", "Brush / radial / gradient mask"),
            doc("[ ]  ⇧[ ⇧]", "Brush size / hardness (brush selected)"),
            doc("X", "Brush add / erase (brush selected)"),
            doc("H", "HDR headroom map"),
            doc("O / ⇧O", "Mask overlay / overlay style"),
            doc("⇧J", "Clipping overlay"),
            doc("⇧W", "White balance eyedropper"),
            doc(
                format!("{} (hold)", cmd("d", KeyMods::COMMAND)),
                "Mute the selected mask / global adjustments",
            ),
            doc(cmd("c", KeyMods::COMMAND), "Copy develop settings"),
            doc(cmd("v", KeyMods::COMMAND), "Paste develop settings"),
        ],
    });
    groups
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keyboard::Preset;

    fn gpui_mods(control: bool, alt: bool, shift: bool, platform: bool) -> gpui::Modifiers {
        gpui::Modifiers { control, alt, shift, platform, function: false }
    }

    fn canonical(os: KeyOs, m: gpui::Modifiers) -> ShortcutModifiers {
        ShortcutModifiers::from_mods(crate::keyboard::chord::canonical_modifiers_for(os, &m))
    }

    fn kc(ctx: ShortcutContext) -> ResolveContext {
        ResolveContext { ctx, os: KeyOs::Mac, is_repeat: false, brush_active: false }
    }

    fn m(spec: &str) -> ShortcutModifiers {
        let chord = crate::keyboard::profile::c("x", spec);
        ShortcutModifiers::from_mods(chord.modifiers)
    }

    fn resolve(key: &str, mods: &str, ctx: ShortcutContext) -> Option<ShortcutAction> {
        let profile = Preset::PhotoAgent.profile(KeyOs::Mac);
        resolve_key(key, None, m(mods), kc(ctx), &profile)
    }

    fn typing(key: &str, mods: &str, ctx: ShortcutContext) -> Option<ShortcutAction> {
        let profile = Preset::PhotoAgent.profile(KeyOs::Mac);
        resolve_key_while_typing(key, None, m(mods), kc(ctx), &profile)
    }

    #[test]
    fn typing_lets_menu_chords_through_but_never_bare_keys() {
        use ShortcutAction as A;
        use ShortcutContext::Caption;
        // Menu commands still run from a caption field, as SwiftUI's menu key equivalents do.
        assert_eq!(typing("n", "cmd", Caption), Some(A::NavRight { extend: false }));
        assert_eq!(typing("w", "cmd-shift", Caption), Some(A::Save));
        assert_eq!(typing("1", "ctrl", Caption), Some(A::ApplyTemplateShortcut(1)));
        assert_eq!(typing("q", "cmd", Caption), Some(A::Quit));
        // Text editing chords stay with the field; bare and ⌥ keys type.
        assert_eq!(typing("a", "cmd", Caption), None);
        assert_eq!(typing("z", "cmd", Caption), None);
        assert_eq!(typing("t", "", Caption), None);
        assert_eq!(typing("3", "", Caption), None);
        assert_eq!(typing("n", "opt", Caption), None);
        // Culling never runs while typing unless it has a menu (⌘) chord.
        let mut profile = Preset::PhotoAgent.profile(KeyOs::Mac);
        profile.set(Some(crate::keyboard::profile::c("3", "ctrl-shift")), Command::RateThree, 1);
        let ctrl_shift = m("ctrl-shift");
        assert_eq!(resolve_key_while_typing("3", None, ctrl_shift, kc(Caption), &profile), None);
    }

    #[test]
    fn copy_people_only_is_control_shift_p_on_mac_and_ctrl_alt_shift_p_elsewhere() {
        use ShortcutAction as A;
        assert_eq!(resolve("p", "ctrl-shift", ShortcutContext::Caption), Some(A::CopyPreviousPeopleOnly));
        assert_eq!(typing("p", "ctrl-shift", ShortcutContext::Caption), Some(A::CopyPreviousPeopleOnly));
        // ⇧⌘P keeps SwiftUI's meaning.
        assert_eq!(resolve("p", "cmd-shift", ShortcutContext::Browser), Some(A::Run(Command::ProcessVariablesAll)));
        let repeat = ResolveContext { is_repeat: true, ..kc(ShortcutContext::Caption) };
        let profile = Preset::PhotoAgent.profile(KeyOs::Mac);
        assert_eq!(resolve_key("p", None, m("ctrl-shift"), repeat, &profile), None);
        let linux_profile = Preset::PhotoAgent.profile(KeyOs::Other);
        let linux = ResolveContext { os: KeyOs::Other, ..kc(ShortcutContext::Caption) };
        let ctrl_alt_shift = canonical(KeyOs::Other, gpui_mods(true, true, true, false));
        assert_eq!(resolve_key("p", None, ctrl_alt_shift, linux, &linux_profile), Some(A::CopyPreviousPeopleOnly));
        let ctrl_shift = canonical(KeyOs::Other, gpui_mods(true, false, true, false));
        assert_eq!(
            resolve_key("p", None, ctrl_shift, linux, &linux_profile),
            Some(A::Run(Command::ProcessVariablesAll))
        );
    }

    #[test]
    fn copy_people_only_is_a_rebindable_rust_command() {
        use ShortcutAction as A;
        assert_eq!(Command::CopyPreviousPeopleOnly.id(), "rust.copyPreviousPeopleOnly");
        let mut profile = Preset::PhotoAgent.profile(KeyOs::Mac);
        profile.set(Some(crate::keyboard::profile::c("y", "ctrl-opt")), Command::CopyPreviousPeopleOnly, 0);
        let caption = kc(ShortcutContext::Caption);
        assert_eq!(resolve_key("y", None, m("ctrl-opt"), caption, &profile), Some(A::CopyPreviousPeopleOnly));
        assert_eq!(resolve_key_while_typing("y", None, m("ctrl-opt"), caption, &profile), Some(A::CopyPreviousPeopleOnly));
        assert_eq!(resolve_key("p", None, m("ctrl-shift"), caption, &profile), None, "the old chord is free");
        let repeat = ResolveContext { is_repeat: true, ..caption };
        assert_eq!(resolve_key_while_typing("y", None, m("ctrl-opt"), repeat, &profile), None);
    }

    #[test]
    fn mac_control_is_never_command() {
        let profile = Preset::PhotoAgent.profile(KeyOs::Mac);
        let ctrl = canonical(KeyOs::Mac, gpui_mods(true, false, false, false));
        assert!(ctrl.control && !ctrl.primary);
        let browser = kc(ShortcutContext::Browser);
        // ⌃E must not open Develop (it is Cocoa's end-of-line while typing).
        assert_eq!(resolve_key("e", None, ctrl, browser, &profile), None);
        // ⌃⌘S toggles the sidebar (macOS standard), never Save or Render.
        let ctrl_cmd = canonical(KeyOs::Mac, gpui_mods(true, false, false, true));
        assert_eq!(resolve_key("s", None, ctrl_cmd, browser, &profile), Some(ShortcutAction::ToggleSidebar));
        assert_eq!(resolve_key("q", None, ctrl, browser, &profile), None);
        assert_eq!(
            resolve_key("1", None, ctrl, browser, &profile),
            Some(ShortcutAction::ApplyTemplateShortcut(1))
        );
    }

    #[test]
    fn recorded_control_chord_fires() {
        let mut profile = Preset::PhotoAgent.profile(KeyOs::Mac);
        let chord = crate::keyboard::profile::c("x", "ctrl-cmd");
        assert_eq!(profile.validation_error(&chord, Command::CompareTwoImages, 1, KeyOs::Mac), None);
        profile.set(Some(chord), Command::CompareTwoImages, 1);
        let pressed = canonical(KeyOs::Mac, gpui_mods(true, false, false, true));
        assert_eq!(
            resolve_key("x", None, pressed, kc(ShortcutContext::Browser), &profile),
            Some(ShortcutAction::ToggleCompare)
        );
    }

    #[test]
    fn linux_ctrl_w_closes_tab_and_ctrl_shift_digits_apply_templates() {
        let profile = Preset::PhotoAgent.profile(KeyOs::Other);
        let linux = ResolveContext { os: KeyOs::Other, ..kc(ShortcutContext::Browser) };
        let ctrl = canonical(KeyOs::Other, gpui_mods(true, false, false, false));
        assert!(ctrl.primary && !ctrl.control);
        assert_eq!(resolve_key("w", None, ctrl, linux, &profile), Some(ShortcutAction::CloseTab));
        let ctrl_shift = canonical(KeyOs::Other, gpui_mods(true, false, true, false));
        assert_eq!(
            resolve_key("3", None, ctrl_shift, linux, &profile),
            Some(ShortcutAction::ApplyTemplateShortcut(3))
        );
        assert_eq!(resolve_key("a", None, ctrl_shift, linux, &profile), Some(ShortcutAction::AutoDraftBatch));
        assert_eq!(resolve_key("y", None, ctrl, linux, &profile), Some(ShortcutAction::Redo));
    }

    #[test]
    fn command_chords_take_swiftui_meanings() {
        use ShortcutAction as A;
        use ShortcutContext::Browser;
        assert_eq!(resolve("s", "cmd", Browser), Some(A::ExportSelection));
        assert_eq!(resolve("s", "cmd-shift", Browser), Some(A::Run(Command::RenderAll)));
        assert_eq!(resolve("p", "cmd", Browser), Some(A::SaveAndExpandVariables));
        assert_eq!(resolve("p", "cmd-shift", Browser), Some(A::Run(Command::ProcessVariablesAll)));
        assert_eq!(resolve("w", "cmd-shift", Browser), Some(A::Save));
        assert_eq!(resolve("d", "cmd", Browser), Some(A::Run(Command::DuplicateSelected)));
        assert_eq!(resolve("r", "cmd", Browser), Some(A::RotateCw));
        assert_eq!(resolve("r", "cmd-shift", Browser), Some(A::RotateCcw));
        assert_eq!(resolve("i", "cmd", Browser), Some(A::Run(Command::ShowRawMetadata)));
        assert_eq!(resolve("c", "cmd-opt", Browser), Some(A::CopyMetadata));
        assert_eq!(resolve("v", "cmd-opt", Browser), Some(A::PasteMetadata));
        assert_eq!(resolve("c", "cmd", Browser), None);
        assert_eq!(resolve("f", "cmd-shift", Browser), Some(A::Run(Command::ToggleCleanFeed)));
        assert_eq!(resolve("f", "cmd", Browser), Some(A::ToggleLoupe));
        assert_eq!(resolve("1", "cmd", Browser), Some(A::SetColor(ColorLabel::Red)));
        assert_eq!(resolve("8", "cmd", Browser), Some(A::SetColor(ColorLabel::Trash)));
        assert_eq!(resolve("0", "cmd", Browser), Some(A::SetColor(ColorLabel::None)));
        assert_eq!(resolve("b", "cmd", Browser), Some(A::NavLeft { extend: false }));
        assert_eq!(resolve("n", "cmd", Browser), Some(A::NavRight { extend: false }));
        assert_eq!(resolve("t", "cmd", Browser), Some(A::OpenQuickTemplateModal));
        assert_eq!(resolve("t", "cmd-shift", Browser), None); // Reserved for Person Names.
        assert_eq!(resolve("e", "cmd", Browser), Some(A::OpenEdit));
        assert_eq!(resolve("backspace", "cmd", Browser), Some(A::TrashSelection));
    }

    #[test]
    fn bare_keys_are_never_destructive() {
        use ShortcutAction as A;
        use ShortcutContext::*;
        assert_eq!(resolve("x", "", Browser), Some(A::SetColor(ColorLabel::Trash)));
        assert_eq!(resolve("backspace", "", Browser), None);
        assert_eq!(resolve("delete", "", Loupe), None);
        assert_eq!(resolve("r", "", Edit), None);
        assert_eq!(resolve("[", "", Browser), None);
        // X erases only while a brush is selected in Develop.
        let profile = Preset::PhotoAgent.profile(KeyOs::Mac);
        let brush = ResolveContext { brush_active: true, ..kc(Edit) };
        assert_eq!(resolve_key("x", None, m(""), brush, &profile), Some(A::ToggleBrushErase));
        assert_eq!(resolve("x", "", Edit), Some(A::SetColor(ColorLabel::Trash)));
        // Compare and Planning keep their focused-item deletes.
        assert_eq!(resolve("backspace", "", Compare), Some(A::TrashSelection));
        assert_eq!(resolve("backspace", "", Planning), Some(A::TrashSelection));
    }

    #[test]
    fn hidden_selections_suppress_culling() {
        use ShortcutAction as A;
        use ShortcutContext::*;
        for ctx in [Planning, Analysis, Deliver] {
            assert_eq!(resolve("3", "", ctx), None, "{ctx:?}");
            assert_eq!(resolve("1", "cmd", ctx), None, "{ctx:?}");
            assert_eq!(resolve("r", "cmd", ctx), None, "{ctx:?}");
            assert_eq!(resolve("1", "ctrl", ctx), None, "{ctx:?}");
        }
        assert_eq!(resolve("s", "cmd", Deliver), Some(A::ExportSelection));
        assert_eq!(resolve("s", "cmd", Planning), None);
        assert_eq!(resolve("n", "cmd", Planning), None);
        assert_eq!(resolve("n", "cmd", Analysis), Some(A::NavRight { extend: false }));
        // Repeats never re-rate.
        let profile = Preset::PhotoAgent.profile(KeyOs::Mac);
        let held = ResolveContext { is_repeat: true, ..kc(Browser) };
        assert_eq!(resolve_key("3", None, m(""), held, &profile), None);
    }

    #[test]
    fn workspace_keys_and_rust_single_keys() {
        use ShortcutAction as A;
        use ShortcutContext::*;
        assert_eq!(resolve("t", "", Browser), Some(A::ToggleTemplatesDrawer));
        assert_eq!(resolve("t", "", Edit), None);
        assert_eq!(resolve("w", "", Edit), Some(A::CycleScopeMode));
        assert_eq!(resolve("i", "", Loupe), Some(A::ToggleInfoHud));
        assert_eq!(resolve("i", "", Browser), Some(A::ToggleInspector));
        assert_eq!(resolve("c", "", Loupe), Some(A::ToggleCompare));
        assert_eq!(resolve("e", "", Loupe), Some(A::ToggleLoupeEdits));
        // ⌥S cycles the scaling filter in Full Screen only, as in SwiftUI.
        assert_eq!(resolve("s", "opt", Loupe), Some(A::ToggleScalingFilter));
        assert_ne!(resolve("s", "opt", Edit), Some(A::ToggleScalingFilter));
        assert_ne!(resolve("s", "opt", Browser), Some(A::ToggleScalingFilter));
        assert_eq!(resolve("3", "cmd", Loupe), Some(A::SetRating(3)));
        assert_eq!(resolve("6", "cmd-opt", Loupe), Some(A::SetColor(ColorLabel::Cyan)));
        assert_eq!(resolve("j", "", Edit), Some(A::Develop(DevelopGesture::AddRadialMask)));
        assert_eq!(resolve("j", "shift", Edit), Some(A::ToggleClippingOverlay));
        assert_eq!(resolve("c", "cmd", Edit), Some(A::CopyEdits));
        assert_eq!(resolve("v", "cmd", Edit), Some(A::PasteEdits));
        assert_eq!(resolve("v", "opt", Edit), Some(A::Develop(DevelopGesture::PasteWithCrop)));
        assert_eq!(resolve("v", "cmd-shift", Edit), Some(A::Develop(DevelopGesture::PasteWithCrop)));
        assert_eq!(resolve("v", "opt", Browser), Some(A::ToggleVariablesDrawer));
        assert_eq!(resolve("enter", "", Browser), Some(A::OpenInDefaultApp));
        assert_eq!(resolve("/", "shift-cmd", Browser), Some(A::ToggleShortcutsHelp));
        assert_eq!(resolve("k", "cmd-opt", Browser), Some(A::OpenKeyboardShortcuts));
        assert_eq!(
            resolve("delete", "ctrl-opt", Edit),
            Some(A::Develop(DevelopGesture::RemoveSelectedLayer))
        );
    }

    #[test]
    fn cheatsheet_follows_the_profile() {
        let mut profile = Preset::PhotoAgent.profile(KeyOs::Mac);
        let groups = shortcut_groups(&profile, KeyOs::Mac);
        let export = groups.iter().find(|g| g.title == "Export").unwrap();
        assert!(export.items.iter().any(|d| d.description == "Render Selected" && d.keys == "⌘S"));
        profile.set(None, Command::RenderSelected, 0);
        let groups = shortcut_groups(&profile, KeyOs::Mac);
        let export = groups.iter().find(|g| g.title == "Export").unwrap();
        assert!(!export.items.iter().any(|d| d.description == "Render Selected"));
    }
}
