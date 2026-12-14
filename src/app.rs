use crate::decoder::{
    DecodedWorking, PhotoDecoder, PhotoEntry, RawlerDecoder, SystemLocation, bgra8_to_render_image,
    ensure_demo_folder, list_subdirectories, list_system_locations, scan_directory,
};
use crate::edits::{
    BrushDab, CropPreset, CropRect, CurveChannel, DEFAULT_TONE_CURVE, EditSettings,
    HSL_CHANNEL_HEX, HSL_CHANNEL_NAMES, HdrStats, MaskKind, MaskLayer, ScopeMode, ScopeScale,
    SelectiveEditMask, WhiteBalancePreset, apply_post_layers_bgra, compute_wb_from_neutral_rgb,
    eval_tone_curve, render_hdr_scope_bgra8, render_scope_bgra8,
};
use crate::export::{
    ExportFormat, ExportMetadataPolicy, ExportPreset, RESIZE_OPTIONS, WatermarkPosition,
    check_required_fields, export_single_photo, load_export_presets, resize_label,
    resolve_export_filename, save_export_presets,
};
use crate::faces::{FaceDatabase, crop_face_avatar, detect_faces_in_image};
use crate::ingest::{
    IngestConfig, IngestMode, resolve_ingest_dest_dir_with_sample, run_ingest_batch,
    scan_ingest_sources,
};
use crate::menu_actions;
use crate::metadata::{
    ColorLabel, DigitalSourceType, MetadataBundle, PhotoMetadata, TechnicalMeta, read_metadata,
    write_metadata,
};
use crate::rename::{
    RenameCase, RenamePlanItem, RenameRecipe, build_rename_plan, execute_rename_plan,
    load_rename_recipes, path_file_name, save_rename_recipes,
};
use crate::shortcuts::{
    SHORTCUT_GROUPS, ShortcutAction, ShortcutContext, ShortcutModifiers, resolve_shortcut,
};
use crate::similarity::VisualFingerprint;
use crate::templates::{
    IPTC_MEDIA_TOPICS, KeywordCategory, MetadataTemplate, VARIABLE_CATALOG, VariableContext,
    WorkspaceSettings, export_templates_to_path, import_templates_from_path, load_custom_variables,
    load_favorites, load_keyword_tree, load_templates, load_workspace_settings,
    resolve_metadata_in_place, resolve_variables, save_custom_variables, save_favorites,
    save_keyword_tree, save_templates, save_workspace_settings, toggle_media_topic,
    toggle_structured_keyword,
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
    RenderImage, ScrollDelta, ScrollEvent, ScrollHandle, SharedString, StatefulInteractiveElement,
    Styled, StyledImage, Window, WindowControlArea, canvas, div, img, point, px, relative, rgb,
    rgba,
};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::sync::mpsc::{self, Sender};
use std::time::Instant;

struct MetadataWriteJob {
    path: PathBuf,
    metadata: PhotoMetadata,
    edits: Option<EditSettings>,
}

fn spawn_metadata_writer_thread(
    last_error: Arc<Mutex<Option<String>>>,
) -> Sender<MetadataWriteJob> {
    let (tx, rx) = mpsc::channel::<MetadataWriteJob>();
    std::thread::Builder::new()
        .name("apa-meta-writer".to_string())
        .spawn(move || {
            while let Ok(first) = rx.recv() {
                // Coalesce rapid back-to-back writes to the same path (e.g. fast slider/rating bursts)
                let mut latest_by_path: HashMap<PathBuf, MetadataWriteJob> = HashMap::new();
                let mut order: Vec<PathBuf> = Vec::new();
                order.push(first.path.clone());
                latest_by_path.insert(first.path.clone(), first);
                while let Ok(next) = rx.try_recv() {
                    if !latest_by_path.contains_key(&next.path) {
                        order.push(next.path.clone());
                    }
                    latest_by_path.insert(next.path.clone(), next);
                }
                let mut batch_err: Option<String> = None;
                for path in order {
                    if let Some(job) = latest_by_path.remove(&path) {
                        if let Err(err) =
                            write_metadata(&job.path, &job.metadata, job.edits.as_ref())
                        {
                            let fname = job
                                .path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("photo");
                            let msg = format!("Metadata write failed ({fname}): {err}");
                            eprintln!("[apa-meta-writer] {msg}");
                            batch_err = Some(msg);
                        }
                    }
                }
                if let Some(msg) = batch_err
                    && let Ok(mut guard) = last_error.lock()
                {
                    *guard = Some(msg);
                }
            }
        })
        .expect("spawn metadata writer thread");
    tx
}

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
    Caption,
    Edit,
}

