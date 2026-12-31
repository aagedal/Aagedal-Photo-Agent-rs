//! Keyboard commands: SwiftUI's 70 `KeyboardShortcutCommand`s, in SwiftUI's order and with its
//! raw values, followed by Rust-only commands.
//!
//! The SwiftUI raw values are the keys of `keyboardShortcutProfile.v1` and `.apkeys` files, so
//! they must never change. Rust-only commands use ids prefixed `rust.`; SwiftUI ignores them
//! when it reads a document (it iterates its own `allCases`).

use super::chord::{KeyChord, KeyMods, KeyOs};

/// Groups commands in the shortcut editor (SwiftUI `KeyboardShortcutCategory`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Category {
    RatingAndLabel,
    File,
    Browser,
    Image,
    Metadata,
    Templates,
    Develop,
    Export,
    View,
    Scopes,
    Upload,
}

impl Category {
    pub const ALL: [Category; 11] = [
        Category::RatingAndLabel,
        Category::File,
        Category::Browser,
        Category::Image,
        Category::Metadata,
        Category::Templates,
        Category::Develop,
        Category::Export,
        Category::View,
        Category::Scopes,
        Category::Upload,
    ];

    /// The section title, translated for display.
    pub fn title(self) -> &'static str {
        crate::l10n::tr(self.english_title())
    }

    /// The English title: the catalog key for [`Self::title`], also matched by searches.
    pub fn english_title(self) -> &'static str {
        match self {
            Category::RatingAndLabel => "Rating & Label",
            Category::File => "File",
            Category::Browser => "Browser",
            Category::Image => "Image",
            Category::Metadata => "Metadata",
            Category::Templates => "Templates",
            Category::Develop => "Develop",
            Category::Export => "Export",
            Category::View => "View",
            Category::Scopes => "Scopes",
            Category::Upload => "Upload",
        }
    }
}

/// What a culling command does (SwiftUI `KeyboardCullingAction`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CullingAction {
    Rating(u8),
    /// SwiftUI `ColorLabel.shortcutIndex` (0 = none … 8 = trash).
    ColorLabel(u8),
}

macro_rules! define_commands {
    ($( $variant:ident = $id:literal, $title:literal, $short:literal, $cat:ident; )*) => {
        /// A command that a keyboard shortcut can run.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum Command {
            $( $variant, )*
        }

        impl Command {
            /// Every command: SwiftUI's in `allCases` order, then Rust-only ones.
            pub const ALL: &'static [Command] = &[ $( Command::$variant, )* ];

            /// The raw value stored in profiles and preset files.
            pub fn id(self) -> &'static str {
                match self { $( Command::$variant => $id, )* }
            }

            /// The editor's title (SwiftUI `displayName`), translated for display.
            pub fn title(self) -> &'static str {
                crate::l10n::tr(self.english_title())
            }

            /// The English title: the catalog key for [`Self::title`], also matched by
            /// searches so typing either language finds the command.
            pub fn english_title(self) -> &'static str {
                match self { $( Command::$variant => $title, )* }
            }

            /// A few words that fit on a key of the editor's keyboard (SwiftUI `shortTitle`),
            /// translated for display.
            pub fn short_title(self) -> &'static str {
                crate::l10n::tr(self.english_short_title())
            }

            /// The English short title, the catalog key for [`Self::short_title`].
            pub fn english_short_title(self) -> &'static str {
                match self { $( Command::$variant => $short, )* }
            }

            pub fn category(self) -> Category {
                match self { $( Command::$variant => Category::$cat, )* }
            }
        }
    };
}

