use crate::decoder::{
    DecodedWorking, PhotoDecoder, PhotoEntry, RawlerDecoder, SystemLocation, bgra8_to_render_image,
    ensure_demo_folder, list_subdirectories, list_system_locations, scan_directory,
};
use crate::edits::{
    BrushDab, CropPreset, CropRect, DEFAULT_TONE_CURVE, EditSettings, MaskKind, MaskLayer,
    RedactRegion, RedactStyle, ScopeMode, apply_post_layers_bgra, eval_tone_curve,
    render_scope_bgra8,
};
use crate::export::{
    ExportFormat, ExportMetadataPolicy, ExportPreset, RESIZE_OPTIONS, WatermarkPosition,
    check_required_fields, export_single_photo, load_export_presets, resize_label,
    resolve_export_filename, save_export_presets,
};
use crate::faces::{FaceDatabase, crop_face_avatar, detect_faces_in_image};
use crate::ingest::{
    IngestConfig, IngestMode, resolve_ingest_dest_dir, run_ingest_batch, scan_ingest_sources,
};
use crate::menu_actions;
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
    KeywordCategory, MetadataTemplate, VARIABLE_CATALOG, WorkspaceSettings,
    apply_structured_keyword, load_custom_variables, load_favorites, load_keyword_tree,
    load_templates, load_workspace_settings, resolve_metadata_in_place, save_custom_variables,
    save_favorites, save_keyword_tree, save_templates, save_workspace_settings,
};
use crate::trash::{TrashBatch, move_photo_to_trash, restore_trashed_photo};
use crate::ui::icons;
use crate::ui::text_input::{TextFieldBuffer, TextKeyAction};
use crate::upload::{
    UploadDestination, UploadProtocol, UploadedTracker, load_upload_destinations,
    save_upload_destinations, upload_file_to_destination,
};
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyView, AppContext, Bounds, ClipboardItem, Context, ElementId, FocusHandle,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ObjectFit, ParentElement, PathBuilder, PathPromptOptions, Pixels, Point, Render,
    RenderImage, ScrollDelta, ScrollEvent, SharedString, StatefulInteractiveElement, Styled,
    StyledImage, Window, WindowControlArea, canvas, div, img, point, px, relative, rgb, rgba,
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
    HasMetadata,
    MissingCaption,
    HasFaces,
    UploadedOnly,
}

impl QuickFilter {
    const ALL: [QuickFilter; 7] = [
        Self::All,
        Self::RawOnly,
        Self::EditedOnly,
        Self::HasMetadata,
        Self::MissingCaption,
        Self::HasFaces,
        Self::UploadedOnly,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::All => "All Images",
            Self::RawOnly => "RAW Only",
            Self::EditedOnly => "Edited Only",
            Self::HasMetadata => "Has Metadata",
            Self::MissingCaption => "Missing Caption",
            Self::HasFaces => "Has Detected Faces",
            Self::UploadedOnly => "Uploaded / Delivered",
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
    const ALL: [SortField; 6] = [
        Self::Name,
        Self::DateAdded,
        Self::Date,
        Self::Rating,
        Self::Size,
        Self::Similarity,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::DateAdded => "Date Added",
            Self::Date => "Date Captured",
            Self::Rating => "Rating",
            Self::Size => "File Size",
            Self::Similarity => "Similarity",
        }
    }

    fn next(self) -> Self {
        match self {
            Self::Name => Self::DateAdded,
            Self::DateAdded => Self::Date,
            Self::Date => Self::Rating,
            Self::Rating => Self::Size,
            Self::Size => Self::Similarity,
            Self::Similarity => Self::Name,
        }
    }

    fn as_key(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::DateAdded => "date_added",
            Self::Date => "date",
            Self::Rating => "rating",
            Self::Size => "size",
            Self::Similarity => "name",
        }
    }

    fn from_key(key: &str) -> Self {
        match key {
            "date_added" => Self::DateAdded,
            "date" => Self::Date,
            "rating" => Self::Rating,
            "size" => Self::Size,
            _ => Self::Name,
        }
    }
}

const THUMB_WIDTH_MIN: f32 = 132.0;
const THUMB_WIDTH_MAX: f32 = 340.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolbarPopover {
    None,
    Framing,
    MetaFilter,
    SortField,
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
    Ingest,
    Upload,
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
    IngestSubfolder,
    IngestRenamePattern,
    IngestStartSeq,
    UploadDestName,
    UploadTarget,
    UploadUsername,
    UploadPassword,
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
    // Local layer & tool sliders
    LayerOpacity,
    LayerFeather,
    BrushSize,
    BrushHardness,
    BrushFlow,
    AnonBlurRadius,
    AnonMosaicSize,
}

impl SliderParam {
    const ALL: [SliderParam; 21] = [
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
        Self::LayerOpacity,
        Self::LayerFeather,
        Self::BrushSize,
        Self::BrushHardness,
        Self::BrushFlow,
        Self::AnonBlurRadius,
        Self::AnonMosaicSize,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Temperature => "WB Temp",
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
            Self::LayerOpacity => "Opacity",
            Self::LayerFeather => "Feather",
            Self::BrushSize => "Size",
            Self::BrushHardness => "Hardness",
            Self::BrushFlow => "Flow",
            Self::AnonBlurRadius => "Blur Radius",
            Self::AnonMosaicSize => "Mosaic Size",
        }
    }

    fn range(self) -> (f32, f32) {
        match self {
            Self::Exposure => (-5.0, 5.0),
            Self::Sharpness => (0.0, 100.0),
            Self::LayerOpacity | Self::LayerFeather | Self::BrushHardness | Self::BrushFlow => {
                (0.0, 100.0)
            }
            Self::BrushSize => (2.0, 100.0),
            Self::AnonBlurRadius => (1.0, 40.0),
            Self::AnonMosaicSize => (4.0, 64.0),
            _ => (-100.0, 100.0),
        }
    }

    fn default_value(self) -> f32 {
        match self {
            Self::LayerOpacity | Self::BrushFlow => 100.0,
            Self::LayerFeather => 45.0,
            Self::BrushSize => 20.0,
            Self::BrushHardness => 50.0,
            Self::AnonBlurRadius => 18.0,
            Self::AnonMosaicSize => 28.0,
            _ => 0.0,
        }
    }

    fn is_tool_slider(self) -> bool {
        matches!(self, Self::BrushSize | Self::BrushHardness | Self::BrushFlow)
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
            _ => self.default_value(),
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
            _ => {}
        }
    }

    fn get_layer(self, l: &MaskLayer) -> f32 {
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
            Self::LayerOpacity => (l.opacity * 100.0).round(),
            Self::LayerFeather => (l.feather * 100.0).round(),
            Self::AnonBlurRadius => l.anon_blur_radius,
            Self::AnonMosaicSize => l.anon_mosaic_size,
            _ => self.default_value(),
        }
    }

    fn set_layer(self, l: &mut MaskLayer, value: f32) {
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
            Self::LayerOpacity => l.opacity = (rounded / 100.0).clamp(0.0, 1.0),
            Self::LayerFeather => l.feather = (rounded / 100.0).clamp(0.01, 1.0),
            Self::AnonBlurRadius => l.anon_blur_radius = rounded,
            Self::AnonMosaicSize => l.anon_mosaic_size = rounded,
            _ => {}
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
            Self::LayerOpacity
            | Self::LayerFeather
            | Self::BrushSize
            | Self::BrushHardness
            | Self::BrushFlow => format!("{}%", value.round() as i32),
            Self::AnonBlurRadius | Self::AnonMosaicSize | Self::Sharpness => {
                format!("{}", value.round() as i32)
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
            Self::Saturation | Self::Vibrance => Some((0x4a4a55, 0xb57c3b)),
            _ => None,
        }
    }
}

#[derive(Clone)]
struct ActiveSliderDrag {
    param: SliderParam,
    bounds: Bounds<Pixels>,
}

struct SimpleTooltip {
    text: SharedString,
}

impl Render for SimpleTooltip {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py(px(3.5))
            .rounded_md()
            .bg(rgb(0x282830))
            .border_1()
            .border_color(rgb(0x484856))
            .shadow_md()
            .text_size(px(11.0))
            .text_color(rgb(TEXT_PRIMARY))
            .whitespace_nowrap()
            .child(self.text.clone())
    }
}

fn make_tooltip(
    text: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut gpui::App) -> AnyView + 'static {
    let text = text.into();
    move |_window, cx| {
        let t = text.clone();
        cx.new(|_| SimpleTooltip { text: t }).into()
    }
}

