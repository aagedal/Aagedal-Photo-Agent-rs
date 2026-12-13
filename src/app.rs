use crate::decoder::{
    DecodedWorking, PhotoDecoder, PhotoEntry, RawlerDecoder, bgra8_to_render_image,
    ensure_demo_folder, list_subdirectories, scan_directory,
};
use crate::edits::{
    CropPreset, CropRect, DEFAULT_TONE_CURVE, EditSettings, RedactRegion, RedactStyle, ScopeMode,
    render_scope_bgra8,
};
use crate::export::{
    ExportFormat, ExportMetadataPolicy, ExportPreset, RESIZE_OPTIONS, WatermarkPosition,
    check_required_fields, export_single_photo, load_export_presets, resize_label,
    resolve_export_filename, save_export_presets,
};
use crate::faces::{FaceDatabase, crop_face_avatar, detect_faces_in_image};
use crate::metadata::{
    ColorLabel, DigitalSourceType, PhotoMetadata, TechnicalMeta, read_metadata, write_metadata,
};
use crate::rename::{
    RenameCase, RenameRecipe, build_rename_plan, execute_rename_plan, load_rename_recipes,
    path_file_name, save_rename_recipes,
};
use crate::shortcuts::{
    SHORTCUT_GROUPS, ShortcutAction, ShortcutContext, ShortcutModifiers, resolve_shortcut,
};
use crate::similarity::VisualFingerprint;
use crate::templates::{
    KeywordCategory, MetadataTemplate, VARIABLE_CATALOG, apply_structured_keyword,
    load_custom_variables, load_favorites, load_keyword_tree, load_templates,
    resolve_metadata_in_place, save_custom_variables, save_favorites, save_keyword_tree,
    save_templates,
};
use crate::trash::{TrashBatch, move_photo_to_trash, restore_trashed_photo};
use crate::ui::text_input::{TextFieldBuffer, TextKeyAction};
use gpui::prelude::FluentBuilder;
use gpui::{
    Bounds, ClipboardItem, Context, ElementId, FocusHandle, InteractiveElement, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit,
    ParentElement, PathPromptOptions, Pixels, Point, Render, RenderImage, SharedString,
    StatefulInteractiveElement, Styled, StyledImage, Window, canvas, div, img, px, relative, rgb,
    rgba,
};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

// Neutral darkroom palette (inspired by Aagedal Photo Agent macOS SwiftUI dark theme)
const BG_CANVAS: u32 = 0x161618;
const BG_SIDEBAR: u32 = 0x1c1c1f;
const BG_SURFACE: u32 = 0x202024;
const BG_CARD: u32 = 0x28282d;
const BG_CARD_HOVER: u32 = 0x323238;
const BG_INPUT: u32 = 0x17171a;
const BORDER_SUBTLE: u32 = 0x35353d;
const TEXT_PRIMARY: u32 = 0xededf2;
const TEXT_SECONDARY: u32 = 0xa0a0ad;
const TEXT_MUTED: u32 = 0x6f6f7d;
const ACCENT_BLUE: u32 = 0x3b82f6;
const ACCENT_ORANGE: u32 = 0xf59e0b;
const ACCENT_GREEN: u32 = 0x30a46c;
const ACCENT_STAR: u32 = 0xf5b82e;

const THUMB_MAX_EDGE: u32 = 380;
const WORKING_MAX_EDGE: u32 = 2048;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    Browser,
    Loupe,
    Compare,
    Edit,
}