define_commands! {
    // --- SwiftUI `KeyboardShortcutCommand`, in declaration order (do not reorder). ---
    ClearRating = "clearRating", "Clear rating", "No Stars", RatingAndLabel;
    RateOne = "rateOne", "Rate 1 star", "★", RatingAndLabel;
    RateTwo = "rateTwo", "Rate 2 stars", "★★", RatingAndLabel;
    RateThree = "rateThree", "Rate 3 stars", "★★★", RatingAndLabel;
    RateFour = "rateFour", "Rate 4 stars", "★★★★", RatingAndLabel;
    RateFive = "rateFive", "Rate 5 stars", "★★★★★", RatingAndLabel;
    ClearLabel = "clearLabel", "Clear color label", "No Label", RatingAndLabel;
    LabelRed = "labelRed", "Set red label", "Red", RatingAndLabel;
    LabelYellow = "labelYellow", "Set yellow label", "Yellow", RatingAndLabel;
    LabelGreen = "labelGreen", "Set green label", "Green", RatingAndLabel;
    LabelBlue = "labelBlue", "Set blue label", "Blue", RatingAndLabel;
    LabelPurple = "labelPurple", "Set purple label", "Purple", RatingAndLabel;
    // SwiftUI's raw values say White / Black; the labels they set are Cyan and Brown.
    LabelWhite = "labelWhite", "Set cyan label", "Cyan", RatingAndLabel;
    LabelBlack = "labelBlack", "Set brown label", "Brown", RatingAndLabel;
    LabelTrash = "labelTrash", "Set trash label", "Trash Label", RatingAndLabel;
    OpenFolder = "openFolder", "Open Folder", "Open", File;
    ShowImport = "showImport", "Import Photos", "Import", File;
    ShowWebImport = "showWebImport", "Import from Web URL", "Web Import", File;
    BackupEditedFiles = "backupEditedFiles", "Back Up Edited Files", "Back Up", File;
    RenderSelected = "renderSelected", "Render Selected", "Render", Export;
    AdvancedExportSelected = "advancedExportSelected", "Advanced Export Selected", "Adv. Export", Export;
    RenderAll = "renderAll", "Render All", "Render All", Export;
    SaveAsJpeg = "saveAsJPEG", "Save as JPEG", "JPEG", Export;
    SaveAsPng = "saveAsPNG", "Save as PNG", "PNG", Export;
    RenameSelected = "renameSelected", "Rename", "Rename", Image;
    DuplicateSelected = "duplicateSelected", "Duplicate", "Duplicate", Image;
    OpenInEditor = "openInEditor", "Open in Editor", "Editor", Image;
    DeleteSelected = "deleteSelected", "Move to Trash", "Trash", Image;
    MoveRejectedToFolder = "moveRejectedToFolder", "Move Rejected to Folder", "Move Rejects", Image;
    RotateClockwise = "rotateClockwise", "Rotate Right", "Rotate ↻", Image;
    RotateCounterclockwise = "rotateCounterclockwise", "Rotate Left", "Rotate ↺", Image;
    AddNewMask = "addNewMask", "Add New Mask", "New Mask", Develop;
    RemoveOrResetSelectedEditLayer = "removeOrResetSelectedEditLayer", "Remove or Reset Selected Edit Layer", "Remove Layer", Develop;
    AutoDraft = "autoDraft", "Auto Draft", "Auto Draft", Develop;
    ResetAllEdits = "resetAllEdits", "Reset All Edits", "Reset Edits", Develop;
    RemoveAllIptc = "removeAllIPTC", "Remove All IPTC Metadata", "Strip IPTC", Metadata;
    ProcessVariablesSelected = "processVariablesSelected", "Process Variables", "Variables", Metadata;
    ProcessVariablesAll = "processVariablesAll", "Process Variables in All Images", "Variables All", Metadata;
    WriteAllPendingMetadata = "writeAllPendingMetadata", "Write All Pending Metadata", "Write Pending", Metadata;
    ShowTemplatePalette = "showTemplatePalette", "Apply Template", "Templates", Metadata;
    ShowVariableReference = "showVariableReference", "Variable Reference", "Var. Reference", Metadata;
    ShowRawMetadata = "showRawMetadata", "Show Raw Metadata", "Raw Metadata", Metadata;
    ShowStructuredKeywords = "showStructuredKeywords", "Structured Keywords", "Keywords", Metadata;
    RenderAndSignSelected = "renderAndSignSelected", "Render and Sign Selected", "Render & Sign", Export;
    CopyIptcMetadata = "copyIPTCMetadata", "Copy IPTC Metadata", "Copy IPTC", Metadata;
    PasteIptcMetadata = "pasteIPTCMetadata", "Paste IPTC Metadata", "Paste IPTC", Metadata;
    OpenCaptionWorkspace = "openCaptionWorkspace", "Caption Workspace", "Captions", Browser;
    SelectPreviousImage = "selectPreviousImage", "Previous Image", "Prev Image", Browser;
    SelectNextImage = "selectNextImage", "Next Image", "Next Image", Browser;
    ToggleHdr = "toggleHDR", "Toggle HDR", "HDR", View;
    ScopeWaveform = "scopeWaveform", "Waveform", "Waveform", Scopes;
    ScopeParade = "scopeParade", "Parade", "Parade", Scopes;
    ScopeVectorscope = "scopeVectorscope", "Vectorscope", "Vectorscope", Scopes;
    ScopeGamut = "scopeGamut", "Gamut", "Gamut", Scopes;
    ToggleGamutClipping = "toggleGamutClipping", "Toggle Gamut Clipping", "Gamut Clip", Scopes;
    ToggleCleanFeed = "toggleCleanFeed", "Toggle Clean Feed", "Clean Feed", View;
    UploadSelected = "uploadSelected", "Upload Selected", "Upload", Upload;
    UploadAll = "uploadAll", "Upload All", "Upload All", Upload;
    NewBrowserTab = "newBrowserTab", "New Tab", "New Tab", Browser;
    ShowNextBrowserTab = "showNextBrowserTab", "Show Next Tab", "Next Tab", Browser;
    ShowPreviousBrowserTab = "showPreviousBrowserTab", "Show Previous Tab", "Prev Tab", Browser;
    TemplateOne = "templateOne", "Apply Template 1", "Template 1", Templates;
    TemplateTwo = "templateTwo", "Apply Template 2", "Template 2", Templates;
    TemplateThree = "templateThree", "Apply Template 3", "Template 3", Templates;
    TemplateFour = "templateFour", "Apply Template 4", "Template 4", Templates;
    TemplateFive = "templateFive", "Apply Template 5", "Template 5", Templates;
    TemplateSix = "templateSix", "Apply Template 6", "Template 6", Templates;
    TemplateSeven = "templateSeven", "Apply Template 7", "Template 7", Templates;
    TemplateEight = "templateEight", "Apply Template 8", "Template 8", Templates;
    TemplateNine = "templateNine", "Apply Template 9", "Template 9", Templates;

    // --- Rust-only commands (ids prefixed `rust.`; SwiftUI ignores them). ---
    TemplatesDrawer = "rust.templatesDrawer", "Templates Drawer", "Tpl Drawer", Metadata;
    VariablesDrawer = "rust.variablesDrawer", "Variables Drawer", "Vars", Metadata;
    KeywordsDrawer = "rust.keywordsDrawer", "Keywords Drawer", "Kw Drawer", Metadata;
    TeamsDrawer = "rust.teamsDrawer", "Teams Library", "Teams", Metadata;
    MetadataTools = "rust.metadataTools", "Find & Replace / Shift Time", "Find/Repl", Metadata;
    FocusHeadline = "rust.focusHeadline", "Focus Headline", "Headline", Metadata;
    FocusAddKeyword = "rust.focusAddKeyword", "Focus Add Keyword", "Keyword+", Metadata;
    FocusAddPerson = "rust.focusAddPerson", "Focus Add Person", "Person+", Metadata;
    NextMissingMetadata = "rust.nextMissingMetadata", "Next Missing Metadata", "Fix Next", Metadata;
    CopyPreviousMetadata = "rust.copyPreviousMetadata", "Copy Previous Photo's Metadata", "Copy Prev", Metadata;
    // SwiftUI has no command id for this; its Caption Workspace hard-codes ⌃⇧P (CWV:1667).
    CopyPreviousPeopleOnly = "rust.copyPreviousPeopleOnly", "Copy People Only from Previous Photo", "Ppl Prev", Metadata;
    TemplateEditor = "rust.templateEditor", "Template Editor", "Tpl Editor", Metadata;
    OpenFolderKey = "rust.openFolderKey", "Open Folder (single key)", "Open", File;
    RefreshFolder = "rust.refreshFolder", "Refresh Folder", "Refresh", File;
    CopyImagePaths = "rust.copyImagePaths", "Copy Image Paths", "Paths", File;
    RenameDrawer = "rust.renameDrawer", "Batch Rename Drawer", "Batch Rename", Image;
    UploadDrawer = "rust.uploadDrawer", "Upload Queue", "Up Queue", Upload;
    ExportDrawer = "rust.exportDrawer", "Export Drawer", "Exp Drawer", Export;
    QuickExport = "rust.quickExport", "Quick Export Selection", "Quick Exp", Export;
    Organize = "rust.organize", "Organize (Browser Grid)", "Organize", Browser;
    CompareTwoImages = "rust.compareTwoImages", "Compare Two Images", "Compare", Browser;
    MetadataReview = "rust.metadataReview", "Metadata Review", "Review", View;
    CaptionWorkspaceKey = "rust.captionWorkspaceKey", "Caption Workspace (single key)", "Captions", Browser;
    FocusSearch = "rust.focusSearch", "Focus Search", "Search", Browser;
    CycleSortField = "rust.cycleSortField", "Cycle Sort Field", "Sort", Browser;
    ReverseSortOrder = "rust.reverseSortOrder", "Reverse Sort Order", "Rev Sort", Browser;
    SortBySimilarity = "rust.sortBySimilarity", "Sort by Visual Similarity", "Similar", Browser;
    DeselectOthers = "rust.deselectOthers", "Deselect Others", "Deselect", Browser;
    ClearFilters = "rust.clearFilters", "Clear All Filters", "Clr Filters", Browser;
    FilterAllRatings = "rust.filterAllRatings", "Filter: Any Rating", "Any ★", Browser;
    FilterOneStar = "rust.filterOneStar", "Filter: 1 Star or More", "≥ ★", Browser;
    FilterTwoStars = "rust.filterTwoStars", "Filter: 2 Stars or More", "≥ ★★", Browser;
    FilterThreeStars = "rust.filterThreeStars", "Filter: 3 Stars or More", "≥ ★★★", Browser;
    FilterFourStars = "rust.filterFourStars", "Filter: 4 Stars or More", "≥ ★★★★", Browser;
    FilterFiveStars = "rust.filterFiveStars", "Filter: 5 Stars", "≥ ★★★★★", Browser;
    FilterRed = "rust.filterRed", "Filter: Red Label", "Flt Red", Browser;
    FilterYellow = "rust.filterYellow", "Filter: Yellow Label", "Flt Yellow", Browser;
    FilterGreen = "rust.filterGreen", "Filter: Green Label", "Flt Green", Browser;
    FilterBlue = "rust.filterBlue", "Filter: Blue Label", "Flt Blue", Browser;
    ToggleRejectFlag = "rust.toggleRejectFlag", "Toggle Reject Flag", "Reject", RatingAndLabel;
    ToggleAutoAdvance = "rust.toggleAutoAdvance", "Toggle Auto-Advance", "Auto-Adv", RatingAndLabel;
    ToggleSidebar = "rust.toggleSidebar", "Show/Hide Sidebar", "Sidebar", View;
    ToggleInspector = "rust.toggleInspector", "Toggle Inspector", "Inspector", View;
    ToggleFaces = "rust.toggleFaces", "Toggle Faces", "Faces", View;
    ExpandedFaceGroups = "rust.expandedFaceGroups", "Expanded Face Groups", "Face Groups", View;
    ZoomIn = "rust.zoomIn", "Zoom In / Larger Thumbnails", "Zoom +", View;
    ZoomOut = "rust.zoomOut", "Zoom Out / Smaller Thumbnails", "Zoom −", View;
    CycleScopes = "rust.cycleScopes", "Cycle Scopes", "Scopes", Scopes;
    BeforeAfter = "rust.beforeAfter", "Before / After", "Before/After", Develop;
    CopyDevelopSettings = "rust.copyDevelopSettings", "Copy Develop Settings", "Copy Dev", Develop;
    PasteDevelopSettings = "rust.pasteDevelopSettings", "Paste Develop Settings", "Paste Dev", Develop;
    ShortcutsHelp = "rust.shortcutsHelp", "Keyboard Shortcuts Help", "Help", View;
}