impl ViewMode {
    fn shortcut_context(self) -> ShortcutContext {
        match self {
            Self::Browser => ShortcutContext::Browser,
            Self::Loupe => ShortcutContext::Loupe,
            Self::Compare => ShortcutContext::Compare,
            Self::Caption => ShortcutContext::Caption,
            Self::Edit => ShortcutContext::Edit,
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
    fn next(self) -> Self {
        match self {
            Self::AtLeast => Self::Exact,
            Self::Exact => Self::Unrated,
            Self::Unrated => Self::AtLeast,
        }
    }

    fn badge(self) -> &'static str {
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
    UploadedOnly,
    RejectedOnly,
}

impl QuickFilter {
    const ALL: [QuickFilter; 8] = [
        Self::All,
        Self::RawOnly,
        Self::EditedOnly,
        Self::HasMetadata,
        Self::MissingCaption,
        Self::HasFaces,
        Self::UploadedOnly,
        Self::RejectedOnly,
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
            Self::RejectedOnly => "Rejected Flagged",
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
    DigitalImageGuid,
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
    NewVersionName,
    SliderNumeric(SliderParam),
}

impl InputFieldId {
    fn display_label(self) -> &'static str {
        match self {
            Self::Headline => "Headline",
            Self::Title => "Title (Object Name)",
            Self::Description => "Description / Caption",
            Self::ExtendedDescription => "Extended Description (Alt)",
            Self::DateCreated => "Date Created",
            Self::Urgency => "Urgency (1-8)",
            Self::AddKeyword => "Add Keyword",
            Self::AddPerson => "Add Person",
            Self::Copyright => "Copyright",
            Self::Creator => "Creator",
            Self::RightsUsageTerms => "Usage Terms",
            Self::WebStatement => "Web Statement of Rights",
            Self::Credit => "Credit",
            Self::Source => "Source",
            Self::Event => "Event",
            Self::Instructions => "Instructions",
            Self::JobId => "Job ID",
            Self::CaptionWriter => "Caption Writer",
            Self::CreatorJobTitle => "Creator Job Title",
            Self::OrganisationInImage => "Organisation Shown",
            Self::DigitalImageGuid => "Digital Image GUID",
            Self::ImageSupplierImageId => "Supplier Image ID",
            Self::LocCreatedCity => "City",
            Self::LocCreatedSublocation => "Sublocation",
            Self::LocCreatedState => "State",
            Self::LocCreatedCountry => "Country",
            Self::LocCreatedCountryCode => "Country Code",
            Self::LocShownCity => "Shown City",
            Self::LocShownSublocation => "Shown Sublocation",
            Self::LocShownCountry => "Shown Country",
            Self::RenamePattern => "Rename Pattern",
            Self::ExportFilenamePattern => "Export Filename",
            Self::ExportWatermarkText => "Watermark Text",
            Self::IngestSubfolder => "Ingest Subfolder",
            Self::IngestRenamePattern => "Ingest Filename",
            _ => "Active Field",
        }
    }

    fn supports_variables(self) -> bool {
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
                | Self::RenamePattern
                | Self::ExportFilenamePattern
                | Self::ExportWatermarkText
                | Self::IngestSubfolder
                | Self::IngestRenamePattern
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CropDragKind {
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
    Sharpness,
    Clarity,
    Dehaze,
    // Geometry & Film / Color Grading
    Straighten,
    VignetteAmount,
    VignetteMidpoint,
    VignetteFeather,
    GrainAmount,
    GrainSize,
    Halation,
    Bloom,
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
    BrushSize,
    BrushHardness,
    BrushFlow,
    AnonBlurRadius,
    AnonMosaicSize,
}

impl SliderParam {
    fn all_params() -> Vec<SliderParam> {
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
            Self::Sharpness,
            Self::Clarity,
            Self::Dehaze,
            Self::Straighten,
            Self::VignetteAmount,
            Self::VignetteMidpoint,
            Self::VignetteFeather,
            Self::GrainAmount,
            Self::GrainSize,
            Self::Halation,
            Self::Bloom,
            Self::SplitShadowHue,
            Self::SplitShadowSat,
            Self::SplitHighlightHue,
            Self::SplitHighlightSat,
            Self::SplitBalance,
            Self::HdrHeadroom,
            Self::LayerOpacity,
            Self::LayerFeather,
            Self::BrushSize,
            Self::BrushHardness,
            Self::BrushFlow,
            Self::AnonBlurRadius,
            Self::AnonMosaicSize,
        ];
        for i in 0..8 {
            out.push(Self::HslHue(i));
            out.push(Self::HslSat(i));
            out.push(Self::HslLum(i));
        }
        out
    }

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
            Self::Straighten => "Straighten",
            Self::VignetteAmount => "Vignette",
            Self::VignetteMidpoint => "Midpoint",
            Self::VignetteFeather => "Feather",
            Self::GrainAmount => "Film Grain",
            Self::GrainSize => "Grain Size",
            Self::Halation => "Halation",
            Self::Bloom => "Bloom",
            Self::SplitShadowHue => "Shadow Hue",
            Self::SplitShadowSat => "Shadow Sat",
            Self::SplitHighlightHue => "Highlight Hue",
            Self::SplitHighlightSat => "Highlight Sat",
            Self::SplitBalance => "Balance",
            Self::HdrHeadroom => "HDR Headroom",
            Self::HslHue(_) => "Hue",
            Self::HslSat(_) => "Saturation",
            Self::HslLum(_) => "Luminance",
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
            Self::HdrHeadroom => (0.5, 4.0),
            Self::Straighten => (-45.0, 45.0),
            Self::SplitShadowHue | Self::SplitHighlightHue => (0.0, 360.0),
            Self::Sharpness
            | Self::VignetteMidpoint
            | Self::VignetteFeather
            | Self::GrainAmount
            | Self::GrainSize
            | Self::Halation
            | Self::Bloom
            | Self::SplitShadowSat
            | Self::SplitHighlightSat => (0.0, 100.0),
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
            Self::VignetteMidpoint | Self::VignetteFeather => 50.0,
            Self::GrainSize => 25.0,
            Self::SplitShadowHue => 220.0,
            Self::SplitHighlightHue => 40.0,
            Self::HdrHeadroom => 2.0,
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
            Self::Straighten => s.straighten_degrees,
            Self::VignetteAmount => s.vignette_amount,
            Self::VignetteMidpoint => s.vignette_midpoint,
            Self::VignetteFeather => s.vignette_feather,
            Self::GrainAmount => s.grain_amount,
            Self::GrainSize => s.grain_size,
            Self::Halation => s.halation,
            Self::Bloom => s.bloom,
            Self::SplitShadowHue => s.split_shadow_hue,
            Self::SplitShadowSat => s.split_shadow_sat,
            Self::SplitHighlightHue => s.split_highlight_hue,
            Self::SplitHighlightSat => s.split_highlight_sat,
            Self::SplitBalance => s.split_balance,
            Self::HdrHeadroom => s.hdr_headroom_stops,
            Self::HslHue(i) => s.hsl.get(i).map(|h| h.hue).unwrap_or(0.0),
            Self::HslSat(i) => s.hsl.get(i).map(|h| h.saturation).unwrap_or(0.0),
            Self::HslLum(i) => s.hsl.get(i).map(|h| h.luminance).unwrap_or(0.0),
            _ => self.default_value(),
        }
    }

    fn set(self, s: &mut EditSettings, value: f32) {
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
            Self::Sharpness => s.sharpness = rounded,
            Self::Clarity => s.clarity = rounded,
            Self::Dehaze => s.dehaze = rounded,
            Self::Straighten => s.straighten_degrees = rounded,
            Self::VignetteAmount => s.vignette_amount = rounded,
            Self::VignetteMidpoint => s.vignette_midpoint = rounded,
            Self::VignetteFeather => s.vignette_feather = rounded,
            Self::GrainAmount => s.grain_amount = rounded,
            Self::GrainSize => s.grain_size = rounded,
            Self::Halation => s.halation = rounded,
            Self::Bloom => s.bloom = rounded,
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
            Self::Clarity => l.clarity,
            Self::Dehaze => l.dehaze,
            Self::Sharpness => l.sharpness,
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
            Self::Clarity => l.clarity = rounded,
            Self::Dehaze => l.dehaze = rounded,
            Self::Sharpness => l.sharpness = rounded,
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
            Self::Straighten => format!("{value:+.1}°"),
            Self::HdrHeadroom => {
                let nits = (203.0 * 2.0f32.powf(value.clamp(0.5, 4.0))).round() as u32;
                format!("+{value:.1} EV ({nits})")
            }
            Self::SplitShadowHue | Self::SplitHighlightHue => format!("{}°", value.round() as i32),
            Self::LayerOpacity
            | Self::LayerFeather
            | Self::BrushSize
            | Self::BrushHardness
            | Self::BrushFlow => format!("{}%", value.round() as i32),
            Self::AnonBlurRadius
            | Self::AnonMosaicSize
            | Self::Sharpness
            | Self::VignetteMidpoint
            | Self::VignetteFeather
            | Self::GrainAmount
            | Self::GrainSize
            | Self::Halation
            | Self::Bloom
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

    fn track_tint(self) -> Option<(u32, u32)> {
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

/// Editable form state in the right Metadata Inspector & Caption Workspace (single or safe multi-select batch editing).
struct MetadataForm {
    headline: TextFieldBuffer,
    title: TextFieldBuffer,
    description: TextFieldBuffer,
    extended_description: TextFieldBuffer,
    date_created: TextFieldBuffer,
    urgency: TextFieldBuffer,
    add_keyword: TextFieldBuffer,
    add_person: TextFieldBuffer,
    keywords: Vec<String>,
    person_shown: Vec<String>,
    copyright: TextFieldBuffer,
    creator: TextFieldBuffer,
    rights_usage_terms: TextFieldBuffer,
    web_statement: TextFieldBuffer,
    credit: TextFieldBuffer,
    source: TextFieldBuffer,
    event: TextFieldBuffer,
    instructions: TextFieldBuffer,
    job_id: TextFieldBuffer,
    caption_writer: TextFieldBuffer,
    creator_job_title: TextFieldBuffer,
    organisation_in_image: TextFieldBuffer,
    digital_image_guid: TextFieldBuffer,
    image_supplier_image_id: TextFieldBuffer,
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
    // Safe multi-selection tracking: prevents overwriting untouched fields across batch selections!
    is_multi: bool,
    mixed: HashSet<InputFieldId>,
    touched: HashSet<InputFieldId>,
    touched_digital_source: bool,
    added_keywords: Vec<String>,
    removed_keywords: Vec<String>,
    added_persons: Vec<String>,
    removed_persons: Vec<String>,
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
            rights_usage_terms: TextFieldBuffer::single_line(""),
            web_statement: TextFieldBuffer::single_line(""),
            credit: TextFieldBuffer::single_line(""),
            source: TextFieldBuffer::single_line(""),
            event: TextFieldBuffer::single_line(""),
            instructions: TextFieldBuffer::single_line(""),
            job_id: TextFieldBuffer::single_line(""),
            caption_writer: TextFieldBuffer::single_line(""),
            creator_job_title: TextFieldBuffer::single_line(""),
            organisation_in_image: TextFieldBuffer::single_line(""),
            digital_image_guid: TextFieldBuffer::single_line(""),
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
        }
    }
}

impl MetadataForm {
    fn reset_batch_tracking(&mut self) {
        self.mixed.clear();
        self.touched.clear();
        self.touched_digital_source = false;
        self.added_keywords.clear();
        self.removed_keywords.clear();
        self.added_persons.clear();
        self.removed_persons.clear();
        self.dirty = false;
    }

    fn mark_touched(&mut self, field: InputFieldId) {
        self.touched.insert(field);
        self.mixed.remove(&field);
        self.dirty = true;
    }

    fn add_keyword_in_form(&mut self, kw: &str) -> bool {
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

    fn remove_keyword_in_form(&mut self, kw: &str) {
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

    fn add_person_in_form(&mut self, name: &str) -> bool {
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

    fn remove_person_in_form(&mut self, name: &str) {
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
    fn commit_pending_chip_inputs(&mut self) {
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

    fn load_from(&mut self, meta: &PhotoMetadata) {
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
        self.digital_image_guid
            .set_value(meta.digital_image_guid.clone());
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
    fn load_from_selection(&mut self, metas: &[PhotoMetadata]) {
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
        load_field(
            InputFieldId::DigitalImageGuid,
            &mut self.digital_image_guid,
            |m| m.digital_image_guid.clone(),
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
    }

    fn write_into(&self, target: &mut PhotoMetadata, batch_mode: bool) {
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
        if should_write(InputFieldId::DigitalImageGuid) {
            target.digital_image_guid = self.digital_image_guid.value.clone();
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
    meta_writer_tx: Sender<MetadataWriteJob>,
    meta_write_error: Arc<Mutex<Option<String>>>,

    // Layout & navigation
    mode: ViewMode,
    show_sidebar: bool,
    show_inspector: bool,
    show_face_bar: bool,
    show_loupe_hud: bool,
    show_face_boxes: bool,
    show_shortcuts_help: bool,
    show_raw_metadata_modal: bool,
    show_sidebar_scopes: bool,
    auto_advance: bool,
    pair_raw_jpeg: bool,
    auto_save_metadata: bool,
    browser_scroll_handle: ScrollHandle,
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
    star_filter_mode: StarFilterMode,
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
    expand_editorial_extra: bool,
    expand_contact: bool,
    expand_loc_created: bool,
    expand_loc_shown: bool,

    // Variables & Templates
    custom_vars: BTreeMap<String, String>,
    new_var_key: TextFieldBuffer,
    new_var_value: TextFieldBuffer,
    templates: Vec<MetadataTemplate>,
    new_template_name: TextFieldBuffer,
    editing_template_index: Option<usize>,

    // Structured Keyword Tree & Offline IPTC Media Topics
    keyword_tree: Vec<KeywordCategory>,
    include_parent_keyword: bool,
    keywords_show_media_topics: bool,
    keyword_filter_buf: TextFieldBuffer,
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
    cached_rename_plan: Vec<RenamePlanItem>,
    rename_plan_dirty: bool,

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
    manual_face_draw_mode: bool,
    manual_face_drag_start: Option<(f32, f32)>,
    manual_face_drag_curr: Option<(f32, f32)>,
    merge_source_cluster: Option<u64>,

    // Scopes (Waveform / Parade / Vectorscope / Histogram) & HDR Telemetry
    scope_mode: ScopeMode,
    scope_scale: ScopeScale,
    scope_image: Option<Arc<RenderImage>>,
    hdr_stats: HdrStats,
    hdr_visualize_headroom: bool,

    // Active editor state
    edit_load_gen: u64,
    editing_path: Option<PathBuf>,
    working: Option<DecodedWorking>,
    edit_base_cache: Option<EditBaseCache>,
    is_developing_raw: bool,
    rendered_preview: Option<Arc<RenderImage>>,
    last_edit_ms: f32,
    show_before: bool,
    show_before_split: bool,
    before_split_x: f32,
    show_clipping_overlay: bool,
    wb_eyedropper_active: bool,

    // Develop panel sections, HSL, Curves, Versions, Interactive Crop & Selective Copy/Paste
    active_curve_channel: CurveChannel,
    active_hsl_channel: usize,
    show_hsl_panel: bool,
    show_film_panel: bool,
    show_split_tone_panel: bool,
    show_versions_panel: bool,
    new_version_name_buf: TextFieldBuffer,
    selective_edit_mask: SelectiveEditMask,
    show_selective_paste_panel: bool,
    crop_drag_kind: Option<CropDragKind>,
    crop_drag_start: Option<(f32, f32, CropRect)>,
    slider_numeric_buf: TextFieldBuffer,
    slider_numeric_param: Option<SliderParam>,

    // Non-destructive Local Mask Layers state (Edit mode)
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
        for param in SliderParam::all_params() {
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

        let meta_write_error: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let mut app = Self {
            focus_handle,
            decoder: Arc::new(RawlerDecoder::new()),
            meta_writer_tx: spawn_metadata_writer_thread(Arc::clone(&meta_write_error)),
            meta_write_error,
            mode: ViewMode::Browser,
            show_sidebar: ws.show_sidebar,
            show_inspector: ws.show_inspector,
            show_face_bar: ws.show_face_bar,
            show_loupe_hud: true,
            show_face_boxes: false,
            show_shortcuts_help: false,
            show_raw_metadata_modal: false,
            show_sidebar_scopes: ws.show_sidebar_scopes,
            auto_advance: ws.auto_advance,
            pair_raw_jpeg: ws.pair_raw_jpeg,
            auto_save_metadata: ws.auto_save_metadata,
            browser_scroll_handle: ScrollHandle::new(),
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
            star_filter_mode: StarFilterMode::AtLeast,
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
            expand_editorial_extra: false,
            expand_contact: false,
            expand_loc_created: false,
            expand_loc_shown: false,
            custom_vars: load_custom_variables(),
            new_var_key: TextFieldBuffer::single_line(""),
            new_var_value: TextFieldBuffer::single_line(""),
            templates: load_templates(),
            new_template_name: TextFieldBuffer::single_line(""),
            editing_template_index: None,
            keyword_tree: load_keyword_tree(),
            include_parent_keyword: true,
            keywords_show_media_topics: false,
            keyword_filter_buf: TextFieldBuffer::single_line(""),
            new_kw_cat: TextFieldBuffer::single_line(""),
            new_kw_tag: TextFieldBuffer::single_line(""),
            rename_pattern_buf: TextFieldBuffer::single_line(rename_recipe.pattern.clone()),
            rename_find_buf: TextFieldBuffer::single_line(rename_recipe.find.clone()),
            rename_replace_buf: TextFieldBuffer::single_line(rename_recipe.replace.clone()),
            rename_start_seq_buf: TextFieldBuffer::single_line(rename_recipe.start_seq.to_string()),
            rename_recipe_name_buf: TextFieldBuffer::single_line(""),
            cached_rename_plan: Vec::new(),
            rename_plan_dirty: true,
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
            manual_face_draw_mode: false,
            manual_face_drag_start: None,
            manual_face_drag_curr: None,
            merge_source_cluster: None,
            scope_mode: ScopeMode::Waveform,
            scope_scale: ScopeScale::Sdr,
            scope_image: None,
            hdr_stats: HdrStats::default(),
            hdr_visualize_headroom: false,
            edit_load_gen: 0,
            editing_path: None,
            working: None,
            edit_base_cache: None,
            is_developing_raw: false,
            rendered_preview: None,
            last_edit_ms: 0.0,
            show_before: false,
            show_before_split: false,
            before_split_x: 0.5,
            show_clipping_overlay: false,
            wb_eyedropper_active: false,
            active_curve_channel: CurveChannel::Rgb,
            active_hsl_channel: 0,
            show_hsl_panel: false,
            show_film_panel: false,
            show_split_tone_panel: false,
            show_versions_panel: false,
            new_version_name_buf: TextFieldBuffer::single_line(""),
            selective_edit_mask: SelectiveEditMask::default(),
            show_selective_paste_panel: false,
            crop_drag_kind: None,
            crop_drag_start: None,
            slider_numeric_buf: TextFieldBuffer::single_line(""),
            slider_numeric_param: None,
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
            pair_raw_jpeg: self.pair_raw_jpeg,
            auto_save_metadata: self.auto_save_metadata,
            sort_field: self.sort_field.as_key().to_string(),
            sort_ascending: self.sort_ascending,
        });
    }

    /// Queue an asynchronous metadata/XMP write onto the dedicated coalescing background thread
    /// so rating (`0–5`), labeling (`6–9`), and metadata saves have ZERO UI-thread disk latency.
    fn enqueue_metadata_write(&self, path: PathBuf, metadata: PhotoMetadata, edits: Option<EditSettings>) {
        let _ = self.meta_writer_tx.send(MetadataWriteJob {
            path,
            metadata,
            edits,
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
        self.selected_indices.clear();
        self.primary_index = None;
        self.compare_select_index = None;
        self.compare_candidate_index = None;
        self.filter_colors.clear();
        self.filter_min_rating = 0;
        self.star_filter_mode = StarFilterMode::AtLeast;
        self.filter_face_cluster = None;
        self.quick_filter = QuickFilter::All;
        self.search_input.clear();
        self.working = None;
        self.edit_base_cache = None;
        self.editing_path = None;
        self.mode = ViewMode::Browser;
        self.active_input = None;
        self.context_menu = None;
        self.rename_plan_dirty = true;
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

    /// Return all paired JPEG/RAW sibling indices sharing the same `(parent, stem)` when `pair_raw_jpeg` is active.
    fn expand_with_paired_siblings(&self, indices: &[usize]) -> Vec<usize> {
        if !self.pair_raw_jpeg {
            return indices.to_vec();
        }
        let mut stems: HashSet<(PathBuf, String)> = HashSet::new();
        for &i in indices {
            if let Some(e) = self.photos.get(i)
                && let (Some(parent), Some(stem)) = (
                    e.path.parent(),
                    e.path.file_stem().and_then(|s| s.to_str()),
                )
            {
                stems.insert((parent.to_path_buf(), stem.to_ascii_lowercase()));
            }
        }
        let mut out = Vec::with_capacity(indices.len() * 2);
        let mut seen = HashSet::new();
        for &i in indices {
            if seen.insert(i) {
                out.push(i);
            }
        }
        for (i, e) in self.photos.iter().enumerate() {
            if seen.contains(&i) {
                continue;
            }
            if let (Some(parent), Some(stem)) = (
                e.path.parent(),
                e.path.file_stem().and_then(|s| s.to_str()),
            ) && stems.contains(&(parent.to_path_buf(), stem.to_ascii_lowercase()))
            {
                seen.insert(i);
                out.push(i);
            }
        }
        out
    }

    /// True if `idx` is a RAW photo that has a paired JPEG with the same stem in this folder.
    fn is_paired_raw_card(&self, idx: usize) -> bool {
        if !self.pair_raw_jpeg {
            return false;
        }
        let Some(entry) = self.photos.get(idx) else {
            return false;
        };
        if !entry.is_raw {
            return false;
        }
        let Some(parent) = entry.path.parent() else {
            return false;
        };
        let Some(stem) = entry.path.file_stem().and_then(|s| s.to_str()) else {
            return false;
        };
        self.photos.iter().enumerate().any(|(j, other)| {
            j != idx
                && !other.is_raw
                && other.path.parent() == Some(parent)
                && other
                    .path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .map(|s| s.eq_ignore_ascii_case(stem))
                    .unwrap_or(false)
        })
    }

    fn visible_indices(&self) -> Vec<usize> {
        let face_filter_photos: Option<HashSet<String>> = self
            .filter_face_cluster
            .map(|cid| self.face_db.photos_for_cluster(cid));
        let query = self.search_input.value.trim();

        // When RAW+JPEG stacking is active, collect RAW stems so paired JPEGs fold cleanly under the RAW card
        let raw_stems: HashSet<(PathBuf, String)> = if self.pair_raw_jpeg {
            self.photos
                .iter()
                .filter(|e| e.is_raw)
                .filter_map(|e| {
                    Some((
                        e.path.parent()?.to_path_buf(),
                        e.path.file_stem()?.to_str()?.to_ascii_lowercase(),
                    ))
                })
                .collect()
        } else {
            HashSet::new()
        };

        let mut list: Vec<usize> = self
            .photos
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                if self.pair_raw_jpeg
                    && !entry.is_raw
                    && let (Some(parent), Some(stem)) = (
                        entry.path.parent(),
                        entry.path.file_stem().and_then(|s| s.to_str()),
                    )
                    && raw_stems.contains(&(parent.to_path_buf(), stem.to_ascii_lowercase()))
                {
                    return false;
                }
                let meta = self.metadata_map.get(&entry.path);
                if !self.filter_colors.is_empty() {
                    let item_color = meta.map(|m| m.color_label).unwrap_or(ColorLabel::None);
                    if !self.filter_colors.contains(&item_color) {
                        return false;
                    }
                }
                let rating = meta.map(|m| m.rating).unwrap_or(0);
                match self.star_filter_mode {
                    StarFilterMode::AtLeast => {
                        if self.filter_min_rating > 0 && rating < self.filter_min_rating {
                            return false;
                        }
                    }
                    StarFilterMode::Exact => {
                        if self.filter_min_rating > 0 && rating != self.filter_min_rating {
                            return false;
                        }
                    }
                    StarFilterMode::Unrated => {
                        if rating != 0 {
                            return false;
                        }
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
                            .map(|m| m.has_descriptive_content())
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
                    QuickFilter::RejectedOnly => {
                        let rej = meta.map(|m| m.rejected).unwrap_or(false);
                        if !rej {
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

    /// Ensure `selected_indices` and `primary_index` only contain currently visible photos
    /// so filtered-out photos can never be accidentally modified or trashed!
    fn prune_selection_to_visible(&mut self, window: &mut Window) {
        let visible = self.visible_indices();
        let vis_set: HashSet<usize> = visible.iter().copied().collect();
        self.selected_indices.retain(|i| vis_set.contains(i));
        if self
            .primary_index
            .map(|p| !vis_set.contains(&p))
            .unwrap_or(true)
        {
            self.primary_index = self
                .selected_indices
                .iter()
                .next()
                .copied()
                .or_else(|| visible.first().copied());
        }
        if self.selected_indices.is_empty()
            && let Some(p) = self.primary_index
        {
            self.selected_indices.insert(p);
        }
        self.rename_plan_dirty = true;
        self.sync_form_from_selection();
        self.refresh_scope_from_selection(window);
    }

    /// Scroll the Browser grid container to keep `primary_index` comfortably in view on keyboard navigation.
    fn scroll_selected_into_view(&self) {
        if self.mode != ViewMode::Browser {
            return;
        }
        let Some(primary) = self.primary_index else {
            return;
        };
        let visible = self.visible_indices();
        let Some(pos) = visible.iter().position(|&v| v == primary) else {
            return;
        };
        let cols = self.grid_columns().max(1);
        let row = pos / cols;
        let row_h = self.thumb_height() + if self.show_filename { 64.0 } else { 42.0 } + 14.0;
        let target_top = row as f32 * row_h;
        let target_bot = target_top + row_h;
        let viewport_h: f32 = self.browser_scroll_handle.bounds().size.height.into();
        if viewport_h <= 10.0 {
            return;
        }
        let cur_offset = self.browser_scroll_handle.offset();
        let cur_scroll_y = -f32::from(cur_offset.y);
        if target_top < cur_scroll_y {
            self.browser_scroll_handle
                .set_offset(point(px(0.0), px(-target_top.max(0.0))));
        } else if target_bot > cur_scroll_y + viewport_h {
            let new_y = (target_bot - viewport_h + 16.0).max(0.0);
            self.browser_scroll_handle
                .set_offset(point(px(0.0), px(-new_y)));
        }
    }

    /// Auto-save dirty metadata before navigating away if `auto_save_metadata` is enabled.
    fn maybe_auto_save_dirty_form(&mut self, cx: &mut Context<Self>) {
        if self.auto_save_metadata && self.form.dirty && !self.selected_indices.is_empty() {
            self.apply_form_to_selection(false, cx);
        }
    }

    fn select_photo(
        &mut self,
        idx: usize,
        cmd_toggle: bool,
        shift_range: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !cmd_toggle && !shift_range && self.primary_index != Some(idx) {
            self.maybe_auto_save_dirty_form(cx);
        }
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

        self.rename_plan_dirty = true;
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
            || self.star_filter_mode == StarFilterMode::Unrated
            || self.filter_face_cluster.is_some()
            || self.quick_filter != QuickFilter::All
            || !self.search_input.value.trim().is_empty()
    }

    fn clear_all_filters(&mut self, cx: &mut Context<Self>) {
        self.filter_colors.clear();
        self.filter_min_rating = 0;
        self.star_filter_mode = StarFilterMode::AtLeast;
        self.filter_face_cluster = None;
        self.quick_filter = QuickFilter::All;
        self.search_input.clear();
        self.rename_plan_dirty = true;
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
        if !extend {
            self.maybe_auto_save_dirty_form(cx);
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
            if let Some(sel_idx) = self.compare_select_index {
                self.ensure_preview_loaded(sel_idx, false, window, cx);
            }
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
        self.rename_plan_dirty = true;
        self.sync_form_from_selection();
        self.scroll_selected_into_view();

        match self.mode {
            ViewMode::Edit => {
                self.persist_current_edits_to_xmp();
                self.open_in_editor(next_idx, window, cx);
            }
            ViewMode::Loupe | ViewMode::Caption => {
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
        self.maybe_auto_save_dirty_form(cx);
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
        self.rename_plan_dirty = true;
        self.sync_form_from_selection();
        self.scroll_selected_into_view();
        match self.mode {
            ViewMode::Edit => {
                self.persist_current_edits_to_xmp();
                self.open_in_editor(idx, window, cx);
            }
            ViewMode::Loupe | ViewMode::Caption => {
                self.reset_zoom_pan();
                self.ensure_loupe_and_neighbors_loaded(idx, window, cx);
                self.refresh_scope_from_selection(window);
                cx.notify();
            }
            ViewMode::Compare => {
                self.compare_candidate_index = Some(idx);
                self.ensure_loupe_and_neighbors_loaded(idx, window, cx);
                if let Some(sel_idx) = self.compare_select_index {
                    self.ensure_preview_loaded(sel_idx, false, window, cx);
                }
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

    fn open_in_caption(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.photos.len() {
            return;
        }
        if self.mode == ViewMode::Edit {
            self.persist_current_edits_to_xmp();
        }
        self.selected_indices.clear();
        self.selected_indices.insert(index);
        self.primary_index = Some(index);
        self.mode = ViewMode::Caption;
        self.show_before = false;
        self.context_menu = None;
        self.reset_zoom_pan();
        self.sync_form_from_selection();
        self.refresh_scope_from_selection(window);
        self.ensure_loupe_and_neighbors_loaded(index, window, cx);
        self.active_input = Some(InputFieldId::Description);
        self.variable_target_field = InputFieldId::Description;
        self.status_message =
            "Caption Workspace: ⌘↵ Save & Next • ⌘⇧P Copy Prev • Alt+N Fix Next Issue".to_string();
        cx.notify();
    }

    fn save_and_next(&mut self, expand_vars: bool, window: &mut Window, cx: &mut Context<Self>) {
        let prev_focus = self.active_input;
        self.apply_form_to_selection(expand_vars, cx);
        self.select_relative(1, false, window, cx);
        if self.mode == ViewMode::Caption {
            self.active_input = prev_focus.or(Some(InputFieldId::Description));
        }
        cx.notify();
    }

    fn copy_previous_photo_metadata(&mut self, cx: &mut Context<Self>) {
        let visible = self.visible_indices();
        let Some(primary) = self.primary_index else {
            return;
        };
        let Some(pos) = visible.iter().position(|&v| v == primary) else {
            return;
        };
        if pos == 0 {
            self.status_message = "Already on the first photo — no previous photo to copy.".to_string();
            cx.notify();
            return;
        }
        let prev_idx = visible[pos - 1];
        let Some(prev_entry) = self.photos.get(prev_idx) else {
            return;
        };
        let prev_meta = self
            .metadata_map
            .get(&prev_entry.path)
            .cloned()
            .unwrap_or_default();
        self.form.load_from(&prev_meta);
        self.form.dirty = true;
        self.status_message = format!(
            "Copied metadata from {} — press ⌘S or ⌘↵ to save",
            prev_entry.file_name
        );
        cx.notify();
    }

    fn missing_required_fields_for(meta: &PhotoMetadata) -> Vec<&'static str> {
        let mut issues = Vec::new();
        if meta.headline.trim().is_empty() {
            issues.push("Headline");
        }
        if meta.description.trim().is_empty() {
            issues.push("Description");
        }
        if meta.creators.iter().all(|c| c.trim().is_empty()) {
            issues.push("Creator");
        }
        if meta.copyright.trim().is_empty() {
            issues.push("Copyright");
        }
        issues
    }

    fn resolve_preview_for_primary(&self, input: &str) -> String {
        if !input.contains('{') {
            return input.to_string();
        }
        let Some(idx) = self.primary_index else {
            return input.to_string();
        };
        let Some(entry) = self.photos.get(idx) else {
            return input.to_string();
        };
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
        let ctx = VariableContext {
            photo_path: &entry.path,
            metadata: &meta,
            technical: &tech,
            custom_vars: &self.custom_vars,
            sequence_index: idx + 1,
        };
        resolve_variables(input, &ctx)
    }

    fn jump_to_next_metadata_issue(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let visible = self.visible_indices();
        if visible.is_empty() {
            return;
        }
        let cur_pos = self
            .primary_index
            .and_then(|p| visible.iter().position(|&v| v == p))
            .unwrap_or(0);
        let n = visible.len();
        for offset in 1..=n {
            let cand_idx = visible[(cur_pos + offset) % n];
            let Some((path, fname)) = self
                .photos
                .get(cand_idx)
                .map(|e| (e.path.clone(), e.file_name.clone()))
            else {
                continue;
            };
            let meta = self.metadata_map.get(&path).cloned().unwrap_or_default();
            let issues = Self::missing_required_fields_for(&meta);
            if !issues.is_empty() {
                self.maybe_auto_save_dirty_form(cx);
                self.selected_indices.clear();
                self.selected_indices.insert(cand_idx);
                self.primary_index = Some(cand_idx);
                self.sync_form_from_selection();
                self.scroll_selected_into_view();
                if matches!(self.mode, ViewMode::Loupe | ViewMode::Caption) {
                    self.ensure_loupe_and_neighbors_loaded(cand_idx, window, cx);
                }
                self.refresh_scope_from_selection(window);
                self.status_message = format!("{fname}: missing {}", issues.join(", "));
                cx.notify();
                return;
            }
        }
        self.status_message = "All visible photos pass required editorial metadata checks!".to_string();
        cx.notify();
    }

    /// Collect frequent keywords and persons already used in the current folder for 1-click autocomplete.
    fn folder_autocomplete_lists(&self) -> (Vec<String>, Vec<String>) {
        let mut kw_counts: HashMap<String, usize> = HashMap::new();
        let mut person_counts: HashMap<String, usize> = HashMap::new();
        for meta in self.metadata_map.values() {
            for kw in &meta.keywords {
                if !kw.trim().is_empty() {
                    *kw_counts.entry(kw.clone()).or_insert(0) += 1;
                }
            }
            for p in &meta.person_shown {
                if !p.trim().is_empty() {
                    *person_counts.entry(p.clone()).or_insert(0) += 1;
                }
            }
        }
        for c in &self.face_db.clusters {
            if !c.ignored
                && let Some(name) = &c.name
                && !name.trim().is_empty()
            {
                *person_counts.entry(name.clone()).or_insert(0) += 2;
            }
        }
        let mut kws: Vec<(String, usize)> = kw_counts.into_iter().collect();
        kws.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let mut persons: Vec<(String, usize)> = person_counts.into_iter().collect();
        persons.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        (
            kws.into_iter().take(18).map(|(k, _)| k).collect(),
            persons.into_iter().take(14).map(|(p, _)| p).collect(),
        )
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
        self.selected_indices.clear();
        self.selected_indices.insert(cand_idx);
        self.primary_index = Some(cand_idx);
        self.mode = ViewMode::Compare;
        self.active_input = None;
        self.context_menu = None;
        self.reset_zoom_pan();
        self.sync_form_from_selection();
        // Bump generation FIRST in ensure_loupe_and_neighbors_loaded, then load sel_idx under the SAME generation!
        self.ensure_loupe_and_neighbors_loaded(cand_idx, window, cx);
        self.ensure_preview_loaded(sel_idx, false, window, cx);
        self.status_message =
            "Compare mode: ←/→ browse Candidate, Tab promotes Candidate to Select".to_string();
        cx.notify();
    }

    fn swap_compare_candidate(&mut self, cx: &mut Context<Self>) {
        if let (Some(sel), Some(cand)) = (self.compare_select_index, self.compare_candidate_index) {
            self.compare_select_index = Some(cand);
            self.compare_candidate_index = Some(sel);
            self.selected_indices.clear();
            self.selected_indices.insert(sel);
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
        // Prefetch ±2 neighbors so rapid arrow flipping feels instant
        if let Some(pos) = visible.iter().position(|&v| v == index) {
            for delta in [1isize, -1, 2, -2] {
                let np = pos as isize + delta;
                if np >= 0 && (np as usize) < visible.len() {
                    self.ensure_preview_loaded(visible[np as usize], false, window, cx);
                }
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
        if self.selected_indices.is_empty() {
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
            return;
        }
        if self.selected_indices.len() == 1 {
            let idx = *self.selected_indices.iter().next().unwrap();
            if let Some(entry) = self.photos.get(idx) {
                let meta = self
                    .metadata_map
                    .get(&entry.path)
                    .cloned()
                    .unwrap_or_default();
                self.form.load_from(&meta);
            }
        } else {
            let metas: Vec<PhotoMetadata> = self
                .selected_indices
                .iter()
                .filter_map(|&idx| self.photos.get(idx))
                .map(|e| self.metadata_map.get(&e.path).cloned().unwrap_or_default())
                .collect();
            self.form.load_from_selection(&metas);
        }
    }

    fn refresh_scope_from_selection(&mut self, window: &mut Window) {
        let Some(idx) = self.primary_index else {
            return;
        };
        let Some(entry) = self.photos.get(idx) else {
            return;
        };
        let headroom = self.current_edits().hdr_headroom_stops;
        let scope_result = self.thumbnails.get(&entry.path).map(|thumb| {
            if self.scope_scale == ScopeScale::Sdr {
                (
                    render_scope_bgra8(
                        &thumb.bgra,
                        thumb.width,
                        thumb.height,
                        self.scope_mode,
                        220,
                        112,
                    ),
                    None,
                )
            } else {
                let mut rgb = Vec::with_capacity((thumb.width * thumb.height * 3) as usize);
                for px in thumb.bgra.chunks_exact(4) {
                    rgb.push(px[2]);
                    rgb.push(px[1]);
                    rgb.push(px[0]);
                }
                let lin = crate::edits::LinearImage::from_srgb_rgb8(thumb.width, thumb.height, &rgb);
                let stats = HdrStats::from_linear(&lin);
                let bgra = render_hdr_scope_bgra8(
                    &lin,
                    self.scope_mode,
                    self.scope_scale,
                    headroom,
                    220,
                    112,
                );
                (bgra, Some(stats))
            }
        });
        if let Some((bgra, stats_opt)) = scope_result {
            if let Some(stats) = stats_opt {
                self.hdr_stats = stats;
            }
            if let Some(img) = bgra8_to_render_image(220, 112, bgra)
                && let Some(old) = self.scope_image.replace(Arc::new(img))
            {
                let _ = window.drop_image(old);
            }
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

    fn update_scope_image_from_linear(
        &mut self,
        linear: &crate::edits::LinearImage,
        hdr_headroom_stops: f32,
        window: &mut Window,
    ) {
        self.hdr_stats = HdrStats::from_linear(linear);
        let scope_bgra = render_hdr_scope_bgra8(
            linear,
            self.scope_mode,
            self.scope_scale,
            hdr_headroom_stops,
            220,
            112,
        );
        if let Some(img) = bgra8_to_render_image(220, 112, scope_bgra)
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
        let base_targets: Vec<usize> = self.selected_indices.iter().copied().collect();
        if base_targets.is_empty() {
            return;
        }
        let single_target = base_targets.len() == 1;
        let targets = self.expand_with_paired_siblings(&base_targets);
        let mut applied_rating = rating;
        for idx in &targets {
            if let Some(entry) = self.photos.get(*idx) {
                let path = entry.path.clone();
                let meta = self.metadata_map.entry(path.clone()).or_default();
                let new_r = if rating == 0 || meta.rating == rating {
                    0
                } else {
                    rating.min(5)
                };
                meta.rating = new_r;
                if new_r > 0 {
                    meta.rejected = false;
                }
                applied_rating = new_r;
                let meta_clone = meta.clone();
                let ed = self.edits.get(&path).cloned();
                self.enqueue_metadata_write(path, meta_clone, ed);
            }
        }
        self.status_message = if applied_rating == 0 {
            format!("Cleared star rating on {} photo(s)", base_targets.len())
        } else {
            format!(
                "Set {}★ rating on {} photo(s)",
                applied_rating,
                base_targets.len()
            )
        };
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
        let base_targets: Vec<usize> = self.selected_indices.iter().copied().collect();
        if base_targets.is_empty() {
            return;
        }
        let single_target = base_targets.len() == 1;
        let targets = self.expand_with_paired_siblings(&base_targets);
        let mut applied_color = color;
        for idx in &targets {
            if let Some(entry) = self.photos.get(*idx) {
                let path = entry.path.clone();
                let meta = self.metadata_map.entry(path.clone()).or_default();
                let new_c = if color == ColorLabel::None || meta.color_label == color {
                    ColorLabel::None
                } else {
                    color
                };
                meta.color_label = new_c;
                applied_color = new_c;
                let meta_clone = meta.clone();
                let ed = self.edits.get(&path).cloned();
                self.enqueue_metadata_write(path, meta_clone, ed);
            }
        }
        self.status_message = if applied_color == ColorLabel::None {
            format!("Cleared color label on {} photo(s)", base_targets.len())
        } else {
            format!(
                "Set color label '{}' on {} photo(s)",
                applied_color.display_name(),
                base_targets.len()
            )
        };
        if self.auto_advance && single_target {
            self.select_relative(1, false, window, cx);
        } else {
            cx.notify();
        }
    }

    fn toggle_reject_for_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let base_targets: Vec<usize> = self.selected_indices.iter().copied().collect();
        if base_targets.is_empty() {
            return;
        }
        let single_target = base_targets.len() == 1;
        let targets = self.expand_with_paired_siblings(&base_targets);
        let mut now_rejected = true;
        for idx in &targets {
            if let Some(entry) = self.photos.get(*idx) {
                let path = entry.path.clone();
                let meta = self.metadata_map.entry(path.clone()).or_default();
                meta.rejected = !meta.rejected;
                if meta.rejected {
                    meta.rating = 0;
                }
                now_rejected = meta.rejected;
                let meta_clone = meta.clone();
                let ed = self.edits.get(&path).cloned();
                self.enqueue_metadata_write(path, meta_clone, ed);
            }
        }
        self.status_message = if now_rejected {
            format!("Flagged {} photo(s) as Rejected (xmp:Rating=-1)", base_targets.len())
        } else {
            format!("Unflagged Rejected on {} photo(s)", base_targets.len())
        };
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
        targets = self.expand_with_paired_siblings(&targets);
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
                ViewMode::Loupe | ViewMode::Caption => {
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
                        let s0 = visible_after[0];
                        let s1 = visible_after[1.min(visible_after.len() - 1)];
                        self.compare_select_index = Some(s0);
                        self.compare_candidate_index = Some(s1);
                        self.selected_indices.clear();
                        self.selected_indices.insert(s1);
                        self.primary_index = Some(s1);
                        self.ensure_loupe_and_neighbors_loaded(s1, window, cx);
                        self.ensure_preview_loaded(s0, false, window, cx);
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
        // Auto-commit any text left in AddKeyword / AddPerson so Cmd+S never drops it!
        self.form.commit_pending_chip_inputs();

        let base_targets = self.selected_indices_in_display_order();
        if base_targets.is_empty() {
            return;
        }
        let batch_mode = base_targets.len() > 1;
        let count = base_targets.len();

        for (seq, idx) in base_targets.iter().enumerate() {
            let group = self.expand_with_paired_siblings(&[*idx]);
            for gidx in group {
                let Some(entry) = self.photos.get(gidx) else {
                    continue;
                };
                let path = entry.path.clone();
                let tech = self.technical_map.get(&path).cloned().unwrap_or_default();
                let meta = self.metadata_map.entry(path.clone()).or_default();
                self.form.write_into(meta, batch_mode);
                if expand_vars {
                    resolve_metadata_in_place(meta, &path, &tech, &self.custom_vars, seq + 1);
                }
                meta.has_saved_metadata = meta.has_descriptive_content();
                let meta_clone = meta.clone();
                let ed = self.edits.get(&path).cloned();
                self.enqueue_metadata_write(path, meta_clone, ed);
            }
        }

        self.form.dirty = false;
        self.sync_form_from_selection();
        self.status_message = if count == 1 {
            format!(
                "Saved IPTC/XMP metadata{}",
                if expand_vars { " (variables expanded)" } else { "" }
            )
        } else {
            format!(
                "Batch-saved modified fields to {count} photo(s){}",
                if expand_vars { " (variables expanded)" } else { "" }
            )
        };
        cx.notify();
    }

    fn apply_template_to_selection(&mut self, tpl_idx: usize, cx: &mut Context<Self>) {
        let Some(tpl) = self.templates.get(tpl_idx).cloned() else {
            return;
        };
        let base_targets = self.selected_indices_in_display_order();
        if base_targets.is_empty() {
            self.status_message = "Select at least one photo to apply a template.".to_string();
            cx.notify();
            return;
        }
        let count = base_targets.len();
        for (seq, idx) in base_targets.iter().enumerate() {
            let group = self.expand_with_paired_siblings(&[*idx]);
            for gidx in group {
                let Some(entry) = self.photos.get(gidx) else {
                    continue;
                };
                let path = entry.path.clone();
                let tech = self.technical_map.get(&path).cloned().unwrap_or_default();
                let meta = self.metadata_map.entry(path.clone()).or_default();
                tpl.apply_to(meta, &path, &tech, &self.custom_vars, seq + 1);
                let meta_clone = meta.clone();
                let ed = self.edits.get(&path).cloned();
                self.enqueue_metadata_write(path, meta_clone, ed);
            }
        }
        self.sync_form_from_selection();
        self.status_message = format!(
            "Applied template '{}' to {count} photo(s) with variables resolved",
            tpl.name
        );
        cx.notify();
    }

    fn insert_variable_token(&mut self, token: &str, cx: &mut Context<Self>) {
        let target = self.variable_target_field;
        if let Some(buf) = self.input_buffer_mut(target) {
            if !buf.replace_active_brace_token(token) {
                buf.insert_str(token);
            }
            if Self::is_metadata_form_field(target) {
                self.form.mark_touched(target);
            } else if target == InputFieldId::RenamePattern {
                self.sync_rename_recipe_from_inputs();
            } else if matches!(
                target,
                InputFieldId::ExportFilenamePattern | InputFieldId::ExportWatermarkText
            ) {
                self.sync_export_preset_from_inputs();
            } else if matches!(
                target,
                InputFieldId::IngestSubfolder | InputFieldId::IngestRenamePattern
            ) {
                self.sync_ingest_from_inputs();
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
        // Apply to current selection if 2+ photos selected, or primary photo in Caption/Loupe, or whole folder if single photo in Browser
        let indices: Vec<usize> = if self.selected_indices.len() > 1
            || matches!(self.mode, ViewMode::Caption | ViewMode::Loupe)
        {
            self.selected_indices_in_display_order()
        } else {
            (0..self.photos.len()).collect()
        };
        let mut updated_photos = 0usize;
        for idx in indices {
            let Some(entry) = self.photos.get(idx) else {
                continue;
            };
            let persons = self.face_db.named_persons_left_to_right(&entry.file_name);
            if persons.is_empty() {
                continue;
            }
            let path = entry.path.clone();
            let meta = self.metadata_map.entry(path.clone()).or_default();
            // Place recognized left-to-right faces first, while preserving any manually added people
            let mut merged = persons;
            for existing in &meta.person_shown {
                if !merged.iter().any(|p| p.eq_ignore_ascii_case(existing)) {
                    merged.push(existing.clone());
                }
            }
            meta.person_shown = merged;
            meta.has_saved_metadata = meta.has_descriptive_content();
            let meta_clone = meta.clone();
            let ed = self.edits.get(&path).cloned();
            self.enqueue_metadata_write(path, meta_clone, ed);
            updated_photos += 1;
        }
        self.sync_form_from_selection();
        self.status_message = if updated_photos == 0 {
            "No named face clusters yet — click a face cluster to name a person first.".to_string()
        } else {
            format!(
                "Applied named faces (L→R, preserving manual names) on {updated_photos} photo(s)"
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

    fn validate_selected_layer_id(&mut self) {
        if let Some(lid) = self.selected_layer_id {
            let exists = self
                .current_edits()
                .layers
                .iter()
                .any(|l| l.id == lid);
            if !exists {
                self.selected_layer_id = None;
                self.brush_painting = false;
            }
        }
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
        self.validate_selected_layer_id();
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
        self.validate_selected_layer_id();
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
        let count = targets.len();
        for idx in &targets {
            if let Some(entry) = self.photos.get(*idx) {
                let path = entry.path.clone();
                let ed = self.edits.entry(path.clone()).or_default();
                ed.rotation_quarter_turns = (ed.rotation_quarter_turns + quarter_turns_delta) % 4;
                let ed_copy = ed.clone();
                let meta_clone = self.metadata_map.entry(path.clone()).or_default().clone();
                self.enqueue_metadata_write(path.clone(), meta_clone, Some(ed_copy));
                self.invalidate_preview_cache(&path, window);
            }
        }
        if matches!(self.mode, ViewMode::Loupe | ViewMode::Compare | ViewMode::Caption)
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
        let mask = self.selective_edit_mask;
        if self.mode == ViewMode::Edit && self.editing_path.is_some() {
            self.update_current_edits(
                |s| s.apply_selective(&copied, mask),
                true,
                window,
                cx,
            );
            self.validate_selected_layer_id();
            self.status_message = "Pasted edit adjustments and saved to XMP".to_string();
            return;
        }
        let targets: Vec<usize> = self.selected_indices.iter().copied().collect();
        if targets.is_empty() {
            return;
        }
        let count = targets.len();
        for idx in targets {
            if let Some(entry) = self.photos.get(idx) {
                let path = entry.path.clone();
                let prev = self.edits.get(&path).cloned().unwrap_or_default();
                self.push_edit_undo(&path, prev.clone());
                let mut merged = prev;
                merged.apply_selective(&copied, mask);
                self.edits.insert(path.clone(), merged.clone());
                let meta_clone = self.metadata_map.entry(path.clone()).or_default().clone();
                self.enqueue_metadata_write(path.clone(), meta_clone, Some(merged));
                self.invalidate_preview_cache(&path, window);
            }
        }
        if matches!(self.mode, ViewMode::Loupe | ViewMode::Compare | ViewMode::Caption)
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
        let meta_clone = self.metadata_map.entry(path.clone()).or_default().clone();
        self.enqueue_metadata_write(path, meta_clone, Some(settings));
    }

    /// Flush edits synchronously (called on Quit so the last edit is guaranteed written before exit).
    fn flush_current_edits_sync(&self) {
        if let Some(path) = &self.editing_path {
            let settings = self.edits.get(path).cloned().unwrap_or_default();
            let meta = self.metadata_map.get(path).cloned().unwrap_or_default();
            if let Err(err) = write_metadata(path, &meta, Some(&settings)) {
                eprintln!("[apa-meta-writer] Flush on quit failed ({}): {err}", path.display());
            }
        }
    }

    fn current_meta_write_error(&self) -> Option<String> {
        self.meta_write_error
            .lock()
            .ok()
            .and_then(|g| g.clone())
    }

    fn clear_meta_write_error(&self) {
        if let Ok(mut g) = self.meta_write_error.lock() {
            *g = None;
        }
    }

    fn paste_copied_metadata_to_selection(&mut self, cx: &mut Context<Self>) {
        let Some(m) = self.copied_metadata.clone() else {
            self.status_message = "No copied metadata — press Cmd/Ctrl+C first".to_string();
            cx.notify();
            return;
        };
        self.form.load_from(&m);
        self.form.dirty = true;
        // Mark all non-empty copied fields as touched so multi-select paste writes every copied field cleanly
        if !m.headline.is_empty() {
            self.form.touched.insert(InputFieldId::Headline);
        }
        if !m.title.is_empty() {
            self.form.touched.insert(InputFieldId::Title);
        }
        if !m.description.is_empty() {
            self.form.touched.insert(InputFieldId::Description);
        }
        if !m.extended_description.is_empty() {
            self.form.touched.insert(InputFieldId::ExtendedDescription);
        }
        if m.date_created.as_deref().is_some_and(|s| !s.is_empty()) {
            self.form.touched.insert(InputFieldId::DateCreated);
        }
        if m.urgency.is_some() {
            self.form.touched.insert(InputFieldId::Urgency);
        }
        if !m.copyright.is_empty() {
            self.form.touched.insert(InputFieldId::Copyright);
        }
        if !m.creators.is_empty() {
            self.form.touched.insert(InputFieldId::Creator);
        }
        if !m.rights_usage_terms.is_empty() {
            self.form.touched.insert(InputFieldId::RightsUsageTerms);
        }
        if !m.web_statement.is_empty() {
            self.form.touched.insert(InputFieldId::WebStatement);
        }
        if !m.credit.is_empty() {
            self.form.touched.insert(InputFieldId::Credit);
        }
        if !m.source.is_empty() {
            self.form.touched.insert(InputFieldId::Source);
        }
        if !m.event.is_empty() {
            self.form.touched.insert(InputFieldId::Event);
        }
        if !m.instructions.is_empty() {
            self.form.touched.insert(InputFieldId::Instructions);
        }
        if !m.job_id.is_empty() {
            self.form.touched.insert(InputFieldId::JobId);
        }
        if !m.caption_writer.is_empty() {
            self.form.touched.insert(InputFieldId::CaptionWriter);
        }
        if !m.creator_job_title.is_empty() {
            self.form.touched.insert(InputFieldId::CreatorJobTitle);
        }
        if !m.organisation_in_image.is_empty() {
            self.form.touched.insert(InputFieldId::OrganisationInImage);
        }
        if !m.digital_image_guid.is_empty() {
            self.form.touched.insert(InputFieldId::DigitalImageGuid);
        }
        if !m.image_supplier_image_id.is_empty() {
            self.form.touched.insert(InputFieldId::ImageSupplierImageId);
        }
        if !m.contact.email.is_empty() {
            self.form.touched.insert(InputFieldId::ContactEmail);
        }
        if !m.contact.phone.is_empty() {
            self.form.touched.insert(InputFieldId::ContactPhone);
        }
        if !m.contact.website.is_empty() {
            self.form.touched.insert(InputFieldId::ContactWebsite);
        }
        if !m.contact.city.is_empty() {
            self.form.touched.insert(InputFieldId::ContactCity);
        }
        if !m.contact.country.is_empty() {
            self.form.touched.insert(InputFieldId::ContactCountry);
        }
        if !m.location_created.sublocation.is_empty() {
            self.form.touched.insert(InputFieldId::LocCreatedSublocation);
        }
        if !m.location_created.city.is_empty() {
            self.form.touched.insert(InputFieldId::LocCreatedCity);
        }
        if !m.location_created.state.is_empty() {
            self.form.touched.insert(InputFieldId::LocCreatedState);
        }
        if !m.location_created.country.is_empty() {
            self.form.touched.insert(InputFieldId::LocCreatedCountry);
        }
        if !m.location_created.country_code.is_empty() {
            self.form.touched.insert(InputFieldId::LocCreatedCountryCode);
        }
        if !m.location_shown.sublocation.is_empty() {
            self.form.touched.insert(InputFieldId::LocShownSublocation);
        }
        if !m.location_shown.city.is_empty() {
            self.form.touched.insert(InputFieldId::LocShownCity);
        }
        if !m.location_shown.state.is_empty() {
            self.form.touched.insert(InputFieldId::LocShownState);
        }
        if !m.location_shown.country.is_empty() {
            self.form.touched.insert(InputFieldId::LocShownCountry);
        }
        if !m.location_shown.country_code.is_empty() {
            self.form.touched.insert(InputFieldId::LocShownCountryCode);
        }
        if m.gps_latitude.is_some() && m.gps_longitude.is_some() {
            self.form.touched.insert(InputFieldId::GpsLat);
            self.form.touched.insert(InputFieldId::GpsLon);
        }
        self.form.added_keywords = m.keywords.clone();
        self.form.added_persons = m.person_shown.clone();
        self.form.touched_digital_source = m.digital_source_type != DigitalSourceType::None;
        self.apply_form_to_selection(false, cx);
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

        // When interactively adjusting crop, show uncropped frame so the user sees the full canvas!
        let apply_crop = !self.show_crop_panel;
        // During active slider/curve/crop drags, use a fast 960px proxy for 60fps feedback;
        // on release, render full working resolution cleanly.
        let interactive_drag = self.active_drag.is_some()
            || self.tone_curve_drag.is_some()
            || self.crop_drag_kind.is_some();

        let source_lin = if interactive_drag && working.linear.width.max(working.linear.height) > 960
        {
            std::borrow::Cow::Owned(working.linear.downscale_max_edge(960))
        } else {
            std::borrow::Cow::Borrowed(&working.linear)
        };

        let has_linear_mask_tonal = settings
            .layers
            .iter()
            .any(|l| l.enabled && l.has_tonal_adjustments());

        let use_linear_hdr_pipeline = settings.hdr_enabled
            || self.scope_scale != ScopeScale::Sdr
            || has_linear_mask_tonal
            || !apply_crop
            || interactive_drag
            || self.show_clipping_overlay;

        let (w, h, mut bgra, edited_linear_opt) = if use_linear_hdr_pipeline {
            let (w, h, bgra, lin) = source_lin.render_with_linear_output(
                &settings,
                overlay_id,
                self.show_clipping_overlay && !self.show_before,
                apply_crop,
                self.hdr_visualize_headroom && !self.show_before,
            );
            (w, h, bgra, Some(lin))
        } else {
            // Fast cached global base path for painting/anonymizer brush strokes at full working res
            let mut global_key = settings.clone();
            global_key.layers.clear();
            global_key.redactions.clear();

            let cache_hit = self
                .edit_base_cache
                .as_ref()
                .is_some_and(|c| c.path == self.editing_path && c.global_key == global_key);

            let (bw, bh, mut b) = if cache_hit {
                let c = self.edit_base_cache.as_ref().unwrap();
                (c.width, c.height, c.bgra.clone())
            } else {
                let (bw, bh, base_bgra) = source_lin.render_base_bgra8_rotated(&global_key);
                self.edit_base_cache = Some(EditBaseCache {
                    path: self.editing_path.clone(),
                    global_key,
                    width: bw,
                    height: bh,
                    bgra: base_bgra.clone(),
                });
                (bw, bh, base_bgra)
            };
            apply_post_layers_bgra(&mut b, bw, bh, &settings, overlay_id);
            (bw, bh, b, None)
        };

        // Split-screen Before / After wipe compositing (left side = Original, right side = Edited)
        if self.show_before_split && !self.show_before {
            let mut geom_only = EditSettings::default();
            geom_only.rotation_quarter_turns = settings.rotation_quarter_turns;
            geom_only.straighten_degrees = settings.straighten_degrees;
            geom_only.flip_horizontal = settings.flip_horizontal;
            geom_only.flip_vertical = settings.flip_vertical;
            if apply_crop {
                geom_only.crop = settings.crop;
            }
            let (bw, bh, orig_bgra) = source_lin.render_bgra8_full_options(
                &geom_only,
                None,
                false,
                apply_crop,
            );
            if bw == w && bh == h && orig_bgra.len() == bgra.len() {
                let split_col = ((self.before_split_x.clamp(0.05, 0.95)) * w as f32).round() as usize;
                let stride = w as usize * 4;
                for y in 0..h as usize {
                    let row = y * stride;
                    let copy_bytes = (split_col * 4).min(stride);
                    bgra[row..row + copy_bytes].copy_from_slice(&orig_bgra[row..row + copy_bytes]);
                    // Crisp 2px white divider line
                    for dx in 0..2 {
                        let lx = (split_col + dx).min(w as usize - 1);
                        let o = row + lx * 4;
                        bgra[o] = 240;
                        bgra[o + 1] = 240;
                        bgra[o + 2] = 240;
                    }
                }
            }
        }

        if !self.layer_canvas_dragging && !interactive_drag {
            if let Some(ref lin) = edited_linear_opt {
                self.update_scope_image_from_linear(lin, settings.hdr_headroom_stops, window);
            } else {
                self.update_scope_image(&bgra, w, h, window);
            }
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

    fn apply_wb_eyedropper_at(
        &mut self,
        vx: f32,
        vy: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(working) = &self.working else {
            return;
        };
        let cur = self.current_edits();
        let apply_crop = !self.show_crop_panel;
        let geom = working.linear.apply_geometry(&cur, apply_crop);
        let (r, g, b) = geom.sample_linear_rgb(vx, vy);
        let (temp, tint) = compute_wb_from_neutral_rgb(r, g, b);
        self.wb_eyedropper_active = false;
        self.update_current_edits(
            |s| {
                s.temperature = temp;
                s.tint = tint;
            },
            true,
            window,
            cx,
        );
        self.status_message = format!("WB Eyedropper sampled neutral: Temp {temp:+.0}, Tint {tint:+.0}");
    }

    fn move_selected_layer(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(lid) = self.selected_layer_id else {
            return;
        };
        self.update_current_edits(
            |s| {
                if let Some(pos) = s.layers.iter().position(|l| l.id == lid) {
                    let target = (pos as isize + delta).clamp(0, s.layers.len() as isize - 1) as usize;
                    if target != pos {
                        let item = s.layers.remove(pos);
                        s.layers.insert(target, item);
                    }
                }
            },
            true,
            window,
            cx,
        );
    }

    fn duplicate_selected_layer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(lid) = self.selected_layer_id else {
            return;
        };
        let mut new_id = None;
        self.update_current_edits(
            |s| {
                if let Some(pos) = s.layers.iter().position(|l| l.id == lid) {
                    let mut dup = s.layers[pos].clone();
                    let next_id = s.layers.iter().map(|l| l.id).max().unwrap_or(0) + 1;
                    dup.id = next_id;
                    dup.name = format!("{} Copy", dup.name);
                    new_id = Some(next_id);
                    s.layers.insert(pos + 1, dup);
                }
            },
            true,
            window,
            cx,
        );
        if let Some(id) = new_id {
            self.selected_layer_id = Some(id);
            self.status_message = "Duplicated mask layer".to_string();
            cx.notify();
        }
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
                let mut upload_changed = false;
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
                    if self.face_db.rename_photo_references(&old_name, &new_name) {
                        face_changed = true;
                    }
                    if self.uploaded_tracker.rename_photo_references(&old_name, &new_name) {
                        upload_changed = true;
                    }
                }
                if face_changed
                    && let Some(dir) = &self.current_dir
                {
                    let _ = self.face_db.save(dir);
                }
                if upload_changed
                    && let Some(dir) = &self.current_dir
                {
                    let _ = self.uploaded_tracker.save(dir);
                }
                self.rename_plan_dirty = true;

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
        let base_targets = self.selected_indices_in_display_order();
        if base_targets.is_empty() {
            return;
        }
        let targets = self.expand_with_paired_siblings(&base_targets);
        let include_parent = self.include_parent_keyword;
        // Decide add vs remove based on primary photo so clicking a tagged chip toggles it cleanly
        let removing = self
            .primary_index
            .and_then(|i| self.photos.get(i))
            .and_then(|e| self.metadata_map.get(&e.path))
            .is_some_and(|m| m.keywords.iter().any(|k| k.eq_ignore_ascii_case(tag)));
        for idx in targets {
            if let Some(entry) = self.photos.get(idx) {
                let path = entry.path.clone();
                let meta = self.metadata_map.entry(path.clone()).or_default();
                if removing {
                    meta.keywords.retain(|k| !k.eq_ignore_ascii_case(tag));
                    meta.has_saved_metadata = meta.has_descriptive_content();
                } else {
                    let _ = toggle_structured_keyword(meta, category, tag, include_parent);
                }
                let meta_clone = meta.clone();
                let ed = self.edits.get(&path).cloned();
                self.enqueue_metadata_write(path, meta_clone, ed);
            }
        }
        self.sync_form_from_selection();
        let count = base_targets.len();
        self.status_message = if removing {
            format!("Removed '{tag}' from {count} photo(s)")
        } else if include_parent {
            format!("Tagged {count} photo(s) with '{category} > {tag}'")
        } else {
            format!("Tagged {count} photo(s) with '{tag}'")
        };
        cx.notify();
    }

    fn toggle_media_topic_for_selection(
        &mut self,
        code: &str,
        label: &str,
        cx: &mut Context<Self>,
    ) {
        let base_targets = self.selected_indices_in_display_order();
        if base_targets.is_empty() {
            return;
        }
        let targets = self.expand_with_paired_siblings(&base_targets);
        let mut added = true;
        for (i, idx) in targets.iter().enumerate() {
            if let Some(entry) = self.photos.get(*idx) {
                let path = entry.path.clone();
                let meta = self.metadata_map.entry(path.clone()).or_default();
                let res = toggle_media_topic(meta, code, label);
                if i == 0 {
                    added = res;
                }
                let meta_clone = meta.clone();
                let ed = self.edits.get(&path).cloned();
                self.enqueue_metadata_write(path, meta_clone, ed);
            }
        }
        self.sync_form_from_selection();
        let count = base_targets.len();
        self.status_message = if added {
            format!("Added IPTC Media Topic '{label}' ({code}) to {count} photo(s)")
        } else {
            format!("Removed IPTC Media Topic '{label}' from {count} photo(s)")
        };
        cx.notify();
    }

    /// Map a window mouse point into normalized `(0..1, 0..1)` coordinates of the currently
    /// rendered Edit viewport image (accounting for `ObjectFit::Contain` letterboxing, zoom, pan, and crop).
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
        let crop = if self.show_crop_panel {
            CropRect::default()
        } else {
            cur.crop.sanitized()
        };
        let img_w = (rw * crop.w).max(1.0);
        let img_h = (rh * crop.h).max(1.0);
        let img_aspect = img_w / img_h;
        let box_aspect = bw / bh;

        let (base_w, base_h) = if box_aspect > img_aspect {
            (bh * img_aspect, bh)
        } else {
            (bw, bw / img_aspect)
        };
        let z = self.zoom_level.max(1.0);
        let disp_w = base_w * z;
        let disp_h = base_h * z;
        let ox = bx + (bw - disp_w) * 0.5 + self.pan_x;
        let oy = by + (bh - disp_h) * 0.5 + self.pan_y;

        let vx = ((mx - ox) / disp_w).clamp(0.0, 1.0);
        let vy = ((my - oy) / disp_h).clamp(0.0, 1.0);
        Some((vx, vy))
    }

    fn is_brush_cursor_active(&self) -> bool {
        if self.mode != ViewMode::Edit || !self.brush_painting || self.show_crop_panel || self.wb_eyedropper_active {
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
            self.edit_cursor_local = Some((mx - bx + 16.0, my - by + 16.0));
            if self.is_brush_cursor_active() {
                cx.notify();
            }
        } else if !self.layer_canvas_dragging && self.edit_cursor_local.take().is_some() {
            cx.notify();
        }
    }

    /// Returns `(center_x, center_y, outer_radius_px, inner_feather_radius_px)` in `edit-viewport`
    /// coordinates when hovering/painting with a Brush layer (including when zoomed in!) OR dragging brush sliders.
    fn compute_brush_preview_rings(&self) -> Option<(f32, f32, f32, f32)> {
        if self.mode != ViewMode::Edit {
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
        let (base_w, base_h) = if box_aspect > img_aspect {
            (bh * img_aspect, bh)
        } else {
            (bw, bw / img_aspect)
        };
        let z = self.zoom_level.max(1.0);
        let disp_w = base_w * z;
        let disp_h = base_h * z;

        let (cx_px, cy_px) = if dragging_brush_slider {
            (bw * 0.5 + 16.0, bh * 0.5 + 16.0)
        } else {
            self.edit_cursor_local?
        };

        let radius_norm = (self.brush_size / 420.0).clamp(0.008, 0.28);
        let crop_scale = if cur.crop.is_full() {
            1.0
        } else {
            1.0 / crop.w.min(crop.h).max(0.05)
        };
        let outer_r = (radius_norm * crop_scale * disp_w.min(disp_h)).max(3.0);
        let inner_r = outer_r * (self.brush_hardness / 100.0).clamp(0.0, 0.98);
        Some((cx_px, cy_px, outer_r, inner_r))
    }

    fn begin_interactive_crop_drag(&mut self, vx: f32, vy: f32) {
        let c = self.current_edits().crop.sanitized();
        let hit = 0.06;
        let kind = if (vx - c.x).abs() < hit && (vy - c.y).abs() < hit {
            CropDragKind::TopLeft
        } else if (vx - (c.x + c.w)).abs() < hit && (vy - c.y).abs() < hit {
            CropDragKind::TopRight
        } else if (vx - c.x).abs() < hit && (vy - (c.y + c.h)).abs() < hit {
            CropDragKind::BottomLeft
        } else if (vx - (c.x + c.w)).abs() < hit && (vy - (c.y + c.h)).abs() < hit {
            CropDragKind::BottomRight
        } else {
            CropDragKind::Move
        };
        self.drag_start_edits = Some(self.current_edits());
        self.crop_drag_kind = Some(kind);
        self.crop_drag_start = Some((vx, vy, c));
    }

    fn update_interactive_crop_drag(&mut self, vx: f32, vy: f32, cx: &mut Context<Self>) {
        let (Some(kind), Some((sx, sy, orig))) = (self.crop_drag_kind, self.crop_drag_start) else {
            return;
        };
        let dx = vx - sx;
        let dy = vy - sy;
        let mut next = orig;
        match kind {
            CropDragKind::Move => {
                next.x = (orig.x + dx).clamp(0.0, 1.0 - orig.w);
                next.y = (orig.y + dy).clamp(0.0, 1.0 - orig.h);
            }
            CropDragKind::TopLeft => {
                let nx = (orig.x + dx).clamp(0.0, orig.x + orig.w - 0.08);
                let ny = (orig.y + dy).clamp(0.0, orig.y + orig.h - 0.08);
                next.w = (orig.x + orig.w) - nx;
                next.h = (orig.y + orig.h) - ny;
                next.x = nx;
                next.y = ny;
            }
            CropDragKind::TopRight => {
                let ny = (orig.y + dy).clamp(0.0, orig.y + orig.h - 0.08);
                next.w = (orig.w + dx).clamp(0.08, 1.0 - orig.x);
                next.h = (orig.y + orig.h) - ny;
                next.y = ny;
            }
            CropDragKind::BottomLeft => {
                let nx = (orig.x + dx).clamp(0.0, orig.x + orig.w - 0.08);
                next.w = (orig.x + orig.w) - nx;
                next.x = nx;
                next.h = (orig.h + dy).clamp(0.08, 1.0 - orig.y);
            }
            CropDragKind::BottomRight => {
                next.w = (orig.w + dx).clamp(0.08, 1.0 - orig.x);
                next.h = (orig.h + dy).clamp(0.08, 1.0 - orig.y);
            }
        }
        if let Some(path) = self.editing_path.clone() {
            self.edits.entry(path).or_default().crop = next.sanitized();
        }
        cx.notify();
    }

    fn export_selected_photo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_export_preset_from_inputs();
        let preset = self.export_preset.clone();
        let custom_vars = self.custom_vars.clone();

        // Batch export whenever 2+ photos are selected in any mode
        if self.selected_indices.len() > 1 {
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
            InputFieldId::Title => &mut self.form.title,
            InputFieldId::Description => &mut self.form.description,
            InputFieldId::ExtendedDescription => &mut self.form.extended_description,
            InputFieldId::DateCreated => &mut self.form.date_created,
            InputFieldId::Urgency => &mut self.form.urgency,
            InputFieldId::AddKeyword => &mut self.form.add_keyword,
            InputFieldId::AddPerson => &mut self.form.add_person,
            InputFieldId::Copyright => &mut self.form.copyright,
            InputFieldId::Creator => &mut self.form.creator,
            InputFieldId::RightsUsageTerms => &mut self.form.rights_usage_terms,
            InputFieldId::WebStatement => &mut self.form.web_statement,
            InputFieldId::Credit => &mut self.form.credit,
            InputFieldId::Source => &mut self.form.source,
            InputFieldId::Event => &mut self.form.event,
            InputFieldId::Instructions => &mut self.form.instructions,
            InputFieldId::JobId => &mut self.form.job_id,
            InputFieldId::CaptionWriter => &mut self.form.caption_writer,
            InputFieldId::CreatorJobTitle => &mut self.form.creator_job_title,
            InputFieldId::OrganisationInImage => &mut self.form.organisation_in_image,
            InputFieldId::DigitalImageGuid => &mut self.form.digital_image_guid,
            InputFieldId::ImageSupplierImageId => &mut self.form.image_supplier_image_id,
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
            InputFieldId::KeywordFilter => &mut self.keyword_filter_buf,
            InputFieldId::NewKeywordCategory => &mut self.new_kw_cat,
            InputFieldId::NewKeywordTag => &mut self.new_kw_tag,
            InputFieldId::IngestSubfolder => &mut self.ingest_subfolder_buf,
            InputFieldId::IngestRenamePattern => &mut self.ingest_rename_buf,
            InputFieldId::IngestStartSeq => &mut self.ingest_start_seq_buf,
            InputFieldId::UploadDestName => &mut self.upload_dest_name_buf,
            InputFieldId::UploadTarget => &mut self.upload_target_buf,
            InputFieldId::UploadUsername => &mut self.upload_username_buf,
            InputFieldId::UploadPassword => &mut self.upload_password_buf,
            InputFieldId::NewVersionName => &mut self.new_version_name_buf,
            InputFieldId::SliderNumeric(_) => &mut self.slider_numeric_buf,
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
                | InputFieldId::KeywordFilter
                | InputFieldId::NewKeywordCategory
                | InputFieldId::NewKeywordTag
                | InputFieldId::IngestSubfolder
                | InputFieldId::IngestRenamePattern
                | InputFieldId::IngestStartSeq
                | InputFieldId::UploadDestName
                | InputFieldId::UploadTarget
                | InputFieldId::UploadUsername
                | InputFieldId::UploadPassword
                | InputFieldId::NewVersionName
                | InputFieldId::SliderNumeric(_)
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

        let has_valid_layer = self
            .selected_layer_id
            .is_some_and(|lid| self.current_edits().layers.iter().any(|l| l.id == lid));
        if has_valid_layer
            && let Some(lid) = self.selected_layer_id
        {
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
            self.selected_layer_id = None;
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
        self.brush_painting = kind == MaskKind::Brush;
        if kind == MaskKind::Brush {
            self.status_message =
                format!("{name} created — drag on photo to paint (works zoomed in, [/] size, X erase)");
        } else {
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
            InputFieldId::Event,
            InputFieldId::Copyright,
            InputFieldId::Creator,
            InputFieldId::RightsUsageTerms,
        ];
        if self.expand_editorial_extra || self.mode == ViewMode::Caption {
            fields.extend([
                InputFieldId::Title,
                InputFieldId::ExtendedDescription,
                InputFieldId::DateCreated,
                InputFieldId::Urgency,
                InputFieldId::Instructions,
                InputFieldId::JobId,
                InputFieldId::CaptionWriter,
                InputFieldId::CreatorJobTitle,
                InputFieldId::OrganisationInImage,
                InputFieldId::WebStatement,
                InputFieldId::DigitalImageGuid,
                InputFieldId::ImageSupplierImageId,
            ]);
        }
        if self.expand_contact || self.mode == ViewMode::Caption {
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
        if self.expand_loc_created || self.mode == ViewMode::Caption {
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
        let groups: &[&[InputFieldId]] = &[
            &[InputFieldId::NewVarKey, InputFieldId::NewVarValue],
            &[InputFieldId::NewKeywordCategory, InputFieldId::NewKeywordTag],
            &[
                InputFieldId::RenamePattern,
                InputFieldId::RenameFind,
                InputFieldId::RenameReplace,
                InputFieldId::RenameStartSeq,
                InputFieldId::RenameRecipeName,
            ],
            &[
                InputFieldId::ExportFilenamePattern,
                InputFieldId::ExportWatermarkText,
                InputFieldId::ExportPresetName,
            ],
            &[
                InputFieldId::IngestSubfolder,
                InputFieldId::IngestRenamePattern,
                InputFieldId::IngestStartSeq,
            ],
            &[
                InputFieldId::UploadDestName,
                InputFieldId::UploadTarget,
                InputFieldId::UploadUsername,
                InputFieldId::UploadPassword,
            ],
        ];
        for group in groups {
            if let Some(pos) = group.iter().position(|&id| id == current) {
                let next = if backwards {
                    if pos == 0 { group.len() - 1 } else { pos - 1 }
                } else {
                    (pos + 1) % group.len()
                };
                let next_id = group[next];
                self.active_input = Some(next_id);
                if next_id.supports_variables() {
                    self.variable_target_field = next_id;
                }
                return;
            }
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
            if next_id.supports_variables() {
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
        if id.supports_variables() {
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

        // Global Cmd/Ctrl+Q quits cleanly (flushes edits synchronously!)
        if mods.primary && !mods.alt && !mods.shift && key.eq_ignore_ascii_case("q") {
            if self.mode == ViewMode::Edit {
                self.flush_current_edits_sync();
            } else if self.form.dirty {
                self.apply_form_to_selection(false, cx);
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

        // Global Cmd/Ctrl+Shift+P (Copy Previous Photo Metadata) & Alt+N (Fix Next Issue) work even while typing!
        if mods.primary && mods.shift && !mods.alt && key.eq_ignore_ascii_case("p") {
            self.copy_previous_photo_metadata(cx);
            return;
        }
        if mods.alt && !mods.primary && !mods.shift && key.eq_ignore_ascii_case("n") {
            self.jump_to_next_metadata_issue(window, cx);
            return;
        }
        // Global Cmd/Ctrl+1..9 applies metadata template even while typing in Caption Workspace!
        if mods.primary && !mods.alt && !mods.shift && key.len() == 1 {
            if let Some(d) = key.chars().next().and_then(|c| c.to_digit(10))
                && (1..=9).contains(&d)
            {
                let slot = (d - 1) as usize;
                if slot < self.templates.len() {
                    self.apply_template_to_selection(slot, cx);
                    return;
                }
            }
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
                        self.form.mark_touched(field_id);
                    } else if field_id == InputFieldId::Search {
                        self.prune_selection_to_visible(window);
                    } else if matches!(
                        field_id,
                        InputFieldId::RenamePattern
                            | InputFieldId::RenameFind
                            | InputFieldId::RenameReplace
                            | InputFieldId::RenameStartSeq
                    ) {
                        self.sync_rename_recipe_from_inputs();
                        self.rename_plan_dirty = true;
                    } else if matches!(
                        field_id,
                        InputFieldId::ExportFilenamePattern | InputFieldId::ExportWatermarkText
                    ) {
                        self.sync_export_preset_from_inputs();
                    } else if matches!(
                        field_id,
                        InputFieldId::IngestSubfolder
                            | InputFieldId::IngestRenamePattern
                            | InputFieldId::IngestStartSeq
                    ) {
                        self.sync_ingest_from_inputs();
                    }
                    cx.notify();
                }
                TextKeyAction::Cancel => {
                    self.active_input = None;
                    self.slider_numeric_param = None;
                    cx.notify();
                }
                TextKeyAction::Submit => {
                    self.handle_input_submit(field_id, window, cx);
                }
                TextKeyAction::SubmitAndNext { expand_vars } => {
                    if Self::is_metadata_form_field(field_id) {
                        self.save_and_next(expand_vars, window, cx);
                    } else {
                        self.handle_input_submit(field_id, window, cx);
                    }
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
        if self.show_raw_metadata_modal {
            if key == "escape" {
                self.show_raw_metadata_modal = false;
                cx.notify();
            }
            return;
        }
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
                ViewMode::Browser | ViewMode::Compare | ViewMode::Caption | ViewMode::Edit => {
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
            ShortcutAction::OpenCaption => {
                if self.mode == ViewMode::Caption {
                    self.maybe_auto_save_dirty_form(cx);
                    self.mode = ViewMode::Browser;
                    self.reset_zoom_pan();
                    cx.notify();
                } else {
                    let target = self
                        .primary_index
                        .or_else(|| self.visible_indices().first().copied());
                    if let Some(idx) = target {
                        self.open_in_caption(idx, window, cx);
                    }
                }
            }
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
                } else {
                    self.maybe_auto_save_dirty_form(cx);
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
                } else if self.wb_eyedropper_active {
                    self.wb_eyedropper_active = false;
                    self.status_message = "Cancelled WB Eyedropper".to_string();
                    cx.notify();
                } else if self.manual_face_draw_mode {
                    self.manual_face_draw_mode = false;
                    self.manual_face_drag_start = None;
                    self.manual_face_drag_curr = None;
                    cx.notify();
                } else if self.show_crop_panel && self.mode == ViewMode::Edit {
                    self.show_crop_panel = false;
                    self.crop_drag_kind = None;
                    self.reprocess_preview(window, cx);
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
                } else if self.zoom_level > 1.05 {
                    self.reset_zoom_pan();
                    self.status_message = "Zoom: Fit".to_string();
                    cx.notify();
                } else if self.mode != ViewMode::Browser {
                    if self.mode == ViewMode::Edit {
                        self.persist_current_edits_to_xmp();
                    } else {
                        self.maybe_auto_save_dirty_form(cx);
                    }
                    self.mode = ViewMode::Browser;
                    cx.notify();
                }
            }

            ShortcutAction::SetRating(r) => self.set_rating_for_selection(r, window, cx),
            ShortcutAction::SetColor(c) => self.set_color_for_selection(c, window, cx),
            ShortcutAction::ToggleRejectFlag => self.toggle_reject_for_selection(window, cx),
            ShortcutAction::FilterMinRating(r) => {
                self.star_filter_mode = StarFilterMode::AtLeast;
                self.filter_min_rating = if r == 0 || self.filter_min_rating == r {
                    0
                } else {
                    r
                };
                self.prune_selection_to_visible(window);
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
                self.prune_selection_to_visible(window);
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
                self.save_workspace_settings();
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
            ShortcutAction::CopyPreviousMetadata => self.copy_previous_photo_metadata(cx),
            ShortcutAction::FixNextMetadataIssue => self.jump_to_next_metadata_issue(window, cx),
            ShortcutAction::CopyImagePaths => self.copy_selected_image_paths(false, cx),
            ShortcutAction::PasteMetadata => {
                self.paste_copied_metadata_to_selection(cx);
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
                    self.rename_plan_dirty = true;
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

            ShortcutAction::RotateCcw => {
                if self.is_brush_cursor_active() {
                    self.brush_size = (self.brush_size - 4.0).clamp(2.0, 100.0);
                    self.status_message = format!("Brush size: {:.0}%", self.brush_size);
                    cx.notify();
                } else {
                    self.rotate_selection(3, window, cx);
                }
            }
            ShortcutAction::RotateCw => {
                if self.is_brush_cursor_active() {
                    self.brush_size = (self.brush_size + 4.0).clamp(2.0, 100.0);
                    self.status_message = format!("Brush size: {:.0}%", self.brush_size);
                    cx.notify();
                } else {
                    self.rotate_selection(1, window, cx);
                }
            }
            ShortcutAction::ToggleBeforeAfter => match self.mode {
                ViewMode::Edit if self.working.is_some() => {
                    self.show_before = !self.show_before;
                    self.reprocess_preview(window, cx);
                }
                ViewMode::Loupe | ViewMode::Caption => {
                    self.show_before = !self.show_before;
                    // Clear stale Edit preview before async decode completes!
                    if let Some(old) = self.rendered_preview.take() {
                        let _ = window.drop_image(old);
                    }
                    if let Some(idx) = self.primary_index {
                        self.ensure_preview_loaded(idx, true, window, cx);
                    }
                    cx.notify();
                }
                _ => {}
            },
            ShortcutAction::ToggleBeforeAfterSplit => {
                if self.mode == ViewMode::Edit && self.working.is_some() {
                    self.show_before_split = !self.show_before_split;
                    self.show_before = false;
                    self.status_message = if self.show_before_split {
                        "Split Before/After ON (left: Original, right: Edited)".to_string()
                    } else {
                        "Split Before/After OFF".to_string()
                    };
                    self.reprocess_preview(window, cx);
                }
            }
            ShortcutAction::ToggleClippingOverlay => {
                if self.mode == ViewMode::Edit && self.working.is_some() {
                    self.show_clipping_overlay = !self.show_clipping_overlay;
                    self.status_message = if self.show_clipping_overlay {
                        "Clipping Warnings ON (Red = blown highlights, Blue = crushed blacks)".to_string()
                    } else {
                        "Clipping Warnings OFF".to_string()
                    };
                    self.reprocess_preview(window, cx);
                }
            }
            ShortcutAction::ToggleHdrVisualize => {
                if self.mode == ViewMode::Edit && self.working.is_some() {
                    self.hdr_visualize_headroom = !self.hdr_visualize_headroom;
                    if self.hdr_visualize_headroom && !self.current_edits().hdr_enabled {
                        self.update_current_edits(|s| s.hdr_enabled = true, true, window, cx);
                        if self.scope_scale == ScopeScale::Sdr {
                            self.scope_scale = ScopeScale::HdrStops;
                        }
                    }
                    self.status_message = if self.hdr_visualize_headroom {
                        "HDR Headroom Map ON (Cyan +1, Green +2, Gold +3, Orange +4, Magenta >+4 EV)"
                            .to_string()
                    } else {
                        "HDR Headroom Map OFF".to_string()
                    };
                    self.reprocess_preview(window, cx);
                }
            }
            ShortcutAction::ToggleWbEyedropper => {
                if self.mode == ViewMode::Edit && self.working.is_some() {
                    self.wb_eyedropper_active = !self.wb_eyedropper_active;
                    self.status_message = if self.wb_eyedropper_active {
                        "WB Eyedropper active — click a neutral gray/white area on the photo".to_string()
                    } else {
                        "WB Eyedropper OFF".to_string()
                    };
                    cx.notify();
                }
            }
            ShortcutAction::ToggleCropTool => {
                if self.mode == ViewMode::Edit && self.working.is_some() {
                    self.show_crop_panel = !self.show_crop_panel;
                    self.crop_drag_kind = None;
                    self.reprocess_preview(window, cx);
                }
            }
            ShortcutAction::AutoTone => {
                if self.mode == ViewMode::Edit {
                    self.apply_auto_tone(window, cx);
                }
            }
            ShortcutAction::ResetEdits => {
                if self.mode == ViewMode::Edit && self.editing_path.is_some() {
                    self.selected_layer_id = None;
                    self.brush_painting = false;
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
                    self.save_workspace_settings();
                    cx.notify();
                } else {
                    self.adjust_zoom(0.5, cx);
                }
            }
            ShortcutAction::ZoomOutOrGridSmaller => {
                if self.mode == ViewMode::Browser {
                    self.thumb_card_width =
                        (self.thumb_card_width - 24.0).clamp(THUMB_WIDTH_MIN, THUMB_WIDTH_MAX);
                    self.save_workspace_settings();
                    cx.notify();
                } else {
                    self.adjust_zoom(-0.5, cx);
                }
            }
            ShortcutAction::ExportSelection => self.export_selected_photo(window, cx),

            ShortcutAction::ToggleSidebar => {
                self.show_sidebar = !self.show_sidebar;
                self.save_workspace_settings();
                cx.notify();
            }
            ShortcutAction::ToggleInspector => {
                self.show_inspector = !self.show_inspector;
                self.save_workspace_settings();
                cx.notify();
            }
            ShortcutAction::ToggleInfoHud => {
                self.show_loupe_hud = !self.show_loupe_hud;
                cx.notify();
            }
            ShortcutAction::ToggleFaceUi => {
                if matches!(self.mode, ViewMode::Loupe | ViewMode::Caption) {
                    self.show_face_boxes = !self.show_face_boxes;
                    self.status_message = if self.show_face_boxes {
                        "Face bounding boxes ON (click a box to name)".to_string()
                    } else {
                        "Face bounding boxes OFF".to_string()
                    };
                } else {
                    self.show_face_bar = !self.show_face_bar;
                    self.save_workspace_settings();
                }
                cx.notify();
            }
            ShortcutAction::CycleScopeMode => {
                self.scope_mode = match self.scope_mode {
                    ScopeMode::Waveform => ScopeMode::Parade,
                    ScopeMode::Parade => ScopeMode::Vectorscope,
                    ScopeMode::Vectorscope => ScopeMode::Histogram,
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
                    self.save_workspace_settings();
                    self.status_message = format!("Sorted by {}", self.sort_field.label());
                    cx.notify();
                }
            }
            ShortcutAction::SortBySimilarity => {
                self.activate_similarity_sort(window, cx);
            }
            ShortcutAction::ToggleSortDirection => {
                self.sort_ascending = !self.sort_ascending;
                self.save_workspace_settings();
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
                    self.flush_current_edits_sync();
                } else if self.form.dirty {
                    self.apply_form_to_selection(false, cx);
                }
                cx.quit();
            }
        }
    }

    fn handle_input_submit(
        &mut self,
        field_id: InputFieldId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match field_id {
            InputFieldId::AddKeyword => {
                let raw = self.form.add_keyword.value.clone();
                for part in raw.split(',') {
                    self.form.add_keyword_in_form(part);
                }
                self.form.add_keyword.clear();
                cx.notify();
            }
            InputFieldId::AddPerson => {
                let raw = self.form.add_person.value.clone();
                for part in raw.split(',') {
                    self.form.add_person_in_form(part);
                }
                self.form.add_person.clear();
                cx.notify();
            }
            InputFieldId::RenameFaceCluster(cid) => {
                let name = self.face_rename_buf.value.clone();
                let surviving = self.face_db.rename_cluster(cid, &name);
                if surviving != cid {
                    if self.filter_face_cluster == Some(cid) {
                        self.filter_face_cluster = Some(surviving);
                    }
                    self.face_avatars.remove(&cid);
                }
                if let Some(dir) = &self.current_dir {
                    let _ = self.face_db.save(dir);
                }
                self.active_input = None;
                self.status_message = if name.trim().is_empty() {
                    "Cleared face cluster name".to_string()
                } else if surviving != cid {
                    format!("Merged into existing person '{}'", name.trim())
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
                    if let Some(edit_idx) = self.editing_template_index.take()
                        && let Some(existing) = self.templates.get_mut(edit_idx)
                    {
                        let prev_hl_mode = existing.headline_mode;
                        let prev_desc_mode = existing.description_mode;
                        let prev_kw_append = existing.append_keywords;
                        let prev_p_append = existing.append_persons;
                        *existing = MetadataTemplate::from_metadata(name.clone(), &snap);
                        existing.headline_mode = prev_hl_mode;
                        existing.description_mode = prev_desc_mode;
                        existing.append_keywords = prev_kw_append;
                        existing.append_persons = prev_p_append;
                        self.status_message = format!("Updated metadata template '{name}'");
                    } else {
                        let tpl = MetadataTemplate::from_metadata(name.clone(), &snap);
                        self.templates.push(tpl);
                        self.status_message = format!("Saved metadata template '{name}'");
                    }
                    save_templates(&self.templates);
                    self.new_template_name.clear();
                }
                cx.notify();
            }
            InputFieldId::NewVersionName => {
                let name = self.new_version_name_buf.value.trim().to_string();
                let label = if name.is_empty() {
                    format!("Version {}", self.current_edits().versions.len() + 1)
                } else {
                    name
                };
                self.update_current_edits(
                    |s| {
                        s.save_named_version(label.clone());
                    },
                    true,
                    window,
                    cx,
                );
                self.new_version_name_buf.clear();
                self.active_input = None;
                self.status_message = format!("Saved Develop snapshot '{label}'");
                cx.notify();
            }
            InputFieldId::SliderNumeric(param) => {
                let cleaned = self
                    .slider_numeric_buf
                    .value
                    .trim()
                    .trim_end_matches(['%', '°']);
                if let Ok(val) = cleaned.parse::<f32>() {
                    self.set_slider_value(param, val, true, window, cx);
                    self.status_message = format!("Set {} to {}", param.label(), param.format_value(val));
                }
                self.slider_numeric_param = None;
                self.active_input = None;
                cx.notify();
            }
            InputFieldId::RenamePattern
            | InputFieldId::RenameFind
            | InputFieldId::RenameReplace
            | InputFieldId::RenameStartSeq => {
                self.sync_rename_recipe_from_inputs();
                self.rename_plan_dirty = true;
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
            InputFieldId::KeywordFilter => {
                self.active_input = None;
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
    // UI Helpers (Text Box with Selection Highlight, Masking & Inline `{` Autocomplete)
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
        let masked = id == InputFieldId::UploadPassword;
        let is_mixed = self.form.is_multi && self.form.mixed.contains(&id) && buf.value.is_empty();
        let is_empty = buf.value.is_empty();

        // Inline `{` variable autocomplete suggestions when typing `{...` in any variable-capable field
        let brace_suggestions: Vec<String> = if focused && id.supports_variables() {
            if let Some(prefix) = buf.active_brace_prefix() {
                let p_low = prefix.to_ascii_lowercase();
                let mut matches: Vec<String> = self
                    .custom_vars
                    .keys()
                    .map(|k| format!("{{{k}}}"))
                    .chain(VARIABLE_CATALOG.iter().map(|d| d.token.to_string()))
                    .filter(|tok| {
                        p_low.is_empty() || tok.to_ascii_lowercase().contains(&p_low)
                    })
                    .take(6)
                    .collect();
                matches.dedup();
                matches
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        };

        let (seg_before, seg_sel, seg_after) = buf.display_segments(masked);
        let effective_placeholder = if is_mixed {
            "<Multiple Values>"
        } else {
            placeholder
        };

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(3.0))
            .child(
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
                    } else if is_mixed {
                        rgb(0x4b4230)
                    } else {
                        rgb(BORDER_SUBTLE)
                    })
                    .text_xs()
                    .text_color(if is_mixed && !focused {
                        rgb(ACCENT_ORANGE)
                    } else if is_empty && !focused {
                        rgb(TEXT_MUTED)
                    } else {
                        rgb(TEXT_PRIMARY)
                    })
                    .cursor_text()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |app, _, _, cx| {
                            app.active_input = Some(id);
                            if id.supports_variables() {
                                app.variable_target_field = id;
                            }
                            cx.notify();
                        }),
                    )
                    .child(if !focused {
                        div()
                            .w_full()
                            .child(if is_empty {
                                effective_placeholder.to_string()
                            } else if masked {
                                "•".repeat(buf.value.chars().count())
                            } else {
                                buf.value.clone()
                            })
                            .into_any_element()
                    } else if !seg_sel.is_empty() {
                        // Crisp blue selection highlight when text is selected (Cmd+A / Shift+Arrows)
                        div()
                            .w_full()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .when(!seg_before.is_empty(), |d| d.child(seg_before))
                            .child(
                                div()
                                    .bg(rgb(0x2b579a))
                                    .text_color(rgb(0xffffff))
                                    .rounded(px(2.0))
                                    .child(seg_sel),
                            )
                            .when(!seg_after.is_empty(), |d| d.child(seg_after))
                            .into_any_element()
                    } else {
                        div()
                            .w_full()
                            .child(if masked {
                                buf.display_masked_with_caret(true)
                            } else {
                                buf.display_with_caret(true)
                            })
                            .into_any_element()
                    }),
            )
            .when(!brace_suggestions.is_empty(), |col| {
                col.child(
                    div()
                        .w_full()
                        .px_1p5()
                        .py_1()
                        .rounded_sm()
                        .bg(rgb(0x1f2430))
                        .border_1()
                        .border_color(rgb(0x3b4a68))
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .children(brace_suggestions.into_iter().enumerate().map(|(si, tok)| {
                            let tok_click = tok.clone();
                            div()
                                .id(ElementId::Name(SharedString::from(format!(
                                    "brace-sug-{id:?}-{si}"
                                ))))
                                .px_1p5()
                                .py(px(2.0))
                                .rounded_sm()
                                .bg(rgb(0x28354e))
                                .hover(|s| s.bg(rgb(ACCENT_BLUE)).text_color(rgb(0xffffff)))
                                .text_xs()
                                .text_color(rgb(0x93c5fd))
                                .cursor_pointer()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |app, _, _, cx| {
                                        app.variable_target_field = id;
                                        app.insert_variable_token(&tok_click, cx);
                                    }),
                                )
                                .child(tok)
                        })),
                )
            })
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
                                "tb-mode-caption",
                                icons::META_FILTER_CIRCLE,
                                "Caption Workspace (Shift+C)",
                                self.mode == ViewMode::Caption,
                                Box::new(|app, window, cx| {
                                    if let Some(idx) = app
                                        .primary_index
                                        .or_else(|| app.visible_indices().first().copied())
                                    {
                                        app.open_in_caption(idx, window, cx);
                                    }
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
                                        cx.listener(|app, ev: &MouseDownEvent, window, cx| {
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
                                                app.prune_selection_to_visible(window);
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
                            // Star filter operator toggle (`≥` / `=` / `0★`)
                            .child(
                                div()
                                    .id("tb-star-filter-mode")
                                    .ml(px(4.0))
                                    .px(px(4.0))
                                    .py(px(1.0))
                                    .rounded_sm()
                                    .bg(if self.star_filter_mode != StarFilterMode::AtLeast {
                                        rgb(TB_PILL_ACTIVE)
                                    } else {
                                        rgb(0x232328)
                                    })
                                    .hover(|s| s.bg(rgb(TB_PILL_HOVER)))
                                    .text_xs()
                                    .text_color(if self.star_filter_mode != StarFilterMode::AtLeast {
                                        rgb(0x93c5fd)
                                    } else {
                                        rgb(TEXT_MUTED)
                                    })
                                    .cursor_pointer()
                                    .tooltip(make_tooltip("Star filter mode: ≥ At Least / = Exact / 0★ Unrated"))
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.star_filter_mode = app.star_filter_mode.next();
                                        if app.star_filter_mode == StarFilterMode::Unrated {
                                            app.filter_min_rating = 0;
                                        }
                                        app.prune_selection_to_visible(window);
                                        cx.notify();
                                    }))
                                    .child(self.star_filter_mode.badge()),
                            )
                            // Contiguous 5-slot star rating strip (click to toggle or drag across 0..=5 stars)
                            .child(
                                div()
                                    .id("tb-star-filter-strip")
                                    .ml(px(2.0))
                                    .h(px(26.0))
                                    .relative()
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|app, ev: &MouseDownEvent, window, cx| {
                                            cx.stop_propagation();
                                            app.toolbar_popover = ToolbarPopover::None;
                                            if app.star_filter_mode == StarFilterMode::Unrated {
                                                app.star_filter_mode = StarFilterMode::AtLeast;
                                            }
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
                                            app.prune_selection_to_visible(window);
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
                    .child(pop_item(
                        "pop-f-pair",
                        "Stack RAW+JPEG Pairs".to_string(),
                        "",
                        self.pair_raw_jpeg,
                        Box::new(|app, window, cx| {
                            app.pair_raw_jpeg = !app.pair_raw_jpeg;
                            app.save_workspace_settings();
                            app.prune_selection_to_visible(window);
                            app.status_message = if app.pair_raw_jpeg {
                                "RAW+JPEG Pair Stacking ON (ratings/metadata/trash sync to both)"
                                    .to_string()
                            } else {
                                "RAW+JPEG Pair Stacking OFF".to_string()
                            };
                            cx.notify();
                        }),
                    ))
                    .child(pop_item(
                        "pop-f-autosave",
                        "Auto-Save Dirty Metadata".to_string(),
                        "",
                        self.auto_save_metadata,
                        Box::new(|app, _, cx| {
                            app.auto_save_metadata = !app.auto_save_metadata;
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

        let tech_row = |id_suffix: &'static str,
                        label: &'static str,
                        val: Option<String>,
                        cx: &mut Context<Self>| {
            val.map(|v| {
                let v_copy = v.clone();
                div()
                    .id(ElementId::Name(SharedString::from(format!("tech-{id_suffix}"))))
                    .flex()
                    .justify_between()
                    .gap_2()
                    .px(px(2.0))
                    .rounded_sm()
                    .text_xs()
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(0x26262c)))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(v_copy.clone()));
                        app.status_message = format!("Copied {label}: {v_copy}");
                        cx.notify();
                    }))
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

        let res_str = tech.oriented_resolution(None);
        let c2pa_str = if tech.has_c2pa {
            let mut parts = Vec::new();
            if let Some(ref generator) = tech.c2pa_claim_generator {
                parts.push(generator.clone());
            } else {
                parts.push("Present".to_string());
            }
            if tech.c2pa_edited {
                parts.push("Edited".to_string());
            }
            Some(parts.join(" · "))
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
                                    )
                                    .child(
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "unpin-fav-{i}"
                                            ))))
                                            .px_1()
                                            .rounded_sm()
                                            .text_xs()
                                            .text_color(rgb(TEXT_MUTED))
                                            .hover(|s| s.text_color(rgb(0xe5484d)))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                cx.stop_propagation();
                                                if i < app.favorites.len() {
                                                    app.favorites.remove(i);
                                                    save_favorites(&app.favorites);
                                                    cx.notify();
                                                }
                                            }))
                                            .child("×"),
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
                                .child(scope_tab("sc-vec", "Vec", ScopeMode::Vectorscope, cx))
                                .child(scope_tab("sc-hist", "Hist", ScopeMode::Histogram, cx)),
                        )
                        // Scope dynamic-range scale: SDR (0-100%) | +Stops (EDR headroom) | PQ Nits (ST 2084)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .children(ScopeScale::ALL.into_iter().map(|sc_scale| {
                                    let active = self.scope_scale == sc_scale;
                                    div()
                                        .id(ElementId::Name(SharedString::from(format!(
                                            "sc-scale-{sc_scale:?}"
                                        ))))
                                        .flex_1()
                                        .py(px(1.0))
                                        .rounded_sm()
                                        .flex()
                                        .justify_center()
                                        .text_size(px(9.5))
                                        .cursor_pointer()
                                        .bg(if active {
                                            if sc_scale == ScopeScale::Sdr {
                                                rgb(BG_CARD_HOVER)
                                            } else {
                                                rgb(0x1f3652)
                                            }
                                        } else {
                                            rgb(BG_SIDEBAR)
                                        })
                                        .border_1()
                                        .border_color(if active && sc_scale != ScopeScale::Sdr {
                                            rgb(0x38bdf8)
                                        } else {
                                            rgb(0x282830)
                                        })
                                        .text_color(if active {
                                            if sc_scale == ScopeScale::Sdr {
                                                rgb(TEXT_PRIMARY)
                                            } else {
                                                rgb(0x7dd3fc)
                                            }
                                        } else {
                                            rgb(TEXT_MUTED)
                                        })
                                        .on_click(cx.listener(move |app, _, window, cx| {
                                            app.scope_scale = sc_scale;
                                            if app.mode == ViewMode::Edit && app.working.is_some() {
                                                app.reprocess_preview(window, cx);
                                            } else {
                                                app.refresh_scope_from_selection(window);
                                                cx.notify();
                                            }
                                        }))
                                        .child(sc_scale.label())
                                })),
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
                        // Scale legend + live HDR peak telemetry
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .text_size(px(9.5))
                                .child(
                                    div()
                                        .text_color(if self.hdr_stats.peak_stops > 0.05 {
                                            rgb(0x7dd3fc)
                                        } else {
                                            rgb(TEXT_MUTED)
                                        })
                                        .child(if self.hdr_stats.peak_stops > 0.05 {
                                            format!(
                                                "Peak +{:.1} EV ({:.0} nits)",
                                                self.hdr_stats.peak_stops,
                                                self.hdr_stats.peak_nits
                                            )
                                        } else {
                                            format!(
                                                "Peak {:.0} nits (SDR)",
                                                self.hdr_stats.peak_nits
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .text_color(rgb(TEXT_MUTED))
                                        .child(if self.hdr_stats.hdr_pixel_pct >= 0.1 {
                                            format!("{:.1}% HDR", self.hdr_stats.hdr_pixel_pct)
                                        } else {
                                            match self.scope_scale {
                                                ScopeScale::Sdr => "0-100%".to_string(),
                                                ScopeScale::HdrStops => "203 nit | +4 EV".to_string(),
                                                ScopeScale::HdrPqNits => "0-10k nits".to_string(),
                                            }
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .mb(px(2.0))
                                        .child(
                                            div()
                                                .text_size(px(10.0))
                                                .text_color(rgb(TEXT_MUTED))
                                                .child("TECHNICAL EXIF (click to copy)"),
                                        )
                                        .child(
                                            div()
                                                .id("btn-open-raw-meta-json")
                                                .px_1p5()
                                                .py(px(1.0))
                                                .rounded_sm()
                                                .bg(rgb(BG_CARD))
                                                .border_1()
                                                .border_color(rgb(BORDER_SUBTLE))
                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                .text_size(px(10.0))
                                                .text_color(rgb(0x93c5fd))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|app, _, _, cx| {
                                                    app.show_raw_metadata_modal = true;
                                                    cx.notify();
                                                }))
                                                .child("Raw JSON"),
                                        ),
                                )
                                .children(tech_row("camera", "Camera", tech.camera, cx))
                                .children(tech_row("serial", "Serial No.", tech.serial_number, cx))
                                .children(tech_row("fw", "Firmware", tech.software, cx))
                                .children(tech_row("lens", "Lens", tech.lens, cx))
                                .children(tech_row("lens-id", "Lens ID", tech.lens_id, cx))
                                .children(tech_row("captured", "Captured", tech.captured, cx))
                                .children(tech_row("modified", "Modified", tech.modified, cx))
                                .children(tech_row("fl", "Focal Length", tech.focal_length, cx))
                                .children(tech_row("fl35", "35mm Eq.", tech.focal_length_35mm, cx))
                                .children(tech_row("ap", "Aperture", tech.aperture, cx))
                                .children(tech_row("shutter", "Shutter", tech.shutter, cx))
                                .children(tech_row("ev", "EV Comp.", tech.exposure_bias, cx))
                                .children(tech_row("iso", "ISO", tech.iso.map(|v| v.to_string()), cx))
                                .children(tech_row("wb", "White Bal.", tech.white_balance, cx))
                                .children(tech_row("meter", "Metering", tech.metering_mode, cx))
                                .children(tech_row("prog", "Program", tech.exposure_program, cx))
                                .children(tech_row("flash", "Flash", tech.flash, cx))
                                .children(tech_row(
                                    "sc",
                                    "Shutter Count",
                                    tech.shutter_count.map(|v| v.to_string()),
                                    cx,
                                ))
                                .children(tech_row(
                                    "temp",
                                    "Camera Temp.",
                                    tech.camera_temperature.map(|t| format!("{t} °C")),
                                    cx,
                                ))
                                .children(tech_row("res", "Resolution", res_str, cx))
                                .children(tech_row(
                                    "bits",
                                    "Bit Depth",
                                    tech.bit_depth.map(|b| format!("{b}-bit")),
                                    cx,
                                ))
                                .children(tech_row("cs", "Color Space", tech.color_space, cx))
                                .children(tech_row("size", "File Size", size_str, cx))
                                .children(tech_row("c2pa", "C2PA", c2pa_str, cx)),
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
                        app.save_workspace_settings();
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
                            app.save_workspace_settings();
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
                        let merging = self.merge_source_cluster.is_some();
                        row.child(
                            div()
                                .id("btn-faces-merge")
                                .px_1p5()
                                .py_1()
                                .rounded_md()
                                .bg(if merging {
                                    rgb(0x283a56)
                                } else {
                                    rgb(0x1b1b1e)
                                })
                                .hover(|s| s.bg(rgb(0x28282f)))
                                .cursor_pointer()
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap(px(4.0))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    if app.merge_source_cluster.take().is_some() {
                                        app.status_message = "Cancelled face merge".to_string();
                                    } else if let Some(cid) = app.filter_face_cluster {
                                        app.merge_source_cluster = Some(cid);
                                        app.status_message =
                                            "Click another face group to merge into it".to_string();
                                    } else {
                                        app.merge_source_cluster = Some(0);
                                        app.status_message =
                                            "Merge mode: click source face group, then target group"
                                                .to_string();
                                    }
                                    cx.notify();
                                }))
                                .child(icons::icon(
                                    icons::VIEW_COMPARE,
                                    20.0,
                                    if merging { ACCENT_BLUE } else { TEXT_PRIMARY },
                                ))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(if merging {
                                            rgb(0x93c5fd)
                                        } else {
                                            rgb(TEXT_SECONDARY)
                                        })
                                        .child(if merging { "Merging" } else { "Merge" }),
                                ),
                        )
                        .child(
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
                                .on_click(cx.listener(|app, _, window, cx| {
                                    app.merge_source_cluster = None;
                                    if app.filter_face_cluster.take().is_some() {
                                        app.prune_selection_to_visible(window);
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
                                .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child("Restore")),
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
                                    .border_color(if self.merge_source_cluster == Some(cid) {
                                        rgb(ACCENT_ORANGE)
                                    } else if is_filtered {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(0x2a2a31)
                                    })
                                    .relative()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |app, _, window, cx| {
                                        if let Some(src) = app.merge_source_cluster {
                                            if src == 0 {
                                                app.merge_source_cluster = Some(cid);
                                                app.status_message =
                                                    "Now click the destination face group to merge into"
                                                        .to_string();
                                            } else if src == cid {
                                                app.merge_source_cluster = None;
                                                app.status_message =
                                                    "Cancelled face merge".to_string();
                                            } else {
                                                app.face_db.merge_clusters(src, cid);
                                                if app.filter_face_cluster == Some(src) {
                                                    app.filter_face_cluster = Some(cid);
                                                }
                                                app.merge_source_cluster = None;
                                                if let Some(d) = &app.current_dir {
                                                    let _ = app.face_db.save(d);
                                                }
                                                app.status_message =
                                                    "Merged face groups".to_string();
                                            }
                                            cx.notify();
                                            return;
                                        }
                                        app.filter_face_cluster =
                                            if app.filter_face_cluster == Some(cid) {
                                                None
                                            } else {
                                                Some(cid)
                                            };
                                        app.prune_selection_to_visible(window);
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
                        app.save_workspace_settings();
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
            .track_scroll(&self.browser_scroll_handle)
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
                        let is_rejected = meta.map(|m| m.rejected).unwrap_or(false);
                        let color_label = meta.map(|m| m.color_label).unwrap_or(ColorLabel::None);
                        let has_meta = meta
                            .map(|m| m.has_descriptive_content())
                            .unwrap_or(false);
                        let is_paired_raw = self.is_paired_raw_card(idx);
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
                                    // Optional top-left format badge (+ RAW+JPG pair / REJ pill)
                                    .when(self.show_format_badge || is_paired_raw || is_rejected, |box_el| {
                                        box_el.child(
                                            div()
                                                .absolute()
                                                .top(px(5.0))
                                                .left(px(5.0))
                                                .flex()
                                                .items_center()
                                                .gap(px(3.0))
                                                .when(self.show_format_badge || is_paired_raw, |row| {
                                                    row.child(
                                                        div()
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
                                                            .child(if is_paired_raw {
                                                                format!("{}+JPG", entry.extension)
                                                            } else {
                                                                entry.extension.clone()
                                                            }),
                                                    )
                                                })
                                                .when(is_rejected, |row| {
                                                    row.child(
                                                        div()
                                                            .px_1p5()
                                                            .py(px(1.0))
                                                            .rounded_sm()
                                                            .bg(rgba(0xe5484de6))
                                                            .text_color(rgb(0xffffff))
                                                            .text_xs()
                                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                                            .child("REJ"),
                                                    )
                                                }),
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
                    .when_some(self.current_meta_write_error(), |row, err| {
                        row.child(
                            div()
                                .id("browser-meta-err-pill")
                                .px_1p5()
                                .py(px(1.0))
                                .rounded_sm()
                                .bg(rgb(0x4a1d1f))
                                .border_1()
                                .border_color(rgb(0xe5484d))
                                .text_color(rgb(0xfecaca))
                                .cursor_pointer()
                                .whitespace_nowrap()
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.clear_meta_write_error();
                                    cx.notify();
                                }))
                                .child(format!("⚠ {err} (dismiss)")),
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
        let cur_rejected = primary_meta.map(|m| m.rejected).unwrap_or(false);
        let cur_color = primary_meta
            .map(|m| m.color_label)
            .unwrap_or(ColorLabel::None);
        let (folder_kws, folder_persons) = self.folder_autocomplete_lists();
        let suggested_kws: Vec<String> = folder_kws
            .into_iter()
            .filter(|k| !self.form.keywords.iter().any(|ek| ek.eq_ignore_ascii_case(k)))
            .take(8)
            .collect();
        let suggested_persons: Vec<String> = folder_persons
            .into_iter()
            .filter(|p| !self.form.person_shown.iter().any(|ep| ep.eq_ignore_ascii_case(p)))
            .take(8)
            .collect();
        let live_headline_preview = if self.form.headline.value.contains('{') {
            Some(self.resolve_preview_for_primary(&self.form.headline.value))
        } else {
            None
        };
        let live_desc_preview = if self.form.description.value.contains('{') {
            Some(self.resolve_preview_for_primary(&self.form.description.value))
        } else {
            None
        };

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
                            .child(
                                div()
                                    .id("btn-meta-reject")
                                    .px_1p5()
                                    .py(px(1.0))
                                    .rounded_sm()
                                    .text_xs()
                                    .cursor_pointer()
                                    .bg(if cur_rejected {
                                        rgb(0x991b1b)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .border_1()
                                    .border_color(if cur_rejected {
                                        rgb(0xe5484d)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .text_color(if cur_rejected {
                                        rgb(0xffffff)
                                    } else {
                                        rgb(TEXT_MUTED)
                                    })
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.toggle_reject_for_selection(window, cx);
                                    }))
                                    .child(if cur_rejected { "REJ" } else { "✕" }),
                            )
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
                                    app.paste_copied_metadata_to_selection(cx);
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
                            "Batch mode ({sel_count} photos): only edited fields & added/removed tags apply to all selected."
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
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .id("btn-open-caption-desk")
                                    .px_1p5()
                                    .py(px(1.0))
                                    .rounded_sm()
                                    .bg(rgb(BG_CARD))
                                    .border_1()
                                    .border_color(rgb(BORDER_SUBTLE))
                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                    .text_xs()
                                    .text_color(rgb(0x93c5fd))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        if let Some(idx) = app.primary_index {
                                            app.open_in_caption(idx, window, cx);
                                        }
                                    }))
                                    .child("Caption Desk"),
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
            .when_some(live_headline_preview, |col, resolved| {
                col.child(
                    div()
                        .px_2()
                        .py(px(3.0))
                        .rounded_sm()
                        .bg(rgb(0x182234))
                        .border_1()
                        .border_color(rgb(0x283e63))
                        .text_xs()
                        .text_color(rgb(0xbfdbfe))
                        .child(format!("Preview: {resolved}")),
                )
            })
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
            .when_some(live_desc_preview, |col, resolved| {
                col.child(
                    div()
                        .px_2()
                        .py(px(3.0))
                        .rounded_sm()
                        .bg(rgb(0x182234))
                        .border_1()
                        .border_color(rgb(0x283e63))
                        .text_xs()
                        .text_color(rgb(0xbfdbfe))
                        .child(format!("Preview: {resolved}")),
                )
            })
            // Keywords chips + add input
            .child(field_header("Keywords", None, cx))
            .when(!self.form.keywords.is_empty(), |col| {
                col.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .children(self.form.keywords.iter().enumerate().map(|(i, kw)| {
                            let kw_rm = kw.clone();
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
                                            app.form.remove_keyword_in_form(&kw_rm);
                                            cx.notify();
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
            .when(!suggested_kws.is_empty(), |col| {
                col.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .children(suggested_kws.iter().enumerate().map(|(i, skw)| {
                            let skw_add = skw.clone();
                            div()
                                .id(ElementId::Name(SharedString::from(format!("sug-kw-{i}"))))
                                .px_1p5()
                                .py(px(1.0))
                                .rounded_full()
                                .bg(rgb(0x1f232b))
                                .border_1()
                                .border_color(rgb(0x2e3542))
                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                .text_xs()
                                .text_color(rgb(TEXT_SECONDARY))
                                .cursor_pointer()
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    app.form.add_keyword_in_form(&skw_add);
                                    cx.notify();
                                }))
                                .child(format!("+ {skw}"))
                        })),
                )
            })
            // Person Shown chips + add input
            .child(field_header("Person Shown", None, cx))
            .when(!self.form.person_shown.is_empty(), |col| {
                col.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .children(self.form.person_shown.iter().enumerate().map(|(i, person)| {
                            let person_rm = person.clone();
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
                                            app.form.remove_person_in_form(&person_rm);
                                            cx.notify();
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
            .when(!suggested_persons.is_empty(), |col| {
                col.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .children(suggested_persons.iter().enumerate().map(|(i, sp)| {
                            let sp_add = sp.clone();
                            div()
                                .id(ElementId::Name(SharedString::from(format!("sug-per-{i}"))))
                                .px_1p5()
                                .py(px(1.0))
                                .rounded_full()
                                .bg(rgb(0x221e32))
                                .border_1()
                                .border_color(rgb(0x3f3366))
                                .hover(|s| s.bg(rgb(0x2e2845)))
                                .text_xs()
                                .text_color(rgb(0xc4b5fd))
                                .cursor_pointer()
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    app.form.add_person_in_form(&sp_add);
                                    cx.notify();
                                }))
                                .child(format!("+ {sp}"))
                        })),
                )
            })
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
            // Collapsible: Editorial Details (Event, Instructions, Job ID, Caption Writer, Creator Job Title)
            .child(
                div()
                    .id("toggle-editorial-extra")
                    .mt_1()
                    .py_1()
                    .text_xs()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(rgb(TEXT_PRIMARY))
                    .cursor_pointer()
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.expand_editorial_extra = !app.expand_editorial_extra;
                        cx.notify();
                    }))
                    .child(if self.expand_editorial_extra {
                        "▾ Editorial & Wire Details"
                    } else {
                        "▸ Editorial & Wire Details"
                    }),
            )
            .when(self.expand_editorial_extra, |col| {
                col.child(
                    div()
                        .pl_2()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(self.render_text_box(
                            InputFieldId::Title,
                            &self.form.title,
                            "Title / Object Name (dc:title)",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::ExtendedDescription,
                            &self.form.extended_description,
                            "Extended Description / Accessibility Alt Text",
                            true,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::DateCreated,
                            &self.form.date_created,
                            "Date Created (ISO 8601 e.g. 2026-06-15T14:30:00+02:00)",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::Urgency,
                            &self.form.urgency,
                            "Wire Urgency (1=High .. 8=Low)",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::Event,
                            &self.form.event,
                            "Event / Assignment",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::Instructions,
                            &self.form.instructions,
                            "Special Instructions / Embargo",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::JobId,
                            &self.form.job_id,
                            "Transmission Ref / Job ID",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::CaptionWriter,
                            &self.form.caption_writer,
                            "Caption Writer",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::CreatorJobTitle,
                            &self.form.creator_job_title,
                            "Creator's Job Title",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::OrganisationInImage,
                            &self.form.organisation_in_image,
                            "Organisation Shown (semicolon separated)",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::WebStatement,
                            &self.form.web_statement,
                            "Web Statement of Rights (URL)",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::DigitalImageGuid,
                            &self.form.digital_image_guid,
                            "Digital Image GUID",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::ImageSupplierImageId,
                            &self.form.image_supplier_image_id,
                            "Image Supplier Image ID (PLUS)",
                            false,
                            cx,
                        )),
                )
            })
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
                        app.form.touched_digital_source = true;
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

        let is_typing_num = self.active_input == Some(InputFieldId::SliderNumeric(param));

        div()
            .flex()
            .flex_col()
            .gap(px(1.0))
            .py(px(1.0))
            // Compact label + click-to-type numeric readout (double-click label resets)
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
                    .child(if is_typing_num {
                        div()
                            .w(px(58.0))
                            .px_1()
                            .rounded_sm()
                            .bg(rgb(BG_INPUT))
                            .border_1()
                            .border_color(rgb(ACCENT_BLUE))
                            .text_size(px(10.5))
                            .text_color(rgb(TEXT_PRIMARY))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(self.slider_numeric_buf.display_with_caret(true))
                            .into_any_element()
                    } else {
                        div()
                            .id(ElementId::Name(SharedString::from(format!(
                                "sl-val-{param:?}"
                            ))))
                            .px_1()
                            .rounded_sm()
                            .hover(|s| s.bg(rgb(0x282830)))
                            .text_size(px(11.0))
                            .line_height(px(13.0))
                            .text_color(if is_non_default {
                                rgb(TEXT_PRIMARY)
                            } else {
                                rgb(TEXT_MUTED)
                            })
                            .cursor_text()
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
                                    } else {
                                        let cur_v = app.slider_current_value(param);
                                        app.slider_numeric_buf.set_value(format!("{cur_v:.2}"));
                                        app.slider_numeric_buf.select_all();
                                        app.slider_numeric_param = Some(param);
                                        app.active_input = Some(InputFieldId::SliderNumeric(param));
                                        cx.notify();
                                    }
                                }),
                            )
                            .child(param.format_value(value))
                            .into_any_element()
                    }),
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
        let ch = self.active_curve_channel;
        let curve = *self.current_edits().curve_for_channel(ch);
        let ch_hex = ch.hex();
        let ch_fill_rgba = (ch_hex << 8) | 0x26;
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
                    let c = app.active_curve_channel;
                    app.update_current_edits(
                        |s| *s.curve_for_channel_mut(c) = target,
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
            // Channel tabs: RGB | Red | Green | Blue
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .children(CurveChannel::ALL.into_iter().map(|chan| {
                        let active = ch == chan;
                        div()
                            .id(ElementId::Name(SharedString::from(format!(
                                "tc-ch-{chan:?}"
                            ))))
                            .flex_1()
                            .py(px(1.5))
                            .rounded_sm()
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap_1()
                            .text_size(px(9.5))
                            .cursor_pointer()
                            .bg(if active {
                                rgb(0x282832)
                            } else {
                                rgb(0x19191d)
                            })
                            .border_1()
                            .border_color(if active {
                                rgb(chan.hex())
                            } else {
                                rgb(0x26262e)
                            })
                            .text_color(if active {
                                rgb(TEXT_PRIMARY)
                            } else {
                                rgb(TEXT_MUTED)
                            })
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.active_curve_channel = chan;
                                cx.notify();
                            }))
                            .child(div().size(px(6.0)).rounded_full().bg(rgb(chan.hex())))
                            .child(chan.label())
                    })),
            )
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
                                let c = app.active_curve_channel;
                                app.update_current_edits(
                                    |s| *s.curve_for_channel_mut(c) = DEFAULT_TONE_CURVE,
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
                            let c = app.active_curve_channel;
                            if ev.click_count >= 2 {
                                let default_v = DEFAULT_TONE_CURVE[idx];
                                app.update_current_edits(
                                    |s| s.curve_for_channel_mut(c)[idx] = default_v,
                                    true,
                                    window,
                                    cx,
                                );
                            } else {
                                app.drag_start_edits = Some(app.current_edits());
                                app.tone_curve_drag = Some(idx);
                                app.update_current_edits(
                                    |s| s.curve_for_channel_mut(c)[idx] = val,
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
                                            window.paint_path(path, rgba(ch_fill_rgba));
                                        }

                                        // Smooth Fritsch-Carlson monotonic cubic curve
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
                                            window.paint_path(path, rgb(ch_hex));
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

    fn commit_manual_face_drag(&mut self, cx: &mut Context<Self>) {
        let Some((x0, y0)) = self.manual_face_drag_start.take() else {
            return;
        };
        let Some((x1, y1)) = self.manual_face_drag_curr.take() else {
            return;
        };
        let x = x0.min(x1).clamp(0.0, 0.98);
        let y = y0.min(y1).clamp(0.0, 0.98);
        let w = (x1 - x0).abs().clamp(0.0, 1.0 - x);
        let h = (y1 - y0).abs().clamp(0.0, 1.0 - y);
        if w < 0.02 || h < 0.02 {
            cx.notify();
            return;
        }
        let Some(entry) = self.primary_index.and_then(|i| self.photos.get(i)) else {
            return;
        };
        let fname = entry.file_name.clone();
        let bbox = crate::faces::FaceBox { x, y, w, h };
        let cid = self.face_db.add_manual_face(fname, bbox, None);
        if let Some(d) = &self.current_dir {
            let _ = self.face_db.save(d);
        }
        self.manual_face_draw_mode = false;
        self.show_face_boxes = true;
        self.face_rename_buf.set_value("");
        self.active_input = Some(InputFieldId::RenameFaceCluster(cid));
        self.status_message = "Added manual face box — type person's name and press Enter".to_string();
        cx.notify();
    }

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
        let is_rejected = meta.map(|m| m.rejected).unwrap_or(false);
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
        let face_bounds_cell = self.edit_viewport_bounds.clone();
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

        let cluster_info: HashMap<u64, (Option<String>, usize)> = self
            .face_db
            .clusters
            .iter()
            .filter(|c| !c.ignored)
            .map(|c| (c.id, (c.name.clone(), c.face_ids.len())))
            .collect();
        let face_overlays: Vec<(u64, u64, crate::faces::FaceBox, Option<String>, usize)> =
            if (self.show_face_boxes || self.manual_face_draw_mode) && !zoomed {
                self.face_db
                    .detections
                    .iter()
                    .filter(|d| d.photo_name == entry.file_name)
                    .filter_map(|d| {
                        let (name_opt, cluster_sz) = cluster_info.get(&d.cluster_id)?;
                        Some((d.id, d.cluster_id, d.bbox, name_opt.clone(), *cluster_sz))
                    })
                    .collect()
            } else {
                Vec::new()
            };
        let manual_preview_rect = if let (Some((x0, y0)), Some((x1, y1))) =
            (self.manual_face_drag_start, self.manual_face_drag_curr)
        {
            Some((
                x0.min(x1).clamp(0.0, 1.0),
                y0.min(y1).clamp(0.0, 1.0),
                (x1 - x0).abs().clamp(0.0, 1.0),
                (y1 - y0).abs().clamp(0.0, 1.0),
            ))
        } else {
            None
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
            .cursor(if self.manual_face_draw_mode && !zoomed {
                gpui::CursorStyle::Crosshair
            } else if zoomed {
                gpui::CursorStyle::OpenHand
            } else {
                gpui::CursorStyle::PointingHand
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|app, ev: &MouseDownEvent, _, cx| {
                    app.context_menu = None;
                    if app.manual_face_draw_mode && app.zoom_level <= 1.05 {
                        let b = app.edit_viewport_bounds.get();
                        let bw: f32 = b.size.width.into();
                        let bh: f32 = b.size.height.into();
                        if bw > 4.0 && bh > 4.0 {
                            let mx: f32 = ev.position.x.into();
                            let my: f32 = ev.position.y.into();
                            let ox: f32 = b.origin.x.into();
                            let oy: f32 = b.origin.y.into();
                            let nx = ((mx - ox) / bw).clamp(0.0, 1.0);
                            let ny = ((my - oy) / bh).clamp(0.0, 1.0);
                            app.manual_face_drag_start = Some((nx, ny));
                            app.manual_face_drag_curr = Some((nx, ny));
                            cx.notify();
                            return;
                        }
                    }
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
                            .child(
                                canvas(
                                    move |bounds, _, _| {
                                        face_bounds_cell.set(bounds);
                                    },
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            )
                            .child(img(img_arc).size_full().object_fit(ObjectFit::Contain))
                            .when_some(manual_preview_rect, |box_el, (rx, ry, rw, rh)| {
                                box_el.child(
                                    div()
                                        .absolute()
                                        .left(relative(rx))
                                        .top(relative(ry))
                                        .w(relative(rw))
                                        .h(relative(rh))
                                        .border_2()
                                        .border_color(rgb(ACCENT_BLUE))
                                        .bg(rgba(0x3b82f628))
                                        .rounded_sm(),
                                )
                            })
                            .children(face_overlays.into_iter().map(
                                |(face_id, cid, bbox, name_opt, cluster_sz)| {
                                    let is_renaming = self.active_input
                                        == Some(InputFieldId::RenameFaceCluster(cid));
                                    let display_name = name_opt
                                        .clone()
                                        .unwrap_or_else(|| format!("Person #{cid}"));
                                    let edit_seed = name_opt.unwrap_or_default();
                                    div()
                                        .absolute()
                                        .left(relative(bbox.x))
                                        .top(relative(bbox.y))
                                        .w(relative(bbox.w))
                                        .h(relative(bbox.h))
                                        .border_2()
                                        .border_color(if is_renaming {
                                            rgb(ACCENT_BLUE)
                                        } else {
                                            rgb(ACCENT_ORANGE)
                                        })
                                        .rounded_sm()
                                        .child(
                                            div()
                                                .absolute()
                                                .bottom(px(-22.0))
                                                .left_0()
                                                .flex()
                                                .items_center()
                                                .gap(px(2.0))
                                                .px_1p5()
                                                .py(px(1.0))
                                                .rounded_sm()
                                                .bg(rgba(0x161618ee))
                                                .border_1()
                                                .border_color(if is_renaming {
                                                    rgb(ACCENT_BLUE)
                                                } else {
                                                    rgb(0x3a3a42)
                                                })
                                                .child(if is_renaming {
                                                    div()
                                                        .text_xs()
                                                        .whitespace_nowrap()
                                                        .text_color(rgb(0xffffff))
                                                        .child(
                                                            self.face_rename_buf
                                                                .display_with_caret(true),
                                                        )
                                                        .into_any_element()
                                                } else {
                                                    div()
                                                        .id(ElementId::Name(SharedString::from(
                                                            format!("loupe-face-lbl-{face_id}"),
                                                        )))
                                                        .text_xs()
                                                        .whitespace_nowrap()
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .cursor_text()
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(move |app, _, _, cx| {
                                                                cx.stop_propagation();
                                                                app.face_rename_buf
                                                                    .set_value(edit_seed.clone());
                                                                app.active_input = Some(
                                                                    InputFieldId::RenameFaceCluster(
                                                                        cid,
                                                                    ),
                                                                );
                                                                cx.notify();
                                                            }),
                                                        )
                                                        .child(display_name)
                                                        .into_any_element()
                                                })
                                                .when(cluster_sz > 1 && !is_renaming, |r| {
                                                    r.child(
                                                        div()
                                                            .id(ElementId::Name(
                                                                SharedString::from(format!(
                                                                    "loupe-face-split-{face_id}"
                                                                )),
                                                            ))
                                                            .px_1()
                                                            .rounded_sm()
                                                            .text_size(px(9.5))
                                                            .text_color(rgb(0x93c5fd))
                                                            .hover(|s| s.bg(rgb(0x283a56)))
                                                            .cursor_pointer()
                                                            .on_mouse_down(
                                                                MouseButton::Left,
                                                                cx.listener(move |app, _, _, cx| {
                                                                    cx.stop_propagation();
                                                                    if let Some(new_cid) = app
                                                                        .face_db
                                                                        .split_detection_to_new_cluster(
                                                                            face_id,
                                                                        )
                                                                    {
                                                                        if let Some(d) =
                                                                            &app.current_dir
                                                                        {
                                                                            let _ = app
                                                                                .face_db
                                                                                .save(d);
                                                                        }
                                                                        app.face_rename_buf
                                                                            .set_value("");
                                                                        app.active_input = Some(
                                                                            InputFieldId::RenameFaceCluster(
                                                                                new_cid,
                                                                            ),
                                                                        );
                                                                        app.status_message =
                                                                            "Split face to new person group"
                                                                                .to_string();
                                                                        cx.notify();
                                                                    }
                                                                }),
                                                            )
                                                            .child("Split"),
                                                    )
                                                })
                                                .when(!is_renaming, |r| {
                                                    r.child(
                                                        div()
                                                            .id(ElementId::Name(
                                                                SharedString::from(format!(
                                                                    "loupe-face-del-{face_id}"
                                                                )),
                                                            ))
                                                            .px(px(2.0))
                                                            .text_xs()
                                                            .text_color(rgb(TEXT_MUTED))
                                                            .hover(|s| s.text_color(rgb(0xe5484d)))
                                                            .cursor_pointer()
                                                            .on_mouse_down(
                                                                MouseButton::Left,
                                                                cx.listener(move |app, _, _, cx| {
                                                                    cx.stop_propagation();
                                                                    if app
                                                                        .face_db
                                                                        .delete_detection(face_id)
                                                                    {
                                                                        if let Some(d) =
                                                                            &app.current_dir
                                                                        {
                                                                            let _ = app
                                                                                .face_db
                                                                                .save(d);
                                                                        }
                                                                        app.status_message =
                                                                            "Deleted face box"
                                                                                .to_string();
                                                                        cx.notify();
                                                                    }
                                                                }),
                                                            )
                                                            .child("×"),
                                                    )
                                                }),
                                        )
                                },
                            ))
                            .into_any_element()
                    }
                }
                None => div()
                    .text_sm()
                    .text_color(rgb(TEXT_MUTED))
                    .child("Loading preview...")
                    .into_any_element(),
            })
            // Top-left status badges (Before/After, Zoom, Auto-Advance, Manual Face Draw)
            .child(
                div()
                    .absolute()
                    .top(px(12.0))
                    .left(px(12.0))
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(self.manual_face_draw_mode, |row| {
                        row.child(
                            div()
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .bg(rgba(0x1b2d4ae8))
                                .border_1()
                                .border_color(rgb(ACCENT_BLUE))
                                .text_xs()
                                .text_color(rgb(0xbfdbfe))
                                .child("DRAW FACE BOX: drag on image"),
                        )
                    })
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
                            .id("loupe-btn-draw-face")
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .bg(if self.manual_face_draw_mode {
                                rgba(0x1b2d4ae8)
                            } else {
                                rgba(0x18181cd8)
                            })
                            .border_1()
                            .border_color(if self.manual_face_draw_mode {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(BORDER_SUBTLE)
                            })
                            .text_xs()
                            .text_color(rgb(TEXT_PRIMARY))
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.manual_face_draw_mode = !app.manual_face_draw_mode;
                                if app.manual_face_draw_mode {
                                    app.show_face_boxes = true;
                                    app.zoom_level = 1.0;
                                    app.pan_x = 0.0;
                                    app.pan_y = 0.0;
                                }
                                cx.notify();
                            }))
                            .child("+ Draw Face"),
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
                                .when(is_rejected, |r| {
                                    r.child(
                                        div()
                                            .px_1p5()
                                            .py(px(1.0))
                                            .rounded_sm()
                                            .bg(rgb(0xe5484d))
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(0xffffff))
                                            .child("REJECTED"),
                                    )
                                })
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

    /// Dedicated high-speed photojournalism Caption Walkthrough workspace:
    /// Left = large Loupe preview + filmstrip + face boxes; Right = focused Editorial Desk
    /// with Save & Next (Cmd/Ctrl+Enter), Copy Prev (Cmd/Ctrl+Shift+P), live validation & templates.
    fn render_caption_center(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let visible = self.visible_indices();
        let primary = self.primary_index.or_else(|| visible.first().copied());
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
                .child("No photo selected for captioning")
                .into_any_element();
        };

        let entry = &self.photos[idx];
        let meta = self
            .metadata_map
            .get(&entry.path)
            .cloned()
            .unwrap_or_default();
        let issues = Self::missing_required_fields_for(&meta);
        let (folder_kws, folder_persons) = self.folder_autocomplete_lists();
        let suggested_kws: Vec<String> = folder_kws
            .into_iter()
            .filter(|k| !self.form.keywords.iter().any(|ek| ek.eq_ignore_ascii_case(k)))
            .take(8)
            .collect();
        let suggested_persons: Vec<String> = folder_persons
            .into_iter()
            .filter(|p| !self.form.person_shown.iter().any(|ep| ep.eq_ignore_ascii_case(p)))
            .take(8)
            .collect();
        let live_hl_preview = if self.form.headline.value.contains('{') {
            Some(self.resolve_preview_for_primary(&self.form.headline.value))
        } else {
            None
        };
        let live_desc_preview = if self.form.description.value.contains('{') {
            Some(self.resolve_preview_for_primary(&self.form.description.value))
        } else {
            None
        };
        let top_templates: Vec<(usize, String)> = self
            .templates
            .iter()
            .take(6)
            .enumerate()
            .map(|(i, t)| (i, t.name.clone()))
            .collect();
        let cur_rating = meta.rating;
        let cur_rejected = meta.rejected;
        let cur_color = meta.color_label;

        let desk = div()
            .id("caption-editorial-desk")
            .w(px(456.0))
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
            // Validation status + Fix Next Issue
            .child(
                div()
                    .px_2p5()
                    .py_1p5()
                    .rounded_sm()
                    .bg(if issues.is_empty() {
                        rgb(0x16291d)
                    } else {
                        rgb(0x312314)
                    })
                    .border_1()
                    .border_color(if issues.is_empty() {
                        rgb(ACCENT_GREEN)
                    } else {
                        rgb(ACCENT_ORANGE)
                    })
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(if issues.is_empty() {
                                rgb(0x86efac)
                            } else {
                                rgb(0xfdba74)
                            })
                            .child(if issues.is_empty() {
                                "✓ Required editorial fields complete".to_string()
                            } else {
                                format!("Missing: {}", issues.join(", "))
                            }),
                    )
                    .child(
                        div()
                            .id("cap-fix-next")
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
                                app.jump_to_next_metadata_issue(window, cx);
                            }))
                            .child("Next Issue (Alt+N)"),
                    ),
            )
            // Fast Walkthrough Action Row
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .id("cap-save-next")
                            .flex_1()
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
                                app.save_and_next(false, window, cx);
                            }))
                            .child("Save & Next (⌘↵)"),
                    )
                    .child(
                        div()
                            .id("cap-expand-next")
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
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.save_and_next(true, window, cx);
                            }))
                            .child("Expand {} & Next"),
                    )
                    .child(
                        div()
                            .id("cap-copy-prev")
                            .px_2()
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
                                app.copy_previous_photo_metadata(cx);
                            }))
                            .child("Copy Prev"),
                    ),
            )
            // Rating / Reject / Color strip
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .py_1()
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
                                        "cap-star-{star}"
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
                            .child(
                                div()
                                    .id("cap-btn-rej")
                                    .px_1p5()
                                    .py(px(1.0))
                                    .rounded_sm()
                                    .text_xs()
                                    .cursor_pointer()
                                    .bg(if cur_rejected {
                                        rgb(0x991b1b)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .border_1()
                                    .border_color(if cur_rejected {
                                        rgb(0xe5484d)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .text_color(if cur_rejected {
                                        rgb(0xffffff)
                                    } else {
                                        rgb(TEXT_MUTED)
                                    })
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.toggle_reject_for_selection(window, cx);
                                    }))
                                    .child(if cur_rejected { "REJ" } else { "✕" }),
                            )
                            .children(ColorLabel::ALL.iter().skip(1).copied().map(|col| {
                                let active = cur_color == col;
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "cap-col-{col:?}"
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
            // 1-Click Template Strip
            .when(!top_templates.is_empty(), |col| {
                col.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .children(top_templates.into_iter().map(|(ti, tname)| {
                            div()
                                .id(ElementId::Name(SharedString::from(format!("cap-tpl-{ti}"))))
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
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    app.apply_template_to_selection(ti, cx);
                                }))
                                .child(format!("⌘{} {tname}", ti + 1))
                        })),
                )
            })
            // Headline
            .child(
                div()
                    .flex()
                    .justify_between()
                    .text_xs()
                    .text_color(rgb(TEXT_SECONDARY))
                    .child("Headline")
                    .child(
                        div()
                            .text_color(rgb(TEXT_MUTED))
                            .child(format!("{} chars", self.form.headline.value.chars().count())),
                    ),
            )
            .child(self.render_text_box(
                InputFieldId::Headline,
                &self.form.headline,
                "Concise wire headline (supports {variables})",
                false,
                cx,
            ))
            .when_some(live_hl_preview, |col, resolved| {
                col.child(
                    div()
                        .px_2()
                        .py(px(3.0))
                        .rounded_sm()
                        .bg(rgb(0x182234))
                        .text_xs()
                        .text_color(rgb(0xbfdbfe))
                        .child(format!("Preview: {resolved}")),
                )
            })
            // Description / Caption
            .child(
                div()
                    .flex()
                    .justify_between()
                    .text_xs()
                    .text_color(rgb(TEXT_SECONDARY))
                    .child("Caption / Description")
                    .child(
                        div()
                            .text_color(rgb(TEXT_MUTED))
                            .child(format!(
                                "{} chars",
                                self.form.description.value.chars().count()
                            )),
                    ),
            )
            .child(self.render_text_box(
                InputFieldId::Description,
                &self.form.description,
                "{dateCaptured:YYYY-MM-DD}, {city}: {personsLeftToRight}...",
                true,
                cx,
            ))
            .when_some(live_desc_preview, |col, resolved| {
                col.child(
                    div()
                        .px_2()
                        .py(px(3.0))
                        .rounded_sm()
                        .bg(rgb(0x182234))
                        .text_xs()
                        .text_color(rgb(0xbfdbfe))
                        .child(format!("Preview: {resolved}")),
                )
            })
            // Keywords
            .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child("Keywords"))
            .when(!self.form.keywords.is_empty(), |col| {
                col.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .children(self.form.keywords.iter().enumerate().map(|(i, kw)| {
                            let kw_rm = kw.clone();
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
                                            "cap-rm-kw-{i}"
                                        ))))
                                        .text_color(rgb(TEXT_MUTED))
                                        .hover(|s| s.text_color(rgb(0xe5484d)))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |app, _, _, cx| {
                                            app.form.remove_keyword_in_form(&kw_rm);
                                            cx.notify();
                                        }))
                                        .child("×"),
                                )
                        })),
                )
            })
            .child(self.render_text_box(
                InputFieldId::AddKeyword,
                &self.form.add_keyword,
                "Add keyword (Enter)",
                false,
                cx,
            ))
            .when(!suggested_kws.is_empty(), |col| {
                col.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .children(suggested_kws.iter().enumerate().map(|(i, skw)| {
                            let skw_add = skw.clone();
                            div()
                                .id(ElementId::Name(SharedString::from(format!(
                                    "cap-sug-kw-{i}"
                                ))))
                                .px_1p5()
                                .py(px(1.0))
                                .rounded_full()
                                .bg(rgb(0x1f232b))
                                .border_1()
                                .border_color(rgb(0x2e3542))
                                .text_xs()
                                .text_color(rgb(TEXT_SECONDARY))
                                .cursor_pointer()
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    app.form.add_keyword_in_form(&skw_add);
                                    cx.notify();
                                }))
                                .child(format!("+ {skw}"))
                        })),
                )
            })
            // Persons Shown
            .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child("Persons Shown"))
            .when(!self.form.person_shown.is_empty(), |col| {
                col.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .children(self.form.person_shown.iter().enumerate().map(|(i, p)| {
                            let p_rm = p.clone();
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
                                .child(p.clone())
                                .child(
                                    div()
                                        .id(ElementId::Name(SharedString::from(format!(
                                            "cap-rm-per-{i}"
                                        ))))
                                        .text_color(rgb(TEXT_MUTED))
                                        .hover(|s| s.text_color(rgb(0xe5484d)))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |app, _, _, cx| {
                                            app.form.remove_person_in_form(&p_rm);
                                            cx.notify();
                                        }))
                                        .child("×"),
                                )
                        })),
                )
            })
            .child(self.render_text_box(
                InputFieldId::AddPerson,
                &self.form.add_person,
                "Add person shown (Enter)",
                false,
                cx,
            ))
            .when(!suggested_persons.is_empty(), |col| {
                col.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .children(suggested_persons.iter().enumerate().map(|(i, sp)| {
                            let sp_add = sp.clone();
                            div()
                                .id(ElementId::Name(SharedString::from(format!(
                                    "cap-sug-per-{i}"
                                ))))
                                .px_1p5()
                                .py(px(1.0))
                                .rounded_full()
                                .bg(rgb(0x221e32))
                                .border_1()
                                .border_color(rgb(0x3f3366))
                                .text_xs()
                                .text_color(rgb(0xc4b5fd))
                                .cursor_pointer()
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    app.form.add_person_in_form(&sp_add);
                                    cx.notify();
                                }))
                                .child(format!("+ {sp}"))
                        })),
                )
            })
            // Event & Location row
            .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child("Event & Location"))
            .child(self.render_text_box(
                InputFieldId::Event,
                &self.form.event,
                "Event / Assignment",
                false,
                cx,
            ))
            .child(
                div()
                    .flex()
                    .gap_1p5()
                    .child(div().flex_1().child(self.render_text_box(
                        InputFieldId::LocCreatedCity,
                        &self.form.loc_created_city,
                        "City",
                        false,
                        cx,
                    )))
                    .child(div().flex_1().child(self.render_text_box(
                        InputFieldId::LocCreatedCountry,
                        &self.form.loc_created_country,
                        "Country",
                        false,
                        cx,
                    ))),
            )
            // Byline / Credit / Copyright / Wire Details
            .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child("Byline, Credit & Wire"))
            .child(
                div()
                    .flex()
                    .gap_1p5()
                    .child(div().flex_1().child(self.render_text_box(
                        InputFieldId::Creator,
                        &self.form.creator,
                        "Creator / Photographer",
                        false,
                        cx,
                    )))
                    .child(div().flex_1().child(self.render_text_box(
                        InputFieldId::Credit,
                        &self.form.credit,
                        "Credit / Agency",
                        false,
                        cx,
                    ))),
            )
            .child(self.render_text_box(
                InputFieldId::Copyright,
                &self.form.copyright,
                "© {year} Name / Agency",
                false,
                cx,
            ))
            .child(
                div()
                    .flex()
                    .gap_1p5()
                    .child(div().flex_1().child(self.render_text_box(
                        InputFieldId::Instructions,
                        &self.form.instructions,
                        "Special Instructions",
                        false,
                        cx,
                    )))
                    .child(div().flex_1().child(self.render_text_box(
                        InputFieldId::JobId,
                        &self.form.job_id,
                        "Job ID / Slug",
                        false,
                        cx,
                    ))),
            );

        div()
            .flex_1()
            .h_full()
            .flex()
            .flex_row()
            .overflow_hidden()
            .child(self.render_loupe_center(cx))
            .child(desk)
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
                        } else if app.mode == ViewMode::Caption {
                            app.maybe_auto_save_dirty_form(cx);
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
        let bounds_cell = self.edit_viewport_bounds.clone();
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
        let crop_interactive = self.show_crop_panel && !zoomed;
        let wb_mode = self.wb_eyedropper_active;

        // Compute interactive crop overlay rectangle in viewport pixels when Crop panel is open
        let crop_overlay_px: Option<(f32, f32, f32, f32, f32, f32, f32, f32)> =
            if crop_interactive {
                let bounds = self.edit_viewport_bounds.get();
                let bw: f32 = bounds.size.width.into();
                let bh: f32 = bounds.size.height.into();
                self.working.as_ref().filter(|_| bw > 10.0 && bh > 10.0).map(|working| {
                    let (rw, rh) = if cur_edits_for_vp.rotation_quarter_turns % 2 == 1 {
                        (working.linear.height as f32, working.linear.width as f32)
                    } else {
                        (working.linear.width as f32, working.linear.height as f32)
                    };
                    let img_aspect = rw.max(1.0) / rh.max(1.0);
                    let box_aspect = bw.max(1.0) / bh.max(1.0);
                    let (disp_w, disp_h) = if box_aspect > img_aspect {
                        (bh * img_aspect, bh)
                    } else {
                        (bw, bw / img_aspect)
                    };
                    let ox = (bw - disp_w) * 0.5 + 16.0;
                    let oy = (bh - disp_h) * 0.5 + 16.0;
                    let c = cur_edits_for_vp.crop.sanitized();
                    (
                        ox,
                        oy,
                        disp_w,
                        disp_h,
                        ox + c.x * disp_w,
                        oy + c.y * disp_h,
                        (c.w * disp_w).max(16.0),
                        (c.h * disp_h).max(16.0),
                    )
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
            .cursor(if wb_mode || crop_interactive || layer_interactive {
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
                    let mx: f32 = ev.position.x.into();
                    let my: f32 = ev.position.y.into();

                    if app.wb_eyedropper_active {
                        if let Some((vx, vy)) = app.map_edit_viewport_point(mx, my) {
                            app.apply_wb_eyedropper_at(vx, vy, window, cx);
                        }
                        return;
                    }

                    if app.show_crop_panel && app.zoom_level <= 1.05 {
                        if let Some((vx, vy)) = app.map_edit_viewport_point(mx, my) {
                            app.begin_interactive_crop_drag(vx, vy);
                            cx.notify();
                        }
                        return;
                    }

                    // Alt-drag pans even while a layer tool is active when zoomed in
                    if app.zoom_level > 1.05 && ev.modifiers.alt {
                        app.pan_drag_start = Some((mx, my, app.pan_x, app.pan_y));
                        return;
                    }

                    if let Some(lid) = app.selected_layer_id {
                        let kind = app
                            .current_edits()
                            .layers
                            .iter()
                            .find(|l| l.id == lid)
                            .map(|l| l.kind);
                        if let (Some(k), Some(pt)) = (kind, app.map_edit_viewport_point(mx, my)) {
                            if k == MaskKind::Brush && app.brush_painting {
                                app.drag_start_edits = Some(app.current_edits());
                                app.layer_canvas_dragging = true;
                                app.layer_drag_start = None;
                                app.paint_brush_stroke_to(pt, window, cx);
                                return;
                            } else if k != MaskKind::Brush {
                                app.drag_start_edits = Some(app.current_edits());
                                app.layer_canvas_dragging = true;
                                app.layer_drag_start = Some(pt);
                                app.update_shape_layer_drag(pt, pt, window, cx);
                                return;
                            }
                        }
                    }

                    if ev.click_count >= 2 {
                        app.toggle_zoom(cx);
                    } else if app.zoom_level > 1.05 {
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
            // Interactive on-canvas Crop overlay (Rule-of-Thirds + 4 corner handles)
            .when_some(
                crop_overlay_px,
                |vp, (ox, oy, dw, dh, cx0, cy0, cw, ch)| {
                    let right_w = ((ox + dw) - (cx0 + cw)).max(0.0);
                    let bottom_h = ((oy + dh) - (cy0 + ch)).max(0.0);
                    vp
                        // Dark outside-crop scrim (top, bottom, left, right)
                        .child(
                            div()
                                .absolute()
                                .left(px(ox))
                                .top(px(oy))
                                .w(px(dw))
                                .h(px((cy0 - oy).max(0.0)))
                                .bg(rgba(0x00000088)),
                        )
                        .child(
                            div()
                                .absolute()
                                .left(px(ox))
                                .top(px(cy0 + ch))
                                .w(px(dw))
                                .h(px(bottom_h))
                                .bg(rgba(0x00000088)),
                        )
                        .child(
                            div()
                                .absolute()
                                .left(px(ox))
                                .top(px(cy0))
                                .w(px((cx0 - ox).max(0.0)))
                                .h(px(ch))
                                .bg(rgba(0x00000088)),
                        )
                        .child(
                            div()
                                .absolute()
                                .left(px(cx0 + cw))
                                .top(px(cy0))
                                .w(px(right_w))
                                .h(px(ch))
                                .bg(rgba(0x00000088)),
                        )
                        // Active crop frame + Rule-of-Thirds lines + corner handles
                        .child(
                            div()
                                .absolute()
                                .left(px(cx0))
                                .top(px(cy0))
                                .w(px(cw))
                                .h(px(ch))
                                .border_2()
                                .border_color(rgb(0xffffff))
                                .child(
                                    div()
                                        .absolute()
                                        .left(relative(1.0 / 3.0))
                                        .top_0()
                                        .bottom_0()
                                        .w(px(1.0))
                                        .bg(rgba(0xffffff55)),
                                )
                                .child(
                                    div()
                                        .absolute()
                                        .left(relative(2.0 / 3.0))
                                        .top_0()
                                        .bottom_0()
                                        .w(px(1.0))
                                        .bg(rgba(0xffffff55)),
                                )
                                .child(
                                    div()
                                        .absolute()
                                        .top(relative(1.0 / 3.0))
                                        .left_0()
                                        .right_0()
                                        .h(px(1.0))
                                        .bg(rgba(0xffffff55)),
                                )
                                .child(
                                    div()
                                        .absolute()
                                        .top(relative(2.0 / 3.0))
                                        .left_0()
                                        .right_0()
                                        .h(px(1.0))
                                        .bg(rgba(0xffffff55)),
                                )
                                // 4 corner handles
                                .child(
                                    div()
                                        .absolute()
                                        .top(px(-5.0))
                                        .left(px(-5.0))
                                        .size(px(10.0))
                                        .rounded_sm()
                                        .bg(rgb(ACCENT_BLUE))
                                        .border_1()
                                        .border_color(rgb(0xffffff)),
                                )
                                .child(
                                    div()
                                        .absolute()
                                        .top(px(-5.0))
                                        .right(px(-5.0))
                                        .size(px(10.0))
                                        .rounded_sm()
                                        .bg(rgb(ACCENT_BLUE))
                                        .border_1()
                                        .border_color(rgb(0xffffff)),
                                )
                                .child(
                                    div()
                                        .absolute()
                                        .bottom(px(-5.0))
                                        .left(px(-5.0))
                                        .size(px(10.0))
                                        .rounded_sm()
                                        .bg(rgb(ACCENT_BLUE))
                                        .border_1()
                                        .border_color(rgb(0xffffff)),
                                )
                                .child(
                                    div()
                                        .absolute()
                                        .bottom(px(-5.0))
                                        .right(px(-5.0))
                                        .size(px(10.0))
                                        .rounded_sm()
                                        .bg(rgb(ACCENT_BLUE))
                                        .border_1()
                                        .border_color(rgb(0xffffff)),
                                ),
                        )
                },
            )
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
            // Top-left status pills (Before/After, Split, Clipping, WB Picker, Crop, Zoom)
            .child(
                div()
                    .absolute()
                    .top(px(12.0))
                    .left(px(12.0))
                    .flex()
                    .items_center()
                    .gap_1p5()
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
                    .when(self.show_before_split && !self.show_before, |row| {
                        row.child(
                            div()
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .bg(rgba(0x141416d8))
                                .border_1()
                                .border_color(rgb(ACCENT_BLUE))
                                .text_xs()
                                .text_color(rgb(0x93c5fd))
                                .child("SPLIT BEFORE | AFTER"),
                        )
                    })
                    .when(cur_edits_for_vp.hdr_enabled && !self.show_before, |row| {
                        row.child(
                            div()
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .bg(rgba(0x132b3de8))
                                .border_1()
                                .border_color(rgb(0x38bdf8))
                                .text_xs()
                                .text_color(rgb(0x7dd3fc))
                                .child(if self.hdr_visualize_headroom {
                                    format!(
                                        "HDR HEADROOM MAP (+{:.1} EV • Peak {:.0} nits)",
                                        cur_edits_for_vp.hdr_headroom_stops,
                                        self.hdr_stats.peak_nits
                                    )
                                } else {
                                    format!(
                                        "HDR +{:.1} EV (SDR Preview • Peak +{:.1} EV)",
                                        cur_edits_for_vp.hdr_headroom_stops,
                                        self.hdr_stats.peak_stops
                                    )
                                }),
                        )
                    })
                    .when(self.show_clipping_overlay, |row| {
                        row.child(
                            div()
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .bg(rgba(0x2a1416e0))
                                .border_1()
                                .border_color(rgb(0xef4444))
                                .text_xs()
                                .text_color(rgb(0xfca5a5))
                                .child("CLIPPING (J)"),
                        )
                    })
                    .when(wb_mode, |row| {
                        row.child(
                            div()
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .bg(rgba(0x1b2d4ae8))
                                .border_1()
                                .border_color(rgb(ACCENT_BLUE))
                                .text_xs()
                                .text_color(rgb(0xbfdbfe))
                                .child("WB PICKER: click neutral gray"),
                        )
                    })
                    .when(crop_interactive, |row| {
                        row.child(
                            div()
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .bg(rgba(0x141416d8))
                                .border_1()
                                .border_color(rgb(ACCENT_GREEN))
                                .text_xs()
                                .text_color(rgb(0x86efac))
                                .child("CROP: drag corners or inside"),
                        )
                    })
                    .when(self.is_developing_raw, |row| {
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
                                .child("Developing full linear RAW..."),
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
                                .child(if layer_interactive {
                                    format!(
                                        "Zoom {:.0}% • Paint active (Alt+drag pan)",
                                        self.zoom_level * 100.0
                                    )
                                } else {
                                    format!(
                                        "Zoom {:.0}% • Drag to pan (Z to fit)",
                                        self.zoom_level * 100.0
                                    )
                                }),
                        )
                    }),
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
                                "Crop, Straighten & Flip (K)",
                                self.show_crop_panel || !cur_edits.crop.is_full(),
                                cx,
                                Box::new(|app, window, cx| {
                                    app.show_crop_panel = !app.show_crop_panel;
                                    if app.show_crop_panel {
                                        app.zoom_level = 1.0;
                                        app.pan_x = 0.0;
                                        app.pan_y = 0.0;
                                    }
                                    app.reprocess_preview(window, cx);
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
            // Fast Develop Tool Strip: HDR | Map (H) | Split B/A | Clipping | WB Picker | Sync
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(3.0))
                    .child(
                        div()
                            .id("btn-edit-hdr-mode")
                            .px_1p5()
                            .py(px(1.5))
                            .rounded_sm()
                            .text_size(px(10.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .cursor_pointer()
                            .bg(if cur_edits.hdr_enabled {
                                rgb(0x133248)
                            } else {
                                rgb(0x24242b)
                            })
                            .border_1()
                            .border_color(if cur_edits.hdr_enabled {
                                rgb(0x38bdf8)
                            } else {
                                rgb(0x34343d)
                            })
                            .text_color(if cur_edits.hdr_enabled {
                                rgb(0x7dd3fc)
                            } else {
                                rgb(TEXT_PRIMARY)
                            })
                            .tooltip(make_tooltip(
                                "Toggle Float32 HDR Editing (unbounded linear highlights above 203 nits)",
                            ))
                            .on_click(cx.listener(|app, _, window, cx| {
                                let next = !app.current_edits().hdr_enabled;
                                if next && app.scope_scale == ScopeScale::Sdr {
                                    app.scope_scale = ScopeScale::HdrStops;
                                } else if !next {
                                    app.hdr_visualize_headroom = false;
                                }
                                app.update_current_edits(
                                    |s| s.hdr_enabled = next,
                                    true,
                                    window,
                                    cx,
                                );
                                app.status_message = if next {
                                    "HDR Editing ON — float32 headroom & HDR scopes active"
                                        .to_string()
                                } else {
                                    "HDR Editing OFF (SDR 0–100%)".to_string()
                                };
                            }))
                            .child("HDR"),
                    )
                    .child(
                        div()
                            .id("btn-edit-hdr-map")
                            .px_1p5()
                            .py(px(1.5))
                            .rounded_sm()
                            .text_size(px(10.0))
                            .cursor_pointer()
                            .bg(if self.hdr_visualize_headroom {
                                rgb(0x1f3b2c)
                            } else {
                                rgb(0x24242b)
                            })
                            .border_1()
                            .border_color(if self.hdr_visualize_headroom {
                                rgb(0x34d399)
                            } else {
                                rgb(0x34343d)
                            })
                            .text_color(if self.hdr_visualize_headroom {
                                rgb(0x6ee7b7)
                            } else {
                                rgb(TEXT_SECONDARY)
                            })
                            .tooltip(make_tooltip("Visualize HDR Stop Bands (H)"))
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.hdr_visualize_headroom = !app.hdr_visualize_headroom;
                                if app.hdr_visualize_headroom && !app.current_edits().hdr_enabled {
                                    if app.scope_scale == ScopeScale::Sdr {
                                        app.scope_scale = ScopeScale::HdrStops;
                                    }
                                    app.update_current_edits(
                                        |s| s.hdr_enabled = true,
                                        true,
                                        window,
                                        cx,
                                    );
                                } else {
                                    app.reprocess_preview(window, cx);
                                }
                            }))
                            .child("Map (H)"),
                    )
                    .child(
                        div()
                            .id("btn-edit-split-ba")
                            .px_1p5()
                            .py(px(1.5))
                            .rounded_sm()
                            .text_size(px(10.0))
                            .cursor_pointer()
                            .bg(if self.show_before_split {
                                rgb(0x253858)
                            } else {
                                rgb(0x24242b)
                            })
                            .border_1()
                            .border_color(if self.show_before_split {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(0x34343d)
                            })
                            .text_color(rgb(TEXT_PRIMARY))
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.show_before_split = !app.show_before_split;
                                if app.show_before_split {
                                    app.show_before = false;
                                }
                                app.reprocess_preview(window, cx);
                            }))
                            .child("Split B/A"),
                    )
                    .child(
                        div()
                            .id("btn-edit-clipping")
                            .px_1p5()
                            .py(px(1.5))
                            .rounded_sm()
                            .text_size(px(10.0))
                            .cursor_pointer()
                            .bg(if self.show_clipping_overlay {
                                rgb(0x3f1d20)
                            } else {
                                rgb(0x24242b)
                            })
                            .border_1()
                            .border_color(if self.show_clipping_overlay {
                                rgb(0xef4444)
                            } else {
                                rgb(0x34343d)
                            })
                            .text_color(if self.show_clipping_overlay {
                                rgb(0xfca5a5)
                            } else {
                                rgb(TEXT_PRIMARY)
                            })
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.show_clipping_overlay = !app.show_clipping_overlay;
                                app.reprocess_preview(window, cx);
                            }))
                            .child("Clip (J)"),
                    )
                    .child(
                        div()
                            .id("btn-edit-wb-picker")
                            .px_1p5()
                            .py(px(1.5))
                            .rounded_sm()
                            .text_size(px(10.0))
                            .cursor_pointer()
                            .bg(if self.wb_eyedropper_active {
                                rgb(0x253858)
                            } else {
                                rgb(0x24242b)
                            })
                            .border_1()
                            .border_color(if self.wb_eyedropper_active {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(0x34343d)
                            })
                            .text_color(rgb(TEXT_PRIMARY))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.wb_eyedropper_active = !app.wb_eyedropper_active;
                                app.status_message = if app.wb_eyedropper_active {
                                    "WB Eyedropper active — click a neutral gray area on the photo"
                                        .to_string()
                                } else {
                                    "WB Eyedropper cancelled".to_string()
                                };
                                cx.notify();
                            }))
                            .child("WB Pick"),
                    )
                    .child(
                        div()
                            .id("btn-edit-sel-paste")
                            .px_1p5()
                            .py(px(1.5))
                            .rounded_sm()
                            .text_size(px(10.0))
                            .cursor_pointer()
                            .bg(if self.show_selective_paste_panel {
                                rgb(0x253858)
                            } else {
                                rgb(0x24242b)
                            })
                            .border_1()
                            .border_color(if self.show_selective_paste_panel {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(0x34343d)
                            })
                            .text_color(rgb(TEXT_SECONDARY))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.show_selective_paste_panel = !app.show_selective_paste_panel;
                                cx.notify();
                            }))
                            .child("Sync..."),
                    ),
            )
            // Collapsible Selective Copy / Paste Panel
            .when(self.show_selective_paste_panel, |col| {
                let m = self.selective_edit_mask;
                let toggle_pill = |id: &'static str,
                                   label: &'static str,
                                   on: bool,
                                   cx: &mut Context<Self>,
                                   f: fn(&mut SelectiveEditMask)| {
                    div()
                        .id(id)
                        .px_1p5()
                        .py(px(1.0))
                        .rounded_sm()
                        .text_size(px(9.5))
                        .cursor_pointer()
                        .bg(if on { rgb(0x1f3b2c) } else { rgb(0x26262e) })
                        .border_1()
                        .border_color(if on {
                            rgb(ACCENT_GREEN)
                        } else {
                            rgb(0x3a3a44)
                        })
                        .text_color(if on {
                            rgb(0x86efac)
                        } else {
                            rgb(TEXT_MUTED)
                        })
                        .on_click(cx.listener(move |app, _, _, cx| {
                            f(&mut app.selective_edit_mask);
                            cx.notify();
                        }))
                        .child(label)
                };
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
                                .flex_wrap()
                                .gap(px(3.0))
                                .child(toggle_pill("sp-tone", "Tone", m.tone, cx, |s| s.tone = !s.tone))
                                .child(toggle_pill("sp-color", "Color", m.color, cx, |s| s.color = !s.color))
                                .child(toggle_pill("sp-hsl", "HSL", m.hsl, cx, |s| s.hsl = !s.hsl))
                                .child(toggle_pill("sp-curve", "Curves", m.curves, cx, |s| s.curves = !s.curves))
                                .child(toggle_pill("sp-detail", "Detail", m.detail, cx, |s| s.detail = !s.detail))
                                .child(toggle_pill("sp-film", "Film", m.film, cx, |s| s.film = !s.film))
                                .child(toggle_pill("sp-crop", "Crop", m.geometry, cx, |s| s.geometry = !s.geometry))
                                .child(toggle_pill("sp-layers", "Layers", m.layers, cx, |s| s.layers = !s.layers)),
                        )
                        .child(
                            div()
                                .flex()
                                .gap_1()
                                .child(
                                    div()
                                        .id("sp-btn-copy")
                                        .flex_1()
                                        .py(px(2.0))
                                        .rounded_sm()
                                        .bg(rgb(0x2c2c35))
                                        .text_size(px(10.0))
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .flex()
                                        .justify_center()
                                        .cursor_pointer()
                                        .on_click(cx.listener(|app, _, _, cx| {
                                            app.copy_edits_from_selection(cx);
                                        }))
                                        .child("Copy Edits"),
                                )
                                .child(
                                    div()
                                        .id("sp-btn-paste")
                                        .flex_1()
                                        .py(px(2.0))
                                        .rounded_sm()
                                        .bg(rgb(ACCENT_BLUE))
                                        .text_size(px(10.0))
                                        .text_color(rgb(0xffffff))
                                        .flex()
                                        .justify_center()
                                        .cursor_pointer()
                                        .on_click(cx.listener(|app, _, window, cx| {
                                            app.paste_edits_to_selection(window, cx);
                                        }))
                                        .child("Paste Checked"),
                                ),
                        ),
                )
            })
            // Active HDR Headroom Controls & False-Color Stop Legend
            .when(cur_edits.hdr_enabled, |col| {
                col.child(
                    div()
                        .p_1p5()
                        .rounded_md()
                        .bg(rgb(0x14222f))
                        .border_1()
                        .border_color(rgb(0x285678))
                        .flex()
                        .flex_col()
                        .gap(px(3.0))
                        .child(self.render_slider(SliderParam::HdrHeadroom, cx))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .text_size(px(9.5))
                                .child(
                                    div()
                                        .text_color(rgb(0x7dd3fc))
                                        .child(format!(
                                            "Peak: +{:.1} EV ({:.0} nits)",
                                            self.hdr_stats.peak_stops, self.hdr_stats.peak_nits
                                        )),
                                )
                                .child(
                                    div()
                                        .text_color(rgb(TEXT_SECONDARY))
                                        .child(format!(
                                            "{:.1}% HDR",
                                            self.hdr_stats.hdr_pixel_pct
                                        )),
                                ),
                        )
                        .when(self.hdr_visualize_headroom, |box_el| {
                            box_el.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(2.0))
                                    .pt(px(2.0))
                                    .children([
                                        ("+1", 0x38bdf8u32),
                                        ("+2", 0x34d399u32),
                                        ("+3", 0xfbbf24u32),
                                        ("+4", 0xf97316u32),
                                        (">4", 0xe879f9u32),
                                    ].into_iter().map(|(lbl, hex)| {
                                        div()
                                            .flex_1()
                                            .py(px(1.0))
                                            .rounded_sm()
                                            .bg(rgb(hex))
                                            .flex()
                                            .justify_center()
                                            .text_size(px(8.5))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(0x0b0b0e))
                                            .child(lbl)
                                    })),
                            )
                        }),
                )
            })
            // Compact Docked Scopes (when Left Sidebar is closed)
            .when(!self.show_sidebar, |col| {
                col.child(
                    div()
                        .p_1p5()
                        .rounded_md()
                        .bg(rgb(0x161619))
                        .border_1()
                        .border_color(rgb(0x2a2a32))
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .children([
                                    ("edsc-w", "Wave", ScopeMode::Waveform),
                                    ("edsc-p", "Parade", ScopeMode::Parade),
                                    ("edsc-v", "Vec", ScopeMode::Vectorscope),
                                    ("edsc-h", "Hist", ScopeMode::Histogram),
                                ].into_iter().map(|(id, lbl, mode)| {
                                    let active = self.scope_mode == mode;
                                    div()
                                        .id(id)
                                        .flex_1()
                                        .py(px(1.0))
                                        .rounded_sm()
                                        .flex()
                                        .justify_center()
                                        .text_size(px(9.5))
                                        .cursor_pointer()
                                        .bg(if active { rgb(0x253858) } else { rgb(0x202026) })
                                        .text_color(if active {
                                            rgb(0x93c5fd)
                                        } else {
                                            rgb(TEXT_MUTED)
                                        })
                                        .on_click(cx.listener(move |app, _, window, cx| {
                                            app.scope_mode = mode;
                                            app.reprocess_preview(window, cx);
                                        }))
                                        .child(lbl)
                                })),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .children(ScopeScale::ALL.into_iter().map(|sc_scale| {
                                    let active = self.scope_scale == sc_scale;
                                    div()
                                        .id(ElementId::Name(SharedString::from(format!(
                                            "edsc-scale-{sc_scale:?}"
                                        ))))
                                        .flex_1()
                                        .py(px(1.0))
                                        .rounded_sm()
                                        .flex()
                                        .justify_center()
                                        .text_size(px(9.0))
                                        .cursor_pointer()
                                        .bg(if active {
                                            if sc_scale == ScopeScale::Sdr {
                                                rgb(0x253858)
                                            } else {
                                                rgb(0x133248)
                                            }
                                        } else {
                                            rgb(0x1d1d22)
                                        })
                                        .text_color(if active {
                                            rgb(0x7dd3fc)
                                        } else {
                                            rgb(TEXT_MUTED)
                                        })
                                        .on_click(cx.listener(move |app, _, window, cx| {
                                            app.scope_scale = sc_scale;
                                            app.reprocess_preview(window, cx);
                                        }))
                                        .child(sc_scale.label())
                                })),
                        )
                        .child(
                            div()
                                .w_full()
                                .h(px(82.0))
                                .rounded_sm()
                                .overflow_hidden()
                                .bg(rgb(0x0e0e10))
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
                                        .child("Scope")
                                        .into_any_element(),
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .justify_between()
                                .text_size(px(9.0))
                                .text_color(if self.hdr_stats.peak_stops > 0.05 {
                                    rgb(0x7dd3fc)
                                } else {
                                    rgb(TEXT_MUTED)
                                })
                                .child(format!(
                                    "Peak +{:.1} EV ({:.0} nits)",
                                    self.hdr_stats.peak_stops, self.hdr_stats.peak_nits
                                ))
                                .child(format!("{:.1}% HDR", self.hdr_stats.hdr_pixel_pct)),
                        ),
                )
            })
            // Interactive Named Versions / Snapshots Header + Collapsible Panel
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .id("btn-toggle-versions")
                            .flex()
                            .items_center()
                            .justify_between()
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.show_versions_panel = !app.show_versions_panel;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(if self.show_versions_panel {
                                                "▾ Versions"
                                            } else {
                                                "▸ Versions"
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child(format!(
                                                "Main ({} saved)",
                                                cur_edits.versions.len()
                                            )),
                                    ),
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
                    .when(self.show_versions_panel, |col| {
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
                                        .gap_1()
                                        .child(div().flex_1().child(self.render_text_box(
                                            InputFieldId::NewVersionName,
                                            &self.new_version_name_buf,
                                            "Snapshot name (Enter)",
                                            false,
                                            cx,
                                        )))
                                        .child(
                                            div()
                                                .id("btn-save-version")
                                                .px_2()
                                                .py_1()
                                                .rounded_sm()
                                                .bg(rgb(ACCENT_BLUE))
                                                .text_size(px(10.0))
                                                .text_color(rgb(0xffffff))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|app, _, window, cx| {
                                                    app.handle_input_submit(
                                                        InputFieldId::NewVersionName,
                                                        window,
                                                        cx,
                                                    );
                                                }))
                                                .child("+ Save"),
                                        ),
                                )
                                .children(cur_edits.versions.iter().map(|ver| {
                                    let vid = ver.id;
                                    let vname = ver.name.clone();
                                    let vname_msg = vname.clone();
                                    div()
                                        .px_1p5()
                                        .py(px(2.0))
                                        .rounded_sm()
                                        .bg(rgb(0x1b1b20))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_1()
                                        .child(
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "ver-load-{vid}"
                                                ))))
                                                .flex_1()
                                                .text_xs()
                                                .text_color(rgb(0x93c5fd))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |app, _, window, cx| {
                                                    app.selected_layer_id = None;
                                                    app.update_current_edits(
                                                        |s| {
                                                            s.apply_named_version(vid);
                                                        },
                                                        true,
                                                        window,
                                                        cx,
                                                    );
                                                    app.status_message =
                                                        format!("Loaded snapshot '{vname_msg}'");
                                                }))
                                                .child(vname),
                                        )
                                        .child(
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "ver-del-{vid}"
                                                ))))
                                                .text_xs()
                                                .text_color(rgb(TEXT_MUTED))
                                                .hover(|s| s.text_color(rgb(0xe5484d)))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |app, _, window, cx| {
                                                    app.update_current_edits(
                                                        |s| {
                                                            s.versions.retain(|v| v.id != vid);
                                                        },
                                                        true,
                                                        window,
                                                        cx,
                                                    );
                                                }))
                                                .child("×"),
                                        )
                                })),
                        )
                    }),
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
                                        )
                                        .child(
                                            div()
                                                .id("btn-flip-h")
                                                .px_1p5()
                                                .py(px(1.0))
                                                .rounded_sm()
                                                .bg(if cur_edits.flip_horizontal {
                                                    rgb(0x253858)
                                                } else {
                                                    rgb(0x2d2d35)
                                                })
                                                .text_size(px(10.0))
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|app, _, window, cx| {
                                                    app.update_current_edits(
                                                        |s| s.flip_horizontal = !s.flip_horizontal,
                                                        true,
                                                        window,
                                                        cx,
                                                    );
                                                }))
                                                .child("⇆"),
                                        )
                                        .child(
                                            div()
                                                .id("btn-flip-v")
                                                .px_1p5()
                                                .py(px(1.0))
                                                .rounded_sm()
                                                .bg(if cur_edits.flip_vertical {
                                                    rgb(0x253858)
                                                } else {
                                                    rgb(0x2d2d35)
                                                })
                                                .text_size(px(10.0))
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|app, _, window, cx| {
                                                    app.update_current_edits(
                                                        |s| s.flip_vertical = !s.flip_vertical,
                                                        true,
                                                        window,
                                                        cx,
                                                    );
                                                }))
                                                .child("⇅"),
                                        ),
                                ),
                        )
                        .child(self.render_slider(SliderParam::Straighten, cx))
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
                    // Color section (with WB Presets + B&W toggle)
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
                                    s.black_and_white = false;
                                },
                                true,
                                window,
                                cx,
                            );
                        }),
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(3.0))
                            .py(px(1.0))
                            .children(WhiteBalancePreset::ALL.into_iter().map(|wb| {
                                let (wt, wi) = wb.temp_tint();
                                let active = (cur_edits.temperature - wt).abs() < 1.0
                                    && (cur_edits.tint - wi).abs() < 1.0;
                                div()
                                    .id(ElementId::Name(SharedString::from(format!("wb-{wb:?}"))))
                                    .px_1p5()
                                    .py(px(1.0))
                                    .rounded_sm()
                                    .text_size(px(9.5))
                                    .cursor_pointer()
                                    .bg(if active {
                                        rgb(0x253858)
                                    } else {
                                        rgb(0x24242b)
                                    })
                                    .text_color(if active {
                                        rgb(0x93c5fd)
                                    } else {
                                        rgb(TEXT_MUTED)
                                    })
                                    .hover(|s| s.text_color(rgb(TEXT_PRIMARY)))
                                    .on_click(cx.listener(move |app, _, window, cx| {
                                        app.update_current_edits(
                                            |s| {
                                                s.temperature = wt;
                                                s.tint = wi;
                                            },
                                            true,
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child(wb.label())
                            }))
                            .child(
                                div()
                                    .id("btn-toggle-bw")
                                    .px_1p5()
                                    .py(px(1.0))
                                    .rounded_sm()
                                    .text_size(px(9.5))
                                    .cursor_pointer()
                                    .bg(if cur_edits.black_and_white {
                                        rgb(0xe5e7eb)
                                    } else {
                                        rgb(0x24242b)
                                    })
                                    .text_color(if cur_edits.black_and_white {
                                        rgb(0x111114)
                                    } else {
                                        rgb(TEXT_SECONDARY)
                                    })
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.update_current_edits(
                                            |s| s.black_and_white = !s.black_and_white,
                                            true,
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child("B&W"),
                            ),
                    )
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
                                |s| {
                                    s.tone_curve = DEFAULT_TONE_CURVE;
                                    s.tone_curve_r = DEFAULT_TONE_CURVE;
                                    s.tone_curve_g = DEFAULT_TONE_CURVE;
                                    s.tone_curve_b = DEFAULT_TONE_CURVE;
                                },
                                true,
                                window,
                                cx,
                            );
                        }),
                    ))
                    .child(self.render_tone_curve_widget(cx))
                    // Collapsible HSL / Color Mixer (8 vectorscope-aligned channels)
                    .child(
                        div()
                            .id("toggle-hsl-sec")
                            .mt(px(4.0))
                            .pt(px(3.0))
                            .border_t_1()
                            .border_color(rgb(0x2a2a30))
                            .flex()
                            .items_center()
                            .justify_between()
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.show_hsl_panel = !app.show_hsl_panel;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child(if self.show_hsl_panel {
                                        "▾ HSL / Color Mixer"
                                    } else {
                                        "▸ HSL / Color Mixer"
                                    }),
                            )
                            .child(
                                div()
                                    .id("rst-sec-hsl")
                                    .size(px(16.0))
                                    .rounded_sm()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .hover(|s| s.bg(rgb(0x2b2b32)))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        cx.stop_propagation();
                                        app.update_current_edits(
                                            |s| s.hsl = Default::default(),
                                            true,
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child(icons::icon(icons::RESET_ARROW, 10.5, TEXT_MUTED)),
                            ),
                    )
                    .when(self.show_hsl_panel, |col| {
                        let ch = self.active_hsl_channel.min(7);
                        col.child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .py(px(2.0))
                                .children((0..8).map(|ci| {
                                    let active = ch == ci;
                                    let has_edit = cur_edits.hsl[ci].hue.abs() > 0.1
                                        || cur_edits.hsl[ci].saturation.abs() > 0.1
                                        || cur_edits.hsl[ci].luminance.abs() > 0.1;
                                    div()
                                        .id(ElementId::Name(SharedString::from(format!(
                                            "hsl-ch-{ci}"
                                        ))))
                                        .size(px(20.0))
                                        .rounded_full()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .border_2()
                                        .border_color(if active {
                                            rgb(0xffffff)
                                        } else if has_edit {
                                            rgb(ACCENT_BLUE)
                                        } else {
                                            rgb(0x1b1b1e)
                                        })
                                        .tooltip(make_tooltip(HSL_CHANNEL_NAMES[ci]))
                                        .on_click(cx.listener(move |app, _, _, cx| {
                                            app.active_hsl_channel = ci;
                                            cx.notify();
                                        }))
                                        .child(
                                            div()
                                                .size(px(12.0))
                                                .rounded_full()
                                                .bg(rgb(HSL_CHANNEL_HEX[ci])),
                                        )
                                })),
                        )
                        .child(
                            div()
                                .text_size(px(10.0))
                                .text_color(rgb(TEXT_MUTED))
                                .child(format!("Channel: {}", HSL_CHANNEL_NAMES[ch])),
                        )
                        .child(self.render_slider(SliderParam::HslHue(ch), cx))
                        .child(self.render_slider(SliderParam::HslSat(ch), cx))
                        .child(self.render_slider(SliderParam::HslLum(ch), cx))
                    })
                    // Collapsible Color Grading / Split Toning
                    .child(
                        div()
                            .id("toggle-split-sec")
                            .mt(px(4.0))
                            .pt(px(3.0))
                            .border_t_1()
                            .border_color(rgb(0x2a2a30))
                            .flex()
                            .items_center()
                            .justify_between()
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.show_split_tone_panel = !app.show_split_tone_panel;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child(if self.show_split_tone_panel {
                                        "▾ Split Toning"
                                    } else {
                                        "▸ Split Toning"
                                    }),
                            )
                            .child(
                                div()
                                    .id("rst-sec-split")
                                    .size(px(16.0))
                                    .rounded_sm()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .hover(|s| s.bg(rgb(0x2b2b32)))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        cx.stop_propagation();
                                        app.update_current_edits(
                                            |s| {
                                                s.split_shadow_sat = 0.0;
                                                s.split_highlight_sat = 0.0;
                                                s.split_balance = 0.0;
                                            },
                                            true,
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child(icons::icon(icons::RESET_ARROW, 10.5, TEXT_MUTED)),
                            ),
                    )
                    .when(self.show_split_tone_panel, |col| {
                        col.child(self.render_slider(SliderParam::SplitShadowHue, cx))
                            .child(self.render_slider(SliderParam::SplitShadowSat, cx))
                            .child(self.render_slider(SliderParam::SplitHighlightHue, cx))
                            .child(self.render_slider(SliderParam::SplitHighlightSat, cx))
                            .child(self.render_slider(SliderParam::SplitBalance, cx))
                    })
                    // Collapsible Film & Optical (Vignette, Grain, Halation, Bloom)
                    .child(
                        div()
                            .id("toggle-film-sec")
                            .mt(px(4.0))
                            .pt(px(3.0))
                            .border_t_1()
                            .border_color(rgb(0x2a2a30))
                            .flex()
                            .items_center()
                            .justify_between()
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.show_film_panel = !app.show_film_panel;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child(if self.show_film_panel {
                                        "▾ Film & Optical"
                                    } else {
                                        "▸ Film & Optical"
                                    }),
                            )
                            .child(
                                div()
                                    .id("rst-sec-film")
                                    .size(px(16.0))
                                    .rounded_sm()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .hover(|s| s.bg(rgb(0x2b2b32)))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        cx.stop_propagation();
                                        app.update_current_edits(
                                            |s| {
                                                s.vignette_amount = 0.0;
                                                s.vignette_midpoint = 50.0;
                                                s.vignette_feather = 50.0;
                                                s.grain_amount = 0.0;
                                                s.grain_size = 25.0;
                                                s.halation = 0.0;
                                                s.bloom = 0.0;
                                            },
                                            true,
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child(icons::icon(icons::RESET_ARROW, 10.5, TEXT_MUTED)),
                            ),
                    )
                    .when(self.show_film_panel, |col| {
                        col.child(self.render_slider(SliderParam::VignetteAmount, cx))
                            .child(self.render_slider(SliderParam::VignetteMidpoint, cx))
                            .child(self.render_slider(SliderParam::VignetteFeather, cx))
                            .child(self.render_slider(SliderParam::GrainAmount, cx))
                            .child(self.render_slider(SliderParam::GrainSize, cx))
                            .child(self.render_slider(SliderParam::Halation, cx))
                            .child(self.render_slider(SliderParam::Bloom, cx))
                    })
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
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .id("lyr-move-left")
                                                .px_1()
                                                .py(px(1.0))
                                                .rounded_sm()
                                                .hover(|s| s.bg(rgb(0x2b2b32)))
                                                .text_size(px(10.0))
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .cursor_pointer()
                                                .tooltip(make_tooltip("Move Layer Earlier"))
                                                .on_click(cx.listener(|app, _, window, cx| {
                                                    app.move_selected_layer(-1, window, cx);
                                                }))
                                                .child("◀"),
                                        )
                                        .child(
                                            div()
                                                .id("lyr-move-right")
                                                .px_1()
                                                .py(px(1.0))
                                                .rounded_sm()
                                                .hover(|s| s.bg(rgb(0x2b2b32)))
                                                .text_size(px(10.0))
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .cursor_pointer()
                                                .tooltip(make_tooltip("Move Layer Later"))
                                                .on_click(cx.listener(|app, _, window, cx| {
                                                    app.move_selected_layer(1, window, cx);
                                                }))
                                                .child("▶"),
                                        )
                                        .child(
                                            div()
                                                .id("lyr-duplicate")
                                                .px_1()
                                                .py(px(1.0))
                                                .rounded_sm()
                                                .hover(|s| s.bg(rgb(0x2b2b32)))
                                                .text_size(px(10.0))
                                                .text_color(rgb(0x93c5fd))
                                                .cursor_pointer()
                                                .tooltip(make_tooltip("Duplicate Layer"))
                                                .on_click(cx.listener(|app, _, window, cx| {
                                                    app.duplicate_selected_layer(window, cx);
                                                }))
                                                .child("Dup"),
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
                                ),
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
                        .child(self.render_slider(SliderParam::Clarity, cx))
                        .child(self.render_slider(SliderParam::Dehaze, cx))
                        .child(self.render_slider(SliderParam::Sharpness, cx))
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

    fn refresh_rename_plan(&mut self) {
        let indices = self.selected_indices_in_display_order();
        self.cached_rename_plan = build_rename_plan(
            &self.photos,
            &indices,
            &self.metadata_map,
            &self.technical_map,
            &self.custom_vars,
            &self.rename_recipe,
        );
        self.rename_plan_dirty = false;
    }

    fn load_template_for_editing(&mut self, idx: usize, cx: &mut Context<Self>) {
        let Some(tpl) = self.templates.get(idx).cloned() else {
            return;
        };
        let meta = PhotoMetadata {
            headline: tpl.headline,
            description: tpl.description,
            keywords: tpl.keywords,
            person_shown: tpl.person_shown,
            creators: tpl.creators,
            copyright: tpl.copyright,
            rights_usage_terms: tpl.rights_usage_terms,
            credit: tpl.credit,
            source: tpl.source,
            event: tpl.event,
            instructions: tpl.instructions,
            job_id: tpl.job_id,
            caption_writer: tpl.caption_writer,
            creator_job_title: tpl.creator_job_title,
            location_created: tpl.location_created,
            location_shown: tpl.location_shown,
            contact: tpl.contact,
            digital_source_type: tpl.digital_source_type,
            rating: tpl.rating.unwrap_or(0),
            color_label: tpl.color_label.unwrap_or(ColorLabel::None),
            ..Default::default()
        };
        self.form.load_from(&meta);
        self.editing_template_index = Some(idx);
        self.new_template_name.set_value(&tpl.name);
        self.status_message = format!(
            "Editing template '{}' in Metadata panel — click Save to update",
            tpl.name
        );
        cx.notify();
    }

    fn export_templates_dialog(&mut self, cx: &mut Context<Self>) {
        let templates = self.templates.clone();
        let custom_vars = self.custom_vars.clone();
        let dir = self
            .current_dir
            .clone()
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."));
        let receiver = cx.prompt_for_new_path(&dir, Some("apa-templates.json"));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(path))) = receiver.await {
                let res = export_templates_to_path(&path, &templates, &custom_vars);
                let _ = this.update(cx, |app, cx| {
                    match res {
                        Ok(()) => {
                            app.status_message = format!(
                                "Exported {} template(s) to {}",
                                templates.len(),
                                path_file_name(&path)
                            );
                        }
                        Err(e) => app.status_message = format!("Export templates failed: {e}"),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn import_templates_dialog(&mut self, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import Metadata Templates JSON".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await
                && let Some(path) = paths.into_iter().next()
            {
                let res = import_templates_from_path(&path);
                let _ = this.update(cx, |app, cx| {
                    match res {
                        Ok((imported, vars_opt)) => {
                            let count = imported.len();
                            for tpl in imported {
                                if let Some(existing) = app
                                    .templates
                                    .iter_mut()
                                    .find(|t| t.name.eq_ignore_ascii_case(&tpl.name))
                                {
                                    *existing = tpl;
                                } else {
                                    app.templates.push(tpl);
                                }
                            }
                            save_templates(&app.templates);
                            if let Some(vars) = vars_opt {
                                for (k, v) in vars {
                                    app.custom_vars.entry(k).or_insert(v);
                                }
                                save_custom_variables(&app.custom_vars);
                            }
                            app.status_message = format!("Imported {count} metadata template(s)");
                        }
                        Err(e) => app.status_message = format!("Import templates failed: {e}"),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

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
                                "Target: {}. Supports {{var|fallback}} syntax & inline '{{' autocomplete while typing.",
                                self.variable_target_field.display_label()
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
                    // Built-in variables catalog with LIVE resolved preview for primary photo
                    .child(
                        div()
                            .mt_2()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_SECONDARY))
                            .child("Built-in Variables (Live Preview)"),
                    )
                    .children(VARIABLE_CATALOG.iter().enumerate().map(|(i, doc)| {
                        let tok = doc.token;
                        let live_val = self.resolve_preview_for_primary(tok);
                        let preview_str = if !live_val.is_empty() && live_val != tok {
                            format!("{} → {}", doc.label, live_val)
                        } else {
                            format!("{} — e.g. {}", doc.label, doc.example)
                        };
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
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(preview_str),
                            )
                    }))
                    .into_any_element(),
            ),
            ActiveDrawer::Templates => Some({
                let tpl_count = self.templates.len();
                let is_editing = self.editing_template_index.is_some();
                div()
                    .id("drawer-tpls")
                    .w(px(364.0))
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
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .id("btn-import-tpls")
                                            .text_xs()
                                            .text_color(rgb(0x93c5fd))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|app, _, _, cx| {
                                                app.import_templates_dialog(cx);
                                            }))
                                            .child("Import"),
                                    )
                                    .child(
                                        div()
                                            .id("btn-export-tpls")
                                            .text_xs()
                                            .text_color(rgb(0x93c5fd))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|app, _, _, cx| {
                                                app.export_templates_dialog(cx);
                                            }))
                                            .child("Export"),
                                    )
                                    .child(
                                        div()
                                            .id("btn-close-tpl")
                                            .text_xs()
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|app, _, _, cx| {
                                                app.editing_template_index = None;
                                                app.active_drawer = ActiveDrawer::None;
                                                cx.notify();
                                            }))
                                            .child("✕"),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .child("⌘1..⌘9 apply templates anywhere (even while typing). Use ▲/▼ to reorder slots or click modes to cycle Replace / Append / Keep."),
                    )
                    // Save current form as new or updated template
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .child(div().flex_1().child(self.render_text_box(
                                InputFieldId::NewTemplateName,
                                &self.new_template_name,
                                if is_editing {
                                    "Update template name (Enter)"
                                } else {
                                    "New template name (Enter to save)"
                                },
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
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.handle_input_submit(
                                            InputFieldId::NewTemplateName,
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child(if is_editing { "Update" } else { "Save" }),
                            )
                            .when(is_editing, |r| {
                                r.child(
                                    div()
                                        .id("btn-cancel-edit-tpl")
                                        .px_1p5()
                                        .py_1()
                                        .rounded_sm()
                                        .bg(rgb(BG_CARD))
                                        .text_xs()
                                        .text_color(rgb(TEXT_MUTED))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|app, _, _, cx| {
                                            app.editing_template_index = None;
                                            app.new_template_name.clear();
                                            cx.notify();
                                        }))
                                        .child("Cancel"),
                                )
                            }),
                    )
                    .children(self.templates.iter().enumerate().map(|(i, tpl)| {
                        let sel = self.selected_indices.len();
                        let editing_this = self.editing_template_index == Some(i);
                        let hotkey = if i < 9 {
                            Some(format!("⌘{}", i + 1))
                        } else {
                            None
                        };
                        let resolved_desc = if !tpl.description.is_empty() {
                            Some(self.resolve_preview_for_primary(&tpl.description))
                        } else {
                            None
                        };
                        let resolved_hl = if !tpl.headline.is_empty() {
                            Some(self.resolve_preview_for_primary(&tpl.headline))
                        } else {
                            None
                        };
                        div()
                            .p_2()
                            .rounded_md()
                            .bg(rgb(BG_CARD))
                            .border_1()
                            .border_color(if editing_this {
                                rgb(ACCENT_ORANGE)
                            } else {
                                rgb(BORDER_SUBTLE)
                            })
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
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .when(i > 0, |r| {
                                                r.child(
                                                    div()
                                                        .id(ElementId::Name(SharedString::from(
                                                            format!("tpl-up-{i}"),
                                                        )))
                                                        .px_1()
                                                        .text_xs()
                                                        .text_color(rgb(TEXT_MUTED))
                                                        .hover(|s| s.text_color(rgb(TEXT_PRIMARY)))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(move |app, _, _, cx| {
                                                            if i > 0 && i < app.templates.len() {
                                                                app.templates.swap(i - 1, i);
                                                                save_templates(&app.templates);
                                                                cx.notify();
                                                            }
                                                        }))
                                                        .child("▲"),
                                                )
                                            })
                                            .when(i + 1 < tpl_count, |r| {
                                                r.child(
                                                    div()
                                                        .id(ElementId::Name(SharedString::from(
                                                            format!("tpl-dn-{i}"),
                                                        )))
                                                        .px_1()
                                                        .text_xs()
                                                        .text_color(rgb(TEXT_MUTED))
                                                        .hover(|s| s.text_color(rgb(TEXT_PRIMARY)))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(move |app, _, _, cx| {
                                                            if i + 1 < app.templates.len() {
                                                                app.templates.swap(i, i + 1);
                                                                save_templates(&app.templates);
                                                                cx.notify();
                                                            }
                                                        }))
                                                        .child("▼"),
                                                )
                                            })
                                            .child(
                                                div()
                                                    .id(ElementId::Name(SharedString::from(
                                                        format!("ed-tpl-{i}"),
                                                    )))
                                                    .px_1()
                                                    .text_xs()
                                                    .text_color(rgb(0x93c5fd))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |app, _, _, cx| {
                                                        app.load_template_for_editing(i, cx);
                                                    }))
                                                    .child("Edit"),
                                            )
                                            .child(
                                                div()
                                                    .id(ElementId::Name(SharedString::from(
                                                        format!("rm-tpl-{i}"),
                                                    )))
                                                    .text_xs()
                                                    .text_color(rgb(TEXT_MUTED))
                                                    .hover(|s| s.text_color(rgb(0xe5484d)))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |app, _, _, cx| {
                                                        if i < app.templates.len() {
                                                            app.templates.remove(i);
                                                            if app.editing_template_index == Some(i) {
                                                                app.editing_template_index = None;
                                                            }
                                                            save_templates(&app.templates);
                                                            cx.notify();
                                                        }
                                                    }))
                                                    .child("×"),
                                            ),
                                    ),
                            )
                            // Per-field merge mode toggles
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_1()
                                    .child(
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "tpl-hlm-{i}"
                                            ))))
                                            .px_1p5()
                                            .py(px(1.0))
                                            .rounded_sm()
                                            .bg(rgb(BG_SURFACE))
                                            .border_1()
                                            .border_color(rgb(BORDER_SUBTLE))
                                            .text_size(px(10.0))
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                if let Some(t) = app.templates.get_mut(i) {
                                                    t.headline_mode = t.headline_mode.next();
                                                    save_templates(&app.templates);
                                                    cx.notify();
                                                }
                                            }))
                                            .child(format!("HL: {}", tpl.headline_mode.label())),
                                    )
                                    .child(
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "tpl-dm-{i}"
                                            ))))
                                            .px_1p5()
                                            .py(px(1.0))
                                            .rounded_sm()
                                            .bg(rgb(BG_SURFACE))
                                            .border_1()
                                            .border_color(rgb(BORDER_SUBTLE))
                                            .text_size(px(10.0))
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                if let Some(t) = app.templates.get_mut(i) {
                                                    t.description_mode = t.description_mode.next();
                                                    save_templates(&app.templates);
                                                    cx.notify();
                                                }
                                            }))
                                            .child(format!("Desc: {}", tpl.description_mode.label())),
                                    )
                                    .child(
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "tpl-kwm-{i}"
                                            ))))
                                            .px_1p5()
                                            .py(px(1.0))
                                            .rounded_sm()
                                            .bg(rgb(BG_SURFACE))
                                            .border_1()
                                            .border_color(rgb(BORDER_SUBTLE))
                                            .text_size(px(10.0))
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                if let Some(t) = app.templates.get_mut(i) {
                                                    t.append_keywords = !t.append_keywords;
                                                    save_templates(&app.templates);
                                                    cx.notify();
                                                }
                                            }))
                                            .child(if tpl.append_keywords {
                                                "KW: Append"
                                            } else {
                                                "KW: Replace"
                                            }),
                                    )
                                    .child(
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "tpl-pm-{i}"
                                            ))))
                                            .px_1p5()
                                            .py(px(1.0))
                                            .rounded_sm()
                                            .bg(rgb(BG_SURFACE))
                                            .border_1()
                                            .border_color(rgb(BORDER_SUBTLE))
                                            .text_size(px(10.0))
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                if let Some(t) = app.templates.get_mut(i) {
                                                    t.append_persons = !t.append_persons;
                                                    save_templates(&app.templates);
                                                    cx.notify();
                                                }
                                            }))
                                            .child(if tpl.append_persons {
                                                "People: Append"
                                            } else {
                                                "People: Replace"
                                            }),
                                    ),
                            )
                            .when_some(resolved_hl, |col, hl| {
                                col.child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(0xbfdbfe))
                                        .child(format!("HL → {hl}")),
                                )
                            })
                            .when_some(resolved_desc, |col, desc| {
                                col.child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(TEXT_SECONDARY))
                                        .child(desc),
                                )
                            })
                            .when(!tpl.copyright.is_empty(), |col| {
                                col.child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(TEXT_MUTED))
                                        .child(self.resolve_preview_for_primary(&tpl.copyright)),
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
                    .into_any_element()
            }),
            ActiveDrawer::Keywords => Some({
                let active_tags: HashSet<String> = self
                    .form
                    .keywords
                    .iter()
                    .map(|k| k.to_ascii_lowercase())
                    .collect();
                let active_subject_codes: HashSet<String> = self
                    .primary_index
                    .and_then(|i| self.photos.get(i))
                    .and_then(|e| self.metadata_map.get(&e.path))
                    .map(|m| m.subject_code.iter().cloned().collect())
                    .unwrap_or_default();
                let sel_count = self
                    .selected_indices
                    .len()
                    .max(usize::from(self.primary_index.is_some()));
                let q = self.keyword_filter_buf.value.trim().to_ascii_lowercase();

                div()
                    .id("drawer-keywords")
                    .w(px(356.0))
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
                                    .child("Keywords & IPTC Topics"),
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
                    // Tab switch: My Keywords vs Official IPTC Media Topics (17 NewsCodes)
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .child(
                                div()
                                    .id("kw-tab-mine")
                                    .flex_1()
                                    .py_1()
                                    .rounded_sm()
                                    .text_xs()
                                    .flex()
                                    .justify_center()
                                    .cursor_pointer()
                                    .bg(if !self.keywords_show_media_topics {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .text_color(rgb(0xffffff))
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.keywords_show_media_topics = false;
                                        cx.notify();
                                    }))
                                    .child("My Keywords"),
                            )
                            .child(
                                div()
                                    .id("kw-tab-iptc")
                                    .flex_1()
                                    .py_1()
                                    .rounded_sm()
                                    .text_xs()
                                    .flex()
                                    .justify_center()
                                    .cursor_pointer()
                                    .bg(if self.keywords_show_media_topics {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .text_color(rgb(0xffffff))
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.keywords_show_media_topics = true;
                                        cx.notify();
                                    }))
                                    .child("IPTC Media Topics (17)"),
                            ),
                    )
                    // Live keyword / topic filter
                    .child(self.render_text_box(
                        InputFieldId::KeywordFilter,
                        &self.keyword_filter_buf,
                        "Filter tags or IPTC topics...",
                        false,
                        cx,
                    ))
                    .when(!self.keywords_show_media_topics, |col| {
                        col.child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .text_xs()
                                .child(
                                    div()
                                        .text_color(rgb(TEXT_MUTED))
                                        .child(format!("Click tag to toggle on {sel_count} photo(s)")),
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
                        .children(self.keyword_tree.iter().enumerate().filter_map(|(ci, cat)| {
                            let cat_matches = q.is_empty()
                                || cat.name.to_ascii_lowercase().contains(&q);
                            let filtered_tags: Vec<(usize, String)> = cat
                                .tags
                                .iter()
                                .enumerate()
                                .filter(|(_, t)| {
                                    cat_matches || t.to_ascii_lowercase().contains(&q)
                                })
                                .map(|(ti, t)| (ti, t.clone()))
                                .collect();
                            if !cat_matches && filtered_tags.is_empty() {
                                return None;
                            }
                            let cat_name = cat.name.clone();
                            Some(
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
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(rgb(TEXT_PRIMARY))
                                                    .child(cat.name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .id(ElementId::Name(SharedString::from(
                                                        format!("rm-kwcat-{ci}"),
                                                    )))
                                                    .text_xs()
                                                    .text_color(rgb(TEXT_MUTED))
                                                    .hover(|s| s.text_color(rgb(0xe5484d)))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |app, _, _, cx| {
                                                        if ci < app.keyword_tree.len() {
                                                            app.keyword_tree.remove(ci);
                                                            save_keyword_tree(&app.keyword_tree);
                                                            cx.notify();
                                                        }
                                                    }))
                                                    .child("×"),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .gap_1()
                                            .children(filtered_tags.into_iter().map(
                                                |(ti, tag)| {
                                                    let has_tag = active_tags
                                                        .contains(&tag.to_ascii_lowercase());
                                                    let c = cat_name.clone();
                                                    let t = tag.clone();
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .rounded_sm()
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
                                                        .child(
                                                            div()
                                                                .id(ElementId::Name(
                                                                    SharedString::from(format!(
                                                                        "skw-{ci}-{ti}"
                                                                    )),
                                                                ))
                                                                .px_1p5()
                                                                .py(px(2.0))
                                                                .text_xs()
                                                                .cursor_pointer()
                                                                .text_color(if has_tag {
                                                                    rgb(0x86efac)
                                                                } else {
                                                                    rgb(TEXT_PRIMARY)
                                                                })
                                                                .on_click(cx.listener(
                                                                    move |app, _, _, cx| {
                                                                        app.apply_structured_keyword_to_selection(
                                                                            &c, &t, cx,
                                                                        );
                                                                    },
                                                                ))
                                                                .child(if has_tag {
                                                                    format!("✓ {tag}")
                                                                } else {
                                                                    tag.clone()
                                                                }),
                                                        )
                                                        .child(
                                                            div()
                                                                .id(ElementId::Name(
                                                                    SharedString::from(format!(
                                                                        "skw-rm-{ci}-{ti}"
                                                                    )),
                                                                ))
                                                                .pr_1()
                                                                .text_size(px(10.0))
                                                                .text_color(rgb(TEXT_MUTED))
                                                                .hover(|s| {
                                                                    s.text_color(rgb(0xe5484d))
                                                                })
                                                                .cursor_pointer()
                                                                .on_click(cx.listener(
                                                                    move |app, _, _, cx| {
                                                                        if let Some(cat) =
                                                                            app.keyword_tree
                                                                                .get_mut(ci)
                                                                            && ti < cat.tags.len()
                                                                        {
                                                                            cat.tags.remove(ti);
                                                                            save_keyword_tree(
                                                                                &app.keyword_tree,
                                                                            );
                                                                            cx.notify();
                                                                        }
                                                                    },
                                                                ))
                                                                .child("×"),
                                                        )
                                                },
                                            )),
                                    ),
                            )
                        }))
                    })
                    .when(self.keywords_show_media_topics, |col| {
                        col.child(
                            div()
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
                                .child(format!(
                                    "Offline IPTC NewsCodes Media Topics — toggles IPTC SubjectCode + keyword on {sel_count} photo(s)"
                                )),
                        )
                        .children(IPTC_MEDIA_TOPICS.iter().enumerate().filter_map(|(gi, grp)| {
                            let grp_match = q.is_empty()
                                || grp.name.to_ascii_lowercase().contains(&q)
                                || grp.code.contains(&q);
                            let matching_topics: Vec<(usize, &'static str, &'static str)> = grp
                                .topics
                                .iter()
                                .enumerate()
                                .filter(|(_, (code, lbl))| {
                                    grp_match
                                        || lbl.to_ascii_lowercase().contains(&q)
                                        || code.contains(&q)
                                })
                                .map(|(ti, &(c, l))| (ti, c, l))
                                .collect();
                            if !grp_match && matching_topics.is_empty() {
                                return None;
                            }
                            let gcode = grp.code;
                            let gname = grp.name;
                            let g_active = active_subject_codes.contains(gcode);
                            Some(
                                div()
                                    .p_2()
                                    .rounded_md()
                                    .bg(rgb(BG_CARD))
                                    .border_1()
                                    .border_color(if g_active {
                                        rgb(ACCENT_GREEN)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .flex()
                                    .flex_col()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "iptc-grp-{gi}"
                                            ))))
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                app.toggle_media_topic_for_selection(
                                                    gcode, gname, cx,
                                                );
                                            }))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(if g_active {
                                                        rgb(0x86efac)
                                                    } else {
                                                        rgb(TEXT_PRIMARY)
                                                    })
                                                    .child(if g_active {
                                                        format!("✓ {}", grp.name)
                                                    } else {
                                                        grp.name.to_string()
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(10.0))
                                                    .text_color(rgb(TEXT_MUTED))
                                                    .child(grp.code),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .gap_1()
                                            .children(matching_topics.into_iter().map(
                                                |(ti, code, lbl)| {
                                                    let active = active_subject_codes.contains(code)
                                                        || active_tags
                                                            .contains(&lbl.to_ascii_lowercase());
                                                    div()
                                                        .id(ElementId::Name(SharedString::from(
                                                            format!("iptc-top-{gi}-{ti}"),
                                                        )))
                                                        .px_2()
                                                        .py(px(2.0))
                                                        .rounded_sm()
                                                        .text_xs()
                                                        .cursor_pointer()
                                                        .bg(if active {
                                                            rgb(0x1f3b2c)
                                                        } else {
                                                            rgb(BG_SURFACE)
                                                        })
                                                        .border_1()
                                                        .border_color(if active {
                                                            rgb(ACCENT_GREEN)
                                                        } else {
                                                            rgb(BORDER_SUBTLE)
                                                        })
                                                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                        .text_color(if active {
                                                            rgb(0x86efac)
                                                        } else {
                                                            rgb(TEXT_PRIMARY)
                                                        })
                                                        .on_click(cx.listener(
                                                            move |app, _, _, cx| {
                                                                app.toggle_media_topic_for_selection(
                                                                    code, lbl, cx,
                                                                );
                                                            },
                                                        ))
                                                        .child(if active {
                                                            format!("✓ {lbl}")
                                                        } else {
                                                            lbl.to_string()
                                                        })
                                                },
                                            )),
                                    ),
                            )
                        }))
                    })
                    .into_any_element()
            }),
            ActiveDrawer::Rename => Some({
                let preview_plan = &self.cached_rename_plan;
                let change_count = preview_plan.iter().filter(|p| p.changed).count();
                let linked_count: usize = preview_plan.iter().map(|p| p.linked.len()).sum();
                let recipe_count = self.rename_recipes.len();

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
                                    .flex()
                                    .items_center()
                                    .rounded_sm()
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
                                    .child(
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "rrec-{i}"
                                            ))))
                                            .px_2()
                                            .py(px(2.0))
                                            .text_xs()
                                            .cursor_pointer()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                app.load_rename_recipe_into_inputs(
                                                    rec_clone.clone(),
                                                );
                                                app.rename_plan_dirty = true;
                                                cx.notify();
                                            }))
                                            .child(rec.name.clone()),
                                    )
                                    .when(recipe_count > 1, |r| {
                                        r.child(
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "rrec-rm-{i}"
                                                ))))
                                                .pr_1()
                                                .text_size(px(10.0))
                                                .text_color(rgb(TEXT_MUTED))
                                                .hover(|s| s.text_color(rgb(0xe5484d)))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |app, _, _, cx| {
                                                    if i < app.rename_recipes.len()
                                                        && app.rename_recipes.len() > 1
                                                    {
                                                        app.rename_recipes.remove(i);
                                                        save_rename_recipes(&app.rename_recipes);
                                                        cx.notify();
                                                    }
                                                }))
                                                .child("×"),
                                        )
                                    })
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
                                                app.rename_plan_dirty = true;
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
                                        app.rename_plan_dirty = true;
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
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.handle_input_submit(
                                            InputFieldId::RenameRecipeName,
                                            window,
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
                                    let can_del = self.export_presets.len() > 1;
                                    div()
                                        .flex()
                                        .items_center()
                                        .rounded_sm()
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
                                        .child(
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "epre-{i}"
                                                ))))
                                                .px_2()
                                                .py(px(2.0))
                                                .text_xs()
                                                .cursor_pointer()
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .on_click(cx.listener(move |app, _, _, cx| {
                                                    app.load_export_preset_into_inputs(
                                                        pr_clone.clone(),
                                                    );
                                                    cx.notify();
                                                }))
                                                .child(pr.name.clone()),
                                        )
                                        .when(can_del, |r| {
                                            r.child(
                                                div()
                                                    .id(ElementId::Name(SharedString::from(format!(
                                                        "epre-rm-{i}"
                                                    ))))
                                                    .pr_1()
                                                    .text_size(px(10.0))
                                                    .text_color(rgb(TEXT_MUTED))
                                                    .hover(|s| s.text_color(rgb(0xe5484d)))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |app, _, _, cx| {
                                                        if i < app.export_presets.len()
                                                            && app.export_presets.len() > 1
                                                        {
                                                            app.export_presets.remove(i);
                                                            save_export_presets(&app.export_presets);
                                                            cx.notify();
                                                        }
                                                    }))
                                                    .child("×"),
                                            )
                                        })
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
                    // Pre-export required fields check toggle
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .child("Pre-Delivery Field Check"),
                            )
                            .child(
                                div()
                                    .id("btn-exp-req-check")
                                    .px_2()
                                    .py(px(1.0))
                                    .rounded_sm()
                                    .text_xs()
                                    .cursor_pointer()
                                    .bg(if self.export_preset.check_required_fields {
                                        rgb(0x1f3254)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .border_1()
                                    .border_color(if self.export_preset.check_required_fields {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.export_preset.check_required_fields =
                                            !app.export_preset.check_required_fields;
                                        cx.notify();
                                    }))
                                    .child(if self.export_preset.check_required_fields {
                                        "On"
                                    } else {
                                        "Off"
                                    }),
                            ),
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
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(TEXT_MUTED))
                                        .child("Opacity"),
                                )
                                .children([0.35f32, 0.55, 0.75, 0.95].into_iter().map(|op| {
                                    let pct = (op * 100.0).round() as u32;
                                    let active =
                                        (self.export_preset.watermark_opacity - op).abs() < 0.08;
                                    div()
                                        .id(ElementId::Name(SharedString::from(format!(
                                            "wop-{pct}"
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
                                            app.export_preset.watermark_opacity = op;
                                            cx.notify();
                                        }))
                                        .child(format!("{pct}%"))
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
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.handle_input_submit(
                                            InputFieldId::ExportPresetName,
                                            window,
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
                            .child(if sel_count > 1 {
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
                let resolved_dest = resolve_ingest_dest_dir_with_sample(
                    &preview_cfg,
                    self.ingest_sources.first().map(|p| p.as_path()),
                    &self.custom_vars,
                );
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
                            )
                            .child(
                                div()
                                    .id("btn-ingest-sha256")
                                    .px_2()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(if self.ingest_config.verify_checksum {
                                        rgb(0x1f3b2c)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .border_1()
                                    .border_color(if self.ingest_config.verify_checksum {
                                        rgb(ACCENT_GREEN)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .text_xs()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.ingest_config.verify_checksum =
                                            !app.ingest_config.verify_checksum;
                                        cx.notify();
                                    }))
                                    .child("SHA-256 Verify"),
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
                                                let can_del = self.upload_destinations.len() > 1;
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .rounded_sm()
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
                                                    .child(
                                                        div()
                                                            .id(ElementId::Name(
                                                                SharedString::from(format!(
                                                                    "up-dest-{i}"
                                                                )),
                                                            ))
                                                            .px_2()
                                                            .py(px(3.0))
                                                            .text_xs()
                                                            .cursor_pointer()
                                                            .text_color(rgb(TEXT_PRIMARY))
                                                            .on_click(cx.listener(
                                                                move |app, _, _, cx| {
                                                                    app.sync_upload_from_inputs();
                                                                    app.select_upload_destination(
                                                                        i,
                                                                    );
                                                                    cx.notify();
                                                                },
                                                            ))
                                                            .child(dest.name.clone()),
                                                    )
                                                    .when(can_del, |r| {
                                                        r.child(
                                                            div()
                                                                .id(ElementId::Name(
                                                                    SharedString::from(format!(
                                                                        "up-dest-rm-{i}"
                                                                    )),
                                                                ))
                                                                .pr_1()
                                                                .text_size(px(10.0))
                                                                .text_color(rgb(TEXT_MUTED))
                                                                .hover(|s| {
                                                                    s.text_color(rgb(0xe5484d))
                                                                })
                                                                .cursor_pointer()
                                                                .on_click(cx.listener(
                                                                    move |app, _, _, cx| {
                                                                        if i < app
                                                                            .upload_destinations
                                                                            .len()
                                                                            && app
                                                                                .upload_destinations
                                                                                .len()
                                                                                > 1
                                                                        {
                                                                            app.upload_destinations
                                                                                .remove(i);
                                                                            let next = app
                                                                                .upload_dest_index
                                                                                .min(
                                                                                    app.upload_destinations
                                                                                        .len()
                                                                                        .saturating_sub(
                                                                                            1,
                                                                                        ),
                                                                                );
                                                                            app.select_upload_destination(
                                                                                next,
                                                                            );
                                                                            save_upload_destinations(
                                                                                &app.upload_destinations,
                                                                            );
                                                                            cx.notify();
                                                                        }
                                                                    },
                                                                ))
                                                                .child("×"),
                                                        )
                                                    })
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
                                    app.paste_copied_metadata_to_selection(cx);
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

    fn render_raw_metadata_modal(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if !self.show_raw_metadata_modal {
            return None;
        }
        let (title_name, json_text) = if let Some(entry) = self
            .primary_index
            .and_then(|i| self.photos.get(i))
        {
            let bundle = MetadataBundle {
                metadata: self
                    .metadata_map
                    .get(&entry.path)
                    .cloned()
                    .unwrap_or_default(),
                technical: self
                    .technical_map
                    .get(&entry.path)
                    .cloned()
                    .unwrap_or_default(),
                edits: self.edits.get(&entry.path).cloned(),
            };
            (entry.file_name.clone(), bundle.to_raw_json_pretty())
        } else {
            (
                "No Photo Selected".to_string(),
                "{}".to_string(),
            )
        };
        let copy_json = json_text.clone();
        Some(
            div()
                .id("raw-meta-backdrop")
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
                        app.show_raw_metadata_modal = false;
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .id("raw-meta-modal")
                        .w(px(760.0))
                        .max_h(px(640.0))
                        .rounded_lg()
                        .bg(rgb(BG_SIDEBAR))
                        .border_1()
                        .border_color(rgb(ACCENT_BLUE))
                        .p_4()
                        .flex()
                        .flex_col()
                        .gap_3()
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
                                                .text_sm()
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .child(format!("Raw Metadata — {title_name}")),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(TEXT_MUTED))
                                                .child("Full IPTC / XMP / EXIF / MakerNote / ICC / C2PA snapshot"),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .id("btn-copy-raw-meta-json")
                                                .px_2p5()
                                                .py_1()
                                                .rounded_sm()
                                                .bg(rgb(0x1f3254))
                                                .border_1()
                                                .border_color(rgb(ACCENT_BLUE))
                                                .text_xs()
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |app, _, _, cx| {
                                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                                        copy_json.clone(),
                                                    ));
                                                    app.status_message =
                                                        "Copied raw metadata JSON to clipboard"
                                                            .to_string();
                                                    cx.notify();
                                                }))
                                                .child("Copy JSON"),
                                        )
                                        .child(
                                            div()
                                                .id("btn-close-raw-meta")
                                                .px_2p5()
                                                .py_1()
                                                .rounded_sm()
                                                .bg(rgb(BG_CARD))
                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                .text_xs()
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|app, _, _, cx| {
                                                    app.show_raw_metadata_modal = false;
                                                    cx.notify();
                                                }))
                                                .child("Close (Esc)"),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .id("raw-meta-json-scroll")
                                .flex_1()
                                .max_h(px(520.0))
                                .overflow_y_scroll()
                                .p_2p5()
                                .rounded_sm()
                                .bg(rgb(BG_INPUT))
                                .border_1()
                                .border_color(rgb(BORDER_SUBTLE))
                                .text_xs()
                                .text_color(rgb(0xd4d4d8))
                                .child(json_text),
                        ),
                ),
        )
    }

    fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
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
                    .flex()
                    .items_center()
                    .gap_2()
                    .overflow_hidden()
                    .when_some(self.current_meta_write_error(), |row, err| {
                        row.child(
                            div()
                                .id("status-meta-err-pill")
                                .px_1p5()
                                .py(px(1.0))
                                .rounded_sm()
                                .bg(rgb(0x4a1d1f))
                                .border_1()
                                .border_color(rgb(0xe5484d))
                                .text_color(rgb(0xfecaca))
                                .cursor_pointer()
                                .whitespace_nowrap()
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.clear_meta_write_error();
                                    cx.notify();
                                }))
                                .child(format!("⚠ {err} (dismiss)")),
                        )
                    })
                    .child(
                        div()
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(self.status_message.clone()),
                    ),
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
        if self.active_drawer == ActiveDrawer::Rename && self.rename_plan_dirty {
            self.refresh_rename_plan();
        }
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
            .on_action(cx.listener(|app, _: &menu_actions::Quit, _, cx| {
                app.flush_current_edits_sync();
                app.maybe_auto_save_dirty_form(cx);
                cx.quit();
            }))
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
                app.paste_copied_metadata_to_selection(cx);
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
                    app.selected_layer_id = None;
                    app.brush_painting = false;
                    app.update_current_edits(|s| *s = EditSettings::default(), true, window, cx);
                    app.status_message = "Reset edits to default".to_string();
                }
            }))
            .on_action(cx.listener(|app, _: &menu_actions::ToggleBeforeAfter, window, cx| {
                if app.mode == ViewMode::Edit {
                    app.show_before = !app.show_before;
                    app.reprocess_preview(window, cx);
                }
            }))
            .on_action(cx.listener(|app, _: &menu_actions::ToggleClippingOverlay, window, cx| {
                if app.mode == ViewMode::Edit {
                    app.show_clipping_overlay = !app.show_clipping_overlay;
                    app.reprocess_preview(window, cx);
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
            .on_action(cx.listener(|app, _: &menu_actions::ViewCaption, window, cx| {
                if let Some(idx) = app
                    .primary_index
                    .or_else(|| app.visible_indices().first().copied())
                {
                    app.open_in_caption(idx, window, cx);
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
                app.save_workspace_settings();
                cx.notify();
            }))
            .on_action(cx.listener(|app, _: &menu_actions::ToggleInspector, _, cx| {
                app.show_inspector = !app.show_inspector;
                app.save_workspace_settings();
                cx.notify();
            }))
            .on_action(cx.listener(|app, _: &menu_actions::ToggleFaceBar, _, cx| {
                app.show_face_bar = !app.show_face_bar;
                app.save_workspace_settings();
                cx.notify();
            }))
            .on_action(cx.listener(|app, _: &menu_actions::TogglePairRawJpeg, window, cx| {
                app.pair_raw_jpeg = !app.pair_raw_jpeg;
                app.save_workspace_settings();
                app.prune_selection_to_visible(window);
                app.status_message = if app.pair_raw_jpeg {
                    "RAW+JPEG stacking enabled".to_string()
                } else {
                    "RAW+JPEG stacking disabled".to_string()
                };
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
            .on_action(cx.listener(|app, _: &menu_actions::ToggleReject, window, cx| {
                app.toggle_reject_for_selection(window, cx);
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
            .on_action(cx.listener(|app, _: &menu_actions::CopyPreviousMetadata, _, cx| {
                app.copy_previous_photo_metadata(cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::FixNextMetadataIssue, window, cx| {
                app.jump_to_next_metadata_issue(window, cx);
            }))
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
                        let c = app.active_curve_channel;
                        app.update_current_edits(
                            |s| s.curve_for_channel_mut(c)[pt_idx] = val,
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
                        app.reprocess_preview(window, cx);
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
                        app.reprocess_preview(window, cx);
                    }
                } else if app.crop_drag_kind.is_some() {
                    if ev.dragging() {
                        let mx: f32 = ev.position.x.into();
                        let my: f32 = ev.position.y.into();
                        if let Some((vx, vy)) = app.map_edit_viewport_point(mx, my) {
                            app.update_interactive_crop_drag(vx, vy, cx);
                        }
                    } else {
                        app.crop_drag_kind = None;
                        app.crop_drag_start = None;
                        if let Some(prev) = app.drag_start_edits.take()
                            && let Some(path) = app.editing_path.clone()
                        {
                            app.push_edit_undo(&path, prev);
                            app.invalidate_preview_cache(&path, window);
                        }
                        app.persist_current_edits_to_xmp();
                        app.reprocess_preview(window, cx);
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
                        app.reprocess_preview(window, cx);
                    }
                } else if app.manual_face_drag_start.is_some() {
                    if ev.dragging() {
                        let b = app.edit_viewport_bounds.get();
                        let bw: f32 = b.size.width.into();
                        let bh: f32 = b.size.height.into();
                        if bw > 4.0 && bh > 4.0 {
                            let mx: f32 = ev.position.x.into();
                            let my: f32 = ev.position.y.into();
                            let ox: f32 = b.origin.x.into();
                            let oy: f32 = b.origin.y.into();
                            app.manual_face_drag_curr = Some((
                                ((mx - ox) / bw).clamp(0.0, 1.0),
                                ((my - oy) / bh).clamp(0.0, 1.0),
                            ));
                            cx.notify();
                        }
                    } else {
                        app.commit_manual_face_drag(cx);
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
                    if app.crop_drag_kind.take().is_some() {
                        app.crop_drag_start = None;
                        if let Some(prev) = app.drag_start_edits.take()
                            && let Some(path) = app.editing_path.clone()
                        {
                            app.push_edit_undo(&path, prev);
                            app.invalidate_preview_cache(&path, window);
                        }
                        app.persist_current_edits_to_xmp();
                        app.reprocess_preview(window, cx);
                    }
                    if app.manual_face_drag_start.is_some() {
                        app.commit_manual_face_drag(cx);
                    }
                    if app.tone_curve_drag.take().is_some() {
                        if let Some(prev) = app.drag_start_edits.take()
                            && let Some(path) = app.editing_path.clone()
                        {
                            app.push_edit_undo(&path, prev);
                            app.invalidate_preview_cache(&path, window);
                        }
                        app.persist_current_edits_to_xmp();
                        app.reprocess_preview(window, cx);
                    }
                    if app.active_drag.take().is_some() {
                        if let Some(prev) = app.drag_start_edits.take()
                            && let Some(path) = app.editing_path.clone()
                        {
                            app.push_edit_undo(&path, prev);
                            app.invalidate_preview_cache(&path, window);
                        }
                        app.persist_current_edits_to_xmp();
                        app.reprocess_preview(window, cx);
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
                        ViewMode::Caption => self.render_caption_center(cx).into_any_element(),
                        ViewMode::Compare => self.render_compare_center(cx).into_any_element(),
                        ViewMode::Edit => self.render_edit_center(cx).into_any_element(),
                    })
                    .children(self.render_drawer(cx))
                    .when(self.show_inspector && self.mode != ViewMode::Caption, |row| {
                        row.child(match self.mode {
                            ViewMode::Edit => self.render_edit_inspector(cx).into_any_element(),
                            ViewMode::Browser | ViewMode::Loupe | ViewMode::Compare | ViewMode::Caption => {
                                self.render_metadata_inspector(cx).into_any_element()
                            }
                        })
                    }),
            )
            .when(self.mode != ViewMode::Browser || self.photos.is_empty(), |col| {
                col.child(self.render_status_bar(cx))
            })
            .children(self.render_toolbar_popover(cx))
            .children(self.render_context_menu(cx))
            .children(self.render_shortcuts_modal(cx))
            .children(self.render_raw_metadata_modal(cx))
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

    #[test]
    fn multiselect_metadata_form_never_clobbers_untouched_fields() {
        let mut a = PhotoMetadata::default();
        a.headline = "Summit Opening".to_string();
        a.description = "Leaders arrive in Oslo.".to_string();
        a.copyright = "© 2026 Agency".to_string();
        a.keywords = vec!["summit".to_string(), "oslo".to_string()];

        let mut b = PhotoMetadata::default();
        b.headline = "Press Conference".to_string();
        b.description = "Spokesperson answers questions.".to_string();
        b.copyright = "© 2026 Agency".to_string();
        b.keywords = vec!["summit".to_string(), "press".to_string()];

        let mut form = MetadataForm::default();
        form.load_from_selection(&[a.clone(), b.clone()]);

        // Differing fields are flagged mixed; identical fields are populated
        assert!(form.mixed.contains(&InputFieldId::Headline));
        assert!(form.mixed.contains(&InputFieldId::Description));
        assert!(!form.mixed.contains(&InputFieldId::Copyright));
        assert_eq!(form.copyright.value, "© 2026 Agency");

        // User edits ONLY City and adds a keyword + removes "summit"
        form.loc_created_city.set_value("Oslo");
        form.mark_touched(InputFieldId::LocCreatedCity);
        form.add_keyword_in_form("nordic");
        form.remove_keyword_in_form("summit");

        form.write_into(&mut a, true);
        form.write_into(&mut b, true);

        // Untouched differing fields must stay intact on both photos!
        assert_eq!(a.headline, "Summit Opening");
        assert_eq!(b.headline, "Press Conference");
        assert_eq!(a.description, "Leaders arrive in Oslo.");
        assert_eq!(b.description, "Spokesperson answers questions.");
        // Touched field applied to both
        assert_eq!(a.location_created.city, "Oslo");
        assert_eq!(b.location_created.city, "Oslo");
        // Tag delta merged cleanly without erasing unique tags
        assert_eq!(a.keywords, vec!["oslo".to_string(), "nordic".to_string()]);
        assert_eq!(b.keywords, vec!["press".to_string(), "nordic".to_string()]);
    }
}