impl ViewMode {
    fn shortcut_context(self) -> ShortcutContext {
        match self {
            Self::Browser => ShortcutContext::Browser,
            Self::Loupe => ShortcutContext::Loupe,
            Self::Compare => ShortcutContext::Compare,
            Self::Edit => ShortcutContext::Edit,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuickFilter {
    All,
    RawOnly,
    EditedOnly,
    MissingCaption,
}

impl QuickFilter {
    const ALL: [QuickFilter; 4] = [
        Self::All,
        Self::RawOnly,
        Self::EditedOnly,
        Self::MissingCaption,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::RawOnly => "RAW",
            Self::EditedOnly => "Edited",
            Self::MissingCaption => "No Caption",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortField {
    Name,
    Date,
    Rating,
    Size,
    Similarity,
}

impl SortField {
    fn label(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Date => "Date",
            Self::Rating => "Rating",
            Self::Size => "Size",
            Self::Similarity => "Similar",
        }
    }

    fn next(self) -> Self {
        match self {
            Self::Name => Self::Date,
            Self::Date => Self::Rating,
            Self::Rating => Self::Size,
            Self::Size => Self::Similarity,
            Self::Similarity => Self::Name,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GridSize {
    Small,
    Medium,
    Large,
}

impl GridSize {
    fn card_width(self) -> f32 {
        match self {
            GridSize::Small => 164.0,
            GridSize::Medium => 216.0,
            GridSize::Large => 286.0,
        }
    }

    fn thumb_height(self) -> f32 {
        match self {
            GridSize::Small => 112.0,
            GridSize::Medium => 148.0,
            GridSize::Large => 196.0,
        }
    }

    fn larger(self) -> Self {
        match self {
            GridSize::Small => GridSize::Medium,
            GridSize::Medium | GridSize::Large => GridSize::Large,
        }
    }

    fn smaller(self) -> Self {
        match self {
            GridSize::Large => GridSize::Medium,
            GridSize::Medium | GridSize::Small => GridSize::Small,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct PhotoContextMenu {
    x: f32,
    y: f32,
    photo_index: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveDrawer {
    None,
    Variables,
    Templates,
    Keywords,
    Rename,
    Export,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InputFieldId {
    Search,
    Headline,
    Description,
    AddKeyword,
    AddPerson,
    Copyright,
    Creator,
    RightsUsageTerms,
    Credit,
    Source,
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
    GpsLat,
    GpsLon,
    NewVarKey,
    NewVarValue,
    NewTemplateName,
    RenameFaceCluster(u64),
    RenamePattern,
    RenameFind,
    RenameReplace,
    RenameStartSeq,
    RenameRecipeName,
    ExportFilenamePattern,
    ExportWatermarkText,
    ExportPresetName,
    NewKeywordCategory,
    NewKeywordTag,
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
    Sharpness,
    Clarity,
    Dehaze,
}

impl SliderParam {
    const ALL: [SliderParam; 14] = [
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
        Self::Sharpness,
        Self::Clarity,
        Self::Dehaze,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Temperature => "Temperature",
            Self::Tint => "Tint",
            Self::Saturation => "Saturation",
            Self::Vibrance => "Vibrance",
            Self::Density => "Density",
            Self::Exposure => "Exposure",
            Self::Contrast => "Contrast",
            Self::Highlights => "Highlights",
            Self::Shadows => "Shadows",
            Self::Whites => "Whites",
            Self::Blacks => "Blacks",
            Self::Sharpness => "Sharpness",
            Self::Clarity => "Clarity",
            Self::Dehaze => "Dehaze",
        }
    }

    fn range(self) -> (f32, f32) {
        match self {
            Self::Exposure => (-5.0, 5.0),
            Self::Sharpness => (0.0, 100.0),
            _ => (-100.0, 100.0),
        }
    }

    fn step(self) -> f32 {
        match self {
            Self::Exposure => 0.1,
            _ => 5.0,
        }
    }

    fn get(self, s: &EditSettings) -> f32 {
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
            Self::Sharpness => s.sharpness,
            Self::Clarity => s.clarity,
            Self::Dehaze => s.dehaze,
        }
    }

    fn set(self, s: &mut EditSettings, value: f32) {
        let (min, max) = self.range();
        let clamped = value.clamp(min, max);
        let rounded = match self {
            Self::Exposure => (clamped * 100.0).round() / 100.0,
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
            Self::Sharpness => s.sharpness = rounded,
            Self::Clarity => s.clarity = rounded,
            Self::Dehaze => s.dehaze = rounded,
        }
    }

    fn format_value(self, value: f32) -> String {
        match self {
            Self::Exposure => {
                if value > 0.005 {
                    format!("+{value:.2}")
                } else if value < -0.005 {
                    format!("{value:.2}")
                } else {
                    "0.00".to_string()
                }
            }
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

    fn track_tint(self) -> Option<(u32, u32)> {
        match self {
            Self::Temperature => Some((0x3b72c4, 0xd49a3a)),
            Self::Tint => Some((0x3ea668, 0xb84aa8)),
            _ => None,
        }
    }
}

#[derive(Clone)]
struct ActiveSliderDrag {
    param: SliderParam,
    bounds: Bounds<Pixels>,
}

struct ThumbnailEntry {
    image: Arc<RenderImage>,
    bgra: Vec<u8>,
    width: u32,
    height: u32,
}

/// Editable form state in the right Metadata Inspector (for single or batch editing).
struct MetadataForm {
    headline: TextFieldBuffer,
    description: TextFieldBuffer,
    add_keyword: TextFieldBuffer,
    add_person: TextFieldBuffer,
    keywords: Vec<String>,
    person_shown: Vec<String>,
    copyright: TextFieldBuffer,
    creator: TextFieldBuffer,
    rights_usage_terms: TextFieldBuffer,
    credit: TextFieldBuffer,
    source: TextFieldBuffer,
    contact_email: TextFieldBuffer,
    contact_phone: TextFieldBuffer,
    contact_website: TextFieldBuffer,
    contact_city: TextFieldBuffer,
    contact_country: TextFieldBuffer,
    loc_created_sublocation: TextFieldBuffer,
    loc_created_city: TextFieldBuffer,
    loc_created_state: TextFieldBuffer,
    loc_created_country: TextFieldBuffer,
    loc_created_country_code: TextFieldBuffer,
    loc_shown_sublocation: TextFieldBuffer,
    loc_shown_city: TextFieldBuffer,
    loc_shown_state: TextFieldBuffer,
    loc_shown_country: TextFieldBuffer,
    loc_shown_country_code: TextFieldBuffer,
    digital_source_type: DigitalSourceType,
    gps_lat: TextFieldBuffer,
    gps_lon: TextFieldBuffer,
    dirty: bool,
}

impl Default for MetadataForm {
    fn default() -> Self {
        Self {
            headline: TextFieldBuffer::single_line(""),
            description: TextFieldBuffer::multi_line(""),
            add_keyword: TextFieldBuffer::single_line(""),
            add_person: TextFieldBuffer::single_line(""),
            keywords: Vec::new(),
            person_shown: Vec::new(),
            copyright: TextFieldBuffer::single_line(""),
            creator: TextFieldBuffer::single_line(""),
            rights_usage_terms: TextFieldBuffer::single_line(""),
            credit: TextFieldBuffer::single_line(""),
            source: TextFieldBuffer::single_line(""),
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
            digital_source_type: DigitalSourceType::None,
            gps_lat: TextFieldBuffer::single_line(""),
            gps_lon: TextFieldBuffer::single_line(""),
            dirty: false,
        }
    }
}

impl MetadataForm {
    fn load_from(&mut self, meta: &PhotoMetadata) {
        self.headline.set_value(meta.headline.clone());
        self.description.set_value(meta.description.clone());
        self.add_keyword.clear();
        self.add_person.clear();
        self.keywords = meta.keywords.clone();
        self.person_shown = meta.person_shown.clone();
        self.copyright.set_value(meta.copyright.clone());
        self.creator.set_value(meta.creators_semicolon());
        self.rights_usage_terms
            .set_value(meta.rights_usage_terms.clone());
        self.credit.set_value(meta.credit.clone());
        self.source.set_value(meta.source.clone());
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
        self.dirty = false;
    }

    fn write_into(&self, target: &mut PhotoMetadata, batch_mode: bool) {
        if !batch_mode || !self.headline.value.trim().is_empty() {
            target.headline = self.headline.value.clone();
        }
        if !batch_mode || !self.description.value.trim().is_empty() {
            target.description = self.description.value.clone();
        }
        if !batch_mode {
            target.keywords = self.keywords.clone();
            target.person_shown = self.person_shown.clone();
        } else {
            for kw in &self.keywords {
                target.add_keyword(kw);
            }
            for person in &self.person_shown {
                target.add_person(person);
            }
        }
        if !batch_mode || !self.copyright.value.trim().is_empty() {
            target.copyright = self.copyright.value.clone();
        }
        if !batch_mode || !self.creator.value.trim().is_empty() {
            target.set_creators_semicolon(&self.creator.value);
        }
        if !batch_mode || !self.rights_usage_terms.value.trim().is_empty() {
            target.rights_usage_terms = self.rights_usage_terms.value.clone();
        }
        if !batch_mode || !self.credit.value.trim().is_empty() {
            target.credit = self.credit.value.clone();
        }
        if !batch_mode || !self.source.value.trim().is_empty() {
            target.source = self.source.value.clone();
        }
        if !batch_mode || !self.contact_email.value.trim().is_empty() {
            target.contact.email = self.contact_email.value.clone();
        }
        if !batch_mode || !self.contact_phone.value.trim().is_empty() {
            target.contact.phone = self.contact_phone.value.clone();
        }
        if !batch_mode || !self.contact_website.value.trim().is_empty() {
            target.contact.website = self.contact_website.value.clone();
        }
        if !batch_mode || !self.contact_city.value.trim().is_empty() {
            target.contact.city = self.contact_city.value.clone();
        }
        if !batch_mode || !self.contact_country.value.trim().is_empty() {
            target.contact.country = self.contact_country.value.clone();
        }
        if !batch_mode || !self.loc_created_sublocation.value.trim().is_empty() {
            target.location_created.sublocation = self.loc_created_sublocation.value.clone();
        }
        if !batch_mode || !self.loc_created_city.value.trim().is_empty() {
            target.location_created.city = self.loc_created_city.value.clone();
        }
        if !batch_mode || !self.loc_created_state.value.trim().is_empty() {
            target.location_created.state = self.loc_created_state.value.clone();
        }
        if !batch_mode || !self.loc_created_country.value.trim().is_empty() {
            target.location_created.country = self.loc_created_country.value.clone();
        }
        if !batch_mode || !self.loc_created_country_code.value.trim().is_empty() {
            target.location_created.country_code = self.loc_created_country_code.value.clone();
        }
        if !batch_mode || !self.loc_shown_sublocation.value.trim().is_empty() {
            target.location_shown.sublocation = self.loc_shown_sublocation.value.clone();
        }
        if !batch_mode || !self.loc_shown_city.value.trim().is_empty() {
            target.location_shown.city = self.loc_shown_city.value.clone();
        }
        if !batch_mode || !self.loc_shown_state.value.trim().is_empty() {
            target.location_shown.state = self.loc_shown_state.value.clone();
        }
        if !batch_mode || !self.loc_shown_country.value.trim().is_empty() {
            target.location_shown.country = self.loc_shown_country.value.clone();
        }
        if !batch_mode || !self.loc_shown_country_code.value.trim().is_empty() {
            target.location_shown.country_code = self.loc_shown_country_code.value.clone();
        }
        if !batch_mode || self.digital_source_type != DigitalSourceType::None {
            target.digital_source_type = self.digital_source_type;
        }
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
        target.has_saved_metadata = true;
    }

    fn to_snapshot_metadata(&self) -> PhotoMetadata {
        let mut m = PhotoMetadata::default();
        self.write_into(&mut m, false);
        m
    }
}

pub struct PhotoApp {
    focus_handle: FocusHandle,
    decoder: Arc<dyn PhotoDecoder>,

    // Layout & navigation
    mode: ViewMode,
    show_sidebar: bool,
    show_inspector: bool,
    show_face_bar: bool,
    show_loupe_hud: bool,
    show_face_boxes: bool,
    show_shortcuts_help: bool,
    auto_advance: bool,
    active_drawer: ActiveDrawer,
    grid_size: GridSize,
    grid_width: Rc<Cell<f32>>,
    loupe_viewport_size: Rc<Cell<(f32, f32)>>,
    favorites: Vec<PathBuf>,
    subfolders: Vec<PathBuf>,

    // Filters & sorting
    filter_color: Option<ColorLabel>,
    filter_min_rating: u8,
    filter_face_cluster: Option<u64>,
    quick_filter: QuickFilter,
    sort_field: SortField,
    sort_ascending: bool,
    search_input: TextFieldBuffer,

    // Folder & photo state
    current_dir: Option<PathBuf>,
    photos: Vec<PhotoEntry>,
    selected_indices: BTreeSet<usize>,
    primary_index: Option<usize>,
    compare_select_index: Option<usize>,
    compare_candidate_index: Option<usize>,
    trash_undo_stack: Vec<TrashBatch>,

    // Caches keyed by path
    thumbnails: HashMap<PathBuf, ThumbnailEntry>,
    failed_thumbnails: HashSet<PathBuf>,
    preview_cache: HashMap<PathBuf, (u32, u32, Arc<RenderImage>)>,
    preview_order: Vec<PathBuf>,
    loupe_load_gen: u64,
    metadata_map: HashMap<PathBuf, PhotoMetadata>,
    technical_map: HashMap<PathBuf, TechnicalMeta>,
    edits: HashMap<PathBuf, EditSettings>,
    copied_edits: Option<EditSettings>,
    edit_undo_stack: HashMap<PathBuf, Vec<EditSettings>>,
    edit_redo_stack: HashMap<PathBuf, Vec<EditSettings>>,
    drag_start_edits: Option<EditSettings>,
    thumb_load_gen: u64,
    thumb_loaded_count: usize,

    // Zoom & pan (shared by Loupe, Compare & Edit viewports)
    zoom_level: f32,
    pan_x: f32,
    pan_y: f32,
    pan_drag_start: Option<(f32, f32, f32, f32)>,

    // Metadata Inspector form + collapsible sections
    active_input: Option<InputFieldId>,
    variable_target_field: InputFieldId,
    form: MetadataForm,
    copied_metadata: Option<PhotoMetadata>,
    expand_contact: bool,
    expand_loc_created: bool,
    expand_loc_shown: bool,

    // Variables & Templates
    custom_vars: BTreeMap<String, String>,
    new_var_key: TextFieldBuffer,
    new_var_value: TextFieldBuffer,
    templates: Vec<MetadataTemplate>,
    new_template_name: TextFieldBuffer,

    // Structured Keyword Tree
    keyword_tree: Vec<KeywordCategory>,
    include_parent_keyword: bool,
    new_kw_cat: TextFieldBuffer,
    new_kw_tag: TextFieldBuffer,

    // Batch Rename state
    rename_recipes: Vec<RenameRecipe>,
    rename_recipe: RenameRecipe,
    rename_pattern_buf: TextFieldBuffer,
    rename_find_buf: TextFieldBuffer,
    rename_replace_buf: TextFieldBuffer,
    rename_start_seq_buf: TextFieldBuffer,
    rename_recipe_name_buf: TextFieldBuffer,

    // Export Studio state
    export_presets: Vec<ExportPreset>,
    export_preset: ExportPreset,
    export_filename_buf: TextFieldBuffer,
    export_watermark_buf: TextFieldBuffer,
    export_preset_name_buf: TextFieldBuffer,

    // Visual Similarity state
    fingerprints: HashMap<PathBuf, VisualFingerprint>,
    similarity_ref: Option<PathBuf>,
    similarity_scores: HashMap<PathBuf, f32>,
    is_analyzing_similarity: bool,
    similarity_done: usize,
    similarity_total: usize,
    similarity_gen: u64,

    // Face recognition state
    face_db: FaceDatabase,
    face_avatars: HashMap<u64, Arc<RenderImage>>,
    face_rename_buf: TextFieldBuffer,
    is_scanning_faces: bool,

    // Scopes (Waveform / Parade / Histogram)
    scope_mode: ScopeMode,
    scope_image: Option<Arc<RenderImage>>,

    // Active editor state
    edit_load_gen: u64,
    editing_path: Option<PathBuf>,
    working: Option<DecodedWorking>,
    is_developing_raw: bool,
    rendered_preview: Option<Arc<RenderImage>>,
    last_edit_ms: f32,
    show_before: bool,

    // Non-destructive Redact Anonymizer state (Edit mode)
    redact_draw_mode: bool,
    redact_style: RedactStyle,
    redact_drag_start: Option<(f32, f32)>,
    redact_drag_current: Option<(f32, f32)>,
    edit_viewport_bounds: Rc<Cell<Bounds<Pixels>>>,

    // Slider drag state
    slider_bounds: HashMap<SliderParam, Rc<Cell<Bounds<Pixels>>>>,
    active_drag: Option<ActiveSliderDrag>,

    // Activity & Status
    context_menu: Option<PhotoContextMenu>,
    activity_text: String,
    status_message: String,
}

impl PhotoApp {
    pub fn new(initial_dir: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);

        let mut slider_bounds = HashMap::new();
        for param in SliderParam::ALL {
            slider_bounds.insert(param, Rc::new(Cell::new(Bounds::default())));
        }

        let rename_recipes = load_rename_recipes();
        let rename_recipe = rename_recipes.first().cloned().unwrap_or_default();
        let export_presets = load_export_presets();
        let export_preset = export_presets.first().cloned().unwrap_or_default();

        let mut app = Self {
            focus_handle,
            decoder: Arc::new(RawlerDecoder::new()),
            mode: ViewMode::Browser,
            show_sidebar: true,
            show_inspector: true,
            show_face_bar: true,
            show_loupe_hud: true,
            show_face_boxes: false,
            show_shortcuts_help: false,
            auto_advance: false,
            active_drawer: ActiveDrawer::None,
            grid_size: GridSize::Medium,
            grid_width: Rc::new(Cell::new(820.0)),
            loupe_viewport_size: Rc::new(Cell::new((960.0, 640.0))),
            favorites: load_favorites(),
            subfolders: Vec::new(),
            filter_color: None,
            filter_min_rating: 0,
            filter_face_cluster: None,
            quick_filter: QuickFilter::All,
            sort_field: SortField::Name,
            sort_ascending: true,
            search_input: TextFieldBuffer::single_line(""),
            current_dir: None,
            photos: Vec::new(),
            selected_indices: BTreeSet::new(),
            primary_index: None,
            compare_select_index: None,
            compare_candidate_index: None,
            trash_undo_stack: Vec::new(),
            thumbnails: HashMap::new(),
            failed_thumbnails: HashSet::new(),
            preview_cache: HashMap::new(),
            preview_order: Vec::new(),
            loupe_load_gen: 0,
            metadata_map: HashMap::new(),
            technical_map: HashMap::new(),
            edits: HashMap::new(),
            copied_edits: None,
            edit_undo_stack: HashMap::new(),
            edit_redo_stack: HashMap::new(),
            drag_start_edits: None,
            thumb_load_gen: 0,
            thumb_loaded_count: 0,
            zoom_level: 1.0,
            pan_x: 0.0,
            pan_y: 0.0,
            pan_drag_start: None,
            active_input: None,
            variable_target_field: InputFieldId::Description,
            form: MetadataForm::default(),
            copied_metadata: None,
            expand_contact: false,
            expand_loc_created: false,
            expand_loc_shown: false,
            custom_vars: load_custom_variables(),
            new_var_key: TextFieldBuffer::single_line(""),
            new_var_value: TextFieldBuffer::single_line(""),
            templates: load_templates(),
            new_template_name: TextFieldBuffer::single_line(""),
            keyword_tree: load_keyword_tree(),
            include_parent_keyword: true,
            new_kw_cat: TextFieldBuffer::single_line(""),
            new_kw_tag: TextFieldBuffer::single_line(""),
            rename_pattern_buf: TextFieldBuffer::single_line(rename_recipe.pattern.clone()),
            rename_find_buf: TextFieldBuffer::single_line(rename_recipe.find.clone()),
            rename_replace_buf: TextFieldBuffer::single_line(rename_recipe.replace.clone()),
            rename_start_seq_buf: TextFieldBuffer::single_line(rename_recipe.start_seq.to_string()),
            rename_recipe_name_buf: TextFieldBuffer::single_line(""),
            rename_recipes,
            rename_recipe,
            export_filename_buf: TextFieldBuffer::single_line(
                export_preset.filename_pattern.clone(),
            ),
            export_watermark_buf: TextFieldBuffer::single_line(
                export_preset.watermark_text.clone(),
            ),
            export_preset_name_buf: TextFieldBuffer::single_line(""),
            export_presets,
            export_preset,
            fingerprints: HashMap::new(),
            similarity_ref: None,
            similarity_scores: HashMap::new(),
            is_analyzing_similarity: false,
            similarity_done: 0,
            similarity_total: 0,
            similarity_gen: 0,
            face_db: FaceDatabase::new(),
            face_avatars: HashMap::new(),
            face_rename_buf: TextFieldBuffer::single_line(""),
            is_scanning_faces: false,
            scope_mode: ScopeMode::Waveform,
            scope_image: None,
            edit_load_gen: 0,
            editing_path: None,
            working: None,
            is_developing_raw: false,
            rendered_preview: None,
            last_edit_ms: 0.0,
            show_before: false,
            redact_draw_mode: false,
            redact_style: RedactStyle::Mosaic,
            redact_drag_start: None,
            redact_drag_current: None,
            edit_viewport_bounds: Rc::new(Cell::new(Bounds::default())),
            slider_bounds,
            active_drag: None,
            context_menu: None,
            activity_text: "Idle".to_string(),
            status_message:
                "Open a folder of RAW/JPEG/JXL photos or click Demo to explore IPTC/XMP, variables & faces."
                    .to_string(),
        };

        if let Some(dir) = initial_dir {
            app.load_directory(dir, window, cx);
        }

        app
    }

    // -------------------------------------------------------------------------
    // Directory scanning, progressive thumbnails + metadata loading
    // -------------------------------------------------------------------------

    fn open_folder_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Select Photo Folder".into()),
        });

        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await
                && let Some(dir) = paths.into_iter().next()
            {
                let _ = this.update_in(cx, |app, window, cx| {
                    app.load_directory(dir, window, cx);
                });
            }
        })
        .detach();
    }

    fn load_demo_samples(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.activity_text = "Generating demo assignment photos...".to_string();
        self.status_message = self.activity_text.clone();
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { ensure_demo_folder() })
                .await;
            let _ = this.update_in(cx, |app, window, cx| match res {
                Ok(dir) => app.load_directory(dir, window, cx),
                Err(err) => {
                    app.activity_text = "Idle".to_string();
                    app.status_message = format!("Failed to generate demo photos: {err}");
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn load_directory(&mut self, dir: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        for (_, thumb) in self.thumbnails.drain() {
            let _ = window.drop_image(thumb.image);
        }
        for (_, (_, _, prev)) in self.preview_cache.drain() {
            let _ = window.drop_image(prev);
        }
        self.preview_order.clear();
        for (_, av) in self.face_avatars.drain() {
            let _ = window.drop_image(av);
        }
        if let Some(prev) = self.rendered_preview.take() {
            let _ = window.drop_image(prev);
        }
        if let Some(prev) = self.scope_image.take() {
            let _ = window.drop_image(prev);
        }

        self.thumb_load_gen += 1;
        let generation = self.thumb_load_gen;
        self.loupe_load_gen += 1;
        self.thumb_loaded_count = 0;
        self.failed_thumbnails.clear();
        self.metadata_map.clear();
        self.technical_map.clear();
        self.edits.clear();
        self.edit_undo_stack.clear();
        self.edit_redo_stack.clear();
        self.trash_undo_stack.clear();
        self.fingerprints.clear();
        self.similarity_ref = None;
        self.similarity_scores.clear();
        self.is_analyzing_similarity = false;
        self.similarity_done = 0;
        self.similarity_total = 0;
        self.similarity_gen += 1;
        self.redact_draw_mode = false;
        self.redact_drag_start = None;
        self.redact_drag_current = None;
        self.selected_indices.clear();
        self.primary_index = None;
        self.compare_select_index = None;
        self.compare_candidate_index = None;
        self.filter_face_cluster = None;
        self.quick_filter = QuickFilter::All;
        self.working = None;
        self.editing_path = None;
        self.mode = ViewMode::Browser;
        self.active_input = None;
        self.context_menu = None;
        self.reset_zoom_pan();

        self.subfolders = list_subdirectories(&dir);
        self.face_db = FaceDatabase::load(&dir).unwrap_or_else(FaceDatabase::new);

        match scan_directory(&dir) {
            Ok(entries) => {
                let raw_count = entries.iter().filter(|e| e.is_raw).count();
                if !entries.is_empty() {
                    self.selected_indices.insert(0);
                    self.primary_index = Some(0);
                }
                self.activity_text = format!("Loading {} photos...", entries.len());
                self.status_message = format!(
                    "Loaded {} photos ({} RAW) in {}",
                    entries.len(),
                    raw_count,
                    dir.display()
                );
                self.current_dir = Some(dir.clone());
                self.photos = entries;
                self.sync_form_from_selection();
                cx.notify();

                self.spawn_thumbnail_and_metadata_loader(generation, window, cx);
                if !self.face_db.clusters.is_empty() {
                    self.spawn_face_avatar_loader(dir, window, cx);
                }
            }
            Err(err) => {
                self.activity_text = "Idle".to_string();
                self.status_message = format!("Error scanning folder: {err}");
                cx.notify();
            }
        }
    }

    fn spawn_thumbnail_and_metadata_loader(
        &self,
        generation: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let paths: Vec<PathBuf> = self.photos.iter().map(|p| p.path.clone()).collect();
        if paths.is_empty() {
            return;
        }
        let decoder = self.decoder.clone();

        cx.spawn_in(window, async move |this, cx| {
            for chunk in paths.chunks(4) {
                let chunk_paths = chunk.to_vec();
                let dec = decoder.clone();
                let batch = cx
                    .background_executor()
                    .spawn(async move {
                        use rayon::prelude::*;
                        chunk_paths
                            .into_par_iter()
                            .map(|path| {
                                let bundle = read_metadata(&path);
                                let thumb = dec.load_thumbnail(&path, THUMB_MAX_EDGE).ok();
                                (path, bundle, thumb)
                            })
                            .collect::<Vec<_>>()
                    })
                    .await;

                let keep_going = this
                    .update_in(cx, |app, window, cx| {
                        if app.thumb_load_gen != generation {
                            return false;
                        }
                        let primary_path = app
                            .primary_index
                            .and_then(|i| app.photos.get(i))
                            .map(|e| e.path.clone());
                        let mut primary_updated = false;

                        for (path, bundle, thumb_opt) in batch {
                            if primary_path.as_ref() == Some(&path) {
                                primary_updated = true;
                            }
                            app.metadata_map.insert(path.clone(), bundle.metadata);
                            app.technical_map.insert(path.clone(), bundle.technical);
                            if let Some(ed) = bundle.edits {
                                app.edits.insert(path.clone(), ed);
                            }
                            app.thumb_loaded_count += 1;
                            if let Some(thumb) = thumb_opt
                                && let Some(render_img) = bgra8_to_render_image(
                                    thumb.width,
                                    thumb.height,
                                    thumb.bgra.clone(),
                                )
                            {
                                let fp = VisualFingerprint::from_bgra8(
                                    &thumb.bgra,
                                    thumb.width,
                                    thumb.height,
                                );
                                app.fingerprints.insert(path.clone(), fp);
                                app.thumbnails.insert(
                                    path,
                                    ThumbnailEntry {
                                        image: Arc::new(render_img),
                                        bgra: thumb.bgra,
                                        width: thumb.width,
                                        height: thumb.height,
                                    },
                                );
                            } else {
                                app.failed_thumbnails.insert(path);
                            }
                        }

                        if primary_updated && !app.form.dirty {
                            app.sync_form_from_selection();
                            app.refresh_scope_from_selection(window);
                        }

                        if app.thumb_loaded_count >= app.photos.len() {
                            app.activity_text = "Idle".to_string();
                        } else {
                            app.activity_text = format!(
                                "Indexing {}/{}...",
                                app.thumb_loaded_count,
                                app.photos.len()
                            );
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);

                if !keep_going {
                    break;
                }
            }
        })
        .detach();
    }

    // -------------------------------------------------------------------------
    // Filtering, sorting & selection
    // -------------------------------------------------------------------------

    fn visible_indices(&self) -> Vec<usize> {
        let face_filter_photos: Option<HashSet<String>> = self
            .filter_face_cluster
            .map(|cid| self.face_db.photos_for_cluster(cid));
        let query = self.search_input.value.trim();

        let mut list: Vec<usize> = self
            .photos
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                let meta = self.metadata_map.get(&entry.path);
                if let Some(color) = self.filter_color {
                    let item_color = meta.map(|m| m.color_label).unwrap_or(ColorLabel::None);
                    if item_color != color {
                        return false;
                    }
                }
                if self.filter_min_rating > 0 {
                    let rating = meta.map(|m| m.rating).unwrap_or(0);
                    if rating < self.filter_min_rating {
                        return false;
                    }
                }
                if let Some(ref allowed) = face_filter_photos
                    && !allowed.contains(&entry.file_name)
                {
                    return false;
                }
                match self.quick_filter {
                    QuickFilter::All => {}
                    QuickFilter::RawOnly => {
                        if !entry.is_raw {
                            return false;
                        }
                    }
                    QuickFilter::EditedOnly => {
                        let edited = self
                            .edits
                            .get(&entry.path)
                            .map(|e| !e.is_identity())
                            .unwrap_or(false);
                        if !edited {
                            return false;
                        }
                    }
                    QuickFilter::MissingCaption => {
                        let has_caption = meta
                            .map(|m| {
                                !m.headline.trim().is_empty() || !m.description.trim().is_empty()
                            })
                            .unwrap_or(false);
                        if has_caption {
                            return false;
                        }
                    }
                }
                if !query.is_empty() {
                    let default_meta = PhotoMetadata::default();
                    let m = meta.unwrap_or(&default_meta);
                    if !m.matches_search(&entry.file_name, query) {
                        return false;
                    }
                }
                true
            })
            .map(|(idx, _)| idx)
            .collect();

        list.sort_by(|&a, &b| {
            let ea = &self.photos[a];
            let eb = &self.photos[b];
            let ord = match self.sort_field {
                SortField::Name => ea
                    .file_name
                    .to_lowercase()
                    .cmp(&eb.file_name.to_lowercase()),
                SortField::Size => ea.file_size_bytes.cmp(&eb.file_size_bytes),
                SortField::Rating => {
                    let ra = self.metadata_map.get(&ea.path).map(|m| m.rating).unwrap_or(0);
                    let rb = self.metadata_map.get(&eb.path).map(|m| m.rating).unwrap_or(0);
                    ra.cmp(&rb)
                }
                SortField::Date => {
                    let da = self
                        .technical_map
                        .get(&ea.path)
                        .and_then(|t| t.captured.as_deref().or(t.modified.as_deref()))
                        .unwrap_or("");
                    let db = self
                        .technical_map
                        .get(&eb.path)
                        .and_then(|t| t.captured.as_deref().or(t.modified.as_deref()))
                        .unwrap_or("");
                    da.cmp(db)
                }
                SortField::Similarity => {
                    // Highest similarity first when ascending (default "most similar first")
                    let sa = self
                        .similarity_scores
                        .get(&ea.path)
                        .copied()
                        .unwrap_or(-1.0);
                    let sb = self
                        .similarity_scores
                        .get(&eb.path)
                        .copied()
                        .unwrap_or(-1.0);
                    sb.total_cmp(&sa)
                }
            };
            if self.sort_ascending {
                ord
            } else {
                ord.reverse()
            }
        });

        list
    }

    fn select_photo(
        &mut self,
        idx: usize,
        cmd_toggle: bool,
        shift_range: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if shift_range
            && let Some(anchor) = self.primary_index
        {
            let visible = self.visible_indices();
            if let (Some(p0), Some(p1)) = (
                visible.iter().position(|&v| v == anchor),
                visible.iter().position(|&v| v == idx),
            ) {
                let (lo, hi) = if p0 <= p1 { (p0, p1) } else { (p1, p0) };
                for &v in &visible[lo..=hi] {
                    self.selected_indices.insert(v);
                }
                self.primary_index = Some(idx);
            }
        } else if cmd_toggle {
            if self.selected_indices.contains(&idx) && self.selected_indices.len() > 1 {
                self.selected_indices.remove(&idx);
                if self.primary_index == Some(idx) {
                    self.primary_index = self.selected_indices.iter().next().copied();
                }
            } else {
                self.selected_indices.insert(idx);
                self.primary_index = Some(idx);
            }
        } else {
            self.selected_indices.clear();
            self.selected_indices.insert(idx);
            self.primary_index = Some(idx);
        }

        self.sync_form_from_selection();
        self.refresh_scope_from_selection(window);
        cx.notify();
    }

    fn select_all_visible(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let visible = self.visible_indices();
        self.selected_indices = visible.iter().copied().collect();
        if self.primary_index.is_none() {
            self.primary_index = visible.first().copied();
        }
        self.sync_form_from_selection();
        self.refresh_scope_from_selection(window);
        cx.notify();
    }

    fn grid_columns(&self) -> usize {
        let available = (self.grid_width.get() - 24.0).max(self.grid_size.card_width());
        let step = self.grid_size.card_width() + 12.0;
        ((available + 12.0) / step).floor().max(1.0) as usize
    }

    fn deselect_others(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.primary_index {
            self.selected_indices.clear();
            self.selected_indices.insert(p);
            self.sync_form_from_selection();
            self.refresh_scope_from_selection(window);
            self.status_message = "Selection narrowed to primary photo".to_string();
            cx.notify();
        }
    }

    fn select_relative(
        &mut self,
        delta: isize,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let visible = self.visible_indices();
        if visible.is_empty() {
            return;
        }

        // In Compare mode, Left/Right cycles the right-hand Candidate photo while keeping Select pinned
        if self.mode == ViewMode::Compare {
            let cur_cand = self
                .compare_candidate_index
                .and_then(|sel| visible.iter().position(|&idx| idx == sel))
                .unwrap_or(0);
            let next_pos =
                (cur_cand as isize + delta).clamp(0, (visible.len() - 1) as isize) as usize;
            let next_idx = visible[next_pos];
            self.compare_candidate_index = Some(next_idx);
            self.primary_index = Some(next_idx);
            self.selected_indices.clear();
            self.selected_indices.insert(next_idx);
            self.sync_form_from_selection();
            self.ensure_loupe_and_neighbors_loaded(next_idx, window, cx);
            self.refresh_scope_from_selection(window);
            cx.notify();
            return;
        }

        let current_pos = self
            .primary_index
            .and_then(|sel| visible.iter().position(|&idx| idx == sel))
            .unwrap_or(0);
        let next_pos =
            (current_pos as isize + delta).clamp(0, (visible.len() - 1) as isize) as usize;
        let next_idx = visible[next_pos];

        if extend && self.mode == ViewMode::Browser {
            self.selected_indices.insert(next_idx);
        } else {
            self.selected_indices.clear();
            self.selected_indices.insert(next_idx);
        }
        self.primary_index = Some(next_idx);
        self.sync_form_from_selection();

        match self.mode {
            ViewMode::Edit => {
                self.persist_current_edits_to_xmp();
                self.open_in_editor(next_idx, window, cx);
            }
            ViewMode::Loupe => {
                self.show_before = false;
                self.reset_zoom_pan();
                self.ensure_loupe_and_neighbors_loaded(next_idx, window, cx);
                self.refresh_scope_from_selection(window);
                cx.notify();
            }
            ViewMode::Browser | ViewMode::Compare => {
                self.refresh_scope_from_selection(window);
                cx.notify();
            }
        }
    }

    fn select_edge(&mut self, to_end: bool, window: &mut Window, cx: &mut Context<Self>) {
        let visible = self.visible_indices();
        let target = if to_end {
            visible.last().copied()
        } else {
            visible.first().copied()
        };
        let Some(idx) = target else {
            return;
        };
        self.selected_indices.clear();
        self.selected_indices.insert(idx);
        self.primary_index = Some(idx);
        self.sync_form_from_selection();
        match self.mode {
            ViewMode::Edit => {
                self.persist_current_edits_to_xmp();
                self.open_in_editor(idx, window, cx);
            }
            ViewMode::Loupe => {
                self.reset_zoom_pan();
                self.ensure_loupe_and_neighbors_loaded(idx, window, cx);
                self.refresh_scope_from_selection(window);
                cx.notify();
            }
            ViewMode::Compare => {
                self.compare_candidate_index = Some(idx);
                self.ensure_loupe_and_neighbors_loaded(idx, window, cx);
                self.refresh_scope_from_selection(window);
                cx.notify();
            }
            ViewMode::Browser => {
                self.refresh_scope_from_selection(window);
                cx.notify();
            }
        }
    }

    // -------------------------------------------------------------------------
    // Loupe, Compare, Zoom/Pan & High-Res Preview Prefetching
    // -------------------------------------------------------------------------

    fn reset_zoom_pan(&mut self) {
        self.zoom_level = 1.0;
        self.pan_x = 0.0;
        self.pan_y = 0.0;
        self.pan_drag_start = None;
    }

    fn toggle_zoom(&mut self, cx: &mut Context<Self>) {
        if self.zoom_level > 1.05 {
            self.reset_zoom_pan();
            self.status_message = "Zoom: Fit".to_string();
        } else {
            self.zoom_level = 2.0;
            self.pan_x = 0.0;
            self.pan_y = 0.0;
            self.status_message = "Zoom: 100% (drag to pan, Z or Esc to fit)".to_string();
        }
        cx.notify();
    }

    fn adjust_zoom(&mut self, delta: f32, cx: &mut Context<Self>) {
        let next = (self.zoom_level + delta).clamp(1.0, 4.0);
        if (next - 1.0).abs() < 0.05 {
            self.reset_zoom_pan();
            self.status_message = "Zoom: Fit".to_string();
        } else {
            self.zoom_level = next;
            self.status_message = format!("Zoom: {:.0}%", self.zoom_level * 100.0);
        }
        cx.notify();
    }

    fn open_in_loupe(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.photos.len() {
            return;
        }
        if self.mode == ViewMode::Edit {
            self.persist_current_edits_to_xmp();
        }
        self.selected_indices.clear();
        self.selected_indices.insert(index);
        self.primary_index = Some(index);
        self.mode = ViewMode::Loupe;
        self.show_before = false;
        self.active_input = None;
        self.context_menu = None;
        self.reset_zoom_pan();
        self.sync_form_from_selection();
        self.refresh_scope_from_selection(window);
        self.ensure_loupe_and_neighbors_loaded(index, window, cx);
        cx.notify();
    }

    fn open_in_compare(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let visible = self.visible_indices();
        if visible.len() < 2 {
            self.status_message = "Need at least 2 visible photos for Compare mode.".to_string();
            cx.notify();
            return;
        }
        if self.mode == ViewMode::Edit {
            self.persist_current_edits_to_xmp();
        }
        let selected_vec: Vec<usize> = visible
            .iter()
            .copied()
            .filter(|i| self.selected_indices.contains(i))
            .collect();
        let (sel_idx, cand_idx) = if selected_vec.len() >= 2 {
            (selected_vec[0], selected_vec[1])
        } else {
            let p = self.primary_index.unwrap_or(visible[0]);
            let pos = visible.iter().position(|&v| v == p).unwrap_or(0);
            let next_pos = if pos + 1 < visible.len() {
                pos + 1
            } else {
                pos.saturating_sub(1)
            };
            (visible[pos], visible[next_pos])
        };

        self.compare_select_index = Some(sel_idx);
        self.compare_candidate_index = Some(cand_idx);
        self.primary_index = Some(cand_idx);
        self.mode = ViewMode::Compare;
        self.active_input = None;
        self.context_menu = None;
        self.reset_zoom_pan();
        self.sync_form_from_selection();
        self.ensure_preview_loaded(sel_idx, false, window, cx);
        self.ensure_loupe_and_neighbors_loaded(cand_idx, window, cx);
        self.status_message =
            "Compare mode: ←/→ browse Candidate, Tab promotes Candidate to Select".to_string();
        cx.notify();
    }

    fn swap_compare_candidate(&mut self, cx: &mut Context<Self>) {
        if let (Some(sel), Some(cand)) = (self.compare_select_index, self.compare_candidate_index) {
            self.compare_select_index = Some(cand);
            self.compare_candidate_index = Some(sel);
            self.primary_index = Some(sel);
            self.sync_form_from_selection();
            self.status_message = "Swapped Select and Candidate photos".to_string();
            cx.notify();
        }
    }

    fn invalidate_preview_cache(&mut self, path: &PathBuf, window: &mut Window) {
        if let Some((_, _, old)) = self.preview_cache.remove(path) {
            let _ = window.drop_image(old);
        }
        self.preview_order.retain(|p| p != path);
    }

    fn ensure_loupe_and_neighbors_loaded(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.loupe_load_gen += 1;
        let visible = self.visible_indices();
        self.ensure_preview_loaded(index, true, window, cx);
        if let Some(pos) = visible.iter().position(|&v| v == index) {
            if pos + 1 < visible.len() {
                self.ensure_preview_loaded(visible[pos + 1], false, window, cx);
            }
            if pos > 0 {
                self.ensure_preview_loaded(visible[pos - 1], false, window, cx);
            }
        }
    }

    fn ensure_preview_loaded(
        &mut self,
        index: usize,
        update_scope: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = self.photos.get(index) else {
            return;
        };
        let path = entry.path.clone();
        if self.preview_cache.contains_key(&path) && !self.show_before {
            return;
        }
        let decoder = self.decoder.clone();
        let settings = if self.show_before && self.primary_index == Some(index) {
            EditSettings::default()
        } else {
            self.edits.get(&path).cloned().unwrap_or_default()
        };
        let generation = self.loupe_load_gen;
        let is_before = self.show_before;

        cx.spawn_in(window, async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let decoded = decoder.load_fast_preview(&path, 1920)?;
                    let (w, h, bgra) = decoded.linear.render_bgra8_rotated(&settings);
                    Ok::<(PathBuf, u32, u32, Vec<u8>), anyhow::Error>((path, w, h, bgra))
                })
                .await;

            if let Ok((p, w, h, bgra)) = res {
                let _ = this.update_in(cx, |app, window, cx| {
                    if app.loupe_load_gen != generation {
                        return;
                    }
                    if update_scope {
                        app.update_scope_image(&bgra, w, h, window);
                    }
                    if let Some(render_img) = bgra8_to_render_image(w, h, bgra) {
                        let arc = Arc::new(render_img);
                        if !is_before {
                            if let Some((_, _, old)) = app.preview_cache.insert(p.clone(), (w, h, arc))
                            {
                                let _ = window.drop_image(old);
                            }
                            app.preview_order.retain(|x| x != &p);
                            app.preview_order.push(p);
                            while app.preview_order.len() > 16 {
                                let evict = app.preview_order.remove(0);
                                if let Some((_, _, old)) = app.preview_cache.remove(&evict) {
                                    let _ = window.drop_image(old);
                                }
                            }
                        } else if let Some(old) = app.rendered_preview.replace(arc) {
                            let _ = window.drop_image(old);
                        }
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    fn sync_form_from_selection(&mut self) {
        let Some(idx) = self.primary_index else {
            self.form = MetadataForm::default();
            return;
        };
        if let Some(entry) = self.photos.get(idx) {
            let meta = self
                .metadata_map
                .get(&entry.path)
                .cloned()
                .unwrap_or_default();
            self.form.load_from(&meta);
        }
    }

    fn refresh_scope_from_selection(&mut self, window: &mut Window) {
        let Some(idx) = self.primary_index else {
            return;
        };
        let Some(entry) = self.photos.get(idx) else {
            return;
        };
        let scope_bgra = self.thumbnails.get(&entry.path).map(|thumb| {
            render_scope_bgra8(
                &thumb.bgra,
                thumb.width,
                thumb.height,
                self.scope_mode,
                200,
                112,
            )
        });
        if let Some(bgra) = scope_bgra
            && let Some(img) = bgra8_to_render_image(200, 112, bgra)
            && let Some(old) = self.scope_image.replace(Arc::new(img))
        {
            let _ = window.drop_image(old);
        }
    }

    fn update_scope_image(&mut self, bgra: &[u8], w: u32, h: u32, window: &mut Window) {
        let scope_bgra = render_scope_bgra8(bgra, w, h, self.scope_mode, 200, 112);
        if let Some(img) = bgra8_to_render_image(200, 112, scope_bgra)
            && let Some(old) = self.scope_image.replace(Arc::new(img))
        {
            let _ = window.drop_image(old);
        }
    }

    // -------------------------------------------------------------------------
    // Batch Metadata, Ratings, Labels, Variables & Templates
    // -------------------------------------------------------------------------

    fn set_rating_for_selection(
        &mut self,
        rating: u8,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let targets: Vec<usize> = self.selected_indices.iter().copied().collect();
        if targets.is_empty() {
            return;
        }
        let single_target = targets.len() == 1;
        let mut saved = 0usize;
        for idx in targets {
            if let Some(entry) = self.photos.get(idx) {
                let path = entry.path.clone();
                let meta = self.metadata_map.entry(path.clone()).or_default();
                meta.rating = if rating == 0 || meta.rating == rating {
                    0
                } else {
                    rating.min(5)
                };
                meta.has_saved_metadata = true;
                let meta_clone = meta.clone();
                let ed = self.edits.get(&path).cloned();
                if write_metadata(&path, &meta_clone, ed.as_ref()).is_ok() {
                    saved += 1;
                }
            }
        }
        self.status_message = format!("Updated star rating on {saved} photo(s) (saved to IPTC/XMP)");
        if self.auto_advance && single_target {
            self.select_relative(1, false, window, cx);
        } else {
            cx.notify();
        }
    }

    fn set_color_for_selection(
        &mut self,
        color: ColorLabel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let targets: Vec<usize> = self.selected_indices.iter().copied().collect();
        if targets.is_empty() {
            return;
        }
        let single_target = targets.len() == 1;
        let mut saved = 0usize;
        for idx in targets {
            if let Some(entry) = self.photos.get(idx) {
                let path = entry.path.clone();
                let meta = self.metadata_map.entry(path.clone()).or_default();
                meta.color_label = if color == ColorLabel::None || meta.color_label == color {
                    ColorLabel::None
                } else {
                    color
                };
                meta.has_saved_metadata = true;
                let meta_clone = meta.clone();
                let ed = self.edits.get(&path).cloned();
                if write_metadata(&path, &meta_clone, ed.as_ref()).is_ok() {
                    saved += 1;
                }
            }
        }
        self.status_message = format!(
            "Set color label '{}' on {saved} photo(s) (saved to XMP)",
            color.display_name()
        );
        if self.auto_advance && single_target {
            self.select_relative(1, false, window, cx);
        } else {
            cx.notify();
        }
    }

    // -------------------------------------------------------------------------
    // Safe Reversible Trash (X / Backspace) & Undo (Cmd/Ctrl + Z)
    // -------------------------------------------------------------------------

    fn trash_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut targets: Vec<usize> = self.selected_indices.iter().copied().collect();
        if targets.is_empty() {
            if let Some(p) = self.primary_index {
                targets.push(p);
            } else {
                return;
            }
        }
        targets.sort_unstable();
        targets.dedup();

        // Remember where in the visible order we were so culling advances seamlessly
        let visible_before = self.visible_indices();
        let next_pos_hint = self
            .primary_index
            .and_then(|p| visible_before.iter().position(|&v| v == p))
            .unwrap_or(0);

        let mut trashed_items = Vec::new();
        let mut removed_paths = HashSet::new();

        for &idx in &targets {
            if let Some(entry) = self.photos.get(idx) {
                let meta = self.metadata_map.get(&entry.path).cloned();
                let tech = self.technical_map.get(&entry.path).cloned();
                let ed = self.edits.get(&entry.path).cloned();
                match move_photo_to_trash(entry, meta, tech, ed) {
                    Ok(item) => {
                        removed_paths.insert(entry.path.clone());
                        trashed_items.push(item);
                    }
                    Err(err) => {
                        self.status_message = format!("Trash error on {}: {err}", entry.file_name);
                    }
                }
            }
        }

        if trashed_items.is_empty() {
            cx.notify();
            return;
        }

        for p in &removed_paths {
            if let Some(t) = self.thumbnails.remove(p) {
                let _ = window.drop_image(t.image);
            }
            self.invalidate_preview_cache(p, window);
            self.metadata_map.remove(p);
            self.technical_map.remove(p);
            self.edits.remove(p);
            if self.editing_path.as_ref() == Some(p) {
                self.editing_path = None;
                self.working = None;
            }
        }

        self.photos.retain(|e| !removed_paths.contains(&e.path));
        let count = trashed_items.len();
        self.trash_undo_stack.push(TrashBatch {
            items: trashed_items,
        });

        self.selected_indices.clear();
        let visible_after = self.visible_indices();
        if visible_after.is_empty() {
            self.primary_index = None;
            self.compare_select_index = None;
            self.compare_candidate_index = None;
            if self.mode != ViewMode::Browser {
                self.mode = ViewMode::Browser;
            }
        } else {
            let next_idx = visible_after[next_pos_hint.min(visible_after.len() - 1)];
            self.selected_indices.insert(next_idx);
            self.primary_index = Some(next_idx);
            match self.mode {
                ViewMode::Loupe => {
                    self.reset_zoom_pan();
                    self.ensure_loupe_and_neighbors_loaded(next_idx, window, cx);
                }
                ViewMode::Edit => {
                    self.open_in_editor(next_idx, window, cx);
                }
                ViewMode::Compare => {
                    if visible_after.len() < 2 {
                        self.mode = ViewMode::Loupe;
                        self.ensure_loupe_and_neighbors_loaded(next_idx, window, cx);
                    } else {
                        self.compare_select_index = Some(visible_after[0]);
                        self.compare_candidate_index = Some(visible_after[1.min(visible_after.len() - 1)]);
                    }
                }
                ViewMode::Browser => {}
            }
        }

        self.sync_form_from_selection();
        self.refresh_scope_from_selection(window);
        self.status_message = format!("Moved {count} photo(s) to .apa_trash — Cmd/Ctrl+Z to undo");
        cx.notify();
    }

    fn undo_trash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(batch) = self.trash_undo_stack.pop() else {
            self.status_message = "Nothing to undo".to_string();
            cx.notify();
            return;
        };

        let mut restored_paths = Vec::new();
        for item in batch.items {
            if restore_trashed_photo(&item).is_ok() {
                let p = item.entry.path.clone();
                if let Some(m) = item.metadata {
                    self.metadata_map.insert(p.clone(), m);
                }
                if let Some(t) = item.technical {
                    self.technical_map.insert(p.clone(), t);
                }
                if let Some(e) = item.edits {
                    self.edits.insert(p.clone(), e);
                }
                self.photos.push(item.entry);
                restored_paths.push(p);
            }
        }

        if restored_paths.is_empty() {
            self.status_message = "Failed to restore trashed photo(s)".to_string();
            cx.notify();
            return;
        }

        self.photos
            .sort_by(|a, b| a.file_name.to_lowercase().cmp(&b.file_name.to_lowercase()));
        self.selected_indices.clear();
        let mut first_restored = None;
        for (i, e) in self.photos.iter().enumerate() {
            if restored_paths.contains(&e.path) {
                self.selected_indices.insert(i);
                if first_restored.is_none() {
                    first_restored = Some(i);
                }
            }
        }
        self.primary_index = first_restored;
        self.sync_form_from_selection();

        // Reload thumbnails for restored photos in background
        let decoder = self.decoder.clone();
        let reload_paths = restored_paths.clone();
        cx.spawn_in(window, async move |this, cx| {
            let loaded = cx
                .background_executor()
                .spawn(async move {
                    reload_paths
                        .into_iter()
                        .filter_map(|p| {
                            let thumb = decoder.load_thumbnail(&p, THUMB_MAX_EDGE).ok()?;
                            Some((p, thumb))
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            let _ = this.update_in(cx, |app, window, cx| {
                for (p, thumb) in loaded {
                    if let Some(img) =
                        bgra8_to_render_image(thumb.width, thumb.height, thumb.bgra.clone())
                    {
                        app.thumbnails.insert(
                            p,
                            ThumbnailEntry {
                                image: Arc::new(img),
                                bgra: thumb.bgra,
                                width: thumb.width,
                                height: thumb.height,
                            },
                        );
                    }
                }
                app.refresh_scope_from_selection(window);
                cx.notify();
            });
        })
        .detach();

        if self.mode == ViewMode::Loupe
            && let Some(idx) = self.primary_index
        {
            self.ensure_loupe_and_neighbors_loaded(idx, window, cx);
        }

        self.status_message = format!("Restored {} photo(s) from Trash", restored_paths.len());
        cx.notify();
    }

    fn apply_form_to_selection(&mut self, expand_vars: bool, cx: &mut Context<Self>) {
        let targets: Vec<usize> = self.selected_indices.iter().copied().collect();
        if targets.is_empty() {
            return;
        }
        let batch_mode = targets.len() > 1;
        let mut ok_count = 0usize;
        let mut last_note = String::new();

        for (seq, idx) in targets.iter().enumerate() {
            let Some(entry) = self.photos.get(*idx) else {
                continue;
            };
            let path = entry.path.clone();
            let tech = self.technical_map.get(&path).cloned().unwrap_or_default();
            let meta = self.metadata_map.entry(path.clone()).or_default();
            self.form.write_into(meta, batch_mode);
            if expand_vars {
                resolve_metadata_in_place(meta, &path, &tech, &self.custom_vars, seq + 1);
            }
            let meta_clone = meta.clone();
            let ed = self.edits.get(&path).cloned();
            match write_metadata(&path, &meta_clone, ed.as_ref()) {
                Ok(note) => {
                    ok_count += 1;
                    last_note = note;
                }
                Err(err) => {
                    self.status_message = format!("Write error on {}: {err}", entry.file_name);
                }
            }
        }

        self.form.dirty = false;
        self.sync_form_from_selection();
        self.status_message = if ok_count == 1 {
            format!("Saved metadata: {last_note}")
        } else {
            format!(
                "Batch-saved IPTC/XMP metadata to {ok_count} photo(s){}",
                if expand_vars { " (variables expanded)" } else { "" }
            )
        };
        cx.notify();
    }

    fn apply_template_to_selection(&mut self, tpl_idx: usize, cx: &mut Context<Self>) {
        let Some(tpl) = self.templates.get(tpl_idx).cloned() else {
            return;
        };
        let targets: Vec<usize> = self.selected_indices.iter().copied().collect();
        if targets.is_empty() {
            self.status_message = "Select at least one photo to apply a template.".to_string();
            cx.notify();
            return;
        }
        let mut ok_count = 0usize;
        for (seq, idx) in targets.iter().enumerate() {
            let Some(entry) = self.photos.get(*idx) else {
                continue;
            };
            let path = entry.path.clone();
            let tech = self.technical_map.get(&path).cloned().unwrap_or_default();
            let meta = self.metadata_map.entry(path.clone()).or_default();
            tpl.apply_to(meta, &path, &tech, &self.custom_vars, seq + 1);
            let meta_clone = meta.clone();
            let ed = self.edits.get(&path).cloned();
            if write_metadata(&path, &meta_clone, ed.as_ref()).is_ok() {
                ok_count += 1;
            }
        }
        self.sync_form_from_selection();
        self.status_message = format!(
            "Applied template '{}' to {ok_count} photo(s) with variables resolved",
            tpl.name
        );
        cx.notify();
    }

    fn insert_variable_token(&mut self, token: &str, cx: &mut Context<Self>) {
        let target = self.variable_target_field;
        if let Some(buf) = self.input_buffer_mut(target) {
            buf.insert_str(token);
            if Self::is_metadata_form_field(target) {
                self.form.dirty = true;
            } else if target == InputFieldId::RenamePattern {
                self.sync_rename_recipe_from_inputs();
            } else if matches!(
                target,
                InputFieldId::ExportFilenamePattern | InputFieldId::ExportWatermarkText
            ) {
                self.sync_export_preset_from_inputs();
            }
            self.active_input = Some(target);
            self.status_message = format!("Inserted {token}");
            cx.notify();
        }
    }

    // -------------------------------------------------------------------------
    // Face Recognition & Left-to-Right Person Shown Tagging
    // -------------------------------------------------------------------------

    fn scan_faces_in_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dir) = self.current_dir.clone() else {
            return;
        };
        if self.photos.is_empty() || self.is_scanning_faces {
            return;
        }

        self.is_scanning_faces = true;
        self.activity_text = format!("Scanning faces across {} photos...", self.photos.len());
        self.status_message = self.activity_text.clone();
        cx.notify();

        let entries: Vec<(PathBuf, String)> = self
            .photos
            .iter()
            .map(|p| (p.path.clone(), p.file_name.clone()))
            .collect();
        let decoder = self.decoder.clone();
        let prev_db = self.face_db.clone();

        cx.spawn_in(window, async move |this, cx| {
            let db = cx
                .background_executor()
                .spawn(async move {
                    use rayon::prelude::*;
                    let candidates: Vec<_> = entries
                        .into_par_iter()
                        .flat_map(|(path, name)| {
                            let Ok(img) = decoder.load_preview_dynamic(&path, 640) else {
                                return Vec::new();
                            };
                            detect_faces_in_image(&img)
                                .into_iter()
                                .map(|(bbox, conf, emb)| (name.clone(), bbox, conf, emb))
                                .collect::<Vec<_>>()
                        })
                        .collect();

                    let db = FaceDatabase::build_from_candidates(candidates, 0.84, Some(&prev_db));
                    let _ = db.save(&dir);
                    db
                })
                .await;

            let _ = this.update_in(cx, |app, window, cx| {
                app.is_scanning_faces = false;
                app.activity_text = "Idle".to_string();
                let face_count = db.detections.len();
                let cluster_count = db.clusters.len();
                app.face_db = db;
                app.status_message = format!(
                    "Face scan complete: {face_count} face(s) grouped into {cluster_count} cluster(s)"
                );
                if let Some(d) = app.current_dir.clone() {
                    app.spawn_face_avatar_loader(d, window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn spawn_face_avatar_loader(&self, dir: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let jobs: Vec<(u64, PathBuf, crate::faces::FaceBox)> = self
            .face_db
            .clusters
            .iter()
            .filter(|c| !c.ignored)
            .filter_map(|c| {
                let rep = self.face_db.representative_detection(c.id)?;
                Some((c.id, dir.join(&rep.photo_name), rep.bbox))
            })
            .collect();
        if jobs.is_empty() {
            return;
        }
        let decoder = self.decoder.clone();

        cx.spawn_in(window, async move |this, cx| {
            let avatars = cx
                .background_executor()
                .spawn(async move {
                    use rayon::prelude::*;
                    jobs.into_par_iter()
                        .filter_map(|(cid, path, bbox)| {
                            let img = decoder.load_preview_dynamic(&path, 512).ok()?;
                            let render = crop_face_avatar(&img, bbox)?;
                            Some((cid, render))
                        })
                        .collect::<Vec<_>>()
                })
                .await;

            let _ = this.update_in(cx, |app, window, cx| {
                for (cid, av) in avatars {
                    if let Some(old) = app.face_avatars.insert(cid, av) {
                        let _ = window.drop_image(old);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn apply_named_faces_to_metadata(&mut self, cx: &mut Context<Self>) {
        let mut updated_photos = 0usize;
        for entry in &self.photos {
            let persons = self.face_db.named_persons_left_to_right(&entry.file_name);
            if persons.is_empty() {
                continue;
            }
            let meta = self.metadata_map.entry(entry.path.clone()).or_default();
            meta.person_shown = persons;
            meta.has_saved_metadata = true;
            let meta_clone = meta.clone();
            let ed = self.edits.get(&entry.path).cloned();
            if write_metadata(&entry.path, &meta_clone, ed.as_ref()).is_ok() {
                updated_photos += 1;
            }
        }
        self.sync_form_from_selection();
        self.status_message = if updated_photos == 0 {
            "No named face clusters yet — click a face cluster to name a person first.".to_string()
        } else {
            format!(
                "Applied named faces (left-to-right) to Person Shown on {updated_photos} photo(s) and saved to IPTC/XMP"
            )
        };
        cx.notify();
    }

    // -------------------------------------------------------------------------
    // Editor pipeline (RAW linear development, sliders, XMP save, export)
    // -------------------------------------------------------------------------

    fn open_in_editor(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.photos.get(index).cloned() else {
            return;
        };
        self.selected_indices.clear();
        self.selected_indices.insert(index);
        self.primary_index = Some(index);
        self.mode = ViewMode::Edit;
        self.show_before = false;
        self.active_input = None;

        if self.editing_path.as_ref() == Some(&entry.path) && self.working.is_some() {
            self.reprocess_preview(window, cx);
            return;
        }

        self.editing_path = Some(entry.path.clone());
        self.working = None;
        self.edit_load_gen += 1;
        let generation = self.edit_load_gen;
        self.is_developing_raw = entry.is_raw;
        self.activity_text = format!("Developing {}...", entry.file_name);
        self.status_message = if entry.is_raw {
            format!("Opening {} — developing linear RAW...", entry.file_name)
        } else {
            format!("Loading {}...", entry.file_name)
        };
        cx.notify();

        let decoder = self.decoder.clone();
        let path = entry.path.clone();
        let is_raw = entry.is_raw;

        cx.spawn_in(window, async move |this, cx| {
            if is_raw {
                let dec_fast = decoder.clone();
                let p_fast = path.clone();
                let fast_res = cx
                    .background_executor()
                    .spawn(async move { dec_fast.load_fast_preview(&p_fast, 1600) })
                    .await;

                if let Ok(fast_working) = fast_res {
                    let keep = this
                        .update_in(cx, |app, window, cx| {
                            if app.edit_load_gen != generation {
                                return false;
                            }
                            app.working = Some(fast_working);
                            app.reprocess_preview(window, cx);
                            true
                        })
                        .unwrap_or(false);
                    if !keep {
                        return;
                    }
                }
            }

            let dec_full = decoder.clone();
            let p_full = path.clone();
            let full_res = cx
                .background_executor()
                .spawn(async move { dec_full.load_linear_working(&p_full, WORKING_MAX_EDGE) })
                .await;

            let _ = this.update_in(cx, |app, window, cx| {
                if app.edit_load_gen != generation {
                    return;
                }
                app.is_developing_raw = false;
                app.activity_text = "Idle".to_string();
                match full_res {
                    Ok(decoded) => {
                        if let Some(tech) = app.technical_map.get_mut(&entry.path) {
                            tech.width = decoded.meta.orig_width;
                            tech.height = decoded.meta.orig_height;
                            if tech.camera.is_none() {
                                tech.camera = decoded.meta.camera.clone();
                            }
                            if tech.lens.is_none() {
                                tech.lens = decoded.meta.lens.clone();
                            }
                        }
                        app.status_message = format!(
                            "Developed {} ({}×{} linear proxy) in {:.0} ms",
                            entry.file_name,
                            decoded.linear.width,
                            decoded.linear.height,
                            decoded.total_ms
                        );
                        app.working = Some(decoded);
                        app.reprocess_preview(window, cx);
                    }
                    Err(err) => {
                        app.status_message = format!("Decode error: {err}");
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn current_edits(&self) -> EditSettings {
        self.editing_path
            .as_ref()
            .and_then(|p| self.edits.get(p).cloned())
            .unwrap_or_default()
    }

    fn push_edit_undo(&mut self, path: &PathBuf, prev: EditSettings) {
        let stack = self.edit_undo_stack.entry(path.clone()).or_default();
        if stack.last() != Some(&prev) {
            stack.push(prev);
            if stack.len() > 64 {
                stack.remove(0);
            }
        }
        self.edit_redo_stack.remove(path);
    }

    fn undo_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.editing_path.clone() else {
            return;
        };
        let Some(prev) = self
            .edit_undo_stack
            .get_mut(&path)
            .and_then(|stack| stack.pop())
        else {
            self.status_message = "Nothing to undo in Edit mode".to_string();
            cx.notify();
            return;
        };
        let cur = self.edits.get(&path).cloned().unwrap_or_default();
        self.edit_redo_stack
            .entry(path.clone())
            .or_default()
            .push(cur);
        self.edits.insert(path.clone(), prev);
        self.persist_current_edits_to_xmp();
        self.invalidate_preview_cache(&path, window);
        self.reprocess_preview(window, cx);
        self.status_message = "Undid edit adjustment".to_string();
    }

    fn redo_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.editing_path.clone() else {
            return;
        };
        let Some(next) = self
            .edit_redo_stack
            .get_mut(&path)
            .and_then(|stack| stack.pop())
        else {
            self.status_message = "Nothing to redo".to_string();
            cx.notify();
            return;
        };
        let cur = self.edits.get(&path).cloned().unwrap_or_default();
        self.edit_undo_stack
            .entry(path.clone())
            .or_default()
            .push(cur);
        self.edits.insert(path.clone(), next);
        self.persist_current_edits_to_xmp();
        self.invalidate_preview_cache(&path, window);
        self.reprocess_preview(window, cx);
        self.status_message = "Redid edit adjustment".to_string();
    }

    fn update_current_edits(
        &mut self,
        mutate: impl FnOnce(&mut EditSettings),
        persist_xmp: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = self.editing_path.clone() else {
            return;
        };
        let prev = self.edits.get(&path).cloned().unwrap_or_default();
        if persist_xmp && self.active_drag.is_none() {
            self.push_edit_undo(&path, prev);
        }
        let entry = self.edits.entry(path.clone()).or_default();
        mutate(entry);
        if persist_xmp {
            self.persist_current_edits_to_xmp();
            self.invalidate_preview_cache(&path, window);
        }
        self.show_before = false;
        self.reprocess_preview(window, cx);
    }

    fn rotate_selection(&mut self, quarter_turns_delta: u8, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode == ViewMode::Edit && self.editing_path.is_some() {
            self.update_current_edits(
                |s| {
                    s.rotation_quarter_turns =
                        (s.rotation_quarter_turns + quarter_turns_delta) % 4;
                },
                true,
                window,
                cx,
            );
            self.status_message = "Rotated photo 90° (saved to XMP)".to_string();
            return;
        }

        let targets: Vec<usize> = if self.selected_indices.is_empty() {
            self.primary_index.into_iter().collect()
        } else {
            self.selected_indices.iter().copied().collect()
        };
        if targets.is_empty() {
            return;
        }
        let mut count = 0usize;
        for idx in &targets {
            if let Some(entry) = self.photos.get(*idx) {
                let path = entry.path.clone();
                let ed = self.edits.entry(path.clone()).or_default();
                ed.rotation_quarter_turns = (ed.rotation_quarter_turns + quarter_turns_delta) % 4;
                let ed_copy = ed.clone();
                let meta = self.metadata_map.entry(path.clone()).or_default();
                meta.has_saved_metadata = true;
                let meta_clone = meta.clone();
                if write_metadata(&path, &meta_clone, Some(&ed_copy)).is_ok() {
                    count += 1;
                }
                self.invalidate_preview_cache(&path, window);
            }
        }
        if matches!(self.mode, ViewMode::Loupe | ViewMode::Compare)
            && let Some(idx) = self.primary_index
        {
            self.ensure_loupe_and_neighbors_loaded(idx, window, cx);
        }
        self.status_message = format!("Rotated {count} photo(s) 90° (saved to XMP)");
        cx.notify();
    }

    fn apply_auto_tone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(working) = &self.working else {
            return;
        };
        let auto = working.linear.compute_auto_tone(self.current_edits());
        let msg = format!(
            "Auto Tone applied (Exp {:+.2}, Contrast {:+.0}, Highlights {:+.0}, Shadows {:+.0})",
            auto.exposure, auto.contrast, auto.highlights, auto.shadows
        );
        self.update_current_edits(|s| *s = auto, true, window, cx);
        self.status_message = msg;
    }

    fn apply_crop_preset(&mut self, preset: CropPreset, window: &mut Window, cx: &mut Context<Self>) {
        let Some(working) = &self.working else {
            return;
        };
        let cur = self.current_edits();
        let (rw, rh) = if cur.rotation_quarter_turns % 2 == 1 {
            (working.linear.height, working.linear.width)
        } else {
            (working.linear.width, working.linear.height)
        };
        let rect = match preset.aspect_ratio() {
            Some(ratio) => CropRect::centered_for_aspect(rw, rh, ratio),
            None => CropRect::default(),
        };
        self.update_current_edits(|s| s.crop = rect, true, window, cx);
        self.status_message = format!("Applied {} crop (saved to XMP)", preset.label());
    }

    fn copy_edits_from_selection(&mut self, cx: &mut Context<Self>) {
        let path = self.editing_path.clone().or_else(|| {
            self.primary_index
                .and_then(|i| self.photos.get(i))
                .map(|e| e.path.clone())
        });
        if let Some(p) = path {
            let ed = self.edits.get(&p).cloned().unwrap_or_default();
            self.copied_edits = Some(ed);
            self.status_message = "Copied edit adjustments (Cmd/Ctrl+Shift+V to paste)".to_string();
            cx.notify();
        }
    }

    fn paste_edits_to_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(copied) = self.copied_edits.clone() else {
            self.status_message = "No copied edits — press Cmd/Ctrl+Shift+C first".to_string();
            cx.notify();
            return;
        };
        if self.mode == ViewMode::Edit && self.editing_path.is_some() {
            self.update_current_edits(|s| *s = copied, true, window, cx);
            self.status_message = "Pasted edit adjustments and saved to XMP".to_string();
            return;
        }
        let targets: Vec<usize> = self.selected_indices.iter().copied().collect();
        if targets.is_empty() {
            return;
        }
        let mut count = 0usize;
        for idx in targets {
            if let Some(entry) = self.photos.get(idx) {
                let path = entry.path.clone();
                let prev = self.edits.get(&path).cloned().unwrap_or_default();
                self.push_edit_undo(&path, prev);
                self.edits.insert(path.clone(), copied.clone());
                let meta = self.metadata_map.entry(path.clone()).or_default();
                if !copied.is_identity() {
                    meta.has_saved_metadata = true;
                }
                let meta_clone = meta.clone();
                if write_metadata(&path, &meta_clone, Some(&copied)).is_ok() {
                    count += 1;
                }
                self.invalidate_preview_cache(&path, window);
            }
        }
        if matches!(self.mode, ViewMode::Loupe | ViewMode::Compare)
            && let Some(idx) = self.primary_index
        {
            self.ensure_loupe_and_neighbors_loaded(idx, window, cx);
        }
        self.status_message = format!("Pasted edit adjustments onto {count} photo(s) (saved to XMP)");
        cx.notify();
    }

    fn persist_current_edits_to_xmp(&mut self) {
        let Some(path) = self.editing_path.clone() else {
            return;
        };
        let settings = self.edits.get(&path).cloned().unwrap_or_default();
        let meta = self.metadata_map.entry(path.clone()).or_default();
        if !settings.is_identity() {
            meta.has_saved_metadata = true;
        }
        let meta_clone = meta.clone();
        let _ = write_metadata(&path, &meta_clone, Some(&settings));
    }

    fn reprocess_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(working) = &self.working else {
            return;
        };
        let settings = if self.show_before {
            EditSettings::default()
        } else {
            self.current_edits()
        };

        let start = Instant::now();
        let (w, h, bgra) = working.linear.render_bgra8_rotated(&settings);
        self.update_scope_image(&bgra, w, h, window);
        let elapsed_ms = start.elapsed().as_secs_f32() * 1000.0;

        if let Some(render_img) = bgra8_to_render_image(w, h, bgra)
            && let Some(old) = self.rendered_preview.replace(Arc::new(render_img))
        {
            let _ = window.drop_image(old);
        }
        self.last_edit_ms = elapsed_ms;
        cx.notify();
    }

    // -------------------------------------------------------------------------
    // Right-Click Context Menu, Clipboard Paths & OS Reveal
    // -------------------------------------------------------------------------

    fn open_photo_context_menu(
        &mut self,
        idx: usize,
        pos: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if idx >= self.photos.len() {
            return;
        }
        self.active_input = None;
        if !self.selected_indices.contains(&idx) {
            self.selected_indices.clear();
            self.selected_indices.insert(idx);
            self.primary_index = Some(idx);
            self.sync_form_from_selection();
            self.refresh_scope_from_selection(window);
        } else {
            self.primary_index = Some(idx);
        }

        let vp = window.viewport_size();
        let vp_w: f32 = vp.width.into();
        let vp_h: f32 = vp.height.into();
        let menu_w = 248.0f32;
        let menu_h = 468.0f32;
        let raw_x: f32 = pos.x.into();
        let raw_y: f32 = pos.y.into();
        let x = raw_x.clamp(8.0, (vp_w - menu_w - 8.0).max(8.0));
        let y = raw_y.clamp(8.0, (vp_h - menu_h - 8.0).max(8.0));

        self.context_menu = Some(PhotoContextMenu {
            x,
            y,
            photo_index: idx,
        });
        cx.notify();
    }

    fn copy_selected_image_paths(&mut self, filenames_only: bool, cx: &mut Context<Self>) {
        let mut paths: Vec<PathBuf> = self
            .selected_indices_in_display_order()
            .into_iter()
            .filter_map(|idx| self.photos.get(idx).map(|e| e.path.clone()))
            .collect();
        if paths.is_empty()
            && let Some(p) = self.editing_path.clone()
        {
            paths.push(p);
        }
        if paths.is_empty() {
            return;
        }

        let text = if filenames_only {
            paths
                .iter()
                .map(|p| path_file_name(p))
                .collect::<Vec<_>>()
                .join("\n")
        } else {
            paths
                .iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join("\n")
        };

        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
        self.status_message = if paths.len() == 1 {
            if filenames_only {
                format!("Copied filename: {text}")
            } else {
                format!("Copied path: {text}")
            }
        } else if filenames_only {
            format!("Copied {} filenames to clipboard", paths.len())
        } else {
            format!("Copied {} image paths to clipboard", paths.len())
        };
        cx.notify();
    }

    fn reveal_selected_in_file_manager(&mut self, cx: &mut Context<Self>) {
        let path = self
            .primary_index
            .and_then(|i| self.photos.get(i))
            .map(|e| e.path.clone())
            .or_else(|| self.editing_path.clone());
        let Some(path) = path else {
            return;
        };

        #[cfg(target_os = "macos")]
        let spawn_res = std::process::Command::new("open")
            .arg("-R")
            .arg(&path)
            .spawn();

        #[cfg(not(target_os = "macos"))]
        let spawn_res = {
            let dir = path.parent().unwrap_or(&path);
            std::process::Command::new("xdg-open").arg(dir).spawn()
        };

        match spawn_res {
            Ok(_) => {
                #[cfg(target_os = "macos")]
                let mgr = "Finder";
                #[cfg(not(target_os = "macos"))]
                let mgr = "File Manager";
                self.status_message = format!("Revealed {} in {mgr}", path_file_name(&path));
            }
            Err(err) => {
                self.status_message = format!("Could not reveal file: {err}");
            }
        }
        cx.notify();
    }

    // -------------------------------------------------------------------------
    // Visual Similarity Sorting, Batch Rename, Structured Keywords & Redact
    // -------------------------------------------------------------------------

    fn recompute_similarity_scores(&mut self) {
        self.similarity_scores.clear();
        let Some(ref_path) = self.similarity_ref.clone() else {
            return;
        };
        let Some(ref_fp) = self.fingerprints.get(&ref_path) else {
            return;
        };
        for (path, fp) in &self.fingerprints {
            let score = if path == &ref_path {
                1.0
            } else {
                ref_fp.similarity(fp)
            };
            self.similarity_scores.insert(path.clone(), score);
        }
    }

    fn activate_similarity_sort(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.photos.is_empty() {
            return;
        }
        let ref_idx = self
            .primary_index
            .or_else(|| self.visible_indices().first().copied())
            .unwrap_or(0);
        let Some(ref_entry) = self.photos.get(ref_idx) else {
            return;
        };
        let ref_path = ref_entry.path.clone();
        let ref_name = ref_entry.file_name.clone();
        self.similarity_ref = Some(ref_path.clone());
        self.sort_field = SortField::Similarity;
        self.sort_ascending = true;

        let missing: Vec<PathBuf> = self
            .photos
            .iter()
            .map(|e| e.path.clone())
            .filter(|p| !self.fingerprints.contains_key(p))
            .collect();

        if missing.is_empty() {
            self.recompute_similarity_scores();
            self.is_analyzing_similarity = false;
            self.status_message = format!("Sorted by visual similarity to {ref_name}");
            cx.notify();
            return;
        }

        self.similarity_gen += 1;
        let generation = self.similarity_gen;
        self.is_analyzing_similarity = true;
        self.similarity_total = self.photos.len();
        self.similarity_done = self.photos.len().saturating_sub(missing.len());
        self.activity_text = format!(
            "Similarity {}/{}...",
            self.similarity_done, self.similarity_total
        );
        self.status_message = format!("Analyzing visual similarity to {ref_name}...");
        self.recompute_similarity_scores();
        cx.notify();

        let decoder = self.decoder.clone();
        cx.spawn_in(window, async move |this, cx| {
            for chunk in missing.chunks(8) {
                let paths = chunk.to_vec();
                let dec = decoder.clone();
                let results = cx
                    .background_executor()
                    .spawn(async move {
                        use rayon::prelude::*;
                        paths
                            .into_par_iter()
                            .filter_map(|p| {
                                let thumb = dec.load_thumbnail(&p, THUMB_MAX_EDGE).ok()?;
                                let fp = VisualFingerprint::from_bgra8(
                                    &thumb.bgra,
                                    thumb.width,
                                    thumb.height,
                                );
                                Some((p, fp))
                            })
                            .collect::<Vec<_>>()
                    })
                    .await;

                let keep_going = this
                    .update(cx, |app, cx| {
                        if app.similarity_gen != generation {
                            return false;
                        }
                        for (p, fp) in results {
                            app.fingerprints.insert(p, fp);
                        }
                        app.similarity_done = app.fingerprints.len().min(app.similarity_total);
                        app.recompute_similarity_scores();
                        app.activity_text = format!(
                            "Similarity {}/{}...",
                            app.similarity_done, app.similarity_total
                        );
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);

                if !keep_going {
                    return;
                }
            }

            let _ = this.update(cx, |app, cx| {
                if app.similarity_gen == generation {
                    app.is_analyzing_similarity = false;
                    app.recompute_similarity_scores();
                    app.activity_text = "Idle".to_string();
                    app.status_message = format!("Sorted by visual similarity to {ref_name}");
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn sync_rename_recipe_from_inputs(&mut self) {
        self.rename_recipe.pattern = self.rename_pattern_buf.value.clone();
        self.rename_recipe.find = self.rename_find_buf.value.clone();
        self.rename_recipe.replace = self.rename_replace_buf.value.clone();
        self.rename_recipe.start_seq = self
            .rename_start_seq_buf
            .value
            .trim()
            .parse::<usize>()
            .unwrap_or(1)
            .max(1);
    }

    fn load_rename_recipe_into_inputs(&mut self, recipe: RenameRecipe) {
        self.rename_pattern_buf.set_value(recipe.pattern.clone());
        self.rename_find_buf.set_value(recipe.find.clone());
        self.rename_replace_buf.set_value(recipe.replace.clone());
        self.rename_start_seq_buf
            .set_value(recipe.start_seq.to_string());
        self.rename_recipe = recipe;
    }

    fn selected_indices_in_display_order(&self) -> Vec<usize> {
        let visible = self.visible_indices();
        let mut ordered: Vec<usize> = visible
            .into_iter()
            .filter(|i| self.selected_indices.contains(i))
            .collect();
        if ordered.is_empty()
            && let Some(p) = self.primary_index
        {
            ordered.push(p);
        }
        ordered
    }

    fn execute_batch_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_rename_recipe_from_inputs();
        let indices = self.selected_indices_in_display_order();
        if indices.is_empty() {
            return;
        }
        let plan = build_rename_plan(
            &self.photos,
            &indices,
            &self.metadata_map,
            &self.technical_map,
            &self.custom_vars,
            &self.rename_recipe,
        );
        let changing = plan.iter().filter(|p| p.changed).count();
        if changing == 0 {
            self.status_message = "Batch Rename: no filenames would change".to_string();
            cx.notify();
            return;
        }

        // Collect all paired photo moves before executing so we remap sibling PhotoEntrys too
        let mut path_remaps: Vec<(PathBuf, PathBuf)> = Vec::new();
        for item in &plan {
            if item.changed {
                path_remaps.push((item.original.clone(), item.target.clone()));
                for l in &item.linked {
                    if l.kind == crate::rename::LinkedFileKind::PairedPhoto {
                        path_remaps.push((l.original.clone(), l.target.clone()));
                    }
                }
            }
        }

        match execute_rename_plan(&plan) {
            Ok(executed) => {
                let linked_total: usize = executed.iter().map(|e| e.linked_count).sum();

                let mut face_changed = false;
                for (old_path, new_path) in &path_remaps {
                    let old_name = path_file_name(old_path);
                    let new_name = path_file_name(new_path);

                    if let Some(entry) = self.photos.iter_mut().find(|e| &e.path == old_path) {
                        entry.path = new_path.clone();
                        entry.file_name = new_name.clone();
                    }
                    if let Some(m) = self.metadata_map.remove(old_path) {
                        self.metadata_map.insert(new_path.clone(), m);
                    }
                    if let Some(t) = self.technical_map.remove(old_path) {
                        self.technical_map.insert(new_path.clone(), t);
                    }
                    if let Some(e) = self.edits.remove(old_path) {
                        self.edits.insert(new_path.clone(), e);
                    }
                    if let Some(u) = self.edit_undo_stack.remove(old_path) {
                        self.edit_undo_stack.insert(new_path.clone(), u);
                    }
                    if let Some(r) = self.edit_redo_stack.remove(old_path) {
                        self.edit_redo_stack.insert(new_path.clone(), r);
                    }
                    if let Some(th) = self.thumbnails.remove(old_path) {
                        self.thumbnails.insert(new_path.clone(), th);
                    }
                    if let Some(prev) = self.preview_cache.remove(old_path) {
                        self.preview_cache.insert(new_path.clone(), prev);
                    }
                    for slot in &mut self.preview_order {
                        if slot == old_path {
                            *slot = new_path.clone();
                        }
                    }
                    if let Some(fp) = self.fingerprints.remove(old_path) {
                        self.fingerprints.insert(new_path.clone(), fp);
                    }
                    if let Some(sc) = self.similarity_scores.remove(old_path) {
                        self.similarity_scores.insert(new_path.clone(), sc);
                    }
                    if self.similarity_ref.as_ref() == Some(old_path) {
                        self.similarity_ref = Some(new_path.clone());
                    }
                    if self.editing_path.as_ref() == Some(old_path) {
                        self.editing_path = Some(new_path.clone());
                    }
                    for det in &mut self.face_db.detections {
                        if det.photo_name == old_name {
                            det.photo_name = new_name.clone();
                            face_changed = true;
                        }
                    }
                }
                if face_changed
                    && let Some(dir) = &self.current_dir
                {
                    let _ = self.face_db.save(dir);
                }

                let _ = window;
                self.status_message = if linked_total > 0 {
                    format!(
                        "Renamed {} photo(s) (+{} linked sidecars/pairs)",
                        executed.len(),
                        linked_total
                    )
                } else {
                    format!("Renamed {} photo(s)", executed.len())
                };
                cx.notify();
            }
            Err(err) => {
                self.status_message = format!("Batch Rename failed (rolled back): {err}");
                cx.notify();
            }
        }
    }

    fn sync_export_preset_from_inputs(&mut self) {
        self.export_preset.filename_pattern = self.export_filename_buf.value.clone();
        self.export_preset.watermark_text = self.export_watermark_buf.value.clone();
    }

    fn load_export_preset_into_inputs(&mut self, preset: ExportPreset) {
        self.export_filename_buf
            .set_value(preset.filename_pattern.clone());
        self.export_watermark_buf
            .set_value(preset.watermark_text.clone());
        self.export_preset = preset;
    }

    fn apply_structured_keyword_to_selection(
        &mut self,
        category: &str,
        tag: &str,
        cx: &mut Context<Self>,
    ) {
        let targets = self.selected_indices_in_display_order();
        if targets.is_empty() {
            return;
        }
        let include_parent = self.include_parent_keyword;
        let mut saved = 0usize;
        for idx in targets {
            if let Some(entry) = self.photos.get(idx) {
                let path = entry.path.clone();
                let meta = self.metadata_map.entry(path.clone()).or_default();
                apply_structured_keyword(meta, category, tag, include_parent);
                let meta_clone = meta.clone();
                let ed = self.edits.get(&path).cloned();
                if write_metadata(&path, &meta_clone, ed.as_ref()).is_ok() {
                    saved += 1;
                }
            }
        }
        self.sync_form_from_selection();
        self.status_message = if include_parent {
            format!("Tagged {saved} photo(s) with '{category} > {tag}'")
        } else {
            format!("Tagged {saved} photo(s) with '{tag}'")
        };
        cx.notify();
    }

    fn redact_faces_in_current_photo(
        &mut self,
        unnamed_only: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = self.editing_path.clone() else {
            return;
        };
        let fname = path_file_name(&path);
        let named_cluster_ids: HashSet<u64> = self
            .face_db
            .clusters
            .iter()
            .filter(|c| !c.ignored && c.name.as_deref().is_some_and(|n| !n.trim().is_empty()))
            .map(|c| c.id)
            .collect();

        let style = self.redact_style;
        let regions: Vec<RedactRegion> = self
            .face_db
            .detections
            .iter()
            .filter(|d| d.photo_name == fname)
            .filter(|d| !unnamed_only || !named_cluster_ids.contains(&d.cluster_id))
            .map(|d| {
                RedactRegion {
                    x: d.bbox.x,
                    y: d.bbox.y,
                    w: d.bbox.w,
                    h: d.bbox.h,
                    style,
                }
                .sanitized()
            })
            .collect();

        if regions.is_empty() {
            self.status_message = if unnamed_only {
                "No unnamed faces detected in this photo (run Scan Faces in Browser first)"
                    .to_string()
            } else {
                "No faces detected in this photo (run Scan Faces in Browser first)".to_string()
            };
            cx.notify();
            return;
        }
        let count = regions.len();
        self.update_current_edits(
            |s| {
                for r in regions {
                    s.redactions.push(r);
                }
            },
            true,
            window,
            cx,
        );
        self.status_message = format!(
            "Added {count} non-destructive {} face redaction(s) (saved to XMP)",
            style.label()
        );
    }

    /// Map a window mouse point into normalized `(0..1, 0..1)` coordinates of the currently
    /// rendered Edit viewport image (accounting for `ObjectFit::Contain` letterboxing and crop).
    fn map_edit_viewport_point(&self, mx: f32, my: f32) -> Option<(f32, f32)> {
        let bounds = self.edit_viewport_bounds.get();
        let bx: f32 = bounds.origin.x.into();
        let by: f32 = bounds.origin.y.into();
        let bw: f32 = bounds.size.width.into();
        let bh: f32 = bounds.size.height.into();
        if bw < 20.0 || bh < 20.0 {
            return None;
        }
        let working = self.working.as_ref()?;
        let cur = self.current_edits();
        let (rw, rh) = if cur.rotation_quarter_turns % 2 == 1 {
            (working.linear.height as f32, working.linear.width as f32)
        } else {
            (working.linear.width as f32, working.linear.height as f32)
        };
        let crop = cur.crop.sanitized();
        let img_w = (rw * crop.w).max(1.0);
        let img_h = (rh * crop.h).max(1.0);
        let img_aspect = img_w / img_h;
        let box_aspect = bw / bh;

        let (disp_w, disp_h) = if box_aspect > img_aspect {
            (bh * img_aspect, bh)
        } else {
            (bw, bw / img_aspect)
        };
        let ox = bx + (bw - disp_w) * 0.5;
        let oy = by + (bh - disp_h) * 0.5;

        let vx = ((mx - ox) / disp_w).clamp(0.0, 1.0);
        let vy = ((my - oy) / disp_h).clamp(0.0, 1.0);
        Some((vx, vy))
    }

    fn commit_redact_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some((x0, y0)), Some((x1, y1))) =
            (self.redact_drag_start.take(), self.redact_drag_current.take())
        else {
            return;
        };
        let vx0 = x0.min(x1);
        let vy0 = y0.min(y1);
        let vw = (x1 - x0).abs();
        let vh = (y1 - y0).abs();
        if vw < 0.015 || vh < 0.015 {
            cx.notify();
            return;
        }

        // Convert viewport coordinates (in cropped space) back to post-rotation full image space
        let crop = self.current_edits().crop.sanitized();
        let region = RedactRegion {
            x: crop.x + vx0 * crop.w,
            y: crop.y + vy0 * crop.h,
            w: vw * crop.w,
            h: vh * crop.h,
            style: self.redact_style,
        }
        .sanitized();

        self.update_current_edits(
            |s| {
                s.redactions.push(region);
            },
            true,
            window,
            cx,
        );
        self.status_message = format!(
            "Added {} redaction box (saved to XMP)",
            self.redact_style.label()
        );
    }

    fn export_selected_photo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_export_preset_from_inputs();
        let preset = self.export_preset.clone();
        let custom_vars = self.custom_vars.clone();

        // Batch export when 2+ photos are selected in Browser mode
        if self.mode == ViewMode::Browser && self.selected_indices.len() > 1 {
            let jobs: Vec<(usize, PathBuf, EditSettings, PhotoMetadata, TechnicalMeta)> = self
                .selected_indices_in_display_order()
                .into_iter()
                .enumerate()
                .filter_map(|(seq, idx)| {
                    let entry = self.photos.get(idx)?;
                    let path = entry.path.clone();
                    let settings = self.edits.get(&path).cloned().unwrap_or_default();
                    let meta = self.metadata_map.get(&path).cloned().unwrap_or_default();
                    let tech = self.technical_map.get(&path).cloned().unwrap_or_default();
                    Some((seq + 1, path, settings, meta, tech))
                })
                .collect();

            if jobs.is_empty() {
                return;
            }
            let total = jobs.len();
            let fmt_label = preset.format.label();
            let receiver = cx.prompt_for_paths(PathPromptOptions {
                files: false,
                directories: true,
                multiple: false,
                prompt: Some(
                    format!("Choose Export Folder for {total} {fmt_label} Photos").into(),
                ),
            });
            let decoder = self.decoder.clone();

            cx.spawn_in(window, async move |this, cx| {
                let Ok(Ok(Some(paths))) = receiver.await else {
                    return;
                };
                let Some(out_dir) = paths.into_iter().next() else {
                    return;
                };
                let _ = this.update(cx, |app, cx| {
                    app.activity_text = format!("Batch exporting {total} {fmt_label}...");
                    app.status_message =
                        format!("Exporting {total} photos to {}...", out_dir.display());
                    cx.notify();
                });

                let res = cx
                    .background_executor()
                    .spawn(async move {
                        use rayon::prelude::*;
                        let start = Instant::now();
                        let results: Vec<anyhow::Result<()>> = jobs
                            .into_par_iter()
                            .map(|(seq, src_path, settings, meta, tech)| {
                                let fname = resolve_export_filename(
                                    &preset,
                                    &src_path,
                                    &meta,
                                    &tech,
                                    &custom_vars,
                                    seq,
                                );
                                let out_path = out_dir.join(fname);
                                export_single_photo(
                                    decoder.as_ref(),
                                    &src_path,
                                    &out_path,
                                    &settings,
                                    &meta,
                                    &tech,
                                    &custom_vars,
                                    seq,
                                    &preset,
                                )?;
                                Ok(())
                            })
                            .collect();
                        let ok = results.iter().filter(|r| r.is_ok()).count();
                        let err = results.len() - ok;
                        (out_dir, ok, err, start.elapsed().as_secs_f32() * 1000.0)
                    })
                    .await;

                let _ = this.update(cx, |app, cx| {
                    app.activity_text = "Idle".to_string();
                    let (dir, ok, err, ms) = res;
                    app.status_message = if err == 0 {
                        format!(
                            "Batch exported {ok} {fmt_label} photo(s) ({}) to {} ({:.0} ms)",
                            app.export_preset.metadata_policy.label(),
                            dir.display(),
                            ms
                        )
                    } else {
                        format!(
                            "Batch exported {ok} photo(s), {err} failed in {} ({:.0} ms)",
                            dir.display(),
                            ms
                        )
                    };
                    cx.notify();
                });
            })
            .detach();
            return;
        }

        let photo_path = if self.mode == ViewMode::Edit {
            self.editing_path.clone()
        } else {
            None
        }
        .or_else(|| {
            self.primary_index
                .and_then(|i| self.photos.get(i))
                .map(|e| e.path.clone())
        });
        let Some(photo_path) = photo_path else {
            return;
        };
        let parent = photo_path
            .parent()
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let settings = self.edits.get(&photo_path).cloned().unwrap_or_default();
        let export_meta = self
            .metadata_map
            .get(&photo_path)
            .cloned()
            .unwrap_or_default();
        let tech = self
            .technical_map
            .get(&photo_path)
            .cloned()
            .unwrap_or_default();
        let suggested =
            resolve_export_filename(&preset, &photo_path, &export_meta, &tech, &custom_vars, 1);

        let receiver = cx.prompt_for_new_path(&parent, Some(&suggested));
        let decoder = self.decoder.clone();
        let fmt_label = preset.format.label();

        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(out_path))) = receiver.await else {
                return;
            };
            let _ = this.update(cx, |app, cx| {
                app.activity_text = format!("Exporting {fmt_label}...");
                app.status_message = format!("Exporting to {}...", out_path.display());
                cx.notify();
            });

            let res = cx
                .background_executor()
                .spawn(async move {
                    let start = Instant::now();
                    let (w, h) = export_single_photo(
                        decoder.as_ref(),
                        &photo_path,
                        &out_path,
                        &settings,
                        &export_meta,
                        &tech,
                        &custom_vars,
                        1,
                        &preset,
                    )?;
                    Ok::<(PathBuf, u32, u32, f32), anyhow::Error>((
                        out_path,
                        w,
                        h,
                        start.elapsed().as_secs_f32() * 1000.0,
                    ))
                })
                .await;

            let _ = this.update(cx, |app, cx| {
                app.activity_text = "Idle".to_string();
                match res {
                    Ok((p, w, h, ms)) => {
                        app.status_message = format!(
                            "Exported {w}×{h} {fmt_label} ({}) to {} ({:.0} ms)",
                            app.export_preset.metadata_policy.label(),
                            p.display(),
                            ms
                        );
                    }
                    Err(err) => {
                        app.status_message = format!("Export failed: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    // -------------------------------------------------------------------------
    // Input routing & Keyboard shortcuts
    // -------------------------------------------------------------------------

    fn input_buffer_mut(&mut self, id: InputFieldId) -> Option<&mut TextFieldBuffer> {
        Some(match id {
            InputFieldId::Search => &mut self.search_input,
            InputFieldId::Headline => &mut self.form.headline,
            InputFieldId::Description => &mut self.form.description,
            InputFieldId::AddKeyword => &mut self.form.add_keyword,
            InputFieldId::AddPerson => &mut self.form.add_person,
            InputFieldId::Copyright => &mut self.form.copyright,
            InputFieldId::Creator => &mut self.form.creator,
            InputFieldId::RightsUsageTerms => &mut self.form.rights_usage_terms,
            InputFieldId::Credit => &mut self.form.credit,
            InputFieldId::Source => &mut self.form.source,
            InputFieldId::ContactEmail => &mut self.form.contact_email,
            InputFieldId::ContactPhone => &mut self.form.contact_phone,
            InputFieldId::ContactWebsite => &mut self.form.contact_website,
            InputFieldId::ContactCity => &mut self.form.contact_city,
            InputFieldId::ContactCountry => &mut self.form.contact_country,
            InputFieldId::LocCreatedSublocation => &mut self.form.loc_created_sublocation,
            InputFieldId::LocCreatedCity => &mut self.form.loc_created_city,
            InputFieldId::LocCreatedState => &mut self.form.loc_created_state,
            InputFieldId::LocCreatedCountry => &mut self.form.loc_created_country,
            InputFieldId::LocCreatedCountryCode => &mut self.form.loc_created_country_code,
            InputFieldId::LocShownSublocation => &mut self.form.loc_shown_sublocation,
            InputFieldId::LocShownCity => &mut self.form.loc_shown_city,
            InputFieldId::LocShownState => &mut self.form.loc_shown_state,
            InputFieldId::LocShownCountry => &mut self.form.loc_shown_country,
            InputFieldId::LocShownCountryCode => &mut self.form.loc_shown_country_code,
            InputFieldId::GpsLat => &mut self.form.gps_lat,
            InputFieldId::GpsLon => &mut self.form.gps_lon,
            InputFieldId::NewVarKey => &mut self.new_var_key,
            InputFieldId::NewVarValue => &mut self.new_var_value,
            InputFieldId::NewTemplateName => &mut self.new_template_name,
            InputFieldId::RenameFaceCluster(_) => &mut self.face_rename_buf,
            InputFieldId::RenamePattern => &mut self.rename_pattern_buf,
            InputFieldId::RenameFind => &mut self.rename_find_buf,
            InputFieldId::RenameReplace => &mut self.rename_replace_buf,
            InputFieldId::RenameStartSeq => &mut self.rename_start_seq_buf,
            InputFieldId::RenameRecipeName => &mut self.rename_recipe_name_buf,
            InputFieldId::ExportFilenamePattern => &mut self.export_filename_buf,
            InputFieldId::ExportWatermarkText => &mut self.export_watermark_buf,
            InputFieldId::ExportPresetName => &mut self.export_preset_name_buf,
            InputFieldId::NewKeywordCategory => &mut self.new_kw_cat,
            InputFieldId::NewKeywordTag => &mut self.new_kw_tag,
        })
    }

    fn is_metadata_form_field(id: InputFieldId) -> bool {
        !matches!(
            id,
            InputFieldId::Search
                | InputFieldId::NewVarKey
                | InputFieldId::NewVarValue
                | InputFieldId::NewTemplateName
                | InputFieldId::RenameFaceCluster(_)
                | InputFieldId::RenamePattern
                | InputFieldId::RenameFind
                | InputFieldId::RenameReplace
                | InputFieldId::RenameStartSeq
                | InputFieldId::RenameRecipeName
                | InputFieldId::ExportFilenamePattern
                | InputFieldId::ExportWatermarkText
                | InputFieldId::ExportPresetName
                | InputFieldId::NewKeywordCategory
                | InputFieldId::NewKeywordTag
        )
    }

    fn apply_slider_pointer(
        &mut self,
        param: SliderParam,
        bounds: Bounds<Pixels>,
        mouse_x: Pixels,
        persist_xmp: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let width: f32 = bounds.size.width.into();
        if width <= 1.0 {
            return;
        }
        let origin_x: f32 = bounds.origin.x.into();
        let x: f32 = mouse_x.into();
        let t = ((x - origin_x) / width).clamp(0.0, 1.0);
        let (min, max) = param.range();
        let val = min + t * (max - min);
        self.update_current_edits(|s| param.set(s, val), persist_xmp, window, cx);
    }

    fn metadata_tab_order(&self) -> Vec<InputFieldId> {
        let mut fields = vec![
            InputFieldId::Headline,
            InputFieldId::Description,
            InputFieldId::AddKeyword,
            InputFieldId::AddPerson,
            InputFieldId::Copyright,
            InputFieldId::Creator,
            InputFieldId::RightsUsageTerms,
        ];
        if self.expand_contact {
            fields.extend([
                InputFieldId::Credit,
                InputFieldId::Source,
                InputFieldId::ContactEmail,
                InputFieldId::ContactPhone,
                InputFieldId::ContactWebsite,
                InputFieldId::ContactCity,
                InputFieldId::ContactCountry,
            ]);
        }
        if self.expand_loc_created {
            fields.extend([
                InputFieldId::LocCreatedSublocation,
                InputFieldId::LocCreatedCity,
                InputFieldId::LocCreatedState,
                InputFieldId::LocCreatedCountry,
                InputFieldId::LocCreatedCountryCode,
            ]);
        }
        if self.expand_loc_shown {
            fields.extend([
                InputFieldId::LocShownSublocation,
                InputFieldId::LocShownCity,
                InputFieldId::LocShownState,
                InputFieldId::LocShownCountry,
                InputFieldId::LocShownCountryCode,
            ]);
        }
        fields.extend([InputFieldId::GpsLat, InputFieldId::GpsLon]);
        fields
    }

    fn advance_input_tab(&mut self, current: InputFieldId, backwards: bool) {
        if current == InputFieldId::NewVarKey {
            self.active_input = Some(InputFieldId::NewVarValue);
            return;
        }
        if current == InputFieldId::NewVarValue {
            self.active_input = Some(InputFieldId::NewVarKey);
            return;
        }
        if current == InputFieldId::NewKeywordCategory {
            self.active_input = Some(InputFieldId::NewKeywordTag);
            return;
        }
        if current == InputFieldId::NewKeywordTag {
            self.active_input = Some(InputFieldId::NewKeywordCategory);
            return;
        }
        let rename_order = [
            InputFieldId::RenamePattern,
            InputFieldId::RenameFind,
            InputFieldId::RenameReplace,
            InputFieldId::RenameStartSeq,
        ];
        if let Some(pos) = rename_order.iter().position(|&id| id == current) {
            let next = if backwards {
                if pos == 0 {
                    rename_order.len() - 1
                } else {
                    pos - 1
                }
            } else {
                (pos + 1) % rename_order.len()
            };
            self.active_input = Some(rename_order[next]);
            return;
        }
        let order = self.metadata_tab_order();
        if let Some(pos) = order.iter().position(|&id| id == current) {
            let next_pos = if backwards {
                if pos == 0 { order.len() - 1 } else { pos - 1 }
            } else {
                (pos + 1) % order.len()
            };
            let next_id = order[next_pos];
            self.active_input = Some(next_id);
            if matches!(
                next_id,
                InputFieldId::Headline
                    | InputFieldId::Description
                    | InputFieldId::Copyright
                    | InputFieldId::Creator
                    | InputFieldId::RightsUsageTerms
                    | InputFieldId::LocCreatedCity
                    | InputFieldId::LocCreatedCountry
                    | InputFieldId::LocCreatedSublocation
            ) {
                self.variable_target_field = next_id;
            }
        } else {
            self.active_input = None;
        }
    }

    fn focus_metadata_field(&mut self, id: InputFieldId, cx: &mut Context<Self>) {
        if self.mode == ViewMode::Edit {
            self.persist_current_edits_to_xmp();
            self.mode = ViewMode::Browser;
        }
        self.show_inspector = true;
        self.active_input = Some(id);
        if matches!(
            id,
            InputFieldId::Headline
                | InputFieldId::Description
                | InputFieldId::Copyright
                | InputFieldId::Creator
                | InputFieldId::RightsUsageTerms
        ) {
            self.variable_target_field = id;
        }
        cx.notify();
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mods = ShortcutModifiers {
            primary: event.keystroke.modifiers.platform || event.keystroke.modifiers.control,
            shift: event.keystroke.modifiers.shift,
            alt: event.keystroke.modifiers.alt,
        };
        let key = event.keystroke.key.as_str();
        let key_char = event.keystroke.key_char.as_deref();

        // Global Cmd/Ctrl+Q quits cleanly (even while typing or in a modal)
        if mods.primary && !mods.alt && !mods.shift && key.eq_ignore_ascii_case("q") {
            if self.mode == ViewMode::Edit {
                self.persist_current_edits_to_xmp();
            }
            cx.quit();
            return;
        }

        // Global Cmd/Ctrl+S (and Cmd/Ctrl+Shift+S to Expand {}) work even while typing
        if mods.primary && !mods.alt && key.eq_ignore_ascii_case("s") {
            if self.mode == ViewMode::Edit {
                self.persist_current_edits_to_xmp();
                self.status_message = "Saved edits to photo's XMP".to_string();
                cx.notify();
            } else {
                self.apply_form_to_selection(mods.shift, cx);
            }
            return;
        }

        // Route typing to the active text input if one is focused
        if let Some(field_id) = self.active_input {
            let clip = cx.read_from_clipboard().and_then(|c| c.text());
            let mut to_write_clip = None;
            let action = if let Some(buf) = self.input_buffer_mut(field_id) {
                buf.handle_key(event, clip, |item| {
                    to_write_clip = Some(item);
                })
            } else {
                TextKeyAction::Ignored
            };
            if let Some(item) = to_write_clip {
                cx.write_to_clipboard(item);
            }

            match action {
                TextKeyAction::Changed => {
                    if Self::is_metadata_form_field(field_id) {
                        self.form.dirty = true;
                    } else if matches!(
                        field_id,
                        InputFieldId::RenamePattern
                            | InputFieldId::RenameFind
                            | InputFieldId::RenameReplace
                            | InputFieldId::RenameStartSeq
                    ) {
                        self.sync_rename_recipe_from_inputs();
                    } else if matches!(
                        field_id,
                        InputFieldId::ExportFilenamePattern | InputFieldId::ExportWatermarkText
                    ) {
                        self.sync_export_preset_from_inputs();
                    }
                    cx.notify();
                }
                TextKeyAction::Cancel => {
                    self.active_input = None;
                    cx.notify();
                }
                TextKeyAction::Submit => {
                    self.handle_input_submit(field_id, cx);
                }
                TextKeyAction::Tab(backwards) => {
                    self.advance_input_tab(field_id, backwards);
                    cx.notify();
                }
                TextKeyAction::Ignored => {}
            }
            return;
        }

        // If shortcuts cheatsheet modal is open, Esc / ? / H closes it
        if self.show_shortcuts_help {
            if key == "escape"
                || key_char == Some("?")
                || key.eq_ignore_ascii_case("h")
                || (mods.primary && key == "/")
            {
                self.show_shortcuts_help = false;
                cx.notify();
            }
            return;
        }

        let Some(action) = resolve_shortcut(key, key_char, mods, self.mode.shortcut_context())
        else {
            return;
        };

        if action != ShortcutAction::Escape && self.context_menu.is_some() {
            self.context_menu = None;
        }

        match action {
            ShortcutAction::NavLeft { extend } => self.select_relative(-1, extend, window, cx),
            ShortcutAction::NavRight { extend } => self.select_relative(1, extend, window, cx),
            ShortcutAction::NavUp { extend } => {
                let step = if self.mode == ViewMode::Browser {
                    -(self.grid_columns() as isize)
                } else {
                    -1
                };
                self.select_relative(step, extend, window, cx);
            }
            ShortcutAction::NavDown { extend } => {
                let step = if self.mode == ViewMode::Browser {
                    self.grid_columns() as isize
                } else {
                    1
                };
                self.select_relative(step, extend, window, cx);
            }
            ShortcutAction::NavFirst => self.select_edge(false, window, cx),
            ShortcutAction::NavLast => self.select_edge(true, window, cx),
            ShortcutAction::SelectAll => {
                if self.mode == ViewMode::Browser {
                    self.select_all_visible(window, cx);
                }
            }
            ShortcutAction::DeselectOthers => self.deselect_others(window, cx),

            ShortcutAction::ToggleLoupe => match self.mode {
                ViewMode::Browser | ViewMode::Compare | ViewMode::Edit => {
                    let target = self
                        .primary_index
                        .or_else(|| self.visible_indices().first().copied());
                    if let Some(idx) = target {
                        self.open_in_loupe(idx, window, cx);
                    }
                }
                ViewMode::Loupe => {
                    self.mode = ViewMode::Browser;
                    self.reset_zoom_pan();
                    cx.notify();
                }
            },
            ShortcutAction::OpenEdit => {
                let target = self
                    .primary_index
                    .or_else(|| self.visible_indices().first().copied());
                if let Some(idx) = target {
                    self.reset_zoom_pan();
                    self.open_in_editor(idx, window, cx);
                }
            }
            ShortcutAction::OpenBrowser => {
                if self.mode == ViewMode::Edit {
                    self.persist_current_edits_to_xmp();
                }
                self.mode = ViewMode::Browser;
                self.reset_zoom_pan();
                cx.notify();
            }
            ShortcutAction::ToggleCompare => {
                if self.mode == ViewMode::Compare {
                    self.mode = ViewMode::Browser;
                    self.reset_zoom_pan();
                    cx.notify();
                } else {
                    self.open_in_compare(window, cx);
                }
            }
            ShortcutAction::SwapCompareCandidate => self.swap_compare_candidate(cx),
            ShortcutAction::Escape => {
                if self.context_menu.take().is_some() {
                    cx.notify();
                } else if self.active_drawer != ActiveDrawer::None {
                    self.active_drawer = ActiveDrawer::None;
                    cx.notify();
                } else if self.redact_draw_mode {
                    self.redact_draw_mode = false;
                    self.redact_drag_start = None;
                    self.redact_drag_current = None;
                    self.status_message = "Exited Redact Draw Mode".to_string();
                    cx.notify();
                } else if self.zoom_level > 1.05 {
                    self.reset_zoom_pan();
                    self.status_message = "Zoom: Fit".to_string();
                    cx.notify();
                } else if self.mode != ViewMode::Browser {
                    if self.mode == ViewMode::Edit {
                        self.persist_current_edits_to_xmp();
                    }
                    self.mode = ViewMode::Browser;
                    cx.notify();
                }
            }

            ShortcutAction::SetRating(r) => self.set_rating_for_selection(r, window, cx),
            ShortcutAction::SetColor(c) => self.set_color_for_selection(c, window, cx),
            ShortcutAction::FilterMinRating(r) => {
                self.filter_min_rating = if r == 0 || self.filter_min_rating == r {
                    0
                } else {
                    r
                };
                self.status_message = if self.filter_min_rating == 0 {
                    "Cleared star rating filter".to_string()
                } else {
                    format!("Filtering: {}+ stars", self.filter_min_rating)
                };
                cx.notify();
            }
            ShortcutAction::FilterColor(c) => {
                self.filter_color = if self.filter_color == Some(c) {
                    None
                } else {
                    Some(c)
                };
                self.status_message = match self.filter_color {
                    Some(col) => format!("Filtering by color: {}", col.display_name()),
                    None => "Cleared color label filter".to_string(),
                };
                cx.notify();
            }
            ShortcutAction::ClearFilters => {
                self.filter_color = None;
                self.filter_min_rating = 0;
                self.filter_face_cluster = None;
                self.quick_filter = QuickFilter::All;
                self.search_input.clear();
                self.status_message = "Cleared all filters".to_string();
                cx.notify();
            }
            ShortcutAction::ToggleAutoAdvance => {
                self.auto_advance = !self.auto_advance;
                self.status_message = if self.auto_advance {
                    "Auto-Advance ON: rating/labeling jumps to next photo".to_string()
                } else {
                    "Auto-Advance OFF".to_string()
                };
                cx.notify();
            }
            ShortcutAction::TrashSelection => self.trash_selection(window, cx),
            ShortcutAction::Undo => {
                if self.mode == ViewMode::Edit {
                    self.undo_edit(window, cx);
                } else {
                    self.undo_trash(window, cx);
                }
            }
            ShortcutAction::Redo => {
                if self.mode == ViewMode::Edit {
                    self.redo_edit(window, cx);
                }
            }

            ShortcutAction::Save => {
                if self.mode == ViewMode::Edit {
                    self.persist_current_edits_to_xmp();
                    self.status_message = "Saved edits to photo's XMP".to_string();
                    cx.notify();
                } else {
                    self.apply_form_to_selection(false, cx);
                }
            }
            ShortcutAction::SaveAndExpandVariables => {
                self.apply_form_to_selection(true, cx);
            }
            ShortcutAction::CopyMetadata => {
                self.copied_metadata = Some(self.form.to_snapshot_metadata());
                self.status_message = "Copied IPTC metadata (Cmd/Ctrl+V to paste)".to_string();
                cx.notify();
            }
            ShortcutAction::CopyImagePaths => self.copy_selected_image_paths(false, cx),
            ShortcutAction::PasteMetadata => {
                if let Some(m) = self.copied_metadata.clone() {
                    self.form.load_from(&m);
                    self.form.dirty = true;
                    self.apply_form_to_selection(false, cx);
                } else {
                    self.status_message = "No copied metadata — press Cmd/Ctrl+C first".to_string();
                    cx.notify();
                }
            }
            ShortcutAction::CopyEdits => self.copy_edits_from_selection(cx),
            ShortcutAction::PasteEdits => self.paste_edits_to_selection(window, cx),
            ShortcutAction::FocusSearch => {
                self.active_input = Some(InputFieldId::Search);
                cx.notify();
            }
            ShortcutAction::FocusHeadline => self.focus_metadata_field(InputFieldId::Headline, cx),
            ShortcutAction::FocusAddKeyword => {
                self.focus_metadata_field(InputFieldId::AddKeyword, cx);
            }
            ShortcutAction::FocusAddPerson => {
                self.focus_metadata_field(InputFieldId::AddPerson, cx);
            }
            ShortcutAction::ToggleTemplatesDrawer => {
                self.active_drawer = if self.active_drawer == ActiveDrawer::Templates {
                    ActiveDrawer::None
                } else {
                    ActiveDrawer::Templates
                };
                cx.notify();
            }
            ShortcutAction::ToggleVariablesDrawer => {
                self.active_drawer = if self.active_drawer == ActiveDrawer::Variables {
                    ActiveDrawer::None
                } else {
                    ActiveDrawer::Variables
                };
                cx.notify();
            }
            ShortcutAction::ToggleKeywordsDrawer => {
                self.active_drawer = if self.active_drawer == ActiveDrawer::Keywords {
                    ActiveDrawer::None
                } else {
                    ActiveDrawer::Keywords
                };
                cx.notify();
            }
            ShortcutAction::ToggleRenameDrawer => {
                self.active_drawer = if self.active_drawer == ActiveDrawer::Rename {
                    ActiveDrawer::None
                } else {
                    ActiveDrawer::Rename
                };
                cx.notify();
            }
            ShortcutAction::ToggleExportDrawer => {
                self.active_drawer = if self.active_drawer == ActiveDrawer::Export {
                    ActiveDrawer::None
                } else {
                    ActiveDrawer::Export
                };
                cx.notify();
            }
            ShortcutAction::ApplyTemplateSlot(slot) => {
                if slot < self.templates.len() {
                    self.apply_template_to_selection(slot, cx);
                } else {
                    self.status_message = format!(
                        "No template in slot #{} (press T to manage templates)",
                        slot + 1
                    );
                    cx.notify();
                }
            }

            ShortcutAction::RotateCcw => self.rotate_selection(3, window, cx),
            ShortcutAction::RotateCw => self.rotate_selection(1, window, cx),
            ShortcutAction::ToggleBeforeAfter => match self.mode {
                ViewMode::Edit if self.working.is_some() => {
                    self.show_before = !self.show_before;
                    self.reprocess_preview(window, cx);
                }
                ViewMode::Loupe => {
                    self.show_before = !self.show_before;
                    if let Some(idx) = self.primary_index {
                        self.ensure_preview_loaded(idx, true, window, cx);
                    }
                    cx.notify();
                }
                _ => {}
            },
            ShortcutAction::AutoTone => {
                if self.mode == ViewMode::Edit {
                    self.apply_auto_tone(window, cx);
                }
            }
            ShortcutAction::ResetEdits => {
                if self.mode == ViewMode::Edit && self.editing_path.is_some() {
                    self.update_current_edits(|s| *s = EditSettings::default(), true, window, cx);
                    self.status_message = "Reset edits to default".to_string();
                }
            }
            ShortcutAction::ToggleZoom => {
                if self.mode != ViewMode::Browser {
                    self.toggle_zoom(cx);
                }
            }
            ShortcutAction::ZoomInOrGridLarger => {
                if self.mode == ViewMode::Browser {
                    self.grid_size = self.grid_size.larger();
                    cx.notify();
                } else {
                    self.adjust_zoom(0.5, cx);
                }
            }
            ShortcutAction::ZoomOutOrGridSmaller => {
                if self.mode == ViewMode::Browser {
                    self.grid_size = self.grid_size.smaller();
                    cx.notify();
                } else {
                    self.adjust_zoom(-0.5, cx);
                }
            }
            ShortcutAction::ExportSelection => self.export_selected_photo(window, cx),

            ShortcutAction::ToggleSidebar => {
                self.show_sidebar = !self.show_sidebar;
                cx.notify();
            }
            ShortcutAction::ToggleInspector => {
                self.show_inspector = !self.show_inspector;
                cx.notify();
            }
            ShortcutAction::ToggleInfoHud => {
                self.show_loupe_hud = !self.show_loupe_hud;
                cx.notify();
            }
            ShortcutAction::ToggleFaceUi => {
                if self.mode == ViewMode::Loupe {
                    self.show_face_boxes = !self.show_face_boxes;
                    self.status_message = if self.show_face_boxes {
                        "Face bounding boxes ON".to_string()
                    } else {
                        "Face bounding boxes OFF".to_string()
                    };
                } else {
                    self.show_face_bar = !self.show_face_bar;
                }
                cx.notify();
            }
            ShortcutAction::CycleScopeMode => {
                self.scope_mode = match self.scope_mode {
                    ScopeMode::Waveform => ScopeMode::Parade,
                    ScopeMode::Parade => ScopeMode::Histogram,
                    ScopeMode::Histogram => ScopeMode::Waveform,
                };
                if self.mode == ViewMode::Edit && self.working.is_some() {
                    self.reprocess_preview(window, cx);
                } else {
                    self.refresh_scope_from_selection(window);
                    cx.notify();
                }
            }
            ShortcutAction::CycleSortField => {
                let next = self.sort_field.next();
                if next == SortField::Similarity {
                    self.activate_similarity_sort(window, cx);
                } else {
                    self.sort_field = next;
                    self.status_message = format!("Sorted by {}", self.sort_field.label());
                    cx.notify();
                }
            }
            ShortcutAction::SortBySimilarity => {
                self.activate_similarity_sort(window, cx);
            }
            ShortcutAction::ToggleSortDirection => {
                self.sort_ascending = !self.sort_ascending;
                self.status_message = format!(
                    "Sort order: {} {}",
                    self.sort_field.label(),
                    if self.sort_ascending {
                        "Ascending"
                    } else {
                        "Descending"
                    }
                );
                cx.notify();
            }
            ShortcutAction::OpenFolder => self.open_folder_picker(window, cx),
            ShortcutAction::RefreshFolder => {
                if let Some(dir) = self.current_dir.clone() {
                    self.load_directory(dir, window, cx);
                }
            }
            ShortcutAction::ToggleShortcutsHelp => {
                self.show_shortcuts_help = !self.show_shortcuts_help;
                cx.notify();
            }
            ShortcutAction::Quit => {
                if self.mode == ViewMode::Edit {
                    self.persist_current_edits_to_xmp();
                }
                cx.quit();
            }
        }
    }

    fn handle_input_submit(&mut self, field_id: InputFieldId, cx: &mut Context<Self>) {
        match field_id {
            InputFieldId::AddKeyword => {
                let raw = self.form.add_keyword.value.clone();
                let mut added = false;
                for part in raw.split(',') {
                    let kw = part.trim();
                    if !kw.is_empty()
                        && !self
                            .form
                            .keywords
                            .iter()
                            .any(|k| k.eq_ignore_ascii_case(kw))
                    {
                        self.form.keywords.push(kw.to_string());
                        added = true;
                    }
                }
                self.form.add_keyword.clear();
                if added {
                    self.form.dirty = true;
                }
                cx.notify();
            }
            InputFieldId::AddPerson => {
                let raw = self.form.add_person.value.clone();
                let mut added = false;
                for part in raw.split(',') {
                    let p = part.trim();
                    if !p.is_empty()
                        && !self
                            .form
                            .person_shown
                            .iter()
                            .any(|k| k.eq_ignore_ascii_case(p))
                    {
                        self.form.person_shown.push(p.to_string());
                        added = true;
                    }
                }
                self.form.add_person.clear();
                if added {
                    self.form.dirty = true;
                }
                cx.notify();
            }
            InputFieldId::RenameFaceCluster(cid) => {
                let name = self.face_rename_buf.value.clone();
                self.face_db.rename_cluster(cid, &name);
                if let Some(dir) = &self.current_dir {
                    let _ = self.face_db.save(dir);
                }
                self.active_input = None;
                self.status_message = if name.trim().is_empty() {
                    "Cleared face cluster name".to_string()
                } else {
                    format!(
                        "Named face cluster '{}' — click Apply to write Person Shown to IPTC/XMP",
                        name.trim()
                    )
                };
                cx.notify();
            }
            InputFieldId::NewVarValue => {
                let k = self.new_var_key.value.trim().to_string();
                let v = self.new_var_value.value.trim().to_string();
                if !k.is_empty() {
                    self.custom_vars.insert(k.clone(), v);
                    save_custom_variables(&self.custom_vars);
                    self.new_var_key.clear();
                    self.new_var_value.clear();
                    self.status_message = format!("Saved custom variable {{{k}}}");
                }
                cx.notify();
            }
            InputFieldId::NewTemplateName => {
                let name = self.new_template_name.value.trim().to_string();
                if !name.is_empty() {
                    let snap = self.form.to_snapshot_metadata();
                    let tpl = MetadataTemplate::from_metadata(name.clone(), &snap);
                    self.templates.push(tpl);
                    save_templates(&self.templates);
                    self.new_template_name.clear();
                    self.status_message = format!("Saved metadata template '{name}'");
                }
                cx.notify();
            }
            InputFieldId::RenamePattern
            | InputFieldId::RenameFind
            | InputFieldId::RenameReplace
            | InputFieldId::RenameStartSeq => {
                self.sync_rename_recipe_from_inputs();
                self.active_input = None;
                cx.notify();
            }
            InputFieldId::RenameRecipeName => {
                let name = self.rename_recipe_name_buf.value.trim().to_string();
                if !name.is_empty() {
                    self.sync_rename_recipe_from_inputs();
                    let mut recipe = self.rename_recipe.clone();
                    recipe.name = name.clone();
                    self.rename_recipes.push(recipe);
                    save_rename_recipes(&self.rename_recipes);
                    self.rename_recipe_name_buf.clear();
                    self.status_message = format!("Saved rename recipe '{name}'");
                }
                cx.notify();
            }
            InputFieldId::ExportFilenamePattern | InputFieldId::ExportWatermarkText => {
                self.sync_export_preset_from_inputs();
                self.active_input = None;
                cx.notify();
            }
            InputFieldId::ExportPresetName => {
                let name = self.export_preset_name_buf.value.trim().to_string();
                if !name.is_empty() {
                    self.sync_export_preset_from_inputs();
                    let mut preset = self.export_preset.clone();
                    preset.name = name.clone();
                    self.export_presets.push(preset);
                    save_export_presets(&self.export_presets);
                    self.export_preset_name_buf.clear();
                    self.status_message = format!("Saved export preset '{name}'");
                }
                cx.notify();
            }
            InputFieldId::NewKeywordCategory | InputFieldId::NewKeywordTag => {
                let cat = self.new_kw_cat.value.trim().to_string();
                let tag = self.new_kw_tag.value.trim().to_string();
                if !cat.is_empty() && !tag.is_empty() {
                    if let Some(existing) = self
                        .keyword_tree
                        .iter_mut()
                        .find(|c| c.name.eq_ignore_ascii_case(&cat))
                    {
                        if !existing.tags.iter().any(|t| t.eq_ignore_ascii_case(&tag)) {
                            existing.tags.push(tag.clone());
                        }
                    } else {
                        self.keyword_tree.push(KeywordCategory {
                            name: cat.clone(),
                            tags: vec![tag.clone()],
                        });
                    }
                    save_keyword_tree(&self.keyword_tree);
                    self.new_kw_tag.clear();
                    self.status_message = format!("Added structured keyword '{cat} > {tag}'");
                }
                cx.notify();
            }
            InputFieldId::Search => {
                self.active_input = None;
                cx.notify();
            }
            _ => {
                self.apply_form_to_selection(false, cx);
                self.active_input = None;
            }
        }
    }

    // -------------------------------------------------------------------------
    // UI Helpers
    // -------------------------------------------------------------------------

    fn render_text_box(
        &self,
        id: InputFieldId,
        buf: &TextFieldBuffer,
        placeholder: &'static str,
        multiline: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let focused = self.active_input == Some(id);
        let is_empty = buf.value.is_empty();
        let display_text = if focused {
            buf.display_with_caret(true)
        } else if is_empty {
            placeholder.to_string()
        } else {
            buf.value.clone()
        };

        div()
            .id(ElementId::Name(SharedString::from(format!("input-{id:?}"))))
            .w_full()
            .when(multiline, |d| d.min_h(px(64.0)).py_1p5())
            .when(!multiline, |d| d.min_h(px(26.0)).py_1())
            .px_2()
            .rounded_sm()
            .bg(rgb(BG_INPUT))
            .border_1()
            .border_color(if focused {
                rgb(ACCENT_BLUE)
            } else {
                rgb(BORDER_SUBTLE)
            })
            .text_xs()
            .text_color(if is_empty && !focused {
                rgb(TEXT_MUTED)
            } else {
                rgb(TEXT_PRIMARY)
            })
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |app, _, _, cx| {
                    app.active_input = Some(id);
                    if matches!(
                        id,
                        InputFieldId::Headline
                            | InputFieldId::Description
                            | InputFieldId::Copyright
                            | InputFieldId::Creator
                            | InputFieldId::RightsUsageTerms
                            | InputFieldId::LocCreatedCity
                            | InputFieldId::LocCreatedCountry
                            | InputFieldId::LocCreatedSublocation
                    ) {
                        app.variable_target_field = id;
                    }
                    cx.notify();
                }),
            )
            .child(display_text)
    }

    // -------------------------------------------------------------------------
    // Top Toolbar
    // -------------------------------------------------------------------------

    fn render_top_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let folder_name = self
            .current_dir
            .as_ref()
            .and_then(|p| p.file_name().and_then(|s| s.to_str()))
            .unwrap_or("Aagedal Photo Agent")
            .to_string();

        let is_browser = self.mode == ViewMode::Browser;
        let is_loupe = self.mode == ViewMode::Loupe;
        let is_compare = self.mode == ViewMode::Compare;
        let is_edit = self.mode == ViewMode::Edit;
        let vars_open = self.active_drawer == ActiveDrawer::Variables;
        let tpls_open = self.active_drawer == ActiveDrawer::Templates;
        let kw_open = self.active_drawer == ActiveDrawer::Keywords;
        let ren_open = self.active_drawer == ActiveDrawer::Rename;
        let exp_open = self.active_drawer == ActiveDrawer::Export;
        let sel_count = self.selected_indices.len();

        div()
            .h(px(44.0))
            .w_full()
            .px_3()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .bg(rgb(BG_SURFACE))
            .border_b_1()
            .border_color(rgb(BORDER_SUBTLE))
            // Left: Sidebar toggle + Folder title + Mode toggle
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id("btn-toggle-sidebar")
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .text_xs()
                            .cursor_pointer()
                            .bg(if self.show_sidebar {
                                rgb(BG_CARD_HOVER)
                            } else {
                                rgb(BG_CARD)
                            })
                            .text_color(rgb(TEXT_PRIMARY))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.show_sidebar = !app.show_sidebar;
                                cx.notify();
                            }))
                            .child("Sidebar"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_PRIMARY))
                            .child(folder_name),
                    )
                    .child(
                        div()
                            .ml_2()
                            .flex()
                            .items_center()
                            .bg(rgb(BG_CANVAS))
                            .rounded_md()
                            .p(px(2.0))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .child(
                                div()
                                    .id("mode-browser")
                                    .px_2p5()
                                    .py(px(3.0))
                                    .rounded_sm()
                                    .text_xs()
                                    .cursor_pointer()
                                    .bg(if is_browser {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BG_CANVAS)
                                    })
                                    .text_color(if is_browser {
                                        rgb(0xffffff)
                                    } else {
                                        rgb(TEXT_SECONDARY)
                                    })
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        if app.mode == ViewMode::Edit {
                                            app.persist_current_edits_to_xmp();
                                        }
                                        app.mode = ViewMode::Browser;
                                        app.reset_zoom_pan();
                                        cx.notify();
                                    }))
                                    .child("Browser"),
                            )
                            .child(
                                div()
                                    .id("mode-loupe")
                                    .px_2p5()
                                    .py(px(3.0))
                                    .rounded_sm()
                                    .text_xs()
                                    .cursor_pointer()
                                    .bg(if is_loupe {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BG_CANVAS)
                                    })
                                    .text_color(if is_loupe {
                                        rgb(0xffffff)
                                    } else {
                                        rgb(TEXT_SECONDARY)
                                    })
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        if let Some(idx) = app
                                            .primary_index
                                            .or_else(|| app.visible_indices().first().copied())
                                        {
                                            app.open_in_loupe(idx, window, cx);
                                        }
                                    }))
                                    .child("Loupe"),
                            )
                            .child(
                                div()
                                    .id("mode-compare")
                                    .px_2p5()
                                    .py(px(3.0))
                                    .rounded_sm()
                                    .text_xs()
                                    .cursor_pointer()
                                    .bg(if is_compare {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BG_CANVAS)
                                    })
                                    .text_color(if is_compare {
                                        rgb(0xffffff)
                                    } else {
                                        rgb(TEXT_SECONDARY)
                                    })
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.open_in_compare(window, cx);
                                    }))
                                    .child("Compare"),
                            )
                            .child(
                                div()
                                    .id("mode-edit")
                                    .px_2p5()
                                    .py(px(3.0))
                                    .rounded_sm()
                                    .text_xs()
                                    .cursor_pointer()
                                    .bg(if is_edit {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BG_CANVAS)
                                    })
                                    .text_color(if is_edit {
                                        rgb(0xffffff)
                                    } else {
                                        rgb(TEXT_SECONDARY)
                                    })
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        if let Some(idx) = app
                                            .primary_index
                                            .or_else(|| app.visible_indices().first().copied())
                                        {
                                            app.reset_zoom_pan();
                                            app.open_in_editor(idx, window, cx);
                                        }
                                    }))
                                    .child("Edit"),
                            ),
                    )
                    .child(
                        div()
                            .id("btn-vars-drawer")
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .text_xs()
                            .cursor_pointer()
                            .border_1()
                            .border_color(if vars_open {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(BORDER_SUBTLE)
                            })
                            .bg(if vars_open {
                                rgb(0x1f3254)
                            } else {
                                rgb(BG_CARD)
                            })
                            .text_color(rgb(TEXT_PRIMARY))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.active_drawer = if app.active_drawer == ActiveDrawer::Variables
                                {
                                    ActiveDrawer::None
                                } else {
                                    ActiveDrawer::Variables
                                };
                                cx.notify();
                            }))
                            .child("{ } Variables"),
                    )
                    .child(
                        div()
                            .id("btn-templates-drawer")
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .text_xs()
                            .cursor_pointer()
                            .border_1()
                            .border_color(if tpls_open {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(BORDER_SUBTLE)
                            })
                            .bg(if tpls_open {
                                rgb(0x1f3254)
                            } else {
                                rgb(BG_CARD)
                            })
                            .text_color(rgb(TEXT_PRIMARY))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.active_drawer = if app.active_drawer == ActiveDrawer::Templates
                                {
                                    ActiveDrawer::None
                                } else {
                                    ActiveDrawer::Templates
                                };
                                cx.notify();
                            }))
                            .child("Templates"),
                    )
                    .child(
                        div()
                            .id("btn-keywords-drawer")
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .text_xs()
                            .cursor_pointer()
                            .border_1()
                            .border_color(if kw_open {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(BORDER_SUBTLE)
                            })
                            .bg(if kw_open {
                                rgb(0x1f3254)
                            } else {
                                rgb(BG_CARD)
                            })
                            .text_color(rgb(TEXT_PRIMARY))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.active_drawer = if app.active_drawer == ActiveDrawer::Keywords {
                                    ActiveDrawer::None
                                } else {
                                    ActiveDrawer::Keywords
                                };
                                cx.notify();
                            }))
                            .child("Keywords"),
                    )
                    .child(
                        div()
                            .id("btn-rename-drawer")
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .text_xs()
                            .cursor_pointer()
                            .border_1()
                            .border_color(if ren_open {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(BORDER_SUBTLE)
                            })
                            .bg(if ren_open {
                                rgb(0x1f3254)
                            } else {
                                rgb(BG_CARD)
                            })
                            .text_color(rgb(TEXT_PRIMARY))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.active_drawer = if app.active_drawer == ActiveDrawer::Rename {
                                    ActiveDrawer::None
                                } else {
                                    ActiveDrawer::Rename
                                };
                                cx.notify();
                            }))
                            .child("Rename"),
                    ),
            )
            // Center: Color Label Filter Dots + Star Rating Filter
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .px_2()
                            .py_1()
                            .rounded_full()
                            .bg(rgb(BG_CANVAS))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .children(ColorLabel::ALL.iter().skip(1).copied().map(|color| {
                                let active = self.filter_color == Some(color);
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "fcol-{color:?}"
                                    ))))
                                    .size(px(12.0))
                                    .rounded_full()
                                    .bg(rgb(color.rgb_hex()))
                                    .border_2()
                                    .border_color(if active {
                                        rgb(0xffffff)
                                    } else {
                                        rgb(BG_CANVAS)
                                    })
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        app.filter_color = if app.filter_color == Some(color) {
                                            None
                                        } else {
                                            Some(color)
                                        };
                                        cx.notify();
                                    }))
                            }))
                            .child(
                                div()
                                    .ml_1p5()
                                    .flex()
                                    .items_center()
                                    .gap(px(2.0))
                                    .children((1u8..=5).map(|star| {
                                        let active = self.filter_min_rating >= star;
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "fstar-{star}"
                                            ))))
                                            .text_xs()
                                            .cursor_pointer()
                                            .text_color(if active {
                                                rgb(ACCENT_STAR)
                                            } else {
                                                rgb(TEXT_MUTED)
                                            })
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                app.filter_min_rating =
                                                    if app.filter_min_rating == star {
                                                        0
                                                    } else {
                                                        star
                                                    };
                                                cx.notify();
                                            }))
                                            .child("★")
                                    })),
                            ),
                    )
                    // Sort selector + direction
                    .child(
                        div()
                            .id("btn-sort-dir")
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .bg(rgb(BG_CARD))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.sort_ascending = !app.sort_ascending;
                                cx.notify();
                            }))
                            .child(if self.sort_ascending { "↑" } else { "↓" }),
                    )
                    .child(
                        div()
                            .id("btn-sort-field")
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .bg(if self.sort_field == SortField::Similarity {
                                rgb(0x1f3254)
                            } else {
                                rgb(BG_CARD)
                            })
                            .border_1()
                            .border_color(if self.sort_field == SortField::Similarity {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(BORDER_SUBTLE)
                            })
                            .text_xs()
                            .text_color(rgb(TEXT_PRIMARY))
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, window, cx| {
                                let next = app.sort_field.next();
                                if next == SortField::Similarity {
                                    app.activate_similarity_sort(window, cx);
                                } else {
                                    app.sort_field = next;
                                    cx.notify();
                                }
                            }))
                            .child(if self.is_analyzing_similarity {
                                format!("Sim {}/{}", self.similarity_done, self.similarity_total)
                            } else {
                                self.sort_field.label().to_string()
                            }),
                    ),
            )
            // Right: Search + Export + Demo + Open Folder
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(div().w(px(148.0)).child(self.render_text_box(
                        InputFieldId::Search,
                        &self.search_input,
                        "Search metadata...",
                        false,
                        cx,
                    )))
                    .when(!self.photos.is_empty(), |row| {
                        row.child(
                            div()
                                .id("btn-export")
                                .px_2p5()
                                .py_1()
                                .rounded_sm()
                                .text_xs()
                                .cursor_pointer()
                                .border_1()
                                .border_color(if exp_open {
                                    rgb(0x93c5fd)
                                } else {
                                    rgb(ACCENT_BLUE)
                                })
                                .bg(rgb(ACCENT_BLUE))
                                .text_color(rgb(0xffffff))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.active_drawer =
                                        if app.active_drawer == ActiveDrawer::Export {
                                            ActiveDrawer::None
                                        } else {
                                            ActiveDrawer::Export
                                        };
                                    cx.notify();
                                }))
                                .child(if self.mode == ViewMode::Browser && sel_count > 1 {
                                    format!("Export ({sel_count})")
                                } else {
                                    "Export".to_string()
                                }),
                        )
                    })
                    .child(
                        div()
                            .id("btn-auto-advance")
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .text_xs()
                            .cursor_pointer()
                            .bg(if self.auto_advance {
                                rgb(0x2a3b2a)
                            } else {
                                rgb(BG_CARD)
                            })
                            .border_1()
                            .border_color(if self.auto_advance {
                                rgb(ACCENT_GREEN)
                            } else {
                                rgb(BORDER_SUBTLE)
                            })
                            .text_color(if self.auto_advance {
                                rgb(0x86efac)
                            } else {
                                rgb(TEXT_MUTED)
                            })
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.auto_advance = !app.auto_advance;
                                app.status_message = if app.auto_advance {
                                    "Auto-Advance ON: rating/labeling jumps to next photo"
                                        .to_string()
                                } else {
                                    "Auto-Advance OFF".to_string()
                                };
                                cx.notify();
                            }))
                            .child("Auto→"),
                    )
                    .child(
                        div()
                            .id("btn-demo")
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .text_xs()
                            .cursor_pointer()
                            .bg(rgb(BG_CARD))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .text_color(rgb(TEXT_SECONDARY))
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.load_demo_samples(window, cx);
                            }))
                            .child("Demo"),
                    )
                    .child(
                        div()
                            .id("btn-open-folder")
                            .px_2p5()
                            .py_1()
                            .rounded_sm()
                            .text_xs()
                            .cursor_pointer()
                            .bg(rgb(BG_CARD))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .text_color(rgb(TEXT_PRIMARY))
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.open_folder_picker(window, cx);
                            }))
                            .child("Open..."),
                    )
                    .child(
                        div()
                            .id("btn-shortcuts-help")
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .text_xs()
                            .cursor_pointer()
                            .bg(if self.show_shortcuts_help {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(BG_CARD)
                            })
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .text_color(rgb(TEXT_PRIMARY))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.show_shortcuts_help = !app.show_shortcuts_help;
                                cx.notify();
                            }))
                            .child("?"),
                    )
                    .child(
                        div()
                            .id("btn-toggle-inspector")
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .text_xs()
                            .cursor_pointer()
                            .bg(if self.show_inspector {
                                rgb(BG_CARD_HOVER)
                            } else {
                                rgb(BG_CARD)
                            })
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .text_color(rgb(TEXT_PRIMARY))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.show_inspector = !app.show_inspector;
                                cx.notify();
                            }))
                            .child("Inspector"),
                    ),
            )
    }

    // -------------------------------------------------------------------------
    // Left Sidebar: Favorites + Subfolders + Activity + Scopes + Technical EXIF
    // -------------------------------------------------------------------------

    fn render_left_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let primary_path = self
            .primary_index
            .and_then(|i| self.photos.get(i))
            .map(|e| e.path.clone());
        let tech = primary_path
            .as_ref()
            .and_then(|p| self.technical_map.get(p))
            .cloned()
            .unwrap_or_default();

        let scope_tab = |id: &'static str, label: &'static str, target: ScopeMode, cx: &mut Context<Self>| {
            let active = self.scope_mode == target;
            div()
                .id(id)
                .px_1p5()
                .py(px(1.0))
                .rounded_sm()
                .text_xs()
                .cursor_pointer()
                .text_color(if active {
                    rgb(TEXT_PRIMARY)
                } else {
                    rgb(TEXT_MUTED)
                })
                .bg(if active {
                    rgb(BG_CARD_HOVER)
                } else {
                    rgb(BG_SIDEBAR)
                })
                .on_click(cx.listener(move |app, _, window, cx| {
                    app.scope_mode = target;
                    if app.mode == ViewMode::Edit && app.working.is_some() {
                        app.reprocess_preview(window, cx);
                    } else {
                        app.refresh_scope_from_selection(window);
                        cx.notify();
                    }
                }))
                .child(label)
        };

        let tech_row = |label: &'static str, val: Option<String>| {
            val.map(|v| {
                div()
                    .flex()
                    .justify_between()
                    .gap_2()
                    .text_xs()
                    .child(div().text_color(rgb(TEXT_MUTED)).child(label))
                    .child(
                        div()
                            .text_color(rgb(TEXT_PRIMARY))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(v),
                    )
            })
        };

        let res_str = if tech.width > 0 && tech.height > 0 {
            Some(format!("{} × {}", tech.width, tech.height))
        } else {
            None
        };
        let size_str = if tech.file_size_bytes > 0 {
            if tech.file_size_bytes >= 1024 * 1024 {
                Some(format!(
                    "{:.1} MB",
                    tech.file_size_bytes as f64 / (1024.0 * 1024.0)
                ))
            } else {
                Some(format!("{} KB", tech.file_size_bytes / 1024))
            }
        } else {
            None
        };

        div()
            .w(px(236.0))
            .h_full()
            .flex_shrink_0()
            .bg(rgb(BG_SIDEBAR))
            .border_r_1()
            .border_color(rgb(BORDER_SUBTLE))
            .flex()
            .flex_col()
            .overflow_hidden()
            // Top section: Favorites + Subfolders
            .child(
                div()
                    .id("sidebar-folders")
                    .flex_1()
                    .overflow_y_scroll()
                    .p_2p5()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .mb_1()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .child("Favorites"),
                            )
                            .when_some(self.current_dir.clone(), |d, cur| {
                                let already = self.favorites.contains(&cur);
                                d.when(!already, |row| {
                                    row.child(
                                        div()
                                            .id("btn-pin-fav")
                                            .px_1p5()
                                            .rounded_sm()
                                            .text_xs()
                                            .text_color(rgb(ACCENT_BLUE))
                                            .cursor_pointer()
                                            .hover(|s| s.bg(rgb(BG_CARD)))
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                if !app.favorites.contains(&cur) {
                                                    app.favorites.push(cur.clone());
                                                    save_favorites(&app.favorites);
                                                    cx.notify();
                                                }
                                            }))
                                            .child("+ Pin"),
                                    )
                                })
                            }),
                    )
                    .children(self.favorites.iter().enumerate().map(|(i, fav)| {
                        let is_active = self.current_dir.as_ref() == Some(fav);
                        let name = fav
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or("/")
                            .to_string();
                        let path_clone = fav.clone();
                        div()
                            .id(ElementId::Name(SharedString::from(format!("fav-{i}"))))
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .text_xs()
                            .cursor_pointer()
                            .bg(if is_active {
                                rgb(0x23385c)
                            } else {
                                rgb(BG_SIDEBAR)
                            })
                            .hover(|s| s.bg(rgb(BG_CARD)))
                            .text_color(if is_active {
                                rgb(0xffffff)
                            } else {
                                rgb(TEXT_PRIMARY)
                            })
                            .on_click(cx.listener(move |app, _, window, cx| {
                                app.load_directory(path_clone.clone(), window, cx);
                            }))
                            .child(format!("▸  {name}"))
                    }))
                    .when(!self.subfolders.is_empty(), |col| {
                        col.child(
                            div()
                                .mt_2()
                                .mb_1()
                                .text_xs()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(TEXT_MUTED))
                                .child("Subfolders"),
                        )
                        .children(self.subfolders.iter().take(24).enumerate().map(
                            |(i, sub)| {
                                let name = sub
                                    .file_name()
                                    .and_then(|s| s.to_str())
                                    .unwrap_or("")
                                    .to_string();
                                let sub_clone = sub.clone();
                                div()
                                    .id(ElementId::Name(SharedString::from(format!("sub-{i}"))))
                                    .pl_4()
                                    .pr_2()
                                    .py(px(3.0))
                                    .rounded_sm()
                                    .text_xs()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgb(BG_CARD)))
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .on_click(cx.listener(move |app, _, window, cx| {
                                        app.load_directory(sub_clone.clone(), window, cx);
                                    }))
                                    .child(name)
                            },
                        ))
                    }),
            )
            // Bottom section: Activity + Live Scopes + Technical Metadata
            .child(
                div()
                    .border_t_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .p_2p5()
                    .flex()
                    .flex_col()
                    .gap_2()
                    // Activity row
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_xs()
                            .child(div().text_color(rgb(TEXT_SECONDARY)).child("Activity"))
                            .child(
                                div()
                                    .text_color(if self.activity_text == "Idle" {
                                        rgb(TEXT_MUTED)
                                    } else {
                                        rgb(ACCENT_ORANGE)
                                    })
                                    .child(self.activity_text.clone()),
                            ),
                    )
                    // Scopes selector + rendered waveform/parade
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(scope_tab("sc-wave", "Wave", ScopeMode::Waveform, cx))
                            .child(scope_tab("sc-parade", "Parade", ScopeMode::Parade, cx))
                            .child(scope_tab("sc-hist", "Hist", ScopeMode::Histogram, cx)),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(108.0))
                            .rounded_sm()
                            .overflow_hidden()
                            .bg(rgb(0x0e0e10))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(match &self.scope_image {
                                Some(sc) => img(sc.clone())
                                    .size_full()
                                    .object_fit(ObjectFit::Fill)
                                    .into_any_element(),
                                None => div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .child("No Scope")
                                    .into_any_element(),
                            }),
                    )
                    // Technical EXIF readout
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .children(tech_row("Camera", tech.camera))
                            .children(tech_row("Serial No.", tech.serial_number))
                            .children(tech_row("Lens", tech.lens))
                            .children(tech_row("Captured", tech.captured))
                            .children(tech_row("Modified", tech.modified))
                            .children(tech_row("Focal Length", tech.focal_length))
                            .children(tech_row("Aperture", tech.aperture))
                            .children(tech_row("Shutter", tech.shutter))
                            .children(tech_row("ISO", tech.iso.map(|v| v.to_string())))
                            .children(tech_row("White Bal.", tech.white_balance))
                            .children(tech_row("Resolution", res_str))
                            .children(tech_row(
                                "Bit Depth",
                                tech.bit_depth.map(|b| format!("{b}-bit")),
                            ))
                            .children(tech_row("Color Space", tech.color_space))
                            .children(tech_row("File Size", size_str)),
                    ),
            )
    }

    // -------------------------------------------------------------------------
    // Center: Face Recognition Strip + Browser Grid
    // -------------------------------------------------------------------------

    fn render_face_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.show_face_bar {
            return div()
                .h(px(28.0))
                .w_full()
                .px_3()
                .flex()
                .items_center()
                .justify_between()
                .bg(rgb(BG_SURFACE))
                .border_b_1()
                .border_color(rgb(BORDER_SUBTLE))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_MUTED))
                        .child(format!(
                            "Faces: {} clusters ({} named)",
                            self.face_db.clusters.iter().filter(|c| !c.ignored).count(),
                            self.face_db
                                .clusters
                                .iter()
                                .filter(|c| !c.ignored && c.name.is_some())
                                .count()
                        )),
                )
                .child(
                    div()
                        .id("btn-show-faces")
                        .text_xs()
                        .text_color(rgb(TEXT_SECONDARY))
                        .cursor_pointer()
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.show_face_bar = true;
                            cx.notify();
                        }))
                        .child("Show Faces ▾"),
                )
                .into_any_element();
        }

        let visible_clusters: Vec<_> = self
            .face_db
            .clusters
            .iter()
            .filter(|c| !c.ignored)
            .cloned()
            .collect();

        div()
            .h(px(94.0))
            .w_full()
            .px_3()
            .py_2()
            .flex()
            .items_center()
            .gap_3()
            .bg(rgb(BG_SURFACE))
            .border_b_1()
            .border_color(rgb(BORDER_SUBTLE))
            // Left controls: Faces scan + Apply
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_shrink_0()
                    .child(
                        div()
                            .id("btn-scan-faces")
                            .px_2p5()
                            .py_2()
                            .rounded_md()
                            .bg(rgb(BG_CARD))
                            .border_1()
                            .border_color(if self.is_scanning_faces {
                                rgb(ACCENT_ORANGE)
                            } else {
                                rgb(BORDER_SUBTLE)
                            })
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .cursor_pointer()
                            .flex()
                            .flex_col()
                            .items_center()
                            .text_xs()
                            .text_color(rgb(TEXT_PRIMARY))
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.scan_faces_in_folder(window, cx);
                            }))
                            .child(if self.is_scanning_faces {
                                "Scanning..."
                            } else {
                                "Scan Faces"
                            }),
                    )
                    .child(
                        div()
                            .id("btn-apply-faces")
                            .px_2p5()
                            .py_2()
                            .rounded_md()
                            .bg(rgb(BG_CARD))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .cursor_pointer()
                            .flex()
                            .flex_col()
                            .items_center()
                            .text_xs()
                            .text_color(rgb(TEXT_PRIMARY))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.apply_named_faces_to_metadata(cx);
                            }))
                            .child("Apply L→R"),
                    ),
            )
            // Middle: scrollable face cluster avatars
            .child(
                div()
                    .id("face-clusters-scroll")
                    .flex_1()
                    .h_full()
                    .overflow_x_scroll()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(visible_clusters.is_empty(), |row| {
                        row.child(
                            div()
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
                                .child("Click 'Scan Faces' to detect & group people across this folder, name clusters, then click 'Apply L→R' to populate Person Shown."),
                        )
                    })
                    .children(visible_clusters.into_iter().map(|cluster| {
                        let cid = cluster.id;
                        let is_filtered = self.filter_face_cluster == Some(cid);
                        let is_renaming =
                            self.active_input == Some(InputFieldId::RenameFaceCluster(cid));
                        let avatar = self.face_avatars.get(&cid).cloned();
                        let label = cluster
                            .name
                            .clone()
                            .unwrap_or_else(|| format!("Person #{cid}"));
                        let count = cluster.face_ids.len();

                        div()
                            .id(ElementId::Name(SharedString::from(format!(
                                "face-card-{cid}"
                            ))))
                            .w(px(96.0))
                            .flex_shrink_0()
                            .p_1()
                            .rounded_md()
                            .bg(if is_filtered {
                                rgb(0x23385c)
                            } else {
                                rgb(BG_CARD)
                            })
                            .border_1()
                            .border_color(if is_filtered {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(BORDER_SUBTLE)
                            })
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "face-av-{cid}"
                                    ))))
                                    .size(px(46.0))
                                    .rounded_full()
                                    .overflow_hidden()
                                    .bg(rgb(BG_CANVAS))
                                    .relative()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        app.filter_face_cluster =
                                            if app.filter_face_cluster == Some(cid) {
                                                None
                                            } else {
                                                Some(cid)
                                            };
                                        cx.notify();
                                    }))
                                    .child(match avatar {
                                        Some(av) => img(av)
                                            .size_full()
                                            .object_fit(ObjectFit::Cover)
                                            .into_any_element(),
                                        None => div()
                                            .size_full()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_xs()
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(format!("{count}"))
                                            .into_any_element(),
                                    })
                                    .child(
                                        div()
                                            .absolute()
                                            .bottom_0()
                                            .right_0()
                                            .px_1()
                                            .rounded_full()
                                            .bg(rgba(0x161618d0))
                                            .text_xs()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child(format!("{count}")),
                                    ),
                            )
                            .child(if is_renaming {
                                div()
                                    .w_full()
                                    .px_1()
                                    .rounded_sm()
                                    .bg(rgb(BG_INPUT))
                                    .border_1()
                                    .border_color(rgb(ACCENT_BLUE))
                                    .text_xs()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(self.face_rename_buf.display_with_caret(true))
                                    .into_any_element()
                            } else {
                                let name_for_edit = cluster.name.clone().unwrap_or_default();
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "face-lbl-{cid}"
                                    ))))
                                    .w_full()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_1()
                                    .child(
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "face-edit-{cid}"
                                            ))))
                                            .flex_1()
                                            .text_xs()
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_color(if cluster.name.is_some() {
                                                rgb(TEXT_PRIMARY)
                                            } else {
                                                rgb(TEXT_MUTED)
                                            })
                                            .cursor_text()
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                app.face_rename_buf
                                                    .set_value(name_for_edit.clone());
                                                app.active_input =
                                                    Some(InputFieldId::RenameFaceCluster(cid));
                                                cx.notify();
                                            }))
                                            .child(label),
                                    )
                                    .child(
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "face-ign-{cid}"
                                            ))))
                                            .text_xs()
                                            .text_color(rgb(TEXT_MUTED))
                                            .hover(|s| s.text_color(rgb(0xe5484d)))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                app.face_db.set_ignored(cid, true);
                                                if app.filter_face_cluster == Some(cid) {
                                                    app.filter_face_cluster = None;
                                                }
                                                if let Some(d) = &app.current_dir {
                                                    let _ = app.face_db.save(d);
                                                }
                                                cx.notify();
                                            }))
                                            .child("×"),
                                    )
                                    .into_any_element()
                            })
                    })),
            )
            // Right: Hide button
            .child(
                div()
                    .id("btn-hide-faces")
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .text_xs()
                    .text_color(rgb(TEXT_MUTED))
                    .hover(|s| s.text_color(rgb(TEXT_PRIMARY)))
                    .cursor_pointer()
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.show_face_bar = false;
                        cx.notify();
                    }))
                    .child("Hide ▴"),
            )
            .into_any_element()
    }

    fn render_browser_center(&self, cx: &mut Context<Self>) -> impl IntoElement {
        if self.photos.is_empty() {
            return div()
                .flex_1()
                .h_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .bg(rgb(BG_CANVAS))
                .child(
                    div()
                        .text_xl()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(TEXT_PRIMARY))
                        .child("Aagedal Photo Agent (Rust — macOS & Linux)"),
                )
                .child(
                    div()
                        .max_w(px(560.0))
                        .text_sm()
                        .text_color(rgb(TEXT_SECONDARY))
                        .child("Fast photojournalism culling, pure-Rust IPTC/XMP embedding (JPEG/PNG/RAW sidecars), metadata variables & templates, cross-platform face clustering, and non-destructive RAW/JXL editing."),
                )
                .child(
                    div()
                        .flex()
                        .gap_3()
                        .mt_2()
                        .child(
                            div()
                                .id("empty-open")
                                .px_4()
                                .py_2()
                                .rounded_md()
                                .bg(rgb(ACCENT_BLUE))
                                .text_sm()
                                .text_color(rgb(0xffffff))
                                .cursor_pointer()
                                .on_click(cx.listener(|app, _, window, cx| {
                                    app.open_folder_picker(window, cx);
                                }))
                                .child("Open Photo Folder"),
                        )
                        .child(
                            div()
                                .id("empty-demo")
                                .px_4()
                                .py_2()
                                .rounded_md()
                                .bg(rgb(BG_CARD))
                                .border_1()
                                .border_color(rgb(BORDER_SUBTLE))
                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                .text_sm()
                                .text_color(rgb(TEXT_PRIMARY))
                                .cursor_pointer()
                                .on_click(cx.listener(|app, _, window, cx| {
                                    app.load_demo_samples(window, cx);
                                }))
                                .child("Load Demo Assignment"),
                        ),
                )
                .into_any_element();
        }

        let visible = self.visible_indices();
        let card_w = self.grid_size.card_width();
        let thumb_h = self.grid_size.thumb_height();

        let size_btn = |id: &'static str, label: &'static str, target: GridSize, cx: &mut Context<Self>| {
            let active = self.grid_size == target;
            div()
                .id(id)
                .px_2()
                .py(px(2.0))
                .rounded_sm()
                .text_xs()
                .cursor_pointer()
                .bg(if active {
                    rgb(BG_CARD_HOVER)
                } else {
                    rgb(BG_SURFACE)
                })
                .text_color(if active {
                    rgb(TEXT_PRIMARY)
                } else {
                    rgb(TEXT_MUTED)
                })
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.grid_size = target;
                    cx.notify();
                }))
                .child(label)
        };

        let grid_width_cell = self.grid_width.clone();
        let grid = div()
            .id("browser-grid-scroll")
            .flex_1()
            .w_full()
            .overflow_y_scroll()
            .relative()
            .p_3()
            .bg(rgb(BG_CANVAS))
            .child(
                canvas(
                    move |bounds, _, _| {
                        let w: f32 = bounds.size.width.into();
                        if w > 100.0 {
                            grid_width_cell.set(w);
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .gap_3()
                    .children(visible.iter().copied().map(|idx| {
                        let entry = &self.photos[idx];
                        let is_selected = self.selected_indices.contains(&idx);
                        let is_primary = self.primary_index == Some(idx);
                        let meta = self.metadata_map.get(&entry.path);
                        let rating = meta.map(|m| m.rating).unwrap_or(0);
                        let color_label = meta.map(|m| m.color_label).unwrap_or(ColorLabel::None);
                        let has_meta = meta
                            .map(|m| m.has_saved_metadata || m.has_descriptive_content())
                            .unwrap_or(false);
                        let is_edited = self
                            .edits
                            .get(&entry.path)
                            .map(|e| !e.is_identity())
                            .unwrap_or(false);
                        let sim_badge = if self.sort_field == SortField::Similarity {
                            if self.similarity_ref.as_ref() == Some(&entry.path) {
                                Some(("REF".to_string(), true))
                            } else {
                                self.similarity_scores
                                    .get(&entry.path)
                                    .map(|&s| (format!("{:.0}%", s * 100.0), false))
                            }
                        } else {
                            None
                        };
                        let thumb = self.thumbnails.get(&entry.path);

                        div()
                            .id(ElementId::Name(SharedString::from(format!("card-{idx}"))))
                            .w(px(card_w))
                            .flex()
                            .flex_col()
                            .rounded_md()
                            .overflow_hidden()
                            .bg(if is_selected {
                                rgb(0x222c3d)
                            } else {
                                rgb(BG_CARD)
                            })
                            .border_2()
                            .border_color(if is_primary {
                                rgb(ACCENT_BLUE)
                            } else if is_selected {
                                rgb(0x60a5fa)
                            } else {
                                rgb(0x28282d)
                            })
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                                    app.active_input = None;
                                    app.context_menu = None;
                                    let cmd = ev.modifiers.platform || ev.modifiers.control;
                                    let shift = ev.modifiers.shift;
                                    if ev.click_count >= 2 && !cmd && !shift {
                                        app.open_in_editor(idx, window, cx);
                                    } else {
                                        app.select_photo(idx, cmd, shift, window, cx);
                                    }
                                }),
                            )
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                                    app.open_photo_context_menu(idx, ev.position, window, cx);
                                }),
                            )
                            // Thumbnail box
                            .child(
                                div()
                                    .w_full()
                                    .h(px(thumb_h))
                                    .bg(rgb(0x111113))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .relative()
                                    .child(match thumb {
                                        Some(t) => img(t.image.clone())
                                            .size_full()
                                            .object_fit(ObjectFit::Contain)
                                            .into_any_element(),
                                        None => div()
                                            .text_xs()
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(
                                                if self.failed_thumbnails.contains(&entry.path) {
                                                    "No Preview"
                                                } else {
                                                    "Loading..."
                                                },
                                            )
                                            .into_any_element(),
                                    })
                                    // Top-left format badge
                                    .child(
                                        div()
                                            .absolute()
                                            .top(px(5.0))
                                            .left(px(5.0))
                                            .px_1p5()
                                            .py(px(1.0))
                                            .rounded_sm()
                                            .bg(if entry.is_raw {
                                                rgba(0xd98a36d8)
                                            } else {
                                                rgba(0x28282dc8)
                                            })
                                            .text_color(rgb(0xffffff))
                                            .text_xs()
                                            .child(entry.extension.clone()),
                                    )
                                    // Top-right status badges (matching orange IPTC + green edit badges!)
                                    .child(
                                        div()
                                            .absolute()
                                            .top(px(6.0))
                                            .right(px(6.0))
                                            .flex()
                                            .flex_col()
                                            .gap_1()
                                            .when(has_meta, |col| {
                                                col.child(
                                                    div()
                                                        .size(px(16.0))
                                                        .rounded_full()
                                                        .bg(rgb(ACCENT_ORANGE))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .text_xs()
                                                        .text_color(rgb(0x111111))
                                                        .child("≡"),
                                                )
                                            })
                                            .when(is_edited, |col| {
                                                col.child(
                                                    div()
                                                        .size(px(16.0))
                                                        .rounded_full()
                                                        .bg(rgb(ACCENT_GREEN))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .text_xs()
                                                        .text_color(rgb(0xffffff))
                                                        .child("✎"),
                                                )
                                            }),
                                    )
                                    .when_some(sim_badge, |box_el, (label, is_ref)| {
                                        box_el.child(
                                            div()
                                                .absolute()
                                                .bottom(px(5.0))
                                                .left(px(5.0))
                                                .px_1p5()
                                                .py(px(1.0))
                                                .rounded_sm()
                                                .bg(if is_ref {
                                                    rgba(0x3b82f6e0)
                                                } else {
                                                    rgba(0x141418d8)
                                                })
                                                .text_color(rgb(0xffffff))
                                                .text_xs()
                                                .child(label),
                                        )
                                    }),
                            )
                            // Filename + Stars + Color Pill footer
                            .child(
                                div()
                                    .px_2()
                                    .py_1p5()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .child(entry.file_name.clone()),
                                    )
                                    .child(
                                        div()
                                            .h(px(14.0))
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(1.0))
                                                    .children((1u8..=5).map(|s| {
                                                        let lit = rating >= s;
                                                        div()
                                                            .text_xs()
                                                            .text_color(if lit {
                                                                rgb(ACCENT_STAR)
                                                            } else {
                                                                rgb(0x3a3a42)
                                                            })
                                                            .child("★")
                                                    })),
                                            )
                                            .when(color_label != ColorLabel::None, |row| {
                                                row.child(
                                                    div()
                                                        .w(px(28.0))
                                                        .h(px(8.0))
                                                        .rounded_sm()
                                                        .bg(rgb(color_label.rgb_hex())),
                                                )
                                            }),
                                    ),
                            )
                    })),
            );

        let footer = div()
            .h(px(30.0))
            .w_full()
            .px_3()
            .bg(rgb(BG_SURFACE))
            .border_t_1()
            .border_color(rgb(BORDER_SUBTLE))
            .flex()
            .items_center()
            .justify_between()
            .text_xs()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(format!(
                        "{} images  •  {} selected",
                        visible.len(),
                        self.selected_indices.len()
                    ))
                    .child(
                        div()
                            .id("btn-sel-all")
                            .text_color(rgb(ACCENT_BLUE))
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.select_all_visible(window, cx);
                            }))
                            .child("Select All"),
                    )
                    .when(
                        self.filter_color.is_some()
                            || self.filter_min_rating > 0
                            || self.filter_face_cluster.is_some()
                            || self.quick_filter != QuickFilter::All
                            || !self.search_input.value.is_empty(),
                        |row| {
                            row.child(
                                div()
                                    .id("btn-clear-filters")
                                    .text_color(rgb(ACCENT_ORANGE))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.filter_color = None;
                                        app.filter_min_rating = 0;
                                        app.filter_face_cluster = None;
                                        app.quick_filter = QuickFilter::All;
                                        app.search_input.clear();
                                        cx.notify();
                                    }))
                                    .child("Clear Filters"),
                            )
                        },
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .children(QuickFilter::ALL.into_iter().map(|qf| {
                                let active = self.quick_filter == qf;
                                div()
                                    .id(ElementId::Name(SharedString::from(format!("qf-{qf:?}"))))
                                    .px_1p5()
                                    .py(px(1.0))
                                    .rounded_sm()
                                    .cursor_pointer()
                                    .bg(if active {
                                        rgb(0x23385c)
                                    } else {
                                        rgb(BG_SURFACE)
                                    })
                                    .text_color(if active {
                                        rgb(0x93c5fd)
                                    } else {
                                        rgb(TEXT_MUTED)
                                    })
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        app.quick_filter = qf;
                                        cx.notify();
                                    }))
                                    .child(qf.label())
                            })),
                    )
                    .child(
                        div()
                            .id("btn-find-similar")
                            .px_2()
                            .py(px(1.0))
                            .rounded_sm()
                            .cursor_pointer()
                            .bg(if self.sort_field == SortField::Similarity {
                                rgb(0x23385c)
                            } else {
                                rgb(BG_CARD)
                            })
                            .border_1()
                            .border_color(if self.sort_field == SortField::Similarity {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(BORDER_SUBTLE)
                            })
                            .text_color(if self.sort_field == SortField::Similarity {
                                rgb(0x93c5fd)
                            } else {
                                rgb(TEXT_SECONDARY)
                            })
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.activate_similarity_sort(window, cx);
                            }))
                            .child("≈ Similar"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(div().text_color(rgb(TEXT_MUTED)).mr_1().child("Size:"))
                            .child(size_btn("gs-s", "S", GridSize::Small, cx))
                            .child(size_btn("gs-m", "M", GridSize::Medium, cx))
                            .child(size_btn("gs-l", "L", GridSize::Large, cx)),
                    ),
            );

        div()
            .flex_1()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(self.render_face_bar(cx))
            .child(grid)
            .child(footer)
            .into_any_element()
    }

    // -------------------------------------------------------------------------
    // Right Inspector: Metadata Mode (matching Screenshot 1)
    // -------------------------------------------------------------------------

    fn render_metadata_inspector(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let sel_count = self.selected_indices.len();
        let primary_meta = self
            .primary_index
            .and_then(|i| self.photos.get(i))
            .and_then(|e| self.metadata_map.get(&e.path));
        let cur_rating = primary_meta.map(|m| m.rating).unwrap_or(0);
        let cur_color = primary_meta
            .map(|m| m.color_label)
            .unwrap_or(ColorLabel::None);

        let field_header = |label: &'static str, var_target: Option<InputFieldId>, cx: &mut Context<Self>| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .mt_1()
                .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child(label))
                .when_some(var_target, |row, target| {
                    row.child(
                        div()
                            .id(ElementId::Name(SharedString::from(format!(
                                "varbtn-{target:?}"
                            ))))
                            .px_1()
                            .rounded_sm()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)).text_color(rgb(TEXT_PRIMARY)))
                            .cursor_pointer()
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.variable_target_field = target;
                                app.active_drawer = ActiveDrawer::Variables;
                                cx.notify();
                            }))
                            .child("{ }"),
                    )
                })
        };

        div()
            .id("metadata-inspector")
            .w(px(332.0))
            .h_full()
            .flex_shrink_0()
            .bg(rgb(BG_SIDEBAR))
            .border_l_1()
            .border_color(rgb(BORDER_SUBTLE))
            .overflow_y_scroll()
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            // Top bar: Star rating + Color label dots
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pb_2()
                    .border_b_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .children((1u8..=5).map(|star| {
                                let lit = cur_rating >= star;
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "set-star-{star}"
                                    ))))
                                    .text_sm()
                                    .cursor_pointer()
                                    .text_color(if lit {
                                        rgb(ACCENT_STAR)
                                    } else {
                                        rgb(TEXT_MUTED)
                                    })
                                    .on_click(cx.listener(move |app, _, window, cx| {
                                        app.set_rating_for_selection(star, window, cx);
                                    }))
                                    .child("★")
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .children(ColorLabel::ALL.iter().skip(1).copied().map(|col| {
                                let active = cur_color == col;
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "set-col-{col:?}"
                                    ))))
                                    .size(px(12.0))
                                    .rounded_full()
                                    .bg(rgb(col.rgb_hex()))
                                    .border_2()
                                    .border_color(if active {
                                        rgb(0xffffff)
                                    } else {
                                        rgb(BG_SIDEBAR)
                                    })
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |app, _, window, cx| {
                                        app.set_color_for_selection(col, window, cx);
                                    }))
                            })),
                    ),
            )
            // Batch Apply + Expand Variables + Copy/Paste
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .id("btn-apply-meta")
                            .flex_1()
                            .py_1p5()
                            .rounded_sm()
                            .bg(if self.form.dirty || sel_count > 1 {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(BG_CARD)
                            })
                            .text_xs()
                            .text_color(rgb(0xffffff))
                            .flex()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.apply_form_to_selection(false, cx);
                            }))
                            .child(if sel_count > 1 {
                                format!("Apply to {sel_count} Selected")
                            } else if self.form.dirty {
                                "Save IPTC / XMP *".to_string()
                            } else {
                                "Save IPTC / XMP".to_string()
                            }),
                    )
                    .child(
                        div()
                            .id("btn-expand-vars")
                            .px_2()
                            .py_1p5()
                            .rounded_sm()
                            .bg(rgb(BG_CARD))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .text_xs()
                            .text_color(rgb(TEXT_PRIMARY))
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.apply_form_to_selection(true, cx);
                            }))
                            .child("Expand {}"),
                    )
                    .child(
                        div()
                            .id("btn-copy-meta")
                            .px_1p5()
                            .py_1p5()
                            .rounded_sm()
                            .bg(rgb(BG_CARD))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.copied_metadata = Some(app.form.to_snapshot_metadata());
                                app.status_message = "Copied metadata to clipboard".to_string();
                                cx.notify();
                            }))
                            .child("Copy"),
                    )
                    .when(self.copied_metadata.is_some(), |row| {
                        row.child(
                            div()
                                .id("btn-paste-meta")
                                .px_1p5()
                                .py_1p5()
                                .rounded_sm()
                                .bg(rgb(BG_CARD))
                                .border_1()
                                .border_color(rgb(ACCENT_GREEN))
                                .text_xs()
                                .text_color(rgb(TEXT_PRIMARY))
                                .cursor_pointer()
                                .on_click(cx.listener(|app, _, _, cx| {
                                    if let Some(m) = app.copied_metadata.clone() {
                                        app.form.load_from(&m);
                                        app.form.dirty = true;
                                        app.apply_form_to_selection(false, cx);
                                    }
                                }))
                                .child("Paste"),
                        )
                    }),
            )
            .when(sel_count > 1, |col| {
                col.child(
                    div()
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .bg(rgb(0x1e2c45))
                        .text_xs()
                        .text_color(rgb(0x93c5fd))
                        .child(format!(
                            "Batch mode ({sel_count} photos): non-empty fields & added tags apply to all selected."
                        )),
                )
            })
            // Section Title
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_PRIMARY))
                            .child("Metadata </>"),
                    )
                    .child(
                        div()
                            .id("btn-revert-meta")
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .hover(|s| s.text_color(rgb(TEXT_PRIMARY)))
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.sync_form_from_selection();
                                cx.notify();
                            }))
                            .child("Revert"),
                    ),
            )
            // Headline
            .child(field_header("Headline", Some(InputFieldId::Headline), cx))
            .child(self.render_text_box(
                InputFieldId::Headline,
                &self.form.headline,
                "Enter headline",
                false,
                cx,
            ))
            // Description
            .child(field_header(
                "Description",
                Some(InputFieldId::Description),
                cx,
            ))
            .child(self.render_text_box(
                InputFieldId::Description,
                &self.form.description,
                "{dateCaptured:YYYY-MM-DD}, {city}: {personsLeftToRight}",
                true,
                cx,
            ))
            // Keywords chips + add input
            .child(field_header("Keywords", None, cx))
            .when(!self.form.keywords.is_empty(), |col| {
                col.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .children(self.form.keywords.iter().enumerate().map(|(i, kw)| {
                            div()
                                .px_2()
                                .py(px(2.0))
                                .rounded_full()
                                .bg(rgb(BG_CARD))
                                .border_1()
                                .border_color(rgb(BORDER_SUBTLE))
                                .flex()
                                .items_center()
                                .gap_1()
                                .text_xs()
                                .text_color(rgb(TEXT_PRIMARY))
                                .child(kw.clone())
                                .child(
                                    div()
                                        .id(ElementId::Name(SharedString::from(format!(
                                            "rm-kw-{i}"
                                        ))))
                                        .text_color(rgb(TEXT_MUTED))
                                        .hover(|s| s.text_color(rgb(0xe5484d)))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |app, _, _, cx| {
                                            if i < app.form.keywords.len() {
                                                app.form.keywords.remove(i);
                                                app.form.dirty = true;
                                                cx.notify();
                                            }
                                        }))
                                        .child("×"),
                                )
                        })),
                )
            })
            .child(self.render_text_box(
                InputFieldId::AddKeyword,
                &self.form.add_keyword,
                "Add keyword (press Enter)",
                false,
                cx,
            ))
            // Person Shown chips + add input
            .child(field_header("Person Shown", None, cx))
            .when(!self.form.person_shown.is_empty(), |col| {
                col.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .children(self.form.person_shown.iter().enumerate().map(|(i, person)| {
                            div()
                                .px_2()
                                .py(px(2.0))
                                .rounded_full()
                                .bg(rgb(0x28233a))
                                .border_1()
                                .border_color(rgb(0x5b4699))
                                .flex()
                                .items_center()
                                .gap_1()
                                .text_xs()
                                .text_color(rgb(TEXT_PRIMARY))
                                .child(person.clone())
                                .child(
                                    div()
                                        .id(ElementId::Name(SharedString::from(format!(
                                            "rm-per-{i}"
                                        ))))
                                        .text_color(rgb(TEXT_MUTED))
                                        .hover(|s| s.text_color(rgb(0xe5484d)))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |app, _, _, cx| {
                                            if i < app.form.person_shown.len() {
                                                app.form.person_shown.remove(i);
                                                app.form.dirty = true;
                                                cx.notify();
                                            }
                                        }))
                                        .child("×"),
                                )
                        })),
                )
            })
            .child(self.render_text_box(
                InputFieldId::AddPerson,
                &self.form.add_person,
                "Add person name (press Enter)",
                false,
                cx,
            ))
            // Copyright
            .child(field_header("Copyright", Some(InputFieldId::Copyright), cx))
            .child(self.render_text_box(
                InputFieldId::Copyright,
                &self.form.copyright,
                "© {year} Name / Agency",
                false,
                cx,
            ))
            // Creator
            .child(field_header("Creator", Some(InputFieldId::Creator), cx))
            .child(self.render_text_box(
                InputFieldId::Creator,
                &self.form.creator,
                "Separate multiple creators with semicolons",
                false,
                cx,
            ))
            // Rights Usage Terms
            .child(field_header(
                "Rights Usage Terms",
                Some(InputFieldId::RightsUsageTerms),
                cx,
            ))
            .child(self.render_text_box(
                InputFieldId::RightsUsageTerms,
                &self.form.rights_usage_terms,
                "Enter permitted uses or restrictions",
                false,
                cx,
            ))
            // Collapsible: Creator Contact Information
            .child(
                div()
                    .id("toggle-contact")
                    .mt_1()
                    .py_1()
                    .text_xs()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(rgb(TEXT_PRIMARY))
                    .cursor_pointer()
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.expand_contact = !app.expand_contact;
                        cx.notify();
                    }))
                    .child(if self.expand_contact {
                        "▾ Creator Contact Information"
                    } else {
                        "▸ Creator Contact Information"
                    }),
            )
            .when(self.expand_contact, |col| {
                col.child(
                    div()
                        .pl_2()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(self.render_text_box(
                            InputFieldId::Credit,
                            &self.form.credit,
                            "Credit / Agency",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::Source,
                            &self.form.source,
                            "Source",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::ContactEmail,
                            &self.form.contact_email,
                            "Email",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::ContactPhone,
                            &self.form.contact_phone,
                            "Phone",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::ContactWebsite,
                            &self.form.contact_website,
                            "Website",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::ContactCity,
                            &self.form.contact_city,
                            "Contact City",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::ContactCountry,
                            &self.form.contact_country,
                            "Contact Country",
                            false,
                            cx,
                        )),
                )
            })
            // Collapsible: Location Created
            .child(
                div()
                    .id("toggle-loc-created")
                    .py_1()
                    .text_xs()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(rgb(TEXT_PRIMARY))
                    .cursor_pointer()
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.expand_loc_created = !app.expand_loc_created;
                        cx.notify();
                    }))
                    .child(if self.expand_loc_created {
                        "▾ Location Created"
                    } else {
                        "▸ Location Created"
                    }),
            )
            .when(self.expand_loc_created, |col| {
                col.child(
                    div()
                        .pl_2()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(self.render_text_box(
                            InputFieldId::LocCreatedSublocation,
                            &self.form.loc_created_sublocation,
                            "Sublocation / Venue",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::LocCreatedCity,
                            &self.form.loc_created_city,
                            "City",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::LocCreatedState,
                            &self.form.loc_created_state,
                            "State / Province",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::LocCreatedCountry,
                            &self.form.loc_created_country,
                            "Country",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::LocCreatedCountryCode,
                            &self.form.loc_created_country_code,
                            "Country ISO Code (e.g. NOR)",
                            false,
                            cx,
                        )),
                )
            })
            // Collapsible: Location Shown
            .child(
                div()
                    .id("toggle-loc-shown")
                    .py_1()
                    .text_xs()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(rgb(TEXT_PRIMARY))
                    .cursor_pointer()
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.expand_loc_shown = !app.expand_loc_shown;
                        cx.notify();
                    }))
                    .child(if self.expand_loc_shown {
                        "▾ Location Shown"
                    } else {
                        "▸ Location Shown"
                    }),
            )
            .when(self.expand_loc_shown, |col| {
                col.child(
                    div()
                        .pl_2()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(self.render_text_box(
                            InputFieldId::LocShownSublocation,
                            &self.form.loc_shown_sublocation,
                            "Sublocation Shown",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::LocShownCity,
                            &self.form.loc_shown_city,
                            "City Shown",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::LocShownState,
                            &self.form.loc_shown_state,
                            "State Shown",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::LocShownCountry,
                            &self.form.loc_shown_country,
                            "Country Shown",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::LocShownCountryCode,
                            &self.form.loc_shown_country_code,
                            "Country ISO Code",
                            false,
                            cx,
                        )),
                )
            })
            // Digital Source Type selector (IPTC NewsCodes)
            .child(field_header("Digital Source Type", None, cx))
            .child(
                div()
                    .id("btn-digital-source")
                    .w_full()
                    .px_2()
                    .py_1p5()
                    .rounded_sm()
                    .bg(rgb(BG_CARD))
                    .border_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_xs()
                    .text_color(rgb(TEXT_PRIMARY))
                    .cursor_pointer()
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.form.digital_source_type = app.form.digital_source_type.next();
                        app.form.dirty = true;
                        cx.notify();
                    }))
                    .child(self.form.digital_source_type.label())
                    .child(div().text_color(rgb(TEXT_MUTED)).child("⇅")),
            )
            // GPS Coordinates
            .child(field_header("GPS Location", None, cx))
            .child(
                div()
                    .flex()
                    .gap_1p5()
                    .child(div().flex_1().child(self.render_text_box(
                        InputFieldId::GpsLat,
                        &self.form.gps_lat,
                        "Lat (e.g. 59.9139)",
                        false,
                        cx,
                    )))
                    .child(div().flex_1().child(self.render_text_box(
                        InputFieldId::GpsLon,
                        &self.form.gps_lon,
                        "Lon (e.g. 10.7522)",
                        false,
                        cx,
                    ))),
            )
    }

    // -------------------------------------------------------------------------
    // Edit Mode: Viewport + Filmstrip + Edit Inspector (matching Screenshot 2)
    // -------------------------------------------------------------------------

    fn render_slider(&self, param: SliderParam, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = self.current_edits();
        let value = param.get(&settings);
        let (min, max) = param.range();
        let norm = ((value - min) / (max - min)).clamp(0.0, 1.0);
        let center = (0.0 - min) / (max - min);
        let is_non_zero = value.abs() > 1e-3;
        let bounds_cell = self.slider_bounds[&param].clone();
        let bounds_for_down = bounds_cell.clone();

        let fill_left = norm.min(center);
        let fill_width = (norm - center).abs();

        let track_color = match param.track_tint() {
            Some((left_c, right_c)) => {
                if value < 0.0 {
                    left_c
                } else if value > 0.0 {
                    right_c
                } else {
                    ACCENT_BLUE
                }
            }
            None => ACCENT_BLUE,
        };

        div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .py(px(2.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .id(ElementId::Name(SharedString::from(format!(
                                "sl-lbl-{param:?}"
                            ))))
                            .text_xs()
                            .text_color(if is_non_zero {
                                rgb(TEXT_PRIMARY)
                            } else {
                                rgb(TEXT_SECONDARY)
                            })
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                                    if ev.click_count >= 2 {
                                        app.update_current_edits(
                                            |s| param.set(s, 0.0),
                                            true,
                                            window,
                                            cx,
                                        );
                                    }
                                }),
                            )
                            .child(param.label()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "sl-dec-{param:?}"
                                    ))))
                                    .px_1()
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .hover(|s| s.text_color(rgb(TEXT_PRIMARY)))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |app, _, window, cx| {
                                        let cur = param.get(&app.current_edits());
                                        app.update_current_edits(
                                            |s| param.set(s, cur - param.step()),
                                            true,
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child("-"),
                            )
                            .child(
                                div()
                                    .w(px(38.0))
                                    .text_xs()
                                    .text_color(if is_non_zero {
                                        rgb(TEXT_PRIMARY)
                                    } else {
                                        rgb(TEXT_MUTED)
                                    })
                                    .child(param.format_value(value)),
                            )
                            .child(
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "sl-inc-{param:?}"
                                    ))))
                                    .px_1()
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .hover(|s| s.text_color(rgb(TEXT_PRIMARY)))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |app, _, window, cx| {
                                        let cur = param.get(&app.current_edits());
                                        app.update_current_edits(
                                            |s| param.set(s, cur + param.step()),
                                            true,
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child("+"),
                            ),
                    ),
            )
            .child(
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "sl-trk-{param:?}"
                    ))))
                    .h(px(16.0))
                    .w_full()
                    .relative()
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                            if ev.click_count >= 2 {
                                app.update_current_edits(|s| param.set(s, 0.0), true, window, cx);
                                return;
                            }
                            let b = bounds_for_down.get();
                            app.drag_start_edits = Some(app.current_edits());
                            app.active_drag = Some(ActiveSliderDrag { param, bounds: b });
                            app.apply_slider_pointer(param, b, ev.position.x, false, window, cx);
                        }),
                    )
                    .child(
                        canvas(
                            move |bounds, _, _| {
                                bounds_cell.set(bounds);
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(3.0))
                            .rounded_full()
                            .bg(rgb(0x363640))
                            .relative()
                            .child(
                                div()
                                    .absolute()
                                    .top(px(-2.0))
                                    .left(relative(center))
                                    .w(px(1.0))
                                    .h(px(7.0))
                                    .bg(rgb(0x5a5a68)),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .bottom_0()
                                    .left(relative(fill_left))
                                    .w(relative(fill_width))
                                    .rounded_full()
                                    .bg(rgb(track_color)),
                            ),
                    )
                    .child(
                        div()
                            .absolute()
                            .left(relative(norm))
                            .ml(px(-5.0))
                            .size(px(10.0))
                            .rounded_full()
                            .bg(rgb(0xf2f2f7))
                            .border_1()
                            .border_color(rgb(0x161618)),
                    ),
            )
    }

    fn render_tone_curve_widget(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let curve = self.current_edits().tone_curve;
        let labels = ["Blk", "Shd", "Mid", "Hi", "Wht"];

        div()
            .p_2()
            .rounded_md()
            .bg(rgb(BG_CANVAS))
            .border_1()
            .border_color(rgb(BORDER_SUBTLE))
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .h(px(78.0))
                    .w_full()
                    .flex()
                    .items_end()
                    .justify_between()
                    .gap_2()
                    .children((0..5).map(|i| {
                        let v = curve[i].clamp(0.0, 1.0);
                        let bar_h = (v * 64.0).clamp(4.0, 64.0);
                        div()
                            .flex_1()
                            .h_full()
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_end()
                            .gap_1()
                            .child(
                                div()
                                    .w(px(10.0))
                                    .h(px(bar_h))
                                    .rounded_sm()
                                    .bg(rgb(ACCENT_BLUE)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "tc-dn-{i}"
                                            ))))
                                            .px_1()
                                            .rounded_sm()
                                            .bg(rgb(BG_CARD))
                                            .text_xs()
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |app, _, window, cx| {
                                                app.update_current_edits(
                                                    |s| {
                                                        s.tone_curve[i] =
                                                            (s.tone_curve[i] - 0.04).clamp(0.0, 1.0);
                                                    },
                                                    true,
                                                    window,
                                                    cx,
                                                );
                                            }))
                                            .child("-"),
                                    )
                                    .child(
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "tc-up-{i}"
                                            ))))
                                            .px_1()
                                            .rounded_sm()
                                            .bg(rgb(BG_CARD))
                                            .text_xs()
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |app, _, window, cx| {
                                                app.update_current_edits(
                                                    |s| {
                                                        s.tone_curve[i] =
                                                            (s.tone_curve[i] + 0.04).clamp(0.0, 1.0);
                                                    },
                                                    true,
                                                    window,
                                                    cx,
                                                );
                                            }))
                                            .child("+"),
                                    ),
                            )
                            .child(div().text_xs().text_color(rgb(TEXT_MUTED)).child(labels[i]))
                    })),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .text_xs()
                    .child(
                        div()
                            .text_color(rgb(TEXT_MUTED))
                            .child("5-point RGB Spline"),
                    )
                    .child(
                        div()
                            .id("btn-reset-curve")
                            .text_color(rgb(ACCENT_BLUE))
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.update_current_edits(
                                    |s| s.tone_curve = DEFAULT_TONE_CURVE,
                                    true,
                                    window,
                                    cx,
                                );
                            }))
                            .child("Reset Curve"),
                    ),
            )
    }

    // -------------------------------------------------------------------------
    // Loupe View (Full-Screen Fast Culling) & Side-by-Side Compare View
    // -------------------------------------------------------------------------

    fn render_loupe_center(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let visible = self.visible_indices();
        let primary = self
            .primary_index
            .or_else(|| visible.first().copied());
        let Some(idx) = primary else {
            return div()
                .flex_1()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgb(BG_CANVAS))
                .text_sm()
                .text_color(rgb(TEXT_MUTED))
                .child("No photo selected")
                .into_any_element();
        };

        let entry = &self.photos[idx];
        let meta = self.metadata_map.get(&entry.path);
        let tech = self.technical_map.get(&entry.path);
        let rating = meta.map(|m| m.rating).unwrap_or(0);
        let color_label = meta.map(|m| m.color_label).unwrap_or(ColorLabel::None);
        let headline = meta
            .map(|m| m.headline.trim())
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let pos_in_visible = visible.iter().position(|&v| v == idx).unwrap_or(0) + 1;

        let cached_preview = if self.show_before {
            self.rendered_preview
                .clone()
                .map(|arc| (0u32, 0u32, arc))
        } else {
            self.preview_cache.get(&entry.path).cloned()
        };
        let fallback_thumb = self
            .thumbnails
            .get(&entry.path)
            .map(|t| (t.width, t.height, t.image.clone()));
        let active_img = cached_preview.or(fallback_thumb);

        let vp_size_cell = self.loupe_viewport_size.clone();
        let (vp_w, vp_h) = self.loupe_viewport_size.get();
        let zoomed = self.zoom_level > 1.05;

        // Compute exact fitted dimensions for pixel-accurate face bounding boxes
        let (img_w, img_h) = active_img
            .as_ref()
            .filter(|(w, h, _)| *w > 0 && *h > 0)
            .map(|(w, h, _)| (*w as f32, *h as f32))
            .or_else(|| {
                tech.filter(|t| t.width > 0 && t.height > 0)
                    .map(|t| (t.width as f32, t.height as f32))
            })
            .unwrap_or((3.0, 2.0));
        let avail_w = (vp_w - 32.0).max(120.0);
        let avail_h = (vp_h - 32.0).max(120.0);
        let fit_scale = (avail_w / img_w).min(avail_h / img_h);
        let fit_w = (img_w * fit_scale).max(64.0);
        let fit_h = (img_h * fit_scale).max(64.0);

        let cluster_names: HashMap<u64, String> = self
            .face_db
            .clusters
            .iter()
            .filter(|c| !c.ignored)
            .map(|c| {
                (
                    c.id,
                    c.name
                        .clone()
                        .unwrap_or_else(|| format!("Person #{}", c.id)),
                )
            })
            .collect();
        let face_overlays: Vec<(crate::faces::FaceBox, String)> = if self.show_face_boxes && !zoomed
        {
            self.face_db
                .detections
                .iter()
                .filter(|d| d.photo_name == entry.file_name)
                .filter_map(|d| {
                    let lbl = cluster_names.get(&d.cluster_id)?.clone();
                    Some((d.bbox, lbl))
                })
                .collect()
        } else {
            Vec::new()
        };

        let exif_summary = tech.map(|t| t.exif_line()).unwrap_or_default();
        let camera_str = tech.and_then(|t| t.camera.clone()).unwrap_or_default();

        let viewport = div()
            .id("loupe-viewport")
            .flex_1()
            .w_full()
            .bg(rgb(0x0f0f11))
            .relative()
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .cursor(if zoomed {
                gpui::CursorStyle::OpenHand
            } else {
                gpui::CursorStyle::PointingHand
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|app, ev: &MouseDownEvent, _, cx| {
                    app.context_menu = None;
                    if ev.click_count >= 2 {
                        app.toggle_zoom(cx);
                    } else if app.zoom_level > 1.05 {
                        let mx: f32 = ev.position.x.into();
                        let my: f32 = ev.position.y.into();
                        app.pan_drag_start = Some((mx, my, app.pan_x, app.pan_y));
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                    app.open_photo_context_menu(idx, ev.position, window, cx);
                }),
            )
            .child(
                canvas(
                    move |bounds, _, _| {
                        let w: f32 = bounds.size.width.into();
                        let h: f32 = bounds.size.height.into();
                        if w > 64.0 && h > 64.0 {
                            vp_size_cell.set((w, h));
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .child(match active_img {
                Some((_, _, img_arc)) => {
                    if zoomed {
                        div()
                            .w(px(fit_w * self.zoom_level))
                            .h(px(fit_h * self.zoom_level))
                            .flex_shrink_0()
                            .ml(px(self.pan_x))
                            .mt(px(self.pan_y))
                            .child(img(img_arc).size_full().object_fit(ObjectFit::Contain))
                            .into_any_element()
                    } else {
                        div()
                            .w(px(fit_w))
                            .h(px(fit_h))
                            .relative()
                            .child(img(img_arc).size_full().object_fit(ObjectFit::Contain))
                            .children(face_overlays.into_iter().map(|(bbox, name)| {
                                div()
                                    .absolute()
                                    .left(relative(bbox.x))
                                    .top(relative(bbox.y))
                                    .w(relative(bbox.w))
                                    .h(relative(bbox.h))
                                    .border_2()
                                    .border_color(rgb(ACCENT_ORANGE))
                                    .rounded_sm()
                                    .child(
                                        div()
                                            .absolute()
                                            .bottom(px(-18.0))
                                            .left_0()
                                            .px_1p5()
                                            .py(px(1.0))
                                            .rounded_sm()
                                            .bg(rgba(0x161618e6))
                                            .text_xs()
                                            .whitespace_nowrap()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child(name),
                                    )
                            }))
                            .into_any_element()
                    }
                }
                None => div()
                    .text_sm()
                    .text_color(rgb(TEXT_MUTED))
                    .child("Loading preview...")
                    .into_any_element(),
            })
            // Top-left status badges (Before/After, Zoom, Auto-Advance)
            .child(
                div()
                    .absolute()
                    .top(px(12.0))
                    .left(px(12.0))
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(self.show_before, |row| {
                        row.child(
                            div()
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .bg(rgba(0x141416d8))
                                .border_1()
                                .border_color(rgb(ACCENT_ORANGE))
                                .text_xs()
                                .text_color(rgb(TEXT_PRIMARY))
                                .child("ORIGINAL (Before)"),
                        )
                    })
                    .when(zoomed, |row| {
                        row.child(
                            div()
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .bg(rgba(0x141416d8))
                                .border_1()
                                .border_color(rgb(ACCENT_BLUE))
                                .text_xs()
                                .text_color(rgb(TEXT_PRIMARY))
                                .child(format!("{:.0}% • Drag to pan", self.zoom_level * 100.0)),
                        )
                    })
                    .when(self.auto_advance, |row| {
                        row.child(
                            div()
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .bg(rgba(0x1b2e1ee0))
                                .border_1()
                                .border_color(rgb(ACCENT_GREEN))
                                .text_xs()
                                .text_color(rgb(0x86efac))
                                .child("AUTO-ADVANCE"),
                        )
                    }),
            )
            // Top-right quick Loupe actions
            .child(
                div()
                    .absolute()
                    .top(px(12.0))
                    .right(px(12.0))
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .id("loupe-btn-faces")
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .bg(rgba(0x18181cd8))
                            .border_1()
                            .border_color(if self.show_face_boxes {
                                rgb(ACCENT_ORANGE)
                            } else {
                                rgb(BORDER_SUBTLE)
                            })
                            .text_xs()
                            .text_color(rgb(TEXT_PRIMARY))
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.show_face_boxes = !app.show_face_boxes;
                                cx.notify();
                            }))
                            .child("Faces (F)"),
                    )
                    .child(
                        div()
                            .id("loupe-btn-zoom")
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .bg(rgba(0x18181cd8))
                            .border_1()
                            .border_color(if zoomed {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(BORDER_SUBTLE)
                            })
                            .text_xs()
                            .text_color(rgb(TEXT_PRIMARY))
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.toggle_zoom(cx);
                            }))
                            .child(if zoomed { "Fit (Z)" } else { "100% (Z)" }),
                    )
                    .child(
                        div()
                            .id("loupe-btn-trash")
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .bg(rgba(0x2a1618d8))
                            .border_1()
                            .border_color(rgb(0x7f1d1d))
                            .text_xs()
                            .text_color(rgb(0xfca5a5))
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.trash_selection(window, cx);
                            }))
                            .child("Trash (X)"),
                    ),
            )
            // Bottom Info HUD overlay (toggled with `I`)
            .when(self.show_loupe_hud, |vp| {
                vp.child(
                    div()
                        .absolute()
                        .bottom(px(14.0))
                        .left(px(16.0))
                        .right(px(16.0))
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .bg(rgba(0x141418dc))
                        .border_1()
                        .border_color(rgb(BORDER_SUBTLE))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_4()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .child(format!(
                                                    "{pos_in_visible}/{}  •  {}",
                                                    visible.len(),
                                                    entry.file_name
                                                )),
                                        )
                                        .when(!camera_str.is_empty(), |r| {
                                            r.child(
                                                div()
                                                    .text_xs()
                                                    .text_color(rgb(TEXT_SECONDARY))
                                                    .child(camera_str),
                                            )
                                        })
                                        .when(!exif_summary.is_empty(), |r| {
                                            r.child(
                                                div()
                                                    .text_xs()
                                                    .text_color(rgb(TEXT_MUTED))
                                                    .child(exif_summary),
                                            )
                                        }),
                                )
                                .when_some(headline, |col, hl| {
                                    col.child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(0x93c5fd))
                                            .child(hl),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_3()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(2.0))
                                        .children((1u8..=5).map(|star| {
                                            let lit = rating >= star;
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "hud-star-{star}"
                                                ))))
                                                .text_sm()
                                                .cursor_pointer()
                                                .text_color(if lit {
                                                    rgb(ACCENT_STAR)
                                                } else {
                                                    rgb(0x4b4b55)
                                                })
                                                .on_click(cx.listener(
                                                    move |app, _, window, cx| {
                                                        app.set_rating_for_selection(
                                                            star, window, cx,
                                                        );
                                                    },
                                                ))
                                                .child("★")
                                        })),
                                )
                                .when(color_label != ColorLabel::None, |r| {
                                    r.child(
                                        div()
                                            .px_2()
                                            .py(px(2.0))
                                            .rounded_sm()
                                            .bg(rgb(color_label.rgb_hex()))
                                            .text_xs()
                                            .text_color(rgb(0xffffff))
                                            .child(color_label.display_name()),
                                    )
                                }),
                        ),
                )
            });

        let filmstrip = self.render_shared_filmstrip(&visible, false, cx);

        div()
            .flex_1()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(viewport)
            .child(filmstrip)
            .into_any_element()
    }

    fn render_compare_center(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let visible = self.visible_indices();
        let sel_idx = self.compare_select_index.or_else(|| visible.first().copied());
        let cand_idx = self
            .compare_candidate_index
            .or_else(|| visible.get(1).copied())
            .or(sel_idx);

        let render_pane = |pane_id: &'static str,
                           badge: &'static str,
                           badge_color: u32,
                           idx_opt: Option<usize>,
                           cx: &mut Context<Self>| {
            let Some(idx) = idx_opt.filter(|&i| i < self.photos.len()) else {
                return div()
                    .flex_1()
                    .h_full()
                    .bg(rgb(0x0f0f11))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .text_color(rgb(TEXT_MUTED))
                    .child("No photo")
                    .into_any_element();
            };
            let entry = &self.photos[idx];
            let meta = self.metadata_map.get(&entry.path);
            let tech = self.technical_map.get(&entry.path);
            let rating = meta.map(|m| m.rating).unwrap_or(0);
            let color = meta.map(|m| m.color_label).unwrap_or(ColorLabel::None);
            let img_arc = self
                .preview_cache
                .get(&entry.path)
                .map(|(_, _, a)| a.clone())
                .or_else(|| self.thumbnails.get(&entry.path).map(|t| t.image.clone()));
            let exif = tech.map(|t| t.exif_line()).unwrap_or_default();
            let zoomed = self.zoom_level > 1.05;

            div()
                .id(pane_id)
                .flex_1()
                .h_full()
                .bg(rgb(0x0f0f11))
                .border_1()
                .border_color(if self.primary_index == Some(idx) {
                    rgb(ACCENT_BLUE)
                } else {
                    rgb(BORDER_SUBTLE)
                })
                .relative()
                .overflow_hidden()
                .flex()
                .items_center()
                .justify_center()
                .p_3()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                        if ev.click_count >= 2 {
                            app.toggle_zoom(cx);
                        } else {
                            app.primary_index = Some(idx);
                            app.selected_indices.clear();
                            app.selected_indices.insert(idx);
                            app.sync_form_from_selection();
                            app.refresh_scope_from_selection(window);
                            if app.zoom_level > 1.05 {
                                let mx: f32 = ev.position.x.into();
                                let my: f32 = ev.position.y.into();
                                app.pan_drag_start = Some((mx, my, app.pan_x, app.pan_y));
                            }
                            cx.notify();
                        }
                    }),
                )
                .child(match img_arc {
                    Some(arc) => {
                        if zoomed {
                            div()
                                .w(relative(self.zoom_level))
                                .h(relative(self.zoom_level))
                                .flex_shrink_0()
                                .ml(px(self.pan_x))
                                .mt(px(self.pan_y))
                                .child(img(arc).size_full().object_fit(ObjectFit::Contain))
                                .into_any_element()
                        } else {
                            img(arc)
                                .size_full()
                                .object_fit(ObjectFit::Contain)
                                .into_any_element()
                        }
                    }
                    None => div()
                        .text_xs()
                        .text_color(rgb(TEXT_MUTED))
                        .child("Loading...")
                        .into_any_element(),
                })
                .child(
                    div()
                        .absolute()
                        .top(px(10.0))
                        .left(px(10.0))
                        .px_2()
                        .py(px(2.0))
                        .rounded_sm()
                        .bg(rgba(0x141418e0))
                        .border_1()
                        .border_color(rgb(badge_color))
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(TEXT_PRIMARY))
                        .child(badge),
                )
                .when(self.show_loupe_hud, |p| {
                    p.child(
                        div()
                            .absolute()
                            .bottom(px(10.0))
                            .left(px(10.0))
                            .right(px(10.0))
                            .px_2p5()
                            .py_1p5()
                            .rounded_sm()
                            .bg(rgba(0x141418dc))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .whitespace_nowrap()
                                            .child(entry.file_name.clone()),
                                    )
                                    .when(!exif.is_empty(), |c| {
                                        c.child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(TEXT_MUTED))
                                                .whitespace_nowrap()
                                                .child(exif),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .when(rating > 0, |r| {
                                        r.child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(ACCENT_STAR))
                                                .child(format!("{rating}★")),
                                        )
                                    })
                                    .when(color != ColorLabel::None, |r| {
                                        r.child(
                                            div()
                                                .size(px(10.0))
                                                .rounded_full()
                                                .bg(rgb(color.rgb_hex())),
                                        )
                                    }),
                            ),
                    )
                })
                .into_any_element()
        };

        let header = div()
            .h(px(32.0))
            .w_full()
            .px_3()
            .bg(rgb(BG_SURFACE))
            .border_b_1()
            .border_color(rgb(BORDER_SUBTLE))
            .flex()
            .items_center()
            .justify_between()
            .text_xs()
            .child(
                div()
                    .text_color(rgb(TEXT_SECONDARY))
                    .child("Side-by-Side Compare • ←/→ browse Candidate • Z toggles synced zoom"),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id("btn-compare-swap")
                            .px_2()
                            .py(px(2.0))
                            .rounded_sm()
                            .bg(rgb(BG_CARD))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .text_color(rgb(TEXT_PRIMARY))
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.swap_compare_candidate(cx);
                            }))
                            .child("Swap Select ↔ Candidate (Tab)"),
                    )
                    .child(
                        div()
                            .id("btn-compare-close")
                            .px_2()
                            .py(px(2.0))
                            .rounded_sm()
                            .bg(rgb(BG_CARD))
                            .text_color(rgb(TEXT_SECONDARY))
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.mode = ViewMode::Browser;
                                app.reset_zoom_pan();
                                cx.notify();
                            }))
                            .child("Done (Esc)"),
                    ),
            );

        let split = div()
            .flex_1()
            .w_full()
            .flex()
            .gap_1()
            .p_1()
            .bg(rgb(BG_CANVAS))
            .overflow_hidden()
            .child(render_pane(
                "cmp-select",
                "SELECT (Pinned)",
                ACCENT_GREEN,
                sel_idx,
                cx,
            ))
            .child(render_pane(
                "cmp-cand",
                "CANDIDATE (←/→)",
                ACCENT_BLUE,
                cand_idx,
                cx,
            ));

        let filmstrip = self.render_shared_filmstrip(&visible, false, cx);

        div()
            .flex_1()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(header)
            .child(split)
            .child(filmstrip)
            .into_any_element()
    }

    fn render_shared_filmstrip(
        &self,
        visible: &[usize],
        is_edit_mode: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id("shared-filmstrip")
            .h(px(90.0))
            .w_full()
            .bg(rgb(BG_SURFACE))
            .border_t_1()
            .border_color(rgb(BORDER_SUBTLE))
            .overflow_x_scroll()
            .px_3()
            .py_1p5()
            .flex()
            .items_center()
            .gap_2()
            .children(visible.iter().copied().map(|idx| {
                let entry = &self.photos[idx];
                let selected = self.primary_index == Some(idx);
                let is_cmp_sel =
                    self.mode == ViewMode::Compare && self.compare_select_index == Some(idx);
                let thumb = self.thumbnails.get(&entry.path);
                let meta = self.metadata_map.get(&entry.path);
                let rating = meta.map(|m| m.rating).unwrap_or(0);
                let edited = self
                    .edits
                    .get(&entry.path)
                    .map(|e| !e.is_identity())
                    .unwrap_or(false);

                div()
                    .id(ElementId::Name(SharedString::from(format!("strip-{idx}"))))
                    .w(px(88.0))
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                            app.open_photo_context_menu(idx, ev.position, window, cx);
                        }),
                    )
                    .on_click(cx.listener(move |app, _, window, cx| {
                        app.context_menu = None;
                        if is_edit_mode {
                            app.persist_current_edits_to_xmp();
                            app.open_in_editor(idx, window, cx);
                        } else if app.mode == ViewMode::Compare {
                            app.compare_candidate_index = Some(idx);
                            app.primary_index = Some(idx);
                            app.selected_indices.clear();
                            app.selected_indices.insert(idx);
                            app.sync_form_from_selection();
                            app.ensure_loupe_and_neighbors_loaded(idx, window, cx);
                            app.refresh_scope_from_selection(window);
                            cx.notify();
                        } else {
                            app.open_in_loupe(idx, window, cx);
                        }
                    }))
                    .child(
                        div()
                            .w_full()
                            .h(px(58.0))
                            .rounded_sm()
                            .overflow_hidden()
                            .bg(rgb(0x111114))
                            .border_2()
                            .border_color(if selected {
                                rgb(ACCENT_BLUE)
                            } else if is_cmp_sel {
                                rgb(ACCENT_GREEN)
                            } else {
                                rgb(BORDER_SUBTLE)
                            })
                            .relative()
                            .child(match thumb {
                                Some(t) => img(t.image.clone())
                                    .size_full()
                                    .object_fit(ObjectFit::Cover)
                                    .into_any_element(),
                                None => div()
                                    .size_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(entry.extension.clone())
                                    .into_any_element(),
                            })
                            .when(edited, |d| {
                                d.child(
                                    div()
                                        .absolute()
                                        .top(px(3.0))
                                        .right(px(3.0))
                                        .size(px(7.0))
                                        .rounded_full()
                                        .bg(rgb(ACCENT_GREEN)),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_xs()
                            .child(
                                div()
                                    .flex_1()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .child(entry.file_name.clone()),
                            )
                            .when(rating > 0, |r| {
                                r.child(
                                    div()
                                        .text_color(rgb(ACCENT_STAR))
                                        .child(format!("{rating}★")),
                                )
                            }),
                    )
            }))
    }

    fn render_edit_center(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let visible = self.visible_indices();
        let zoomed = self.zoom_level > 1.05;
        let redact_mode = self.redact_draw_mode;
        let bounds_cell = self.edit_viewport_bounds.clone();

        // Compute live drag preview rectangle in viewport pixels if user is drawing a redaction box
        let drag_preview_px: Option<(f32, f32, f32, f32)> =
            if let (Some((x0, y0)), Some((x1, y1))) =
                (self.redact_drag_start, self.redact_drag_current)
            {
                let bounds = self.edit_viewport_bounds.get();
                let bw: f32 = bounds.size.width.into();
                let bh: f32 = bounds.size.height.into();
                self.working.as_ref().map(|working| {
                    let cur = self.current_edits();
                    let (rw, rh) = if cur.rotation_quarter_turns % 2 == 1 {
                        (working.linear.height as f32, working.linear.width as f32)
                    } else {
                        (working.linear.width as f32, working.linear.height as f32)
                    };
                    let crop = cur.crop.sanitized();
                    let img_aspect = (rw * crop.w).max(1.0) / (rh * crop.h).max(1.0);
                    let box_aspect = bw.max(1.0) / bh.max(1.0);
                    let (disp_w, disp_h) = if box_aspect > img_aspect {
                        (bh * img_aspect, bh)
                    } else {
                        (bw, bw / img_aspect)
                    };
                    let ox = (bw - disp_w) * 0.5;
                    let oy = (bh - disp_h) * 0.5;
                    let lx = ox + x0.min(x1) * disp_w;
                    let ty = oy + y0.min(y1) * disp_h;
                    let w = (x1 - x0).abs() * disp_w;
                    let h = (y1 - y0).abs() * disp_h;
                    (lx, ty, w.max(2.0), h.max(2.0))
                })
            } else {
                None
            };

        let viewport = div()
            .id("edit-viewport")
            .flex_1()
            .w_full()
            .bg(rgb(BG_CANVAS))
            .relative()
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .p_4()
            .cursor(if redact_mode {
                gpui::CursorStyle::Crosshair
            } else if zoomed {
                gpui::CursorStyle::OpenHand
            } else {
                gpui::CursorStyle::PointingHand
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|app, ev: &MouseDownEvent, _, cx| {
                    if app.redact_draw_mode && app.zoom_level <= 1.05 {
                        let mx: f32 = ev.position.x.into();
                        let my: f32 = ev.position.y.into();
                        if let Some(pt) = app.map_edit_viewport_point(mx, my) {
                            app.redact_drag_start = Some(pt);
                            app.redact_drag_current = Some(pt);
                            cx.notify();
                        }
                    } else if ev.click_count >= 2 {
                        app.toggle_zoom(cx);
                    } else if app.zoom_level > 1.05 {
                        let mx: f32 = ev.position.x.into();
                        let my: f32 = ev.position.y.into();
                        app.pan_drag_start = Some((mx, my, app.pan_x, app.pan_y));
                    }
                }),
            )
            .child(
                canvas(
                    move |bounds, _, _| {
                        bounds_cell.set(bounds);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_4(),
            )
            .child(match &self.rendered_preview {
                Some(img_arc) => {
                    if zoomed {
                        div()
                            .w(relative(self.zoom_level))
                            .h(relative(self.zoom_level))
                            .flex_shrink_0()
                            .ml(px(self.pan_x))
                            .mt(px(self.pan_y))
                            .child(
                                img(img_arc.clone())
                                    .size_full()
                                    .object_fit(ObjectFit::Contain),
                            )
                            .into_any_element()
                    } else {
                        img(img_arc.clone())
                            .size_full()
                            .object_fit(ObjectFit::Contain)
                            .into_any_element()
                    }
                }
                None => div()
                    .text_sm()
                    .text_color(rgb(TEXT_MUTED))
                    .child("Developing photo...")
                    .into_any_element(),
            })
            .when_some(drag_preview_px, |vp, (lx, ty, rw, rh)| {
                vp.child(
                    div()
                        .absolute()
                        .left(px(lx + 16.0))
                        .top(px(ty + 16.0))
                        .w(px(rw))
                        .h(px(rh))
                        .border_2()
                        .border_color(rgb(ACCENT_ORANGE))
                        .bg(rgba(0xf59e0b38)),
                )
            })
            .when(
                self.show_before || self.is_developing_raw || zoomed || redact_mode,
                |vp| {
                    let text = if self.show_before {
                        "ORIGINAL (Before)".to_string()
                    } else if redact_mode {
                        format!(
                            "REDACT MODE ({}) — Drag on image to anonymize area",
                            self.redact_style.label()
                        )
                    } else if self.is_developing_raw {
                        "Preview ready • Developing full linear RAW...".to_string()
                    } else {
                        format!("Zoom {:.0}% • Drag to pan (Z to fit)", self.zoom_level * 100.0)
                    };
                    vp.child(
                        div()
                            .absolute()
                            .top(px(12.0))
                            .left(px(12.0))
                            .px_2p5()
                            .py_1()
                            .rounded_sm()
                            .bg(rgba(0x141416d8))
                            .border_1()
                            .border_color(if zoomed && !self.show_before && !redact_mode {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(ACCENT_ORANGE)
                            })
                            .text_xs()
                            .text_color(rgb(TEXT_PRIMARY))
                            .child(text),
                    )
                },
            );

        let filmstrip = self.render_shared_filmstrip(&visible, true, cx);

        div()
            .flex_1()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(viewport)
            .child(filmstrip)
    }

    fn render_edit_inspector(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let section_header = |title: &'static str| {
            div()
                .mt_1()
                .pb_1()
                .border_b_1()
                .border_color(rgb(BORDER_SUBTLE))
                .text_xs()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(TEXT_PRIMARY))
                .child(title)
        };

        div()
            .id("edit-inspector")
            .w(px(332.0))
            .h_full()
            .flex_shrink_0()
            .bg(rgb(BG_SIDEBAR))
            .border_l_1()
            .border_color(rgb(BORDER_SUBTLE))
            .overflow_y_scroll()
            .p_3()
            .flex()
            .flex_col()
            .gap_1p5()
            // Top bar matching Screenshot 2: Version / XMP status + actions
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pb_2()
                    .border_b_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child("Version: Main Edit"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .child("Saved in the photo's XMP"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .id("btn-rot-ccw")
                                    .px_1p5()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(rgb(BG_CARD))
                                    .text_xs()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.update_current_edits(
                                            |s| {
                                                s.rotation_quarter_turns =
                                                    (s.rotation_quarter_turns + 3) % 4
                                            },
                                            true,
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child("↺"),
                            )
                            .child(
                                div()
                                    .id("btn-rot-cw")
                                    .px_1p5()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(rgb(BG_CARD))
                                    .text_xs()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.update_current_edits(
                                            |s| {
                                                s.rotation_quarter_turns =
                                                    (s.rotation_quarter_turns + 1) % 4
                                            },
                                            true,
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child("↻"),
                            )
                            .child(
                                div()
                                    .id("btn-before-after")
                                    .px_1p5()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(if self.show_before {
                                        rgb(0x3a2c1c)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .text_xs()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.show_before = !app.show_before;
                                        app.reprocess_preview(window, cx);
                                    }))
                                    .child(if self.show_before { "Orig" } else { "B/A" }),
                            )
                            .child(
                                div()
                                    .id("btn-reset-edit")
                                    .px_1p5()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(rgb(BG_CARD))
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.update_current_edits(
                                            |s| *s = EditSettings::default(),
                                            true,
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child("Reset"),
                            ),
                    ),
            )
            // Action strip: Auto Tone, Copy/Paste Edits, Undo/Redo
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .id("btn-auto-tone")
                            .flex_1()
                            .py_1()
                            .rounded_sm()
                            .bg(rgb(0x1f3254))
                            .border_1()
                            .border_color(rgb(ACCENT_BLUE))
                            .text_xs()
                            .text_color(rgb(0xffffff))
                            .flex()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.apply_auto_tone(window, cx);
                            }))
                            .child("Auto Tone (A)"),
                    )
                    .child(
                        div()
                            .id("btn-copy-edits")
                            .px_1p5()
                            .py_1()
                            .rounded_sm()
                            .bg(rgb(BG_CARD))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.copy_edits_from_selection(cx);
                            }))
                            .child("Copy"),
                    )
                    .when(self.copied_edits.is_some(), |row| {
                        row.child(
                            div()
                                .id("btn-paste-edits")
                                .px_1p5()
                                .py_1()
                                .rounded_sm()
                                .bg(rgb(BG_CARD))
                                .border_1()
                                .border_color(rgb(ACCENT_GREEN))
                                .text_xs()
                                .text_color(rgb(TEXT_PRIMARY))
                                .cursor_pointer()
                                .on_click(cx.listener(|app, _, window, cx| {
                                    app.paste_edits_to_selection(window, cx);
                                }))
                                .child("Paste"),
                        )
                    })
                    .child(
                        div()
                            .id("btn-undo-edit")
                            .px_1p5()
                            .py_1()
                            .rounded_sm()
                            .bg(rgb(BG_CARD))
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .hover(|s| s.text_color(rgb(TEXT_PRIMARY)))
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.undo_edit(window, cx);
                            }))
                            .child("↶"),
                    )
                    .child(
                        div()
                            .id("btn-redo-edit")
                            .px_1p5()
                            .py_1()
                            .rounded_sm()
                            .bg(rgb(BG_CARD))
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .hover(|s| s.text_color(rgb(TEXT_PRIMARY)))
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.redo_edit(window, cx);
                            }))
                            .child("↷"),
                    ),
            )
            // Crop aspect ratio section
            .child(section_header("Crop Aspect"))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .children(CropPreset::ALL.into_iter().map(|preset| {
                        let ed = self.current_edits();
                        let cur_crop = ed.crop;
                        let is_active = match preset.aspect_ratio() {
                            None => cur_crop.is_full(),
                            Some(target_ratio) => {
                                !cur_crop.is_full()
                                    && self.working.as_ref().is_some_and(|w| {
                                        let (rw, rh) = if ed.rotation_quarter_turns % 2 == 1 {
                                            (w.linear.height as f32, w.linear.width as f32)
                                        } else {
                                            (w.linear.width as f32, w.linear.height as f32)
                                        };
                                        let actual = (rw * cur_crop.w) / (rh * cur_crop.h).max(1.0);
                                        (actual - target_ratio).abs() < 0.025
                                    })
                            }
                        };
                        div()
                            .id(ElementId::Name(SharedString::from(format!(
                                "crop-{preset:?}"
                            ))))
                            .px_2()
                            .py(px(2.0))
                            .rounded_sm()
                            .bg(if is_active {
                                rgb(0x23385c)
                            } else {
                                rgb(BG_CARD)
                            })
                            .border_1()
                            .border_color(if is_active {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(BORDER_SUBTLE)
                            })
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .text_xs()
                            .text_color(rgb(TEXT_PRIMARY))
                            .cursor_pointer()
                            .on_click(cx.listener(move |app, _, window, cx| {
                                app.apply_crop_preset(preset, window, cx);
                            }))
                            .child(preset.label())
                    })),
            )
            // Non-destructive Privacy Redact / Anonymizer section
            .child(section_header("Redact / Anonymize"))
            .child({
                let cur_redactions = self.current_edits().redactions;
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .children(RedactStyle::ALL.into_iter().map(|style| {
                                let active = self.redact_style == style;
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "rd-style-{style:?}"
                                    ))))
                                    .px_2()
                                    .py(px(2.0))
                                    .rounded_sm()
                                    .text_xs()
                                    .cursor_pointer()
                                    .bg(if active {
                                        rgb(0x23385c)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .border_1()
                                    .border_color(if active {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        app.redact_style = style;
                                        cx.notify();
                                    }))
                                    .child(style.label())
                            }))
                            .child(
                                div()
                                    .id("btn-redact-draw")
                                    .ml_auto()
                                    .px_2()
                                    .py(px(2.0))
                                    .rounded_sm()
                                    .text_xs()
                                    .cursor_pointer()
                                    .bg(if self.redact_draw_mode {
                                        rgb(ACCENT_ORANGE)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .border_1()
                                    .border_color(if self.redact_draw_mode {
                                        rgb(ACCENT_ORANGE)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .text_color(if self.redact_draw_mode {
                                        rgb(0x111111)
                                    } else {
                                        rgb(TEXT_PRIMARY)
                                    })
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.redact_draw_mode = !app.redact_draw_mode;
                                        if app.redact_draw_mode {
                                            app.reset_zoom_pan();
                                            app.status_message =
                                                "Redact Draw Mode ON — drag on photo to anonymize area"
                                                    .to_string();
                                        }
                                        cx.notify();
                                    }))
                                    .child(if self.redact_draw_mode {
                                        "Drawing..."
                                    } else {
                                        "+ Draw Box"
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .child(
                                div()
                                    .id("btn-redact-unnamed")
                                    .flex_1()
                                    .py(px(2.0))
                                    .rounded_sm()
                                    .bg(rgb(BG_CARD))
                                    .border_1()
                                    .border_color(rgb(BORDER_SUBTLE))
                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .flex()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.redact_faces_in_current_photo(true, window, cx);
                                    }))
                                    .child("Unnamed Faces"),
                            )
                            .child(
                                div()
                                    .id("btn-redact-all-faces")
                                    .flex_1()
                                    .py(px(2.0))
                                    .rounded_sm()
                                    .bg(rgb(BG_CARD))
                                    .border_1()
                                    .border_color(rgb(BORDER_SUBTLE))
                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .flex()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.redact_faces_in_current_photo(false, window, cx);
                                    }))
                                    .child("All Faces"),
                            )
                            .when(!cur_redactions.is_empty(), |row| {
                                row.child(
                                    div()
                                        .id("btn-redact-clear")
                                        .px_2()
                                        .py(px(2.0))
                                        .rounded_sm()
                                        .bg(rgb(BG_CARD))
                                        .text_xs()
                                        .text_color(rgb(0xe5484d))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|app, _, window, cx| {
                                            app.update_current_edits(
                                                |s| s.redactions.clear(),
                                                true,
                                                window,
                                                cx,
                                            );
                                            app.status_message =
                                                "Cleared all redaction regions".to_string();
                                        }))
                                        .child("Clear"),
                                )
                            }),
                    )
                    .children(cur_redactions.iter().enumerate().map(|(i, reg)| {
                        div()
                            .px_2()
                            .py(px(2.0))
                            .rounded_sm()
                            .bg(rgb(BG_CARD))
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_xs()
                            .child(
                                div()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .child(format!(
                                        "#{}  {}  ({:.0}%×{:.0}%)",
                                        i + 1,
                                        reg.style.label(),
                                        reg.w * 100.0,
                                        reg.h * 100.0
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "rd-cyc-{i}"
                                            ))))
                                            .text_color(rgb(ACCENT_BLUE))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |app, _, window, cx| {
                                                app.update_current_edits(
                                                    |s| {
                                                        if let Some(r) = s.redactions.get_mut(i) {
                                                            r.style = r.style.next();
                                                        }
                                                    },
                                                    true,
                                                    window,
                                                    cx,
                                                );
                                            }))
                                            .child("Style"),
                                    )
                                    .child(
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "rd-del-{i}"
                                            ))))
                                            .text_color(rgb(TEXT_MUTED))
                                            .hover(|s| s.text_color(rgb(0xe5484d)))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |app, _, window, cx| {
                                                app.update_current_edits(
                                                    |s| {
                                                        if i < s.redactions.len() {
                                                            s.redactions.remove(i);
                                                        }
                                                    },
                                                    true,
                                                    window,
                                                    cx,
                                                );
                                            }))
                                            .child("×"),
                                    ),
                            )
                    }))
            })
            // Color section
            .child(section_header("Color"))
            .child(self.render_slider(SliderParam::Temperature, cx))
            .child(self.render_slider(SliderParam::Tint, cx))
            .child(self.render_slider(SliderParam::Saturation, cx))
            .child(self.render_slider(SliderParam::Vibrance, cx))
            .child(self.render_slider(SliderParam::Density, cx))
            // Exposure section
            .child(section_header("Exposure"))
            .child(self.render_slider(SliderParam::Exposure, cx))
            .child(self.render_slider(SliderParam::Contrast, cx))
            .child(self.render_slider(SliderParam::Highlights, cx))
            .child(self.render_slider(SliderParam::Shadows, cx))
            .child(self.render_slider(SliderParam::Whites, cx))
            .child(self.render_slider(SliderParam::Blacks, cx))
            // Detail section
            .child(section_header("Detail"))
            .child(self.render_slider(SliderParam::Sharpness, cx))
            .child(self.render_slider(SliderParam::Clarity, cx))
            .child(self.render_slider(SliderParam::Dehaze, cx))
            // Tone Curve section
            .child(section_header("Tone Curve"))
            .child(self.render_tone_curve_widget(cx))
            .child(
                div()
                    .mt_1()
                    .text_xs()
                    .text_color(rgb(TEXT_MUTED))
                    .child(format!(
                        "Edit pass: {:.1} ms • Double-click any slider to reset",
                        self.last_edit_ms
                    )),
            )
    }

    // -------------------------------------------------------------------------
    // Floating Drawers: Variables `{}` & Metadata Templates
    // -------------------------------------------------------------------------

    fn render_drawer(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        match self.active_drawer {
            ActiveDrawer::None => None,
            ActiveDrawer::Variables => Some(
                div()
                    .id("drawer-vars")
                    .w(px(340.0))
                    .h_full()
                    .flex_shrink_0()
                    .bg(rgb(BG_SURFACE))
                    .border_l_1()
                    .border_color(rgb(ACCENT_BLUE))
                    .overflow_y_scroll()
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child("Metadata Variables { }"),
                            )
                            .child(
                                div()
                                    .id("btn-close-drawer")
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.active_drawer = ActiveDrawer::None;
                                        cx.notify();
                                    }))
                                    .child("Close ✕"),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .child(format!(
                                "Click any variable to insert into {:?}. Click 'Expand {{}}' to resolve across selected photos.",
                                self.variable_target_field
                            )),
                    )
                    // Custom user variables
                    .child(
                        div()
                            .mt_1()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_SECONDARY))
                            .child("Custom Variables"),
                    )
                    .children(self.custom_vars.iter().map(|(k, v)| {
                        let token = format!("{{{k}}}");
                        let token_ins = token.clone();
                        let key_rm = k.clone();
                        div()
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .bg(rgb(BG_CARD))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .id(ElementId::Name(SharedString::from(format!("cvar-{k}"))))
                                    .flex_1()
                                    .text_xs()
                                    .cursor_pointer()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        app.insert_variable_token(&token_ins, cx);
                                    }))
                                    .child(format!("{token}  =  {v}")),
                            )
                            .child(
                                div()
                                    .id(ElementId::Name(SharedString::from(format!("cvar-rm-{k}"))))
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .hover(|s| s.text_color(rgb(0xe5484d)))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        app.custom_vars.remove(&key_rm);
                                        save_custom_variables(&app.custom_vars);
                                        cx.notify();
                                    }))
                                    .child("×"),
                            )
                    }))
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .child(div().w(px(108.0)).child(self.render_text_box(
                                InputFieldId::NewVarKey,
                                &self.new_var_key,
                                "key (e.g. event)",
                                false,
                                cx,
                            )))
                            .child(div().flex_1().child(self.render_text_box(
                                InputFieldId::NewVarValue,
                                &self.new_var_value,
                                "value (Enter to add)",
                                false,
                                cx,
                            ))),
                    )
                    // Built-in variables catalog
                    .child(
                        div()
                            .mt_2()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_SECONDARY))
                            .child("Built-in Variables"),
                    )
                    .children(VARIABLE_CATALOG.iter().enumerate().map(|(i, doc)| {
                        let tok = doc.token;
                        div()
                            .id(ElementId::Name(SharedString::from(format!("bvar-{i}"))))
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .bg(rgb(BG_CARD))
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .cursor_pointer()
                            .flex()
                            .flex_col()
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.insert_variable_token(tok, cx);
                            }))
                            .child(
                                div()
                                    .flex()
                                    .justify_between()
                                    .text_xs()
                                    .child(div().text_color(rgb(0x93c5fd)).child(doc.token))
                                    .child(div().text_color(rgb(TEXT_MUTED)).child(doc.category)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .child(format!("{} — e.g. {}", doc.label, doc.example)),
                            )
                    }))
                    .into_any_element(),
            ),
            ActiveDrawer::Templates => Some(
                div()
                    .id("drawer-tpls")
                    .w(px(340.0))
                    .h_full()
                    .flex_shrink_0()
                    .bg(rgb(BG_SURFACE))
                    .border_l_1()
                    .border_color(rgb(ACCENT_BLUE))
                    .overflow_y_scroll()
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child("Metadata Templates"),
                            )
                            .child(
                                div()
                                    .id("btn-close-tpl")
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.active_drawer = ActiveDrawer::None;
                                        cx.notify();
                                    }))
                                    .child("Close ✕"),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .child("Apply a template to batch-stamp IPTC/XMP with variable interpolation across all selected photos."),
                    )
                    // Save current form as a new template
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .child(div().flex_1().child(self.render_text_box(
                                InputFieldId::NewTemplateName,
                                &self.new_template_name,
                                "New template name (Enter to save)",
                                false,
                                cx,
                            )))
                            .child(
                                div()
                                    .id("btn-save-tpl")
                                    .px_2p5()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(rgb(ACCENT_BLUE))
                                    .text_xs()
                                    .text_color(rgb(0xffffff))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.handle_input_submit(InputFieldId::NewTemplateName, cx);
                                    }))
                                    .child("Save"),
                            ),
                    )
                    .children(self.templates.iter().enumerate().map(|(i, tpl)| {
                        let sel = self.selected_indices.len();
                        let hotkey = if i < 9 {
                            Some(format!("⌘{}", i + 1))
                        } else {
                            None
                        };
                        div()
                            .p_2()
                            .rounded_md()
                            .bg(rgb(BG_CARD))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .when_some(hotkey, |row, hk| {
                                                row.child(
                                                    div()
                                                        .px_1()
                                                        .rounded_sm()
                                                        .bg(rgb(BG_CANVAS))
                                                        .border_1()
                                                        .border_color(rgb(BORDER_SUBTLE))
                                                        .text_xs()
                                                        .text_color(rgb(0x93c5fd))
                                                        .child(hk),
                                                )
                                            })
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(rgb(TEXT_PRIMARY))
                                                    .child(tpl.name.clone()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "rm-tpl-{i}"
                                            ))))
                                            .text_xs()
                                            .text_color(rgb(TEXT_MUTED))
                                            .hover(|s| s.text_color(rgb(0xe5484d)))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                if i < app.templates.len() {
                                                    app.templates.remove(i);
                                                    save_templates(&app.templates);
                                                    cx.notify();
                                                }
                                            }))
                                            .child("Delete"),
                                    ),
                            )
                            .when(!tpl.description.is_empty(), |col| {
                                col.child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(TEXT_SECONDARY))
                                        .child(tpl.description.clone()),
                                )
                            })
                            .when(!tpl.copyright.is_empty(), |col| {
                                col.child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(TEXT_MUTED))
                                        .child(tpl.copyright.clone()),
                                )
                            })
                            .child(
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "apply-tpl-{i}"
                                    ))))
                                    .mt_1()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(rgb(ACCENT_BLUE))
                                    .text_xs()
                                    .text_color(rgb(0xffffff))
                                    .flex()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        app.apply_template_to_selection(i, cx);
                                    }))
                                    .child(format!("Apply to {sel} Selected")),
                            )
                    }))
                    .into_any_element(),
            ),
            ActiveDrawer::Keywords => Some({
                let active_tags: HashSet<String> = self
                    .form
                    .keywords
                    .iter()
                    .map(|k| k.to_ascii_lowercase())
                    .collect();
                let sel_count = self.selected_indices.len().max(usize::from(self.primary_index.is_some()));

                div()
                    .id("drawer-keywords")
                    .w(px(340.0))
                    .h_full()
                    .flex_shrink_0()
                    .bg(rgb(BG_SURFACE))
                    .border_l_1()
                    .border_color(rgb(ACCENT_BLUE))
                    .overflow_y_scroll()
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child("Structured Keywords"),
                            )
                            .child(
                                div()
                                    .id("btn-close-kw")
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.active_drawer = ActiveDrawer::None;
                                        cx.notify();
                                    }))
                                    .child("Close ✕"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_xs()
                            .child(
                                div()
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(format!("Click tag to apply to {sel_count} photo(s)")),
                            )
                            .child(
                                div()
                                    .id("btn-toggle-parent-kw")
                                    .px_2()
                                    .py(px(1.0))
                                    .rounded_sm()
                                    .cursor_pointer()
                                    .bg(if self.include_parent_keyword {
                                        rgb(0x23385c)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .border_1()
                                    .border_color(if self.include_parent_keyword {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.include_parent_keyword = !app.include_parent_keyword;
                                        cx.notify();
                                    }))
                                    .child(if self.include_parent_keyword {
                                        "Include Parent: ON"
                                    } else {
                                        "Include Parent: OFF"
                                    }),
                            ),
                    )
                    // Add custom category / tag row
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .child(div().w(px(108.0)).child(self.render_text_box(
                                InputFieldId::NewKeywordCategory,
                                &self.new_kw_cat,
                                "Category",
                                false,
                                cx,
                            )))
                            .child(div().flex_1().child(self.render_text_box(
                                InputFieldId::NewKeywordTag,
                                &self.new_kw_tag,
                                "New tag (Enter)",
                                false,
                                cx,
                            ))),
                    )
                    .children(self.keyword_tree.iter().enumerate().map(|(ci, cat)| {
                        let cat_name = cat.name.clone();
                        div()
                            .p_2()
                            .rounded_md()
                            .bg(rgb(BG_CARD))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child(cat.name.clone()),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_1()
                                    .children(cat.tags.iter().enumerate().map(|(ti, tag)| {
                                        let has_tag =
                                            active_tags.contains(&tag.to_ascii_lowercase());
                                        let c = cat_name.clone();
                                        let t = tag.clone();
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "skw-{ci}-{ti}"
                                            ))))
                                            .px_2()
                                            .py(px(2.0))
                                            .rounded_sm()
                                            .text_xs()
                                            .cursor_pointer()
                                            .bg(if has_tag {
                                                rgb(0x1f3b2c)
                                            } else {
                                                rgb(BG_SURFACE)
                                            })
                                            .border_1()
                                            .border_color(if has_tag {
                                                rgb(ACCENT_GREEN)
                                            } else {
                                                rgb(BORDER_SUBTLE)
                                            })
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .text_color(if has_tag {
                                                rgb(0x86efac)
                                            } else {
                                                rgb(TEXT_PRIMARY)
                                            })
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                app.apply_structured_keyword_to_selection(
                                                    &c, &t, cx,
                                                );
                                            }))
                                            .child(if has_tag {
                                                format!("✓ {tag}")
                                            } else {
                                                tag.clone()
                                            })
                                    })),
                            )
                    }))
                    .into_any_element()
            }),
            ActiveDrawer::Rename => Some({
                let indices = self.selected_indices_in_display_order();
                let preview_plan = build_rename_plan(
                    &self.photos,
                    &indices,
                    &self.metadata_map,
                    &self.technical_map,
                    &self.custom_vars,
                    &self.rename_recipe,
                );
                let change_count = preview_plan.iter().filter(|p| p.changed).count();
                let linked_count: usize = preview_plan.iter().map(|p| p.linked.len()).sum();

                div()
                    .id("drawer-rename")
                    .w(px(370.0))
                    .h_full()
                    .flex_shrink_0()
                    .bg(rgb(BG_SURFACE))
                    .border_l_1()
                    .border_color(rgb(ACCENT_BLUE))
                    .overflow_y_scroll()
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child("Batch Rename"),
                            )
                            .child(
                                div()
                                    .id("btn-close-ren")
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.active_drawer = ActiveDrawer::None;
                                        cx.notify();
                                    }))
                                    .child("Close ✕"),
                            ),
                    )
                    // Saved recipes pills
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_SECONDARY))
                            .child("Recipes"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .children(self.rename_recipes.iter().enumerate().map(|(i, rec)| {
                                let rec_clone = rec.clone();
                                let active = self.rename_recipe.pattern == rec.pattern
                                    && self.rename_recipe.case_mode == rec.case_mode;
                                div()
                                    .id(ElementId::Name(SharedString::from(format!("rrec-{i}"))))
                                    .px_2()
                                    .py(px(2.0))
                                    .rounded_sm()
                                    .text_xs()
                                    .cursor_pointer()
                                    .bg(if active {
                                        rgb(0x23385c)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .border_1()
                                    .border_color(if active {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        app.load_rename_recipe_into_inputs(rec_clone.clone());
                                        cx.notify();
                                    }))
                                    .child(rec.name.clone())
                            })),
                    )
                    // Pattern input
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .child("Pattern (supports {dateCaptured:YYYYMMDD}, {city}, {event}, {seq:3}, {filenameNoExt})"),
                    )
                    .child(self.render_text_box(
                        InputFieldId::RenamePattern,
                        &self.rename_pattern_buf,
                        "{dateCaptured:YYYYMMDD}_{event}_{seq:3}",
                        false,
                        cx,
                    ))
                    // Find & Replace + Start Seq
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .child(div().flex_1().child(self.render_text_box(
                                InputFieldId::RenameFind,
                                &self.rename_find_buf,
                                "Find text...",
                                false,
                                cx,
                            )))
                            .child(div().flex_1().child(self.render_text_box(
                                InputFieldId::RenameReplace,
                                &self.rename_replace_buf,
                                "Replace with...",
                                false,
                                cx,
                            )))
                            .child(div().w(px(64.0)).child(self.render_text_box(
                                InputFieldId::RenameStartSeq,
                                &self.rename_start_seq_buf,
                                "Seq",
                                false,
                                cx,
                            ))),
                    )
                    // Case mode + Linked files toggle
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_1()
                            .child(
                                div()
                                    .flex()
                                    .gap_1()
                                    .children(RenameCase::ALL.into_iter().map(|cm| {
                                        let active = self.rename_recipe.case_mode == cm;
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "rcase-{cm:?}"
                                            ))))
                                            .px_1p5()
                                            .py(px(2.0))
                                            .rounded_sm()
                                            .text_xs()
                                            .cursor_pointer()
                                            .bg(if active {
                                                rgb(0x23385c)
                                            } else {
                                                rgb(BG_CARD)
                                            })
                                            .border_1()
                                            .border_color(if active {
                                                rgb(ACCENT_BLUE)
                                            } else {
                                                rgb(BORDER_SUBTLE)
                                            })
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                app.rename_recipe.case_mode = cm;
                                                cx.notify();
                                            }))
                                            .child(cm.label())
                                    })),
                            )
                            .child(
                                div()
                                    .id("btn-ren-pairs")
                                    .px_2()
                                    .py(px(2.0))
                                    .rounded_sm()
                                    .text_xs()
                                    .cursor_pointer()
                                    .bg(if self.rename_recipe.include_linked_pairs {
                                        rgb(0x1f3b2c)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .border_1()
                                    .border_color(if self.rename_recipe.include_linked_pairs {
                                        rgb(ACCENT_GREEN)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.rename_recipe.include_linked_pairs =
                                            !app.rename_recipe.include_linked_pairs;
                                        cx.notify();
                                    }))
                                    .child(if self.rename_recipe.include_linked_pairs {
                                        "Sync Pairs: ON"
                                    } else {
                                        "Sync Pairs: OFF"
                                    }),
                            ),
                    )
                    // Save recipe row
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .child(div().flex_1().child(self.render_text_box(
                                InputFieldId::RenameRecipeName,
                                &self.rename_recipe_name_buf,
                                "Save as recipe name (Enter)...",
                                false,
                                cx,
                            )))
                            .child(
                                div()
                                    .id("btn-save-rrec")
                                    .px_2()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(rgb(BG_CARD))
                                    .border_1()
                                    .border_color(rgb(BORDER_SUBTLE))
                                    .text_xs()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.handle_input_submit(
                                            InputFieldId::RenameRecipeName,
                                            cx,
                                        );
                                    }))
                                    .child("Save"),
                            ),
                    )
                    // Live Before -> After Preview
                    .child(
                        div()
                            .mt_1()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(format!(
                                "Live Preview ({change_count}/{} changing, +{linked_count} linked XMP/pairs)",
                                preview_plan.len()
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .children(preview_plan.iter().take(12).map(|item| {
                                let old_n = path_file_name(&item.original);
                                let new_n = path_file_name(&item.target);
                                let extra = item.linked.len();
                                div()
                                    .px_2()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(rgb(BG_CARD))
                                    .flex()
                                    .flex_col()
                                    .text_xs()
                                    .child(
                                        div()
                                            .flex()
                                            .justify_between()
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(old_n)
                                            .when(extra > 0, |row| {
                                                row.child(
                                                    div()
                                                        .text_color(rgb(ACCENT_ORANGE))
                                                        .child(format!("+{extra} linked")),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_color(if item.changed {
                                                rgb(0x86efac)
                                            } else {
                                                rgb(TEXT_SECONDARY)
                                            })
                                            .child(format!("→ {new_n}")),
                                    )
                            })),
                    )
                    .when(preview_plan.len() > 12, |col| {
                        col.child(
                            div()
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
                                .child(format!("...and {} more selected photo(s)", preview_plan.len() - 12)),
                        )
                    })
                    .child(
                        div()
                            .id("btn-exec-rename")
                            .mt_1()
                            .py_1p5()
                            .rounded_sm()
                            .bg(if change_count > 0 {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(BG_CARD)
                            })
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(0xffffff))
                            .flex()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.execute_batch_rename(window, cx);
                            }))
                            .child(format!("Rename {change_count} Selected Photo(s)")),
                    )
                    .into_any_element()
            }),
            ActiveDrawer::Export => Some({
                let indices = self.selected_indices_in_display_order();
                let sel_count = indices.len();
                let req_report = check_required_fields(indices.iter().filter_map(|&idx| {
                    let e = self.photos.get(idx)?;
                    self.metadata_map.get(&e.path)
                }));
                let sample_name = indices
                    .first()
                    .and_then(|&idx| self.photos.get(idx))
                    .map(|e| {
                        let meta = self.metadata_map.get(&e.path).cloned().unwrap_or_default();
                        let tech = self.technical_map.get(&e.path).cloned().unwrap_or_default();
                        resolve_export_filename(
                            &self.export_preset,
                            &e.path,
                            &meta,
                            &tech,
                            &self.custom_vars,
                            1,
                        )
                    })
                    .unwrap_or_else(|| format!("photo.{}", self.export_preset.format.extension()));

                div()
                    .id("drawer-export")
                    .w(px(360.0))
                    .h_full()
                    .flex_shrink_0()
                    .bg(rgb(BG_SURFACE))
                    .border_l_1()
                    .border_color(rgb(ACCENT_BLUE))
                    .overflow_y_scroll()
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child("Export Studio"),
                            )
                            .child(
                                div()
                                    .id("btn-close-exp")
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.active_drawer = ActiveDrawer::None;
                                        cx.notify();
                                    }))
                                    .child("Close ✕"),
                            ),
                    )
                    // Pre-export Required-Fields Warning banner
                    .when(
                        self.export_preset.check_required_fields && req_report.has_warnings(),
                        |col| {
                            col.child(
                                div()
                                    .p_2()
                                    .rounded_sm()
                                    .bg(rgb(0x3a2614))
                                    .border_1()
                                    .border_color(rgb(ACCENT_ORANGE))
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .text_xs()
                                    .child(
                                        div()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(ACCENT_ORANGE))
                                            .child("Pre-Delivery Metadata Check"),
                                    )
                                    .child(
                                        div()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child(req_report.summary_line()),
                                    ),
                            )
                        },
                    )
                    // Saved presets
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_SECONDARY))
                            .child("Presets"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .children(self.export_presets.iter().enumerate().map(|(i, pr)| {
                                let pr_clone = pr.clone();
                                let active = self.export_preset.name == pr.name;
                                div()
                                    .id(ElementId::Name(SharedString::from(format!("epre-{i}"))))
                                    .px_2()
                                    .py(px(2.0))
                                    .rounded_sm()
                                    .text_xs()
                                    .cursor_pointer()
                                    .bg(if active {
                                        rgb(0x23385c)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .border_1()
                                    .border_color(if active {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        app.load_export_preset_into_inputs(pr_clone.clone());
                                        cx.notify();
                                    }))
                                    .child(pr.name.clone())
                            })),
                    )
                    // Format selector
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .child("Format"),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .children(ExportFormat::ALL.into_iter().map(|fmt| {
                                let active = self.export_preset.format == fmt;
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "efmt-{fmt:?}"
                                    ))))
                                    .flex_1()
                                    .py_1()
                                    .rounded_sm()
                                    .text_xs()
                                    .flex()
                                    .justify_center()
                                    .cursor_pointer()
                                    .bg(if active {
                                        rgb(0x23385c)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .border_1()
                                    .border_color(if active {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        app.export_preset.format = fmt;
                                        cx.notify();
                                    }))
                                    .child(fmt.label())
                            })),
                    )
                    // JPEG Quality pills
                    .when(self.export_preset.format == ExportFormat::Jpeg, |col| {
                        col.child(
                            div()
                                .text_xs()
                                .text_color(rgb(TEXT_SECONDARY))
                                .child(format!(
                                    "JPEG Quality ({}%)",
                                    self.export_preset.jpeg_quality
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .gap_1()
                                .children([75u8, 82, 90, 95, 100].into_iter().map(|q| {
                                    let active = self.export_preset.jpeg_quality == q;
                                    div()
                                        .id(ElementId::Name(SharedString::from(format!("eq-{q}"))))
                                        .flex_1()
                                        .py(px(2.0))
                                        .rounded_sm()
                                        .text_xs()
                                        .flex()
                                        .justify_center()
                                        .cursor_pointer()
                                        .bg(if active {
                                            rgb(0x23385c)
                                        } else {
                                            rgb(BG_CARD)
                                        })
                                        .border_1()
                                        .border_color(if active {
                                            rgb(ACCENT_BLUE)
                                        } else {
                                            rgb(BORDER_SUBTLE)
                                        })
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .on_click(cx.listener(move |app, _, _, cx| {
                                            app.export_preset.jpeg_quality = q;
                                            cx.notify();
                                        }))
                                        .child(format!("{q}"))
                                })),
                        )
                    })
                    // Resize max long edge
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .child("Max Long Edge"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .children(RESIZE_OPTIONS.iter().copied().enumerate().map(|(i, opt)| {
                                let active = self.export_preset.max_long_edge == opt;
                                div()
                                    .id(ElementId::Name(SharedString::from(format!("eres-{i}"))))
                                    .px_2()
                                    .py(px(2.0))
                                    .rounded_sm()
                                    .text_xs()
                                    .cursor_pointer()
                                    .bg(if active {
                                        rgb(0x23385c)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .border_1()
                                    .border_color(if active {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        app.export_preset.max_long_edge = opt;
                                        cx.notify();
                                    }))
                                    .child(resize_label(opt))
                            })),
                    )
                    // Filename pattern
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .child("Filename Pattern"),
                    )
                    .child(self.render_text_box(
                        InputFieldId::ExportFilenamePattern,
                        &self.export_filename_buf,
                        "{dateCaptured:YYYYMMDD}_{filenameNoExt}",
                        false,
                        cx,
                    ))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(0x86efac))
                            .child(format!("Preview: {sample_name}")),
                    )
                    // Metadata policy
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .child("Metadata Embedding"),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .children(ExportMetadataPolicy::ALL.into_iter().map(|pol| {
                                let active = self.export_preset.metadata_policy == pol;
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "epol-{pol:?}"
                                    ))))
                                    .flex_1()
                                    .py(px(2.0))
                                    .rounded_sm()
                                    .text_xs()
                                    .flex()
                                    .justify_center()
                                    .cursor_pointer()
                                    .bg(if active {
                                        rgb(0x23385c)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .border_1()
                                    .border_color(if active {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        app.export_preset.metadata_policy = pol;
                                        cx.notify();
                                    }))
                                    .child(pol.label())
                            })),
                    )
                    // Watermark section
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .mt_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .child("Text Watermark"),
                            )
                            .child(
                                div()
                                    .id("btn-wm-toggle")
                                    .px_2()
                                    .py(px(1.0))
                                    .rounded_sm()
                                    .text_xs()
                                    .cursor_pointer()
                                    .bg(if self.export_preset.watermark_enabled {
                                        rgb(0x1f3b2c)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .border_1()
                                    .border_color(if self.export_preset.watermark_enabled {
                                        rgb(ACCENT_GREEN)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.export_preset.watermark_enabled =
                                            !app.export_preset.watermark_enabled;
                                        cx.notify();
                                    }))
                                    .child(if self.export_preset.watermark_enabled {
                                        "Enabled"
                                    } else {
                                        "Off"
                                    }),
                            ),
                    )
                    .when(self.export_preset.watermark_enabled, |col| {
                        col.child(self.render_text_box(
                            InputFieldId::ExportWatermarkText,
                            &self.export_watermark_buf,
                            "© {year} {creator}",
                            false,
                            cx,
                        ))
                        .child(
                            div()
                                .flex()
                                .gap_1()
                                .children(WatermarkPosition::ALL.into_iter().map(|pos| {
                                    let active = self.export_preset.watermark_position == pos;
                                    div()
                                        .id(ElementId::Name(SharedString::from(format!(
                                            "wpos-{pos:?}"
                                        ))))
                                        .flex_1()
                                        .py(px(2.0))
                                        .rounded_sm()
                                        .text_xs()
                                        .flex()
                                        .justify_center()
                                        .cursor_pointer()
                                        .bg(if active {
                                            rgb(0x23385c)
                                        } else {
                                            rgb(BG_CARD)
                                        })
                                        .border_1()
                                        .border_color(if active {
                                            rgb(ACCENT_BLUE)
                                        } else {
                                            rgb(BORDER_SUBTLE)
                                        })
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .on_click(cx.listener(move |app, _, _, cx| {
                                            app.export_preset.watermark_position = pos;
                                            cx.notify();
                                        }))
                                        .child(pos.label())
                                })),
                        )
                    })
                    // Save preset row
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .mt_1()
                            .child(div().flex_1().child(self.render_text_box(
                                InputFieldId::ExportPresetName,
                                &self.export_preset_name_buf,
                                "Save as preset name (Enter)...",
                                false,
                                cx,
                            )))
                            .child(
                                div()
                                    .id("btn-save-epre")
                                    .px_2()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(rgb(BG_CARD))
                                    .border_1()
                                    .border_color(rgb(BORDER_SUBTLE))
                                    .text_xs()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.handle_input_submit(
                                            InputFieldId::ExportPresetName,
                                            cx,
                                        );
                                    }))
                                    .child("Save"),
                            ),
                    )
                    // Primary Export CTA
                    .child(
                        div()
                            .id("btn-exec-export")
                            .mt_1()
                            .py_1p5()
                            .rounded_sm()
                            .bg(rgb(ACCENT_BLUE))
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(0xffffff))
                            .flex()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.export_selected_photo(window, cx);
                            }))
                            .child(if sel_count > 1 && self.mode == ViewMode::Browser {
                                format!(
                                    "Batch Export {sel_count} {} Photos...",
                                    self.export_preset.format.label()
                                )
                            } else {
                                format!("Export {} Photo...", self.export_preset.format.label())
                            }),
                    )
                    .into_any_element()
            }),
        }
    }

    fn render_context_menu(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let menu = self.context_menu?;
        let sel_count = self.selected_indices.len().max(1);
        let idx = menu.photo_index;
        let header_title = if sel_count > 1 {
            format!("{sel_count} photos selected")
        } else {
            self.photos
                .get(idx)
                .map(|e| e.file_name.clone())
                .unwrap_or_else(|| "Photo".to_string())
        };
        let cur_rating = self
            .photos
            .get(idx)
            .and_then(|e| self.metadata_map.get(&e.path))
            .map(|m| m.rating)
            .unwrap_or(0);
        let cur_color = self
            .photos
            .get(idx)
            .and_then(|e| self.metadata_map.get(&e.path))
            .map(|m| m.color_label)
            .unwrap_or(ColorLabel::None);

        #[cfg(target_os = "macos")]
        let reveal_label = "Reveal in Finder";
        #[cfg(not(target_os = "macos"))]
        let reveal_label = "Show in File Manager";

        let copy_path_label = if sel_count > 1 {
            format!("Copy Image Paths ({sel_count})")
        } else {
            "Copy Image Path".to_string()
        };
        let copy_name_label = if sel_count > 1 {
            format!("Copy Filenames ({sel_count})")
        } else {
            "Copy Filename".to_string()
        };

        let sep = || div().my_1().h(px(1.0)).w_full().bg(rgb(BORDER_SUBTLE));

        let menu_row = |id: &'static str,
                        label: String,
                        shortcut: &'static str,
                        danger: bool| {
            div()
                .id(id)
                .px_2p5()
                .py_1()
                .rounded_sm()
                .cursor_pointer()
                .hover(|s| {
                    s.bg(if danger {
                        rgb(0x4c1d24)
                    } else {
                        rgb(ACCENT_BLUE)
                    })
                })
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .text_xs()
                .child(
                    div()
                        .text_color(if danger {
                            rgb(0xfca5a5)
                        } else {
                            rgb(TEXT_PRIMARY)
                        })
                        .child(label),
                )
                .when(!shortcut.is_empty(), |row| {
                    row.child(div().text_color(rgb(TEXT_MUTED)).child(shortcut))
                })
        };

        Some(
            div()
                .id("photo-ctx-backdrop")
                .absolute()
                .inset_0()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|app, _, _, cx| {
                        app.context_menu = None;
                        cx.notify();
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|app, _, _, cx| {
                        app.context_menu = None;
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .id("photo-ctx-panel")
                        .absolute()
                        .left(px(menu.x))
                        .top(px(menu.y))
                        .w(px(248.0))
                        .p_1p5()
                        .rounded_md()
                        .bg(rgb(0x222227))
                        .border_1()
                        .border_color(rgb(0x454552))
                        .shadow_lg()
                        .flex()
                        .flex_col()
                        .gap(px(1.0))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .on_mouse_down(MouseButton::Right, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        // Header
                        .child(
                            div()
                                .px_2p5()
                                .py_1()
                                .text_xs()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(TEXT_SECONDARY))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .child(header_title),
                        )
                        .child(sep())
                        // File paths & OS integration (front and center!)
                        .child(menu_row("ctx-copy-path", copy_path_label, "⌘⌥C", false).on_click(
                            cx.listener(|app, _, _, cx| {
                                app.context_menu = None;
                                app.copy_selected_image_paths(false, cx);
                            }),
                        ))
                        .child(menu_row("ctx-copy-name", copy_name_label, "", false).on_click(
                            cx.listener(|app, _, _, cx| {
                                app.context_menu = None;
                                app.copy_selected_image_paths(true, cx);
                            }),
                        ))
                        .child(
                            menu_row("ctx-reveal", reveal_label.to_string(), "", false).on_click(
                                cx.listener(|app, _, _, cx| {
                                    app.context_menu = None;
                                    app.reveal_selected_in_file_manager(cx);
                                }),
                            ),
                        )
                        .child(sep())
                        // Views & similarity
                        .child(
                            menu_row("ctx-loupe", "Open in Loupe".to_string(), "Space", false)
                                .on_click(cx.listener(move |app, _, window, cx| {
                                    app.context_menu = None;
                                    app.open_in_loupe(idx, window, cx);
                                })),
                        )
                        .child(
                            menu_row("ctx-edit", "Edit Photo".to_string(), "D", false).on_click(
                                cx.listener(move |app, _, window, cx| {
                                    app.context_menu = None;
                                    app.reset_zoom_pan();
                                    app.open_in_editor(idx, window, cx);
                                }),
                            ),
                        )
                        .child(
                            menu_row(
                                "ctx-compare",
                                "Compare Side-by-Side".to_string(),
                                "C",
                                false,
                            )
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.context_menu = None;
                                app.open_in_compare(window, cx);
                            })),
                        )
                        .child(
                            menu_row(
                                "ctx-similar",
                                "Sort by Visual Similarity".to_string(),
                                "⇧V",
                                false,
                            )
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.context_menu = None;
                                app.activate_similarity_sort(window, cx);
                            })),
                        )
                        .child(sep())
                        // Quick Rating & Color Label bar
                        .child(
                            div()
                                .px_2()
                                .py_1()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .child(
                                            div()
                                                .id("ctx-rate-0")
                                                .px_1()
                                                .rounded_sm()
                                                .text_xs()
                                                .cursor_pointer()
                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                .text_color(rgb(TEXT_MUTED))
                                                .on_click(cx.listener(|app, _, window, cx| {
                                                    app.context_menu = None;
                                                    app.set_rating_for_selection(0, window, cx);
                                                }))
                                                .child("✕"),
                                        )
                                        .children((1u8..=5).map(|star| {
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "ctx-rate-{star}"
                                                ))))
                                                .px(px(2.0))
                                                .rounded_sm()
                                                .text_xs()
                                                .cursor_pointer()
                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                .text_color(if star <= cur_rating {
                                                    rgb(ACCENT_STAR)
                                                } else {
                                                    rgb(TEXT_MUTED)
                                                })
                                                .on_click(cx.listener(
                                                    move |app, _, window, cx| {
                                                        app.context_menu = None;
                                                        app.set_rating_for_selection(
                                                            star, window, cx,
                                                        );
                                                    },
                                                ))
                                                .child("★")
                                        })),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(4.0))
                                        .children(ColorLabel::ALL.iter().skip(1).copied().map(
                                            |col| {
                                                let active = cur_color == col;
                                                div()
                                                    .id(ElementId::Name(SharedString::from(
                                                        format!("ctx-col-{col:?}"),
                                                    )))
                                                    .size(px(11.0))
                                                    .rounded_full()
                                                    .cursor_pointer()
                                                    .bg(rgb(col.rgb_hex()))
                                                    .border_1()
                                                    .border_color(if active {
                                                        rgb(0xffffff)
                                                    } else {
                                                        rgb(0x161618)
                                                    })
                                                    .on_click(cx.listener(
                                                        move |app, _, window, cx| {
                                                            app.context_menu = None;
                                                            app.set_color_for_selection(
                                                                col, window, cx,
                                                            );
                                                        },
                                                    ))
                                            },
                                        )),
                                ),
                        )
                        .child(sep())
                        // Metadata, Edits & Geometry
                        .child(
                            menu_row(
                                "ctx-copy-meta",
                                "Copy IPTC Metadata".to_string(),
                                "⌘C",
                                false,
                            )
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.context_menu = None;
                                app.copied_metadata = Some(app.form.to_snapshot_metadata());
                                app.status_message =
                                    "Copied IPTC metadata (Cmd/Ctrl+V to paste)".to_string();
                                cx.notify();
                            })),
                        )
                        .when(self.copied_metadata.is_some(), |col| {
                            col.child(
                                menu_row(
                                    "ctx-paste-meta",
                                    "Paste IPTC Metadata".to_string(),
                                    "⌘V",
                                    false,
                                )
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.context_menu = None;
                                    if let Some(m) = app.copied_metadata.clone() {
                                        app.form.load_from(&m);
                                        app.form.dirty = true;
                                        app.apply_form_to_selection(false, cx);
                                    }
                                })),
                            )
                        })
                        .child(
                            menu_row("ctx-copy-edits", "Copy Edits".to_string(), "⌘⇧C", false)
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.context_menu = None;
                                    app.copy_edits_from_selection(cx);
                                })),
                        )
                        .when(self.copied_edits.is_some(), |col| {
                            col.child(
                                menu_row(
                                    "ctx-paste-edits",
                                    "Paste Edits".to_string(),
                                    "⌘⇧V",
                                    false,
                                )
                                .on_click(cx.listener(|app, _, window, cx| {
                                    app.context_menu = None;
                                    app.paste_edits_to_selection(window, cx);
                                })),
                            )
                        })
                        .child(
                            menu_row("ctx-rot-cw", "Rotate 90° CW".to_string(), "]", false)
                                .on_click(cx.listener(|app, _, window, cx| {
                                    app.context_menu = None;
                                    app.rotate_selection(1, window, cx);
                                })),
                        )
                        .child(
                            menu_row("ctx-rot-ccw", "Rotate 90° CCW".to_string(), "[", false)
                                .on_click(cx.listener(|app, _, window, cx| {
                                    app.context_menu = None;
                                    app.rotate_selection(3, window, cx);
                                })),
                        )
                        .child(sep())
                        // Batch Rename & Export
                        .child(
                            menu_row(
                                "ctx-rename",
                                if sel_count > 1 {
                                    format!("Batch Rename ({sel_count})...")
                                } else {
                                    "Rename...".to_string()
                                },
                                "F2",
                                false,
                            )
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.context_menu = None;
                                app.active_drawer = ActiveDrawer::Rename;
                                cx.notify();
                            })),
                        )
                        .child(
                            menu_row(
                                "ctx-export",
                                if sel_count > 1 {
                                    format!("Export ({sel_count})...")
                                } else {
                                    "Export...".to_string()
                                },
                                "E",
                                false,
                            )
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.context_menu = None;
                                app.active_drawer = ActiveDrawer::Export;
                                cx.notify();
                            })),
                        )
                        .child(sep())
                        .child(
                            menu_row(
                                "ctx-trash",
                                if sel_count > 1 {
                                    format!("Move {sel_count} Photos to Trash")
                                } else {
                                    "Move to Trash".to_string()
                                },
                                "X",
                                true,
                            )
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.context_menu = None;
                                app.trash_selection(window, cx);
                            })),
                        ),
                ),
        )
    }

    fn render_shortcuts_modal(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if !self.show_shortcuts_help {
            return None;
        }
        Some(
            div()
                .id("shortcuts-backdrop")
                .absolute()
                .inset_0()
                .bg(rgba(0x09090bcc))
                .flex()
                .items_center()
                .justify_center()
                .p_6()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|app, _, _, cx| {
                        app.show_shortcuts_help = false;
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .id("shortcuts-modal")
                        .w(px(860.0))
                        .max_h(px(700.0))
                        .overflow_y_scroll()
                        .rounded_lg()
                        .bg(rgb(BG_SIDEBAR))
                        .border_1()
                        .border_color(rgb(ACCENT_BLUE))
                        .p_5()
                        .flex()
                        .flex_col()
                        .gap_4()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .pb_2()
                                .border_b_1()
                                .border_color(rgb(BORDER_SUBTLE))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .child(
                                            div()
                                                .text_base()
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .child("Keyboard Shortcuts — Aagedal Photo Agent"),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(TEXT_MUTED))
                                                .child("Press ? or Esc anytime to toggle this reference"),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("btn-close-shortcuts")
                                        .px_2p5()
                                        .py_1()
                                        .rounded_sm()
                                        .bg(rgb(BG_CARD))
                                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                        .text_xs()
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|app, _, _, cx| {
                                            app.show_shortcuts_help = false;
                                            cx.notify();
                                        }))
                                        .child("Close (Esc)"),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_wrap()
                                .gap_4()
                                .children(SHORTCUT_GROUPS.iter().map(|group| {
                                    div()
                                        .w(px(390.0))
                                        .p_3()
                                        .rounded_md()
                                        .bg(rgb(BG_SURFACE))
                                        .border_1()
                                        .border_color(rgb(BORDER_SUBTLE))
                                        .flex()
                                        .flex_col()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .pb_1()
                                                .border_b_1()
                                                .border_color(rgb(BORDER_SUBTLE))
                                                .text_xs()
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(rgb(0x93c5fd))
                                                .child(group.title),
                                        )
                                        .children(group.items.iter().map(|doc| {
                                            div()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap_2()
                                                .text_xs()
                                                .child(
                                                    div()
                                                        .text_color(rgb(TEXT_SECONDARY))
                                                        .child(doc.description),
                                                )
                                                .child(
                                                    div()
                                                        .px_1p5()
                                                        .py(px(1.0))
                                                        .rounded_sm()
                                                        .bg(rgb(BG_CARD))
                                                        .border_1()
                                                        .border_color(rgb(BORDER_SUBTLE))
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .whitespace_nowrap()
                                                        .child(doc.keys),
                                                )
                                        }))
                                })),
                        ),
                ),
        )
    }

    fn render_status_bar(&self) -> impl IntoElement {
        div()
            .h(px(24.0))
            .w_full()
            .px_3()
            .flex()
            .items_center()
            .justify_between()
            .bg(rgb(BG_SURFACE))
            .border_t_1()
            .border_color(rgb(BORDER_SUBTLE))
            .text_xs()
            .child(
                div()
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(self.status_message.clone()),
            )
            .child(
                div()
                    .text_color(rgb(TEXT_MUTED))
                    .child("Space: Loupe  C: Compare  D: Edit  0-5: Stars  6-9: Color  X: Trash  Cmd+Z: Undo  ?: Shortcuts"),
            )
    }
}