/// The number of SwiftUI commands at the start of [`Command::ALL`].
pub const SWIFT_COMMAND_COUNT: usize = 70;

impl Command {
    pub fn from_id(id: &str) -> Option<Command> {
        Command::ALL.iter().copied().find(|c| c.id() == id)
    }

    /// The commands SwiftUI knows, in `allCases` order.
    pub fn swift() -> &'static [Command] {
        &Command::ALL[..SWIFT_COMMAND_COUNT]
    }

    /// Whether SwiftUI knows this command (and stores it in profiles).
    pub fn is_swift(self) -> bool {
        (self as usize) < SWIFT_COMMAND_COUNT
    }

    pub fn culling_action(self) -> Option<CullingAction> {
        use Command::*;
        Some(match self {
            ClearRating => CullingAction::Rating(0),
            RateOne => CullingAction::Rating(1),
            RateTwo => CullingAction::Rating(2),
            RateThree => CullingAction::Rating(3),
            RateFour => CullingAction::Rating(4),
            RateFive => CullingAction::Rating(5),
            ClearLabel => CullingAction::ColorLabel(0),
            LabelRed => CullingAction::ColorLabel(1),
            LabelYellow => CullingAction::ColorLabel(2),
            LabelGreen => CullingAction::ColorLabel(3),
            LabelBlue => CullingAction::ColorLabel(4),
            LabelPurple => CullingAction::ColorLabel(5),
            LabelWhite => CullingAction::ColorLabel(6),
            LabelBlack => CullingAction::ColorLabel(7),
            LabelTrash => CullingAction::ColorLabel(8),
            _ => return None,
        })
    }

    /// Ratings and labels: focus-aware, applied to the selection, never shown with bare keys
    /// in menus.
    pub fn is_culling(self) -> bool {
        self.culling_action().is_some()
    }

    pub const RATINGS: [Command; 6] = [
        Command::ClearRating,
        Command::RateOne,
        Command::RateTwo,
        Command::RateThree,
        Command::RateFour,
        Command::RateFive,
    ];

    pub const LABELS: [Command; 9] = [
        Command::ClearLabel,
        Command::LabelRed,
        Command::LabelYellow,
        Command::LabelGreen,
        Command::LabelBlue,
        Command::LabelPurple,
        Command::LabelWhite,
        Command::LabelBlack,
        Command::LabelTrash,
    ];

    pub const TEMPLATES: [Command; 9] = [
        Command::TemplateOne,
        Command::TemplateTwo,
        Command::TemplateThree,
        Command::TemplateFour,
        Command::TemplateFive,
        Command::TemplateSix,
        Command::TemplateSeven,
        Command::TemplateEight,
        Command::TemplateNine,
    ];

    /// SwiftUI `templateCommand(slot:)`, slots 1–9.
    pub fn template(slot: u8) -> Option<Command> {
        (1..=9).contains(&slot).then(|| Command::TEMPLATES[slot as usize - 1])
    }

    pub fn template_slot(self) -> Option<u8> {
        Command::TEMPLATES.iter().position(|c| *c == self).map(|i| i as u8 + 1)
    }

    /// SwiftUI `defaultChord` (app commands only; culling defaults come from the presets).
    pub fn swift_default_chord(self) -> Option<KeyChord> {
        use Command::*;
        let (key, mods) = match self {
            OpenFolder => ("o", "cmd"),
            ShowImport => ("i", "cmd-shift"),
            RenderSelected => ("s", "cmd"),
            RenderAll => ("s", "cmd-shift"),
            DuplicateSelected => ("d", "cmd"),
            OpenInEditor => ("e", "cmd"),
            DeleteSelected => ("delete", "cmd"),
            RotateClockwise => ("r", "cmd"),
            RotateCounterclockwise => ("r", "cmd-shift"),
            AddNewMask => ("j", "cmd"),
            RemoveOrResetSelectedEditLayer => ("delete", "ctrl-opt"),
            AutoDraft => ("a", "cmd-shift"),
            ProcessVariablesSelected => ("p", "cmd"),
            ProcessVariablesAll => ("p", "cmd-shift"),
            WriteAllPendingMetadata => ("w", "cmd-shift"),
            ShowTemplatePalette => ("t", "cmd"),
            ShowVariableReference => ("v", "opt"),
            ShowRawMetadata => ("i", "cmd"),
            ShowStructuredKeywords => ("k", "cmd-shift"),
            RenderAndSignSelected => ("s", "cmd-opt"),
            CopyIptcMetadata => ("c", "cmd-opt"),
            PasteIptcMetadata => ("v", "cmd-opt"),
            OpenCaptionWorkspace => ("m", "cmd-shift"),
            SelectPreviousImage => ("b", "cmd"),
            SelectNextImage => ("n", "cmd"),
            ToggleHdr => ("h", "ctrl-opt"),
            ScopeWaveform => ("1", "ctrl-opt"),
            ScopeParade => ("2", "ctrl-opt"),
            ScopeVectorscope => ("3", "ctrl-opt"),
            ScopeGamut => ("4", "ctrl-opt"),
            ToggleGamutClipping => ("g", "ctrl-opt"),
            ToggleCleanFeed => ("f", "cmd-shift"),
            UploadSelected => ("u", "cmd"),
            UploadAll => ("u", "cmd-shift"),
            NewBrowserTab => ("t", "cmd-opt"),
            ShowNextBrowserTab => ("n", "cmd-opt"),
            ShowPreviousBrowserTab => ("b", "cmd-opt"),
            TemplateOne => ("1", "ctrl"),
            TemplateTwo => ("2", "ctrl"),
            TemplateThree => ("3", "ctrl"),
            TemplateFour => ("4", "ctrl"),
            TemplateFive => ("5", "ctrl"),
            TemplateSix => ("6", "ctrl"),
            TemplateSeven => ("7", "ctrl"),
            TemplateEight => ("8", "ctrl"),
            TemplateNine => ("9", "ctrl"),
            _ => return None,
        };
        Some(chord(key, mods))
    }

    /// The default shortcuts of an app (non-culling) command on `os`, in slot order.
    ///
    /// SwiftUI commands get SwiftUI's default. On Linux and Windows, where Super (canonical ⌃)
    /// chords belong to the desktop, commands whose default uses ⌃ also get the alternate from
    /// docs/parity/gap-ui-shortcuts.md §2.4 as their second shortcut.
    pub fn default_chords(self, os: KeyOs) -> Vec<KeyChord> {
        use Command::*;
        if self.is_culling() {
            return Vec::new();
        }
        if self.is_swift() {
            let mut out: Vec<KeyChord> = self.swift_default_chord().into_iter().collect();
            if os == KeyOs::Other
                && let Some(alt) = self.non_mac_alternate()
            {
                out.push(alt);
            }
            return out;
        }
        if self == CopyPreviousPeopleOnly {
            return vec![KeyChord::new("p", crate::shortcuts::copy_people_only_mods(os))];
        }
        let specs: &[(&str, &str)] = match self {
            TemplatesDrawer => &[("t", "")],
            VariablesDrawer => &[("v", "")],
            KeywordsDrawer => &[("k", "shift")],
            TeamsDrawer => &[("t", "shift")],
            MetadataTools => &[("h", "cmd-shift")],
            FocusHeadline => &[("m", "")],
            FocusAddKeyword => &[("k", "")],
            FocusAddPerson => &[("p", "")],
            NextMissingMetadata => &[("n", "opt")],
            OpenFolderKey => &[("o", "")],
            RenameDrawer => &[("f2", "")],
            UploadDrawer => &[("u", "")],
            ExportDrawer => &[("e", "cmd-shift")],
            QuickExport => &[("e", "cmd-opt")],
            Organize => &[("g", "cmd")],
            CompareTwoImages => &[("d", "cmd-shift")],
            CaptionWorkspaceKey => &[("c", "shift")],
            FocusSearch => &[("/", "")],
            CycleSortField => &[("s", "")],
            ReverseSortOrder => &[("s", "shift")],
            SortBySimilarity => &[("v", "shift")],
            ClearFilters => &[("x", "opt")],
            FilterAllRatings => &[("0", "opt")],
            FilterOneStar => &[("1", "opt")],
            FilterTwoStars => &[("2", "opt")],
            FilterThreeStars => &[("3", "opt")],
            FilterFourStars => &[("4", "opt")],
            FilterFiveStars => &[("5", "opt")],
            FilterRed => &[("6", "opt")],
            FilterYellow => &[("7", "opt")],
            FilterGreen => &[("8", "opt")],
            FilterBlue => &[("9", "opt")],
            ToggleRejectFlag => &[("x", "shift")],
            ToggleAutoAdvance => &[("a", "shift")],
            ToggleSidebar => &[("s", "ctrl-cmd"), ("\\", "cmd")],
            ToggleInspector => &[("i", ""), ("i", "shift")],
            ToggleFaces => &[("f", "")],
            ExpandedFaceGroups => &[("f", "shift")],
            ZoomIn => &[("=", ""), ("=", "cmd")],
            ZoomOut => &[("-", ""), ("-", "cmd")],
            CycleScopes => &[("w", "")],
            BeforeAfter => &[("\\", "")],
            CopyDevelopSettings => &[("c", "cmd-shift")],
            _ => &[],
        };
        specs.iter().map(|(k, m)| chord(k, m)).collect()
    }

    /// The Linux / Windows alternate for a SwiftUI default that uses canonical ⌃ (Super).
    fn non_mac_alternate(self) -> Option<KeyChord> {
        use Command::*;
        if let Some(slot) = self.template_slot() {
            return Some(chord(&slot.to_string(), "cmd-shift"));
        }
        let (key, mods) = match self {
            ScopeWaveform => ("1", "cmd-opt-shift"),
            ScopeParade => ("2", "cmd-opt-shift"),
            ScopeVectorscope => ("3", "cmd-opt-shift"),
            ScopeGamut => ("4", "cmd-opt-shift"),
            ToggleGamutClipping => ("g", "cmd-opt-shift"),
            ToggleHdr => ("h", "cmd-opt-shift"),
            RemoveOrResetSelectedEditLayer => ("delete", "cmd-shift"),
            _ => return None,
        };
        Some(chord(key, mods))
    }

    /// SwiftUI `hasDevelopContextOverride`: in Develop, ⌘D (hold to mute the layer) and ⌥V
    /// (paste with crop) keep their Develop meaning at their original chord.
    pub fn has_develop_context_override(self, chord: &KeyChord) -> bool {
        (self == Command::DuplicateSelected && *chord == KeyChord::new("d", KeyMods::COMMAND))
            || (self == Command::ShowVariableReference
                && *chord == KeyChord::new("v", KeyMods::OPTION))
    }
}