struct EditBaseCache {
    path: Option<PathBuf>,
    global_key: EditSettings,
    width: u32,
    height: u32,
    bgra: Vec<u8>,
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

#[derive(Debug, Clone, Copy)]
struct StarFilterDrag {
    start_star: u8,
    dragged: bool,
}

fn color_slot_from_x(bounds: Bounds<Pixels>, mouse_x: Pixels, count: usize) -> Option<usize> {
    let w: f32 = bounds.size.width.into();
    if w <= 1.0 || count == 0 {
        return None;
    }
    let x: f32 = mouse_x.into();
    let left: f32 = bounds.origin.x.into();
    let t = ((x - left) / w).clamp(0.0, 0.999_9);
    Some(((t * count as f32).floor() as usize).min(count - 1))
}

fn star_from_x(bounds: Bounds<Pixels>, mouse_x: Pixels) -> u8 {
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

fn tone_curve_hit(bounds: Bounds<Pixels>, pos: Point<Pixels>) -> (usize, f32) {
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

fn tone_curve_y_from_pointer(bounds: Bounds<Pixels>, mouse_y: Pixels) -> f32 {
    let by: f32 = bounds.origin.y.into();
    let bh: f32 = bounds.size.height.into();
    let my: f32 = mouse_y.into();
    if bh <= 1.0 {
        return 0.5;
    }
    (1.0 - (my - by) / bh).clamp(0.0, 1.0)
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
    show_sidebar_scopes: bool,
    auto_advance: bool,
    active_drawer: ActiveDrawer,
    toolbar_popover: ToolbarPopover,
    framing_btn_bounds: Rc<Cell<Bounds<Pixels>>>,
    meta_filter_btn_bounds: Rc<Cell<Bounds<Pixels>>>,
    sort_field_btn_bounds: Rc<Cell<Bounds<Pixels>>>,
    thumb_card_width: f32,
    thumb_slider_bounds: Rc<Cell<Bounds<Pixels>>>,
    thumb_slider_dragging: bool,
    thumb_fill: bool,
    show_format_badge: bool,
    show_filename: bool,
    grid_width: Rc<Cell<f32>>,
    loupe_viewport_size: Rc<Cell<(f32, f32)>>,
    favorites: Vec<PathBuf>,
    subfolders: Vec<PathBuf>,
    locations: Vec<SystemLocation>,

    // Filters & sorting
    filter_colors: HashSet<ColorLabel>,
    filter_min_rating: u8,
    filter_face_cluster: Option<u64>,
    quick_filter: QuickFilter,
    sort_field: SortField,
    sort_ascending: bool,
    search_input: TextFieldBuffer,
    color_filter_bounds: Rc<Cell<Bounds<Pixels>>>,
    color_filter_drag: Option<(bool, usize)>,
    star_filter_bounds: Rc<Cell<Bounds<Pixels>>>,
    star_filter_drag: Option<StarFilterDrag>,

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

    // Photo Ingest state
    ingest_config: IngestConfig,
    ingest_sources: Vec<PathBuf>,
    ingest_subfolder_buf: TextFieldBuffer,
    ingest_rename_buf: TextFieldBuffer,
    ingest_start_seq_buf: TextFieldBuffer,
    is_ingesting: bool,

    // Upload / Delivery state
    upload_destinations: Vec<UploadDestination>,
    upload_dest_index: usize,
    upload_dest_name_buf: TextFieldBuffer,
    upload_target_buf: TextFieldBuffer,
    upload_username_buf: TextFieldBuffer,
    upload_password_buf: TextFieldBuffer,
    uploaded_tracker: UploadedTracker,
    is_uploading: bool,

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
    edit_base_cache: Option<EditBaseCache>,
    is_developing_raw: bool,
    rendered_preview: Option<Arc<RenderImage>>,
    last_edit_ms: f32,
    show_before: bool,

    // Non-destructive Local Mask Layers & Redact state (Edit mode)
    selected_layer_id: Option<u64>,
    show_crop_panel: bool,
    show_mask_overlay: bool,
    brush_painting: bool,
    brush_erase: bool,
    brush_size: f32,
    brush_hardness: f32,
    brush_flow: f32,
    layer_canvas_dragging: bool,
    layer_drag_start: Option<(f32, f32)>,
    edit_cursor_local: Option<(f32, f32)>,
    redact_draw_mode: bool,
    redact_style: RedactStyle,
    redact_drag_start: Option<(f32, f32)>,
    redact_drag_current: Option<(f32, f32)>,
    edit_viewport_bounds: Rc<Cell<Bounds<Pixels>>>,

    // Slider & Tone Curve drag state
    slider_bounds: HashMap<SliderParam, Rc<Cell<Bounds<Pixels>>>>,
    active_drag: Option<ActiveSliderDrag>,
    tone_curve_bounds: Rc<Cell<Bounds<Pixels>>>,
    tone_curve_drag: Option<usize>,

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
        let ingest_config = IngestConfig::default();
        let upload_destinations = load_upload_destinations();
        let active_upload = upload_destinations.first().cloned().unwrap_or_default();
        let ws = load_workspace_settings();
        let startup_dir = initial_dir.or_else(|| {
            ws.last_dir
                .clone()
                .filter(|p| p.is_dir())
        });

        let mut app = Self {
            focus_handle,
            decoder: Arc::new(RawlerDecoder::new()),
            mode: ViewMode::Browser,
            show_sidebar: ws.show_sidebar,
            show_inspector: ws.show_inspector,
            show_face_bar: ws.show_face_bar,
            show_loupe_hud: true,
            show_face_boxes: false,
            show_shortcuts_help: false,
            show_sidebar_scopes: ws.show_sidebar_scopes,
            auto_advance: ws.auto_advance,
            active_drawer: ActiveDrawer::None,
            toolbar_popover: ToolbarPopover::None,
            framing_btn_bounds: Rc::new(Cell::new(Bounds::default())),
            meta_filter_btn_bounds: Rc::new(Cell::new(Bounds::default())),
            sort_field_btn_bounds: Rc::new(Cell::new(Bounds::default())),
            thumb_card_width: ws.thumb_card_width.clamp(THUMB_WIDTH_MIN, THUMB_WIDTH_MAX),
            thumb_slider_bounds: Rc::new(Cell::new(Bounds::default())),
            thumb_slider_dragging: false,
            thumb_fill: ws.thumb_fill,
            show_format_badge: ws.show_format_badge,
            show_filename: ws.show_filename,
            grid_width: Rc::new(Cell::new(820.0)),
            loupe_viewport_size: Rc::new(Cell::new((960.0, 640.0))),
            favorites: load_favorites(),
            subfolders: Vec::new(),
            locations: list_system_locations(),
            filter_colors: HashSet::new(),
            filter_min_rating: 0,
            filter_face_cluster: None,
            quick_filter: QuickFilter::All,
            sort_field: SortField::from_key(&ws.sort_field),
            sort_ascending: ws.sort_ascending,
            search_input: TextFieldBuffer::single_line(""),
            color_filter_bounds: Rc::new(Cell::new(Bounds::default())),
            color_filter_drag: None,
            star_filter_bounds: Rc::new(Cell::new(Bounds::default())),
            star_filter_drag: None,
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
            ingest_subfolder_buf: TextFieldBuffer::single_line(
                ingest_config.subfolder_pattern.clone(),
            ),
            ingest_rename_buf: TextFieldBuffer::single_line(ingest_config.rename_pattern.clone()),
            ingest_start_seq_buf: TextFieldBuffer::single_line(
                ingest_config.start_sequence.to_string(),
            ),
            ingest_config,
            ingest_sources: Vec::new(),
            is_ingesting: false,
            upload_dest_name_buf: TextFieldBuffer::single_line(active_upload.name.clone()),
            upload_target_buf: TextFieldBuffer::single_line(active_upload.target.clone()),
            upload_username_buf: TextFieldBuffer::single_line(active_upload.username.clone()),
            upload_password_buf: TextFieldBuffer::single_line(active_upload.password.clone()),
            upload_destinations,
            upload_dest_index: 0,
            uploaded_tracker: UploadedTracker::default(),
            is_uploading: false,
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
            edit_base_cache: None,
            is_developing_raw: false,
            rendered_preview: None,
            last_edit_ms: 0.0,
            show_before: false,
            selected_layer_id: None,
            show_crop_panel: false,
            show_mask_overlay: false,
            brush_painting: false,
            brush_erase: false,
            brush_size: 20.0,
            brush_hardness: 50.0,
            brush_flow: 100.0,
            layer_canvas_dragging: false,
            layer_drag_start: None,
            edit_cursor_local: None,
            redact_draw_mode: false,
            redact_style: RedactStyle::Mosaic,
            redact_drag_start: None,
            redact_drag_current: None,
            edit_viewport_bounds: Rc::new(Cell::new(Bounds::default())),
            slider_bounds,
            active_drag: None,
            tone_curve_bounds: Rc::new(Cell::new(Bounds::default())),
            tone_curve_drag: None,
            context_menu: None,
            activity_text: "Idle".to_string(),
            status_message:
                "Open a folder of RAW/JPEG/JXL photos or click Demo to explore IPTC/XMP, variables & faces."
                    .to_string(),
        };

        if let Some(dir) = startup_dir {
            app.load_directory(dir, window, cx);
        }

        app
    }

    fn save_workspace_settings(&self) {
        save_workspace_settings(&WorkspaceSettings {
            last_dir: self.current_dir.clone(),
            thumb_card_width: self.thumb_card_width,
            thumb_fill: self.thumb_fill,
            show_filename: self.show_filename,
            show_format_badge: self.show_format_badge,
            show_sidebar: self.show_sidebar,
            show_inspector: self.show_inspector,
            show_face_bar: self.show_face_bar,
            show_sidebar_scopes: self.show_sidebar_scopes,
            auto_advance: self.auto_advance,
            sort_field: self.sort_field.as_key().to_string(),
            sort_ascending: self.sort_ascending,
        });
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
        self.edit_base_cache = None;
        self.editing_path = None;
        self.mode = ViewMode::Browser;
        self.active_input = None;
        self.context_menu = None;
        self.reset_zoom_pan();

        self.subfolders = list_subdirectories(&dir);
        self.locations = list_system_locations();
        self.face_db = FaceDatabase::load(&dir).unwrap_or_else(FaceDatabase::new);
        self.uploaded_tracker = UploadedTracker::load(&dir);
        self.toolbar_popover = ToolbarPopover::None;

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
                self.save_workspace_settings();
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
                if !self.filter_colors.is_empty() {
                    let item_color = meta.map(|m| m.color_label).unwrap_or(ColorLabel::None);
                    if !self.filter_colors.contains(&item_color) {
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
                    QuickFilter::HasMetadata => {
                        let has_meta = meta
                            .map(|m| m.has_saved_metadata || m.has_descriptive_content())
                            .unwrap_or(false);
                        if !has_meta {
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
                    QuickFilter::HasFaces => {
                        let has_face = self
                            .face_db
                            .detections
                            .iter()
                            .any(|f| f.photo_name == entry.file_name);
                        if !has_face {
                            return false;
                        }
                    }
                    QuickFilter::UploadedOnly => {
                        if !self.uploaded_tracker.is_uploaded(&entry.file_name) {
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
                SortField::DateAdded => ea.date_added_secs.cmp(&eb.date_added_secs),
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
        let card_w = self.thumb_card_width;
        let available = (self.grid_width.get() - 28.0).max(card_w);
        let step = card_w + 14.0;
        ((available + 14.0) / step).floor().max(1.0) as usize
    }

    fn thumb_height(&self) -> f32 {
        (self.thumb_card_width * 0.68).round()
    }

    fn has_active_filters(&self) -> bool {
        !self.filter_colors.is_empty()
            || self.filter_min_rating > 0
            || self.filter_face_cluster.is_some()
            || self.quick_filter != QuickFilter::All
            || !self.search_input.value.trim().is_empty()
    }

    fn clear_all_filters(&mut self, cx: &mut Context<Self>) {
        self.filter_colors.clear();
        self.filter_min_rating = 0;
        self.filter_face_cluster = None;
        self.quick_filter = QuickFilter::All;
        self.search_input.clear();
        self.status_message = "Cleared all filters".to_string();
        cx.notify();
    }

    fn apply_thumb_slider_pointer(&mut self, mouse_x: Pixels, cx: &mut Context<Self>) {
        let bounds = self.thumb_slider_bounds.get();
        let w: f32 = bounds.size.width.into();
        if w <= 1.0 {
            return;
        }
        let x: f32 = mouse_x.into();
        let left: f32 = bounds.origin.x.into();
        let t = ((x - left) / w).clamp(0.0, 1.0);
        self.thumb_card_width =
            (THUMB_WIDTH_MIN + t * (THUMB_WIDTH_MAX - THUMB_WIDTH_MIN)).round();
        cx.notify();
    }

    fn apply_color_filter_range(&mut self, from_idx: usize, to_idx: usize, paint_on: bool) -> bool {
        let lo = from_idx.min(to_idx);
        let hi = from_idx.max(to_idx).min(ColorLabel::ALL.len() - 1);
        let mut changed = false;
        for &color in &ColorLabel::ALL[lo..=hi] {
            if paint_on {
                changed |= self.filter_colors.insert(color);
            } else {
                changed |= self.filter_colors.remove(&color);
            }
        }
        changed
    }

    fn handle_color_filter_drag_move(&mut self, mouse_x: Pixels, cx: &mut Context<Self>) {
        let Some((paint_on, last_idx)) = self.color_filter_drag else {
            return;
        };
        let Some(idx) =
            color_slot_from_x(self.color_filter_bounds.get(), mouse_x, ColorLabel::ALL.len())
        else {
            return;
        };
        let changed = self.apply_color_filter_range(last_idx, idx, paint_on);
        self.color_filter_drag = Some((paint_on, idx));
        if changed {
            cx.notify();
        }
    }

    fn handle_star_filter_drag_move(&mut self, mouse_x: Pixels, cx: &mut Context<Self>) {
        let Some(mut drag) = self.star_filter_drag else {
            return;
        };
        let target = star_from_x(self.star_filter_bounds.get(), mouse_x);
        if drag.dragged || target != drag.start_star {
            drag.dragged = true;
            self.star_filter_drag = Some(drag);
            if self.filter_min_rating != target {
                self.filter_min_rating = target;
                cx.notify();
            }
        }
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

    fn handle_viewport_scroll(&mut self, ev: &ScrollEvent, cx: &mut Context<Self>) {
        let (dx, dy) = match ev.delta {
            ScrollDelta::Lines(pt) => (pt.x * 28.0, pt.y * 28.0),
            ScrollDelta::Pixels(pt) => (f32::from(pt.x), f32::from(pt.y)),
        };
        if ev.modifiers.shift && self.zoom_level > 1.05 {
            self.pan_x = (self.pan_x + dx).clamp(-1600.0, 1600.0);
            self.pan_y = (self.pan_y + dy).clamp(-1200.0, 1200.0);
            cx.notify();
        } else if dy.abs() > 0.01 {
            let zoom_delta = (dy / 160.0).clamp(-0.35, 0.35);
            self.adjust_zoom(zoom_delta, cx);
        }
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
                self.edit_base_cache = None;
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
        self.selected_layer_id = None;
        self.brush_painting = false;
        self.layer_canvas_dragging = false;
        self.layer_drag_start = None;
        self.edit_cursor_local = None;

        if self.editing_path.as_ref() == Some(&entry.path) && self.working.is_some() {
            self.reprocess_preview(window, cx);
            return;
        }

        self.editing_path = Some(entry.path.clone());
        self.working = None;
        self.edit_base_cache = None;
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
                            app.edit_base_cache = None;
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
                        app.edit_base_cache = None;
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
        // Auto-show red mask highlight on the selected layer until an effect is applied
        // (or whenever the user explicitly toggles Mask Overlay ON).
        let overlay_id = if self.show_before {
            None
        } else if let Some(lid) = self.selected_layer_id {
            let needs_auto_highlight = settings
                .layers
                .iter()
                .find(|l| l.id == lid)
                .is_some_and(|l| !l.has_visible_effect());
            if self.show_mask_overlay || needs_auto_highlight {
                Some(lid)
            } else {
                None
            }
        } else {
            None
        };

        // Cache the pre-layer global BGRA8 image so brushing / local layer tweaks skip
        // rotation, crop, linear RAW tone mapping, and detail sharpening completely!
        let mut global_key = settings.clone();
        global_key.layers.clear();
        global_key.redactions.clear();

        let cache_hit = self
            .edit_base_cache
            .as_ref()
            .is_some_and(|c| c.path == self.editing_path && c.global_key == global_key);

        let (w, h, mut bgra) = if cache_hit {
            let c = self.edit_base_cache.as_ref().unwrap();
            (c.width, c.height, c.bgra.clone())
        } else {
            let (bw, bh, base_bgra) = working.linear.render_base_bgra8_rotated(&global_key);
            self.edit_base_cache = Some(EditBaseCache {
                path: self.editing_path.clone(),
                global_key,
                width: bw,
                height: bh,
                bgra: base_bgra.clone(),
            });
            (bw, bh, base_bgra)
        };

        apply_post_layers_bgra(&mut bgra, w, h, &settings, overlay_id);

        if !self.layer_canvas_dragging {
            self.update_scope_image(&bgra, w, h, window);
        }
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

    #[allow(dead_code)]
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

    fn is_brush_cursor_active(&self) -> bool {
        if self.mode != ViewMode::Edit || self.zoom_level > 1.05 || !self.brush_painting {
            return false;
        }
        let Some(lid) = self.selected_layer_id else {
            return false;
        };
        self.current_edits()
            .layers
            .iter()
            .any(|l| l.id == lid && l.kind == MaskKind::Brush)
    }

    fn update_edit_cursor_local(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        if self.mode != ViewMode::Edit {
            if self.edit_cursor_local.take().is_some() {
                cx.notify();
            }
            return;
        }
        let bounds = self.edit_viewport_bounds.get();
        let bx: f32 = bounds.origin.x.into();
        let by: f32 = bounds.origin.y.into();
        let bw: f32 = bounds.size.width.into();
        let bh: f32 = bounds.size.height.into();
        let mx: f32 = pos.x.into();
        let my: f32 = pos.y.into();

        if bw > 20.0
            && bh > 20.0
            && mx >= bx
            && mx <= bx + bw
            && my >= by
            && my <= by + bh
        {
            // edit_viewport_bounds is inset_4() (16px) inside edit-viewport
            self.edit_cursor_local = Some((mx - bx + 16.0, my - by + 16.0));
            if self.is_brush_cursor_active() {
                cx.notify();
            }
        } else if !self.layer_canvas_dragging && self.edit_cursor_local.take().is_some() {
            cx.notify();
        }
    }

    /// Returns `(center_x, center_y, outer_radius_px, inner_feather_radius_px)` in `edit-viewport`
    /// coordinates when hovering/painting with a Brush layer OR dragging Brush Size/Hardness/Flow sliders.
    fn compute_brush_preview_rings(&self) -> Option<(f32, f32, f32, f32)> {
        if self.mode != ViewMode::Edit || self.zoom_level > 1.05 {
            return None;
        }
        let dragging_brush_slider = self
            .active_drag
            .as_ref()
            .is_some_and(|d| d.param.is_tool_slider());
        if !self.is_brush_cursor_active() && !dragging_brush_slider {
            return None;
        }

        let bounds = self.edit_viewport_bounds.get();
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
        let img_aspect = (rw * crop.w).max(1.0) / (rh * crop.h).max(1.0);
        let box_aspect = bw / bh;
        let (disp_w, disp_h) = if box_aspect > img_aspect {
            (bh * img_aspect, bh)
        } else {
            (bw, bw / img_aspect)
        };

        let (cx_px, cy_px) = if dragging_brush_slider {
            (bw * 0.5 + 16.0, bh * 0.5 + 16.0)
        } else {
            self.edit_cursor_local?
        };

        let radius_norm = (self.brush_size / 420.0).clamp(0.008, 0.28);
        let crop_scale = if cur.crop.is_full() {
            1.0
        } else {
            1.0 / ((crop.w + crop.h) * 0.5).max(0.05)
        };
        let outer_r = (radius_norm * crop_scale * disp_w.min(disp_h)).max(3.0);
        let inner_r = outer_r * (self.brush_hardness / 100.0).clamp(0.0, 0.98);
        Some((cx_px, cy_px, outer_r, inner_r))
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
    // Photo Ingest (Memory Card / Folder Import)
    // -------------------------------------------------------------------------

    fn sync_ingest_from_inputs(&mut self) {
        self.ingest_config.subfolder_pattern = self.ingest_subfolder_buf.value.clone();
        self.ingest_config.rename_pattern = self.ingest_rename_buf.value.clone();
        self.ingest_config.start_sequence = self
            .ingest_start_seq_buf
            .value
            .trim()
            .parse::<usize>()
            .unwrap_or(1)
            .max(1);
    }

    fn pick_ingest_source(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Select Source Folder or Memory Card".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await
                && let Some(dir) = paths.into_iter().next()
            {
                let _ = this.update_in(cx, |app, window, cx| {
                    app.set_ingest_source(dir, window, cx);
                });
            }
        })
        .detach();
    }

    fn set_ingest_source(&mut self, dir: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.ingest_config.source_dir = dir.clone();
        let recursive = self.ingest_config.recursive;
        self.activity_text = format!("Scanning {}...", dir.display());
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let found = cx
                .background_executor()
                .spawn(async move { scan_ingest_sources(&dir, recursive) })
                .await;
            let _ = this.update_in(cx, |app, _window, cx| {
                app.ingest_sources = found;
                app.activity_text = "Idle".to_string();
                app.status_message = format!(
                    "Found {} photo(s) ready to ingest from {}",
                    app.ingest_sources.len(),
                    app.ingest_config.source_dir.display()
                );
                cx.notify();
            });
        })
        .detach();
    }

    fn pick_ingest_dest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Select Ingest Destination Root".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await
                && let Some(dir) = paths.into_iter().next()
            {
                let _ = this.update_in(cx, |app, _window, cx| {
                    app.ingest_config.dest_root = dir;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn execute_ingest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_ingesting {
            return;
        }
        self.sync_ingest_from_inputs();
        if self.ingest_sources.is_empty() {
            self.status_message = "Select a source folder with photos to ingest first".to_string();
            cx.notify();
            return;
        }
        let cfg = self.ingest_config.clone();
        let sources = self.ingest_sources.clone();
        let template = cfg
            .template_name
            .as_ref()
            .and_then(|name| self.templates.iter().find(|t| &t.name == name))
            .cloned();
        let custom_vars = self.custom_vars.clone();

        self.is_ingesting = true;
        self.activity_text = format!("Ingesting {} photo(s)...", sources.len());
        self.status_message = self.activity_text.clone();
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    run_ingest_batch(&cfg, &sources, template.as_ref(), &custom_vars)
                })
                .await;
            let _ = this.update_in(cx, |app, window, cx| {
                app.is_ingesting = false;
                app.activity_text = "Idle".to_string();
                match res {
                    Ok(summary) => {
                        let dest_dir = summary.dest_dir.clone();
                        app.status_message = format!(
                            "Ingested {} photo(s) ({} skipped, {} failed) into {}",
                            summary.ingested,
                            summary.skipped,
                            summary.failed,
                            dest_dir.display()
                        );
                        app.active_drawer = ActiveDrawer::None;
                        if dest_dir.is_dir() && (summary.ingested > 0 || summary.skipped > 0) {
                            app.load_directory(dest_dir, window, cx);
                        } else {
                            cx.notify();
                        }
                    }
                    Err(err) => {
                        app.status_message = format!("Ingest failed: {err}");
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    // -------------------------------------------------------------------------
    // Upload / Delivery Queue (Local / NAS / FTP / FTPS / SFTP)
    // -------------------------------------------------------------------------

    fn active_upload_destination(&self) -> UploadDestination {
        self.upload_destinations
            .get(self.upload_dest_index)
            .cloned()
            .unwrap_or_default()
    }

    fn select_upload_destination(&mut self, idx: usize) {
        if let Some(d) = self.upload_destinations.get(idx).cloned() {
            self.upload_dest_index = idx;
            self.upload_dest_name_buf.set_value(d.name);
            self.upload_target_buf.set_value(d.target);
            self.upload_username_buf.set_value(d.username);
            self.upload_password_buf.set_value(d.password);
        }
    }

    fn sync_upload_from_inputs(&mut self) {
        if let Some(d) = self.upload_destinations.get_mut(self.upload_dest_index) {
            let name = self.upload_dest_name_buf.value.trim();
            if !name.is_empty() {
                d.name = name.to_string();
            }
            d.target = self.upload_target_buf.value.trim().to_string();
            d.username = self.upload_username_buf.value.trim().to_string();
            d.password = self.upload_password_buf.value.clone();
        }
    }

    fn pick_upload_local_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Select Upload Destination Folder".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await
                && let Some(dir) = paths.into_iter().next()
            {
                let _ = this.update_in(cx, |app, _window, cx| {
                    app.upload_target_buf
                        .set_value(dir.to_string_lossy().to_string());
                    app.sync_upload_from_inputs();
                    save_upload_destinations(&app.upload_destinations);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn execute_upload_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_uploading {
            return;
        }
        self.sync_upload_from_inputs();
        self.sync_export_preset_from_inputs();
        save_upload_destinations(&self.upload_destinations);

        let dest = self.active_upload_destination();
        let indices: Vec<usize> = if !self.selected_indices.is_empty() {
            self.selected_indices.iter().copied().collect()
        } else if let Some(p) = self.primary_index {
            vec![p]
        } else {
            Vec::new()
        };
        if indices.is_empty() {
            self.status_message = "Select at least one photo to upload".to_string();
            cx.notify();
            return;
        }

        let jobs: Vec<(PathBuf, String, EditSettings, PhotoMetadata, TechnicalMeta)> = indices
            .into_iter()
            .filter_map(|idx| self.photos.get(idx))
            .map(|entry| {
                let edits = self.edits.get(&entry.path).cloned().unwrap_or_default();
                let meta = self
                    .metadata_map
                    .get(&entry.path)
                    .cloned()
                    .unwrap_or_default();
                let tech = self
                    .technical_map
                    .get(&entry.path)
                    .cloned()
                    .unwrap_or_default();
                (entry.path.clone(), entry.file_name.clone(), edits, meta, tech)
            })
            .collect();

        let total = jobs.len();
        let decoder = self.decoder.clone();
        let export_preset = self.export_preset.clone();
        let custom_vars = self.custom_vars.clone();
        let current_dir = self.current_dir.clone();

        self.is_uploading = true;
        self.activity_text = format!("Uploading {total} photo(s) to {}...", dest.name);
        self.status_message = self.activity_text.clone();
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    let staging_dir = std::env::temp_dir().join(format!(
                        "apa_upload_stage_{}",
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_nanos())
                            .unwrap_or(0)
                    ));
                    if dest.export_before_upload {
                        let _ = std::fs::create_dir_all(&staging_dir);
                    }

                    let mut uploaded_records: Vec<(String, String)> = Vec::new();
                    let mut failed = 0usize;
                    let mut first_err: Option<String> = None;

                    for (idx, (src_path, orig_name, edits, meta, tech)) in
                        jobs.into_iter().enumerate()
                    {
                        let file_to_send = if dest.export_before_upload {
                            let out_name = resolve_export_filename(
                                &export_preset,
                                &src_path,
                                &meta,
                                &tech,
                                &custom_vars,
                                idx + 1,
                            );
                            let staged = staging_dir.join(&out_name);
                            match export_single_photo(
                                &*decoder,
                                &src_path,
                                &staged,
                                &edits,
                                &meta,
                                &tech,
                                &custom_vars,
                                idx + 1,
                                &export_preset,
                            ) {
                                Ok(_) => staged,
                                Err(e) => {
                                    failed += 1;
                                    if first_err.is_none() {
                                        first_err = Some(format!("{orig_name}: {e}"));
                                    }
                                    continue;
                                }
                            }
                        } else {
                            src_path.clone()
                        };

                        let sent_name = file_to_send
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or(&orig_name)
                            .to_string();

                        match upload_file_to_destination(&file_to_send, &dest) {
                            Ok(_) => uploaded_records.push((orig_name, sent_name)),
                            Err(e) => {
                                failed += 1;
                                if first_err.is_none() {
                                    first_err = Some(format!("{orig_name}: {e}"));
                                }
                            }
                        }
                    }

                    if dest.export_before_upload {
                        let _ = std::fs::remove_dir_all(&staging_dir);
                    }

                    (dest.name, uploaded_records, failed, first_err)
                })
                .await;

            let _ = this.update_in(cx, |app, _window, cx| {
                let (dest_name, uploaded_records, failed, first_err) = outcome;
                app.is_uploading = false;
                app.activity_text = "Idle".to_string();
                let ok_count = uploaded_records.len();
                for (orig_name, sent_name) in uploaded_records {
                    app.uploaded_tracker
                        .mark_uploaded(&orig_name, &dest_name, &sent_name);
                }
                if let Some(ref dir) = current_dir {
                    let _ = app.uploaded_tracker.save(dir);
                }
                if failed == 0 {
                    app.status_message =
                        format!("Uploaded {ok_count} photo(s) to '{dest_name}'");
                } else {
                    app.status_message = format!(
                        "Uploaded {ok_count}, {failed} failed ({})",
                        first_err.unwrap_or_else(|| "error".to_string())
                    );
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
            InputFieldId::IngestSubfolder => &mut self.ingest_subfolder_buf,
            InputFieldId::IngestRenamePattern => &mut self.ingest_rename_buf,
            InputFieldId::IngestStartSeq => &mut self.ingest_start_seq_buf,
            InputFieldId::UploadDestName => &mut self.upload_dest_name_buf,
            InputFieldId::UploadTarget => &mut self.upload_target_buf,
            InputFieldId::UploadUsername => &mut self.upload_username_buf,
            InputFieldId::UploadPassword => &mut self.upload_password_buf,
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
                | InputFieldId::IngestSubfolder
                | InputFieldId::IngestRenamePattern
                | InputFieldId::IngestStartSeq
                | InputFieldId::UploadDestName
                | InputFieldId::UploadTarget
                | InputFieldId::UploadUsername
                | InputFieldId::UploadPassword
        )
    }

    fn slider_current_value(&self, param: SliderParam) -> f32 {
        match param {
            SliderParam::BrushSize => self.brush_size,
            SliderParam::BrushHardness => self.brush_hardness,
            SliderParam::BrushFlow => self.brush_flow,
            _ => {
                let s = self.current_edits();
                if let Some(lid) = self.selected_layer_id
                    && let Some(layer) = s.layers.iter().find(|l| l.id == lid)
                {
                    return param.get_layer(layer);
                }
                param.get(&s)
            }
        }
    }

    fn set_slider_value(
        &mut self,
        param: SliderParam,
        val: f32,
        persist_xmp: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (min, max) = param.range();
        let clamped = val.clamp(min, max);
        match param {
            SliderParam::BrushSize => {
                self.brush_size = clamped.round();
                cx.notify();
                return;
            }
            SliderParam::BrushHardness => {
                self.brush_hardness = clamped.round();
                cx.notify();
                return;
            }
            SliderParam::BrushFlow => {
                self.brush_flow = clamped.round();
                cx.notify();
                return;
            }
            _ => {}
        }

        if let Some(lid) = self.selected_layer_id {
            self.update_current_edits(
                |s| {
                    if let Some(layer) = s.layers.iter_mut().find(|l| l.id == lid) {
                        param.set_layer(layer, clamped);
                    }
                },
                persist_xmp,
                window,
                cx,
            );
        } else {
            self.update_current_edits(|s| param.set(s, clamped), persist_xmp, window, cx);
        }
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
        self.set_slider_value(param, val, persist_xmp, window, cx);
    }

    fn add_mask_layer(
        &mut self,
        kind: MaskKind,
        enable_anonymizer: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cur = self.current_edits();
        let next_id = cur.layers.iter().map(|l| l.id).max().unwrap_or(0) + 1;
        let same_kind_count = cur.layers.iter().filter(|l| l.kind == kind).count() + 1;
        let name = format!("{} {same_kind_count}", kind.default_prefix());
        let mut layer = MaskLayer::new(next_id, kind, name.clone());
        layer.anonymizer_enabled = enable_anonymizer;
        self.update_current_edits(
            |s| {
                s.layers.push(layer);
            },
            true,
            window,
            cx,
        );
        self.selected_layer_id = Some(next_id);
        self.redact_draw_mode = false;
        self.brush_painting = kind == MaskKind::Brush;
        if kind == MaskKind::Brush {
            self.reset_zoom_pan();
            self.status_message = format!("{name} created — drag on photo to paint mask");
        } else {
            self.reset_zoom_pan();
            self.status_message = format!("{name} created — drag on photo to position mask");
        }
        cx.notify();
    }

    fn add_face_anonymizer_layer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.editing_path.clone() else {
            return;
        };
        let file_name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        let detections: Vec<_> = self
            .face_db
            .detections
            .iter()
            .filter(|d| d.photo_name == file_name)
            .cloned()
            .collect();
        if detections.is_empty() {
            self.add_mask_layer(MaskKind::Brush, true, window, cx);
            self.status_message =
                "No scanned faces on this photo — created Anonymizer Brush layer (drag to paint)"
                    .to_string();
            cx.notify();
            return;
        }
        let cur = self.current_edits();
        let next_id = cur.layers.iter().map(|l| l.id).max().unwrap_or(0) + 1;
        let mut layer = MaskLayer::new(next_id, MaskKind::Brush, "Faces".to_string());
        layer.anonymizer_enabled = true;
        layer.anon_blur = true;
        layer.anon_mosaic = true;
        for det in &detections {
            let b = det.bbox;
            let cx_f = (b.x + b.w * 0.5).clamp(0.0, 1.0);
            let cy_f = (b.y + b.h * 0.5).clamp(0.0, 1.0);
            let r = (b.w.max(b.h) * 0.62).clamp(0.04, 0.35);
            layer.dabs.push(BrushDab {
                x: cx_f,
                y: cy_f,
                radius: r,
                hardness: 0.55,
                flow: 1.0,
                erase: false,
            });
        }
        self.update_current_edits(
            |s| {
                s.layers.push(layer);
            },
            true,
            window,
            cx,
        );
        self.selected_layer_id = Some(next_id);
        self.brush_painting = true;
        self.status_message = format!(
            "Created Faces anonymizer layer covering {} detected face(s)",
            detections.len()
        );
        cx.notify();
    }

    fn delete_selected_layer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(lid) = self.selected_layer_id.take() else {
            return;
        };
        self.brush_painting = false;
        self.layer_canvas_dragging = false;
        self.layer_drag_start = None;
        self.edit_cursor_local = None;
        self.update_current_edits(
            |s| {
                s.layers.retain(|l| l.id != lid);
            },
            true,
            window,
            cx,
        );
        self.status_message = "Deleted adjustment layer".to_string();
        cx.notify();
    }

    fn paint_brush_stroke_to(
        &mut self,
        pt: (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(lid) = self.selected_layer_id else {
            return;
        };
        let radius = (self.brush_size / 420.0).clamp(0.008, 0.28);
        let hardness = (self.brush_hardness / 100.0).clamp(0.0, 0.98);
        let flow = (self.brush_flow / 100.0).clamp(0.05, 1.0);
        let erase = self.brush_erase;

        // Convert viewport crop-relative point into full rotated image space
        let cur = self.current_edits();
        let c = cur.crop.sanitized();
        let to_full = |(vx, vy): (f32, f32)| -> (f32, f32) {
            ((c.x + vx * c.w).clamp(0.0, 1.0), (c.y + vy * c.h).clamp(0.0, 1.0))
        };
        let end = to_full(pt);
        let is_first_dab = self.layer_drag_start.is_none();
        let start = self.layer_drag_start.map(to_full).unwrap_or(end);

        let dx = end.0 - start.0;
        let dy = end.1 - start.1;
        let dist = (dx * dx + dy * dy).sqrt();
        let min_spacing = (radius * 0.25).max(0.004);
        if !is_first_dab && dist < min_spacing {
            return;
        }
        self.layer_drag_start = Some(pt);

        let step = (radius * 0.35).max(0.006);
        let steps = ((dist / step).ceil() as usize).clamp(1, 24);

        let mut new_dabs = Vec::with_capacity(steps);
        for i in 1..=steps {
            let t = i as f32 / steps as f32;
            new_dabs.push(BrushDab {
                x: start.0 + dx * t,
                y: start.1 + dy * t,
                radius,
                hardness,
                flow,
                erase,
            });
        }
        if dist < 1e-4 {
            new_dabs.clear();
            new_dabs.push(BrushDab {
                x: end.0,
                y: end.1,
                radius,
                hardness,
                flow,
                erase,
            });
        }

        self.update_current_edits(
            |s| {
                if let Some(layer) = s.layers.iter_mut().find(|l| l.id == lid) {
                    layer.dabs.extend(new_dabs);
                }
            },
            false,
            window,
            cx,
        );
    }

    fn update_shape_layer_drag(
        &mut self,
        start_vp: (f32, f32),
        cur_vp: (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(lid) = self.selected_layer_id else {
            return;
        };
        let cur = self.current_edits();
        let c = cur.crop.sanitized();
        let s_pt = (
            (c.x + start_vp.0 * c.w).clamp(0.0, 1.0),
            (c.y + start_vp.1 * c.h).clamp(0.0, 1.0),
        );
        let e_pt = (
            (c.x + cur_vp.0 * c.w).clamp(0.0, 1.0),
            (c.y + cur_vp.1 * c.h).clamp(0.0, 1.0),
        );

        self.update_current_edits(
            |s| {
                if let Some(layer) = s.layers.iter_mut().find(|l| l.id == lid) {
                    match layer.kind {
                        MaskKind::Radial => {
                            layer.cx = s_pt.0;
                            layer.cy = s_pt.1;
                            layer.rx = (e_pt.0 - s_pt.0).abs().max(0.03);
                            layer.ry = (e_pt.1 - s_pt.1).abs().max(0.03);
                        }
                        MaskKind::Box => {
                            layer.cx = (s_pt.0 + e_pt.0) * 0.5;
                            layer.cy = (s_pt.1 + e_pt.1) * 0.5;
                            layer.rx = ((e_pt.0 - s_pt.0).abs() * 0.5).max(0.02);
                            layer.ry = ((e_pt.1 - s_pt.1).abs() * 0.5).max(0.02);
                        }
                        MaskKind::Linear => {
                            layer.x0 = s_pt.0;
                            layer.y0 = s_pt.1;
                            layer.x1 = e_pt.0;
                            layer.y1 = e_pt.1;
                        }
                        MaskKind::Brush => {}
                    }
                }
            },
            false,
            window,
            cx,
        );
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
                if self.toolbar_popover != ToolbarPopover::None {
                    self.toolbar_popover = ToolbarPopover::None;
                    cx.notify();
                } else if self.context_menu.take().is_some() {
                    cx.notify();
                } else if self.active_drawer != ActiveDrawer::None {
                    self.active_drawer = ActiveDrawer::None;
                    cx.notify();
                } else if self.brush_painting {
                    self.brush_painting = false;
                    self.layer_canvas_dragging = false;
                    self.layer_drag_start = None;
                    self.status_message = "Exited Brush Painting mode".to_string();
                    cx.notify();
                } else if self.selected_layer_id.is_some() && self.mode == ViewMode::Edit {
                    self.selected_layer_id = None;
                    self.show_mask_overlay = false;
                    self.reprocess_preview(window, cx);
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
                if !self.filter_colors.remove(&c) {
                    self.filter_colors.insert(c);
                }
                self.status_message = if self.filter_colors.is_empty() {
                    "Cleared color label filter".to_string()
                } else {
                    let names: Vec<&str> = self
                        .filter_colors
                        .iter()
                        .map(|col| col.display_name())
                        .collect();
                    format!("Filtering by color: {}", names.join(", "))
                };
                cx.notify();
            }
            ShortcutAction::ClearFilters => {
                self.clear_all_filters(cx);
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
            ShortcutAction::ToggleIngestDrawer => {
                self.active_drawer = if self.active_drawer == ActiveDrawer::Ingest {
                    ActiveDrawer::None
                } else {
                    ActiveDrawer::Ingest
                };
                cx.notify();
            }
            ShortcutAction::ToggleUploadDrawer => {
                self.active_drawer = if self.active_drawer == ActiveDrawer::Upload {
                    ActiveDrawer::None
                } else {
                    ActiveDrawer::Upload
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
            ShortcutAction::ToggleBrushErase => {
                self.brush_erase = !self.brush_erase;
                self.status_message = if self.brush_erase {
                    "Brush mode: Erase (press X to switch to Add)".to_string()
                } else {
                    "Brush mode: Add (press X to switch to Erase)".to_string()
                };
                cx.notify();
            }
            ShortcutAction::ToggleZoom => {
                if self.mode != ViewMode::Browser {
                    self.toggle_zoom(cx);
                }
            }
            ShortcutAction::ZoomInOrGridLarger => {
                if self.mode == ViewMode::Browser {
                    self.thumb_card_width =
                        (self.thumb_card_width + 24.0).clamp(THUMB_WIDTH_MIN, THUMB_WIDTH_MAX);
                    cx.notify();
                } else {
                    self.adjust_zoom(0.5, cx);
                }
            }
            ShortcutAction::ZoomOutOrGridSmaller => {
                if self.mode == ViewMode::Browser {
                    self.thumb_card_width =
                        (self.thumb_card_width - 24.0).clamp(THUMB_WIDTH_MIN, THUMB_WIDTH_MAX);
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
            InputFieldId::IngestSubfolder
            | InputFieldId::IngestRenamePattern
            | InputFieldId::IngestStartSeq => {
                self.sync_ingest_from_inputs();
                self.active_input = None;
                cx.notify();
            }
            InputFieldId::UploadDestName
            | InputFieldId::UploadTarget
            | InputFieldId::UploadUsername
            | InputFieldId::UploadPassword => {
                self.sync_upload_from_inputs();
                save_upload_destinations(&self.upload_destinations);
                self.active_input = None;
                self.status_message = "Saved upload destination settings".to_string();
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
        const TB_BG: u32 = 0x1f1f22;
        const TB_SEG_BG: u32 = 0x242429;
        const TB_PILL_BG: u32 = 0x2b2b30;
        const TB_PILL_HOVER: u32 = 0x36363c;
        const TB_PILL_ACTIVE: u32 = 0x253858;
        const TB_PILL_BORDER: u32 = 0x3d3d45;
        const TB_DIVIDER: u32 = 0x2d2d33;

        let folder_name = self
            .current_dir
            .as_ref()
            .and_then(|p| p.file_name().and_then(|s| s.to_str()))
            .unwrap_or("Aagedal Photo Agent")
            .to_string();

        let frame_pop = self.toolbar_popover == ToolbarPopover::Framing;
        let meta_pop = self.toolbar_popover == ToolbarPopover::MetaFilter;
        let sort_pop = self.toolbar_popover == ToolbarPopover::SortField;
        let meta_filter_active =
            self.quick_filter != QuickFilter::All || self.filter_face_cluster.is_some();
        let any_color_filter = !self.filter_colors.is_empty();
        let search_focused = self.active_input == Some(InputFieldId::Search);
        let search_has_text = !self.search_input.value.is_empty();

        #[cfg(target_os = "macos")]
        let traffic_light_inset = 76.0_f32;
        #[cfg(not(target_os = "macos"))]
        let traffic_light_inset = 10.0_f32;

        let sidebar_btn = div()
            .id("btn-toggle-sidebar")
            .size(px(32.0))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .bg(if self.show_sidebar {
                rgb(TB_PILL_BG)
            } else {
                rgb(0x252529)
            })
            .border_1()
            .border_color(rgb(TB_PILL_BORDER))
            .hover(|s| s.bg(rgb(TB_PILL_HOVER)))
            .on_click(cx.listener(|app, _, _, cx| {
                app.show_sidebar = !app.show_sidebar;
                app.toolbar_popover = ToolbarPopover::None;
                app.save_workspace_settings();
                cx.notify();
            }))
            .tooltip(make_tooltip("Toggle Sidebar (B)"))
            .child(icons::icon(icons::SIDEBAR, 15.0, TEXT_PRIMARY));

        let view_seg_btn = |id: &'static str,
                            svg_data: &'static [u8],
                            tip: &'static str,
                            active: bool,
                            cx_handler: Box<dyn Fn(&mut PhotoApp, &mut Window, &mut Context<PhotoApp>)>| {
            div()
                .id(id)
                .w(px(34.0))
                .h(px(26.0))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .bg(if active {
                    rgb(TB_PILL_ACTIVE)
                } else {
                    rgb(TB_SEG_BG)
                })
                .when(active, |d| d.border_1().border_color(rgb(0x4b74b8)))
                .hover(|s| {
                    s.bg(if active {
                        rgb(0x2c4670)
                    } else {
                        rgb(TB_PILL_HOVER)
                    })
                })
                .tooltip(make_tooltip(tip))
                .on_click(cx.listener(move |app, _, window, cx| {
                    app.toolbar_popover = ToolbarPopover::None;
                    cx_handler(app, window, cx);
                }))
                .child(icons::icon(
                    svg_data,
                    15.0,
                    if active { 0xdbeafe } else { TEXT_SECONDARY },
                ))
        };

        let start_titlebar_drag = |ev: &MouseDownEvent, window: &mut Window, _: &mut gpui::App| {
            if ev.click_count >= 2 {
                window.titlebar_double_click();
            } else {
                window.start_window_move();
            }
        };

        // Left sidebar-aligned header zone (traffic lights + sidebar toggle)
        let left_zone = if self.show_sidebar {
            div()
                .w(px(236.0))
                .h_full()
                .flex_shrink_0()
                .flex()
                .items_center()
                .pr_2p5()
                .border_r_1()
                .border_color(rgb(TB_DIVIDER))
                .child(
                    div()
                        .w(px(traffic_light_inset))
                        .h_full()
                        .flex_shrink_0()
                        .window_control_area(WindowControlArea::Drag)
                        .on_mouse_down(MouseButton::Left, start_titlebar_drag),
                )
                .child(
                    div()
                        .flex_1()
                        .h_full()
                        .window_control_area(WindowControlArea::Drag)
                        .on_mouse_down(MouseButton::Left, start_titlebar_drag),
                )
                .child(sidebar_btn)
        } else {
            div()
                .h_full()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap_2()
                .pr_1()
                .child(
                    div()
                        .w(px(traffic_light_inset))
                        .h_full()
                        .flex_shrink_0()
                        .window_control_area(WindowControlArea::Drag)
                        .on_mouse_down(MouseButton::Left, start_titlebar_drag),
                )
                .child(sidebar_btn)
        };

        let sort_display_label = if self.is_analyzing_similarity {
            format!("Sim {}/{}", self.similarity_done, self.similarity_total)
        } else {
            self.sort_field.label().to_string()
        };

        let framing_bounds_cell = self.framing_btn_bounds.clone();
        let meta_bounds_cell = self.meta_filter_btn_bounds.clone();
        let sort_bounds_cell = self.sort_field_btn_bounds.clone();
        let color_bounds_cell = self.color_filter_bounds.clone();
        let star_bounds_cell = self.star_filter_bounds.clone();

        div()
            .h(px(52.0))
            .w_full()
            .flex_shrink_0()
            .flex()
            .items_center()
            .bg(rgb(TB_BG))
            .border_b_1()
            .border_color(rgb(TB_DIVIDER))
            // Left traffic lights + Sidebar button
            .child(left_zone)
            // Main unified toolbar body
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .px_3()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .overflow_hidden()
                    // Folder Title (draggable titlebar area)
                    .child(
                        div()
                            .h_full()
                            .flex()
                            .items_center()
                            .flex_shrink_0()
                            .max_w(px(220.0))
                            .window_control_area(WindowControlArea::Drag)
                            .on_mouse_down(MouseButton::Left, start_titlebar_drag)
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(folder_name),
                            ),
                    )
                    // Flexible draggable window titlebar space
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(12.0))
                            .h_full()
                            .window_control_area(WindowControlArea::Drag)
                            .on_mouse_down(MouseButton::Left, start_titlebar_drag),
                    )
                    // View Mode Segmented Controller (Browser Grid | Loupe | Compare | Edit)
                    .child(
                        div()
                            .id("tb-view-segmented")
                            .h(px(32.0))
                            .px(px(3.0))
                            .rounded_full()
                            .bg(rgb(TB_SEG_BG))
                            .border_1()
                            .border_color(rgb(TB_PILL_BORDER))
                            .flex()
                            .items_center()
                            .gap(px(2.0))
                            .flex_shrink_0()
                            .child(view_seg_btn(
                                "tb-mode-browser",
                                icons::VIEW_GRID,
                                "Browser Grid (G)",
                                self.mode == ViewMode::Browser,
                                Box::new(|app, _, cx| {
                                    if app.mode == ViewMode::Edit {
                                        app.persist_current_edits_to_xmp();
                                    }
                                    app.mode = ViewMode::Browser;
                                    app.reset_zoom_pan();
                                    cx.notify();
                                }),
                            ))
                            .child(view_seg_btn(
                                "tb-mode-loupe",
                                icons::PHOTO_FRAME,
                                "Loupe Preview (Space)",
                                self.mode == ViewMode::Loupe,
                                Box::new(|app, window, cx| {
                                    if let Some(idx) = app
                                        .primary_index
                                        .or_else(|| app.visible_indices().first().copied())
                                    {
                                        app.open_in_loupe(idx, window, cx);
                                    }
                                }),
                            ))
                            .child(view_seg_btn(
                                "tb-mode-compare",
                                icons::VIEW_COMPARE,
                                "Side-by-Side Compare (C)",
                                self.mode == ViewMode::Compare,
                                Box::new(|app, window, cx| {
                                    app.open_in_compare(window, cx);
                                }),
                            ))
                            .child(view_seg_btn(
                                "tb-mode-edit",
                                icons::SLIDERS,
                                "Edit / Develop (D)",
                                self.mode == ViewMode::Edit,
                                Box::new(|app, window, cx| {
                                    if app.mode == ViewMode::Edit {
                                        return;
                                    }
                                    if let Some(idx) = app
                                        .primary_index
                                        .or_else(|| app.visible_indices().first().copied())
                                    {
                                        app.reset_zoom_pan();
                                        app.open_in_editor(idx, window, cx);
                                    }
                                }),
                            )),
                    )
                    // Aspect / Framing & Display Options Dropdown
                    .child(
                        div()
                            .id("tb-framing-menu")
                            .relative()
                            .h(px(32.0))
                            .px(px(9.0))
                            .rounded_full()
                            .bg(if frame_pop {
                                rgb(TB_PILL_ACTIVE)
                            } else {
                                rgb(TB_PILL_BG)
                            })
                            .border_1()
                            .border_color(if frame_pop {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(TB_PILL_BORDER)
                            })
                            .hover(|s| s.bg(rgb(TB_PILL_HOVER)))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .flex_shrink_0()
                            .tooltip(make_tooltip("Thumbnail Framing & Panels"))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.toolbar_popover =
                                    if app.toolbar_popover == ToolbarPopover::Framing {
                                        ToolbarPopover::None
                                    } else {
                                        ToolbarPopover::Framing
                                    };
                                cx.notify();
                            }))
                            .child(
                                canvas(
                                    move |bounds, _, _| {
                                        framing_bounds_cell.set(bounds);
                                    },
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            )
                            .child(icons::icon(icons::ASPECT_RATIO, 15.0, TEXT_PRIMARY))
                            .child(icons::icon(icons::CHEVRON_DOWN, 10.0, TEXT_SECONDARY)),
                    )
                    // Unified Multi-Color Label + Star Rating Filter Capsule (click or drag to paint/scrub)
                    .child(
                        div()
                            .id("tb-filter-capsule")
                            .h(px(32.0))
                            .px(px(8.0))
                            .rounded_full()
                            .bg(rgb(TB_PILL_BG))
                            .border_1()
                            .border_color(if any_color_filter || self.filter_min_rating > 0 {
                                rgb(0x525260)
                            } else {
                                rgb(TB_PILL_BORDER)
                            })
                            .flex()
                            .items_center()
                            .flex_shrink_0()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            })
                            // Contiguous 10-slot color label strip (None + 9 colors; click or drag across dots)
                            .child(
                                div()
                                    .id("tb-color-filter-strip")
                                    .h(px(26.0))
                                    .relative()
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|app, ev: &MouseDownEvent, _, cx| {
                                            cx.stop_propagation();
                                            app.toolbar_popover = ToolbarPopover::None;
                                            if let Some(idx) = color_slot_from_x(
                                                app.color_filter_bounds.get(),
                                                ev.position.x,
                                                ColorLabel::ALL.len(),
                                            ) {
                                                let color = ColorLabel::ALL[idx];
                                                let paint_on = !app.filter_colors.contains(&color);
                                                app.apply_color_filter_range(idx, idx, paint_on);
                                                app.color_filter_drag = Some((paint_on, idx));
                                                cx.notify();
                                            }
                                        }),
                                    )
                                    .child(
                                        canvas(
                                            move |bounds, _, _| {
                                                color_bounds_cell.set(bounds);
                                            },
                                            |_, _, _, _| {},
                                        )
                                        .absolute()
                                        .inset_0(),
                                    )
                                    .children(ColorLabel::ALL.iter().copied().map(|color| {
                                        let active = self.filter_colors.contains(&color);
                                        let dimmed = any_color_filter && !active;
                                        div()
                                            .w(px(15.5))
                                            .h_full()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(if color == ColorLabel::None {
                                                div()
                                                    .size(px(11.0))
                                                    .rounded_full()
                                                    .border_2()
                                                    .border_color(if active {
                                                        rgb(0xffffff)
                                                    } else if any_color_filter {
                                                        rgb(0x4b4b54)
                                                    } else {
                                                        rgb(0x747480)
                                                    })
                                            } else {
                                                div()
                                                    .size(px(11.5))
                                                    .rounded_full()
                                                    .bg(rgb(color.rgb_hex()))
                                                    .when(dimmed, |d| d.opacity(0.32))
                                                    .when(active, |d| {
                                                        d.border_2().border_color(rgb(0xffffff))
                                                    })
                                            })
                                    })),
                            )
                            // Contiguous 5-slot star rating strip (click to toggle or drag across 0..=5 stars)
                            .child(
                                div()
                                    .id("tb-star-filter-strip")
                                    .ml(px(5.0))
                                    .h(px(26.0))
                                    .relative()
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|app, ev: &MouseDownEvent, _, cx| {
                                            cx.stop_propagation();
                                            app.toolbar_popover = ToolbarPopover::None;
                                            let star =
                                                star_from_x(app.star_filter_bounds.get(), ev.position.x)
                                                    .max(1);
                                            app.filter_min_rating =
                                                if app.filter_min_rating == star {
                                                    0
                                                } else {
                                                    star
                                                };
                                            app.star_filter_drag = Some(StarFilterDrag {
                                                start_star: star,
                                                dragged: false,
                                            });
                                            cx.notify();
                                        }),
                                    )
                                    .child(
                                        canvas(
                                            move |bounds, _, _| {
                                                star_bounds_cell.set(bounds);
                                            },
                                            |_, _, _, _| {},
                                        )
                                        .absolute()
                                        .inset_0(),
                                    )
                                    .children((1u8..=5).map(|star| {
                                        let active = self.filter_min_rating >= star;
                                        div()
                                            .w(px(15.5))
                                            .h_full()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(if active {
                                                icons::icon(icons::STAR_FILLED, 12.5, ACCENT_STAR)
                                            } else {
                                                icons::icon(icons::STAR_OUTLINE, 12.5, 0x7a7a88)
                                            })
                                    })),
                            ),
                    )
                    // Metadata / Quick Filter Dropdown (circle lines icon + chevron)
                    .child(
                        div()
                            .id("tb-meta-filter")
                            .relative()
                            .h(px(32.0))
                            .px(px(9.0))
                            .rounded_full()
                            .bg(if meta_pop || meta_filter_active {
                                rgb(TB_PILL_ACTIVE)
                            } else {
                                rgb(TB_PILL_BG)
                            })
                            .border_1()
                            .border_color(if meta_filter_active {
                                rgb(ACCENT_ORANGE)
                            } else if meta_pop {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(TB_PILL_BORDER)
                            })
                            .hover(|s| s.bg(rgb(TB_PILL_HOVER)))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .flex_shrink_0()
                            .tooltip(make_tooltip("Metadata & Quick Filters"))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.toolbar_popover =
                                    if app.toolbar_popover == ToolbarPopover::MetaFilter {
                                        ToolbarPopover::None
                                    } else {
                                        ToolbarPopover::MetaFilter
                                    };
                                cx.notify();
                            }))
                            .child(
                                canvas(
                                    move |bounds, _, _| {
                                        meta_bounds_cell.set(bounds);
                                    },
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            )
                            .child(icons::icon(
                                icons::META_FILTER_CIRCLE,
                                15.0,
                                if meta_filter_active {
                                    ACCENT_ORANGE
                                } else {
                                    TEXT_PRIMARY
                                },
                            ))
                            .child(icons::icon(icons::CHEVRON_DOWN, 10.0, TEXT_SECONDARY)),
                    )
                    // Sort Direction Circle Button
                    .child(
                        div()
                            .id("btn-sort-dir")
                            .size(px(32.0))
                            .rounded_full()
                            .bg(rgb(TB_PILL_BG))
                            .border_1()
                            .border_color(rgb(TB_PILL_BORDER))
                            .hover(|s| s.bg(rgb(TB_PILL_HOVER)))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .flex_shrink_0()
                            .tooltip(make_tooltip("Reverse Sort Order (Shift+S)"))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.sort_ascending = !app.sort_ascending;
                                app.save_workspace_settings();
                                cx.notify();
                            }))
                            .child(icons::icon(
                                if self.sort_ascending {
                                    icons::ARROW_UP
                                } else {
                                    icons::ARROW_DOWN
                                },
                                14.0,
                                TEXT_PRIMARY,
                            )),
                    )
                    // Sort Field Dropdown Capsule ("Name ▾", "Date Added ▾", ...)
                    .child(
                        div()
                            .id("btn-sort-field")
                            .relative()
                            .h(px(32.0))
                            .px(px(11.0))
                            .rounded_full()
                            .bg(if sort_pop || self.sort_field == SortField::Similarity {
                                rgb(TB_PILL_ACTIVE)
                            } else {
                                rgb(TB_PILL_BG)
                            })
                            .border_1()
                            .border_color(if sort_pop || self.sort_field == SortField::Similarity {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(TB_PILL_BORDER)
                            })
                            .hover(|s| s.bg(rgb(TB_PILL_HOVER)))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .flex_shrink_0()
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.toolbar_popover =
                                    if app.toolbar_popover == ToolbarPopover::SortField {
                                        ToolbarPopover::None
                                    } else {
                                        ToolbarPopover::SortField
                                    };
                                cx.notify();
                            }))
                            .child(
                                canvas(
                                    move |bounds, _, _| {
                                        sort_bounds_cell.set(bounds);
                                    },
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .whitespace_nowrap()
                                    .child(sort_display_label),
                            )
                            .child(icons::icon(icons::CHEVRON_DOWN, 10.0, TEXT_SECONDARY)),
                    )
                    // Search Capsule
                    .child(
                        div()
                            .id("tb-search-pill")
                            .h(px(32.0))
                            .w(px(164.0))
                            .px(px(10.0))
                            .rounded_full()
                            .bg(rgb(0x26262a))
                            .border_1()
                            .border_color(if search_focused {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(TB_PILL_BORDER)
                            })
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .flex_shrink_0()
                            .cursor_text()
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.active_input = Some(InputFieldId::Search);
                                app.toolbar_popover = ToolbarPopover::None;
                                cx.notify();
                            }))
                            .child(icons::icon(
                                icons::SEARCH,
                                13.0,
                                if search_focused {
                                    TEXT_PRIMARY
                                } else {
                                    TEXT_MUTED
                                },
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_xs()
                                    .text_color(if search_has_text || search_focused {
                                        rgb(TEXT_PRIMARY)
                                    } else {
                                        rgb(TEXT_MUTED)
                                    })
                                    .child(if !search_has_text && !search_focused {
                                        "Search".to_string()
                                    } else {
                                        self.search_input.display_with_caret(search_focused)
                                    }),
                            )
                            .when(search_has_text, |row| {
                                row.child(
                                    div()
                                        .id("btn-clear-search")
                                        .text_xs()
                                        .text_color(rgb(TEXT_MUTED))
                                        .hover(|s| s.text_color(rgb(TEXT_PRIMARY)))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|app, _, _, cx| {
                                            app.search_input.clear();
                                            cx.notify();
                                        }))
                                        .child("×"),
                                )
                            }),
                    ),
            )
    }

    fn render_toolbar_popover(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if self.toolbar_popover == ToolbarPopover::None {
            return None;
        }

        let pop_item = |id: &'static str,
                        label: String,
                        shortcut: &'static str,
                        checked: bool,
                        handler: Box<dyn Fn(&mut PhotoApp, &mut Window, &mut Context<PhotoApp>)>| {
            div()
                .id(id)
                .w_full()
                .px_2p5()
                .py(px(5.0))
                .rounded_sm()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .text_xs()
                .cursor_pointer()
                .hover(|s| s.bg(rgb(ACCENT_BLUE)).text_color(rgb(0xffffff)))
                .text_color(rgb(TEXT_PRIMARY))
                .on_click(cx.listener(move |app, _, window, cx| {
                    app.toolbar_popover = ToolbarPopover::None;
                    handler(app, window, cx);
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .w(px(12.0))
                                .text_color(rgb(ACCENT_BLUE))
                                .child(if checked { "✓" } else { "" }),
                        )
                        .child(label),
                )
                .when(!shortcut.is_empty(), |row| {
                    row.child(div().text_color(rgb(TEXT_MUTED)).child(shortcut))
                })
        };

        let pop_sep = || div().h(px(1.0)).w_full().my_1().bg(rgb(BORDER_SUBTLE));

        let (trigger_bounds, width_f, content) = match self.toolbar_popover {
            ToolbarPopover::None => return None,
            ToolbarPopover::Framing => (
                self.framing_btn_bounds.get(),
                232.0_f32,
                div()
                    .flex()
                    .flex_col()
                    .child(pop_item(
                        "pop-f-fit",
                        "Fit to Aspect Ratio".to_string(),
                        "",
                        !self.thumb_fill,
                        Box::new(|app, _, cx| {
                            app.thumb_fill = false;
                            app.save_workspace_settings();
                            cx.notify();
                        }),
                    ))
                    .child(pop_item(
                        "pop-f-fill",
                        "Fill Thumbnail Frame".to_string(),
                        "",
                        self.thumb_fill,
                        Box::new(|app, _, cx| {
                            app.thumb_fill = true;
                            app.save_workspace_settings();
                            cx.notify();
                        }),
                    ))
                    .child(pop_sep())
                    .child(pop_item(
                        "pop-f-name",
                        "Show Filenames".to_string(),
                        "",
                        self.show_filename,
                        Box::new(|app, _, cx| {
                            app.show_filename = !app.show_filename;
                            app.save_workspace_settings();
                            cx.notify();
                        }),
                    ))
                    .child(pop_item(
                        "pop-f-ext",
                        "Show Format Badges".to_string(),
                        "",
                        self.show_format_badge,
                        Box::new(|app, _, cx| {
                            app.show_format_badge = !app.show_format_badge;
                            app.save_workspace_settings();
                            cx.notify();
                        }),
                    ))
                    .child(pop_sep())
                    .child(pop_item(
                        "pop-f-faces",
                        "Show Face Strip".to_string(),
                        "F",
                        self.show_face_bar,
                        Box::new(|app, _, cx| {
                            app.show_face_bar = !app.show_face_bar;
                            app.save_workspace_settings();
                            cx.notify();
                        }),
                    ))
                    .child(pop_item(
                        "pop-f-auto",
                        "Auto-Advance on Rating".to_string(),
                        "⇧A",
                        self.auto_advance,
                        Box::new(|app, _, cx| {
                            app.auto_advance = !app.auto_advance;
                            app.save_workspace_settings();
                            cx.notify();
                        }),
                    ))
                    .child(pop_sep())
                    .child(pop_item(
                        "pop-f-insp",
                        "Show Right Inspector".to_string(),
                        "I",
                        self.show_inspector,
                        Box::new(|app, _, cx| {
                            app.show_inspector = !app.show_inspector;
                            app.save_workspace_settings();
                            cx.notify();
                        }),
                    ))
                    .child(pop_item(
                        "pop-f-scopes",
                        "Show Sidebar Scopes & EXIF".to_string(),
                        "",
                        self.show_sidebar_scopes,
                        Box::new(|app, _, cx| {
                            app.show_sidebar_scopes = !app.show_sidebar_scopes;
                            app.save_workspace_settings();
                            cx.notify();
                        }),
                    )),
            ),
            ToolbarPopover::MetaFilter => (
                self.meta_filter_btn_bounds.get(),
                224.0_f32,
                div()
                    .flex()
                    .flex_col()
                    .children(QuickFilter::ALL.into_iter().map(|qf| {
                        let active = self.quick_filter == qf;
                        div()
                            .id(ElementId::Name(SharedString::from(format!("pop-qf-{qf:?}"))))
                            .w_full()
                            .px_2p5()
                            .py(px(5.0))
                            .rounded_sm()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .text_xs()
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(ACCENT_BLUE)).text_color(rgb(0xffffff)))
                            .text_color(rgb(TEXT_PRIMARY))
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.quick_filter = qf;
                                app.toolbar_popover = ToolbarPopover::None;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .w(px(12.0))
                                    .text_color(rgb(ACCENT_BLUE))
                                    .child(if active { "✓" } else { "" }),
                            )
                            .child(qf.label())
                    }))
                    .child(pop_sep())
                    .child(pop_item(
                        "pop-qf-clear",
                        "Clear All Filters".to_string(),
                        "⌥X",
                        false,
                        Box::new(|app, _, cx| {
                            app.clear_all_filters(cx);
                        }),
                    )),
            ),
            ToolbarPopover::SortField => (
                self.sort_field_btn_bounds.get(),
                206.0_f32,
                div()
                    .flex()
                    .flex_col()
                    .children(SortField::ALL.into_iter().map(|sf| {
                        let active = self.sort_field == sf;
                        div()
                            .id(ElementId::Name(SharedString::from(format!("pop-sf-{sf:?}"))))
                            .w_full()
                            .px_2p5()
                            .py(px(5.0))
                            .rounded_sm()
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_xs()
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(ACCENT_BLUE)).text_color(rgb(0xffffff)))
                            .text_color(rgb(TEXT_PRIMARY))
                            .on_click(cx.listener(move |app, _, window, cx| {
                                app.toolbar_popover = ToolbarPopover::None;
                                if sf == SortField::Similarity {
                                    app.activate_similarity_sort(window, cx);
                                } else {
                                    app.sort_field = sf;
                                    app.save_workspace_settings();
                                    app.status_message = format!("Sorted by {}", sf.label());
                                    cx.notify();
                                }
                            }))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .w(px(12.0))
                                            .text_color(rgb(ACCENT_BLUE))
                                            .child(if active { "✓" } else { "" }),
                                    )
                                    .child(sf.label()),
                            )
                            .when(sf == SortField::Similarity, |row| {
                                row.child(div().text_color(rgb(TEXT_MUTED)).child("⇧V"))
                            })
                    })),
            ),
        };

        let trigger_x: f32 = trigger_bounds.origin.x.into();
        let trigger_w: f32 = trigger_bounds.size.width.into();
        let left_offset = (trigger_x + trigger_w - width_f).max(8.0);

        Some(
            div()
                .id("toolbar-popover-backdrop")
                .absolute()
                .inset_0()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|app, _, _, cx| {
                        app.toolbar_popover = ToolbarPopover::None;
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .id("toolbar-popover-card")
                        .absolute()
                        .top(px(54.0))
                        .left(px(left_offset))
                        .w(px(width_f))
                        .p_1p5()
                        .rounded_lg()
                        .bg(rgb(0x26262b))
                        .border_1()
                        .border_color(rgb(0x45454f))
                        .shadow_lg()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .child(content),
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

        let show_scopes_panel = self.show_sidebar_scopes || self.mode == ViewMode::Edit;
        let current_in_favorites = self
            .current_dir
            .as_ref()
            .map(|c| self.favorites.contains(c))
            .unwrap_or(false);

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
            .bg(rgb(0x1b1b1e))
            .border_r_1()
            .border_color(rgb(0x2d2d33))
            .flex()
            .flex_col()
            .overflow_hidden()
            // Top section: Favorites (with inline nested subfolders) + Locations
            .child(
                div()
                    .id("sidebar-folders")
                    .flex_1()
                    .overflow_y_scroll()
                    .px_2()
                    .py_2p5()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    // Favorites section header
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .px_1p5()
                            .mb_1()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_MUTED))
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
                    // Favorites list (active folder expands its subfolders inline)
                    .children(self.favorites.iter().enumerate().map(|(i, fav)| {
                        let is_active = self.current_dir.as_ref() == Some(fav);
                        let name = fav
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or("/")
                            .to_string();
                        let path_clone = fav.clone();
                        let inline_subs: Vec<PathBuf> = if is_active {
                            self.subfolders.iter().take(24).cloned().collect()
                        } else {
                            Vec::new()
                        };

                        div()
                            .flex()
                            .flex_col()
                            .gap(px(1.0))
                            .child(
                                div()
                                    .id(ElementId::Name(SharedString::from(format!("fav-{i}"))))
                                    .px_1p5()
                                    .py(px(4.0))
                                    .rounded_md()
                                    .text_xs()
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .bg(if is_active {
                                        rgb(0x283a56)
                                    } else {
                                        rgb(0x1b1b1e)
                                    })
                                    .hover(|s| {
                                        s.bg(if is_active {
                                            rgb(0x2d4364)
                                        } else {
                                            rgb(0x25252a)
                                        })
                                    })
                                    .text_color(if is_active {
                                        rgb(0xffffff)
                                    } else {
                                        rgb(TEXT_PRIMARY)
                                    })
                                    .on_click(cx.listener(move |app, _, window, cx| {
                                        app.load_directory(path_clone.clone(), window, cx);
                                    }))
                                    .child(icons::icon(
                                        if is_active && !inline_subs.is_empty() {
                                            icons::CHEVRON_DOWN
                                        } else {
                                            icons::CHEVRON_RIGHT
                                        },
                                        10.0,
                                        if is_active {
                                            0xdbeafe
                                        } else {
                                            TEXT_MUTED
                                        },
                                    ))
                                    .child(icons::icon(
                                        icons::FOLDER,
                                        13.0,
                                        if is_active {
                                            0x93c5fd
                                        } else {
                                            TEXT_SECONDARY
                                        },
                                    ))
                                    .child(
                                        div()
                                            .flex_1()
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .child(name),
                                    ),
                            )
                            .children(inline_subs.into_iter().enumerate().map(|(si, sub)| {
                                let sname = sub
                                    .file_name()
                                    .and_then(|s| s.to_str())
                                    .unwrap_or("")
                                    .to_string();
                                let sub_clone = sub.clone();
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "fav-sub-{i}-{si}"
                                    ))))
                                    .pl(px(28.0))
                                    .pr_2()
                                    .py(px(3.5))
                                    .rounded_md()
                                    .text_xs()
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .hover(|s| s.bg(rgb(0x25252a)))
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .on_click(cx.listener(move |app, _, window, cx| {
                                        app.load_directory(sub_clone.clone(), window, cx);
                                    }))
                                    .child(icons::icon(icons::FOLDER, 12.0, TEXT_MUTED))
                                    .child(
                                        div()
                                            .flex_1()
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .child(sname),
                                    )
                            }))
                    }))
                    // Subfolders for non-favorited active folder
                    .when(!current_in_favorites && !self.subfolders.is_empty(), |col| {
                        col.child(
                            div()
                                .mt_2()
                                .px_1p5()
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
                                    .py(px(3.5))
                                    .rounded_md()
                                    .text_xs()
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .hover(|s| s.bg(rgb(0x25252a)))
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .on_click(cx.listener(move |app, _, window, cx| {
                                        app.load_directory(sub_clone.clone(), window, cx);
                                    }))
                                    .child(icons::icon(icons::FOLDER, 12.0, TEXT_MUTED))
                                    .child(
                                        div()
                                            .flex_1()
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .child(name),
                                    )
                            },
                        ))
                    })
                    // Locations section (Home + Mounted Volumes / SD Cards)
                    .child(div().h(px(1.0)).w_full().my_2().bg(rgb(0x2a2a30)))
                    .child(
                        div()
                            .px_1p5()
                            .mb_1()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_MUTED))
                            .child("Locations"),
                    )
                    .children(self.locations.iter().enumerate().map(|(i, loc)| {
                        let is_active = self.current_dir.as_ref() == Some(&loc.path);
                        let loc_path = loc.path.clone();
                        div()
                            .id(ElementId::Name(SharedString::from(format!("loc-{i}"))))
                            .px_1p5()
                            .py(px(4.0))
                            .rounded_md()
                            .text_xs()
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .bg(if is_active {
                                rgb(0x283a56)
                            } else {
                                rgb(0x1b1b1e)
                            })
                            .hover(|s| s.bg(rgb(0x25252a)))
                            .text_color(if is_active {
                                rgb(0xffffff)
                            } else {
                                rgb(TEXT_PRIMARY)
                            })
                            .on_click(cx.listener(move |app, _, window, cx| {
                                app.load_directory(loc_path.clone(), window, cx);
                            }))
                            .child(icons::icon(icons::CHEVRON_RIGHT, 10.0, TEXT_MUTED))
                            .child(icons::icon(
                                if loc.is_home {
                                    icons::HOME
                                } else {
                                    icons::DRIVE
                                },
                                13.0,
                                TEXT_SECONDARY,
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(loc.label.clone()),
                            )
                    })),
            )
            // Collapsible Scopes + Technical EXIF drawer (auto-shown in Edit mode or via toggle)
            .when(show_scopes_panel, |col| {
                col.child(
                    div()
                        .border_t_1()
                        .border_color(rgb(0x2d2d33))
                        .p_2p5()
                        .flex()
                        .flex_col()
                        .gap_2()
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
                                .h(px(102.0))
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
            })
            // Sleek bottom Activity footer (matches screenshots; click toggles Scopes/EXIF)
            .child(
                div()
                    .id("sidebar-activity-footer")
                    .h(px(30.0))
                    .px_2p5()
                    .border_t_1()
                    .border_color(rgb(0x2d2d33))
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_xs()
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(0x242429)))
                    .on_click(cx.listener(|app, _, window, cx| {
                        app.show_sidebar_scopes = !app.show_sidebar_scopes;
                        if app.show_sidebar_scopes {
                            app.refresh_scope_from_selection(window);
                        }
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(icons::icon(
                                icons::CLOCK_ACTIVITY,
                                13.0,
                                if self.activity_text == "Idle" {
                                    TEXT_SECONDARY
                                } else {
                                    ACCENT_ORANGE
                                },
                            ))
                            .child(
                                div()
                                    .text_color(if self.activity_text == "Idle" {
                                        rgb(TEXT_SECONDARY)
                                    } else {
                                        rgb(ACCENT_ORANGE)
                                    })
                                    .child(if self.activity_text == "Idle" {
                                        "Activity".to_string()
                                    } else {
                                        self.activity_text.clone()
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .text_color(rgb(TEXT_MUTED))
                            .child(if show_scopes_panel { "▾" } else { "▴" }),
                    ),
            )
    }

    // -------------------------------------------------------------------------
    // Center: Face Recognition Strip + Browser Grid
    // -------------------------------------------------------------------------

    fn render_face_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.show_face_bar {
            return div()
                .h(px(26.0))
                .w_full()
                .px_3()
                .flex()
                .items_center()
                .justify_between()
                .bg(rgb(0x1b1b1e))
                .border_b_1()
                .border_color(rgb(0x2d2d33))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_MUTED))
                        .child(format!(
                            "Faces: {} groups ({} named)",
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
                        .flex()
                        .items_center()
                        .gap_1()
                        .text_xs()
                        .text_color(rgb(TEXT_SECONDARY))
                        .cursor_pointer()
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.show_face_bar = true;
                            cx.notify();
                        }))
                        .child("Show Faces")
                        .child(icons::icon(icons::CHEVRON_DOWN, 10.0, TEXT_SECONDARY)),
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
        let has_clusters = !visible_clusters.is_empty();

        div()
            .h(px(94.0))
            .w_full()
            .px_3()
            .py_2()
            .flex()
            .items_center()
            .gap_3()
            .bg(rgb(0x1b1b1e))
            .border_b_1()
            .border_color(rgb(0x2d2d33))
            // Left stacked icon+label actions (matching macOS Face Strip!)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .flex_shrink_0()
                    .child(
                        div()
                            .id("btn-scan-faces")
                            .px_1p5()
                            .py_1()
                            .rounded_md()
                            .hover(|s| s.bg(rgb(0x28282f)))
                            .cursor_pointer()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(4.0))
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.scan_faces_in_folder(window, cx);
                            }))
                            .child(icons::icon(
                                if has_clusters {
                                    icons::REFINE
                                } else {
                                    icons::FACE_SCAN
                                },
                                20.0,
                                if self.is_scanning_faces {
                                    ACCENT_ORANGE
                                } else if has_clusters {
                                    0x38bdf8
                                } else {
                                    TEXT_PRIMARY
                                },
                            ))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .child(if self.is_scanning_faces {
                                        "Scanning"
                                    } else if has_clusters {
                                        "Refine"
                                    } else {
                                        "Faces"
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .id("btn-apply-faces")
                            .px_1p5()
                            .py_1()
                            .rounded_md()
                            .hover(|s| s.bg(rgb(0x28282f)))
                            .cursor_pointer()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(4.0))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.apply_named_faces_to_metadata(cx);
                            }))
                            .child(icons::icon(
                                icons::PERSON_PLUS,
                                20.0,
                                if has_clusters {
                                    TEXT_PRIMARY
                                } else {
                                    TEXT_MUTED
                                },
                            ))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(if has_clusters {
                                        rgb(TEXT_SECONDARY)
                                    } else {
                                        rgb(TEXT_MUTED)
                                    })
                                    .child("Apply"),
                            ),
                    )
                    .when(has_clusters, |row| {
                        row.child(
                            div()
                                .id("btn-faces-more")
                                .px_1p5()
                                .py_1()
                                .rounded_md()
                                .hover(|s| s.bg(rgb(0x28282f)))
                                .cursor_pointer()
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap(px(4.0))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    if app.filter_face_cluster.take().is_some() {
                                        app.status_message = "Cleared face filter".to_string();
                                    } else {
                                        for c in &mut app.face_db.clusters {
                                            c.ignored = false;
                                        }
                                        if let Some(d) = &app.current_dir {
                                            let _ = app.face_db.save(d);
                                        }
                                        app.status_message =
                                            "Restored all hidden face groups".to_string();
                                    }
                                    cx.notify();
                                }))
                                .child(icons::icon(icons::FACE_MORE, 20.0, TEXT_PRIMARY))
                                .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child("More")),
                        )
                    }),
            )
            // Middle: scrollable square-rounded portrait cards with count pill
            .child(
                div()
                    .id("face-clusters-scroll")
                    .flex_1()
                    .h_full()
                    .overflow_x_scroll()
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .children(visible_clusters.into_iter().map(|cluster| {
                        let cid = cluster.id;
                        let is_filtered = self.filter_face_cluster == Some(cid);
                        let is_renaming =
                            self.active_input == Some(InputFieldId::RenameFaceCluster(cid));
                        let avatar = self.face_avatars.get(&cid).cloned();
                        let label = cluster.name.clone().unwrap_or_else(|| "?".to_string());
                        let count = cluster.face_ids.len();

                        div()
                            .id(ElementId::Name(SharedString::from(format!(
                                "face-card-{cid}"
                            ))))
                            .w(px(64.0))
                            .flex_shrink_0()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(3.0))
                            .child(
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "face-av-{cid}"
                                    ))))
                                    .size(px(56.0))
                                    .rounded_md()
                                    .overflow_hidden()
                                    .bg(rgb(0x26262c))
                                    .border_2()
                                    .border_color(if is_filtered {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(0x2a2a31)
                                    })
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
                                    .on_mouse_down(
                                        MouseButton::Right,
                                        cx.listener(move |app, _, _, cx| {
                                            app.face_db.set_ignored(cid, true);
                                            if app.filter_face_cluster == Some(cid) {
                                                app.filter_face_cluster = None;
                                            }
                                            if let Some(d) = &app.current_dir {
                                                let _ = app.face_db.save(d);
                                            }
                                            app.status_message =
                                                "Hidden face group (click More to restore)"
                                                    .to_string();
                                            cx.notify();
                                        }),
                                    )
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
                                    .when(count > 1, |box_el| {
                                        box_el.child(
                                            div()
                                                .absolute()
                                                .top(px(2.0))
                                                .right(px(2.0))
                                                .px(px(4.0))
                                                .rounded_full()
                                                .bg(rgba(0x161618e0))
                                                .text_xs()
                                                .text_color(rgb(0xffffff))
                                                .child(format!("{count}")),
                                        )
                                    }),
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
                                        "face-edit-{cid}"
                                    ))))
                                    .w_full()
                                    .flex()
                                    .justify_center()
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
                                        app.face_rename_buf.set_value(name_for_edit.clone());
                                        app.active_input =
                                            Some(InputFieldId::RenameFaceCluster(cid));
                                        cx.notify();
                                    }))
                                    .child(label)
                                    .into_any_element()
                            })
                    })),
            )
            // Right: Hide button (matching screenshots)
            .child(
                div()
                    .id("btn-hide-faces")
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(2.0))
                    .text_xs()
                    .text_color(rgb(TEXT_MUTED))
                    .hover(|s| s.text_color(rgb(TEXT_PRIMARY)))
                    .cursor_pointer()
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.show_face_bar = false;
                        cx.notify();
                    }))
                    .child(icons::icon(icons::CHEVRON_UP, 11.0, TEXT_MUTED))
                    .child("Hide"),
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
                        .child("Fast photojournalism culling, pure-Rust IPTC/XMP embedding (JPEG/PNG/RAW sidecars), photo ingest & upload delivery, metadata variables & templates, cross-platform face clustering, and non-destructive RAW/JXL editing."),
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
                                .id("empty-ingest")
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
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.active_drawer = ActiveDrawer::Ingest;
                                    cx.notify();
                                }))
                                .child("Ingest from Card..."),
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
        let total_photos = self.photos.len();
        let card_w = self.thumb_card_width;
        let thumb_h = self.thumb_height();
        let thumb_fill = self.thumb_fill;

        let grid_width_cell = self.grid_width.clone();
        let grid = div()
            .id("browser-grid-scroll")
            .flex_1()
            .w_full()
            .overflow_y_scroll()
            .relative()
            .p_3p5()
            .bg(rgb(0x1b1b1d))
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
                    .gap(px(14.0))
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
                        let is_uploaded = self.uploaded_tracker.is_uploaded(&entry.file_name);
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
                            .gap(px(5.0))
                            .p(px(4.0))
                            .rounded_md()
                            .bg(if is_selected {
                                rgb(0x232d3f)
                            } else {
                                rgb(0x1b1b1d)
                            })
                            .hover(|s| {
                                s.bg(if is_selected {
                                    rgb(0x283449)
                                } else {
                                    rgb(0x232327)
                                })
                            })
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                                    app.active_input = None;
                                    app.context_menu = None;
                                    app.toolbar_popover = ToolbarPopover::None;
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
                                    app.toolbar_popover = ToolbarPopover::None;
                                    app.open_photo_context_menu(idx, ev.position, window, cx);
                                }),
                            )
                            // Thumbnail box
                            .child(
                                div()
                                    .w_full()
                                    .h(px(thumb_h))
                                    .rounded_sm()
                                    .overflow_hidden()
                                    .bg(rgb(0x111113))
                                    .border_2()
                                    .border_color(if is_primary {
                                        rgb(ACCENT_BLUE)
                                    } else if is_selected {
                                        rgb(0x60a5fa)
                                    } else {
                                        rgb(0x1b1b1d)
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .relative()
                                    .child(match thumb {
                                        Some(t) => img(t.image.clone())
                                            .size_full()
                                            .object_fit(if thumb_fill {
                                                ObjectFit::Cover
                                            } else {
                                                ObjectFit::Contain
                                            })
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
                                    // Optional top-left format badge
                                    .when(self.show_format_badge, |box_el| {
                                        box_el.child(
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
                                    })
                                    // Top-right status badges (Blue Uploaded Check + Orange IPTC + Purple Edited!)
                                    .child(
                                        div()
                                            .absolute()
                                            .top(px(5.0))
                                            .right(px(5.0))
                                            .flex()
                                            .flex_col()
                                            .gap(px(4.0))
                                            .when(is_uploaded, |col| {
                                                col.child(
                                                    div()
                                                        .size(px(18.0))
                                                        .rounded_full()
                                                        .bg(rgb(ACCENT_BLUE))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .child(icons::icon(
                                                            icons::CHECK,
                                                            11.0,
                                                            0xffffff,
                                                        )),
                                                )
                                            })
                                            .when(has_meta, |col| {
                                                col.child(
                                                    div()
                                                        .size(px(18.0))
                                                        .rounded_full()
                                                        .bg(rgb(ACCENT_ORANGE))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .child(icons::icon(
                                                            icons::LINES_BADGE,
                                                            11.0,
                                                            0xffffff,
                                                        )),
                                                )
                                            })
                                            .when(is_edited, |col| {
                                                col.child(
                                                    div()
                                                        .size(px(18.0))
                                                        .rounded_full()
                                                        .bg(rgb(0xd946ef))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .child(icons::icon(
                                                            icons::EDIT_SPARK,
                                                            11.0,
                                                            0xffffff,
                                                        )),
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
                            // Centered Filename + Stars + Color Pill footer (matching Screenshot 2)
                            .child(
                                div()
                                    .px_1()
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.0))
                                    .when(self.show_filename, |col| {
                                        col.child(
                                            div()
                                                .w_full()
                                                .flex()
                                                .justify_center()
                                                .text_xs()
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .overflow_hidden()
                                                .whitespace_nowrap()
                                                .child(entry.file_name.clone()),
                                        )
                                    })
                                    .when(rating > 0 || color_label != ColorLabel::None, |col| {
                                        col.child(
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
                                                        .children((1u8..=rating).map(|_| {
                                                            icons::icon(
                                                                icons::STAR_FILLED,
                                                                11.0,
                                                                ACCENT_STAR,
                                                            )
                                                        })),
                                                )
                                                .when(color_label != ColorLabel::None, |row| {
                                                    row.child(
                                                        div()
                                                            .w(px(38.0))
                                                            .h(px(9.0))
                                                            .rounded_sm()
                                                            .bg(rgb(color_label.rgb_hex())),
                                                    )
                                                }),
                                        )
                                    }),
                            )
                    })),
            );

        // Unified Bottom Footer matching Screenshot 1 & 2 ("2 of 18 images (i)" + Continuous Thumbnail Slider)
        let count_text = if visible.len() == total_photos {
            format!("{total_photos} images")
        } else {
            format!("{} of {total_photos} images", visible.len())
        };
        let total_faces = self.face_db.detections.len();
        let active_groups = self
            .face_db
            .clusters
            .iter()
            .filter(|c| !c.ignored)
            .count();
        let face_summary = if total_faces > 0 {
            Some(format!("{total_faces} faces in {active_groups} groups"))
        } else {
            None
        };
        let slider_ratio = ((self.thumb_card_width - THUMB_WIDTH_MIN)
            / (THUMB_WIDTH_MAX - THUMB_WIDTH_MIN))
            .clamp(0.0, 1.0);
        let slider_bounds_cell = self.thumb_slider_bounds.clone();

        let footer = div()
            .h(px(30.0))
            .w_full()
            .px_3()
            .bg(rgb(0x1b1b1e))
            .border_t_1()
            .border_color(rgb(0x2d2d33))
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .text_xs()
            // Left: image count + face summary + (i) + active status/clear-filters
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .overflow_hidden()
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(div().whitespace_nowrap().child(count_text))
                    .when_some(face_summary, |row, fs| {
                        row.child(
                            div()
                                .text_color(rgb(TEXT_MUTED))
                                .whitespace_nowrap()
                                .child(fs),
                        )
                    })
                    .child(
                        div()
                            .id("btn-bottom-info")
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.show_shortcuts_help = !app.show_shortcuts_help;
                                cx.notify();
                            }))
                            .child(icons::icon(icons::INFO_CIRCLE, 12.5, TEXT_MUTED)),
                    )
                    .when(self.selected_indices.len() > 1, |row| {
                        row.child(
                            div()
                                .text_color(rgb(0x93c5fd))
                                .whitespace_nowrap()
                                .child(format!("{} selected", self.selected_indices.len())),
                        )
                    })
                    .when(self.has_active_filters(), |row| {
                        row.child(
                            div()
                                .id("btn-clear-filters")
                                .text_color(rgb(ACCENT_ORANGE))
                                .cursor_pointer()
                                .whitespace_nowrap()
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.clear_all_filters(cx);
                                }))
                                .child("Clear Filters"),
                        )
                    })
                    .child(
                        div()
                            .text_color(rgb(TEXT_MUTED))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(self.status_message.clone()),
                    ),
            )
            // Right: Continuous draggable Thumbnail Size Slider (matching screenshots)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_shrink_0()
                    .child(
                        div()
                            .id("btn-grid-smaller")
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.thumb_card_width = (app.thumb_card_width - 28.0)
                                    .clamp(THUMB_WIDTH_MIN, THUMB_WIDTH_MAX);
                                app.save_workspace_settings();
                                cx.notify();
                            }))
                            .child(icons::icon(icons::GRID_SMALL, 12.0, TEXT_MUTED)),
                    )
                    .child(
                        div()
                            .id("thumb-size-slider")
                            .w(px(116.0))
                            .h(px(18.0))
                            .relative()
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|app, ev: &MouseDownEvent, _, cx| {
                                    app.thumb_slider_dragging = true;
                                    app.apply_thumb_slider_pointer(ev.position.x, cx);
                                }),
                            )
                            .child(
                                canvas(
                                    move |bounds, _, _| {
                                        slider_bounds_cell.set(bounds);
                                    },
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            )
                            // Track background
                            .child(
                                div()
                                    .w_full()
                                    .h(px(4.0))
                                    .rounded_full()
                                    .bg(rgb(0x3a3a42))
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .h_full()
                                            .w(relative(slider_ratio))
                                            .bg(rgb(ACCENT_BLUE)),
                                    ),
                            )
                            // Circular white thumb
                            .child(
                                div()
                                    .absolute()
                                    .left(relative(slider_ratio))
                                    .ml(px(-6.0))
                                    .size(px(12.0))
                                    .rounded_full()
                                    .bg(rgb(0xf4f4f8))
                                    .border_1()
                                    .border_color(rgb(0x27272f)),
                            ),
                    )
                    .child(
                        div()
                            .id("btn-grid-larger")
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.thumb_card_width = (app.thumb_card_width + 28.0)
                                    .clamp(THUMB_WIDTH_MIN, THUMB_WIDTH_MAX);
                                app.save_workspace_settings();
                                cx.notify();
                            }))
                            .child(icons::icon(icons::GRID_LARGE, 12.0, TEXT_MUTED)),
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
        if self.primary_index.is_none() || self.photos.is_empty() {
            return div()
                .id("metadata-inspector-empty")
                .w(px(332.0))
                .h_full()
                .flex_shrink_0()
                .bg(rgb(0x1b1b1e))
                .border_l_1()
                .border_color(rgb(0x2d2d33))
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(rgb(TEXT_MUTED))
                .child("No image selected")
                .into_any_element();
        }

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

        let uploaded_dest = self
            .primary_index
            .and_then(|i| self.photos.get(i))
            .and_then(|e| self.uploaded_tracker.last_destination(&e.file_name))
            .map(str::to_string);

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
            .when_some(uploaded_dest, |col, dest_name| {
                col.child(
                    div()
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .bg(rgb(0x1b2d4a))
                        .border_1()
                        .border_color(rgb(ACCENT_BLUE))
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .text_xs()
                        .text_color(rgb(0xbfdbfe))
                        .child(icons::icon(icons::CHECK, 11.0, 0x60a5fa))
                        .child(format!("Delivered to {dest_name}")),
                )
            })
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
            .into_any_element()
    }

    // -------------------------------------------------------------------------
    // Edit Mode: Viewport + Filmstrip + Edit Inspector (matching Screenshot 2)
    // -------------------------------------------------------------------------

    fn render_slider(&self, param: SliderParam, cx: &mut Context<Self>) -> impl IntoElement {
        let value = self.slider_current_value(param);
        let default_val = param.default_value();
        let (min, max) = param.range();
        let norm = ((value - min) / (max - min)).clamp(0.0, 1.0);
        let center = ((default_val - min) / (max - min)).clamp(0.0, 1.0);
        let is_non_default = (value - default_val).abs() > 1e-2;
        let is_tool = param.is_tool_slider();
        let bounds_cell = self.slider_bounds[&param].clone();
        let bounds_for_down = bounds_cell.clone();

        let fill_left = if is_tool { 0.0 } else { norm.min(center) };
        let fill_width = if is_tool {
            norm
        } else {
            (norm - center).abs()
        };

        let track_color = match param.track_tint() {
            Some((left_c, right_c)) => {
                if value < default_val {
                    left_c
                } else if value > default_val {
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
            .gap(px(1.0))
            .py(px(1.0))
            // Compact label + right-aligned numeric readout (double-click resets)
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
                            .text_size(px(11.0))
                            .line_height(px(13.0))
                            .text_color(if is_non_default {
                                rgb(TEXT_PRIMARY)
                            } else {
                                rgb(TEXT_SECONDARY)
                            })
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                                    if ev.click_count >= 2 {
                                        app.set_slider_value(
                                            param,
                                            param.default_value(),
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
                            .text_size(px(11.0))
                            .line_height(px(13.0))
                            .text_color(if is_non_default {
                                rgb(TEXT_PRIMARY)
                            } else {
                                rgb(TEXT_MUTED)
                            })
                            .child(param.format_value(value)),
                    ),
            )
            // Compact Swift-style thin track with crisp vertical tick handle (or blue pill for brush sliders)
            .child(
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "sl-trk-{param:?}"
                    ))))
                    .h(px(12.0))
                    .w_full()
                    .relative()
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                            if ev.click_count >= 2 {
                                app.set_slider_value(
                                    param,
                                    param.default_value(),
                                    true,
                                    window,
                                    cx,
                                );
                                return;
                            }
                            let b = bounds_for_down.get();
                            if !param.is_tool_slider() {
                                app.drag_start_edits = Some(app.current_edits());
                            }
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
                            .h(px(if is_tool { 3.5 } else { 2.0 }))
                            .rounded_full()
                            .bg(rgb(0x3a3a43))
                            .relative()
                            // Subtle dual-color background hint for WB Temp / Tint / Sat
                            .when_some(param.track_tint(), |trk, (lc, rc)| {
                                trk.child(
                                    div()
                                        .absolute()
                                        .top_0()
                                        .bottom_0()
                                        .left_0()
                                        .w(relative(0.5))
                                        .rounded_l_full()
                                        .bg(rgb(lc))
                                        .opacity(0.28),
                                )
                                .child(
                                    div()
                                        .absolute()
                                        .top_0()
                                        .bottom_0()
                                        .left(relative(0.5))
                                        .w(relative(0.5))
                                        .rounded_r_full()
                                        .bg(rgb(rc))
                                        .opacity(0.28),
                                )
                            })
                            .when(!is_tool && min < 0.0 && max > 0.0, |trk| {
                                trk.child(
                                    div()
                                        .absolute()
                                        .top(px(-2.0))
                                        .left(relative(center))
                                        .w(px(1.0))
                                        .h(px(6.0))
                                        .bg(rgb(0x636370)),
                                )
                            })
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
                    .child(if is_tool {
                        div()
                            .absolute()
                            .left(relative(norm))
                            .ml(px(-5.0))
                            .size(px(10.0))
                            .rounded_full()
                            .bg(rgb(0xf2f2f7))
                            .border_1()
                            .border_color(rgb(0x161618))
                    } else {
                        div()
                            .absolute()
                            .left(relative(norm))
                            .ml(px(-1.0))
                            .w(px(2.0))
                            .h(px(10.0))
                            .rounded_full()
                            .bg(rgb(0xf2f2f7))
                    }),
            )
    }

    fn render_tone_curve_widget(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let curve = self.current_edits().tone_curve;
        let labels = ["Blk", "Shd", "Mid", "Hi", "Wht"];
        let active_pt = self.tone_curve_drag;
        let bounds_cell = self.tone_curve_bounds.clone();
        const PAD: f32 = 8.0;

        let preset_btn = |id: &'static str,
                          label: &'static str,
                          target: [f32; 5],
                          cx: &mut Context<Self>| {
            let is_match = curve
                .iter()
                .zip(target.iter())
                .all(|(a, b)| (a - b).abs() < 0.015);
            div()
                .id(id)
                .px_1p5()
                .py(px(1.0))
                .rounded_sm()
                .text_size(px(9.5))
                .cursor_pointer()
                .bg(if is_match {
                    rgb(0x253858)
                } else {
                    rgb(0x222228)
                })
                .text_color(if is_match {
                    rgb(0x93c5fd)
                } else {
                    rgb(TEXT_SECONDARY)
                })
                .hover(|s| s.bg(rgb(0x2e2e37)).text_color(rgb(TEXT_PRIMARY)))
                .on_click(cx.listener(move |app, _, window, cx| {
                    app.update_current_edits(
                        |s| s.tone_curve = target,
                        true,
                        window,
                        cx,
                    );
                }))
                .child(label)
        };

        div()
            .p_1p5()
            .rounded_md()
            .bg(rgb(0x141417))
            .border_1()
            .border_color(rgb(0x2d2d34))
            .flex()
            .flex_col()
            .gap_1p5()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_0p5()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(preset_btn("tc-pre-lin", "Linear", DEFAULT_TONE_CURVE, cx))
                            .child(preset_btn(
                                "tc-pre-s",
                                "S-Curve",
                                [0.0, 0.20, 0.50, 0.80, 1.0],
                                cx,
                            ))
                            .child(preset_btn(
                                "tc-pre-matte",
                                "Matte",
                                [0.06, 0.25, 0.52, 0.78, 0.96],
                                cx,
                            )),
                    )
                    .child(
                        div()
                            .id("btn-reset-curve")
                            .text_size(px(10.0))
                            .text_color(rgb(TEXT_MUTED))
                            .hover(|s| s.text_color(rgb(ACCENT_BLUE)))
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.update_current_edits(
                                    |s| s.tone_curve = DEFAULT_TONE_CURVE,
                                    true,
                                    window,
                                    cx,
                                );
                            }))
                            .child("Reset"),
                    ),
            )
            // Interactive Draggable Curve Canvas
            .child(
                div()
                    .id("tone-curve-graph")
                    .h(px(136.0))
                    .w_full()
                    .relative()
                    .rounded_sm()
                    .bg(rgb(0x101013))
                    .border_1()
                    .border_color(rgb(0x2a2a32))
                    .cursor(gpui::CursorStyle::Crosshair)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|app, ev: &MouseDownEvent, window, cx| {
                            let bounds = app.tone_curve_bounds.get();
                            let (idx, val) = tone_curve_hit(bounds, ev.position);
                            if ev.click_count >= 2 {
                                let default_v = DEFAULT_TONE_CURVE[idx];
                                app.update_current_edits(
                                    |s| s.tone_curve[idx] = default_v,
                                    true,
                                    window,
                                    cx,
                                );
                            } else {
                                app.drag_start_edits = Some(app.current_edits());
                                app.tone_curve_drag = Some(idx);
                                app.update_current_edits(
                                    |s| s.tone_curve[idx] = val,
                                    false,
                                    window,
                                    cx,
                                );
                            }
                        }),
                    )
                    // Inner padded coordinate space for both painted curve and draggable handles
                    .child(
                        div()
                            .absolute()
                            .inset(px(PAD))
                            .child(
                                canvas(
                                    move |bounds, _, _| {
                                        bounds_cell.set(bounds);
                                        bounds
                                    },
                                    move |bounds, _, window, _| {
                                        let bx: f32 = bounds.origin.x.into();
                                        let by: f32 = bounds.origin.y.into();
                                        let bw: f32 = bounds.size.width.into();
                                        let bh: f32 = bounds.size.height.into();
                                        if bw <= 2.0 || bh <= 2.0 {
                                            return;
                                        }

                                        // 4x4 darkroom grid lines
                                        let mut grid = PathBuilder::stroke(px(1.0));
                                        for step in 1..4 {
                                            let f = step as f32 * 0.25;
                                            let gx = bx + f * bw;
                                            let gy = by + f * bh;
                                            grid.move_to(point(px(gx), px(by)));
                                            grid.line_to(point(px(gx), px(by + bh)));
                                            grid.move_to(point(px(bx), px(gy)));
                                            grid.line_to(point(px(bx + bw), px(gy)));
                                        }
                                        if let Ok(path) = grid.build() {
                                            window.paint_path(path, rgba(0xffffff12));
                                        }

                                        // Diagonal linear identity guide
                                        let mut diag = PathBuilder::stroke(px(1.0));
                                        diag.move_to(point(px(bx), px(by + bh)));
                                        diag.line_to(point(px(bx + bw), px(by)));
                                        if let Ok(path) = diag.build() {
                                            window.paint_path(path, rgba(0xffffff22));
                                        }

                                        // Filled translucent area under the tone curve
                                        let steps = 48usize;
                                        let mut area = PathBuilder::fill();
                                        area.move_to(point(px(bx), px(by + bh)));
                                        for i in 0..=steps {
                                            let t = i as f32 / steps as f32;
                                            let y = eval_tone_curve(&curve, t);
                                            let px_x = bx + t * bw;
                                            let px_y = by + (1.0 - y) * bh;
                                            area.line_to(point(px(px_x), px(px_y)));
                                        }
                                        area.line_to(point(px(bx + bw), px(by + bh)));
                                        area.close();
                                        if let Ok(path) = area.build() {
                                            window.paint_path(path, rgba(0x3b82f626));
                                        }

                                        // Smooth stroked Catmull-Rom curve
                                        let mut stroke = PathBuilder::stroke(px(1.8));
                                        for i in 0..=steps {
                                            let t = i as f32 / steps as f32;
                                            let y = eval_tone_curve(&curve, t);
                                            let pt = point(px(bx + t * bw), px(by + (1.0 - y) * bh));
                                            if i == 0 {
                                                stroke.move_to(pt);
                                            } else {
                                                stroke.line_to(pt);
                                            }
                                        }
                                        if let Ok(path) = stroke.build() {
                                            window.paint_path(path, rgb(0x93c5fd));
                                        }
                                    },
                                )
                                .size_full(),
                            )
                            // 5 Draggable Control Point Nodes
                            .children((0..5).map(|i| {
                                let x_frac = i as f32 * 0.25;
                                let y_frac = 1.0 - curve[i].clamp(0.0, 1.0);
                                let is_dragging = active_pt == Some(i);
                                let is_modified = (curve[i] - DEFAULT_TONE_CURVE[i]).abs() > 0.01;
                                let dot_sz = if is_dragging { 11.0 } else { 9.0 };
                                let half = dot_sz * 0.5;
                                div()
                                    .absolute()
                                    .left(relative(x_frac))
                                    .top(relative(y_frac))
                                    .ml(px(-half))
                                    .mt(px(-half))
                                    .size(px(dot_sz))
                                    .rounded_full()
                                    .bg(if is_dragging {
                                        rgb(0xffffff)
                                    } else if is_modified {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(0x1f2937)
                                    })
                                    .border_2()
                                    .border_color(if is_dragging {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(0xe5e7eb)
                                    })
                            })),
                    ),
            )
            // Compact label + value readout row
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_0p5()
                    .children((0..5).map(|i| {
                        let v = (curve[i].clamp(0.0, 1.0) * 100.0).round() as i32;
                        let is_active = active_pt == Some(i);
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .child(
                                div()
                                    .text_size(px(9.5))
                                    .text_color(if is_active {
                                        rgb(0x93c5fd)
                                    } else {
                                        rgb(TEXT_MUTED)
                                    })
                                    .child(labels[i]),
                            )
                            .child(
                                div()
                                    .text_size(px(9.0))
                                    .text_color(if is_active {
                                        rgb(TEXT_PRIMARY)
                                    } else {
                                        rgb(TEXT_SECONDARY)
                                    })
                                    .child(format!("{v}")),
                            )
                    })),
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
            .on_scroll(cx.listener(|app, ev: &ScrollEvent, _, cx| {
                app.handle_viewport_scroll(ev, cx);
            }))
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
                .on_scroll(cx.listener(|app, ev: &ScrollEvent, _, cx| {
                    app.handle_viewport_scroll(ev, cx);
                }))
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

        let cur_edits_for_vp = self.current_edits();
        let active_layer_kind = self.selected_layer_id.and_then(|lid| {
            cur_edits_for_vp
                .layers
                .iter()
                .find(|l| l.id == lid)
                .map(|l| l.kind)
        });
        let layer_interactive = active_layer_kind.is_some_and(|k| {
            k != MaskKind::Brush || self.brush_painting
        });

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
            .cursor(if redact_mode || (layer_interactive && !zoomed) {
                gpui::CursorStyle::Crosshair
            } else if zoomed {
                gpui::CursorStyle::OpenHand
            } else {
                gpui::CursorStyle::PointingHand
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|app, ev: &MouseDownEvent, window, cx| {
                    app.update_edit_cursor_local(ev.position, cx);
                    if app.redact_draw_mode && app.zoom_level <= 1.05 {
                        let mx: f32 = ev.position.x.into();
                        let my: f32 = ev.position.y.into();
                        if let Some(pt) = app.map_edit_viewport_point(mx, my) {
                            app.redact_drag_start = Some(pt);
                            app.redact_drag_current = Some(pt);
                            cx.notify();
                        }
                    } else if let Some(lid) = app.selected_layer_id
                        && app.zoom_level <= 1.05
                    {
                        let kind = app
                            .current_edits()
                            .layers
                            .iter()
                            .find(|l| l.id == lid)
                            .map(|l| l.kind);
                        let mx: f32 = ev.position.x.into();
                        let my: f32 = ev.position.y.into();
                        if let (Some(k), Some(pt)) = (kind, app.map_edit_viewport_point(mx, my)) {
                            if k == MaskKind::Brush && app.brush_painting {
                                app.drag_start_edits = Some(app.current_edits());
                                app.layer_canvas_dragging = true;
                                app.layer_drag_start = None;
                                app.paint_brush_stroke_to(pt, window, cx);
                            } else if k != MaskKind::Brush {
                                app.drag_start_edits = Some(app.current_edits());
                                app.layer_canvas_dragging = true;
                                app.layer_drag_start = Some(pt);
                                app.update_shape_layer_drag(pt, pt, window, cx);
                            } else if ev.click_count >= 2 {
                                app.toggle_zoom(cx);
                            }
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
            .on_scroll(cx.listener(|app, ev: &ScrollEvent, _, cx| {
                app.handle_viewport_scroll(ev, cx);
            }))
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
                            // Live dual-ring Brush Width (outer) + Feather/Hardness (inner) preview
                            .when_some(
                                self.compute_brush_preview_rings(),
                                |vp, (cx_px, cy_px, outer_r, inner_r)| {
                                    let outer_d = (outer_r * 2.0).max(6.0);
                                    let inner_d = (inner_r * 2.0).max(2.0);
                                    let is_erase = self.brush_erase;
                                    let outer_col = if is_erase {
                                        rgba(0xf97316e8)
                                    } else {
                                        rgba(0xffffffe8)
                                    };
                                    let inner_col = if is_erase {
                                        rgba(0xf9731680)
                                    } else {
                                        rgba(0xffffff78)
                                    };
                                    let show_inner = (outer_r - inner_r) >= 2.5 && inner_r >= 2.0;

                                    vp.child(
                                        // Outer dark contrast halo so ring is crisp over bright skies too
                                        div()
                                            .absolute()
                                            .left(px(cx_px - outer_r - 1.0))
                                            .top(px(cy_px - outer_r - 1.0))
                                            .size(px(outer_d + 2.0))
                                            .rounded_full()
                                            .border_1()
                                            .border_color(rgba(0x00000090))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(
                                                // Main outer width ring
                                                div()
                                                    .size(px(outer_d))
                                                    .rounded_full()
                                                    .border_1()
                                                    .border_color(outer_col)
                                                    .relative()
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    // Inner feather boundary ring
                                                    .when(show_inner, |ring| {
                                                        ring.child(
                                                            div()
                                                                .size(px(inner_d))
                                                                .rounded_full()
                                                                .border_1()
                                                                .border_color(inner_col),
                                                        )
                                                    })
                                                    // Center dot
                                                    .child(
                                                        div()
                                                            .absolute()
                                                            .size(px(3.0))
                                                            .rounded_full()
                                                            .bg(outer_col),
                                                    ),
                                            ),
                                    )
                                },
                            )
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
        let cur_edits = self.current_edits();
        let active_layer = self
            .selected_layer_id
            .and_then(|lid| cur_edits.layers.iter().find(|l| l.id == lid).cloned());
        let is_global = active_layer.is_none();
        let cur_thumb = self
            .editing_path
            .as_ref()
            .and_then(|p| self.thumbnails.get(p))
            .map(|t| t.image.clone());

        let hdr_icon = |id: &'static str,
                        svg_data: &'static [u8],
                        tip: &'static str,
                        active: bool,
                        cx: &mut Context<Self>,
                        handler: Box<dyn Fn(&mut PhotoApp, &mut Window, &mut Context<PhotoApp>)>| {
            div()
                .id(id)
                .size(px(22.0))
                .rounded_sm()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .bg(if active {
                    rgb(0x253858)
                } else {
                    rgb(0x1b1b1e)
                })
                .hover(|s| s.bg(rgb(0x2b2b32)))
                .tooltip(make_tooltip(tip))
                .on_click(cx.listener(move |app, _, window, cx| {
                    handler(app, window, cx);
                }))
                .child(icons::icon(
                    svg_data,
                    13.0,
                    if active { 0x93c5fd } else { TEXT_SECONDARY },
                ))
        };

        let mini_tool_btn = |id: &'static str,
                             svg_data: &'static [u8],
                             tip: &'static str,
                             color: u32,
                             cx: &mut Context<Self>,
                             handler: Box<dyn Fn(&mut PhotoApp, &mut Window, &mut Context<PhotoApp>)>| {
            div()
                .id(id)
                .size(px(21.0))
                .rounded_sm()
                .bg(rgb(0x26262c))
                .border_1()
                .border_color(rgb(0x3a3a44))
                .hover(|s| s.bg(rgb(0x33333c)))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .tooltip(make_tooltip(tip))
                .on_click(cx.listener(move |app, _, window, cx| {
                    handler(app, window, cx);
                }))
                .child(icons::icon(svg_data, 12.0, color))
        };

        let section_hdr = |title: &'static str,
                           reset_id: &'static str,
                           cx: &mut Context<Self>,
                           reset_fn: Box<dyn Fn(&mut PhotoApp, &mut Window, &mut Context<PhotoApp>)>| {
            div()
                .mt(px(4.0))
                .pt(px(3.0))
                .border_t_1()
                .border_color(rgb(0x2a2a30))
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(TEXT_PRIMARY))
                        .child(title),
                )
                .child(
                    div()
                        .id(reset_id)
                        .size(px(16.0))
                        .rounded_sm()
                        .flex()
                        .items_center()
                        .justify_center()
                        .hover(|s| s.bg(rgb(0x2b2b32)))
                        .cursor_pointer()
                        .on_click(cx.listener(move |app, _, window, cx| {
                            reset_fn(app, window, cx);
                        }))
                        .child(icons::icon(icons::RESET_ARROW, 10.5, TEXT_MUTED)),
                )
        };

        // Horizontal Layer Bar (right above the main edit controls, matching Swift screenshots!)
        let layer_bar = div()
            .id("edit-layer-bar")
            .w_full()
            .py(px(4.0))
            .flex()
            .items_start()
            .gap(px(5.0))
            .overflow_x_scroll()
            // Global layer card
            .child(
                div()
                    .id("layer-card-global")
                    .w(px(50.0))
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(2.0))
                    .cursor_pointer()
                    .tooltip(make_tooltip("Global Adjustments — affects entire image"))
                    .on_click(cx.listener(|app, _, window, cx| {
                        app.selected_layer_id = None;
                        app.brush_painting = false;
                        app.show_mask_overlay = false;
                        app.reprocess_preview(window, cx);
                    }))
                    .child(
                        div()
                            .w(px(48.0))
                            .h(px(42.0))
                            .rounded_md()
                            .overflow_hidden()
                            .bg(rgb(0x111114))
                            .border_2()
                            .border_color(if is_global {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(0x34343c)
                            })
                            .relative()
                            .flex()
                            .items_center()
                            .justify_center()
                            .when_some(cur_thumb.clone(), |tile, thumb_img| {
                                tile.child(
                                    img(thumb_img)
                                        .size_full()
                                        .object_fit(ObjectFit::Cover)
                                        .opacity(0.75),
                                )
                            })
                            .child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(rgba(0x00000044))
                                    .child(icons::icon(icons::CONTRAST_HALF, 18.0, 0xffffff)),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(if is_global {
                                rgb(TEXT_PRIMARY)
                            } else {
                                rgb(TEXT_MUTED)
                            })
                            .child("Global"),
                    ),
            )
            // Local MaskLayer cards
            .children(cur_edits.layers.iter().map(|layer| {
                let lid = layer.id;
                let selected = self.selected_layer_id == Some(lid);
                let kind_icon = match layer.kind {
                    MaskKind::Brush => icons::BRUSH,
                    MaskKind::Radial => icons::RADIAL_DASHED,
                    MaskKind::Linear => icons::LINEAR_GRAD,
                    MaskKind::Box => icons::BOX_DASHED,
                };
                let enabled = layer.enabled;
                let kind = layer.kind;
                let name = layer.name.clone();
                let mut tip_parts = vec![format!("{name} — {} Mask", kind.default_prefix())];
                if !enabled {
                    tip_parts.push("Hidden".to_string());
                }
                if layer.inverted {
                    tip_parts.push("Inverted".to_string());
                }
                if layer.anonymizer_enabled {
                    tip_parts.push("Anonymizer ON".to_string());
                }
                let layer_tooltip = tip_parts.join(" • ");

                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "layer-card-{lid}"
                    ))))
                    .w(px(50.0))
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(2.0))
                    .cursor_pointer()
                    .tooltip(make_tooltip(layer_tooltip))
                    .on_click(cx.listener(move |app, _, window, cx| {
                        app.selected_layer_id = Some(lid);
                        app.brush_painting = kind == MaskKind::Brush;
                        app.redact_draw_mode = false;
                        app.reprocess_preview(window, cx);
                    }))
                    .child(
                        div()
                            .w(px(48.0))
                            .h(px(42.0))
                            .rounded_md()
                            .overflow_hidden()
                            .bg(rgb(0x111114))
                            .border_2()
                            .border_color(if selected {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(0x34343c)
                            })
                            .when(!enabled, |d| d.opacity(0.45))
                            .relative()
                            .flex()
                            .items_center()
                            .justify_center()
                            .when_some(cur_thumb.clone(), |tile, thumb_img| {
                                tile.child(
                                    img(thumb_img)
                                        .size_full()
                                        .object_fit(ObjectFit::Cover)
                                        .opacity(0.68),
                                )
                            })
                            .child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(rgba(0x00000050))
                                    .child(icons::icon(kind_icon, 16.0, 0xffffff)),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .justify_center()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_size(px(10.0))
                            .text_color(if selected {
                                rgb(TEXT_PRIMARY)
                            } else {
                                rgb(TEXT_MUTED)
                            })
                            .child(name),
                    )
            }))
            // Compact 3×2 Add-Layer Tool Grid (exact match to Swift screenshots!)
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(3.0))
                            .child(mini_tool_btn(
                                "add-layer-radial",
                                icons::RADIAL_DASHED,
                                "Add Radial Gradient Mask",
                                0x60a5fa,
                                cx,
                                Box::new(|app, window, cx| {
                                    app.add_mask_layer(MaskKind::Radial, false, window, cx);
                                }),
                            ))
                            .child(mini_tool_btn(
                                "add-layer-brush",
                                icons::BRUSH,
                                "Add Brush Mask",
                                0x38bdf8,
                                cx,
                                Box::new(|app, window, cx| {
                                    app.add_mask_layer(MaskKind::Brush, false, window, cx);
                                }),
                            ))
                            .child(mini_tool_btn(
                                "add-layer-box",
                                icons::BOX_DASHED,
                                "Add Box / Rectangle Mask",
                                0xa78bfa,
                                cx,
                                Box::new(|app, window, cx| {
                                    app.add_mask_layer(MaskKind::Box, false, window, cx);
                                }),
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(3.0))
                            .child(mini_tool_btn(
                                "add-layer-linear",
                                icons::PLUS_SMALL,
                                "Add Linear Gradient Mask",
                                0x4ade80,
                                cx,
                                Box::new(|app, window, cx| {
                                    app.add_mask_layer(MaskKind::Linear, false, window, cx);
                                }),
                            ))
                            .child(mini_tool_btn(
                                "add-layer-faces",
                                icons::FACE_SCAN,
                                "Add Face Anonymizer Layer (detected faces)",
                                0xfbbf24,
                                cx,
                                Box::new(|app, window, cx| {
                                    app.add_face_anonymizer_layer(window, cx);
                                }),
                            ))
                            .child(mini_tool_btn(
                                "add-layer-anon-brush",
                                icons::MASK_OVERLAY,
                                "Add Anonymizer Brush Layer (Blur + Mosaic)",
                                0xf472b6,
                                cx,
                                Box::new(|app, window, cx| {
                                    app.add_mask_layer(MaskKind::Brush, true, window, cx);
                                }),
                            )),
                    ),
            );

        div()
            .id("edit-inspector")
            .w(px(278.0))
            .h_full()
            .flex_shrink_0()
            .bg(rgb(0x1b1b1e))
            .border_l_1()
            .border_color(rgb(0x2d2d33))
            .overflow_y_scroll()
            .px_2p5()
            .py_2()
            .flex()
            .flex_col()
            .gap(px(4.0))
            // Compact Top Icon Bar (Close × on left; Before/After, Export, Crop, Rotate, Undo, Reset on right)
            .child(
                div()
                    .h(px(24.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .id("btn-close-edit")
                            .size(px(20.0))
                            .rounded_full()
                            .bg(rgb(0x2d2d35))
                            .hover(|s| s.bg(rgb(0x3c3c46)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .tooltip(make_tooltip("Exit Edit Mode (Esc)"))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.persist_current_edits_to_xmp();
                                app.mode = ViewMode::Browser;
                                app.selected_layer_id = None;
                                app.brush_painting = false;
                                app.reset_zoom_pan();
                                cx.notify();
                            }))
                            .child(icons::icon(icons::CLOSE_X, 10.5, TEXT_PRIMARY)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(2.0))
                            .child(hdr_icon(
                                "btn-before-after",
                                icons::SPLIT_COMPARE,
                                "Before / After Original (\\)",
                                self.show_before,
                                cx,
                                Box::new(|app, window, cx| {
                                    app.show_before = !app.show_before;
                                    app.reprocess_preview(window, cx);
                                }),
                            ))
                            .child(hdr_icon(
                                "btn-edit-export",
                                icons::UPLOAD,
                                "Export Studio (E)",
                                self.active_drawer == ActiveDrawer::Export,
                                cx,
                                Box::new(|app, _, cx| {
                                    app.active_drawer =
                                        if app.active_drawer == ActiveDrawer::Export {
                                            ActiveDrawer::None
                                        } else {
                                            ActiveDrawer::Export
                                        };
                                    cx.notify();
                                }),
                            ))
                            .child(hdr_icon(
                                "btn-edit-crop-toggle",
                                icons::CROP,
                                "Crop & Rotate",
                                self.show_crop_panel || !cur_edits.crop.is_full(),
                                cx,
                                Box::new(|app, _, cx| {
                                    app.show_crop_panel = !app.show_crop_panel;
                                    cx.notify();
                                }),
                            ))
                            .child(hdr_icon(
                                "btn-undo-edit",
                                icons::UNDO_ARROW,
                                "Undo Edit (Cmd+Z)",
                                false,
                                cx,
                                Box::new(|app, window, cx| {
                                    app.undo_edit(window, cx);
                                }),
                            ))
                            .child(hdr_icon(
                                "btn-reset-edit",
                                icons::RESET_ARROW,
                                "Reset All Edits (R)",
                                false,
                                cx,
                                Box::new(|app, window, cx| {
                                    app.selected_layer_id = None;
                                    app.brush_painting = false;
                                    app.update_current_edits(
                                        |s| *s = EditSettings::default(),
                                        true,
                                        window,
                                        cx,
                                    );
                                }),
                            )),
                    ),
            )
            // Compact Version Header
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(rgb(TEXT_MUTED))
                                    .child("Version"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child("Main Edit"),
                            )
                            .child(
                                div()
                                    .size(px(13.0))
                                    .rounded_full()
                                    .bg(rgb(ACCENT_GREEN))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icons::icon(icons::CHECK, 8.5, 0xffffff)),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(rgb(TEXT_MUTED))
                            .child("Main Edit, saved in the photo's XMP"),
                    ),
            )
            // Horizontal Layer Bar right above main edit controls!
            .child(layer_bar)
            // Collapsible Crop & Rotate Bar (shown when Crop icon toggled)
            .when(self.show_crop_panel, |col| {
                col.child(
                    div()
                        .p_1p5()
                        .rounded_md()
                        .bg(rgb(0x232329))
                        .border_1()
                        .border_color(rgb(0x34343d))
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
                                        .text_size(px(10.5))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .child("Crop & Rotate"),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .gap_1()
                                        .child(
                                            div()
                                                .id("btn-rot-ccw")
                                                .px_1p5()
                                                .py(px(1.0))
                                                .rounded_sm()
                                                .bg(rgb(0x2d2d35))
                                                .text_size(px(10.0))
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
                                                .child("↺ 90°"),
                                        )
                                        .child(
                                            div()
                                                .id("btn-rot-cw")
                                                .px_1p5()
                                                .py(px(1.0))
                                                .rounded_sm()
                                                .bg(rgb(0x2d2d35))
                                                .text_size(px(10.0))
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
                                                .child("↻ 90°"),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(3.0))
                                .children(CropPreset::ALL.into_iter().map(|preset| {
                                    let cur_crop = cur_edits.crop;
                                    let is_active = match preset.aspect_ratio() {
                                        None => cur_crop.is_full(),
                                        Some(target_ratio) => {
                                            !cur_crop.is_full()
                                                && self.working.as_ref().is_some_and(|w| {
                                                    let (rw, rh) = if cur_edits.rotation_quarter_turns % 2 == 1 {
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
                                        .px_1p5()
                                        .py(px(1.5))
                                        .rounded_sm()
                                        .bg(if is_active {
                                            rgb(0x23385c)
                                        } else {
                                            rgb(0x2c2c34)
                                        })
                                        .border_1()
                                        .border_color(if is_active {
                                            rgb(ACCENT_BLUE)
                                        } else {
                                            rgb(0x3a3a44)
                                        })
                                        .text_size(px(10.0))
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |app, _, window, cx| {
                                            app.apply_crop_preset(preset, window, cx);
                                        }))
                                        .child(preset.label())
                                })),
                        ),
                )
            })
            // Body: Global Edit Controls OR Selected Local Layer Controls
            .child(match active_layer {
                None => div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    // Color section
                    .child(section_hdr(
                        "Color",
                        "rst-sec-color",
                        cx,
                        Box::new(|app, window, cx| {
                            app.update_current_edits(
                                |s| {
                                    s.temperature = 0.0;
                                    s.tint = 0.0;
                                    s.saturation = 0.0;
                                    s.vibrance = 0.0;
                                    s.density = 0.0;
                                },
                                true,
                                window,
                                cx,
                            );
                        }),
                    ))
                    .child(self.render_slider(SliderParam::Temperature, cx))
                    .child(self.render_slider(SliderParam::Tint, cx))
                    .child(self.render_slider(SliderParam::Saturation, cx))
                    .child(self.render_slider(SliderParam::Vibrance, cx))
                    .child(self.render_slider(SliderParam::Density, cx))
                    // Exposure section (with Auto Tone button right in the header!)
                    .child(
                        div()
                            .mt(px(4.0))
                            .pt(px(3.0))
                            .border_t_1()
                            .border_color(rgb(0x2a2a30))
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child("Exposure"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .id("btn-auto-tone")
                                            .px_1p5()
                                            .py(px(1.0))
                                            .rounded_sm()
                                            .bg(rgb(0x25252c))
                                            .hover(|s| s.bg(rgb(0x253858)))
                                            .text_size(px(10.0))
                                            .text_color(rgb(0x93c5fd))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|app, _, window, cx| {
                                                app.apply_auto_tone(window, cx);
                                            }))
                                            .child("Auto"),
                                    )
                                    .child(
                                        div()
                                            .id("rst-sec-exp")
                                            .size(px(16.0))
                                            .rounded_sm()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .hover(|s| s.bg(rgb(0x2b2b32)))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|app, _, window, cx| {
                                                app.update_current_edits(
                                                    |s| {
                                                        s.exposure = 0.0;
                                                        s.contrast = 0.0;
                                                        s.highlights = 0.0;
                                                        s.shadows = 0.0;
                                                        s.whites = 0.0;
                                                        s.blacks = 0.0;
                                                    },
                                                    true,
                                                    window,
                                                    cx,
                                                );
                                            }))
                                            .child(icons::icon(
                                                icons::RESET_ARROW,
                                                10.5,
                                                TEXT_MUTED,
                                            )),
                                    ),
                            ),
                    )
                    .child(self.render_slider(SliderParam::Exposure, cx))
                    .child(self.render_slider(SliderParam::Contrast, cx))
                    .child(self.render_slider(SliderParam::Highlights, cx))
                    .child(self.render_slider(SliderParam::Shadows, cx))
                    .child(self.render_slider(SliderParam::Whites, cx))
                    .child(self.render_slider(SliderParam::Blacks, cx))
                    // Detail section
                    .child(section_hdr(
                        "Detail",
                        "rst-sec-detail",
                        cx,
                        Box::new(|app, window, cx| {
                            app.update_current_edits(
                                |s| {
                                    s.sharpness = 0.0;
                                    s.clarity = 0.0;
                                    s.dehaze = 0.0;
                                },
                                true,
                                window,
                                cx,
                            );
                        }),
                    ))
                    .child(self.render_slider(SliderParam::Sharpness, cx))
                    .child(self.render_slider(SliderParam::Clarity, cx))
                    .child(self.render_slider(SliderParam::Dehaze, cx))
                    // Tone Curve section
                    .child(section_hdr(
                        "Tone Curve",
                        "rst-sec-curve",
                        cx,
                        Box::new(|app, window, cx| {
                            app.update_current_edits(
                                |s| s.tone_curve = DEFAULT_TONE_CURVE,
                                true,
                                window,
                                cx,
                            );
                        }),
                    ))
                    .child(self.render_tone_curve_widget(cx))
                    .into_any_element(),
                Some(layer) => {
                    let lid = layer.id;
                    let is_brush = layer.kind == MaskKind::Brush;
                    let is_enabled = layer.enabled;
                    let is_inverted = layer.inverted;
                    let anon_on = layer.anonymizer_enabled;
                    let anon_blur = layer.anon_blur;
                    let anon_mosaic = layer.anon_mosaic;

                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        // Layer Utility Strip: Visibility Eye | Mask Overlay | Invert | Delete Trash
                        .child(
                            div()
                                .py(px(2.0))
                                .border_t_1()
                                .border_b_1()
                                .border_color(rgb(0x2a2a30))
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(4.0))
                                        .child(hdr_icon(
                                            "lyr-toggle-vis",
                                            if is_enabled {
                                                icons::EYE
                                            } else {
                                                icons::EYE_OFF
                                            },
                                            if is_enabled {
                                                "Hide Layer"
                                            } else {
                                                "Show Layer"
                                            },
                                            is_enabled,
                                            cx,
                                            Box::new(move |app, window, cx| {
                                                app.update_current_edits(
                                                    |s| {
                                                        if let Some(l) =
                                                            s.layers.iter_mut().find(|l| l.id == lid)
                                                        {
                                                            l.enabled = !l.enabled;
                                                        }
                                                    },
                                                    true,
                                                    window,
                                                    cx,
                                                );
                                            }),
                                        ))
                                        .child(hdr_icon(
                                            "lyr-toggle-overlay",
                                            icons::MASK_OVERLAY,
                                            "Toggle Red Mask Overlay",
                                            self.show_mask_overlay,
                                            cx,
                                            Box::new(|app, window, cx| {
                                                app.show_mask_overlay = !app.show_mask_overlay;
                                                app.reprocess_preview(window, cx);
                                            }),
                                        ))
                                        .child(hdr_icon(
                                            "lyr-toggle-invert",
                                            icons::INVERT_MASK,
                                            "Invert Mask",
                                            is_inverted,
                                            cx,
                                            Box::new(move |app, window, cx| {
                                                app.update_current_edits(
                                                    |s| {
                                                        if let Some(l) =
                                                            s.layers.iter_mut().find(|l| l.id == lid)
                                                        {
                                                            l.inverted = !l.inverted;
                                                        }
                                                    },
                                                    true,
                                                    window,
                                                    cx,
                                                );
                                            }),
                                        )),
                                )
                                .child(hdr_icon(
                                    "lyr-delete",
                                    icons::TRASH,
                                    "Delete Layer",
                                    false,
                                    cx,
                                    Box::new(|app, window, cx| {
                                        app.delete_selected_layer(window, cx);
                                    }),
                                )),
                        )
                        // Brush or Shape Tool Card (matching Screenshot 2!)
                        .child(if is_brush {
                            div()
                                .p_2()
                                .rounded_md()
                                .bg(rgb(0x232329))
                                .border_1()
                                .border_color(rgb(0x32323b))
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_1()
                                                .child(icons::icon(icons::BRUSH, 12.0, TEXT_PRIMARY))
                                                .child(
                                                    div()
                                                        .text_size(px(11.0))
                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .child("Brush"),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id("btn-brush-painting")
                                                .px_2()
                                                .py(px(1.5))
                                                .rounded_sm()
                                                .text_size(px(10.5))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .cursor_pointer()
                                                .bg(if self.brush_painting {
                                                    rgb(ACCENT_BLUE)
                                                } else {
                                                    rgb(0x303038)
                                                })
                                                .text_color(rgb(0xffffff))
                                                .on_click(cx.listener(|app, _, _, cx| {
                                                    app.brush_painting = !app.brush_painting;
                                                    if app.brush_painting {
                                                        app.reset_zoom_pan();
                                                    }
                                                    cx.notify();
                                                }))
                                                .child(if self.brush_painting {
                                                    "Painting"
                                                } else {
                                                    "Paint"
                                                }),
                                        ),
                                )
                                // Add | Erase toggle
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(4.0))
                                        .child(
                                            div()
                                                .id("btn-brush-add")
                                                .px_2()
                                                .py(px(2.0))
                                                .rounded_sm()
                                                .text_size(px(10.5))
                                                .cursor_pointer()
                                                .bg(if !self.brush_erase {
                                                    rgb(ACCENT_BLUE)
                                                } else {
                                                    rgb(0x2d2d35)
                                                })
                                                .text_color(rgb(0xffffff))
                                                .on_click(cx.listener(|app, _, _, cx| {
                                                    app.brush_erase = false;
                                                    cx.notify();
                                                }))
                                                .child("Add"),
                                        )
                                        .child(
                                            div()
                                                .id("btn-brush-erase")
                                                .px_2()
                                                .py(px(2.0))
                                                .rounded_sm()
                                                .text_size(px(10.5))
                                                .cursor_pointer()
                                                .bg(if self.brush_erase {
                                                    rgb(ACCENT_BLUE)
                                                } else {
                                                    rgb(0x2d2d35)
                                                })
                                                .text_color(rgb(0xffffff))
                                                .on_click(cx.listener(|app, _, _, cx| {
                                                    app.brush_erase = true;
                                                    cx.notify();
                                                }))
                                                .child("Erase"),
                                        )
                                        .child(
                                            div()
                                                .id("btn-brush-clear")
                                                .ml_auto()
                                                .text_size(px(10.0))
                                                .text_color(rgb(TEXT_MUTED))
                                                .hover(|s| s.text_color(rgb(0xe5484d)))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |app, _, window, cx| {
                                                    app.update_current_edits(
                                                        |s| {
                                                            if let Some(l) = s
                                                                .layers
                                                                .iter_mut()
                                                                .find(|l| l.id == lid)
                                                            {
                                                                l.dabs.clear();
                                                            }
                                                        },
                                                        true,
                                                        window,
                                                        cx,
                                                    );
                                                }))
                                                .child("Clear Strokes"),
                                        ),
                                )
                                .child(self.render_slider(SliderParam::BrushSize, cx))
                                .child(self.render_slider(SliderParam::BrushHardness, cx))
                                .child(self.render_slider(SliderParam::BrushFlow, cx))
                                .child(
                                    div()
                                        .text_size(px(9.5))
                                        .text_color(rgb(TEXT_MUTED))
                                        .child("Drag to paint • X to flip Add/Erase • Esc to exit."),
                                )
                                .into_any_element()
                        } else {
                            div()
                                .p_2()
                                .rounded_md()
                                .bg(rgb(0x232329))
                                .border_1()
                                .border_color(rgb(0x32323b))
                                .flex()
                                .flex_col()
                                .gap(px(3.0))
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .child(format!("{} Mask", layer.kind.default_prefix())),
                                )
                                .when(layer.kind != MaskKind::Linear, |card| {
                                    card.child(self.render_slider(SliderParam::LayerFeather, cx))
                                })
                                .child(
                                    div()
                                        .text_size(px(9.5))
                                        .text_color(rgb(TEXT_MUTED))
                                        .child("Drag on the image to position & resize mask."),
                                )
                                .into_any_element()
                        })
                        // Mask Adjustments header + sliders (matches Screenshot 2!)
                        .child(
                            div()
                                .mt(px(2.0))
                                .text_size(px(11.0))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(TEXT_PRIMARY))
                                .child("Mask Adjustments"),
                        )
                        .child(self.render_slider(SliderParam::LayerOpacity, cx))
                        .child(self.render_slider(SliderParam::Temperature, cx))
                        .child(self.render_slider(SliderParam::Tint, cx))
                        .child(self.render_slider(SliderParam::Exposure, cx))
                        .child(self.render_slider(SliderParam::Contrast, cx))
                        .child(self.render_slider(SliderParam::Highlights, cx))
                        .child(self.render_slider(SliderParam::Shadows, cx))
                        .child(self.render_slider(SliderParam::Whites, cx))
                        .child(self.render_slider(SliderParam::Blacks, cx))
                        .child(self.render_slider(SliderParam::Saturation, cx))
                        .child(self.render_slider(SliderParam::Vibrance, cx))
                        // Anonymizer section (matches Screenshot 2!)
                        .child(
                            div()
                                .mt(px(4.0))
                                .pt(px(4.0))
                                .border_t_1()
                                .border_color(rgb(0x2a2a30))
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
                                .child(
                                    div()
                                        .id("lyr-toggle-anon")
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |app, _, window, cx| {
                                            app.update_current_edits(
                                                |s| {
                                                    if let Some(l) =
                                                        s.layers.iter_mut().find(|l| l.id == lid)
                                                    {
                                                        l.anonymizer_enabled =
                                                            !l.anonymizer_enabled;
                                                    }
                                                },
                                                true,
                                                window,
                                                cx,
                                            );
                                        }))
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .child("Anonymizer"),
                                        )
                                        .child(
                                            div()
                                                .size(px(14.0))
                                                .rounded_sm()
                                                .bg(if anon_on {
                                                    rgb(ACCENT_BLUE)
                                                } else {
                                                    rgb(0x2e2e36)
                                                })
                                                .border_1()
                                                .border_color(if anon_on {
                                                    rgb(ACCENT_BLUE)
                                                } else {
                                                    rgb(0x4a4a55)
                                                })
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .when(anon_on, |b| {
                                                    b.child(icons::icon(icons::CHECK, 9.5, 0xffffff))
                                                }),
                                        ),
                                )
                                .when(anon_on, |col| {
                                    col.child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .text_size(px(10.5))
                                            .child(
                                                div()
                                                    .id("lyr-anon-blur")
                                                    .flex()
                                                    .items_center()
                                                    .gap_1()
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(
                                                        move |app, _, window, cx| {
                                                            app.update_current_edits(
                                                                |s| {
                                                                    if let Some(l) = s
                                                                        .layers
                                                                        .iter_mut()
                                                                        .find(|l| l.id == lid)
                                                                    {
                                                                        l.anon_blur = !l.anon_blur;
                                                                    }
                                                                },
                                                                true,
                                                                window,
                                                                cx,
                                                            );
                                                        },
                                                    ))
                                                    .child(
                                                        div()
                                                            .size(px(12.0))
                                                            .rounded_sm()
                                                            .bg(if anon_blur {
                                                                rgb(ACCENT_BLUE)
                                                            } else {
                                                                rgb(0x2e2e36)
                                                            })
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .when(anon_blur, |b| {
                                                                b.child(icons::icon(
                                                                    icons::CHECK,
                                                                    8.5,
                                                                    0xffffff,
                                                                ))
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_color(rgb(TEXT_PRIMARY))
                                                            .child("Blur"),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .id("lyr-anon-mosaic")
                                                    .flex()
                                                    .items_center()
                                                    .gap_1()
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(
                                                        move |app, _, window, cx| {
                                                            app.update_current_edits(
                                                                |s| {
                                                                    if let Some(l) = s
                                                                        .layers
                                                                        .iter_mut()
                                                                        .find(|l| l.id == lid)
                                                                    {
                                                                        l.anon_mosaic =
                                                                            !l.anon_mosaic;
                                                                    }
                                                                },
                                                                true,
                                                                window,
                                                                cx,
                                                            );
                                                        },
                                                    ))
                                                    .child(
                                                        div()
                                                            .size(px(12.0))
                                                            .rounded_sm()
                                                            .bg(if anon_mosaic {
                                                                rgb(ACCENT_BLUE)
                                                            } else {
                                                                rgb(0x2e2e36)
                                                            })
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .when(anon_mosaic, |b| {
                                                                b.child(icons::icon(
                                                                    icons::CHECK,
                                                                    8.5,
                                                                    0xffffff,
                                                                ))
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_color(rgb(TEXT_PRIMARY))
                                                            .child("Mosaic"),
                                                    ),
                                            ),
                                    )
                                    .when(anon_blur, |c| {
                                        c.child(self.render_slider(SliderParam::AnonBlurRadius, cx))
                                    })
                                    .when(anon_mosaic, |c| {
                                        c.child(self.render_slider(SliderParam::AnonMosaicSize, cx))
                                    })
                                }),
                        )
                        .into_any_element()
                }
            })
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
            ActiveDrawer::Ingest => Some({
                let mut preview_cfg = self.ingest_config.clone();
                preview_cfg.subfolder_pattern = self.ingest_subfolder_buf.value.clone();
                preview_cfg.rename_pattern = self.ingest_rename_buf.value.clone();
                preview_cfg.start_sequence = self
                    .ingest_start_seq_buf
                    .value
                    .trim()
                    .parse::<usize>()
                    .unwrap_or(1)
                    .max(1);
                let resolved_dest = resolve_ingest_dest_dir(&preview_cfg, &self.custom_vars);
                let src_display = if self.ingest_config.source_dir.as_os_str().is_empty() {
                    "No source card / folder selected".to_string()
                } else {
                    self.ingest_config.source_dir.display().to_string()
                };
                let src_count = self.ingest_sources.len();
                let current_tpl = self.ingest_config.template_name.clone();

                div()
                    .id("drawer-ingest")
                    .w(px(336.0))
                    .h_full()
                    .flex_shrink_0()
                    .bg(rgb(BG_SIDEBAR))
                    .border_l_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .overflow_y_scroll()
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_2p5()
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
                                    .child(icons::icon(icons::INGEST, 15.0, ACCENT_BLUE))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child("Ingest / Import Photos"),
                                    ),
                            )
                            .child(
                                div()
                                    .id("btn-close-ingest")
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.active_drawer = ActiveDrawer::None;
                                        cx.notify();
                                    }))
                                    .child("Close"),
                            ),
                    )
                    // Source picker + mounted volumes quick buttons
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .child("Source Card / Folder"),
                            )
                            .child(
                                div()
                                    .p_2()
                                    .rounded_sm()
                                    .bg(rgb(BG_INPUT))
                                    .border_1()
                                    .border_color(rgb(BORDER_SUBTLE))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex_1()
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_xs()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child(src_display),
                                    )
                                    .child(
                                        div()
                                            .id("btn-ingest-pick-src")
                                            .px_2()
                                            .py(px(2.0))
                                            .rounded_sm()
                                            .bg(rgb(BG_CARD))
                                            .border_1()
                                            .border_color(rgb(BORDER_SUBTLE))
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .text_xs()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|app, _, window, cx| {
                                                app.pick_ingest_source(window, cx);
                                            }))
                                            .child("Browse..."),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(if src_count > 0 {
                                        rgb(ACCENT_GREEN)
                                    } else {
                                        rgb(TEXT_MUTED)
                                    })
                                    .child(if src_count > 0 {
                                        format!("{src_count} supported photo(s) detected")
                                    } else {
                                        "Supports DCIM camera cards & nested RAW/JPEG/JXL folders"
                                            .to_string()
                                    }),
                            ),
                    )
                    // Destination root + subfolder template
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .child("Destination Root"),
                            )
                            .child(
                                div()
                                    .p_2()
                                    .rounded_sm()
                                    .bg(rgb(BG_INPUT))
                                    .border_1()
                                    .border_color(rgb(BORDER_SUBTLE))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex_1()
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_xs()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child(self.ingest_config.dest_root.display().to_string()),
                                    )
                                    .child(
                                        div()
                                            .id("btn-ingest-pick-dst")
                                            .px_2()
                                            .py(px(2.0))
                                            .rounded_sm()
                                            .bg(rgb(BG_CARD))
                                            .border_1()
                                            .border_color(rgb(BORDER_SUBTLE))
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .text_xs()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|app, _, window, cx| {
                                                app.pick_ingest_dest(window, cx);
                                            }))
                                            .child("Browse..."),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .child("Subfolder Template (supports {date:...}, {event})"),
                            )
                            .child(self.render_text_box(
                                InputFieldId::IngestSubfolder,
                                &self.ingest_subfolder_buf,
                                "{date:YYYY-MM-DD}_{event}",
                                false,
                                cx,
                            ))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(format!("→ {}", resolved_dest.display())),
                            ),
                    )
                    // Rename on ingest
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .child("Rename Pattern (blank = keep original filename)"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap_1p5()
                                    .child(div().flex_1().child(self.render_text_box(
                                        InputFieldId::IngestRenamePattern,
                                        &self.ingest_rename_buf,
                                        "{dateCaptured:YYYYMMDD}_{seq:3}",
                                        false,
                                        cx,
                                    )))
                                    .child(div().w(px(58.0)).child(self.render_text_box(
                                        InputFieldId::IngestStartSeq,
                                        &self.ingest_start_seq_buf,
                                        "1",
                                        false,
                                        cx,
                                    ))),
                            ),
                    )
                    // Options: Mode (Copy/Move), Recursive, Skip duplicates
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1p5()
                            .child(
                                div()
                                    .id("btn-ingest-mode")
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
                                        app.ingest_config.mode = match app.ingest_config.mode {
                                            IngestMode::Copy => IngestMode::Move,
                                            IngestMode::Move => IngestMode::Copy,
                                        };
                                        cx.notify();
                                    }))
                                    .child(format!("Mode: {}", self.ingest_config.mode.label())),
                            )
                            .child(
                                div()
                                    .id("btn-ingest-rec")
                                    .px_2()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(if self.ingest_config.recursive {
                                        rgb(0x1f3254)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .border_1()
                                    .border_color(if self.ingest_config.recursive {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .text_xs()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.ingest_config.recursive = !app.ingest_config.recursive;
                                        if !app.ingest_config.source_dir.as_os_str().is_empty() {
                                            let d = app.ingest_config.source_dir.clone();
                                            app.set_ingest_source(d, window, cx);
                                        } else {
                                            cx.notify();
                                        }
                                    }))
                                    .child("Recursive"),
                            )
                            .child(
                                div()
                                    .id("btn-ingest-dedup")
                                    .px_2()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(if self.ingest_config.skip_duplicates {
                                        rgb(0x1f3254)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .border_1()
                                    .border_color(if self.ingest_config.skip_duplicates {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .text_xs()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.ingest_config.skip_duplicates =
                                            !app.ingest_config.skip_duplicates;
                                        cx.notify();
                                    }))
                                    .child("Skip Duplicates"),
                            ),
                    )
                    // Metadata template to stamp on ingest
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .child("Apply Metadata Template on Ingest"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_1()
                                    .child(
                                        div()
                                            .id("ing-tpl-none")
                                            .px_2()
                                            .py(px(3.0))
                                            .rounded_sm()
                                            .text_xs()
                                            .cursor_pointer()
                                            .bg(if current_tpl.is_none() {
                                                rgb(0x1f3254)
                                            } else {
                                                rgb(BG_CARD)
                                            })
                                            .border_1()
                                            .border_color(if current_tpl.is_none() {
                                                rgb(ACCENT_BLUE)
                                            } else {
                                                rgb(BORDER_SUBTLE)
                                            })
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .on_click(cx.listener(|app, _, _, cx| {
                                                app.ingest_config.template_name = None;
                                                cx.notify();
                                            }))
                                            .child("None"),
                                    )
                                    .children(self.templates.iter().enumerate().map(|(i, tpl)| {
                                        let active =
                                            current_tpl.as_deref() == Some(tpl.name.as_str());
                                        let name = tpl.name.clone();
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "ing-tpl-{i}"
                                            ))))
                                            .px_2()
                                            .py(px(3.0))
                                            .rounded_sm()
                                            .text_xs()
                                            .cursor_pointer()
                                            .bg(if active {
                                                rgb(0x1f3254)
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
                                                app.ingest_config.template_name =
                                                    Some(name.clone());
                                                cx.notify();
                                            }))
                                            .child(tpl.name.clone())
                                    })),
                            ),
                    )
                    // Execute CTA
                    .child(
                        div()
                            .id("btn-exec-ingest")
                            .mt_2()
                            .py_2()
                            .rounded_sm()
                            .bg(if src_count > 0 && !self.is_ingesting {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(BG_CARD)
                            })
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(if src_count > 0 && !self.is_ingesting {
                                rgb(0xffffff)
                            } else {
                                rgb(TEXT_MUTED)
                            })
                            .flex()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.execute_ingest(window, cx);
                            }))
                            .child(if self.is_ingesting {
                                "Ingesting...".to_string()
                            } else if src_count > 0 {
                                format!(
                                    "{} {src_count} Photo(s) & Open Folder",
                                    if self.ingest_config.mode == IngestMode::Copy {
                                        "Copy"
                                    } else {
                                        "Move"
                                    }
                                )
                            } else {
                                "Select Source Folder to Ingest".to_string()
                            }),
                    )
                    .into_any_element()
            }),
            ActiveDrawer::Upload => Some({
                let active_dest = self.active_upload_destination();
                let is_local = active_dest.protocol == UploadProtocol::LocalFolder;
                let sel_count = self
                    .selected_indices
                    .len()
                    .max(usize::from(self.primary_index.is_some()));
                let sel_metas: Vec<&PhotoMetadata> = self
                    .selected_indices
                    .iter()
                    .filter_map(|&idx| self.photos.get(idx))
                    .filter_map(|e| self.metadata_map.get(&e.path))
                    .collect();
                let req_report = check_required_fields(sel_metas);

                div()
                    .id("drawer-upload")
                    .w(px(336.0))
                    .h_full()
                    .flex_shrink_0()
                    .bg(rgb(BG_SIDEBAR))
                    .border_l_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .overflow_y_scroll()
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_2p5()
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
                                    .child(icons::icon(icons::UPLOAD, 15.0, ACCENT_BLUE))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child("Upload & Delivery"),
                                    ),
                            )
                            .child(
                                div()
                                    .id("btn-close-upload")
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.active_drawer = ActiveDrawer::None;
                                        cx.notify();
                                    }))
                                    .child("Close"),
                            ),
                    )
                    // Saved destination pills
                    .child(
                        div()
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
                                            .text_xs()
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .child("Destinations"),
                                    )
                                    .child(
                                        div()
                                            .id("btn-add-upload-dest")
                                            .text_xs()
                                            .text_color(rgb(ACCENT_BLUE))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|app, _, _, cx| {
                                                app.sync_upload_from_inputs();
                                                let mut d = UploadDestination::default();
                                                d.name = format!(
                                                    "Destination {}",
                                                    app.upload_destinations.len() + 1
                                                );
                                                app.upload_destinations.push(d);
                                                let idx = app.upload_destinations.len() - 1;
                                                app.select_upload_destination(idx);
                                                save_upload_destinations(&app.upload_destinations);
                                                cx.notify();
                                            }))
                                            .child("+ New"),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_1()
                                    .children(self.upload_destinations.iter().enumerate().map(
                                        |(i, dest)| {
                                            let active = i == self.upload_dest_index;
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "up-dest-{i}"
                                                ))))
                                                .px_2()
                                                .py(px(3.0))
                                                .rounded_sm()
                                                .text_xs()
                                                .cursor_pointer()
                                                .bg(if active {
                                                    rgb(0x1f3254)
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
                                                    app.sync_upload_from_inputs();
                                                    app.select_upload_destination(i);
                                                    cx.notify();
                                                }))
                                                .child(dest.name.clone())
                                        },
                                    )),
                            ),
                    )
                    // Protocol selector
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .children(UploadProtocol::ALL.into_iter().map(|proto| {
                                let active = active_dest.protocol == proto;
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "up-proto-{proto:?}"
                                    ))))
                                    .px_2()
                                    .py(px(3.0))
                                    .rounded_sm()
                                    .text_xs()
                                    .cursor_pointer()
                                    .bg(if active {
                                        rgb(0x1f3254)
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
                                        if let Some(d) = app
                                            .upload_destinations
                                            .get_mut(app.upload_dest_index)
                                        {
                                            d.protocol = proto;
                                            save_upload_destinations(&app.upload_destinations);
                                        }
                                        cx.notify();
                                    }))
                                    .child(proto.label())
                            })),
                    )
                    // Name & Target fields
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child("Name"))
                            .child(self.render_text_box(
                                InputFieldId::UploadDestName,
                                &self.upload_dest_name_buf,
                                "Destination name",
                                false,
                                cx,
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child(
                                        if is_local {
                                            "Destination Folder Path"
                                        } else {
                                            "Host / Remote Path (host/dir)"
                                        },
                                    ))
                                    .when(is_local, |row| {
                                        row.child(
                                            div()
                                                .id("btn-up-browse")
                                                .text_xs()
                                                .text_color(rgb(ACCENT_BLUE))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|app, _, window, cx| {
                                                    app.pick_upload_local_folder(window, cx);
                                                }))
                                                .child("Browse..."),
                                        )
                                    }),
                            )
                            .child(self.render_text_box(
                                InputFieldId::UploadTarget,
                                &self.upload_target_buf,
                                if is_local {
                                    "~/Pictures/Uploaded"
                                } else {
                                    "ftp.agency.com/incoming"
                                },
                                false,
                                cx,
                            )),
                    )
                    .when(!is_local, |col| {
                        col.child(
                            div()
                                .flex()
                                .gap_1p5()
                                .child(
                                    div()
                                        .flex_1()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .child("Username"),
                                        )
                                        .child(self.render_text_box(
                                            InputFieldId::UploadUsername,
                                            &self.upload_username_buf,
                                            "user",
                                            false,
                                            cx,
                                        )),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .child("Password / $ENV"),
                                        )
                                        .child(self.render_text_box(
                                            InputFieldId::UploadPassword,
                                            &self.upload_password_buf,
                                            "$FTP_PASS",
                                            false,
                                            cx,
                                        )),
                                ),
                        )
                    })
                    // Export-before-upload toggle
                    .child(
                        div()
                            .id("btn-up-export-toggle")
                            .px_2()
                            .py_1p5()
                            .rounded_sm()
                            .bg(if active_dest.export_before_upload {
                                rgb(0x1f3254)
                            } else {
                                rgb(BG_CARD)
                            })
                            .border_1()
                            .border_color(if active_dest.export_before_upload {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(BORDER_SUBTLE)
                            })
                            .text_xs()
                            .text_color(rgb(TEXT_PRIMARY))
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, _, cx| {
                                if let Some(d) =
                                    app.upload_destinations.get_mut(app.upload_dest_index)
                                {
                                    d.export_before_upload = !d.export_before_upload;
                                    save_upload_destinations(&app.upload_destinations);
                                }
                                cx.notify();
                            }))
                            .child(if active_dest.export_before_upload {
                                format!(
                                    "✓ Render with Export Preset ({}) before upload",
                                    self.export_preset.name
                                )
                            } else {
                                "Upload original files directly (no re-encode)".to_string()
                            }),
                    )
                    .when(req_report.has_warnings(), |col| {
                        col.child(
                            div()
                                .p_2()
                                .rounded_sm()
                                .bg(rgb(0x3a2a14))
                                .border_1()
                                .border_color(rgb(ACCENT_ORANGE))
                                .text_xs()
                                .text_color(rgb(0xfcd34d))
                                .child(format!("Editorial check: {}", req_report.summary_line())),
                        )
                    })
                    // Upload CTA
                    .child(
                        div()
                            .id("btn-exec-upload")
                            .mt_1()
                            .py_2()
                            .rounded_sm()
                            .bg(if sel_count > 0 && !self.is_uploading {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(BG_CARD)
                            })
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(if sel_count > 0 && !self.is_uploading {
                                rgb(0xffffff)
                            } else {
                                rgb(TEXT_MUTED)
                            })
                            .flex()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.execute_upload_selection(window, cx);
                            }))
                            .child(if self.is_uploading {
                                "Uploading...".to_string()
                            } else if sel_count > 1 {
                                format!("Upload {sel_count} Selected Photos")
                            } else if sel_count == 1 {
                                "Upload Selected Photo".to_string()
                            } else {
                                "Select Photos to Upload".to_string()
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
                        .child(
                            menu_row(
                                "ctx-upload",
                                if sel_count > 1 {
                                    format!("Upload / Deliver ({sel_count})...")
                                } else {
                                    "Upload / Deliver...".to_string()
                                },
                                "U",
                                false,
                            )
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.context_menu = None;
                                app.active_drawer = ActiveDrawer::Upload;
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
            // Native macOS / Cross-Platform Application Menu Bar Actions
            .on_action(cx.listener(|app, _: &menu_actions::OpenFolder, window, cx| {
                app.open_folder_picker(window, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::LoadDemo, window, cx| {
                app.load_demo_samples(window, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::RefreshFolder, window, cx| {
                if let Some(dir) = app.current_dir.clone() {
                    app.load_directory(dir, window, cx);
                }
            }))
            .on_action(cx.listener(|app, _: &menu_actions::ToggleIngest, _, cx| {
                app.active_drawer = if app.active_drawer == ActiveDrawer::Ingest {
                    ActiveDrawer::None
                } else {
                    ActiveDrawer::Ingest
                };
                cx.notify();
            }))
            .on_action(cx.listener(|app, _: &menu_actions::ToggleExport, _, cx| {
                app.active_drawer = if app.active_drawer == ActiveDrawer::Export {
                    ActiveDrawer::None
                } else {
                    ActiveDrawer::Export
                };
                cx.notify();
            }))
            .on_action(cx.listener(|app, _: &menu_actions::QuickExport, window, cx| {
                app.export_selected_photo(window, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::ToggleUpload, _, cx| {
                app.active_drawer = if app.active_drawer == ActiveDrawer::Upload {
                    ActiveDrawer::None
                } else {
                    ActiveDrawer::Upload
                };
                cx.notify();
            }))
            .on_action(cx.listener(|app, _: &menu_actions::ToggleRename, _, cx| {
                app.active_drawer = if app.active_drawer == ActiveDrawer::Rename {
                    ActiveDrawer::None
                } else {
                    ActiveDrawer::Rename
                };
                cx.notify();
            }))
            .on_action(cx.listener(|app, _: &menu_actions::MoveToTrash, window, cx| {
                app.trash_selection(window, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::Undo, window, cx| {
                if app.mode == ViewMode::Edit {
                    app.undo_edit(window, cx);
                } else {
                    app.undo_trash(window, cx);
                }
            }))
            .on_action(cx.listener(|app, _: &menu_actions::Redo, window, cx| {
                if app.mode == ViewMode::Edit {
                    app.redo_edit(window, cx);
                }
            }))
            .on_action(cx.listener(|app, _: &menu_actions::SelectAll, window, cx| {
                app.select_all_visible(window, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::DeselectOthers, window, cx| {
                app.deselect_others(window, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::CopyMetadata, _, cx| {
                app.copied_metadata = Some(app.form.to_snapshot_metadata());
                app.status_message = "Copied IPTC metadata".to_string();
                cx.notify();
            }))
            .on_action(cx.listener(|app, _: &menu_actions::PasteMetadata, _, cx| {
                if let Some(m) = app.copied_metadata.clone() {
                    app.form.load_from(&m);
                    app.form.dirty = true;
                    app.apply_form_to_selection(false, cx);
                }
            }))
            .on_action(cx.listener(|app, _: &menu_actions::CopyEdits, _, cx| {
                app.copy_edits_from_selection(cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::PasteEdits, window, cx| {
                app.paste_edits_to_selection(window, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::CopyImagePaths, _, cx| {
                app.copy_selected_image_paths(false, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::AutoTone, window, cx| {
                if app.mode == ViewMode::Edit {
                    app.apply_auto_tone(window, cx);
                }
            }))
            .on_action(cx.listener(|app, _: &menu_actions::ResetEdits, window, cx| {
                if app.mode == ViewMode::Edit && app.editing_path.is_some() {
                    app.update_current_edits(|s| *s = EditSettings::default(), true, window, cx);
                    app.status_message = "Reset edits to default".to_string();
                }
            }))
            .on_action(cx.listener(|app, _: &menu_actions::ViewBrowser, _, cx| {
                if app.mode == ViewMode::Edit {
                    app.persist_current_edits_to_xmp();
                }
                app.mode = ViewMode::Browser;
                app.reset_zoom_pan();
                cx.notify();
            }))
            .on_action(cx.listener(|app, _: &menu_actions::ViewLoupe, window, cx| {
                if let Some(idx) = app
                    .primary_index
                    .or_else(|| app.visible_indices().first().copied())
                {
                    app.open_in_loupe(idx, window, cx);
                }
            }))
            .on_action(cx.listener(|app, _: &menu_actions::ViewCompare, window, cx| {
                app.open_in_compare(window, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::ViewEdit, window, cx| {
                if let Some(idx) = app
                    .primary_index
                    .or_else(|| app.visible_indices().first().copied())
                {
                    app.reset_zoom_pan();
                    app.open_in_editor(idx, window, cx);
                }
            }))
            .on_action(cx.listener(|app, _: &menu_actions::ToggleSidebar, _, cx| {
                app.show_sidebar = !app.show_sidebar;
                cx.notify();
            }))
            .on_action(cx.listener(|app, _: &menu_actions::ToggleInspector, _, cx| {
                app.show_inspector = !app.show_inspector;
                cx.notify();
            }))
            .on_action(cx.listener(|app, _: &menu_actions::ToggleFaceBar, _, cx| {
                app.show_face_bar = !app.show_face_bar;
                cx.notify();
            }))
            .on_action(cx.listener(|app, _: &menu_actions::SortBySimilarity, window, cx| {
                app.activate_similarity_sort(window, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::ClearFilters, _, cx| {
                app.clear_all_filters(cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::Rate0, window, cx| {
                app.set_rating_for_selection(0, window, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::Rate1, window, cx| {
                app.set_rating_for_selection(1, window, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::Rate2, window, cx| {
                app.set_rating_for_selection(2, window, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::Rate3, window, cx| {
                app.set_rating_for_selection(3, window, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::Rate4, window, cx| {
                app.set_rating_for_selection(4, window, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::Rate5, window, cx| {
                app.set_rating_for_selection(5, window, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::LabelNone, window, cx| {
                app.set_color_for_selection(ColorLabel::None, window, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::LabelRed, window, cx| {
                app.set_color_for_selection(ColorLabel::Red, window, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::LabelOrange, window, cx| {
                app.set_color_for_selection(ColorLabel::Orange, window, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::LabelYellow, window, cx| {
                app.set_color_for_selection(ColorLabel::Yellow, window, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::LabelGreen, window, cx| {
                app.set_color_for_selection(ColorLabel::Green, window, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::LabelCyan, window, cx| {
                app.set_color_for_selection(ColorLabel::Cyan, window, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::LabelBlue, window, cx| {
                app.set_color_for_selection(ColorLabel::Blue, window, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::LabelPurple, window, cx| {
                app.set_color_for_selection(ColorLabel::Purple, window, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::LabelPink, window, cx| {
                app.set_color_for_selection(ColorLabel::Pink, window, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::LabelGray, window, cx| {
                app.set_color_for_selection(ColorLabel::Gray, window, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::ToggleAutoAdvance, _, cx| {
                app.auto_advance = !app.auto_advance;
                cx.notify();
            }))
            .on_action(cx.listener(|app, _: &menu_actions::SaveMetadata, _, cx| {
                if app.mode == ViewMode::Edit {
                    app.persist_current_edits_to_xmp();
                    app.status_message = "Saved edits to photo's XMP".to_string();
                    cx.notify();
                } else {
                    app.apply_form_to_selection(false, cx);
                }
            }))
            .on_action(
                cx.listener(|app, _: &menu_actions::SaveAndExpandMetadata, _, cx| {
                    app.apply_form_to_selection(true, cx);
                }),
            )
            .on_action(cx.listener(|app, _: &menu_actions::ToggleVariables, _, cx| {
                app.active_drawer = if app.active_drawer == ActiveDrawer::Variables {
                    ActiveDrawer::None
                } else {
                    ActiveDrawer::Variables
                };
                cx.notify();
            }))
            .on_action(cx.listener(|app, _: &menu_actions::ToggleTemplates, _, cx| {
                app.active_drawer = if app.active_drawer == ActiveDrawer::Templates {
                    ActiveDrawer::None
                } else {
                    ActiveDrawer::Templates
                };
                cx.notify();
            }))
            .on_action(cx.listener(|app, _: &menu_actions::ToggleKeywords, _, cx| {
                app.active_drawer = if app.active_drawer == ActiveDrawer::Keywords {
                    ActiveDrawer::None
                } else {
                    ActiveDrawer::Keywords
                };
                cx.notify();
            }))
            .on_action(cx.listener(|app, _: &menu_actions::ScanFaces, window, cx| {
                app.show_face_bar = true;
                app.scan_faces_in_folder(window, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::ApplyFaces, _, cx| {
                app.apply_named_faces_to_metadata(cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::ShowShortcuts, _, cx| {
                app.show_shortcuts_help = !app.show_shortcuts_help;
                cx.notify();
            }))
            .on_action(cx.listener(|_, _: &menu_actions::MinimizeWindow, window, _| {
                window.minimize_window();
            }))
            .on_action(cx.listener(|_, _: &menu_actions::ZoomWindow, window, _| {
                window.zoom_window();
            }))
            .on_key_down(cx.listener(|app, ev, window, cx| {
                app.handle_key_down(ev, window, cx);
            }))
            .on_mouse_move(cx.listener(|app, ev: &MouseMoveEvent, window, cx| {
                app.update_edit_cursor_local(ev.position, cx);
                if app.color_filter_drag.is_some() {
                    if ev.dragging() {
                        app.handle_color_filter_drag_move(ev.position.x, cx);
                    } else {
                        app.color_filter_drag = None;
                    }
                } else if app.star_filter_drag.is_some() {
                    if ev.dragging() {
                        app.handle_star_filter_drag_move(ev.position.x, cx);
                    } else {
                        app.star_filter_drag = None;
                    }
                } else if app.thumb_slider_dragging {
                    if ev.dragging() {
                        app.apply_thumb_slider_pointer(ev.position.x, cx);
                    } else {
                        app.thumb_slider_dragging = false;
                    }
                } else if let Some(pt_idx) = app.tone_curve_drag {
                    if ev.dragging() {
                        let val =
                            tone_curve_y_from_pointer(app.tone_curve_bounds.get(), ev.position.y);
                        app.update_current_edits(
                            |s| s.tone_curve[pt_idx] = val,
                            false,
                            window,
                            cx,
                        );
                    } else {
                        app.tone_curve_drag = None;
                        if let Some(prev) = app.drag_start_edits.take()
                            && let Some(path) = app.editing_path.clone()
                        {
                            app.push_edit_undo(&path, prev);
                            app.invalidate_preview_cache(&path, window);
                        }
                        app.persist_current_edits_to_xmp();
                    }
                } else if let Some(drag) = app.active_drag.clone() {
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
                } else if app.layer_canvas_dragging {
                    if ev.dragging() {
                        let mx: f32 = ev.position.x.into();
                        let my: f32 = ev.position.y.into();
                        if let Some(pt) = app.map_edit_viewport_point(mx, my) {
                            let kind = app.selected_layer_id.and_then(|lid| {
                                app.current_edits()
                                    .layers
                                    .iter()
                                    .find(|l| l.id == lid)
                                    .map(|l| l.kind)
                            });
                            match kind {
                                Some(MaskKind::Brush) => {
                                    app.paint_brush_stroke_to(pt, window, cx);
                                }
                                Some(_) => {
                                    if let Some(start) = app.layer_drag_start {
                                        app.update_shape_layer_drag(start, pt, window, cx);
                                    }
                                }
                                None => {}
                            }
                        }
                    } else {
                        app.layer_canvas_dragging = false;
                        app.layer_drag_start = None;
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
                    app.color_filter_drag = None;
                    app.star_filter_drag = None;
                    if app.thumb_slider_dragging {
                        app.thumb_slider_dragging = false;
                        app.save_workspace_settings();
                    }
                    app.pan_drag_start = None;
                    if app.layer_canvas_dragging {
                        app.layer_canvas_dragging = false;
                        app.layer_drag_start = None;
                        if let Some(prev) = app.drag_start_edits.take()
                            && let Some(path) = app.editing_path.clone()
                        {
                            app.push_edit_undo(&path, prev);
                            app.invalidate_preview_cache(&path, window);
                        }
                        app.persist_current_edits_to_xmp();
                        app.reprocess_preview(window, cx);
                    }
                    if app.redact_drag_start.is_some() {
                        app.commit_redact_drag(window, cx);
                    }
                    if app.tone_curve_drag.take().is_some() {
                        if let Some(prev) = app.drag_start_edits.take()
                            && let Some(path) = app.editing_path.clone()
                        {
                            app.push_edit_undo(&path, prev);
                            app.invalidate_preview_cache(&path, window);
                        }
                        app.persist_current_edits_to_xmp();
                        cx.notify();
                    }
                    if app.active_drag.take().is_some() {
                        if let Some(prev) = app.drag_start_edits.take()
                            && let Some(path) = app.editing_path.clone()
                        {
                            app.push_edit_undo(&path, prev);
                            app.invalidate_preview_cache(&path, window);
                        }
                        app.persist_current_edits_to_xmp();
                        cx.notify();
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
            .when(self.mode != ViewMode::Browser || self.photos.is_empty(), |col| {
                col.child(self.render_status_bar())
            })
            .children(self.render_toolbar_popover(cx))
            .children(self.render_context_menu(cx))
            .children(self.render_shortcuts_modal(cx))
    }
}

#[cfg(test)]
mod toolbar_drag_tests {
    use super::*;
    use gpui::{point, size};

    #[test]
    fn color_slot_and_star_scrub_hit_testing() {
        let color_bounds = Bounds::new(point(px(100.0), px(10.0)), size(px(155.0), px(26.0)));
        assert_eq!(color_slot_from_x(color_bounds, px(102.0), 10), Some(0));
        assert_eq!(color_slot_from_x(color_bounds, px(120.0), 10), Some(1));
        assert_eq!(color_slot_from_x(color_bounds, px(250.0), 10), Some(9));
        assert_eq!(color_slot_from_x(color_bounds, px(50.0), 10), Some(0));
        assert_eq!(color_slot_from_x(color_bounds, px(400.0), 10), Some(9));

        let star_bounds = Bounds::new(point(px(300.0), px(10.0)), size(px(77.5), px(26.0)));
        assert_eq!(star_from_x(star_bounds, px(295.0)), 0);
        assert_eq!(star_from_x(star_bounds, px(305.0)), 1);
        assert_eq!(star_from_x(star_bounds, px(338.0)), 3);
        assert_eq!(star_from_x(star_bounds, px(375.0)), 5);
        assert_eq!(star_from_x(star_bounds, px(420.0)), 5);
    }

    #[test]
    fn tone_curve_hit_and_vertical_mapping() {
        let bounds = Bounds::new(point(px(20.0), px(40.0)), size(px(200.0), px(120.0)));
        assert_eq!(tone_curve_hit(bounds, point(px(20.0), px(160.0))), (0, 0.0));
        assert_eq!(tone_curve_hit(bounds, point(px(120.0), px(100.0))), (2, 0.5));
        assert_eq!(tone_curve_hit(bounds, point(px(220.0), px(40.0))), (4, 1.0));
        assert_eq!(tone_curve_y_from_pointer(bounds, px(10.0)), 1.0);
        assert_eq!(tone_curve_y_from_pointer(bounds, px(220.0)), 0.0);
    }
}