impl Render for PhotoApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("root-app")
            .track_focus(&self.focus_handle)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(rgb(BG_CANVAS))
            .text_color(rgb(TEXT_PRIMARY))
            .on_key_down(cx.listener(|app, ev, window, cx| {
                app.handle_key_down(ev, window, cx);
            }))
            .on_mouse_move(cx.listener(|app, ev: &MouseMoveEvent, window, cx| {
                if let Some(drag) = app.active_drag.clone() {
                    if ev.dragging() {
                        app.apply_slider_pointer(
                            drag.param,
                            drag.bounds,
                            ev.position.x,
                            false,
                            window,
                            cx,
                        );
                    } else {
                        app.active_drag = None;
                        if let Some(prev) = app.drag_start_edits.take()
                            && let Some(path) = app.editing_path.clone()
                        {
                            app.push_edit_undo(&path, prev);
                            app.invalidate_preview_cache(&path, window);
                        }
                        app.persist_current_edits_to_xmp();
                    }
                } else if app.redact_drag_start.is_some() {
                    if ev.dragging() {
                        let mx: f32 = ev.position.x.into();
                        let my: f32 = ev.position.y.into();
                        if let Some(pt) = app.map_edit_viewport_point(mx, my) {
                            app.redact_drag_current = Some(pt);
                            cx.notify();
                        }
                    } else {
                        app.commit_redact_drag(window, cx);
                    }
                } else if let Some((sx, sy, spx, spy)) = app.pan_drag_start {
                    if ev.dragging() && app.zoom_level > 1.05 {
                        let mx: f32 = ev.position.x.into();
                        let my: f32 = ev.position.y.into();
                        app.pan_x = (spx + (mx - sx)).clamp(-1600.0, 1600.0);
                        app.pan_y = (spy + (my - sy)).clamp(-1200.0, 1200.0);
                        cx.notify();
                    } else {
                        app.pan_drag_start = None;
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|app, _ev: &MouseUpEvent, window, cx| {
                    app.pan_drag_start = None;
                    if app.redact_drag_start.is_some() {
                        app.commit_redact_drag(window, cx);
                    }
                    if app.active_drag.take().is_some() {
                        if let Some(prev) = app.drag_start_edits.take()
                            && let Some(path) = app.editing_path.clone()
                        {
                            app.push_edit_undo(&path, prev);
                            app.invalidate_preview_cache(&path, window);
                        }
                        app.persist_current_edits_to_xmp();
                    }
                }),
            )
            .child(self.render_top_bar(cx))
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .flex()
                    .overflow_hidden()
                    .when(self.show_sidebar, |row| {
                        row.child(self.render_left_sidebar(cx))
                    })
                    .child(match self.mode {
                        ViewMode::Browser => self.render_browser_center(cx).into_any_element(),
                        ViewMode::Loupe => self.render_loupe_center(cx).into_any_element(),
                        ViewMode::Compare => self.render_compare_center(cx).into_any_element(),
                        ViewMode::Edit => self.render_edit_center(cx).into_any_element(),
                    })
                    .children(self.render_drawer(cx))
                    .when(self.show_inspector, |row| {
                        row.child(match self.mode {
                            ViewMode::Edit => self.render_edit_inspector(cx).into_any_element(),
                            ViewMode::Browser | ViewMode::Loupe | ViewMode::Compare => {
                                self.render_metadata_inspector(cx).into_any_element()
                            }
                        })
                    }),
            )
            .child(self.render_status_bar())
            .children(self.render_context_menu(cx))
            .children(self.render_shortcuts_modal(cx))
    }
}