/// `chord("s", "cmd-shift")`: a key plus canonical modifier names.
pub(crate) fn chord(key: &str, mods: &str) -> KeyChord {
    let mut m = KeyMods::NONE;
    for part in mods.split('-').filter(|p| !p.is_empty()) {
        m = m | match part {
            "cmd" => KeyMods::COMMAND,
            "opt" => KeyMods::OPTION,
            "ctrl" => KeyMods::CONTROL,
            "shift" => KeyMods::SHIFT,
            other => panic!("unknown modifier {other}"),
        };
    }
    KeyChord::new(key, m)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swift_commands_keep_swiftui_raw_values_and_order() {
        let ids: Vec<_> = Command::swift().iter().map(|c| c.id()).collect();
        let expected = "clearRating rateOne rateTwo rateThree rateFour rateFive clearLabel labelRed \
            labelYellow labelGreen labelBlue labelPurple labelWhite labelBlack labelTrash openFolder \
            showImport showWebImport backupEditedFiles renderSelected advancedExportSelected renderAll \
            saveAsJPEG saveAsPNG renameSelected duplicateSelected openInEditor deleteSelected \
            moveRejectedToFolder rotateClockwise rotateCounterclockwise addNewMask \
            removeOrResetSelectedEditLayer autoDraft resetAllEdits removeAllIPTC \
            processVariablesSelected processVariablesAll writeAllPendingMetadata showTemplatePalette \
            showVariableReference showRawMetadata showStructuredKeywords renderAndSignSelected \
            copyIPTCMetadata pasteIPTCMetadata openCaptionWorkspace selectPreviousImage \
            selectNextImage toggleHDR scopeWaveform scopeParade scopeVectorscope scopeGamut \
            toggleGamutClipping toggleCleanFeed uploadSelected uploadAll newBrowserTab \
            showNextBrowserTab showPreviousBrowserTab templateOne templateTwo templateThree \
            templateFour templateFive templateSix templateSeven templateEight templateNine";
        assert_eq!(ids, expected.split_whitespace().collect::<Vec<_>>());
        assert!(Command::ALL[SWIFT_COMMAND_COUNT..].iter().all(|c| c.id().starts_with("rust.")));
        for c in Command::ALL {
            assert_eq!(Command::from_id(c.id()), Some(*c));
        }
    }

    #[test]
    fn template_slots_map_to_control_digits() {
        for slot in 1..=9u8 {
            let cmd = Command::template(slot).unwrap();
            assert_eq!(cmd.swift_default_chord(), Some(chord(&slot.to_string(), "ctrl")));
            assert_eq!(
                cmd.default_chords(KeyOs::Other),
                vec![chord(&slot.to_string(), "ctrl"), chord(&slot.to_string(), "cmd-shift")]
            );
        }
        assert_eq!(Command::template(0), None);
        assert_eq!(Command::template(10), None);
    }
}
