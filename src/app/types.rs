use super::*;

pub(super) const THUMB_MAX_EDGE: u32 = 380;
pub(super) const WORKING_MAX_EDGE: u32 = 2560;
pub(super) const INTERACTIVE_DRAG_MAX_EDGE: u32 = 1800;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum CompareSubMode {
    #[default]
    SelectCandidate,
    MultiFrame,
    Versions,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum CompareLayout {
    #[default]
    SideBySide,
    Stacked,
    Wipe,
}

impl CompareLayout {
    pub(super) const ALL: [Self; 3] = [Self::SideBySide, Self::Stacked, Self::Wipe];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::SideBySide => tr!("Side by Side"),
            Self::Stacked => tr!("Stacked"),
            Self::Wipe => tr!("Wipe"),
        }
    }
}

pub(super) enum BrowserUndoAction {
    Trash(TrashBatch),
    MetadataBatch {
        label: String,
        before: Vec<(PathBuf, PhotoMetadata)>,
        after: Vec<(PathBuf, PhotoMetadata)>,
    },
}

/// Adaptive `(cols, rows)` grid layout for 1..=12 side-by-side compare frames.
pub(super) fn compare_grid_dims(count: usize) -> (usize, usize) {
    match count {
        0 | 1 => (1, 1),
        2 => (2, 1),
        3 => (3, 1),
        4 => (2, 2),
        5 | 6 => (3, 2),
        7..=9 => (3, 3),
        _ => (4, 3),
    }
}

/// Remove `target` from a multi-frame burst elimination list (preserving at least 1 winner).
pub(super) fn eliminate_compare_frame(
    frames: &mut Vec<usize>,
    undo_stack: &mut Vec<usize>,
    target: usize,
) -> Option<usize> {
    if frames.len() <= 1 {
        return frames.first().copied();
    }
    let pos = frames.iter().position(|&i| i == target)?;
    frames.remove(pos);
    undo_stack.push(target);
    let next_pos = pos.min(frames.len().saturating_sub(1));
    frames.get(next_pos).copied()
}

/// Restore the most recently eliminated frame in a burst elimination session.
pub(super) fn undo_eliminate_compare_frame(
    frames: &mut Vec<usize>,
    undo_stack: &mut Vec<usize>,
) -> Option<usize> {
    let restored = undo_stack.pop()?;
    if !frames.contains(&restored) && frames.len() < 12 {
        frames.push(restored);
    }
    Some(restored)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrimaryWorkspaceTab {
    Planning,
    Organize,
    Develop,
    Review,
    Deliver,
    Analysis,
}

impl PrimaryWorkspaceTab {
    #[allow(dead_code)]
    pub const ALL: [Self; 6] = [
        Self::Planning,
        Self::Organize,
        Self::Develop,
        Self::Review,
        Self::Deliver,
        Self::Analysis,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Planning => "Planning",
            Self::Organize => "Organize",
            Self::Develop => "Develop",
            Self::Review => "Review",
            Self::Deliver => "Deliver",
            Self::Analysis => "Analysis",
        }
    }

    pub fn from_label(raw: &str) -> Self {
        match raw.trim() {
            "Planning" => Self::Planning,
            "Organize" => Self::Organize,
            "Develop" => Self::Develop,
            "Review" => Self::Review,
            "Deliver" => Self::Deliver,
            "Analysis" => Self::Analysis,
            _ => Self::Organize,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DeliverSelectionScope {
    #[default]
    Selected,
    Rated,
    AllVisible,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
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

impl ViewMode {
    pub(super) fn shortcut_context(self) -> ShortcutContext {
        match self {
            Self::Planning => ShortcutContext::Planning,
            Self::Browser => ShortcutContext::Browser,
            Self::Loupe => ShortcutContext::Loupe,
            Self::Compare => ShortcutContext::Compare,
            Self::Caption => ShortcutContext::Caption,
            Self::Deliver => ShortcutContext::Deliver,
            Self::Analysis => ShortcutContext::Analysis,
            Self::Faces => ShortcutContext::Faces,
            Self::Edit => ShortcutContext::Edit,
        }
    }

    /// Primary 6-tab toolbar highlight matching SwiftUI 3.0.0-beta.10 `MainViewMode.primaryWorkspaceTab`.
    pub(super) fn primary_workspace_tab(self) -> Option<PrimaryWorkspaceTab> {
        match self {
            Self::Planning => Some(PrimaryWorkspaceTab::Planning),
            Self::Browser => Some(PrimaryWorkspaceTab::Organize),
            Self::Edit => Some(PrimaryWorkspaceTab::Develop),
            Self::Caption => Some(PrimaryWorkspaceTab::Review),
            Self::Deliver => Some(PrimaryWorkspaceTab::Deliver),
            Self::Analysis => Some(PrimaryWorkspaceTab::Analysis),
            Self::Loupe | Self::Compare | Self::Faces => None,
        }
    }

    /// Workspaces that auto-collapse the left sidebar for maximum canvas focus (SwiftUI `usesFocusedWorkspace`).
    pub(super) fn uses_focused_workspace(self) -> bool {
        matches!(
            self,
            Self::Caption | Self::Analysis | Self::Compare | Self::Deliver
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PersonShownFilter {
    #[default]
    Any,
    HasPerson,
    NoPerson,
}

impl PersonShownFilter {
    pub const ALL: [Self; 3] = [Self::Any, Self::HasPerson, Self::NoPerson];
    pub fn label(self) -> &'static str {
        match self {
            Self::Any => tr!("Any"),
            Self::HasPerson => tr!("Has Person"),
            Self::NoPerson => tr!("No Person"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RequiredMetadataFilter {
    #[default]
    Any,
    Complete,
    Incomplete,
}

impl RequiredMetadataFilter {
    pub const ALL: [Self; 3] = [Self::Any, Self::Complete, Self::Incomplete];
    pub fn label(self) -> &'static str {
        match self {
            Self::Any => tr!("Any"),
            Self::Complete => tr!("Complete"),
            Self::Incomplete => tr!("Incomplete"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MissingFieldKind {
    Headline,
    Description,
    Keywords,
    PersonShown,
    Creator,
    Copyright,
    City,
    Country,
}

impl MissingFieldKind {
    pub const ALL: [Self; 8] = [
        Self::Headline,
        Self::Description,
        Self::Keywords,
        Self::PersonShown,
        Self::Creator,
        Self::Copyright,
        Self::City,
        Self::Country,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Headline => tr!("Headline"),
            Self::Description => tr!("Description"),
            Self::Keywords => tr!("Keywords"),
            Self::PersonShown => tr!("Person Shown"),
            Self::Creator => tr!("Creator"),
            Self::Copyright => tr!("Copyright"),
            Self::City => tr!("City"),
            Self::Country => tr!("Country"),
        }
    }

    pub fn is_missing_in(self, m: &PhotoMetadata) -> bool {
        match self {
            Self::Headline => m.headline.trim().is_empty(),
            Self::Description => m.description.trim().is_empty(),
            Self::Keywords => m.keywords.is_empty(),
            Self::PersonShown => m.person_shown.is_empty(),
            Self::Creator => m.creators.iter().all(|c| c.trim().is_empty()),
            Self::Copyright => m.copyright.trim().is_empty(),
            Self::City => m.location_created.city.trim().is_empty(),
            Self::Country => m.location_created.country.trim().is_empty(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StarFilterMode {
    #[default]
    AtLeast,
    Exact,
    Unrated,
}

impl StarFilterMode {
    pub(super) fn next(self) -> Self {
        match self {
            Self::AtLeast => Self::Exact,
            Self::Exact => Self::Unrated,
            Self::Unrated => Self::AtLeast,
        }
    }

    pub(super) fn badge(self) -> &'static str {
        match self {
            Self::AtLeast => "≥",
            Self::Exact => "=",
            Self::Unrated => "0★",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuickFilter {
    All,
    RawOnly,
    EditedOnly,
    HasMetadata,
    MissingCaption,
    HasFaces,
    HasC2pa,
    UploadedOnly,
    RejectedOnly,
}

impl QuickFilter {
    pub(super) const ALL: [QuickFilter; 9] = [
        Self::All,
        Self::RawOnly,
        Self::EditedOnly,
        Self::HasMetadata,
        Self::MissingCaption,
        Self::HasFaces,
        Self::HasC2pa,
        Self::UploadedOnly,
        Self::RejectedOnly,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::All => tr!("All Images"),
            Self::RawOnly => tr!("RAW Only"),
            Self::EditedOnly => tr!("Edited Only"),
            Self::HasMetadata => tr!("Has Metadata"),
            Self::MissingCaption => tr!("Missing Caption"),
            Self::HasFaces => tr!("Has Detected Faces"),
            Self::HasC2pa => tr!("Has C2PA Credentials"),
            Self::UploadedOnly => tr!("Uploaded / Delivered"),
            Self::RejectedOnly => tr!("Rejected Flagged"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortField {
    Name,
    DateAdded,
    Date,
    Rating,
    Size,
    Similarity,
}

impl SortField {
    pub(super) const ALL: [SortField; 6] = [
        Self::Name,
        Self::DateAdded,
        Self::Date,
        Self::Rating,
        Self::Size,
        Self::Similarity,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Name => tr!("Name"),
            Self::DateAdded => tr!("Date Added"),
            Self::Date => tr!("Date Captured"),
            Self::Rating => tr!("Rating"),
            Self::Size => tr!("File Size"),
            Self::Similarity => tr!("Similarity"),
        }
    }

    pub(super) fn next(self) -> Self {
        match self {
            Self::Name => Self::DateAdded,
            Self::DateAdded => Self::Date,
            Self::Date => Self::Rating,
            Self::Rating => Self::Size,
            Self::Size => Self::Similarity,
            Self::Similarity => Self::Name,
        }
    }

    pub(super) fn as_key(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::DateAdded => "date_added",
            Self::Date => "date",
            Self::Rating => "rating",
            Self::Size => "size",
            Self::Similarity => "name",
        }
    }

    pub(super) fn from_key(key: &str) -> Self {
        match key {
            "date_added" => Self::DateAdded,
            "date" => Self::Date,
            "rating" => Self::Rating,
            "size" => Self::Size,
            _ => Self::Name,
        }
    }
}

pub(super) const THUMB_WIDTH_MIN: f32 = 132.0;
pub(super) const THUMB_WIDTH_MAX: f32 = 340.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolbarPopover {
    None,
    Framing,
    MetaFilter,
    SortField,
    EditAddLayer,
    EditTools,
    AnalysisChannel,
    AnalysisView,
    PlanningColor,
    PlanningTemplate,
    PlanningMonth,
    PlanningYear,
    PlanningCalendarDay,
    AnalysisVerify,
    InspectorTools,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveDrawer {
    None,
    Variables,
    Templates,
    Keywords,
    MetadataTools,
    Rename,
    Export,
    Ingest,
    Upload,
    Trash,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaceGroupFilter {
    All,
    Named,
    Unnamed,
    Singletons,
    Hidden,
}

impl FaceGroupFilter {
    pub const ALL: [Self; 5] = [
        Self::All,
        Self::Named,
        Self::Unnamed,
        Self::Singletons,
        Self::Hidden,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => tr!("All"),
            Self::Named => tr!("Named"),
            Self::Unnamed => tr!("Unnamed"),
            Self::Singletons => tr!("Singletons"),
            Self::Hidden => tr!("Hidden"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InputFieldId {
    Search,
    Headline,
    Title,
    Description,
    ExtendedDescription,
    DateCreated,
    Urgency,
    AddKeyword,
    AddPerson,
    Copyright,
    Creator,
    RightsUsageTerms,
    WebStatement,
    Credit,
    Source,
    Event,
    Instructions,
    JobId,
    CaptionWriter,
    CreatorJobTitle,
    OrganisationInImage,
    OrganisationInImageCode,
    SceneCodes,
    SubjectCodes,
    MediaTopics,
    Genres,
    DigitalImageGuid,
    ImageSupplierName,
    ImageSupplierId,
    ImageSupplierImageId,
    ContactEmail,
    ContactPhone,
    ContactWebsite,
    ContactCity,
    ContactCountry,
    LocCreatedSublocation,
    LocCreatedCity,
    LocCreatedState,
    LocCreatedCountry,
    LocCreatedCountryCode,
    LocShownSublocation,
    LocShownCity,
    LocShownState,
    LocShownCountry,
    LocShownCountryCode,
    /// The first structured `Iptc4xmpExt:LocationCreated` entry (`LocCreated*` are the legacy
    /// `photoshop:City`/… fields).
    StructLocCreatedSublocation,
    StructLocCreatedCity,
    StructLocCreatedState,
    StructLocCreatedCountry,
    StructLocCreatedCountryCode,
    GpsLat,
    GpsLon,
    NewVarKey,
    NewVarValue,
    NewTemplateName,
    QuickTemplateFilter,
    RenameFaceCluster(crate::face_id::GroupId),
    /// The face review queue's name field.
    FaceReviewName,
    ExpandedFaceSearch,
    TeamBulkImport,
    ExportFilenamePattern,
    ExportCustomSubfolder,
    ExportWatermarkText,
    ExportPresetName,
    KeywordFilter,
    NewKeywordCategory,
    NewKeywordTag,
    IngestSubfolder,
    IngestRenamePattern,
    IngestStartSeq,
    UploadDestName,
    UploadTarget,
    UploadUsername,
    UploadPassword,
    MetaFindText,
    MetaReplaceText,
    ShiftDays,
    ShiftHours,
    ShiftMinutes,
    ShiftSeconds,
    NewVersionName,
    NewDevelopTemplateName,
    WatermarkLayerText,
    SliderNumeric(SliderParam),
    // Planning Mission Editor inputs
    MissionTitle,
    MissionHeadline,
    MissionDescription,
    MissionCity,
    MissionState,
    MissionCountry,
    MissionCountryCode,
    MissionVenue,
    MissionEvent,
    MissionJobId,
    MissionCreator,
    MissionCredit,
    MissionCopyright,
    MissionInstructions,
    MissionGpsCoords,
    MissionMapSearch,
    MissionAddKeyword,
    MissionAddPerson,
    MissionImportPeople,
    MissionImportPeopleCat,
    FolderQuickAddPerson,
    MissionContactName,
    MissionContactRole,
    MissionContactEmail,
    MissionContactPhone,
    MissionNotes,
    // Inspector / Review GPS Map Search
    GpsMapSearch,
    // Analysis Notes input
    AnalysisNewNote,
    // AI Description Assistant & Web Import inputs
    DescAssistPrompt,
    WebImportUrl,
    /// The context menus' name prompt (New Subfolder…, Rename…).
    NamePrompt,
    // Teams library, Person Names team import, Match Setup creator, colour picker
    TeamsNames(super::teams_names::TnField),
    RenameRecipe(super::rename_editor::RnField),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PlanningClipDragKind {
    Move,
    ResizeStart,
    ResizeEnd,
}

#[derive(Debug, Clone)]
pub(super) struct PlanningClipDrag {
    pub(super) mission_id: String,
    pub(super) kind: PlanningClipDragKind,
    pub(super) start_x: f32,
    pub(super) orig_start_minute: i32,
    pub(super) orig_end_minute: i32,
    pub(super) track_width: f32,
    pub(super) neighbor_edges: Vec<i32>,
}

#[derive(Debug, Clone)]
pub(super) struct PlanningCreateDrag {
    pub(super) day: chrono::NaiveDate,
    pub(super) origin_x: f32,
    pub(super) start_x: f32,
    pub(super) last_x: f32,
    pub(super) track_width: f32,
    pub(super) neighbor_edges: Vec<i32>,
    pub(super) start_minute: i32,
    pub(super) end_minute: i32,
    pub(super) active: bool,
    /// Holding Space while dragging shifts the clip in time keeping its duration fixed (PR #160).
    pub(super) space_held: bool,
    pub(super) move_origin_x: f32,
    pub(super) move_origin_start_minute: i32,
    pub(super) move_duration_minutes: i32,
    /// Remembers whether the drag was extending rightward (`true`) or leftward (`false`) before
    /// entering Spacebar move mode so releasing Space resumes duration adjustment cleanly.
    pub(super) drag_from_left: bool,
}

#[derive(Debug, Clone)]
pub(super) struct PlanningSeamDrag {
    pub(super) seam: crate::planning::MissionClipSeam,
    pub(super) start_x: f32,
    pub(super) track_width: f32,
    pub(super) current_boundary: i32,
}

impl InputFieldId {
    pub(super) fn display_label(self) -> &'static str {
        match self {
            Self::Headline => tr!("Headline"),
            Self::Title => tr!("Title (Object Name)"),
            Self::Description => tr!("Description / Caption"),
            Self::ExtendedDescription => tr!("Extended Description (Alt)"),
            Self::DateCreated => tr!("Date Created"),
            Self::Urgency => tr!("Urgency (1-8)"),
            Self::AddKeyword => tr!("Add Keyword"),
            Self::AddPerson => tr!("Add Person"),
            Self::Copyright => tr!("Copyright"),
            Self::Creator => tr!("Creator"),
            Self::RightsUsageTerms => tr!("Usage Terms"),
            Self::WebStatement => tr!("Web Statement of Rights"),
            Self::Credit => tr!("Credit"),
            Self::Source => tr!("Source"),
            Self::Event => tr!("Event"),
            Self::Instructions => tr!("Instructions"),
            Self::JobId => tr!("Job ID"),
            Self::CaptionWriter => tr!("Caption Writer"),
            Self::CreatorJobTitle => tr!("Creator Job Title"),
            Self::OrganisationInImage => tr!("Organisation Shown"),
            Self::OrganisationInImageCode => tr!("Organisation Shown Code"),
            Self::SceneCodes => tr!("Scene Code"),
            Self::SubjectCodes => tr!("Subject Code"),
            Self::MediaTopics => tr!("Media Topic"),
            Self::Genres => tr!("Genre"),
            Self::DigitalImageGuid => tr!("Digital Image GUID"),
            Self::ImageSupplierImageId => tr!("Supplier Image ID"),
            Self::LocCreatedCity => tr!("City"),
            Self::LocCreatedSublocation => tr!("Sublocation"),
            Self::LocCreatedState => tr!("State"),
            Self::LocCreatedCountry => tr!("Country"),
            Self::LocCreatedCountryCode => tr!("Country Code"),
            Self::LocShownCity => tr!("Shown City"),
            Self::LocShownSublocation => tr!("Shown Sublocation"),
            Self::LocShownCountry => tr!("Shown Country"),
            Self::StructLocCreatedSublocation => tr!("Location Created Sublocation"),
            Self::StructLocCreatedCity => tr!("Location Created City"),
            Self::StructLocCreatedState => tr!("Location Created State"),
            Self::StructLocCreatedCountry => tr!("Location Created Country"),
            Self::StructLocCreatedCountryCode => tr!("Location Created Country Code"),
            Self::ExportFilenamePattern => tr!("Export Filename"),
            Self::ExportCustomSubfolder => tr!("Export Subfolder"),
            Self::ExportWatermarkText => tr!("Watermark Text"),
            Self::IngestSubfolder => tr!("Ingest Subfolder"),
            Self::IngestRenamePattern => tr!("Ingest Filename"),
            _ => tr!("Active Field"),
        }
    }

    pub(super) fn supports_variables(self) -> bool {
        matches!(
            self,
            Self::Headline
                | Self::Title
                | Self::Description
                | Self::ExtendedDescription
                | Self::AddKeyword
                | Self::Copyright
                | Self::Creator
                | Self::RightsUsageTerms
                | Self::WebStatement
                | Self::Credit
                | Self::Source
                | Self::Event
                | Self::Instructions
                | Self::JobId
                | Self::CaptionWriter
                | Self::CreatorJobTitle
                | Self::OrganisationInImage
                | Self::DigitalImageGuid
                | Self::ImageSupplierName
                | Self::ImageSupplierId
                | Self::ImageSupplierImageId
                | Self::LocCreatedSublocation
                | Self::LocCreatedCity
                | Self::LocCreatedState
                | Self::LocCreatedCountry
                | Self::LocCreatedCountryCode
                | Self::LocShownSublocation
                | Self::LocShownCity
                | Self::LocShownState
                | Self::LocShownCountry
                | Self::LocShownCountryCode
                | Self::StructLocCreatedSublocation
                | Self::StructLocCreatedCity
                | Self::StructLocCreatedState
                | Self::StructLocCreatedCountry
                | Self::StructLocCreatedCountryCode
                | Self::ExportFilenamePattern
                | Self::ExportWatermarkText
                | Self::IngestSubfolder
                | Self::IngestRenamePattern
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CropDragKind {
    Move,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SliderParam {
    Temperature,
    Tint,
    Saturation,
    Vibrance,
    Density,
    Exposure,
    Contrast,
    Highlights,
    Shadows,
    Whites,
    Blacks,
    HighlightRecovery,
    Sharpness,
    Clarity,
    Dehaze,
    LumaNR,
    ChromaNR,
    // Geometry & Film / Color Grading
    Straighten,
    VignetteAmount,
    VignetteMidpoint,
    VignetteFeather,
    GrainAmount,
    GrainSize,
    Halation,
    Bloom,
    EdgeBlur,
    SplitShadowHue,
    SplitShadowSat,
    SplitHighlightHue,
    SplitHighlightSat,
    SplitBalance,
    // Per-channel HSL (active channel)
    HslHue(usize),
    HslSat(usize),
    HslLum(usize),
    // HDR headroom
    HdrHeadroom,
    // Local layer & tool sliders
    LayerOpacity,
    LayerFeather,
    LayerCornerRadius,
    LayerRotation,
    BrushSize,
    BrushHardness,
    BrushFlow,
    AnonBlurRadius,
    AnonMosaicSize,
    AnonDistortionAmount,
    AnonDistortionScale,
    AnonCellNoise,
    AnonColorNoise,
    AnonDesaturate,
    AnonFrostAmount,
    // The selected library watermark (SwiftUI `watermarkLayerControls`)
    WmSizePercent,
    WmSizePixel,
    WmMarginPercent,
    WmMarginPixel,
    WmOpacity,
}

impl SliderParam {
    pub(super) fn all_params() -> Vec<SliderParam> {
        let mut out = vec![
            Self::Temperature,
            Self::Tint,
            Self::Saturation,
            Self::Vibrance,
            Self::Density,
            Self::Exposure,
            Self::Contrast,
            Self::Highlights,
            Self::Shadows,
            Self::Whites,
            Self::Blacks,
            Self::HighlightRecovery,
            Self::Sharpness,
            Self::Clarity,
            Self::Dehaze,
            Self::LumaNR,
            Self::ChromaNR,
            Self::Straighten,
            Self::VignetteAmount,
            Self::VignetteMidpoint,
            Self::VignetteFeather,
            Self::GrainAmount,
            Self::GrainSize,
            Self::Halation,
            Self::Bloom,
            Self::EdgeBlur,
            Self::SplitShadowHue,
            Self::SplitShadowSat,
            Self::SplitHighlightHue,
            Self::SplitHighlightSat,
            Self::SplitBalance,
            Self::HdrHeadroom,
            Self::LayerOpacity,
            Self::LayerFeather,
            Self::LayerCornerRadius,
            Self::LayerRotation,
            Self::BrushSize,
            Self::BrushHardness,
            Self::BrushFlow,
            Self::AnonBlurRadius,
            Self::AnonMosaicSize,
            Self::AnonDistortionAmount,
            Self::AnonDistortionScale,
            Self::AnonCellNoise,
            Self::AnonColorNoise,
            Self::AnonDesaturate,
            Self::AnonFrostAmount,
            Self::WmSizePercent,
            Self::WmSizePixel,
            Self::WmMarginPercent,
            Self::WmMarginPixel,
            Self::WmOpacity,
        ];
        for i in 0..8 {
            out.push(Self::HslHue(i));
            out.push(Self::HslSat(i));
            out.push(Self::HslLum(i));
        }
        out
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Temperature => tr!("WB Temp"),
            Self::Tint => tr!("Tint"),
            Self::Saturation => tr!("Saturation"),
            Self::Vibrance => tr!("Vibrance"),
            Self::Density => tr!("Density"),
            Self::Exposure => tr!("Exposure"),
            Self::Contrast => tr!("Contrast"),
            Self::Highlights => tr!("Highlights"),
            Self::Shadows => tr!("Shadows"),
            Self::Whites => tr!("Whites"),
            Self::Blacks => tr!("Blacks"),
            Self::HighlightRecovery => tr!("Highlight Recovery"),
            Self::Sharpness => tr!("Sharpness"),
            Self::Clarity => tr!("Clarity"),
            Self::Dehaze => tr!("Dehaze"),
            Self::LumaNR => tr!("Luma NR"),
            Self::ChromaNR => tr!("Chroma NR"),
            Self::Straighten => tr!("Straighten"),
            Self::VignetteAmount => tr!("Vignette"),
            Self::VignetteMidpoint => tr!("Midpoint"),
            Self::VignetteFeather => tr!("Feather"),
            Self::GrainAmount => tr!("Film Grain"),
            Self::GrainSize => tr!("Grain Size"),
            Self::Halation => tr!("Halation"),
            Self::Bloom => tr!("Bloom"),
            Self::EdgeBlur => tr!("Edge Blur"),
            Self::SplitShadowHue => tr!("Shadow Hue"),
            Self::SplitShadowSat => tr!("Shadow Sat"),
            Self::SplitHighlightHue => tr!("Highlight Hue"),
            Self::SplitHighlightSat => tr!("Highlight Sat"),
            Self::SplitBalance => tr!("Balance"),
            Self::HdrHeadroom => tr!("HDR Headroom"),
            Self::HslHue(_) => tr!("Hue"),
            Self::HslSat(_) => tr!("Saturation"),
            Self::HslLum(_) => tr!("Luminance"),
            Self::LayerOpacity => tr!("Opacity"),
            Self::LayerFeather => tr!("Feather"),
            Self::LayerCornerRadius => tr!("Corner Radius"),
            Self::LayerRotation => tr!("Rotation"),
            Self::BrushSize => tr!("Size"),
            Self::BrushHardness => tr!("Hardness"),
            Self::BrushFlow => tr!("Flow"),
            Self::AnonBlurRadius => tr!("Blur Radius"),
            Self::AnonMosaicSize => tr!("Mosaic Size"),
            Self::AnonDistortionAmount => tr!("Distortion"),
            Self::AnonDistortionScale => tr!("Distortion Scale"),
            Self::AnonCellNoise => tr!("Cell Noise"),
            Self::AnonColorNoise => tr!("Color Noise"),
            Self::AnonDesaturate => tr!("Desaturate"),
            Self::AnonFrostAmount => tr!("Frost"),
            Self::WmSizePercent | Self::WmSizePixel => tr!("Size"),
            Self::WmMarginPercent | Self::WmMarginPixel => tr!("Margin"),
            Self::WmOpacity => tr!("Opacity"),
        }
    }

    pub(super) fn range(self) -> (f32, f32) {
        match self {
            Self::Exposure => (-6.0, 6.0),
            Self::HdrHeadroom => (0.5, 4.0),
            Self::Straighten => (-45.0, 45.0),
            Self::SplitShadowHue | Self::SplitHighlightHue => (0.0, 360.0),
            Self::HighlightRecovery
            | Self::Sharpness
            | Self::LumaNR
            | Self::ChromaNR
            | Self::VignetteMidpoint
            | Self::VignetteFeather
            | Self::GrainAmount
            | Self::GrainSize
            | Self::Halation
            | Self::Bloom
            | Self::EdgeBlur
            | Self::SplitShadowSat
            | Self::SplitHighlightSat => (0.0, 100.0),
            Self::LayerOpacity
            | Self::LayerFeather
            | Self::LayerCornerRadius
            | Self::BrushHardness
            | Self::BrushFlow => {
                (0.0, 100.0)
            }
            Self::BrushSize => (2.0, 100.0),
            Self::LayerRotation => (-180.0, 180.0),
            Self::AnonBlurRadius => (15.0, 100.0),
            Self::AnonMosaicSize => (21.0, 256.0),
            Self::AnonDistortionAmount => (15.0, 200.0),
            Self::AnonDistortionScale => (4.0, 400.0),
            Self::AnonCellNoise | Self::AnonColorNoise => (0.0, 25.0),
            Self::AnonDesaturate | Self::AnonFrostAmount => (0.0, 100.0),
            Self::WmSizePercent => (1.0, 100.0),
            Self::WmSizePixel => (8.0, 4000.0),
            Self::WmMarginPercent => (0.0, 45.0),
            Self::WmMarginPixel => (0.0, 2000.0),
            Self::WmOpacity => (0.0, 100.0),
            _ => (-100.0, 100.0),
        }
    }

    pub(super) fn default_value(self) -> f32 {
        match self {
            Self::LayerOpacity | Self::BrushFlow => 100.0,
            Self::LayerFeather => 45.0,
            Self::BrushSize => 20.0,
            Self::BrushHardness => 50.0,
            Self::AnonBlurRadius => 20.0,
            Self::AnonMosaicSize => 30.0,
            Self::AnonDistortionAmount => 20.0,
            Self::AnonDistortionScale => 11.0,
            Self::AnonCellNoise => 3.0,
            Self::AnonColorNoise => 1.0,
            Self::AnonFrostAmount => 40.0,
            Self::WmSizePercent => 20.0,
            Self::WmSizePixel => 400.0,
            Self::WmMarginPercent => 10.0,
            Self::WmMarginPixel => 40.0,
            Self::WmOpacity => 100.0,
            Self::VignetteMidpoint | Self::VignetteFeather => 50.0,
            Self::GrainSize => 25.0,
            Self::SplitShadowHue => 220.0,
            Self::SplitHighlightHue => 40.0,
            Self::HdrHeadroom => 2.0,
            _ => 0.0,
        }
    }

    pub(super) fn is_tool_slider(self) -> bool {
        matches!(self, Self::BrushSize | Self::BrushHardness | Self::BrushFlow)
    }

    pub(super) fn get(self, s: &EditSettings) -> f32 {
        match self {
            Self::Temperature => s.temperature,
            Self::Tint => s.tint,
            Self::Saturation => s.saturation,
            Self::Vibrance => s.vibrance,
            Self::Density => s.density,
            Self::Exposure => s.exposure,
            Self::Contrast => s.contrast,
            Self::Highlights => s.highlights,
            Self::Shadows => s.shadows,
            Self::Whites => s.whites,
            Self::Blacks => s.blacks,
            Self::HighlightRecovery => s.highlight_recovery,
            Self::Sharpness => s.sharpness,
            Self::Clarity => s.clarity,
            Self::Dehaze => s.dehaze,
            Self::LumaNR => s.luma_noise_reduction,
            Self::ChromaNR => s.chroma_noise_reduction,
            Self::Straighten => s.straighten_degrees,
            Self::VignetteAmount => s.vignette_amount,
            Self::VignetteMidpoint => s.vignette_midpoint,
            Self::VignetteFeather => s.vignette_feather,
            Self::GrainAmount => s.grain_amount,
            Self::GrainSize => s.grain_size,
            Self::Halation => s.halation,
            Self::Bloom => s.bloom,
            Self::EdgeBlur => s.edge_blur,
            Self::SplitShadowHue => s.split_shadow_hue,
            Self::SplitShadowSat => s.split_shadow_sat,
            Self::SplitHighlightHue => s.split_highlight_hue,
            Self::SplitHighlightSat => s.split_highlight_sat,
            Self::SplitBalance => s.split_balance,
            Self::HdrHeadroom => s.hdr_headroom_stops,
            Self::HslHue(i) => s.hsl.get(i).map(|h| h.hue).unwrap_or(0.0),
            Self::HslSat(i) => s.hsl.get(i).map(|h| h.saturation).unwrap_or(0.0),
            Self::HslLum(i) => s.hsl.get(i).map(|h| h.luminance).unwrap_or(0.0),
            _ if self.is_anonymizer() => self.get_anonymizer(s.anonymizer.as_ref()),
            _ => self.default_value(),
        }
    }

    pub(super) fn is_watermark(self) -> bool {
        matches!(
            self,
            Self::WmSizePercent
                | Self::WmSizePixel
                | Self::WmMarginPercent
                | Self::WmMarginPixel
                | Self::WmOpacity
        )
    }

    pub(super) fn get_watermark(self, w: &crate::edits::WatermarkLayer) -> f32 {
        let Some(lib) = w.library.as_ref() else {
            return self.default_value();
        };
        match self {
            Self::WmSizePercent | Self::WmSizePixel => lib.size_value as f32,
            Self::WmMarginPercent | Self::WmMarginPixel => lib.margin_value as f32,
            Self::WmOpacity => (w.opacity * 100.0).round(),
            _ => self.default_value(),
        }
    }

    pub(super) fn set_watermark(self, w: &mut crate::edits::WatermarkLayer, value: f32) {
        let (min, max) = self.range();
        let v = value.clamp(min, max).round();
        if self == Self::WmOpacity {
            w.opacity = (v / 100.0).clamp(0.0, 1.0);
            return;
        }
        let Some(lib) = w.library.as_mut() else {
            return;
        };
        match self {
            Self::WmSizePercent | Self::WmSizePixel => lib.size_value = v as f64,
            Self::WmMarginPercent | Self::WmMarginPixel => lib.margin_value = v as f64,
            _ => {}
        }
    }

    fn is_anonymizer(self) -> bool {
        matches!(
            self,
            Self::AnonBlurRadius
                | Self::AnonMosaicSize
                | Self::AnonDistortionAmount
                | Self::AnonDistortionScale
                | Self::AnonCellNoise
                | Self::AnonColorNoise
                | Self::AnonDesaturate
                | Self::AnonFrostAmount
        )
    }

    fn get_anonymizer(self, a: Option<&crate::anonymizer::AnonymizerSettings>) -> f32 {
        let Some(a) = a else {
            return self.default_value();
        };
        let p = a.redact_parameters();
        (match self {
            Self::AnonBlurRadius => p.blur_radius,
            Self::AnonMosaicSize => p.mosaic_size,
            Self::AnonDistortionAmount => p.distortion_amount,
            Self::AnonDistortionScale => p.distortion_scale,
            Self::AnonCellNoise => p.cell_noise,
            Self::AnonColorNoise => p.color_noise,
            Self::AnonDesaturate => p.desaturate,
            Self::AnonFrostAmount => p.frost_amount,
            _ => return self.default_value(),
        }) as f32
    }

    fn set_anonymizer(self, p: &mut crate::anonymizer::RedactParameters, value: f32) {
        let v = value as f64;
        match self {
            Self::AnonBlurRadius => p.blur_radius = v,
            Self::AnonMosaicSize => p.mosaic_size = v,
            Self::AnonDistortionAmount => p.distortion_amount = v,
            Self::AnonDistortionScale => p.distortion_scale = v,
            Self::AnonCellNoise => p.cell_noise = v,
            Self::AnonColorNoise => p.color_noise = v,
            Self::AnonDesaturate => p.desaturate = v,
            Self::AnonFrostAmount => p.frost_amount = v,
            _ => {}
        }
    }

    pub(super) fn set(self, s: &mut EditSettings, value: f32) {
        let (min, max) = self.range();
        let clamped = value.clamp(min, max);
        let rounded = match self {
            Self::Exposure => (clamped * 100.0).round() / 100.0,
            Self::Straighten | Self::HdrHeadroom => (clamped * 10.0).round() / 10.0,
            _ => clamped.round(),
        };
        match self {
            Self::Temperature => s.temperature = rounded,
            Self::Tint => s.tint = rounded,
            Self::Saturation => s.saturation = rounded,
            Self::Vibrance => s.vibrance = rounded,
            Self::Density => s.density = rounded,
            Self::Exposure => s.exposure = rounded,
            Self::Contrast => s.contrast = rounded,
            Self::Highlights => s.highlights = rounded,
            Self::Shadows => s.shadows = rounded,
            Self::Whites => s.whites = rounded,
            Self::Blacks => s.blacks = rounded,
            Self::HighlightRecovery => s.highlight_recovery = rounded,
            Self::Sharpness => s.sharpness = rounded,
            Self::Clarity => s.clarity = rounded,
            Self::Dehaze => s.dehaze = rounded,
            Self::LumaNR => s.luma_noise_reduction = rounded,
            Self::ChromaNR => s.chroma_noise_reduction = rounded,
            Self::Straighten => s.straighten_degrees = rounded,
            Self::VignetteAmount => s.vignette_amount = rounded,
            Self::VignetteMidpoint => s.vignette_midpoint = rounded,
            Self::VignetteFeather => s.vignette_feather = rounded,
            Self::GrainAmount => s.grain_amount = rounded,
            Self::GrainSize => s.grain_size = rounded,
            Self::Halation => s.halation = rounded,
            Self::Bloom => s.bloom = rounded,
            Self::EdgeBlur => s.edge_blur = rounded,
            Self::SplitShadowHue => s.split_shadow_hue = rounded,
            Self::SplitShadowSat => s.split_shadow_sat = rounded,
            Self::SplitHighlightHue => s.split_highlight_hue = rounded,
            Self::SplitHighlightSat => s.split_highlight_sat = rounded,
            Self::SplitBalance => s.split_balance = rounded,
            Self::HdrHeadroom => s.hdr_headroom_stops = rounded,
            Self::HslHue(i) => {
                if let Some(h) = s.hsl.get_mut(i) {
                    h.hue = rounded;
                }
            }
            Self::HslSat(i) => {
                if let Some(h) = s.hsl.get_mut(i) {
                    h.saturation = rounded;
                }
            }
            Self::HslLum(i) => {
                if let Some(h) = s.hsl.get_mut(i) {
                    h.luminance = rounded;
                }
            }
            _ if self.is_anonymizer() => {
                let mut a = s.anonymizer.clone().unwrap_or_else(|| {
                    crate::anonymizer::AnonymizerSettings::redact_defaults(
                        crate::anonymizer::AnonymizerSettings::random_seed(),
                    )
                });
                a.update_parameters(|p| self.set_anonymizer(p, rounded));
                s.anonymizer = Some(a);
            }
            _ => {}
        }
    }

    pub(super) fn get_layer(self, l: &MaskLayer) -> f32 {
        match self {
            Self::Temperature => l.temperature,
            Self::Tint => l.tint,
            Self::Exposure => l.exposure,
            Self::Contrast => l.contrast,
            Self::Highlights => l.highlights,
            Self::Shadows => l.shadows,
            Self::Whites => l.whites,
            Self::Blacks => l.blacks,
            Self::Saturation => l.saturation,
            Self::Vibrance => l.vibrance,
            Self::Clarity => l.clarity,
            Self::Dehaze => l.dehaze,
            Self::Sharpness => l.sharpness,
            Self::LayerOpacity => (l.opacity * 100.0).round(),
            Self::LayerFeather => (l.feather * 100.0).round(),
            Self::LayerCornerRadius => (l.corner_radius * 100.0).round(),
            Self::LayerRotation => l.rotation,
            _ if self.is_anonymizer() => self.get_anonymizer(l.anonymizer_settings().as_ref()),
            _ => self.default_value(),
        }
    }

    pub(super) fn set_layer(self, l: &mut MaskLayer, value: f32) {
        let (min, max) = self.range();
        let clamped = value.clamp(min, max);
        let rounded = match self {
            Self::Exposure => (clamped * 100.0).round() / 100.0,
            _ => clamped.round(),
        };
        match self {
            Self::Temperature => l.temperature = rounded,
            Self::Tint => l.tint = rounded,
            Self::Exposure => l.exposure = rounded,
            Self::Contrast => l.contrast = rounded,
            Self::Highlights => l.highlights = rounded,
            Self::Shadows => l.shadows = rounded,
            Self::Whites => l.whites = rounded,
            Self::Blacks => l.blacks = rounded,
            Self::Saturation => l.saturation = rounded,
            Self::Vibrance => l.vibrance = rounded,
            Self::Clarity => l.clarity = rounded,
            Self::Dehaze => l.dehaze = rounded,
            Self::Sharpness => l.sharpness = rounded,
            Self::LayerOpacity => l.opacity = (rounded / 100.0).clamp(0.0, 1.0),
            Self::LayerFeather => l.feather = (rounded / 100.0).clamp(0.01, 1.0),
            Self::LayerCornerRadius => l.corner_radius = (rounded / 100.0).clamp(0.0, 1.0),
            Self::LayerRotation => l.rotation = rounded,
            _ if self.is_anonymizer() => {
                l.edit_anonymizer(|a| a.update_parameters(|p| self.set_anonymizer(p, rounded)))
            }
            _ => {}
        }
    }

    /// The slider's value as SwiftUI's `EditSliderRow` shows it: the language's decimal
    /// separator, never grouped.
    pub(super) fn format_value(self, value: f32) -> String {
        crate::locale_format::localize_decimal_separator(&self.format_value_raw(value))
    }

    fn format_value_raw(self, value: f32) -> String {
        match self {
            Self::Temperature => {
                let k = (temperature_slider_to_kelvin(value) / 50.0).round() as u32 * 50;
                format!("{k} K")
            }
            Self::Exposure => {
                if value > 0.005 {
                    format!("+{value:.2}")
                } else if value < -0.005 {
                    format!("{value:.2}")
                } else {
                    "0.00".to_string()
                }
            }
            Self::Straighten => format!("{value:+.1}°"),
            Self::HdrHeadroom => {
                let nits = (203.0 * 2.0f32.powf(value.clamp(0.5, 4.0))).round() as u32;
                format!("+{value:.1} EV ({nits})")
            }
            Self::SplitShadowHue | Self::SplitHighlightHue => format!("{}°", value.round() as i32),
            Self::LayerRotation => format!("{value:.1}°"),
            Self::LayerOpacity
            | Self::LayerFeather
            | Self::LayerCornerRadius
            | Self::BrushSize
            | Self::BrushHardness
            | Self::BrushFlow
            | Self::WmSizePercent
            | Self::WmMarginPercent
            | Self::WmOpacity => format!("{}%", value.round() as i32),
            Self::WmSizePixel | Self::WmMarginPixel => format!("{}px", value.round() as i32),
            Self::AnonBlurRadius
            | Self::AnonMosaicSize
            | Self::AnonDistortionAmount
            | Self::AnonDistortionScale
            | Self::AnonCellNoise
            | Self::AnonColorNoise
            | Self::AnonDesaturate
            | Self::AnonFrostAmount
            | Self::HighlightRecovery
            | Self::Sharpness
            | Self::LumaNR
            | Self::ChromaNR
            | Self::VignetteMidpoint
            | Self::VignetteFeather
            | Self::GrainAmount
            | Self::GrainSize
            | Self::Halation
            | Self::Bloom
            | Self::EdgeBlur
            | Self::SplitShadowSat
            | Self::SplitHighlightSat => format!("{}", value.round() as i32),
            _ => {
                let v = value.round() as i32;
                if v > 0 {
                    format!("+{v}")
                } else {
                    format!("{v}")
                }
            }
        }
    }

    pub(super) fn track_tint(self) -> Option<(u32, u32)> {
        match self {
            Self::Temperature => Some((0x3b72c4, 0xd49a3a)),
            Self::Tint => Some((0x3ea668, 0xb84aa8)),
            Self::Saturation | Self::Vibrance => Some((0x4a4a55, 0xb57c3b)),
            Self::HslHue(i) | Self::HslSat(i) | Self::HslLum(i) => {
                let c = HSL_CHANNEL_HEX.get(i).copied().unwrap_or(0x6b7280);
                Some((0x3a3a44, c))
            }
            _ => None,
        }
    }
}

#[derive(Clone)]
pub(super) struct ActiveSliderDrag {
    pub(super) param: SliderParam,
    pub(super) bounds: Bounds<Pixels>,
}

/// A Speed Edit chip's label: the short English abbreviation ("Exp", "Shad"), or in other UI
/// languages the slider's translated name, since the abbreviations don't translate.
#[derive(Clone, Copy)]
pub(super) struct SpeedEditLabel(&'static str, SliderParam);

impl std::fmt::Display for SpeedEditLabel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if crate::l10n::active_language() == crate::l10n::Language::English {
            f.write_str(self.0)
        } else {
            f.write_str(self.1.label())
        }
    }
}

/// Core develop sliders exposed in the Speed Edit HUD (key badge, short chip label, param).
pub(super) const SPEED_EDIT_SLOTS: &[(&str, SpeedEditLabel, SliderParam)] = &[
    ("E", SpeedEditLabel("Exp", SliderParam::Exposure), SliderParam::Exposure),
    ("C", SpeedEditLabel("Con", SliderParam::Contrast), SliderParam::Contrast),
    ("H", SpeedEditLabel("High", SliderParam::Highlights), SliderParam::Highlights),
    ("S", SpeedEditLabel("Shad", SliderParam::Shadows), SliderParam::Shadows),
    ("W", SpeedEditLabel("Wht", SliderParam::Whites), SliderParam::Whites),
    ("B", SpeedEditLabel("Blk", SliderParam::Blacks), SliderParam::Blacks),
    ("T", SpeedEditLabel("Temp", SliderParam::Temperature), SliderParam::Temperature),
    ("Y", SpeedEditLabel("Tint", SliderParam::Tint), SliderParam::Tint),
    ("V", SpeedEditLabel("Vib", SliderParam::Vibrance), SliderParam::Vibrance),
    ("U", SpeedEditLabel("Sat", SliderParam::Saturation), SliderParam::Saturation),
    ("L", SpeedEditLabel("Clar", SliderParam::Clarity), SliderParam::Clarity),
    ("N", SpeedEditLabel("NR", SliderParam::LumaNR), SliderParam::LumaNR),
];

/// Map a key-down event in Edit mode to a zero-conflict Speed Edit hold parameter.
///
/// Bare keys `Q` (Exposure), `Y` (WB Temp), `L` (Clarity), `N` (Luma NR) never collide with
/// existing Edit shortcuts, and `Alt + <letter>` covers the full Speed Edit palette.
pub(super) fn speed_edit_hold_param(key: &str, mods: ShortcutModifiers) -> Option<SliderParam> {
    if mods.primary || mods.control {
        return None;
    }
    let k = key.to_ascii_lowercase();
    if mods.alt {
        return match k.as_str() {
            "e" => Some(SliderParam::Exposure),
            "c" => Some(SliderParam::Contrast),
            "h" => Some(SliderParam::Highlights),
            "s" => Some(SliderParam::Shadows),
            "w" => Some(SliderParam::Whites),
            "b" => Some(SliderParam::Blacks),
            "t" => Some(SliderParam::Temperature),
            "y" => Some(SliderParam::Tint),
            // ⌥V is SwiftUI's Develop paste-with-crop, so Vibrance holds ⌥I.
            "i" => Some(SliderParam::Vibrance),
            "u" => Some(SliderParam::Saturation),
            "l" => Some(SliderParam::Clarity),
            "r" => Some(SliderParam::HighlightRecovery),
            _ => None,
        };
    }
    if !mods.shift {
        return match k.as_str() {
            "q" => Some(SliderParam::Exposure),
            "y" => Some(SliderParam::Temperature),
            "l" => Some(SliderParam::Clarity),
            "n" => Some(SliderParam::LumaNR),
            _ => None,
        };
    }
    None
}

/// Map a single letter key to a Speed Edit parameter while the Pinned Speed Edit HUD is active.
pub(super) fn speed_edit_pinned_param(key: &str) -> Option<SliderParam> {
    match key.to_ascii_lowercase().as_str() {
        "e" => Some(SliderParam::Exposure),
        "c" => Some(SliderParam::Contrast),
        "h" => Some(SliderParam::Highlights),
        "s" => Some(SliderParam::Shadows),
        "w" => Some(SliderParam::Whites),
        "b" => Some(SliderParam::Blacks),
        "t" => Some(SliderParam::Temperature),
        "y" => Some(SliderParam::Tint),
        "v" => Some(SliderParam::Vibrance),
        "u" => Some(SliderParam::Saturation),
        "l" => Some(SliderParam::Clarity),
        "n" => Some(SliderParam::LumaNR),
        "r" => Some(SliderParam::HighlightRecovery),
        _ => None,
    }
}

/// Compute a new slider value from horizontal canvas drag delta (`fine = true` gives 4× precision).
pub(super) fn compute_speed_edit_value(param: SliderParam, start_val: f32, delta_px: f32, fine: bool) -> f32 {
    let (min, max) = param.range();
    let span = (max - min).max(1e-4);
    let px_for_full_range = if fine { 1920.0 } else { 480.0 };
    (start_val + (delta_px / px_for_full_range) * span).clamp(min, max)
}

/// Compute a new slider value from mouse-wheel / trackpad scroll delta while Speed Edit is active.
pub(super) fn compute_speed_edit_scroll_value(
    param: SliderParam,
    cur_val: f32,
    delta_px: f32,
    fine: bool,
) -> f32 {
    let (min, max) = param.range();
    let span = (max - min).max(1e-4);
    let px_for_full_range = if fine { 3200.0 } else { 800.0 };
    (cur_val + (delta_px / px_for_full_range) * span).clamp(min, max)
}

pub(super) struct SimpleTooltip {
    pub(super) text: SharedString,
}

impl Render for SimpleTooltip {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py(px(4.0))
            .max_w(px(300.0))
            .rounded_md()
            .bg(rgb(0x282830))
            .border_1()
            .border_color(rgb(0x484856))
            .shadow_md()
            .text_size(px(11.0))
            .text_color(rgb(TEXT_PRIMARY))
            .child(self.text.clone())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MapPanelId {
    Inspector,
    Planning,
    Analysis,
}

#[derive(Debug, Clone)]
pub(super) struct MapDragState {
    pub(super) panel: MapPanelId,
    pub(super) start_x: f32,
    pub(super) start_y: f32,
    pub(super) start_lat: f64,
    pub(super) start_lon: f64,
    pub(super) moved: bool,
}

pub(super) fn make_tooltip(
    text: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut gpui::App) -> AnyView + 'static {
    let text = text.into();
    move |_window, cx| {
        let t = text.clone();
        cx.new(|_| SimpleTooltip { text: t }).into()
    }
}

pub(super) struct EditBaseCache {
    pub(super) path: Option<PathBuf>,
    pub(super) global_key: EditSettings,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) bgra: Vec<u8>,
}

pub(super) struct ThumbnailEntry {
    pub(super) image: Arc<RenderImage>,
    pub(super) bgra: Vec<u8>,
    pub(super) width: u32,
    pub(super) height: u32,
}

/// Editable form state in the right Metadata Inspector & Caption Workspace (single or safe multi-select batch editing).
pub(super) struct MetadataForm {
    pub(super) headline: TextFieldBuffer,
    pub(super) title: TextFieldBuffer,
    pub(super) description: TextFieldBuffer,
    pub(super) extended_description: TextFieldBuffer,
    pub(super) date_created: TextFieldBuffer,
    pub(super) urgency: TextFieldBuffer,
    pub(super) add_keyword: TextFieldBuffer,
    pub(super) add_person: TextFieldBuffer,
    pub(super) keywords: Vec<String>,
    pub(super) person_shown: Vec<String>,
    pub(super) copyright: TextFieldBuffer,
    pub(super) creator: TextFieldBuffer,
    pub(super) rights_usage_terms: TextFieldBuffer,
    pub(super) web_statement: TextFieldBuffer,
    pub(super) credit: TextFieldBuffer,
    pub(super) source: TextFieldBuffer,
    pub(super) event: TextFieldBuffer,
    pub(super) instructions: TextFieldBuffer,
    pub(super) job_id: TextFieldBuffer,
    pub(super) caption_writer: TextFieldBuffer,
    pub(super) creator_job_title: TextFieldBuffer,
    pub(super) organisation_in_image: TextFieldBuffer,
    /// Comma-separated vocabulary lists as Metadata Review shows them
    /// ([`crate::metadata_review_fields`]).
    pub(super) organisation_in_image_code: TextFieldBuffer,
    pub(super) scene_codes: TextFieldBuffer,
    pub(super) subject_codes: TextFieldBuffer,
    pub(super) media_topics: TextFieldBuffer,
    pub(super) genres: TextFieldBuffer,
    pub(super) digital_image_guid: TextFieldBuffer,
    pub(super) image_supplier_name: TextFieldBuffer,
    pub(super) image_supplier_id: TextFieldBuffer,
    pub(super) image_supplier_image_id: TextFieldBuffer,
    pub(super) contact_email: TextFieldBuffer,
    pub(super) contact_phone: TextFieldBuffer,
    pub(super) contact_website: TextFieldBuffer,
    pub(super) contact_city: TextFieldBuffer,
    pub(super) contact_country: TextFieldBuffer,
    pub(super) loc_created_sublocation: TextFieldBuffer,
    pub(super) loc_created_city: TextFieldBuffer,
    pub(super) loc_created_state: TextFieldBuffer,
    pub(super) loc_created_country: TextFieldBuffer,
    pub(super) loc_created_country_code: TextFieldBuffer,
    pub(super) loc_shown_sublocation: TextFieldBuffer,
    pub(super) loc_shown_city: TextFieldBuffer,
    pub(super) loc_shown_state: TextFieldBuffer,
    pub(super) loc_shown_country: TextFieldBuffer,
    pub(super) loc_shown_country_code: TextFieldBuffer,
    pub(super) struct_loc_created_sublocation: TextFieldBuffer,
    pub(super) struct_loc_created_city: TextFieldBuffer,
    pub(super) struct_loc_created_state: TextFieldBuffer,
    pub(super) struct_loc_created_country: TextFieldBuffer,
    pub(super) struct_loc_created_country_code: TextFieldBuffer,
    /// Structured Location Created entries beyond the first, which the inspector keeps but
    /// doesn't edit.
    pub(super) extra_locations_created: usize,
    pub(super) digital_source_type: DigitalSourceType,
    pub(super) gps_lat: TextFieldBuffer,
    pub(super) gps_lon: TextFieldBuffer,
    pub(super) dirty: bool,
    // Safe multi-selection tracking: prevents overwriting untouched fields across batch selections!
    pub(super) is_multi: bool,
    pub(super) mixed: HashSet<InputFieldId>,
    pub(super) touched: HashSet<InputFieldId>,
    pub(super) touched_digital_source: bool,
    pub(super) added_keywords: Vec<String>,
    pub(super) removed_keywords: Vec<String>,
    pub(super) added_persons: Vec<String>,
    pub(super) removed_persons: Vec<String>,
    /// Tags present on SOME (1..N) selected photos in batch mode — click to promote to all selected.
    pub(super) partial_keywords: Vec<(String, usize)>,
    pub(super) partial_persons: Vec<(String, usize)>,
}

impl Default for MetadataForm {
    fn default() -> Self {
        Self {
            headline: TextFieldBuffer::single_line(""),
            title: TextFieldBuffer::single_line(""),
            description: TextFieldBuffer::multi_line(""),
            extended_description: TextFieldBuffer::multi_line(""),
            date_created: TextFieldBuffer::single_line(""),
            urgency: TextFieldBuffer::single_line(""),
            add_keyword: TextFieldBuffer::single_line(""),
            add_person: TextFieldBuffer::single_line(""),
            keywords: Vec::new(),
            person_shown: Vec::new(),
            copyright: TextFieldBuffer::single_line(""),
            creator: TextFieldBuffer::single_line(""),
            rights_usage_terms: TextFieldBuffer::multi_line(""),
            web_statement: TextFieldBuffer::single_line(""),
            credit: TextFieldBuffer::single_line(""),
            source: TextFieldBuffer::single_line(""),
            event: TextFieldBuffer::single_line(""),
            instructions: TextFieldBuffer::single_line(""),
            job_id: TextFieldBuffer::single_line(""),
            caption_writer: TextFieldBuffer::single_line(""),
            creator_job_title: TextFieldBuffer::single_line(""),
            organisation_in_image: TextFieldBuffer::single_line(""),
            organisation_in_image_code: TextFieldBuffer::single_line(""),
            scene_codes: TextFieldBuffer::single_line(""),
            subject_codes: TextFieldBuffer::single_line(""),
            media_topics: TextFieldBuffer::single_line(""),
            genres: TextFieldBuffer::single_line(""),
            digital_image_guid: TextFieldBuffer::single_line(""),
            image_supplier_name: TextFieldBuffer::single_line(""),
            image_supplier_id: TextFieldBuffer::single_line(""),
            image_supplier_image_id: TextFieldBuffer::single_line(""),
            contact_email: TextFieldBuffer::single_line(""),
            contact_phone: TextFieldBuffer::single_line(""),
            contact_website: TextFieldBuffer::single_line(""),
            contact_city: TextFieldBuffer::single_line(""),
            contact_country: TextFieldBuffer::single_line(""),
            loc_created_sublocation: TextFieldBuffer::single_line(""),
            loc_created_city: TextFieldBuffer::single_line(""),
            loc_created_state: TextFieldBuffer::single_line(""),
            loc_created_country: TextFieldBuffer::single_line(""),
            loc_created_country_code: TextFieldBuffer::single_line(""),
            loc_shown_sublocation: TextFieldBuffer::single_line(""),
            loc_shown_city: TextFieldBuffer::single_line(""),
            loc_shown_state: TextFieldBuffer::single_line(""),
            loc_shown_country: TextFieldBuffer::single_line(""),
            loc_shown_country_code: TextFieldBuffer::single_line(""),
            struct_loc_created_sublocation: TextFieldBuffer::single_line(""),
            struct_loc_created_city: TextFieldBuffer::single_line(""),
            struct_loc_created_state: TextFieldBuffer::single_line(""),
            struct_loc_created_country: TextFieldBuffer::single_line(""),
            struct_loc_created_country_code: TextFieldBuffer::single_line(""),
            extra_locations_created: 0,
            digital_source_type: DigitalSourceType::None,
            gps_lat: TextFieldBuffer::single_line(""),
            gps_lon: TextFieldBuffer::single_line(""),
            dirty: false,
            is_multi: false,
            mixed: HashSet::new(),
            touched: HashSet::new(),
            touched_digital_source: false,
            added_keywords: Vec::new(),
            removed_keywords: Vec::new(),
            added_persons: Vec::new(),
            removed_persons: Vec::new(),
            partial_keywords: Vec::new(),
            partial_persons: Vec::new(),
        }
    }
}

impl MetadataForm {
    pub(super) fn reset_batch_tracking(&mut self) {
        self.mixed.clear();
        self.touched.clear();
        self.touched_digital_source = false;
        self.added_keywords.clear();
        self.removed_keywords.clear();
        self.added_persons.clear();
        self.removed_persons.clear();
        self.partial_keywords.clear();
        self.partial_persons.clear();
        self.dirty = false;
    }

    pub(super) fn mark_touched(&mut self, field: InputFieldId) {
        self.touched.insert(field);
        self.mixed.remove(&field);
        self.dirty = true;
    }

    pub(super) fn add_keyword_in_form(&mut self, kw: &str) -> bool {
        let trimmed = kw.trim();
        if trimmed.is_empty() {
            return false;
        }
        self.removed_keywords
            .retain(|k| !k.eq_ignore_ascii_case(trimmed));
        if !self
            .added_keywords
            .iter()
            .any(|k| k.eq_ignore_ascii_case(trimmed))
        {
            self.added_keywords.push(trimmed.to_string());
        }
        if !self
            .keywords
            .iter()
            .any(|k| k.eq_ignore_ascii_case(trimmed))
        {
            self.keywords.push(trimmed.to_string());
            self.dirty = true;
            return true;
        }
        self.dirty = true;
        false
    }

    pub(super) fn remove_keyword_in_form(&mut self, kw: &str) {
        self.keywords.retain(|k| !k.eq_ignore_ascii_case(kw));
        self.added_keywords.retain(|k| !k.eq_ignore_ascii_case(kw));
        if !self
            .removed_keywords
            .iter()
            .any(|k| k.eq_ignore_ascii_case(kw))
        {
            self.removed_keywords.push(kw.to_string());
        }
        self.dirty = true;
    }

    pub(super) fn add_person_in_form(&mut self, name: &str) -> bool {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return false;
        }
        self.removed_persons
            .retain(|p| !p.eq_ignore_ascii_case(trimmed));
        if !self
            .added_persons
            .iter()
            .any(|p| p.eq_ignore_ascii_case(trimmed))
        {
            self.added_persons.push(trimmed.to_string());
        }
        if !self
            .person_shown
            .iter()
            .any(|p| p.eq_ignore_ascii_case(trimmed))
        {
            self.person_shown.push(trimmed.to_string());
            self.dirty = true;
            return true;
        }
        self.dirty = true;
        false
    }

    pub(super) fn remove_person_in_form(&mut self, name: &str) {
        self.person_shown.retain(|p| !p.eq_ignore_ascii_case(name));
        self.added_persons.retain(|p| !p.eq_ignore_ascii_case(name));
        if !self
            .removed_persons
            .iter()
            .any(|p| p.eq_ignore_ascii_case(name))
        {
            self.removed_persons.push(name.to_string());
        }
        self.dirty = true;
    }

    /// Flush any uncommitted comma-separated entries sitting inside `add_keyword` / `add_person`
    /// so pressing `Cmd+S` never drops what the user just typed.
    pub(super) fn commit_pending_chip_inputs(&mut self) {
        let kw_raw = self.add_keyword.value.clone();
        if !kw_raw.trim().is_empty() {
            for part in kw_raw.split(',') {
                self.add_keyword_in_form(part);
            }
            self.add_keyword.clear();
        }
        let p_raw = self.add_person.value.clone();
        if !p_raw.trim().is_empty() {
            for part in p_raw.split(',') {
                self.add_person_in_form(part);
            }
            self.add_person.clear();
        }
    }

    pub(super) fn load_from(&mut self, meta: &PhotoMetadata) {
        self.is_multi = false;
        self.reset_batch_tracking();
        self.headline.set_value(meta.headline.clone());
        self.title.set_value(meta.title.clone());
        self.description.set_value(meta.description.clone());
        self.extended_description
            .set_value(meta.extended_description.clone());
        self.date_created
            .set_value(meta.date_created.clone().unwrap_or_default());
        self.urgency.set_value(
            meta.urgency.map(|u| u.to_string()).unwrap_or_default(),
        );
        self.add_keyword.clear();
        self.add_person.clear();
        self.keywords = meta.keywords.clone();
        self.person_shown = meta.person_shown.clone();
        self.copyright.set_value(meta.copyright.clone());
        self.creator.set_value(meta.creators_semicolon());
        self.rights_usage_terms
            .set_value(meta.rights_usage_terms.clone());
        self.web_statement.set_value(meta.web_statement.clone());
        self.credit.set_value(meta.credit.clone());
        self.source.set_value(meta.source.clone());
        self.event.set_value(meta.event.clone());
        self.instructions.set_value(meta.instructions.clone());
        self.job_id.set_value(meta.job_id.clone());
        self.caption_writer.set_value(meta.caption_writer.clone());
        self.creator_job_title
            .set_value(meta.creator_job_title.clone());
        self.organisation_in_image
            .set_value(meta.organisation_in_image.join("; "));
        for (field, buf) in self.vocabulary_buffers() {
            buf.set_value(crate::metadata_review_fields::review_text(field, meta));
        }
        self.digital_image_guid
            .set_value(meta.digital_image_guid.clone());
        let first_supplier = meta.image_suppliers.first();
        self.image_supplier_name
            .set_value(first_supplier.map(|s| s.name.clone()).unwrap_or_default());
        self.image_supplier_id
            .set_value(first_supplier.map(|s| s.id.clone()).unwrap_or_default());
        self.image_supplier_image_id
            .set_value(meta.image_supplier_image_id.clone());
        self.contact_email.set_value(meta.contact.email.clone());
        self.contact_phone.set_value(meta.contact.phone.clone());
        self.contact_website.set_value(meta.contact.website.clone());
        self.contact_city.set_value(meta.contact.city.clone());
        self.contact_country.set_value(meta.contact.country.clone());
        self.loc_created_sublocation
            .set_value(meta.location_created.sublocation.clone());
        self.loc_created_city
            .set_value(meta.location_created.city.clone());
        self.loc_created_state
            .set_value(meta.location_created.state.clone());
        self.loc_created_country
            .set_value(meta.location_created.country.clone());
        self.loc_created_country_code
            .set_value(meta.location_created.country_code.clone());
        self.loc_shown_sublocation
            .set_value(meta.location_shown.sublocation.clone());
        self.loc_shown_city
            .set_value(meta.location_shown.city.clone());
        self.loc_shown_state
            .set_value(meta.location_shown.state.clone());
        self.loc_shown_country
            .set_value(meta.location_shown.country.clone());
        self.loc_shown_country_code
            .set_value(meta.location_shown.country_code.clone());
        let created = meta.locations_created.first().cloned().unwrap_or_default();
        self.struct_loc_created_sublocation.set_value(created.sublocation);
        self.struct_loc_created_city.set_value(created.city);
        self.struct_loc_created_state.set_value(created.state);
        self.struct_loc_created_country.set_value(created.country);
        self.struct_loc_created_country_code.set_value(created.country_code);
        self.extra_locations_created = meta.locations_created.len().saturating_sub(1);
        self.digital_source_type = meta.digital_source_type;
        self.gps_lat.set_value(
            meta.gps_latitude
                .map(|v| format!("{v:.6}"))
                .unwrap_or_default(),
        );
        self.gps_lon.set_value(
            meta.gps_longitude
                .map(|v| format!("{v:.6}"))
                .unwrap_or_default(),
        );
    }

    /// Load a multi-photo selection safely: shared identical values display normally while differing
    /// fields clear and enter `self.mixed` (`<Multiple Values>`), so editing one field never clobbers others!
    pub(super) fn load_from_selection(&mut self, metas: &[PhotoMetadata]) {
        if metas.is_empty() {
            self.load_from(&PhotoMetadata::default());
            return;
        }
        if metas.len() == 1 {
            self.load_from(&metas[0]);
            return;
        }
        self.is_multi = true;
        self.reset_batch_tracking();
        self.add_keyword.clear();
        self.add_person.clear();

        let first = &metas[0];
        let mut load_field = |id: InputFieldId, buf: &mut TextFieldBuffer, getter: fn(&PhotoMetadata) -> String| {
            let v0 = getter(first);
            let all_same = metas.iter().skip(1).all(|m| getter(m) == v0);
            if all_same {
                buf.set_value(v0);
            } else {
                buf.clear();
                self.mixed.insert(id);
            }
        };

        load_field(InputFieldId::Headline, &mut self.headline, |m| m.headline.clone());
        load_field(InputFieldId::Title, &mut self.title, |m| m.title.clone());
        load_field(InputFieldId::Description, &mut self.description, |m| m.description.clone());
        load_field(
            InputFieldId::ExtendedDescription,
            &mut self.extended_description,
            |m| m.extended_description.clone(),
        );
        load_field(InputFieldId::DateCreated, &mut self.date_created, |m| {
            m.date_created.clone().unwrap_or_default()
        });
        load_field(InputFieldId::Urgency, &mut self.urgency, |m| {
            m.urgency.map(|u| u.to_string()).unwrap_or_default()
        });
        load_field(InputFieldId::Copyright, &mut self.copyright, |m| m.copyright.clone());
        load_field(InputFieldId::Creator, &mut self.creator, |m| m.creators_semicolon());
        load_field(InputFieldId::RightsUsageTerms, &mut self.rights_usage_terms, |m| {
            m.rights_usage_terms.clone()
        });
        load_field(InputFieldId::WebStatement, &mut self.web_statement, |m| {
            m.web_statement.clone()
        });
        load_field(InputFieldId::Credit, &mut self.credit, |m| m.credit.clone());
        load_field(InputFieldId::Source, &mut self.source, |m| m.source.clone());
        load_field(InputFieldId::Event, &mut self.event, |m| m.event.clone());
        load_field(InputFieldId::Instructions, &mut self.instructions, |m| m.instructions.clone());
        load_field(InputFieldId::JobId, &mut self.job_id, |m| m.job_id.clone());
        load_field(InputFieldId::CaptionWriter, &mut self.caption_writer, |m| {
            m.caption_writer.clone()
        });
        load_field(InputFieldId::CreatorJobTitle, &mut self.creator_job_title, |m| {
            m.creator_job_title.clone()
        });
        load_field(
            InputFieldId::OrganisationInImage,
            &mut self.organisation_in_image,
            |m| m.organisation_in_image.join("; "),
        );
        load_field(InputFieldId::OrganisationInImageCode, &mut self.organisation_in_image_code, |m| {
            crate::metadata_review_fields::review_text(MetadataFieldId::OrganisationShownCode, m)
        });
        load_field(InputFieldId::SceneCodes, &mut self.scene_codes, |m| {
            crate::metadata_review_fields::review_text(MetadataFieldId::SceneCode, m)
        });
        load_field(InputFieldId::SubjectCodes, &mut self.subject_codes, |m| {
            crate::metadata_review_fields::review_text(MetadataFieldId::SubjectCode, m)
        });
        load_field(InputFieldId::MediaTopics, &mut self.media_topics, |m| {
            crate::metadata_review_fields::review_text(MetadataFieldId::MediaTopic, m)
        });
        load_field(InputFieldId::Genres, &mut self.genres, |m| {
            crate::metadata_review_fields::review_text(MetadataFieldId::Genre, m)
        });
        load_field(
            InputFieldId::DigitalImageGuid,
            &mut self.digital_image_guid,
            |m| m.digital_image_guid.clone(),
        );
        load_field(
            InputFieldId::ImageSupplierName,
            &mut self.image_supplier_name,
            |m| {
                m.image_suppliers
                    .first()
                    .map(|s| s.name.clone())
                    .unwrap_or_default()
            },
        );
        load_field(
            InputFieldId::ImageSupplierId,
            &mut self.image_supplier_id,
            |m| {
                m.image_suppliers
                    .first()
                    .map(|s| s.id.clone())
                    .unwrap_or_default()
            },
        );
        load_field(
            InputFieldId::ImageSupplierImageId,
            &mut self.image_supplier_image_id,
            |m| m.image_supplier_image_id.clone(),
        );
        load_field(InputFieldId::ContactEmail, &mut self.contact_email, |m| m.contact.email.clone());
        load_field(InputFieldId::ContactPhone, &mut self.contact_phone, |m| m.contact.phone.clone());
        load_field(InputFieldId::ContactWebsite, &mut self.contact_website, |m| {
            m.contact.website.clone()
        });
        load_field(InputFieldId::ContactCity, &mut self.contact_city, |m| m.contact.city.clone());
        load_field(InputFieldId::ContactCountry, &mut self.contact_country, |m| {
            m.contact.country.clone()
        });
        load_field(
            InputFieldId::LocCreatedSublocation,
            &mut self.loc_created_sublocation,
            |m| m.location_created.sublocation.clone(),
        );
        load_field(InputFieldId::LocCreatedCity, &mut self.loc_created_city, |m| {
            m.location_created.city.clone()
        });
        load_field(InputFieldId::LocCreatedState, &mut self.loc_created_state, |m| {
            m.location_created.state.clone()
        });
        load_field(InputFieldId::LocCreatedCountry, &mut self.loc_created_country, |m| {
            m.location_created.country.clone()
        });
        load_field(
            InputFieldId::LocCreatedCountryCode,
            &mut self.loc_created_country_code,
            |m| m.location_created.country_code.clone(),
        );
        load_field(
            InputFieldId::LocShownSublocation,
            &mut self.loc_shown_sublocation,
            |m| m.location_shown.sublocation.clone(),
        );
        load_field(InputFieldId::LocShownCity, &mut self.loc_shown_city, |m| {
            m.location_shown.city.clone()
        });
        load_field(InputFieldId::LocShownState, &mut self.loc_shown_state, |m| {
            m.location_shown.state.clone()
        });
        load_field(InputFieldId::LocShownCountry, &mut self.loc_shown_country, |m| {
            m.location_shown.country.clone()
        });
        load_field(
            InputFieldId::LocShownCountryCode,
            &mut self.loc_shown_country_code,
            |m| m.location_shown.country_code.clone(),
        );
        // Structured locations are edited one image at a time (SwiftUI's batch editor says so);
        // the buffers still load so a mixed selection reads as mixed.
        fn created(m: &PhotoMetadata) -> crate::metadata::LocationInfo {
            m.locations_created.first().cloned().unwrap_or_default()
        }
        load_field(
            InputFieldId::StructLocCreatedSublocation,
            &mut self.struct_loc_created_sublocation,
            |m| created(m).sublocation,
        );
        load_field(
            InputFieldId::StructLocCreatedCity,
            &mut self.struct_loc_created_city,
            |m| created(m).city,
        );
        load_field(
            InputFieldId::StructLocCreatedState,
            &mut self.struct_loc_created_state,
            |m| created(m).state,
        );
        load_field(
            InputFieldId::StructLocCreatedCountry,
            &mut self.struct_loc_created_country,
            |m| created(m).country,
        );
        load_field(
            InputFieldId::StructLocCreatedCountryCode,
            &mut self.struct_loc_created_country_code,
            |m| created(m).country_code,
        );
        self.extra_locations_created = 0;
        load_field(InputFieldId::GpsLat, &mut self.gps_lat, |m| {
            m.gps_latitude.map(|v| format!("{v:.6}")).unwrap_or_default()
        });
        load_field(InputFieldId::GpsLon, &mut self.gps_lon, |m| {
            m.gps_longitude.map(|v| format!("{v:.6}")).unwrap_or_default()
        });

        let same_dst = metas
            .iter()
            .skip(1)
            .all(|m| m.digital_source_type == first.digital_source_type);
        self.digital_source_type = if same_dst {
            first.digital_source_type
        } else {
            DigitalSourceType::None
        };

        // Show intersection (shared keywords/persons present across ALL selected photos)
        self.keywords = first
            .keywords
            .iter()
            .filter(|kw| {
                metas
                    .iter()
                    .skip(1)
                    .all(|m| m.keywords.iter().any(|k| k.eq_ignore_ascii_case(kw)))
            })
            .cloned()
            .collect();
        self.person_shown = first
            .person_shown
            .iter()
            .filter(|p| {
                metas
                    .iter()
                    .skip(1)
                    .all(|m| m.person_shown.iter().any(|q| q.eq_ignore_ascii_case(p)))
            })
            .cloned()
            .collect();

        // Compute partial tags present on 1..(N-1) selected photos for 1-click batch promotion
        let total = metas.len();
        let mut kw_counts: Vec<(String, usize)> = Vec::new();
        for m in metas {
            let mut seen_in_photo: Vec<String> = Vec::new();
            for kw in &m.keywords {
                if seen_in_photo.iter().any(|s| s.eq_ignore_ascii_case(kw)) {
                    continue;
                }
                seen_in_photo.push(kw.clone());
                if let Some(entry) = kw_counts.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case(kw)) {
                    entry.1 += 1;
                } else {
                    kw_counts.push((kw.clone(), 1));
                }
            }
        }
        self.partial_keywords = kw_counts
            .into_iter()
            .filter(|(k, c)| {
                *c > 0
                    && *c < total
                    && !self.keywords.iter().any(|e| e.eq_ignore_ascii_case(k))
            })
            .collect();

        let mut per_counts: Vec<(String, usize)> = Vec::new();
        for m in metas {
            let mut seen_in_photo: Vec<String> = Vec::new();
            for p in &m.person_shown {
                if seen_in_photo.iter().any(|s| s.eq_ignore_ascii_case(p)) {
                    continue;
                }
                seen_in_photo.push(p.clone());
                if let Some(entry) = per_counts.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case(p))
                {
                    entry.1 += 1;
                } else {
                    per_counts.push((p.clone(), 1));
                }
            }
        }
        self.partial_persons = per_counts
            .into_iter()
            .filter(|(p, c)| {
                *c > 0
                    && *c < total
                    && !self.person_shown.iter().any(|e| e.eq_ignore_ascii_case(p))
            })
            .collect();
    }

    pub(super) fn promote_partial_keyword(&mut self, kw: &str) {
        self.partial_keywords
            .retain(|(k, _)| !k.eq_ignore_ascii_case(kw));
        self.add_keyword_in_form(kw);
    }

    pub(super) fn promote_partial_person(&mut self, person: &str) {
        self.partial_persons
            .retain(|(p, _)| !p.eq_ignore_ascii_case(person));
        self.add_person_in_form(person);
    }

    pub(super) fn write_into(&self, target: &mut PhotoMetadata, batch_mode: bool) {
        let should_write = |id: InputFieldId| -> bool {
            !batch_mode || self.touched.contains(&id)
        };
        if should_write(InputFieldId::Headline) {
            target.headline = self.headline.value.clone();
        }
        if should_write(InputFieldId::Title) {
            target.title = self.title.value.clone();
        }
        if should_write(InputFieldId::Description) {
            target.description = self.description.value.clone();
        }
        if should_write(InputFieldId::ExtendedDescription) {
            target.extended_description = self.extended_description.value.clone();
        }
        if should_write(InputFieldId::DateCreated) {
            let trimmed = self.date_created.value.trim();
            target.date_created = if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            };
        }
        if should_write(InputFieldId::Urgency) {
            target.urgency = self
                .urgency
                .value
                .trim()
                .parse::<u8>()
                .ok()
                .filter(|&u| (1..=8).contains(&u));
        }
        if !batch_mode {
            target.keywords = self.keywords.clone();
            target.person_shown = self.person_shown.clone();
        } else {
            for kw in &self.removed_keywords {
                target.keywords.retain(|k| !k.eq_ignore_ascii_case(kw));
            }
            for kw in &self.added_keywords {
                target.add_keyword(kw);
            }
            for p in &self.removed_persons {
                target.person_shown.retain(|q| !q.eq_ignore_ascii_case(p));
            }
            for p in &self.added_persons {
                target.add_person(p);
            }
        }
        // A photo that already lists someone twice saves each name once (SwiftUI d1e9d8ff).
        let mut seen_persons = HashSet::new();
        target.person_shown.retain(|p| seen_persons.insert(p.clone()));
        if should_write(InputFieldId::Copyright) {
            target.copyright = self.copyright.value.clone();
        }
        if should_write(InputFieldId::Creator) {
            target.set_creators_semicolon(&self.creator.value);
        }
        if should_write(InputFieldId::RightsUsageTerms) {
            target.rights_usage_terms = self.rights_usage_terms.value.clone();
        }
        if should_write(InputFieldId::WebStatement) {
            target.web_statement = self.web_statement.value.clone();
        }
        if should_write(InputFieldId::Credit) {
            target.credit = self.credit.value.clone();
        }
        if should_write(InputFieldId::Source) {
            target.source = self.source.value.clone();
        }
        if should_write(InputFieldId::Event) {
            target.event = self.event.value.clone();
        }
        if should_write(InputFieldId::Instructions) {
            target.instructions = self.instructions.value.clone();
        }
        if should_write(InputFieldId::JobId) {
            target.job_id = self.job_id.value.clone();
        }
        if should_write(InputFieldId::CaptionWriter) {
            target.caption_writer = self.caption_writer.value.clone();
        }
        if should_write(InputFieldId::CreatorJobTitle) {
            target.creator_job_title = self.creator_job_title.value.clone();
        }
        if should_write(InputFieldId::OrganisationInImage) {
            target.organisation_in_image = self
                .organisation_in_image
                .value
                .split(';')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
        }
        for (id, field, buf) in [
            (InputFieldId::OrganisationInImageCode, MetadataFieldId::OrganisationShownCode, &self.organisation_in_image_code),
            (InputFieldId::SceneCodes, MetadataFieldId::SceneCode, &self.scene_codes),
            (InputFieldId::SubjectCodes, MetadataFieldId::SubjectCode, &self.subject_codes),
            (InputFieldId::MediaTopics, MetadataFieldId::MediaTopic, &self.media_topics),
            (InputFieldId::Genres, MetadataFieldId::Genre, &self.genres),
        ] {
            if should_write(id) {
                crate::metadata_review_fields::set_list_text(field, &buf.value, target);
            }
        }
        if should_write(InputFieldId::DigitalImageGuid) {
            target.digital_image_guid = self.digital_image_guid.value.clone();
        }
        if should_write(InputFieldId::ImageSupplierName)
            || should_write(InputFieldId::ImageSupplierId)
        {
            let mut cur = target.image_suppliers.first().cloned().unwrap_or_default();
            if should_write(InputFieldId::ImageSupplierName) {
                cur.name = self.image_supplier_name.value.trim().to_string();
            }
            if should_write(InputFieldId::ImageSupplierId) {
                cur.id = self.image_supplier_id.value.trim().to_string();
            }
            if cur.is_empty() {
                if !target.image_suppliers.is_empty() {
                    target.image_suppliers.remove(0);
                }
            } else if target.image_suppliers.is_empty() {
                target.image_suppliers.push(cur);
            } else {
                target.image_suppliers[0] = cur;
            }
        }
        if should_write(InputFieldId::ImageSupplierImageId) {
            target.image_supplier_image_id = self.image_supplier_image_id.value.clone();
        }
        if should_write(InputFieldId::ContactEmail) {
            target.contact.email = self.contact_email.value.clone();
        }
        if should_write(InputFieldId::ContactPhone) {
            target.contact.phone = self.contact_phone.value.clone();
        }
        if should_write(InputFieldId::ContactWebsite) {
            target.contact.website = self.contact_website.value.clone();
        }
        if should_write(InputFieldId::ContactCity) {
            target.contact.city = self.contact_city.value.clone();
        }
        if should_write(InputFieldId::ContactCountry) {
            target.contact.country = self.contact_country.value.clone();
        }
        if should_write(InputFieldId::LocCreatedSublocation) {
            target.location_created.sublocation = self.loc_created_sublocation.value.clone();
        }
        if should_write(InputFieldId::LocCreatedCity) {
            target.location_created.city = self.loc_created_city.value.clone();
        }
        if should_write(InputFieldId::LocCreatedState) {
            target.location_created.state = self.loc_created_state.value.clone();
        }
        if should_write(InputFieldId::LocCreatedCountry) {
            target.location_created.country = self.loc_created_country.value.clone();
        }
        if should_write(InputFieldId::LocCreatedCountryCode) {
            target.location_created.country_code = self.loc_created_country_code.value.clone();
        }
        if should_write(InputFieldId::LocShownSublocation) {
            target.location_shown.sublocation = self.loc_shown_sublocation.value.clone();
        }
        if should_write(InputFieldId::LocShownCity) {
            target.location_shown.city = self.loc_shown_city.value.clone();
        }
        if should_write(InputFieldId::LocShownState) {
            target.location_shown.state = self.loc_shown_state.value.clone();
        }
        if should_write(InputFieldId::LocShownCountry) {
            target.location_shown.country = self.loc_shown_country.value.clone();
        }
        if should_write(InputFieldId::LocShownCountryCode) {
            target.location_shown.country_code = self.loc_shown_country_code.value.clone();
        }
        let struct_loc_fields = [
            InputFieldId::StructLocCreatedSublocation,
            InputFieldId::StructLocCreatedCity,
            InputFieldId::StructLocCreatedState,
            InputFieldId::StructLocCreatedCountry,
            InputFieldId::StructLocCreatedCountryCode,
        ];
        if struct_loc_fields.iter().any(|id| should_write(*id)) {
            // The inspector edits the first entry; the rest stay as they are.
            let mut cur = target.locations_created.first().cloned().unwrap_or_default();
            for (id, buf, field) in [
                (struct_loc_fields[0], &self.struct_loc_created_sublocation, &mut cur.sublocation),
                (struct_loc_fields[1], &self.struct_loc_created_city, &mut cur.city),
                (struct_loc_fields[2], &self.struct_loc_created_state, &mut cur.state),
                (struct_loc_fields[3], &self.struct_loc_created_country, &mut cur.country),
                (struct_loc_fields[4], &self.struct_loc_created_country_code, &mut cur.country_code),
            ] {
                if should_write(id) {
                    *field = buf.value.trim().to_string();
                }
            }
            if cur.is_empty() {
                if !target.locations_created.is_empty() {
                    target.locations_created.remove(0);
                }
            } else if target.locations_created.is_empty() {
                target.locations_created.push(cur);
            } else {
                target.locations_created[0] = cur;
            }
        }
        if !batch_mode || self.touched_digital_source {
            target.digital_source_type = self.digital_source_type;
        }
        if should_write(InputFieldId::GpsLat) || should_write(InputFieldId::GpsLon) {
            if let (Ok(lat), Ok(lon)) = (
                self.gps_lat.value.trim().parse::<f64>(),
                self.gps_lon.value.trim().parse::<f64>(),
            ) {
                target.gps_latitude = Some(lat);
                target.gps_longitude = Some(lon);
            } else if !batch_mode
                && self.gps_lat.value.trim().is_empty()
                && self.gps_lon.value.trim().is_empty()
            {
                target.gps_latitude = None;
                target.gps_longitude = None;
            }
        }
        target.has_saved_metadata = target.has_descriptive_content();
    }

    pub(super) fn to_snapshot_metadata(&self) -> PhotoMetadata {
        let mut m = PhotoMetadata::default();
        self.write_into(&mut m, false);
        m
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct StarFilterDrag {
    pub(super) start_star: u8,
    pub(super) dragged: bool,
}

pub(super) fn color_slot_from_x(bounds: Bounds<Pixels>, mouse_x: Pixels, count: usize) -> Option<usize> {
    let w: f32 = bounds.size.width.into();
    if w <= 1.0 || count == 0 {
        return None;
    }
    let x: f32 = mouse_x.into();
    let left: f32 = bounds.origin.x.into();
    let t = ((x - left) / w).clamp(0.0, 0.999_9);
    Some(((t * count as f32).floor() as usize).min(count - 1))
}

pub(super) fn star_from_x(bounds: Bounds<Pixels>, mouse_x: Pixels) -> u8 {
    let w: f32 = bounds.size.width.into();
    if w <= 1.0 {
        return 0;
    }
    let x: f32 = mouse_x.into();
    let left: f32 = bounds.origin.x.into();
    if x < left {
        return 0;
    }
    let t = ((x - left) / w).clamp(0.0, 0.999_9);
    ((t * 5.0).floor() as u8 + 1).clamp(1, 5)
}

pub(super) fn tone_curve_hit(bounds: Bounds<Pixels>, pos: Point<Pixels>) -> (usize, f32) {
    let bx: f32 = bounds.origin.x.into();
    let by: f32 = bounds.origin.y.into();
    let bw: f32 = bounds.size.width.into();
    let bh: f32 = bounds.size.height.into();
    let mx: f32 = pos.x.into();
    let my: f32 = pos.y.into();
    let nx = if bw > 1.0 {
        ((mx - bx) / bw).clamp(0.0, 1.0)
    } else {
        0.5
    };
    let ny = if bh > 1.0 {
        (1.0 - (my - by) / bh).clamp(0.0, 1.0)
    } else {
        0.5
    };
    let idx = (nx * 4.0).round().clamp(0.0, 4.0) as usize;
    (idx, ny)
}

pub(super) fn tone_curve_y_from_pointer(bounds: Bounds<Pixels>, mouse_y: Pixels) -> f32 {
    let by: f32 = bounds.origin.y.into();
    let bh: f32 = bounds.size.height.into();
    let my: f32 = mouse_y.into();
    if bh <= 1.0 {
        return 0.5;
    }
    (1.0 - (my - by) / bh).clamp(0.0, 1.0)
}

/// Horizontal overflow and thumb metrics for the Develop layer card strip (SwiftUI
/// `LayerStripScrollMetrics`, PR #167). `content_offset_x` is the positive scrolled distance.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(super) struct LayerStripScrollMetrics {
    pub(super) content_offset_x: f32,
    pub(super) content_width: f32,
    pub(super) container_width: f32,
}

impl LayerStripScrollMetrics {
    /// Build from a GPUI scroll handle (whose offsets are negative as content scrolls left).
    pub(super) fn from_handle(handle: &ScrollHandle) -> Self {
        let container_width: f32 = handle.bounds().size.width.into();
        let max_offset: f32 = handle.max_offset().x.into();
        let offset: f32 = handle.offset().x.into();
        Self {
            content_offset_x: (-offset).max(0.0),
            content_width: container_width + max_offset.max(0.0),
            container_width,
        }
    }

    pub(super) fn max_offset_x(&self) -> f32 {
        (self.content_width - self.container_width).max(0.0)
    }

    pub(super) fn has_overflow(&self) -> bool {
        self.max_offset_x() > 2.0
    }

    pub(super) fn can_scroll_left(&self) -> bool {
        self.has_overflow() && self.content_offset_x > 2.0
    }

    pub(super) fn can_scroll_right(&self) -> bool {
        self.has_overflow() && self.content_offset_x < self.max_offset_x() - 2.0
    }

    pub(super) fn thumb_width_fraction(&self) -> f32 {
        if self.content_width <= 0.0 || !self.has_overflow() {
            return 1.0;
        }
        (self.container_width / self.content_width).clamp(0.16, 1.0)
    }

    pub(super) fn scroll_progress(&self) -> f32 {
        let max = self.max_offset_x();
        if max <= 0.0 {
            return 0.0;
        }
        (self.content_offset_x / max).clamp(0.0, 1.0)
    }

    /// Target scroll distance after pressing a left/right chevron (70% of the visible width).
    pub(super) fn step_target(&self, left: bool) -> f32 {
        let step = (self.container_width * 0.7).max(120.0);
        if left {
            (self.content_offset_x - step).max(0.0)
        } else {
            (self.content_offset_x + step).min(self.max_offset_x())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layer_strip_scroll_metrics_track_overflow_and_thumb() {
        let fits = LayerStripScrollMetrics {
            content_offset_x: 0.0,
            content_width: 250.0,
            container_width: 260.0,
        };
        assert!(!fits.has_overflow());
        assert!(!fits.can_scroll_left() && !fits.can_scroll_right());
        assert_eq!(fits.thumb_width_fraction(), 1.0);

        let mut m = LayerStripScrollMetrics {
            content_offset_x: 0.0,
            content_width: 520.0,
            container_width: 260.0,
        };
        assert!(m.has_overflow());
        assert!(!m.can_scroll_left());
        assert!(m.can_scroll_right());
        assert!((m.thumb_width_fraction() - 0.5).abs() < 1e-6);
        assert_eq!(m.step_target(false), 182.0);
        m.content_offset_x = 260.0;
        assert!(m.can_scroll_left());
        assert!(!m.can_scroll_right());
        assert_eq!(m.scroll_progress(), 1.0);
        assert_eq!(m.step_target(false), 260.0, "clamped to the end");
        assert_eq!(m.step_target(true), 78.0);

        let huge = LayerStripScrollMetrics {
            content_offset_x: 0.0,
            content_width: 10_000.0,
            container_width: 260.0,
        };
        assert_eq!(huge.thumb_width_fraction(), 0.16, "thumb never shrinks below 16%");
    }

    #[test]
    fn writing_persons_drops_exact_repeats_already_in_the_photo() {
        let mut target = PhotoMetadata::default();
        target.person_shown = vec!["Kari".into(), "Kari".into(), "Ola".into()];

        // Batch: adding a person keeps one Kari.
        let mut form = MetadataForm::default();
        form.add_person_in_form("Per");
        form.write_into(&mut target, true);
        assert_eq!(target.person_shown, vec!["Kari", "Ola", "Per"]);

        // Single photo: the form's list replaces the photo's, each name once.
        let mut form = MetadataForm::default();
        form.person_shown = vec!["Kari".into(), "Ola".into(), "Kari".into()];
        let mut target = PhotoMetadata::default();
        form.write_into(&mut target, false);
        assert_eq!(target.person_shown, vec!["Kari", "Ola"]);
    }

    #[test]
    fn multi_select_partial_tags_promote_to_all_selected() {
        let mut m1 = PhotoMetadata::default();
        m1.keywords = vec!["shared".into(), "only_one".into()];
        m1.person_shown = vec!["Alice".into(), "Bob".into()];

        let mut m2 = PhotoMetadata::default();
        m2.keywords = vec!["shared".into()];
        m2.person_shown = vec!["Alice".into()];

        let mut form = MetadataForm::default();
        form.load_from_selection(&[m1.clone(), m2.clone()]);
        assert!(form.is_multi);
        assert_eq!(form.keywords, vec!["shared".to_string()]);
        assert_eq!(form.partial_keywords, vec![("only_one".to_string(), 1)]);
        assert_eq!(form.person_shown, vec!["Alice".to_string()]);
        assert_eq!(form.partial_persons, vec![("Bob".to_string(), 1)]);

        form.promote_partial_keyword("only_one");
        assert!(form.keywords.contains(&"only_one".to_string()));
        assert!(form.partial_keywords.is_empty());

        form.promote_partial_person("Bob");
        assert!(form.person_shown.contains(&"Bob".to_string()));
        assert!(form.partial_persons.is_empty());

        let mut target = m2.clone();
        form.write_into(&mut target, true);
        assert!(target.keywords.contains(&"only_one".to_string()));
        assert!(target.person_shown.contains(&"Bob".to_string()));
    }

    #[test]
    fn missing_field_kind_checks_metadata_accurately() {
        let mut meta = PhotoMetadata::default();
        assert!(MissingFieldKind::Headline.is_missing_in(&meta));
        assert!(MissingFieldKind::Description.is_missing_in(&meta));
        assert!(MissingFieldKind::Keywords.is_missing_in(&meta));
        assert!(MissingFieldKind::PersonShown.is_missing_in(&meta));
        assert!(MissingFieldKind::Creator.is_missing_in(&meta));
        assert!(MissingFieldKind::Copyright.is_missing_in(&meta));
        assert!(MissingFieldKind::City.is_missing_in(&meta));
        assert!(MissingFieldKind::Country.is_missing_in(&meta));

        meta.headline = "Goal".into();
        meta.description = "Striker scores".into();
        meta.keywords.push("football".into());
        meta.person_shown.push("Erling".into());
        meta.creators.push("Truls".into());
        meta.copyright = "© 2026".into();
        meta.location_created.city = "Oslo".into();
        meta.location_created.country = "Norway".into();
        for kind in MissingFieldKind::ALL {
            assert!(!kind.is_missing_in(&meta));
        }
    }
}

