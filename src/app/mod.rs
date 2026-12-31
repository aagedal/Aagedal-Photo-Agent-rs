use crate::analysis::{
    AnalysisAnnotation, AnalysisAnnotationTool, AnalysisAnnotationsStore, AnalysisInspectorTab,
    AnalysisNotesStore, AnalysisPdfReportOptions, AnalysisPixelChannel, AnalysisPixelViewMode,
    AnalysisProjectArchive, AnalysisWorkspaceMode, EvidenceSeverity, SolarDay, SolarPolarCondition,
    build_analysis_report_markdown, build_evidence_findings, calculate_solar_day,
    crop_bgra8_region, export_analysis_archive, extract_annotation_closeups,
    import_analysis_archive, load_analysis_annotations, load_analysis_notes,
    parse_exif_or_iso_timestamp_utc, render_analysis_bgra8, render_analysis_evidence_jpeg,
    render_analysis_pdf_report, save_analysis_annotations, save_analysis_notes,
    upscale_bgra8_nearest_neighbor,
};
use crate::conflict_recovery::{
    ConflictEntry, ConflictExportReceipt, ConflictOrigin, ConflictRecoveryStore, ConflictSnapshot,
};
use crate::deadline::{DeadlineProfile, load_deadline_profiles};
use crate::decoder::{
    DecodedWorking, PhotoDecoder, PhotoEntry, RawlerDecoder, SystemLocation, bgra8_to_render_image,
    eject_volume, ensure_demo_folder, is_view_only_path, list_subdirectories,
    list_system_locations, scan_directory,
};
use crate::develop_controls::{DevelopControlsLayout, DevelopPanelSection, DevelopSlider};
use crate::edits::{
    BrushDab, CropPreset, CropRect, CurveChannel, DEFAULT_TONE_CURVE,
    DevelopMultiSelectGlobalPatch, DevelopSection, EditSettings, FilmLookPreset, GamutProofTarget,
    HSL_CHANNEL_HEX, HdrStats, LinearImage, MaskKind, MaskLayer,
    MaskOverlayStyle, MosaicShape, RawDecodeProfile, ScopeMode, ScopeScale, SelectiveEditMask,
    ToneMappingMode, WatermarkLayer, WatermarkLayerPos, WhiteBalancePreset,
    apply_gamut_soft_proof_bgra, apply_post_layers_bgra_styled, compute_wb_from_neutral_rgb,
    eval_tone_curve, load_cube_lut_cached, render_hdr_scope_bgra8, render_scope_bgra8,
    temperature_slider_to_kelvin,
};
use crate::export::{
    BackupDiscoveryResult, ExportBitDepth, ExportColorSpace, ExportEditVersionsMode, ExportFormat,
    ExportLocationMode, ExportMetadataPolicy, ExportPreset, RESIZE_OPTIONS, ReportPhotoItem,
    WatermarkPosition, build_backup_copy_jobs, check_required_fields,
    discover_edited_folder_backup, export_all_named_versions, export_html_contact_sheet,
    export_metadata_csv, export_photo_with_versions_mode, export_single_photo,
    generate_advanced_export_preview, load_export_presets, resize_label, resolve_export_filename,
    resolve_export_output_dir, run_edited_folder_backup, sanitize_export_subfolder_name,
    save_export_presets,
};
use crate::face_models::{
    AURAFACE_SPEC, FaceModelAvailability, FaceModelDownloadError, FaceModelDownloadFailure,
    FaceModelDownloadState, FaceModelKind, FaceModelSpec, FaceModelTransferProgress,
    NeuralFaceStatus, SCRFD_10G_SPEC, download_and_verify_model, face_model_progress_is_preparing,
    face_model_progress_label, face_model_progress_percent, remove_installed_model,
};
use crate::faces::{
    FaceDatabase, KnownPeopleDatabase, crop_face_avatar, detect_faces_in_image,
    detect_faces_in_image_with_options,
};
use crate::geo::{
    DEFAULT_MAP_LAT, DEFAULT_MAP_LON, MAX_MAP_ZOOM, MIN_MAP_ZOOM, MapTileStyle,
    ReverseGeocodeResult, TILE_SIZE, clamp_lat, fetch_map_tile, format_dms, forward_geocode,
    geocode_cache_key, lat_lon_to_viewport_px, lat_lon_to_world_px, load_geocode_cache,
    osm_external_url, parse_lat_lon_pair, reverse_geocode, save_geocode_cache,
    viewport_px_to_lat_lon, visible_tiles, world_px_to_lat_lon,
};
use crate::ingest::{
    IngestConfig, IngestMode, find_matching_date_folders, resolve_ingest_dest_dir,
    resolve_ingest_dest_dir_for_photo, resolve_ingest_filename, run_ingest_batch_with_mission,
    scan_ingest_sources, sha256_file,
};
use crate::inline_mentions::{
    InlineMentionCandidate, InlineMentionConfirmAction, InlineMentionLookupResult,
    InlineMentionMatch, InlineMentionMemoryStore, InlineMentionMissingListKind,
    InlineMentionQuery, InlineMentionTriggerKind, active_inline_mention_query,
    lookup_inline_mentions,
};
use crate::macos_edr::MacEdrPhotoHost;
use crate::menu_actions;
use crate::metadata::{
    ColorLabel, DigitalSourceType, FileRevision, MetadataBundle, PhotoMetadata, TechnicalMeta,
    read_metadata, should_skip_empty_new_sidecar, sidecar_xmp_revision, write_metadata,
};
use crate::metadata_tools::{
    CompiledFindPattern, DateTimeOffset, FindReplaceFields, FindReplaceOptions,
    FindReplacePreviewItem, apply_date_shift_to_metadata, apply_find_replace_with_pattern,
    effective_timestamp, preview_find_replace, shift_timestamp_string,
};
use crate::planning::{
    FolderMissionContext, MissionClipSeam, MissionColorPreset, MissionContact, MissionPerson,
    MissionPlanStore, PlannedMission, PlanningSnapInterval, PlanningTimelineHoursMode,
    PrioritizedSuggestion, apply_template_to_mission, calendar_year_options,
    compute_drag_create_range, compute_rolling_seam_boundary, find_day_clip_seams,
    format_minutes_hhmm, group_mission_people_by_category, load_folder_mission_context_with_owner,
    load_mission_store, merge_structured_people_names,
    monday_first_month_cells, normalize_person_key, now_unix_ms, parse_mission_hex,
    parse_mission_people_list, place_day_clips, prioritized_suggestions_with_codes,
    save_folder_mission_context, save_mission_store, shift_month, snap_clip_move_magnetic,
    snap_minute_magnetic, suggest_missions_for_capture_dates, total_tracks_height,
};
use crate::rename::{RenamePlanItem, execute_rename_plan, path_file_name};
use crate::settings_window::{
    DevelopSettingsSubtab, KeywordsSettingsSubtab, MetadataSettingsSubtab, SettingsTab,
    SettingsWindow,
};
use crate::keyboard::{KeyOs, Keymap};
use crate::shortcuts::{
    DevelopGesture, ResolveContext, ShortcutAction, ShortcutContext, ShortcutModifiers,
    resolve_key, shortcut_groups,
};
use crate::similarity::VisualFingerprint;
use crate::structured_import::{
    AppBackupBundle, FlattenedKeywordEntry, MetadataImportMergeMode, StructuredImportPreview,
    StructuredKeywordList, StructuredMetadataBatch, search_structured_keywords,
    toggle_structured_entry,
};
use crate::teams::{
    TeamMember, TeamStore, load_team_store, save_team_store,
};
use crate::templates::{
    ApprovedKeywordsMode, DevelopTemplate, IPTC_MEDIA_TOPICS, KeywordCategory, MetadataFieldId,
    MetadataRequirementLevel, MetadataTemplate, VARIABLE_CATALOG, VariableContext,
    WorkspaceSettings, assign_template_shortcut, export_templates_to_path,
    find_template_for_shortcut, import_templates_from_path, load_custom_variables,
    load_develop_templates, load_favorites, load_keyword_tree, load_templates,
    load_workspace_settings, normalize_planning_visible_days,
    resolve_variables, save_custom_variables, save_develop_templates, save_favorites,
    save_keyword_tree, save_templates, save_workspace_settings, toggle_media_topic,
    toggle_structured_keyword,
};
use crate::trash::{
    DiskTrashedItem, TrashBatch, delete_disk_trashed_item_permanently, empty_folder_trash,
    list_folder_trash, move_photo_to_trash, restore_disk_trashed_item, restore_trashed_photo,
};
use crate::ui::icons;
use crate::ui::text_input::{TextFieldBuffer, TextKeyAction};
use crate::upload::{
    UploadDestination, UploadProtocol, UploadRenderMode, UploadedTracker,
    evaluate_upload_render_decision, load_upload_destinations, save_upload_destinations,
    test_upload_destination, upload_file_to_destination_cancellable,
};
use crate::variable_provenance::{
    MetadataVariableProvenance, VariableAffixRule, VariableListSeparatorSettings,
    VariableSpanResolutionContext, VariableSpanResolver, VariableSpanStaleness,
    load_photo_provenance, load_variable_affix_rules, load_variable_list_separators,
    save_photo_provenance,
};
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyView, AppContext, Bounds, ClipboardItem, Context, ElementId, FocusHandle,
    InteractiveElement, IntoElement, KeyDownEvent, KeyUpEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ObjectFit, ParentElement, PathBuilder, PathPromptOptions,
    Pixels, Point, Render,
    RenderImage, ScrollDelta, ScrollEvent, ScrollHandle, SharedString, StatefulInteractiveElement,
    Styled, StyledImage, TitlebarOptions, Window, WindowBounds, WindowControlArea, WindowHandle,
    WindowOptions, canvas, div, img, point, px, relative, rgb, rgba, size,
};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use crate::ui::theme::*;

mod activity_popover;
mod analysis_keys;
mod app_structure;
mod batch_ops;
mod browser;
mod browser_panes;
mod caption_copy_previous;
mod caption_faces;
mod caption_tools;
mod dictation_ui;
mod previous_people;
mod priority_strip;
mod provenance_anchors;
mod template_watch;
mod removed_photos;
mod rename_editor;
mod deadline_profiles_sheet;
mod face_scan_review_sheet;
mod deadline_workspace;
mod clean_feed;
pub(crate) mod clean_feed_output;
mod commands;
mod compare_keys;
mod context_menu;
mod context_menus;
mod develop_keys;
mod develop_layer_mute;
pub(crate) mod image_scaling;
mod thumbnail_controls;
mod video_keys;
mod keyboard_shortcuts_window;
mod metadata_review;
pub(crate) mod whats_new_window;
mod detached_scope;
mod drawers;
mod editor;
mod preview_render;
mod file_commands;
mod face_grid_keys;
mod face_bar_scan;
mod face_toolbar_controls;
mod face_workspace;
mod face_write_names;
mod faces_core;
mod faces_teams;
mod input;
mod jersey_queue_keys;
mod jersey_workspace;
mod match_row;
mod known_people_window;
pub(crate) use known_people_window::interchange as people_library;
mod loupe_compare;
mod map_geo;
mod mention_hint;
mod mention_popover;
mod mission_watch;
mod perf_probe;
mod browser_grid;
mod pane_cache;
mod filmstrip;
mod scopes_workspace;
mod settings_links;
mod sports;
mod structured_lists;
mod team_emblem_view;
mod teams_library_transfer;
mod teams_names;
mod types;
mod ui_analysis;
mod ui_browser;
mod ui_browser_panes;
mod ui_chrome;
mod ui_deliver;
mod ui_develop_layers;
mod ui_library_watermarks;
mod ui_edit_inspector;
mod ui_match_setup;
mod ui_match_setup_creator;
mod ui_mission_match;
mod ui_person_names_import;
mod ui_team_emblem_editor;
mod ui_team_import_review;
mod ui_teams_library;
mod color_picker;
mod ui_editor;
mod ui_face_grid;
mod ui_face_models;
mod ui_faces;
mod ui_review_queue;
mod ui_inspector;
mod ui_jersey_review;
mod ui_planning;
mod ui_sidebars;
mod ui_viewports;
mod writer;

use self::detached_scope::{DetachedScopeContext, DetachedScopeWindow, DetachedScopeWindowId};
use self::mention_hint::InlineMentionHintState;
use self::structured_lists::StructuredListsState;
pub(crate) use self::structured_lists::{
    APPROVED_KEYWORDS_TITLE, KEYWORD_LISTS_TITLE, PERSON_NAMES_TITLE, StructuredListKind,
    StructuredListRequest, StructuredListRequestKind, lists_storage_unavailable,
    save_approved_keywords_mode_setting, save_categories_as_keywords_setting,
};
pub use self::types::SortField;
use self::types::*;
use self::writer::*;

pub struct PhotoApp {
    focus_handle: FocusHandle,
    decoder: Arc<dyn PhotoDecoder>,
    meta_writer_tx: Sender<MetadataWriterMsg>,
    meta_write_error: Arc<Mutex<Option<String>>>,
    xmp_baselines: Arc<Mutex<HashMap<PathBuf, Option<FileRevision>>>>,
    conflict_inbox: Arc<Mutex<Vec<ConflictEntry>>>,
    conflict_store: ConflictRecoveryStore,
    conflict_review_snapshot: Option<ConflictSnapshot>,
    conflict_export_receipt: Option<ConflictExportReceipt>,
    conflict_confirm_discard_without_backup: bool,
    conflict_review_error: Option<String>,
    confirm_quit_while_busy: bool,

    // Layout & navigation
    mode: ViewMode,
    pending_startup_workspace_tab: Option<PrimaryWorkspaceTab>,
    sidebar_before_focused: Option<bool>,
    pub(crate) settings_window: Option<WindowHandle<SettingsWindow>>,
    pub(super) clean_feed_window: Option<WindowHandle<clean_feed::CleanFeedWindow>>,
    pub(crate) default_raw_decode_profile: RawDecodeProfile,
    pub(super) develop_color_match_compare: bool,
    pub(crate) whats_new_seen_version: String,
    pub(crate) show_whats_new_modal: bool,
    // VLM Auto Draft Advisor, AI Description Assistant, Batch Voice Transcription, Video, Web Import & Jersey OCR
    vlm_advisor_busy: bool,
    vlm_last_advice: Option<crate::ai_assist::AutoDevelopVlmAdvice>,
    show_description_assistant_modal: bool,
    desc_assist_style: crate::ai_assist::DescriptionStyle,
    desc_assist_prompt_buf: TextFieldBuffer,
    desc_assist_busy: bool,
    desc_assist_result: Option<crate::ai_assist::DescriptionDraftResult>,
    desc_assist_error: Option<String>,
    show_voice_transcription_modal: bool,
    voice_batch_items: Vec<crate::voice_memo::FolderVoiceMemoEntry>,
    voice_batch_running: bool,
    voice_batch_done: usize,
    voice_batch_total: usize,
    voice_batch_cancel: Arc<AtomicBool>,
    show_video_player_modal: bool,
    video_active_path: Option<PathBuf>,
    video_metadata: Option<crate::video_tools::VideoMetadata>,
    video_position_secs: f64,
    video_playing: bool,
    video_play_gen: u64,
    video_frame_gen: u64,
    video_current_frame: Option<Arc<RenderImage>>,
    video_still_format: crate::video_tools::VideoStillFormat,
    show_web_import_modal: bool,
    web_import_url_buf: TextFieldBuffer,
    web_import_candidates: Vec<crate::web_import::WebImportCandidate>,
    web_import_history: crate::web_import::WebImportHistory,
    web_import_busy: bool,
    pub(crate) show_c2pa_detail_modal: bool,
    pub(crate) whisper_ffmpeg_path: String,
    pub(crate) whisper_model_path: String,
    pub(crate) whisper_language: String,
    pub(crate) whisper_auto_associate_wav: bool,
    pub(crate) user_initials: String,
    /// Configurable list variable separators & conditional non-empty affixes (PR #162–#165).
    pub(crate) variable_list_separators: VariableListSeparatorSettings,
    pub(crate) variable_affix_rules: Vec<VariableAffixRule>,
    /// Per-photo tracked variable provenance stored strictly in `.photo_metadata/<filename>.meta.json`.
    pub(crate) variable_provenance_map: HashMap<PathBuf, MetadataVariableProvenance>,
    /// Display-only `{ } Variables` provenance overlay toggle in Metadata Inspector (OFF by default).
    pub(crate) show_variable_provenance_overlay: bool,
    /// Inline `@person` / `#keyword` mention state & persisted prefix-pick memory (PR #163–#165).
    pub(crate) inline_mention_memory: InlineMentionMemoryStore,
    /// Description dictation (mic button and popover).
    pub(crate) dictation: dictation_ui::DictationState,
    pub(crate) provenance_anchors: provenance_anchors::ProvenanceAnchorState,
    pub(crate) inline_mention_cursor: usize,
    pub(crate) inline_mention_dismissed_key: Option<(InputFieldId, usize, String)>,
    /// Temporary caret-anchored "missing list" hint for `@` / `#` (PR #169).
    pub(crate) inline_mention_hint: Option<InlineMentionHintState>,
    pub(crate) inline_mention_hint_dismissed: Option<(InputFieldId, usize, InlineMentionTriggerKind)>,
    pub(crate) inline_mention_hint_generation: u64,
    /// Keywords subtab to select once a newly opened Settings window registers (PR #169).
    pub(crate) pending_settings_keywords_subtab: Option<KeywordsSettingsSubtab>,
    /// Photo Mechanic–style save confirmation indicator (PR #161).
    pub(crate) metadata_save_confirm_count: u64,
    pub(crate) metadata_save_confirm_until: Option<Instant>,
    pub(crate) last_saved_destination: String,
    /// C2PA orange force-embed confirmation popover (PR #161).
    pub(crate) show_c2pa_force_embed_popover: bool,
    /// Active keyword/person chip action popover `(is_person, chip_index)` (PR #163).
    pub(crate) active_chip_popover: Option<(bool, usize)>,
    /// 350 ms post-drag Spacebar grace window for Planning clip drag-creation (PR #161).
    pub(crate) planning_post_drag_space_suppress_until: Option<Instant>,
    detached_scope_windows: HashMap<DetachedScopeWindowId, WindowHandle<DetachedScopeWindow>>,
    detached_scope_images: HashMap<DetachedScopeWindowId, Arc<RenderImage>>,
    last_develop_scope_bgra: Option<(Vec<u8>, u32, u32)>,
    pub(crate) show_sidebar: bool,
    pub(crate) show_inspector: bool,
    pub(crate) show_face_bar: bool,
    show_loupe_hud: bool,
    loupe_entered_simple_fullscreen: bool,
    pub(crate) show_face_boxes: bool,
    /// Caption Workspace "Faces" toggle: numbered overlays of the confirmed people
    /// (SwiftUI `showsConfirmedFaces`, off each launch).
    caption_show_confirmed_faces: bool,
    /// The Caption Workspace's open "Copy Previous" menu.
    caption_copy_previous_menu_open: bool,
    show_shortcuts_help: bool,
    show_raw_metadata_modal: bool,
    show_quick_template_modal: bool,
    quick_template_query: TextFieldBuffer,
    quick_template_cursor: usize,
    quick_template_creating: bool,
    assigning_template_shortcut: Option<usize>,
    show_sidebar_scopes: bool,
    pub(crate) auto_advance: bool,
    pub(crate) pair_raw_jpeg: bool,
    pub(crate) auto_save_metadata: bool,
    pub(crate) reopen_last_folder: bool,
    browser_scroll_handle: gpui::UniformListScrollHandle,
    filmstrip_scroll: ScrollHandle,
    active_drawer: ActiveDrawer,
    toolbar_popover: ToolbarPopover,
    framing_btn_bounds: Rc<Cell<Bounds<Pixels>>>,
    meta_filter_btn_bounds: Rc<Cell<Bounds<Pixels>>>,
    sort_field_btn_bounds: Rc<Cell<Bounds<Pixels>>>,
    edit_add_layer_btn_bounds: Rc<Cell<Bounds<Pixels>>>,
    edit_tools_btn_bounds: Rc<Cell<Bounds<Pixels>>>,
    analysis_channel_btn_bounds: Rc<Cell<Bounds<Pixels>>>,
    analysis_view_btn_bounds: Rc<Cell<Bounds<Pixels>>>,
    planning_color_btn_bounds: Rc<Cell<Bounds<Pixels>>>,
    planning_template_btn_bounds: Rc<Cell<Bounds<Pixels>>>,
    analysis_verify_btn_bounds: Rc<Cell<Bounds<Pixels>>>,
    inspector_tools_btn_bounds: Rc<Cell<Bounds<Pixels>>>,
    thumb_card_width: f32,
    thumb_slider_bounds: Rc<Cell<Bounds<Pixels>>>,
    thumb_slider_dragging: bool,
    pub(crate) thumb_fill: bool,
    pub(crate) show_format_badge: bool,
    pub(crate) browser_always_show_subfolders: bool,
    pub(crate) show_filename: bool,
    pub(crate) thumb_color_border: bool,
    pub(crate) thumb_compact_stars: bool,
    pub(crate) browser_proportional_rows: bool,
    pub(crate) technical_metadata_expanded: bool,
    pub(crate) luminance_range_expanded: bool,
    pub(crate) last_selected_photo_path: Option<PathBuf>,
    pub(crate) process_variables_before_upload: bool,
    sidebar_highlighted_dir: Option<PathBuf>,
    sidebar_expanded_dirs: HashSet<PathBuf>,
    sidebar_children_cache: HashMap<PathBuf, Vec<PathBuf>>,
    pub(crate) code_replacements: BTreeMap<String, String>,
    /// Transient hold-`D` (mute develop, keep crop/redactions) and hold-`M` (uncropped original)
    /// preview state shared by Full Screen/Loupe and Develop (PR #147 & #148).
    hold_mute_edits: bool,
    hold_show_original_uncropped: bool,
    /// Coordinate format for the Location section Copy/Format menu (`DD` / `DMS` / `DDM`, PR #149).
    gps_coord_format: u8,
    show_gps_format_menu: bool,
    /// Analysis nearest-neighbor scaling toggle (PR #149, default true).
    analysis_nearest_neighbor: bool,
    grid_width: Rc<Cell<f32>>,
    loupe_viewport_size: Rc<Cell<(f32, f32)>>,
    favorites: Vec<PathBuf>,
    subfolders: Vec<PathBuf>,
    locations: Vec<SystemLocation>,

    // Filters & sorting
    filter_colors: HashSet<ColorLabel>,
    filter_min_rating: u8,
    star_filter_mode: StarFilterMode,
    filter_face_cluster: Option<crate::face_id::GroupId>,
    filter_person_shown: PersonShownFilter,
    filter_required_meta: RequiredMetadataFilter,
    filter_missing_fields: HashSet<MissingFieldKind>,
    quick_filter: QuickFilter,
    pub(crate) sort_field: SortField,
    pub(crate) sort_ascending: bool,
    search_input: TextFieldBuffer,
    color_filter_bounds: Rc<Cell<Bounds<Pixels>>>,
    color_filter_drag: Option<(bool, usize)>,
    star_filter_bounds: Rc<Cell<Bounds<Pixels>>>,
    star_filter_drag: Option<StarFilterDrag>,

    // Folder & photo state (with multi-tab & dual split-pane browser session)
    current_dir: Option<PathBuf>,
    active_folder_mission_context: Option<FolderMissionContext>,
    active_folder_mission_owner: Option<PathBuf>,
    show_folder_people_editor: bool,
    folder_quick_add_person_buf: TextFieldBuffer,
    folder_quick_people_undo: Option<Vec<MissionPerson>>,
    folder_expanded_categories: HashSet<String>,
    /// Folder tabs, tab groups and splits (SwiftUI `BrowserPanesModel`).
    panes: browser_panes::BrowserPanes,
    /// Feature-specific keys (see [`commands::ContextKeyLayer`]).
    context_key_layers: Vec<commands::ContextKeyLayer>,
    compare_delete_prompt_open: bool,
    /// Set while handling a key press that nothing used, so the press reaches the menu bar.
    key_unhandled: bool,
    /// Toggle HDR: show HDR photos tone-mapped to SDR.
    /// The quit / close warning is on screen.
    quit_prompt_open: bool,
    pub(crate) photos: Vec<PhotoEntry>,
    paired_raw_indices: HashSet<usize>,
    paired_jpeg_indices: HashSet<usize>,
    pub(crate) selected_indices: BTreeSet<usize>,
    primary_index: Option<usize>,
    compare_select_index: Option<usize>,
    compare_candidate_index: Option<usize>,
    compare_sub_mode: CompareSubMode,
    compare_layout: CompareLayout,
    compare_wipe_x: f32,
    compare_wipe_dragging: bool,
    compare_wipe_bounds: Rc<Cell<Bounds<Pixels>>>,
    compare_sync_pan: bool,
    compare_align_offset: (f32, f32),
    compare_cand_pan_x: f32,
    compare_cand_pan_y: f32,
    pan_drag_is_candidate: bool,
    compare_burst_indices: Vec<usize>,
    compare_eliminated_stack: Vec<usize>,
    compare_version_photo: Option<PathBuf>,
    compare_version_previews: HashMap<String, Arc<RenderImage>>,
    compare_version_gen: u64,
    browser_undo_stack: Vec<BrowserUndoAction>,
    browser_redo_stack: Vec<BrowserUndoAction>,
    folder_trash_items: Vec<DiskTrashedItem>,
    confirm_empty_trash: bool,

    // Caches keyed by path
    thumbnails: HashMap<PathBuf, ThumbnailEntry>,
    failed_thumbnails: HashSet<PathBuf>,
    preview_cache: HashMap<PathBuf, (u32, u32, Arc<RenderImage>)>,
    preview_order: Vec<PathBuf>,
    preview_inflight: HashSet<PathBuf>,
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
    /// The legacy Location fields (`photoshop:City`/…).
    expand_loc_created: bool,
    /// The structured Location Created editor (`Iptc4xmpExt:LocationCreated`).
    expand_struct_loc_created: bool,
    expand_loc_shown: bool,
    pub(crate) show_inspector_editorial_extra: bool,
    pub(crate) show_inspector_contact: bool,
    pub(crate) show_inspector_loc_created: bool,
    pub(crate) show_inspector_loc_shown: bool,
    pub(crate) structured_person_shown_categories_as_keywords: bool,
    pub(crate) metadata_field_order: Vec<MetadataFieldId>,
    pub(crate) metadata_field_requirements: BTreeMap<String, MetadataRequirementLevel>,
    pub(crate) headline_min_len: usize,
    pub(crate) description_min_len: usize,
    pub(crate) metadata_minimum_lengths: BTreeMap<String, usize>,
    pub(crate) approved_keywords_mode: ApprovedKeywordsMode,
    pub(crate) approved_keywords: Vec<String>,

    // Variables, Default Stamp & Templates
    pub(crate) custom_vars: BTreeMap<String, String>,
    pub(crate) default_creator: String,
    pub(crate) default_copyright: String,
    pub(crate) default_credit: String,
    pub(crate) default_source: String,
    pub(crate) default_rights_usage_terms: String,
    pub(crate) default_caption_writer: String,
    pub(crate) default_digital_source_type: DigitalSourceType,
    new_var_key: TextFieldBuffer,
    new_var_value: TextFieldBuffer,
    pub(crate) templates: Vec<MetadataTemplate>,
    new_template_name: TextFieldBuffer,
    editing_template_index: Option<usize>,

    // Structured Keyword Lists & Offline IPTC Media Topics
    keyword_tree: Vec<KeywordCategory>,
    pub(crate) structured_keyword_lists: Vec<StructuredKeywordList>,
    pub(crate) structured_person_shown: StructuredKeywordList,
    /// Load state, baseline and revision of the two structured list files.
    pub(crate) structured_lists: StructuredListsState,
    active_keyword_list_idx: usize,
    pub(crate) include_parent_keyword: bool,
    pub(crate) include_keyword_synonyms: bool,
    keywords_show_media_topics: bool,
    keyword_filter_buf: TextFieldBuffer,
    new_kw_cat: TextFieldBuffer,
    new_kw_tag: TextFieldBuffer,

    // Batch Rename state
    rename_editor: rename_editor::RenameEditorState,
    deadline_profiles_sheet: deadline_profiles_sheet::DeadlineProfilesSheet,
    cached_rename_plan: Vec<RenamePlanItem>,
    rename_plan_dirty: bool,

    // Export Studio state
    export_presets: Vec<ExportPreset>,
    export_preset: ExportPreset,
    export_filename_buf: TextFieldBuffer,
    export_custom_subfolder_buf: TextFieldBuffer,
    export_watermark_buf: TextFieldBuffer,
    export_preset_name_buf: TextFieldBuffer,
    // Advanced Export Split-Loupe Preview & Backup Edited Files state
    export_preview_ref_img: Option<Arc<RenderImage>>,
    export_preview_enc_img: Option<Arc<RenderImage>>,
    export_preview_bytes: Option<u64>,
    export_preview_dims: Option<(u32, u32)>,
    export_preview_busy: bool,
    backup_discovery: Option<BackupDiscoveryResult>,
    backup_running: bool,
    backup_cancel: Arc<AtomicBool>,
    backup_progress: (usize, usize),

    // Photo Ingest state
    ingest_config: IngestConfig,
    ingest_sources: Vec<PathBuf>,
    ingest_subfolder_buf: TextFieldBuffer,
    ingest_rename_buf: TextFieldBuffer,
    ingest_start_seq_buf: TextFieldBuffer,
    ingest_sample_meta: Option<(PathBuf, MetadataBundle)>,
    ingest_mission_id: Option<String>,
    ingest_pre_mission_subfolder: Option<String>,
    ingest_capture_dates: Vec<chrono::NaiveDateTime>,
    is_ingesting: bool,
    ingest_cancel: Arc<AtomicBool>,

    // Upload / Delivery state
    upload_destinations: Vec<UploadDestination>,
    // Deadline Workspace, Delivery Plans & Privacy-Preserving Receipts
    deadline_profiles: Vec<DeadlineProfile>,
    active_deadline_profile_idx: usize,
    deadline: deadline_workspace::DeadlineWorkspace,
    delivery_receipts: Vec<crate::delivery_receipt::ReceiptListEntry>,
    upload_dest_index: usize,
    upload_dest_name_buf: TextFieldBuffer,
    upload_target_buf: TextFieldBuffer,
    upload_username_buf: TextFieldBuffer,
    upload_password_buf: TextFieldBuffer,
    show_upload_password: bool,
    is_testing_upload: bool,
    upload_test_result: Option<(bool, String)>,
    uploaded_tracker: UploadedTracker,
    is_uploading: bool,
    upload_cancel: Arc<AtomicBool>,

    // Batch Metadata Tools (Find & Replace + Date/Time Shift)
    meta_tools_tab: u8,
    meta_find_buf: TextFieldBuffer,
    meta_replace_buf: TextFieldBuffer,
    meta_find_case_sensitive: bool,
    meta_find_whole_word: bool,
    meta_find_use_regex: bool,
    meta_find_all_visible: bool,
    meta_find_fields: FindReplaceFields,
    meta_tools_preview_key: Option<(usize, usize, FindReplaceOptions)>,
    meta_tools_preview_cached: Result<(usize, usize, Vec<FindReplacePreviewItem>), String>,
    shift_days_buf: TextFieldBuffer,
    shift_hours_buf: TextFieldBuffer,
    shift_minutes_buf: TextFieldBuffer,
    shift_seconds_buf: TextFieldBuffer,

    // Visual Similarity state
    fingerprints: HashMap<PathBuf, VisualFingerprint>,
    similarity_ref: Option<PathBuf>,
    similarity_scores: HashMap<PathBuf, f32>,
    is_analyzing_similarity: bool,
    similarity_done: usize,
    similarity_total: usize,
    similarity_gen: u64,

    // Face recognition state
    pub(crate) face_db: FaceDatabase,
    pub(crate) known_people: KnownPeopleDatabase,
    pub(crate) face_similarity_threshold: f32,
    pub(crate) auto_match_known_people: bool,
    pub(crate) face_tiled_detection: bool,
    pub(crate) face_model_download: FaceModelDownloadState,
    pub(crate) face_model_download_status: Option<String>,
    face_model_download_cancel: Arc<AtomicBool>,
    pub(crate) is_downloading_ai_mask_models: bool,
    pub(crate) ai_mask_model_download_status: Option<String>,
    ai_mask_model_download_cancel: Arc<AtomicBool>,
    /// Queue + floating Develop-canvas progress banner for AI mask model downloads (PR #167).
    pub(crate) ai_mask_downloads: crate::ai_mask_downloads::AiMaskDownloadTracker,
    /// Layer card currently under the pointer (hover `×` delete affordance, PR #167).
    hovered_layer_card: Option<crate::layer_id::LayerId>,
    /// Horizontal scroll state of the Develop layer strip (overflow chevrons + indicator).
    layer_strip_scroll: ScrollHandle,
    face_avatars: HashMap<crate::face_id::GroupId, Arc<RenderImage>>,
    face_detection_avatars: HashMap<crate::face_id::FaceId, Arc<RenderImage>>,
    face_rename_buf: TextFieldBuffer,
    is_scanning_faces: bool,
    face_scan_dir: Option<PathBuf>,
    face_scan_cancel: Arc<AtomicBool>,
    /// Face data saves during the running scan, for a reviewed scan's receipt.
    face_scan_tally: face_scan_review_sheet::FaceScanTally,
    /// The face bar's "Review Authorized Face Scan…" sheet and its running scan.
    face_scan_review: face_scan_review_sheet::FaceScanReviewState,
    face_scan_done: usize,
    face_scan_total: usize,
    face_scan_failed: usize,
    manual_face_draw_mode: bool,
    manual_face_drag_start: Option<(f32, f32)>,
    manual_face_drag_curr: Option<(f32, f32)>,
    merge_source_cluster: Option<crate::face_id::GroupId>,
    expanded_face_cluster: Option<crate::face_id::GroupId>,
    expanded_face_filter: FaceGroupFilter,
    expanded_face_search: TextFieldBuffer,
    face_min_quality: f32,
    selected_face_detections: HashSet<crate::face_id::FaceId>,
    selected_face_groups: HashSet<crate::face_id::GroupId>,
    face_move_picker_open: bool,
    /// Faces core: review queue, doubts, Known People suggestions (`faces_core.rs`).
    faces_core: faces_core::FacesCoreState,
    /// The face grid and review queue (`face_workspace`).
    face_ws: face_workspace::FaceWorkspace,

    // Team Manager & Assignment Rosters state
    team_store: TeamStore,
    sports: sports::SportsState,
    /// Teams library sheet, Person Names team import and links, Match Setup's creator.
    teams_names: teams_names::TeamsNamesState,
    selected_team_id: Option<String>,
    team_bulk_import_buf: TextFieldBuffer,
    team_show_bulk_import: bool,

    // Scopes (Waveform / Parade / Vectorscope / Histogram) & HDR Telemetry
    scope_mode: ScopeMode,
    scope_scale: ScopeScale,
    scope_image: Option<Arc<RenderImage>>,
    develop_expanded_scopes: Vec<ScopeMode>,
    develop_scope_order: Vec<ScopeMode>,
    /// Global Develop inspector section order & hidden optional controls (Settings → Develop).
    pub(crate) develop_controls: DevelopControlsLayout,
    develop_multi_scope_images: HashMap<ScopeMode, Arc<RenderImage>>,
    hdr_stats: HdrStats,
    hdr_visualize_headroom: bool,

    // Planning Workspace state (3.0.0-beta.9/10)
    mission_store: MissionPlanStore,
    planning_displayed_year: i32,
    planning_displayed_month: u32,
    planning_window_start: chrono::NaiveDate,
    planning_visible_days: usize,
    planning_selected_mission_id: Option<String>,
    planning_snap_interval: PlanningSnapInterval,
    planning_hours_mode: PlanningTimelineHoursMode,
    mission_title_buf: TextFieldBuffer,
    mission_headline_buf: TextFieldBuffer,
    mission_desc_buf: TextFieldBuffer,
    mission_city_buf: TextFieldBuffer,
    mission_state_buf: TextFieldBuffer,
    mission_country_buf: TextFieldBuffer,
    mission_country_code_buf: TextFieldBuffer,
    mission_venue_buf: TextFieldBuffer,
    mission_event_buf: TextFieldBuffer,
    mission_job_id_buf: TextFieldBuffer,
    mission_creator_buf: TextFieldBuffer,
    mission_credit_buf: TextFieldBuffer,
    mission_copyright_buf: TextFieldBuffer,
    mission_instructions_buf: TextFieldBuffer,
    mission_gps_buf: TextFieldBuffer,
    mission_map_search_buf: TextFieldBuffer,
    mission_add_kw_buf: TextFieldBuffer,
    mission_add_person_buf: TextFieldBuffer,
    mission_contact_name_buf: TextFieldBuffer,
    mission_contact_role_buf: TextFieldBuffer,
    mission_contact_email_buf: TextFieldBuffer,
    mission_contact_phone_buf: TextFieldBuffer,
    planning_selected_contact_idx: usize,
    mission_notes_buf: TextFieldBuffer,
    planning_show_more_iptc: bool,
    planning_collapsed_categories: HashSet<String>,
    planning_expanded_categories: HashSet<String>,
    planning_people_undo: Option<(String, Vec<MissionPerson>)>,
    /// The mission editor's open match pop-up (`ui_mission_match`).
    mission_match_popover: ui_mission_match::MissionMatchPopoverState,
    planning_show_import_people: bool,
    planning_import_people_buf: TextFieldBuffer,
    planning_import_people_cat_buf: TextFieldBuffer,
    planning_calendar_menu_day: Option<chrono::NaiveDate>,
    planning_max_tracks_height: Option<f32>,
    planning_deleted_undo: Vec<PlannedMission>,
    planning_confirm_delete_id: Option<String>,
    planning_clip_drag: Option<PlanningClipDrag>,
    planning_create_drag: Option<PlanningCreateDrag>,
    planning_seam_drag: Option<PlanningSeamDrag>,
    planning_track_bounds: Rc<Cell<Bounds<Pixels>>>,
    review_copy_prev_fill_only: bool,

    // Shared Interactive Map & Reverse Geocoding state (Inspector, Review, Planning, OSINT Analysis)
    map_tiles: HashMap<(MapTileStyle, u8, u32, u32), Arc<RenderImage>>,
    map_tile_order: VecDeque<(MapTileStyle, u8, u32, u32)>,
    map_tiles_inflight: HashSet<(MapTileStyle, u8, u32, u32)>,
    map_style: MapTileStyle,
    geocode_cache: HashMap<String, ReverseGeocodeResult>,
    geocode_inflight: HashSet<String>,
    geocode_last_error: Option<String>,
    map_drag: Option<MapDragState>,
    // Inspector & Review GPS Map
    show_inspector_gps_map: bool,
    inspector_map_center: (f64, f64),
    inspector_map_zoom: u8,
    inspector_map_bounds: Rc<Cell<Bounds<Pixels>>>,
    gps_map_search_buf: TextFieldBuffer,
    // Planning Map
    planning_map_open: bool,
    planning_map_center: (f64, f64),
    planning_map_zoom: u8,
    planning_map_bounds: Rc<Cell<Bounds<Pixels>>>,
    // OSINT Analysis Map & SHA-256 cache
    analysis_map_center: (f64, f64),
    analysis_map_zoom: u8,
    analysis_map_split: bool,
    analysis_map_show_folder_pins: bool,
    analysis_map_bounds: Rc<Cell<Bounds<Pixels>>>,
    analysis_map_hover_coord: Option<(f64, f64)>,
    analysis_probed_coord: Option<(f64, f64)>,
    analysis_sha256_cache: HashMap<PathBuf, String>,
    analysis_sha256_inflight: HashSet<PathBuf>,

    // Deliver Workspace state (3.0.0-beta.9/10)
    deliver_scope: DeliverSelectionScope,

    // Analysis Workspace state (3.0.0-beta.9/10)
    analysis_mode: AnalysisWorkspaceMode,
    analysis_channel: AnalysisPixelChannel,
    analysis_view_mode: AnalysisPixelViewMode,
    analysis_compare: bool,
    analysis_loupe: bool,
    analysis_sweep_center: u8,
    analysis_inspector_tab: AnalysisInspectorTab,
    #[allow(dead_code)]
    analysis_scope_mode: ScopeMode,
    analysis_expanded_scopes: Vec<ScopeMode>,
    analysis_scope_order: Vec<ScopeMode>,
    analysis_multi_scope_images: HashMap<ScopeMode, Arc<RenderImage>>,
    analysis_selection_waveform: Option<Arc<RenderImage>>,
    analysis_selection_vectorscope: Option<Arc<RenderImage>>,
    analysis_selection_pixel_dims: Option<(u32, u32)>,
    analysis_scope_full_bgra: Option<(Vec<u8>, u32, u32)>,
    analysis_scope_selection_bgra: Option<(Vec<u8>, u32, u32)>,
    analysis_region: Option<[f32; 4]>,
    analysis_region_drag_start: Option<(f32, f32)>,
    analysis_viewport_bounds: Rc<Cell<Bounds<Pixels>>>,
    analysis_hover_sample: Option<(u32, u32, u8, u8, u8, u8)>,
    analysis_rendered_image: Option<Arc<RenderImage>>,
    analysis_rendered_key: Option<(PathBuf, AnalysisPixelViewMode, AnalysisPixelChannel, u8, bool)>,
    analysis_scope_image: Option<Arc<RenderImage>>,
    analysis_notes: AnalysisNotesStore,
    analysis_note_buf: TextFieldBuffer,
    analysis_annotations: AnalysisAnnotationsStore,
    analysis_ann_tool: AnalysisAnnotationTool,
    analysis_ann_drag_start: Option<(f32, f32)>,
    analysis_ann_drag_curr: Option<(f32, f32)>,
    analysis_selected_ann_ids: BTreeSet<u64>,
    analysis_dragging_arrow_mid_id: Option<u64>,
    analysis_polygon_draft: Vec<[f32; 2]>,
    analysis_map_show_solar_rays: bool,
    analysis_closeup_cols: usize,
    analysis_compare_enabled: bool,
    analysis_compare_index: Option<usize>,
    analysis_dual_loupe_enabled: bool,
    analysis_dual_loupe_norm: [f32; 2],
    analysis_show_developed: bool,

    // Active editor state & macOS EDR hardware presentation
    edr_host: Option<Rc<MacEdrPhotoHost>>,
    hdr_preview_cache: HashMap<PathBuf, Arc<LinearImage>>,
    rendered_hdr_linear: Option<Arc<LinearImage>>,
    edit_load_gen: u64,
    editing_path: Option<PathBuf>,
    working: Option<Arc<DecodedWorking>>,
    working_proxy_interactive: Option<Arc<LinearImage>>,
    edit_base_cache: Option<Arc<EditBaseCache>>,
    /// Geometry-applied Develop source reused across preview frames (see `preview_render`).
    preview_geom_cache: Option<Arc<preview_render::PreviewGeomCache>>,
    /// A Develop preview render is running on the background executor.
    preview_render_in_flight: bool,
    /// Edits changed while a preview render was in flight; render once more when it lands.
    preview_render_pending: bool,
    last_develop_scope_update: Option<Instant>,
    /// Newest scope frame skipped by the drag throttle, shown when the interval elapses.
    deferred_develop_scope: Option<preview_render::ScopeSource>,
    is_developing_raw: bool,
    rendered_preview: Option<Arc<RenderImage>>,
    // Appendable background Auto Draft queue + unsure-frame review flags
    auto_draft_queue: Arc<Mutex<VecDeque<PathBuf>>>,
    is_running_auto_draft: bool,
    auto_draft_cancel: Arc<AtomicBool>,
    auto_draft_done: usize,
    auto_draft_total: usize,
    auto_draft_unsure: HashSet<PathBuf>,
    last_edit_ms: f32,
    show_before: bool,
    show_before_split: bool,
    before_split_x: f32,
    show_clipping_overlay: bool,
    gamut_proof_target: GamutProofTarget,
    gamut_oob_pct: f32,
    wb_eyedropper_active: bool,
    // Speed Edit (keyboard hold + canvas drag / pinned HUD in Edit mode)
    speed_edit_pinned: bool,
    speed_edit_param: SliderParam,
    speed_edit_held_key: Option<String>,
    speed_edit_hold_adjusted: bool,
    speed_edit_drag: Option<(f32, f32)>,

    // Develop panel sections, HSL, Curves, Versions, Interactive Crop & Selective Copy/Paste
    active_curve_channel: CurveChannel,
    active_hsl_channel: usize,
    show_hsl_panel: bool,
    show_film_panel: bool,
    show_watermarks_panel: bool,
    selected_wm_layer_id: Option<crate::layer_id::LayerId>,
    wm_layer_text_buf: TextFieldBuffer,
    show_split_tone_panel: bool,
    show_versions_panel: bool,
    new_version_name_buf: TextFieldBuffer,
    develop_muted_sections: HashSet<DevelopSection>,
    develop_templates: Vec<DevelopTemplate>,
    show_develop_templates_panel: bool,
    new_develop_template_name_buf: TextFieldBuffer,
    develop_template_include_crop: bool,
    selective_edit_mask: SelectiveEditMask,
    show_selective_paste_panel: bool,
    crop_drag_kind: Option<CropDragKind>,
    crop_drag_start: Option<(f32, f32, CropRect)>,
    slider_numeric_buf: TextFieldBuffer,
    slider_numeric_param: Option<SliderParam>,

    // Non-destructive Local Mask Layers state (Edit mode)
    selected_layer_id: Option<crate::layer_id::LayerId>,
    show_crop_panel: bool,
    show_mask_overlay: bool,
    mask_overlay_style: MaskOverlayStyle,
    brush_painting: bool,
    brush_erase: bool,
    brush_size: f32,
    brush_hardness: f32,
    brush_flow: f32,
    layer_canvas_dragging: bool,
    layer_drag_start: Option<(f32, f32)>,
    pub(crate) ai_mask_busy: bool,
    pub(crate) ai_mask_request_seq: u64,
    pub(crate) ai_mask_point_subtract_mode: bool,
    pub(crate) ai_box_drag_start: Option<(f32, f32)>,
    pub(crate) ai_box_drag_start_px: Option<(f32, f32)>,
    pub(crate) ai_box_drag_curr: Option<(f32, f32)>,
    edit_cursor_local: Option<(f32, f32)>,
    edit_viewport_bounds: Rc<Cell<Bounds<Pixels>>>,

    // Slider & Tone Curve drag state
    slider_bounds: HashMap<SliderParam, Rc<Cell<Bounds<Pixels>>>>,
    active_drag: Option<ActiveSliderDrag>,
    tone_curve_bounds: Rc<Cell<Bounds<Pixels>>>,
    tone_curve_drag: Option<usize>,

    // Activity & Status
    context_menu: Option<context_menu::ContextMenu>,
    structure: app_structure::AppStructureState,
    show_sidebar_activity: bool,
    activity_text: String,
    activity_log: VecDeque<ActivityLogEntry>,
    pub(crate) status_message: String,
}


impl PhotoApp {
    pub fn new(initial_dir: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        crate::perf_log::mark("app_new_begin", "");
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);

        let mut slider_bounds = HashMap::new();
        for param in SliderParam::all_params() {
            slider_bounds.insert(param, Rc::new(Cell::new(Bounds::default())));
        }

        let export_presets = load_export_presets();
        let export_preset = export_presets.first().cloned().unwrap_or_default();
        let ws = load_workspace_settings();
        let mut ingest_config = IngestConfig::default();
        ingest_config.process_variables_on_import = ws.process_variables_on_import;
        crate::swift_transfer_prefs::apply_import_defaults(&mut ingest_config);
        let upload_destinations = load_upload_destinations();
        let active_upload = upload_destinations.first().cloned().unwrap_or_default();
        let team_store = load_team_store();
        let selected_team_id = team_store.teams.first().map(|t| t.id.clone());
        // The saved tabs and splits (SwiftUI `browserPaneSession.v1`), else the flat tab list
        // an older Rust build saved. Panes whose folder is missing keep it, so tabs on an
        // unplugged drive survive the launch.
        let mut panes = if ws.reopen_last_folder {
            ws.browser_pane_session
                .as_ref()
                .and_then(crate::swift_settings::pane_session_from_json)
                .and_then(|snapshot| browser_panes::BrowserPanes::from_session(&snapshot))
                .unwrap_or_else(|| {
                    let tabs: Vec<PathBuf> = if ws.open_tabs.is_empty() {
                        ws.last_dir.iter().cloned().collect()
                    } else {
                        ws.open_tabs.clone()
                    };
                    browser_panes::BrowserPanes::from_tabs(&tabs, ws.active_tab_index)
                })
        } else {
            let mut single = browser_panes::BrowserPanes::single();
            // Keep the stored layout until the user opens a folder or arranges panes.
            single.persist = ws.browser_pane_session.is_none();
            single
        };
        let restored_dir = panes.active_record().dir.clone().filter(|p| p.is_dir());
        let startup_dir = match initial_dir {
            // A folder given on the command line opens in a new tab or the tab showing it.
            Some(dir) => Some(dir),
            None => restored_dir,
        };
        if startup_dir.is_some() {
            panes.persist = true;
        }
        let legacy_keyword_tree = load_keyword_tree();
        let (structured_lists, structured_keyword_lists, structured_person_shown, approved_keywords) =
            StructuredListsState::load(&ws.approved_keywords);
        let known_people = KnownPeopleDatabase::load();
        let mission_store = load_mission_store();
        let today = chrono::Local::now().date_naive();
        let initial_mission_id = mission_store
            .missions_in_window(today, 7)
            .first()
            .copied()
            .or_else(|| mission_store.missions.first())
            .map(|m| m.id.clone());
        let analysis_notes = load_analysis_notes();
        let analysis_annotations = load_analysis_annotations();
        let (deadline_profiles, active_deadline_profile_idx) = load_deadline_profiles();
        let delivery_receipts = crate::delivery_receipts::DeliveryReceiptStore::shared()
            .list()
            .unwrap_or_else(|err| {
                eprintln!("[receipts] {err:#}");
                Vec::new()
            });
        let develop_templates = load_develop_templates();
        let develop_expanded_scopes = ScopeMode::decode_develop_expanded(&ws.develop_expanded_scopes);
        let develop_scope_order = ScopeMode::decode_develop_order(&ws.develop_scope_order);
        let analysis_expanded_scopes = ScopeMode::decode_analysis_expanded(&ws.analysis_expanded_scopes);
        let analysis_scope_order = ScopeMode::decode_develop_order(&ws.analysis_scope_order);
        let saved_primary_tab = PrimaryWorkspaceTab::from_label(&ws.last_primary_workspace_tab);
        let planning_visible_days = normalize_planning_visible_days(ws.planning_visible_days);

        let meta_write_error: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let xmp_baselines: Arc<Mutex<HashMap<PathBuf, Option<FileRevision>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let conflict_inbox: Arc<Mutex<Vec<ConflictEntry>>> = Arc::new(Mutex::new(Vec::new()));
        Self::observe_held_input_release(window, cx);
        let mut app = Self {
            focus_handle,
            decoder: Arc::new(RawlerDecoder::new()),
            meta_writer_tx: spawn_metadata_writer_thread(
                Arc::clone(&meta_write_error),
                Arc::clone(&xmp_baselines),
                Arc::clone(&conflict_inbox),
            ),
            meta_write_error,
            xmp_baselines,
            conflict_inbox,
            conflict_store: ConflictRecoveryStore::new(),
            conflict_review_snapshot: None,
            conflict_export_receipt: None,
            conflict_confirm_discard_without_backup: false,
            conflict_review_error: None,
            confirm_quit_while_busy: false,
            mode: ViewMode::Browser,
            pending_startup_workspace_tab: None,
            sidebar_before_focused: None,
            settings_window: None,
            clean_feed_window: None,
            default_raw_decode_profile: ws.default_raw_decode_profile,
            develop_color_match_compare: false,
            whats_new_seen_version: ws.whats_new_seen_version.clone(),
            show_whats_new_modal: false,
            vlm_advisor_busy: false,
            vlm_last_advice: None,
            show_description_assistant_modal: false,
            desc_assist_style: crate::ai_assist::DescriptionStyle::WireCaption,
            desc_assist_prompt_buf: TextFieldBuffer::single_line(""),
            desc_assist_busy: false,
            desc_assist_result: None,
            desc_assist_error: None,
            show_voice_transcription_modal: false,
            voice_batch_items: Vec::new(),
            voice_batch_running: false,
            voice_batch_done: 0,
            voice_batch_total: 0,
            voice_batch_cancel: Arc::new(AtomicBool::new(false)),
            show_video_player_modal: false,
            video_active_path: None,
            video_metadata: None,
            video_position_secs: 0.0,
            video_playing: false,
            video_play_gen: 0,
            video_frame_gen: 0,
            video_current_frame: None,
            video_still_format: crate::video_tools::VideoStillFormat::Jpeg,
            show_web_import_modal: false,
            web_import_url_buf: TextFieldBuffer::single_line(""),
            web_import_candidates: Vec::new(),
            web_import_history: crate::web_import::WebImportHistory::default(),
            web_import_busy: false,
            show_c2pa_detail_modal: false,
            whisper_ffmpeg_path: ws.whisper_ffmpeg_path.clone(),
            whisper_model_path: ws.whisper_model_path.clone(),
            whisper_language: ws.whisper_language.clone(),
            whisper_auto_associate_wav: ws.whisper_auto_associate_wav,
            user_initials: ws.user_initials.clone(),
            variable_list_separators: load_variable_list_separators(),
            variable_affix_rules: load_variable_affix_rules(),
            variable_provenance_map: HashMap::new(),
            // SwiftUI `@AppStorage(showMetadataVariableProvenance)`, default off.
            show_variable_provenance_overlay: crate::swift_settings::bridge()
                .bool_or(crate::swift_settings::keys::SHOW_METADATA_VARIABLE_PROVENANCE, false),
            inline_mention_memory: InlineMentionMemoryStore::load(),
            dictation: dictation_ui::DictationState::new(),
            provenance_anchors: provenance_anchors::ProvenanceAnchorState::new(),
            inline_mention_cursor: 0,
            inline_mention_dismissed_key: None,
            inline_mention_hint: None,
            inline_mention_hint_dismissed: None,
            inline_mention_hint_generation: 0,
            pending_settings_keywords_subtab: None,
            metadata_save_confirm_count: 0,
            metadata_save_confirm_until: None,
            last_saved_destination: String::new(),
            show_c2pa_force_embed_popover: false,
            active_chip_popover: None,
            planning_post_drag_space_suppress_until: None,
            detached_scope_windows: HashMap::new(),
            detached_scope_images: HashMap::new(),
            last_develop_scope_bgra: None,
            show_sidebar: ws.show_sidebar,
            show_inspector: ws.show_inspector,
            show_face_bar: ws.show_face_bar,
            show_loupe_hud: true,
            loupe_entered_simple_fullscreen: false,
            show_face_boxes: ws.show_face_boxes_in_loupe,
            caption_show_confirmed_faces: false,
            caption_copy_previous_menu_open: false,
            show_shortcuts_help: false,
            show_raw_metadata_modal: false,
            show_quick_template_modal: false,
            quick_template_query: TextFieldBuffer::single_line(""),
            quick_template_cursor: 0,
            quick_template_creating: false,
            assigning_template_shortcut: None,
            show_sidebar_scopes: ws.show_sidebar_scopes,
            auto_advance: ws.auto_advance,
            pair_raw_jpeg: ws.pair_raw_jpeg,
            auto_save_metadata: ws.auto_save_metadata,
            reopen_last_folder: ws.reopen_last_folder,
            browser_scroll_handle: gpui::UniformListScrollHandle::new(),
            filmstrip_scroll: ScrollHandle::new(),
            active_drawer: ActiveDrawer::None,
            toolbar_popover: ToolbarPopover::None,
            framing_btn_bounds: Rc::new(Cell::new(Bounds::default())),
            meta_filter_btn_bounds: Rc::new(Cell::new(Bounds::default())),
            sort_field_btn_bounds: Rc::new(Cell::new(Bounds::default())),
            edit_add_layer_btn_bounds: Rc::new(Cell::new(Bounds::default())),
            edit_tools_btn_bounds: Rc::new(Cell::new(Bounds::default())),
            analysis_channel_btn_bounds: Rc::new(Cell::new(Bounds::default())),
            analysis_view_btn_bounds: Rc::new(Cell::new(Bounds::default())),
            planning_color_btn_bounds: Rc::new(Cell::new(Bounds::default())),
            planning_template_btn_bounds: Rc::new(Cell::new(Bounds::default())),
            analysis_verify_btn_bounds: Rc::new(Cell::new(Bounds::default())),
            inspector_tools_btn_bounds: Rc::new(Cell::new(Bounds::default())),
            thumb_card_width: ws.thumb_card_width.clamp(THUMB_WIDTH_MIN, THUMB_WIDTH_MAX),
            thumb_slider_bounds: Rc::new(Cell::new(Bounds::default())),
            thumb_slider_dragging: false,
            thumb_fill: ws.thumb_fill,
            show_format_badge: ws.show_format_badge,
            browser_always_show_subfolders: ws.browser_always_show_subfolders,
            show_filename: ws.show_filename,
            thumb_color_border: ws.thumb_color_border,
            thumb_compact_stars: ws.thumb_compact_stars,
            browser_proportional_rows: ws.browser_proportional_rows,
            technical_metadata_expanded: ws.technical_metadata_expanded,
            luminance_range_expanded: ws.luminance_range_expanded,
            last_selected_photo_path: ws.last_selected_photo_path.clone(),
            process_variables_before_upload: ws.process_variables_before_upload,
            sidebar_highlighted_dir: None,
            sidebar_expanded_dirs: HashSet::new(),
            sidebar_children_cache: HashMap::new(),
            code_replacements: crate::templates::load_code_replacements(),
            hold_mute_edits: false,
            hold_show_original_uncropped: false,
            gps_coord_format: 0,
            show_gps_format_menu: false,
            analysis_nearest_neighbor: true,
            grid_width: Rc::new(Cell::new(820.0)),
            loupe_viewport_size: Rc::new(Cell::new((960.0, 640.0))),
            favorites: load_favorites(),
            subfolders: Vec::new(),
            locations: list_system_locations(),
            filter_colors: HashSet::new(),
            filter_min_rating: 0,
            star_filter_mode: StarFilterMode::AtLeast,
            filter_face_cluster: None,
            filter_person_shown: PersonShownFilter::Any,
            filter_required_meta: RequiredMetadataFilter::Any,
            filter_missing_fields: HashSet::new(),
            quick_filter: QuickFilter::All,
            sort_field: SortField::from_key(&ws.sort_field),
            sort_ascending: ws.sort_ascending,
            search_input: TextFieldBuffer::single_line(""),
            color_filter_bounds: Rc::new(Cell::new(Bounds::default())),
            color_filter_drag: None,
            star_filter_bounds: Rc::new(Cell::new(Bounds::default())),
            star_filter_drag: None,
            current_dir: None,
            active_folder_mission_context: None,
            active_folder_mission_owner: None,
            show_folder_people_editor: false,
            folder_quick_add_person_buf: TextFieldBuffer::single_line(""),
            folder_quick_people_undo: None,
            folder_expanded_categories: HashSet::new(),
            panes,
            context_key_layers: compare_keys::builtin_context_key_layers(),
            compare_delete_prompt_open: false,
            key_unhandled: false,
            quit_prompt_open: false,
            photos: Vec::new(),
            paired_raw_indices: HashSet::new(),
            paired_jpeg_indices: HashSet::new(),
            selected_indices: BTreeSet::new(),
            primary_index: None,
            compare_select_index: None,
            compare_candidate_index: None,
            compare_sub_mode: CompareSubMode::SelectCandidate,
            compare_layout: CompareLayout::SideBySide,
            compare_wipe_x: 0.5,
            compare_wipe_dragging: false,
            compare_wipe_bounds: Rc::new(Cell::new(Bounds::default())),
            compare_sync_pan: true,
            compare_align_offset: (0.0, 0.0),
            compare_cand_pan_x: 0.0,
            compare_cand_pan_y: 0.0,
            pan_drag_is_candidate: false,
            compare_burst_indices: Vec::new(),
            compare_eliminated_stack: Vec::new(),
            compare_version_photo: None,
            compare_version_previews: HashMap::new(),
            compare_version_gen: 0,
            browser_undo_stack: Vec::new(),
            browser_redo_stack: Vec::new(),
            folder_trash_items: Vec::new(),
            confirm_empty_trash: false,
            thumbnails: HashMap::new(),
            failed_thumbnails: HashSet::new(),
            preview_cache: HashMap::new(),
            preview_order: Vec::new(),
            preview_inflight: HashSet::new(),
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
            expand_struct_loc_created: false,
            expand_loc_shown: false,
            show_inspector_editorial_extra: ws.show_inspector_editorial_extra,
            show_inspector_contact: ws.show_inspector_contact,
            show_inspector_loc_created: ws.show_inspector_loc_created,
            show_inspector_loc_shown: ws.show_inspector_loc_shown,
            structured_person_shown_categories_as_keywords:
                self::structured_lists::categories_as_keywords_setting(
                    ws.structured_person_shown_categories_as_keywords,
                ),
            metadata_field_order: MetadataFieldId::normalized_order(&ws.metadata_field_order),
            metadata_field_requirements: ws.metadata_field_requirements.clone(),
            headline_min_len: ws.headline_min_len,
            description_min_len: ws.description_min_len,
            metadata_minimum_lengths: ws.metadata_minimum_lengths.clone(),
            approved_keywords_mode: self::structured_lists::approved_keywords_mode_setting(
                ws.approved_keywords_mode,
            ),
            approved_keywords,
            custom_vars: load_custom_variables(),
            default_creator: ws.default_creator.clone(),
            default_copyright: ws.default_copyright.clone(),
            default_credit: ws.default_credit.clone(),
            default_source: ws.default_source.clone(),
            default_rights_usage_terms: ws.default_rights_usage_terms.clone(),
            default_caption_writer: ws.default_caption_writer.clone(),
            default_digital_source_type: ws.default_digital_source_type,
            new_var_key: TextFieldBuffer::single_line(""),
            new_var_value: TextFieldBuffer::single_line(""),
            templates: load_templates(),
            new_template_name: TextFieldBuffer::single_line(""),
            editing_template_index: None,
            keyword_tree: legacy_keyword_tree,
            structured_keyword_lists,
            structured_person_shown,
            structured_lists,
            active_keyword_list_idx: 0,
            include_parent_keyword: ws.include_parent_keywords,
            include_keyword_synonyms: ws.include_keyword_synonyms,
            keywords_show_media_topics: false,
            keyword_filter_buf: TextFieldBuffer::single_line(""),
            new_kw_cat: TextFieldBuffer::single_line(""),
            new_kw_tag: TextFieldBuffer::single_line(""),
            rename_editor: rename_editor::RenameEditorState::new(),
            deadline_profiles_sheet: Default::default(),
            cached_rename_plan: Vec::new(),
            rename_plan_dirty: true,
            export_filename_buf: TextFieldBuffer::single_line(
                export_preset.filename_pattern.clone(),
            ),
            export_custom_subfolder_buf: TextFieldBuffer::single_line(
                export_preset.custom_subfolder_name.clone(),
            ),
            export_watermark_buf: TextFieldBuffer::single_line(
                export_preset.watermark_text.clone(),
            ),
            export_preset_name_buf: TextFieldBuffer::single_line(""),
            export_presets,
            export_preset,
            export_preview_ref_img: None,
            export_preview_enc_img: None,
            export_preview_bytes: None,
            export_preview_dims: None,
            export_preview_busy: false,
            backup_discovery: None,
            backup_running: false,
            backup_cancel: Arc::new(AtomicBool::new(false)),
            backup_progress: (0, 0),
            ingest_subfolder_buf: TextFieldBuffer::single_line(
                ingest_config.subfolder_pattern.clone(),
            ),
            ingest_rename_buf: TextFieldBuffer::single_line(ingest_config.rename_pattern.clone()),
            ingest_start_seq_buf: TextFieldBuffer::single_line(
                ingest_config.start_sequence.to_string(),
            ),
            ingest_config,
            ingest_sources: Vec::new(),
            ingest_sample_meta: None,
            ingest_mission_id: None,
            ingest_pre_mission_subfolder: None,
            ingest_capture_dates: Vec::new(),
            is_ingesting: false,
            ingest_cancel: Arc::new(AtomicBool::new(false)),
            upload_dest_name_buf: TextFieldBuffer::single_line(active_upload.name.clone()),
            upload_target_buf: TextFieldBuffer::single_line(active_upload.target.clone()),
            upload_username_buf: TextFieldBuffer::single_line(active_upload.username.clone()),
            upload_password_buf: TextFieldBuffer::single_line(active_upload.password.clone()),
            show_upload_password: false,
            is_testing_upload: false,
            upload_test_result: None,
            upload_destinations,
            deadline_profiles,
            active_deadline_profile_idx,
            deadline: Default::default(),
            delivery_receipts,
            upload_dest_index: 0,
            uploaded_tracker: UploadedTracker::default(),
            is_uploading: false,
            upload_cancel: Arc::new(AtomicBool::new(false)),
            meta_tools_tab: 0,
            meta_find_buf: TextFieldBuffer::single_line(""),
            meta_replace_buf: TextFieldBuffer::single_line(""),
            meta_find_case_sensitive: false,
            meta_find_whole_word: false,
            meta_find_use_regex: false,
            meta_find_all_visible: false,
            meta_find_fields: FindReplaceFields::all(),
            meta_tools_preview_key: None,
            meta_tools_preview_cached: Ok((0, 0, Vec::new())),
            shift_days_buf: TextFieldBuffer::single_line("0"),
            shift_hours_buf: TextFieldBuffer::single_line("0"),
            shift_minutes_buf: TextFieldBuffer::single_line("0"),
            shift_seconds_buf: TextFieldBuffer::single_line("0"),
            fingerprints: HashMap::new(),
            similarity_ref: None,
            similarity_scores: HashMap::new(),
            is_analyzing_similarity: false,
            similarity_done: 0,
            similarity_total: 0,
            similarity_gen: 0,
            face_db: FaceDatabase::new(),
            known_people,
            face_similarity_threshold: ws.face_similarity_threshold.clamp(0.18, 0.96),
            auto_match_known_people: ws.auto_match_known_people,
            face_tiled_detection: crate::swift_defaults::shared()
                .bool(crate::faces::FACE_TILED_DETECTION_KEY)
                .unwrap_or(ws.face_tiled_detection),
            face_model_download: FaceModelDownloadState::new(
                NeuralFaceStatus::probe(),
                ws.face_models_user_removed,
            ),
            face_model_download_status: None,
            face_model_download_cancel: Arc::new(AtomicBool::new(false)),
            is_downloading_ai_mask_models: false,
            ai_mask_model_download_status: None,
            ai_mask_model_download_cancel: Arc::new(AtomicBool::new(false)),
            ai_mask_downloads: Default::default(),
            hovered_layer_card: None,
            layer_strip_scroll: ScrollHandle::new(),
            face_avatars: HashMap::new(),
            face_detection_avatars: HashMap::new(),
            face_rename_buf: TextFieldBuffer::single_line(""),
            is_scanning_faces: false,
            face_scan_dir: None,
            face_scan_cancel: Arc::new(AtomicBool::new(false)),
            face_scan_tally: Default::default(),
            face_scan_review: Default::default(),
            face_scan_done: 0,
            face_scan_total: 0,
            face_scan_failed: 0,
            manual_face_draw_mode: false,
            manual_face_drag_start: None,
            manual_face_drag_curr: None,
            merge_source_cluster: None,
            expanded_face_cluster: None,
            expanded_face_filter: FaceGroupFilter::All,
            expanded_face_search: TextFieldBuffer::single_line(""),
            face_min_quality: crate::faces::stored_min_face_quality(),
            selected_face_detections: HashSet::new(),
            selected_face_groups: HashSet::new(),
            face_move_picker_open: false,
            faces_core: Default::default(),
            face_ws: Default::default(),
            team_store,
            sports: sports::SportsState::default(),
            teams_names: teams_names::TeamsNamesState::new(),
            selected_team_id,
            team_bulk_import_buf: TextFieldBuffer::multi_line(""),
            team_show_bulk_import: false,
            scope_mode: ScopeMode::Waveform,
            scope_scale: ScopeScale::Sdr,
            scope_image: None,
            develop_expanded_scopes,
            develop_scope_order,
            develop_controls: DevelopControlsLayout::from_stored(
                &ws.develop_section_order,
                &ws.hidden_develop_sliders,
            ),
            develop_multi_scope_images: HashMap::new(),
            hdr_stats: HdrStats::default(),
            hdr_visualize_headroom: false,
            mission_store,
            planning_displayed_year: chrono::Datelike::year(&today),
            planning_displayed_month: chrono::Datelike::month(&today),
            planning_window_start: today,
            planning_visible_days,
            planning_selected_mission_id: initial_mission_id,
            planning_snap_interval: PlanningSnapInterval::FifteenMinutes,
            planning_hours_mode: PlanningTimelineHoursMode::Daytime,
            mission_title_buf: TextFieldBuffer::single_line(""),
            mission_headline_buf: TextFieldBuffer::single_line(""),
            mission_desc_buf: TextFieldBuffer::multi_line(""),
            mission_city_buf: TextFieldBuffer::single_line(""),
            mission_state_buf: TextFieldBuffer::single_line(""),
            mission_country_buf: TextFieldBuffer::single_line(""),
            mission_country_code_buf: TextFieldBuffer::single_line(""),
            mission_venue_buf: TextFieldBuffer::single_line(""),
            mission_event_buf: TextFieldBuffer::single_line(""),
            mission_job_id_buf: TextFieldBuffer::single_line(""),
            mission_creator_buf: TextFieldBuffer::single_line(""),
            mission_credit_buf: TextFieldBuffer::single_line(""),
            mission_copyright_buf: TextFieldBuffer::single_line(""),
            mission_instructions_buf: TextFieldBuffer::single_line(""),
            mission_gps_buf: TextFieldBuffer::single_line(""),
            mission_map_search_buf: TextFieldBuffer::single_line(""),
            mission_add_kw_buf: TextFieldBuffer::single_line(""),
            mission_add_person_buf: TextFieldBuffer::single_line(""),
            mission_contact_name_buf: TextFieldBuffer::single_line(""),
            mission_contact_role_buf: TextFieldBuffer::single_line(""),
            mission_contact_email_buf: TextFieldBuffer::single_line(""),
            mission_contact_phone_buf: TextFieldBuffer::single_line(""),
            planning_selected_contact_idx: 0,
            mission_notes_buf: TextFieldBuffer::multi_line(""),
            planning_show_more_iptc: false,
            planning_collapsed_categories: HashSet::new(),
            planning_expanded_categories: HashSet::new(),
            planning_people_undo: None,
            mission_match_popover: Default::default(),
            planning_show_import_people: false,
            planning_import_people_buf: TextFieldBuffer::multi_line(""),
            planning_import_people_cat_buf: TextFieldBuffer::single_line(""),
            planning_calendar_menu_day: None,
            planning_max_tracks_height: None,
            planning_deleted_undo: Vec::new(),
            planning_confirm_delete_id: None,
            planning_clip_drag: None,
            planning_create_drag: None,
            planning_seam_drag: None,
            planning_track_bounds: Rc::new(Cell::new(Bounds::default())),
            review_copy_prev_fill_only: false,
            map_tiles: HashMap::new(),
            map_tile_order: VecDeque::new(),
            map_tiles_inflight: HashSet::new(),
            map_style: MapTileStyle::Dark,
            geocode_cache: load_geocode_cache(),
            geocode_inflight: HashSet::new(),
            geocode_last_error: None,
            map_drag: None,
            show_inspector_gps_map: true,
            inspector_map_center: (DEFAULT_MAP_LAT, DEFAULT_MAP_LON),
            inspector_map_zoom: 13,
            inspector_map_bounds: Rc::new(Cell::new(Bounds::default())),
            gps_map_search_buf: TextFieldBuffer::single_line(""),
            planning_map_open: true,
            planning_map_center: (DEFAULT_MAP_LAT, DEFAULT_MAP_LON),
            planning_map_zoom: 12,
            planning_map_bounds: Rc::new(Cell::new(Bounds::default())),
            analysis_map_center: (DEFAULT_MAP_LAT, DEFAULT_MAP_LON),
            analysis_map_zoom: 14,
            analysis_map_split: true,
            analysis_map_show_folder_pins: true,
            analysis_map_bounds: Rc::new(Cell::new(Bounds::default())),
            analysis_map_hover_coord: None,
            analysis_probed_coord: None,
            analysis_sha256_cache: HashMap::new(),
            analysis_sha256_inflight: HashSet::new(),
            deliver_scope: DeliverSelectionScope::Selected,
            analysis_mode: AnalysisWorkspaceMode::PixelAnalysis,
            analysis_channel: AnalysisPixelChannel::Rgb,
            analysis_view_mode: AnalysisPixelViewMode::Normal,
            analysis_compare: false,
            analysis_loupe: false,
            analysis_sweep_center: 128,
            analysis_inspector_tab: AnalysisInspectorTab::Evidence,
            analysis_scope_mode: ScopeMode::Waveform,
            analysis_expanded_scopes,
            analysis_scope_order,
            analysis_multi_scope_images: HashMap::new(),
            analysis_selection_waveform: None,
            analysis_selection_vectorscope: None,
            analysis_selection_pixel_dims: None,
            analysis_scope_full_bgra: None,
            analysis_scope_selection_bgra: None,
            analysis_region: None,
            analysis_region_drag_start: None,
            analysis_viewport_bounds: Rc::new(Cell::new(Bounds::default())),
            analysis_hover_sample: None,
            analysis_rendered_image: None,
            analysis_rendered_key: None,
            analysis_scope_image: None,
            analysis_notes,
            analysis_note_buf: TextFieldBuffer::single_line(""),
            analysis_annotations,
            analysis_ann_tool: AnalysisAnnotationTool::Select,
            analysis_ann_drag_start: None,
            analysis_ann_drag_curr: None,
            analysis_selected_ann_ids: BTreeSet::new(),
            analysis_dragging_arrow_mid_id: None,
            analysis_polygon_draft: Vec::new(),
            analysis_map_show_solar_rays: true,
            analysis_closeup_cols: 2,
            analysis_compare_enabled: false,
            analysis_compare_index: None,
            analysis_dual_loupe_enabled: false,
            analysis_dual_loupe_norm: [0.5, 0.5],
            analysis_show_developed: false,
            edr_host: MacEdrPhotoHost::attach(window).map(Rc::new),
            hdr_preview_cache: HashMap::new(),
            rendered_hdr_linear: None,
            edit_load_gen: 0,
            editing_path: None,
            working: None,
            working_proxy_interactive: None,
            edit_base_cache: None,
            preview_geom_cache: None,
            preview_render_in_flight: false,
            preview_render_pending: false,
            last_develop_scope_update: None,
            deferred_develop_scope: None,
            is_developing_raw: false,
            rendered_preview: None,
            auto_draft_queue: Arc::new(Mutex::new(VecDeque::new())),
            is_running_auto_draft: false,
            auto_draft_cancel: Arc::new(AtomicBool::new(false)),
            auto_draft_done: 0,
            auto_draft_total: 0,
            auto_draft_unsure: HashSet::new(),
            last_edit_ms: 0.0,
            show_before: false,
            show_before_split: false,
            before_split_x: 0.5,
            show_clipping_overlay: false,
            gamut_proof_target: GamutProofTarget::Off,
            gamut_oob_pct: 0.0,
            wb_eyedropper_active: false,
            speed_edit_pinned: false,
            speed_edit_param: SliderParam::Exposure,
            speed_edit_held_key: None,
            speed_edit_hold_adjusted: false,
            speed_edit_drag: None,
            active_curve_channel: CurveChannel::Rgb,
            active_hsl_channel: 0,
            show_hsl_panel: false,
            show_film_panel: false,
            show_watermarks_panel: false,
            selected_wm_layer_id: None,
            wm_layer_text_buf: TextFieldBuffer::single_line(""),
            show_split_tone_panel: false,
            show_versions_panel: false,
            new_version_name_buf: TextFieldBuffer::single_line(""),
            develop_muted_sections: HashSet::new(),
            develop_templates,
            show_develop_templates_panel: false,
            new_develop_template_name_buf: TextFieldBuffer::single_line(""),
            develop_template_include_crop: false,
            selective_edit_mask: SelectiveEditMask::default(),
            show_selective_paste_panel: false,
            crop_drag_kind: None,
            crop_drag_start: None,
            slider_numeric_buf: TextFieldBuffer::single_line(""),
            slider_numeric_param: None,
            selected_layer_id: None,
            show_crop_panel: false,
            show_mask_overlay: false,
            mask_overlay_style: MaskOverlayStyle::RubyRed,
            brush_painting: false,
            brush_erase: false,
            brush_size: 20.0,
            brush_hardness: 50.0,
            brush_flow: 100.0,
            layer_canvas_dragging: false,
            layer_drag_start: None,
            ai_mask_busy: false,
            ai_mask_request_seq: 0,
            ai_mask_point_subtract_mode: false,
            ai_box_drag_start: None,
            ai_box_drag_start_px: None,
            ai_box_drag_curr: None,
            edit_cursor_local: None,
            edit_viewport_bounds: Rc::new(Cell::new(Bounds::default())),
            slider_bounds,
            active_drag: None,
            tone_curve_bounds: Rc::new(Cell::new(Bounds::default())),
            tone_curve_drag: None,
            context_menu: None,
            structure: Default::default(),
            show_sidebar_activity: false,
            activity_text: "Idle".to_string(),
            activity_log: VecDeque::new(),
            status_message:
                tr!("Open a folder of RAW/JPEG/JXL photos or click Demo to explore IPTC/XMP, variables & faces.")
                    .to_string(),
        };

        app.sync_mission_editor_buffers();

        // Before this run writes folder history (SwiftUI's sign of an earlier installation).
        app.decide_whats_new_at_launch();
        app.start_clean_feed_monitor(window, cx);
        if let Some(dir) = startup_dir {
            app.open_folder_in_new_tab_or_focus(dir, window, cx);
        }
        app.refresh_visible_pane_listings(window, cx);
        app.schedule_face_model_auto_download(window, cx);
        app.start_structured_list_watcher(cx);
        app.start_mission_plans_watcher(cx);
        app.start_deadline_watcher(cx);
        app.start_template_watcher(cx);

        // Default startup to Organize (PR #155 `ac4a76ca`): never drop into Develop/Deliver/Analysis
        // unexpectedly on cold launch; safely pre-select the last edited/reviewed photo in Organize.
        let _ = saved_primary_tab;
        crate::perf_log::mark("app_new_end", "");
        perf_probe::start(&mut app, window, cx);

        app
    }

    fn log_activity(&mut self, msg: impl Into<String>, is_error: bool) {
        self.log_activity_with_folders(msg, is_error, Vec::new());
    }

    fn log_activity_with_folders(
        &mut self,
        msg: impl Into<String>,
        is_error: bool,
        imported_folders: Vec<PathBuf>,
    ) {
        let message = msg.into();
        if message.trim().is_empty() {
            return;
        }
        let time = crate::locale_format::format_time(chrono::Local::now(), crate::locale_format::TimeStyle::Standard);
        self.activity_log.push_front(ActivityLogEntry {
            time,
            message,
            is_error,
            imported_folders,
        });
        while self.activity_log.len() > 40 {
            self.activity_log.pop_back();
        }
    }

    pub(super) fn recent_imported_folders(&self) -> Vec<PathBuf> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for entry in &self.activity_log {
            for folder in &entry.imported_folders {
                if folder.is_dir() && seen.insert(folder.clone()) {
                    out.push(folder.clone());
                    if out.len() >= 8 {
                        return out;
                    }
                }
            }
        }
        out
    }

    pub(crate) fn export_workspace_settings(&self) -> WorkspaceSettings {
        WorkspaceSettings {
            last_dir: self.current_dir.clone(),
            thumb_card_width: self.thumb_card_width,
            thumb_fill: self.thumb_fill,
            show_filename: self.show_filename,
            show_format_badge: self.show_format_badge,
            browser_always_show_subfolders: self.browser_always_show_subfolders,
            thumb_color_border: self.thumb_color_border,
            thumb_compact_stars: self.thumb_compact_stars,
            browser_proportional_rows: self.browser_proportional_rows,
            technical_metadata_expanded: self.technical_metadata_expanded,
            luminance_range_expanded: self.luminance_range_expanded,
            last_selected_photo_path: self
                .primary_index
                .and_then(|i| self.photos.get(i))
                .map(|p| p.path.clone())
                .or_else(|| self.last_selected_photo_path.clone()),
            process_variables_on_import: self.ingest_config.process_variables_on_import,
            process_variables_before_upload: self.process_variables_before_upload,
            show_sidebar: self.show_sidebar,
            show_inspector: self.show_inspector,
            show_face_bar: self.show_face_bar,
            show_sidebar_scopes: self.show_sidebar_scopes,
            auto_advance: self.auto_advance,
            pair_raw_jpeg: self.pair_raw_jpeg,
            auto_save_metadata: self.auto_save_metadata,
            sort_field: self.sort_field.as_key().to_string(),
            sort_ascending: self.sort_ascending,
            reopen_last_folder: self.reopen_last_folder,
            include_parent_keywords: self.include_parent_keyword,
            include_keyword_synonyms: self.include_keyword_synonyms,
            face_similarity_threshold: self.face_similarity_threshold,
            auto_match_known_people: self.auto_match_known_people,
            show_face_boxes_in_loupe: self.show_face_boxes,
            face_tiled_detection: self.face_tiled_detection,
            face_models_user_removed: self.face_model_download.user_removed,
            default_creator: self.default_creator.clone(),
            default_copyright: self.default_copyright.clone(),
            default_credit: self.default_credit.clone(),
            default_source: self.default_source.clone(),
            default_rights_usage_terms: self.default_rights_usage_terms.clone(),
            default_caption_writer: self.default_caption_writer.clone(),
            default_digital_source_type: self.default_digital_source_type,
            open_tabs: self.panes.flattened_tabs().0,
            active_tab_index: self.panes.flattened_tabs().1,
            browser_pane_session: self.browser_pane_session_json(),
            show_inspector_editorial_extra: self.show_inspector_editorial_extra,
            show_inspector_contact: self.show_inspector_contact,
            show_inspector_loc_created: self.show_inspector_loc_created,
            show_inspector_loc_shown: self.show_inspector_loc_shown,
            develop_expanded_scopes: ScopeMode::encode_develop_expanded(&self.develop_expanded_scopes),
            develop_scope_order: ScopeMode::encode_develop_order(&self.develop_scope_order),
            develop_section_order: self.develop_controls.stored_order(),
            hidden_develop_sliders: self.develop_controls.stored_hidden(),
            analysis_expanded_scopes: ScopeMode::encode_develop_expanded(&self.analysis_expanded_scopes),
            analysis_scope_order: ScopeMode::encode_develop_order(&self.analysis_scope_order),
            last_primary_workspace_tab: self
                .mode
                .primary_workspace_tab()
                .map(|t| t.label().to_string())
                .unwrap_or_else(|| "Organize".to_string()),
            planning_visible_days: normalize_planning_visible_days(self.planning_visible_days),
            structured_person_shown_categories_as_keywords: self
                .structured_person_shown_categories_as_keywords,
            metadata_field_order: self.metadata_field_order.clone(),
            metadata_field_requirements: self.metadata_field_requirements.clone(),
            headline_min_len: self.headline_min_len,
            description_min_len: self.description_min_len,
            metadata_minimum_lengths: self.metadata_minimum_lengths.clone(),
            approved_keywords_mode: self.approved_keywords_mode,
            approved_keywords: self.approved_keywords.clone(),
            default_raw_decode_profile: self.default_raw_decode_profile,
            whats_new_seen_version: self.whats_new_seen_version.clone(),
            whisper_ffmpeg_path: self.whisper_ffmpeg_path.clone(),
            whisper_model_path: self.whisper_model_path.clone(),
            whisper_language: self.whisper_language.clone(),
            whisper_auto_associate_wav: self.whisper_auto_associate_wav,
            user_initials: self.user_initials.clone(),
        }
    }

    pub(crate) fn save_workspace_settings(&self) {
        save_workspace_settings(&self.export_workspace_settings());
    }

    /// Open (or focus & switch tab in) the native macOS-style Settings window.
    pub(crate) fn open_settings_window(&mut self, tab: SettingsTab, cx: &mut Context<Self>) {
        // The shortcut editor is its own window, as in SwiftUI.
        if tab == SettingsTab::Shortcuts {
            return self.open_keyboard_shortcuts_window(cx);
        }
        self.open_settings_window_inner(tab, None, None, cx);
    }

    pub(crate) fn open_settings_metadata_fields(&mut self, cx: &mut Context<Self>) {
        self.open_settings_window_inner(
            SettingsTab::Metadata,
            None,
            Some(MetadataSettingsSubtab::Fields),
            cx,
        );
    }

    pub(crate) fn open_settings_variables(&mut self, cx: &mut Context<Self>) {
        self.open_settings_window_inner(
            SettingsTab::Metadata,
            None,
            Some(MetadataSettingsSubtab::Variables),
            cx,
        );
    }

    /// Settings → Develop → Masking Models (AI mask model downloads), e.g. from the Develop
    /// workspace's AI mask card.
    pub(crate) fn open_settings_masking_models(&mut self, cx: &mut Context<Self>) {
        self.open_settings_window_with(
            SettingsTab::Develop,
            None,
            None,
            Some(DevelopSettingsSubtab::MaskingModels),
            cx,
        );
    }

    pub(crate) fn open_template_editor_at(&mut self, tpl_idx: usize, cx: &mut Context<Self>) {
        self.open_settings_window_inner(SettingsTab::Templates, Some(tpl_idx), None, cx);
    }

    fn open_settings_window_inner(
        &mut self,
        tab: SettingsTab,
        template_idx: Option<usize>,
        metadata_subtab: Option<MetadataSettingsSubtab>,
        cx: &mut Context<Self>,
    ) {
        self.open_settings_window_with(tab, template_idx, metadata_subtab, None, cx);
    }

    fn open_settings_window_with(
        &mut self,
        tab: SettingsTab,
        template_idx: Option<usize>,
        metadata_subtab: Option<MetadataSettingsSubtab>,
        develop_subtab: Option<DevelopSettingsSubtab>,
        cx: &mut Context<Self>,
    ) {
        // Pick up SwiftUI preference changes (and the sync-shadow state Settings shows).
        crate::swift_defaults::shared().refresh();
        if self.settings_window.is_none() {
            self.variable_list_separators = load_variable_list_separators();
            self.variable_affix_rules = load_variable_affix_rules();
        }
        if let Some(handle) = self.settings_window {
            let ok = handle
                .update(cx, |win_view, window, cx| {
                    if let Some(idx) = template_idx {
                        win_view.open_template_at(idx, cx);
                    } else if let Some(sub) = develop_subtab {
                        win_view.select_develop_subtab(sub, cx);
                    } else if let Some(sub) = metadata_subtab {
                        win_view.select_metadata_subtab(sub, cx);
                    } else {
                        win_view.select_tab(tab, cx);
                    }
                    window.activate_window();
                })
                .is_ok();
            if ok {
                return;
            }
            self.settings_window = None;
        }

        let app_entity = cx.entity();
        // Wide enough for the Template Editor live preview column (PR #168).
        let bounds = Bounds::centered(None, size(px(1200.0), px(700.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some(tr!("Settings — Aagedal Photo Agent").into()),
                appears_transparent: true,
                traffic_light_position: Some(point(px(14.0), px(14.0))),
            }),
            app_owns_titlebar_drag: true,
            ..Default::default()
        };
        let open_task = cx.open_window(options, move |window, cx| {
            window.set_window_title(tr!("Settings — Aagedal Photo Agent"));
            cx.new(|cx| {
                SettingsWindow::new(app_entity, tab, template_idx, metadata_subtab, window, cx)
                    .with_develop_subtab(develop_subtab)
            })
        });
        cx.spawn(async move |this, cx| {
            if let Ok(handle) = open_task.await {
                let _ = this.update(cx, |app, cx| {
                    app.settings_window = Some(handle);
                    if let Some(sub) = app.pending_settings_keywords_subtab.take() {
                        let _ = handle.update(cx, |win_view, _, cx| {
                            win_view.select_keywords_subtab(sub, cx);
                        });
                    }
                });
            }
        })
        .detach();
    }

    pub(crate) fn active_photo_metadata_snapshot(&self) -> PhotoMetadata {
        if let Some(idx) = self.primary_index
            && let Some(entry) = self.photos.get(idx)
            && let Some(meta) = self.metadata_map.get(&entry.path)
        {
            return meta.clone();
        }
        self.form.to_snapshot_metadata()
    }

    pub(crate) fn stamp_metadata_defaults_to_selection(&mut self, cx: &mut Context<Self>) -> usize {
        let targets: Vec<usize> = if self.selected_indices.is_empty() {
            self.primary_index.into_iter().collect()
        } else {
            self.selected_indices_in_display_order()
        };
        let mut stamped = 0usize;
        for (seq, idx) in targets.into_iter().enumerate() {
            let Some(entry) = self.photos.get(idx) else {
                continue;
            };
            let path = entry.path.clone();
            let tech = self.technical_map.get(&path).cloned().unwrap_or_default();
            let meta = self.metadata_map.entry(path.clone()).or_default();
            let snap = meta.clone();
            let vctx = VariableContext {
                photo_path: &path,
                metadata: &snap,
                technical: &tech,
                custom_vars: &self.custom_vars,
                sequence_index: seq + 1,
            };
            let mut changed = false;
            if meta.creators.is_empty() && !self.default_creator.trim().is_empty() {
                meta.creators = self
                    .default_creator
                    .split(',')
                    .map(|s| resolve_variables(s.trim(), &vctx))
                    .filter(|s| !s.is_empty())
                    .collect();
                changed = true;
            }
            if meta.copyright.trim().is_empty() && !self.default_copyright.trim().is_empty() {
                meta.copyright = resolve_variables(&self.default_copyright, &vctx);
                changed = true;
            }
            if meta.credit.trim().is_empty() && !self.default_credit.trim().is_empty() {
                meta.credit = resolve_variables(&self.default_credit, &vctx);
                changed = true;
            }
            if meta.source.trim().is_empty() && !self.default_source.trim().is_empty() {
                meta.source = resolve_variables(&self.default_source, &vctx);
                changed = true;
            }
            if meta.rights_usage_terms.trim().is_empty()
                && !self.default_rights_usage_terms.trim().is_empty()
            {
                meta.rights_usage_terms =
                    resolve_variables(&self.default_rights_usage_terms, &vctx);
                changed = true;
            }
            if meta.caption_writer.trim().is_empty()
                && !self.default_caption_writer.trim().is_empty()
            {
                meta.caption_writer = resolve_variables(&self.default_caption_writer, &vctx);
                changed = true;
            }
            if meta.digital_source_type == DigitalSourceType::None
                && self.default_digital_source_type != DigitalSourceType::None
            {
                meta.digital_source_type = self.default_digital_source_type;
                changed = true;
            }
            if changed {
                meta.has_saved_metadata = meta.has_descriptive_content();
                let meta_clone = meta.clone();
                let ed = self.edits.get(&path).cloned();
                self.enqueue_metadata_write(path, meta_clone, ed);
                stamped += 1;
            }
        }
        self.sync_form_from_selection();
        self.status_message = tr!("Stamped default metadata onto %lld photo(s)", stamped);
        cx.notify();
        stamped
    }

    pub(crate) fn current_dir_snapshot(&self) -> Option<PathBuf> {
        self.current_dir.clone()
    }

    pub(crate) fn finalize_lightroom_import(
        &mut self,
        catalog: &crate::lightroom::LightroomCatalog,
        opts: &crate::lightroom::LightroomImportOptions,
        report: &mut crate::lightroom::LightroomApplyReport,
        cx: &mut Context<Self>,
    ) {
        // 1. Import hierarchical keyword tree into Structured Keywords
        if opts.import_keywords_tree
            && let Some(kw_list) = crate::lightroom::build_structured_keyword_list(catalog)
        {
            let count = kw_list.count_nodes();
            let saved = self.update_keyword_lists(|lists| {
                if let Some(existing) = lists
                    .iter_mut()
                    .find(|l| l.name.eq_ignore_ascii_case(&kw_list.name))
                {
                    existing.nodes = kw_list.nodes;
                } else {
                    lists.push(kw_list);
                }
            });
            match saved {
                Ok(()) => report.keyword_nodes_imported = count,
                Err(err) => report
                    .errors
                    .push(err.message(crate::l10n::tr(self::structured_lists::KEYWORD_LISTS_TITLE))),
            }
        }

        // 2. Add existing catalog root folders to sidebar Favorites
        if opts.add_roots_to_favorites {
            let mut added = 0usize;
            for root in &catalog.roots {
                if !root.exists_on_disk {
                    continue;
                }
                let already = self.favorites.iter().any(|f| f == &root.path);
                if !already {
                    self.favorites.push(root.path.clone());
                    added += 1;
                }
            }
            if added > 0 {
                save_favorites(&self.favorites);
            }
            report.favorites_added = added;
        }

        // 3. Reload metadata & edits in memory for any updated photos in the currently open folder
        if !report.updated_paths.is_empty() {
            let updated_set: HashSet<&PathBuf> = report.updated_paths.iter().collect();
            let matching_in_open: Vec<PathBuf> = self
                .photos
                .iter()
                .filter(|p| updated_set.contains(&p.path))
                .map(|p| p.path.clone())
                .collect();
            for path in matching_in_open {
                let bundle = read_metadata(&path);
                self.metadata_map.insert(path.clone(), bundle.metadata);
                if let Some(ed) = bundle.edits {
                    self.edits.insert(path.clone(), ed);
                }
                let rev = sidecar_xmp_revision(&path);
                if let Ok(mut map) = self.xmp_baselines.lock() {
                    map.insert(path, rev);
                }
            }
            self.sync_form_from_selection();
        }

        self.status_message = tr!("Lightroom import (%@): %lld photo(s) updated, %lld keyword terms, %lld favorite(s) added", catalog.catalog_name, report.photos_updated, report.keyword_nodes_imported, report.favorites_added);
        self.log_activity(self.status_message.clone(), report.photos_failed > 0);
        cx.notify();
    }

    pub(crate) fn apply_structured_metadata_batch(
        &mut self,
        batch: &StructuredMetadataBatch,
        preview: &StructuredImportPreview,
        mode: MetadataImportMergeMode,
        cx: &mut Context<Self>,
    ) -> usize {
        let mut updated = 0usize;
        for m in &preview.matched {
            let Some(row) = batch.rows.get(m.row_index) else {
                continue;
            };
            let Some(entry) = self.photos.get(m.photo_index) else {
                continue;
            };
            let path = entry.path.clone();
            let meta = self.metadata_map.entry(path.clone()).or_default();
            if row.apply_to(meta, mode) > 0 {
                let meta_clone = meta.clone();
                let ed = self.edits.get(&path).cloned();
                self.enqueue_metadata_write(path, meta_clone, ed);
                updated += 1;
            }
        }
        self.sync_form_from_selection();
        self.status_message = tr!("Structured metadata import: updated %lld photo(s) from %@", updated, batch.source_name);
        self.log_activity(self.status_message.clone(), false);
        cx.notify();
        updated
    }

    pub(crate) fn build_app_backup_bundle(&self) -> AppBackupBundle {
        AppBackupBundle {
            version: 1,
            exported_at: chrono::Local::now().to_rfc3339(),
            workspace_settings: self.export_workspace_settings(),
            templates: self.templates.clone(),
            custom_vars: self.custom_vars.clone(),
            structured_keyword_lists: self.structured_keyword_lists.clone(),
            team_store: self.team_store.clone(),
            known_people: self.known_people.clone(),
            export_presets: self.export_presets.clone(),
            favorites: self.favorites.clone(),
        }
    }

    pub(crate) fn restore_app_backup_bundle(
        &mut self,
        bundle: AppBackupBundle,
        cx: &mut Context<Self>,
    ) {
        if !bundle.templates.is_empty() {
            self.templates = bundle.templates;
            save_templates(&self.templates);
        }
        if !bundle.custom_vars.is_empty() {
            self.custom_vars = bundle.custom_vars;
            save_custom_variables(&self.custom_vars);
        }
        let mut list_save_error = None;
        if !bundle.structured_keyword_lists.is_empty() {
            let mut lists = bundle.structured_keyword_lists;
            crate::swift_lists::adopt_legacy_rust_keyword_lists(&mut lists);
            if let Err(err) = self.update_keyword_lists(|current| *current = lists) {
                list_save_error = Some(err.message(crate::l10n::tr(self::structured_lists::KEYWORD_LISTS_TITLE)));
            }
        }
        if !bundle.team_store.teams.is_empty() {
            self.team_store = bundle.team_store;
            save_team_store(&self.team_store);
        }
        if !bundle.known_people.people.is_empty() {
            // Merged into the shared library (SwiftUI's); restoring never removes anyone.
            self.known_people.import_people(bundle.known_people.people);
            self.save_known_people_logged();
        }
        if !bundle.export_presets.is_empty() {
            self.export_presets = bundle.export_presets;
            save_export_presets(&self.export_presets);
        }
        if !bundle.favorites.is_empty() {
            self.favorites = bundle.favorites;
            save_favorites(&self.favorites);
        }
        let ws = bundle.workspace_settings;
        self.default_creator = ws.default_creator;
        self.default_copyright = ws.default_copyright;
        self.default_credit = ws.default_credit;
        self.default_source = ws.default_source;
        self.default_rights_usage_terms = ws.default_rights_usage_terms;
        self.default_caption_writer = ws.default_caption_writer;
        self.default_digital_source_type = ws.default_digital_source_type;
        self.include_parent_keyword = ws.include_parent_keywords;
        self.include_keyword_synonyms = ws.include_keyword_synonyms;
        self.face_similarity_threshold = ws.face_similarity_threshold.clamp(0.18, 0.96);
        self.auto_match_known_people = ws.auto_match_known_people;
        self.face_tiled_detection = ws.face_tiled_detection;
        self.save_workspace_settings();
        self.status_message = match list_save_error {
            Some(err) => tr!("Restored backup, except Structured Keywords: %@", err),
            None => tr!("Restored complete Aagedal Photo Agent backup").to_string(),
        };
        self.log_activity(self.status_message.clone(), false);
        cx.notify();
    }

    pub(crate) fn recluster_unnamed_faces(&mut self, cx: &mut Context<Self>) -> usize {
        let created = self
            .face_db
            .recluster_unnamed(self.face_similarity_threshold);
        self.save_face_db_logged();
        self.selected_face_groups.clear();
        self.status_message = tr!("Re-clustered unnamed faces at %.0f%% threshold (%lld groups)", self.face_similarity_threshold * 100.0, created);
        cx.notify();
        created
    }

    fn apply_structured_entry_to_selection(
        &mut self,
        entry: &FlattenedKeywordEntry,
        cx: &mut Context<Self>,
    ) {
        let targets: Vec<usize> = if self.selected_indices.is_empty() {
            self.primary_index.into_iter().collect()
        } else {
            self.selected_indices_in_display_order()
        };
        if targets.is_empty() || entry.non_exportable {
            return;
        }
        let inc_parents = self.include_parent_keyword;
        let inc_syns = self.include_keyword_synonyms;
        // Strict approved lists check structured picks unless the bypass is on; removing a
        // keyword is always allowed.
        let policy = self.approved_keyword_policy();
        let adding = !targets.iter().any(|&i| {
            self.photos
                .get(i)
                .and_then(|p| self.metadata_map.get(&p.path))
                .is_some_and(|m| m.keywords.iter().any(|k| k.eq_ignore_ascii_case(&entry.name)))
        });
        if adding && !policy.allows(self.keyword_is_approved(&entry.name), true) {
            self.status_message = tr!("“%@” is not in the approved keywords list", entry.name);
            cx.notify();
            return;
        }
        let mut added_any = false;
        for idx in &targets {
            if let Some(photo) = self.photos.get(*idx) {
                let path = photo.path.clone();
                let meta = self.metadata_map.entry(path.clone()).or_default();
                if toggle_structured_entry(meta, entry, inc_parents, inc_syns) {
                    added_any = true;
                }
                let meta_clone = meta.clone();
                let ed = self.edits.get(&path).cloned();
                self.enqueue_metadata_write(path, meta_clone, ed);
            }
        }
        self.sync_form_from_selection();
        self.status_message = if added_any {
            tr!("Added keyword '%@' to %lld photo(s)", entry.name, targets.len())
        } else {
            tr!("Removed keyword '%@' from %lld photo(s)", entry.name, targets.len())
        };
        cx.notify();
    }

    /// Queue an asynchronous metadata/XMP write onto the dedicated coalescing background thread
    /// so rating (`0–5`), labeling (`6–9`), and metadata saves have ZERO UI-thread disk latency.
    fn enqueue_metadata_write(
        &self,
        path: PathBuf,
        metadata: PhotoMetadata,
        edits: Option<EditSettings>,
    ) {
        self.enqueue_metadata_write_with_origin(
            path,
            metadata,
            edits,
            ConflictOrigin::CaptionMetadata,
            false,
        );
    }

    fn enqueue_metadata_write_with_origin(
        &self,
        path: PathBuf,
        metadata: PhotoMetadata,
        edits: Option<EditSettings>,
        origin: ConflictOrigin,
        force_overwrite_baseline: bool,
    ) {
        self.enqueue_metadata_write_full(
            path,
            metadata,
            edits,
            origin,
            force_overwrite_baseline,
            false,
        );
    }

    fn enqueue_metadata_write_full(
        &self,
        path: PathBuf,
        metadata: PhotoMetadata,
        edits: Option<EditSettings>,
        origin: ConflictOrigin,
        force_overwrite_baseline: bool,
        force_embed_c2pa: bool,
    ) {
        let _ = self
            .meta_writer_tx
            .send(MetadataWriterMsg::Write(Box::new(MetadataWriteJob {
                path,
                metadata,
                edits,
                origin,
                force_overwrite_baseline,
                force_embed_c2pa,
            })));
    }

    pub(super) fn primary_photo_path(&self) -> Option<PathBuf> {
        self.primary_index
            .and_then(|i| self.photos.get(i))
            .map(|e| e.path.clone())
    }

    /// Record a clean metadata save confirmation (Photo Mechanic–style green checkmark that
    /// fades out cleanly after ~2.2 seconds, PR #161).
    pub(super) fn record_metadata_save_confirmation(
        &mut self,
        destination: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        self.metadata_save_confirm_count = self.metadata_save_confirm_count.wrapping_add(1);
        let confirm_gen = self.metadata_save_confirm_count;
        self.last_saved_destination = destination.into();
        self.metadata_save_confirm_until =
            Some(Instant::now() + std::time::Duration::from_millis(2200));
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(2250))
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.metadata_save_confirm_count == confirm_gen {
                    app.metadata_save_confirm_until = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Canonical person-name -> title map from Structured Person Shown (`@title`).
    pub(super) fn person_titles_map(&self) -> HashMap<String, String> {
        self.structured_person_shown.person_titles_map()
    }

    /// Load & reconcile tracked variable provenance for the primary photo from `.photo_metadata/`.
    pub(super) fn ensure_primary_provenance_loaded(&mut self) {
        let Some(path) = self.primary_photo_path() else {
            return;
        };
        if self.variable_provenance_map.contains_key(&path) {
            return;
        }
        if let Some(loaded) = load_photo_provenance(&path) {
            let meta = self.metadata_map.get(&path).cloned().unwrap_or_default();
            let (reconciled, modified) = loaded.reconciling(&meta);
            if !modified.is_empty() {
                save_photo_provenance(&path, Some(&reconciled));
            }
            if !reconciled.is_empty() {
                self.variable_provenance_map.insert(path, reconciled);
            }
        }
    }

    /// Update live provenance spans for a text field after an in-app edit (PR #162 & #165):
    /// shifts outside spans, detaches edited spans, and drops deleted bindings.
    pub(super) fn track_provenance_for_form_edit(
        &mut self,
        field_id: InputFieldId,
        old_text: &str,
        new_text: &str,
    ) {
        if old_text == new_text || self.selected_indices.len() != 1 {
            return;
        }
        let Some(field_key) = Self::provenance_field_key(field_id) else {
            return;
        };
        let Some(path) = self.primary_photo_path() else {
            return;
        };
        let Some(mut fp) = self
            .variable_provenance_map
            .get_mut(&path)
            .and_then(|prov| prov.fields.remove(field_key))
        else {
            return;
        };
        self.apply_provenance_edit(field_key, &mut fp, old_text, new_text);
        if !fp.spans.is_empty()
            && let Some(prov) = self.variable_provenance_map.get_mut(&path)
        {
            prov.fields.insert(field_key.to_string(), fp);
        }
    }

    pub(super) fn provenance_field_key(field_id: InputFieldId) -> Option<&'static str> {
        match field_id {
            InputFieldId::Headline => Some("headline"),
            InputFieldId::Description => Some("description"),
            InputFieldId::ExtendedDescription => Some("extended_description"),
            InputFieldId::CreatorJobTitle => Some("creator_job_title"),
            InputFieldId::CaptionWriter => Some("caption_writer"),
            InputFieldId::Credit => Some("credit"),
            InputFieldId::Copyright => Some("copyright"),
            InputFieldId::RightsUsageTerms => Some("rights_usage_terms"),
            InputFieldId::JobId => Some("job_id"),
            InputFieldId::DateCreated => Some("date_created"),
            InputFieldId::LocCreatedCity => Some("city"),
            InputFieldId::LocCreatedSublocation => Some("sublocation"),
            InputFieldId::LocCreatedState => Some("state"),
            InputFieldId::LocCreatedCountry => Some("country"),
            InputFieldId::Event => Some("event"),
            InputFieldId::Instructions => Some("instructions"),
            InputFieldId::Source => Some("source"),
            _ => None,
        }
    }

    /// Evaluate live staleness of all tracked spans on the primary photo (synchronous, network-free).
    pub(super) fn primary_provenance_spans_with_staleness(
        &self,
    ) -> Vec<(
        String,
        crate::variable_provenance::VariableProvenanceSpan,
        VariableSpanStaleness,
    )> {
        let Some(path) = self.primary_photo_path() else {
            return Vec::new();
        };
        let Some(prov) = self.variable_provenance_map.get(&path) else {
            return Vec::new();
        };
        let mut live_meta = self.metadata_map.get(&path).cloned().unwrap_or_default();
        self.form.write_into(&mut live_meta, false);
        let tech = self.technical_map.get(&path).cloned().unwrap_or_default();
        let person_titles = self.person_titles_map();
        let vm_text = crate::templates::load_voice_memo_transcript_for_photo(&path)
            .ok()
            .map(|c| c.reviewed_text);

        let mut out = Vec::new();
        for (field_key, fp) in &prov.fields {
            let current_text = MetadataVariableProvenance::field_text(field_key, &live_meta);
            let aligned = fp
                .normalized_for_authoritative_text(current_text)
                .unwrap_or_else(|| fp.clone());
            let ctx = VariableSpanResolutionContext {
                photo_path: &path,
                metadata: &live_meta,
                technical: &tech,
                custom_vars: &self.custom_vars,
                sequence_index: 1,
                initials: &self.user_initials,
                voice_memo_transcript: vm_text.as_deref(),
                person_titles: &person_titles,
                list_separators: &self.variable_list_separators,
                global_affixes: &self.variable_affix_rules,
                field_affix_overrides: None,
                apply_affixes: MetadataVariableProvenance::is_affix_field(field_key),
                template_name: None,
                recompute_point_in_time_tokens: false,
            };
            for span in aligned.spans {
                let staleness = VariableSpanResolver::evaluate_staleness(&span, &ctx);
                out.push((field_key.clone(), span, staleness));
            }
        }
        out
    }

    /// Re-process a single tracked provenance span on the primary photo (PR #162 & #164:
    /// honors current person titles, list separators, and conditional affixes).
    pub(super) fn reprocess_single_provenance_span(
        &mut self,
        field_key: &str,
        span_id: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = self.primary_photo_path() else {
            return;
        };
        let Some(mut prov) = self.variable_provenance_map.get(&path).cloned() else {
            return;
        };
        let Some(fp) = prov.field_provenance(field_key).cloned() else {
            return;
        };

        let mut meta = self.metadata_map.get(&path).cloned().unwrap_or_default();
        self.form.write_into(&mut meta, false);
        let tech = self.technical_map.get(&path).cloned().unwrap_or_default();
        let person_titles = self.person_titles_map();
        let vm_text = crate::templates::load_voice_memo_transcript_for_photo(&path)
            .ok()
            .map(|c| c.reviewed_text);
        // Match spans re-read the folder's match setup (SwiftUI PR #189).
        let mut custom_vars = self.custom_vars.clone();
        crate::sports_match_variables::SportsMatchVariables::from_roster(self.sports.match_roster.as_ref())
            .insert_into(&mut custom_vars);

        let ctx = VariableSpanResolutionContext {
            photo_path: &path,
            metadata: &meta,
            technical: &tech,
            custom_vars: &custom_vars,
            sequence_index: 1,
            initials: &self.user_initials,
            voice_memo_transcript: vm_text.as_deref(),
            person_titles: &person_titles,
            list_separators: &self.variable_list_separators,
            global_affixes: &self.variable_affix_rules,
            field_affix_overrides: None,
            apply_affixes: MetadataVariableProvenance::is_affix_field(field_key),
            template_name: None,
            recompute_point_in_time_tokens: false,
        };
        let current_text = MetadataVariableProvenance::field_text(field_key, &meta).to_string();
        if let Some((new_text, new_fp)) =
            VariableSpanResolver::reprocess_single_span(span_id, &current_text, &fp, &ctx)
        {
            MetadataVariableProvenance::set_field_text(field_key, new_text, &mut meta);
            prov.set_field_provenance(field_key, Some(new_fp));
            save_photo_provenance(&path, Some(&prov));
            self.variable_provenance_map.insert(path.clone(), prov);
            meta.has_saved_metadata = meta.has_descriptive_content();
            let ed = self.edits.get(&path).cloned();
            self.metadata_map.insert(path.clone(), meta.clone());
            self.enqueue_metadata_write_with_origin(
                path,
                meta,
                ed,
                ConflictOrigin::VariableProcessing,
                false,
            );
            self.sync_form_from_selection();
            self.record_metadata_save_confirmation(tr!("Updated tracked variable"), cx);
            self.status_message = tr!("Updated tracked variable in %@", MetadataVariableProvenance::field_display_name(field_key));
            cx.notify();
        }
    }

    /// Detach a single tracked provenance span (keeps rendered text, stops tracking future updates).
    pub(super) fn detach_single_provenance_span(
        &mut self,
        field_key: &str,
        span_id: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = self.primary_photo_path() else {
            return;
        };
        if let Some(prov) = self.variable_provenance_map.get_mut(&path) {
            if let Some(fp) = prov.fields.get_mut(field_key) {
                fp.detach_span(span_id);
                if fp.spans.is_empty() {
                    prov.fields.remove(field_key);
                }
            }
            let norm = prov.normalized_for_persistence();
            save_photo_provenance(&path, norm.as_ref());
            if norm.is_none() {
                self.variable_provenance_map.remove(&path);
            }
            self.status_message = tr!("Detached variable binding (text kept as plain text)").to_string();
            cx.notify();
        }
    }

    /// Force-embed metadata directly into C2PA-signed non-RAW selected photos after explicit confirmation.
    pub(super) fn force_embed_c2pa_for_selection(&mut self, cx: &mut Context<Self>) {
        self.form.commit_pending_chip_inputs();
        self.show_c2pa_force_embed_popover = false;
        let base_targets = self.selected_indices_in_display_order();
        if base_targets.is_empty() {
            return;
        }
        let batch_mode = base_targets.len() > 1;
        let mut embedded = 0usize;
        for idx in base_targets {
            let group = self.expand_with_paired_siblings(&[idx]);
            for gidx in group {
                let Some(entry) = self.photos.get(gidx) else {
                    continue;
                };
                let path = entry.path.clone();
                let meta = self.metadata_map.entry(path.clone()).or_default();
                self.form.write_into(meta, batch_mode);
                meta.has_saved_metadata = meta.has_descriptive_content();
                let meta_clone = meta.clone();
                let ed = self.edits.get(&path).cloned();
                self.enqueue_metadata_write_full(
                    path,
                    meta_clone,
                    ed,
                    ConflictOrigin::CaptionMetadata,
                    false,
                    true,
                );
                embedded += 1;
            }
        }
        self.form.dirty = false;
        self.sync_form_from_selection();
        self.record_metadata_save_confirmation(tr!("Force-embedded into image"), cx);
        self.status_message = tr!("Force-embedded metadata into %lld file(s) (C2PA credentials overwritten)", embedded);
        cx.notify();
    }

    /// Build ranked inline `@person` / `#keyword` suggestions when editing Description or
    /// Extended Description (PR #163, #164, #165). Only the `Matches` case shows the popover.
    pub(super) fn active_inline_mention_state(
        &self,
    ) -> Option<(InputFieldId, InlineMentionQuery, Vec<InlineMentionMatch>)> {
        let (field_id, query, result) = self.inline_mention_lookup_state()?;
        if let Some((df, ds, ref dq)) = self.inline_mention_dismissed_key
            && df == field_id
            && ds == query.start_byte
            && dq == &query.query
        {
            return None;
        }
        match result {
            InlineMentionLookupResult::Matches(matches) => Some((field_id, query, matches)),
            InlineMentionLookupResult::NoMatches | InlineMentionLookupResult::MissingList(_) => {
                None
            }
        }
    }

    /// The `@` / `#` query being typed in Headline, Description or Extended Description.
    pub(super) fn active_inline_mention_query_for_input(
        &self,
    ) -> Option<(InputFieldId, InlineMentionQuery)> {
        let field_id = self.active_input?;
        let buf = match field_id {
            InputFieldId::Headline => &self.form.headline,
            InputFieldId::Description => &self.form.description,
            InputFieldId::ExtendedDescription => &self.form.extended_description,
            _ => return None,
        };
        if buf.anchor.is_some_and(|a| a != buf.cursor) {
            return None;
        }
        let query = active_inline_mention_query(&buf.value, buf.cursor_byte())?;
        Some((field_id, query))
    }

    /// Inline mention lookup distinguishing matches, a populated list with no match, and a
    /// missing list source (PR #169).
    pub(super) fn inline_mention_lookup_state(
        &self,
    ) -> Option<(InputFieldId, InlineMentionQuery, InlineMentionLookupResult)> {
        let (field_id, query) = self.active_inline_mention_query_for_input()?;

        let mut candidates = Vec::new();
        let mut order = 0usize;
        match query.kind {
            InlineMentionTriggerKind::Person => {
                // Faces, `@lr`, In photo, everyone, slots, Person Names, Known People
                // (SwiftUI MP:1284-1400).
                candidates = self.person_mention_candidates();
            }
            InlineMentionTriggerKind::Keyword => {
                // SwiftUI's policy is only active with a non-empty list (`isActive`).
                let policy = self.approved_keyword_policy();
                let strict_approved = policy.strict;

                // 0: Approved Keywords
                for kw in &self.approved_keywords {
                    candidates.push(InlineMentionCandidate::keyword(
                        kw.clone(),
                        0,
                        tr!("Approved"),
                        order,
                    ));
                    order += 1;
                }
                // 1: Structured Keywords (strict mode offers them only while "Always allow
                // keywords from a structured list" is on)
                let structured_lists = self
                    .structured_keyword_lists
                    .iter()
                    .filter(|l| l.enabled && policy.structured_unchecked());
                for list in structured_lists {
                    for entry in list.flatten() {
                        if entry.non_exportable {
                            continue;
                        }
                        let mut c = InlineMentionCandidate::keyword(
                            entry.name.clone(),
                            1,
                            tr!("Structured"),
                            order,
                        );
                        c.synonyms = entry.synonyms.clone();
                        c.related_keywords = entry.related_keywords.clone();
                        if !entry.path.is_empty() {
                            c.context_path = Some(entry.path.join(" › "));
                        }
                        c.expansion_values = Some(entry.resolved_tags(
                            self.include_parent_keyword,
                            self.include_keyword_synonyms,
                        ));
                        candidates.push(c);
                        order += 1;
                    }
                }
                // 2: Unsaved current-photo keywords + Folder keywords (non-strict only, PR #164)
                if !strict_approved {
                    for kw in &self.form.keywords {
                        candidates.push(InlineMentionCandidate::keyword(
                            kw.clone(),
                            4,
                            tr!("In photo"),
                            order,
                        ));
                        order += 1;
                    }
                    let (folder_kws, _) = self.folder_autocomplete_lists();
                    for fkw in folder_kws {
                        candidates.push(InlineMentionCandidate::keyword(
                            fkw, 4, tr!("Folder"), order,
                        ));
                        order += 1;
                    }
                }
            }
        }

        // Lists load synchronously at startup, so a missing list is never a loading state here.
        let missing_list_kind = match query.kind {
            InlineMentionTriggerKind::Person => InlineMentionMissingListKind::PersonNames,
            InlineMentionTriggerKind::Keyword
                if !self.approved_keyword_policy().structured_unchecked() =>
            {
                InlineMentionMissingListKind::ApprovedKeywords
            }
            InlineMentionTriggerKind::Keyword => InlineMentionMissingListKind::Keywords,
        };
        let memory_scores = self.inline_mention_memory.scores(query.kind, &query.query);
        let result = lookup_inline_mentions(
            query.kind,
            &query.query,
            &candidates,
            &memory_scores,
            8,
            Some(missing_list_kind),
        );
        Some((field_id, query, result))
    }

    /// Apply a chosen inline `@person` / `#keyword` mention with PR #163/#164 exact semantics.
    pub(super) fn apply_inline_mention(
        &mut self,
        field_id: InputFieldId,
        query: &InlineMentionQuery,
        matched: &InlineMentionMatch,
        action: InlineMentionConfirmAction,
        cx: &mut Context<Self>,
    ) {
        let mut insertion = matched.insertion_text(action);
        if field_id == InputFieldId::Headline {
            // Single-line field: newlines in a replacement become spaces (MP:5311).
            insertion = insertion.replace(['\r', '\n'], " ");
        }
        let old_text;
        let new_text;
        {
            let Some(buf) = self.input_buffer_mut(field_id) else {
                return;
            };
            if query.end_byte > buf.value.len()
                || !buf.value.is_char_boundary(query.start_byte)
                || !buf.value.is_char_boundary(query.end_byte)
            {
                return;
            }
            old_text = buf.value.clone();
            let mut replaced = String::with_capacity(buf.value.len() + insertion.len());
            replaced.push_str(&buf.value[..query.start_byte]);
            replaced.push_str(&insertion);
            let new_cursor = replaced.chars().count();
            replaced.push_str(&buf.value[query.end_byte..]);
            buf.value = replaced;
            buf.cursor = new_cursor;
            buf.anchor = None;
            new_text = buf.value.clone();
        }

        self.form.mark_touched(field_id);
        self.track_provenance_for_form_edit(field_id, &old_text, &new_text);

        if matched.records_memory_for_query(&query.query) {
            self.inline_mention_memory
                .record_selection(matched.kind, &query.query, &matched.memory_key());
            self.inline_mention_memory.save();
        }

        if matched.adds_to_metadata(action) {
            match matched.kind {
                // `@lr` / `@all`: tag everyone, each with their Person Names activation.
                InlineMentionTriggerKind::Person if matched.is_macro() => {
                    for name in matched.metadata_person_names.clone().unwrap_or_default() {
                        self.add_person_with_activation(&name);
                    }
                }
                InlineMentionTriggerKind::Person => {
                    self.form.add_person_in_form(&matched.canonical_value);
                    for rk in &matched.related_keywords {
                        self.form.add_keyword_in_form(rk);
                    }
                    if self.structured_person_shown_categories_as_keywords {
                        for ck in &matched.category_keywords {
                            self.form.add_keyword_in_form(ck);
                        }
                    }
                }
                InlineMentionTriggerKind::Keyword => {
                    let policy = self.approved_keyword_policy();
                    // Expansion values and related keywords come from a structured list
                    // (SwiftUI's `KeywordSource.structuredTree`).
                    let from_structured = matched.expansion_values.is_some();
                    let to_add: Vec<String> = matched
                        .expansion_values
                        .clone()
                        .unwrap_or_else(|| vec![matched.canonical_value.clone()]);
                    for kw in to_add {
                        if policy.allows(self.keyword_is_approved(&kw), from_structured) {
                            self.form.add_keyword_in_form(&kw);
                        }
                    }
                    for rk in &matched.related_keywords {
                        if policy.allows(self.keyword_is_approved(rk), true) {
                            self.form.add_keyword_in_form(rk);
                        }
                    }
                }
            }
        }

        self.inline_mention_cursor = 0;
        self.inline_mention_dismissed_key = None;
        cx.notify();
    }

    /// Pull any newly retained write conflicts from the background writer inbox into the UI store.
    pub(super) fn drain_conflict_inbox(&mut self) {
        let drained: Vec<ConflictEntry> = self
            .conflict_inbox
            .lock()
            .ok()
            .map(|mut guard| guard.drain(..).collect())
            .unwrap_or_default();
        if !drained.is_empty() {
            for entry in drained {
                self.conflict_store.retain(entry);
            }
            // Invalidate any stale open review receipt if the queue changed
            self.conflict_export_receipt = None;
            self.conflict_confirm_discard_without_backup = false;
        }
    }

    pub(super) fn open_conflict_review(
        &mut self,
        photo_path: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        self.drain_conflict_inbox();
        let target = photo_path.or_else(|| self.conflict_store.first_conflict_photo());
        let Some(target_path) = target else {
            self.conflict_review_snapshot = None;
            self.conflict_export_receipt = None;
            self.conflict_confirm_discard_without_backup = false;
            self.conflict_review_error = None;
            cx.notify();
            return;
        };
        match self.conflict_store.begin_review(&target_path) {
            Ok(snapshot) => {
                self.conflict_review_snapshot = Some(snapshot);
                self.conflict_export_receipt = None;
                self.conflict_confirm_discard_without_backup = false;
                self.conflict_review_error = None;
            }
            Err(err) => {
                self.conflict_review_error = Some(err.to_string());
            }
        }
        cx.notify();
    }

    pub(super) fn close_conflict_review(&mut self, cx: &mut Context<Self>) {
        self.conflict_review_snapshot = None;
        self.conflict_export_receipt = None;
        self.conflict_confirm_discard_without_backup = false;
        self.conflict_review_error = None;
        cx.notify();
    }

    pub(super) fn export_active_conflict_recovery(&mut self, cx: &mut Context<Self>) {
        self.drain_conflict_inbox();
        let Some(snapshot) = self.conflict_review_snapshot.clone() else {
            return;
        };
        let stem = snapshot
            .photo_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("photo");
        let suggested = format!("{stem}_recovery.json");
        let default_dir = dirs::desktop_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."));
        let receiver = cx.prompt_for_new_path(&default_dir, Some(&suggested));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(dest))) = receiver.await {
                let _ = this.update(cx, |app, cx| {
                    app.drain_conflict_inbox();
                    let protected: Vec<PathBuf> =
                        app.photos.iter().map(|e| e.path.clone()).collect();
                    match app
                        .conflict_store
                        .export_recovery_file(&snapshot, &dest, &protected)
                    {
                        Ok(receipt) => {
                            app.conflict_export_receipt = Some(receipt);
                            app.conflict_confirm_discard_without_backup = false;
                            app.conflict_review_error = None;
                            app.status_message = tr!("Recovery file saved and verified: %@", dest.display());
                        }
                        Err(err) => {
                            app.conflict_review_error = Some(err.to_string());
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(super) fn discard_active_conflict(&mut self, cx: &mut Context<Self>) {
        self.drain_conflict_inbox();
        let Some(snapshot) = self.conflict_review_snapshot.clone() else {
            return;
        };
        let receipt = self.conflict_export_receipt.clone();
        let protected: Vec<PathBuf> = self.photos.iter().map(|e| e.path.clone()).collect();
        match self
            .conflict_store
            .verify_and_discard(&snapshot, receipt.as_ref(), &protected)
        {
            Ok(result) => {
                // Reload the photo's saved on-disk metadata/edits if it's currently in memory
                let bundle = read_metadata(&snapshot.photo_path);
                self.metadata_map
                    .insert(snapshot.photo_path.clone(), bundle.metadata);
                if let Some(ed) = bundle.edits {
                    self.edits.insert(snapshot.photo_path.clone(), ed);
                } else {
                    self.edits.remove(&snapshot.photo_path);
                }
                if let Ok(mut map) = self.xmp_baselines.lock() {
                    map.insert(
                        snapshot.photo_path.clone(),
                        sidecar_xmp_revision(&snapshot.photo_path),
                    );
                }
                self.sync_form_from_selection();
                self.status_message = match (result.used_backup_receipt, result.discarded_count) {
                    (true, 1) => tr!("Removed 1 exported queued edit. Saved files and other photos' queued edits were kept.").to_string(),
                    (true, n) => tr!("Removed %lld exported queued edits. Saved files and other photos' queued edits were kept.", n),
                    (false, 1) => tr!("Removed 1 queued edit. Saved files and other photos' queued edits were kept.").to_string(),
                    (false, n) => tr!("Removed %lld queued edits. Saved files and other photos' queued edits were kept.", n),
                };
                if self.conflict_store.is_empty() {
                    self.clear_meta_write_error();
                }
                if let Some(next_photo) = result.remaining_photo {
                    self.open_conflict_review(Some(next_photo), cx);
                } else {
                    self.close_conflict_review(cx);
                }
            }
            Err(err) => {
                self.conflict_review_error = Some(err.to_string());
                self.conflict_confirm_discard_without_backup = false;
                cx.notify();
            }
        }
    }

    pub(super) fn retry_active_conflict(&mut self, cx: &mut Context<Self>) {
        self.drain_conflict_inbox();
        let Some(snapshot) = self.conflict_review_snapshot.clone() else {
            return;
        };
        if let Some(entry) = self.conflict_store.take_for_retry(&snapshot.photo_path) {
            if let Ok(mut map) = self.xmp_baselines.lock() {
                map.insert(
                    entry.photo_path.clone(),
                    sidecar_xmp_revision(&entry.photo_path),
                );
            }
            self.enqueue_metadata_write_with_origin(
                entry.photo_path,
                entry.metadata,
                entry.edits,
                entry.origin,
                true,
            );
            self.clear_meta_write_error();
            self.status_message = tr!("Retrying conflicted metadata write…").to_string();
        }
        if let Some(next_photo) = self.conflict_store.first_conflict_photo() {
            self.open_conflict_review(Some(next_photo), cx);
        } else {
            self.close_conflict_review(cx);
        }
    }

    pub(super) fn retry_all_conflicts(&mut self, cx: &mut Context<Self>) {
        self.drain_conflict_inbox();
        let entries = self.conflict_store.take_all_for_retry();
        let count = entries.len();
        for entry in entries {
            if let Ok(mut map) = self.xmp_baselines.lock() {
                map.insert(
                    entry.photo_path.clone(),
                    sidecar_xmp_revision(&entry.photo_path),
                );
            }
            self.enqueue_metadata_write_with_origin(
                entry.photo_path,
                entry.metadata,
                entry.edits,
                entry.origin,
                true,
            );
        }
        self.clear_meta_write_error();
        self.close_conflict_review(cx);
        if count > 0 {
            self.status_message = tr!("Retrying %lld conflicted write(s)…", count);
        }
        cx.notify();
    }

    /// Synchronously wait (up to 3 seconds) for queued background metadata writes to complete.
    fn drain_metadata_writer(&self) {
        let (ack_tx, ack_rx) = mpsc::channel();
        if self.meta_writer_tx.send(MetadataWriterMsg::Flush(ack_tx)).is_ok() {
            let _ = ack_rx.recv_timeout(std::time::Duration::from_secs(3));
        }
    }

    /// Returns a human-readable list of active background jobs that would be interrupted by quitting.
    fn active_background_jobs_summary(&self) -> Option<String> {
        let mut active = Vec::new();
        if self.is_ingesting {
            active.push(tr!("Ingest"));
        }
        if self.is_uploading {
            active.push(tr!("Upload"));
        }
        if self.is_scanning_faces {
            active.push(tr!("Face Scan"));
        }
        if self.is_running_auto_draft {
            active.push(tr!("Auto Draft"));
        }
        if self.face_model_download.is_downloading() {
            active.push(tr!("Face Model Download"));
        }
        if self.is_analyzing_similarity {
            active.push(tr!("Similarity Analysis"));
        }
        if self.backup_running {
            active.push(tr!("Folder Backup"));
        }
        if self.voice_batch_running {
            active.push(tr!("Voice Transcription"));
        }
        if self.web_import_busy {
            active.push(tr!("Web Import"));
        }
        if self.desc_assist_busy || self.vlm_advisor_busy {
            active.push(tr!("AI Assistant"));
        }
        if active.is_empty() {
            None
        } else {
            Some(active.join(", "))
        }
    }

    /// Guarded Quit handler: warns once if background work is in flight, flushes dirty edits and
    /// metadata, drains queued writes, and exits cleanly.
    fn request_quit(&mut self, cx: &mut Context<Self>) {
        if let Some(jobs) = self.active_background_jobs_summary()
            && !self.confirm_quit_while_busy
        {
            self.confirm_quit_while_busy = true;
            self.status_message = tr!("Background work running (%@). Press Cmd/Ctrl+Q again to quit anyway, or Esc to cancel.", jobs);
            cx.notify();
            return;
        }
        self.confirm_quit_while_busy = false;
        if self.mode == ViewMode::Edit {
            self.flush_current_edits_sync();
        } else if self.form.dirty {
            self.apply_form_to_selection(false, cx);
        }
        self.drain_metadata_writer();
        // Jersey/face edits saved in the background, and mission edits still waiting out the
        // linked-folder sync delay, would otherwise be lost at quit.
        self.flush_background_face_saves();
        crate::mission_match_seed::shared().flush();
        crate::face_models::cancel_face_model_downloads_and_wait(
            &self.face_model_download_cancel,
            std::time::Duration::from_millis(500),
        );
        crate::ai_masking::cancel_ai_mask_downloads_and_wait(
            &self.ai_mask_model_download_cancel,
            std::time::Duration::from_millis(500),
        );
        cx.quit();
    }

    /// Commit an active edit drag (slider, tone curve, crop, or layer canvas): push undo entry,
    /// invalidate preview cache, persist XMP, and reprocess full working resolution.
    fn finish_edit_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(prev) = self.drag_start_edits.take()
            && let Some(path) = self.editing_path.clone()
        {
            self.push_edit_undo(&path, prev);
            self.invalidate_preview_cache(&path, window);
            // Persist multi-select live global edits for secondary selected photos too
            if self.mode == ViewMode::Edit
                && self.selected_indices.len() > 1
                && self.selected_layer_id.is_none()
            {
                let secondary_paths: Vec<PathBuf> = self
                    .selected_indices
                    .iter()
                    .filter_map(|&idx| self.photos.get(idx))
                    .map(|p| p.path.clone())
                    .filter(|p| p != &path)
                    .collect();
                for sp in secondary_paths {
                    if let Some(ed) = self.edits.get(&sp).cloned() {
                        let meta_clone = self.metadata_map.entry(sp.clone()).or_default().clone();
                        self.enqueue_metadata_write(sp.clone(), meta_clone, Some(ed));
                        self.invalidate_preview_cache(&sp, window);
                    }
                }
            }
        }
        self.persist_current_edits_to_xmp();
        self.reprocess_preview(window, cx);
    }

    fn toggle_drawer(&mut self, drawer: ActiveDrawer, cx: &mut Context<Self>) {
        self.active_drawer = if self.active_drawer == drawer {
            ActiveDrawer::None
        } else {
            drawer
        };
        cx.notify();
    }

    /// Refresh the cached Batch Find & Replace preview only when inputs or target count change.
    fn refresh_meta_tools_preview(&mut self) {
        if self.active_drawer != ActiveDrawer::MetadataTools || self.meta_tools_tab != 0 {
            return;
        }
        let fr_opts = self.build_find_replace_options();
        let target_indices = self.metadata_tools_target_indices();
        let key = (target_indices.len(), self.metadata_map.len(), fr_opts.clone());
        if self.meta_tools_preview_key.as_ref() == Some(&key) {
            return;
        }
        self.meta_tools_preview_cached = if fr_opts.find.is_empty() {
            Ok((0, 0, Vec::new()))
        } else {
            let empty_meta = PhotoMetadata::default();
            let rows: Vec<(&str, &PhotoMetadata)> = target_indices
                .iter()
                .filter_map(|&idx| self.photos.get(idx))
                .map(|e| {
                    let m = self.metadata_map.get(&e.path).unwrap_or(&empty_meta);
                    (e.file_name.as_str(), m)
                })
                .collect();
            preview_find_replace(rows, &fr_opts, 6).map_err(|e| e.to_string())
        };
        self.meta_tools_preview_key = Some(key);
    }

    pub(super) fn open_external_url(&mut self, url: &str, cx: &mut Context<Self>) {
        #[cfg(target_os = "macos")]
        let res = std::process::Command::new("open").arg(url).spawn();
        #[cfg(not(target_os = "macos"))]
        let res = std::process::Command::new("xdg-open").arg(url).spawn();
        match res {
            Ok(_) => self.status_message = tr!("Opened %@", url),
            Err(e) => self.status_message = tr!("Could not open %@: %@", url, e),
        }
        cx.notify();
    }
}

impl Render for PhotoApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::perf_log::frame_begin();
        self.drain_conflict_inbox();
        self.faces_core_tick(cx);
        self.face_workspace_tick(window, cx);
        // Person Names link statuses follow the list (a cheap revision check).
        self.refresh_person_names_links();
        self.sync_rename_session();
        self.refresh_meta_tools_preview();
        // Immediately hide the native macOS EDR Metal layer whenever we are not actively
        // presenting an HDR image in Edit or Loupe (so Browser/Modals/Popovers are never covered).
        if let Some(ref host) = self.edr_host {
            let keep_edr = match self.mode {
                ViewMode::Edit => self.active_edit_edr_linear().is_some(),
                ViewMode::Loupe => self
                    .primary_index
                    .and_then(|i| self.photos.get(i))
                    .and_then(|e| self.active_loupe_edr_linear(&e.path))
                    .is_some(),
                _ => false,
            };
            if !keep_edr {
                host.set_hidden(true);
            }
        }
        div()
            .id("root-app")
            .track_focus(&self.focus_handle)
            .capture_any_mouse_down(cx.listener(|app, _, _, _| app.clear_develop_control_focus()))
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(rgb(BG_CANVAS))
            .text_color(rgb(TEXT_PRIMARY))
            // Native macOS / Cross-Platform Application Menu Bar Actions
            .on_action(cx.listener(|app, _: &menu_actions::Quit, window, cx| {
                app.quit_with_warning(false, window, cx);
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
                app.toggle_drawer(ActiveDrawer::Ingest, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::ToggleExport, _, cx| {
                app.toggle_drawer(ActiveDrawer::Export, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::QuickExport, window, cx| {
                app.export_selected_photo(window, cx);
            }))
            .on_action(
                cx.listener(|app, _: &menu_actions::ExportMetadataCsv, window, cx| {
                    app.export_selection_csv(window, cx);
                }),
            )
            .on_action(
                cx.listener(|app, _: &menu_actions::ExportContactSheet, window, cx| {
                    app.export_selection_contact_sheet(window, cx);
                }),
            )
            .on_action(cx.listener(|app, _: &menu_actions::ToggleUpload, _, cx| {
                app.toggle_drawer(ActiveDrawer::Upload, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::ToggleRename, _, cx| {
                app.toggle_drawer(ActiveDrawer::Rename, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::MoveToTrash, window, cx| {
                app.trash_selection(window, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::ToggleTrash, _, cx| {
                app.refresh_folder_trash();
                app.toggle_drawer(ActiveDrawer::Trash, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::Undo, window, cx| {
                if app.mode == ViewMode::Edit {
                    app.undo_edit(window, cx);
                } else {
                    app.undo_browser_action(window, cx);
                }
            }))
            .on_action(cx.listener(|app, _: &menu_actions::Redo, window, cx| {
                if app.mode == ViewMode::Edit {
                    app.redo_edit(window, cx);
                } else {
                    app.redo_browser_action(cx);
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
                app.status_message = tr!("Copied IPTC metadata").to_string();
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
                app.reset_current_edits(window, cx);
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
            .on_action(cx.listener(|app, _: &menu_actions::ViewPlanning, window, cx| {
                app.exit_loupe_fullscreen_if_needed(window);
                app.open_planning_workspace(cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::ViewBrowser, window, cx| {
                app.exit_loupe_fullscreen_if_needed(window);
                app.return_to_organize_workspace(cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::ViewDeliver, window, cx| {
                app.exit_loupe_fullscreen_if_needed(window);
                app.open_deliver_workspace(cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::ViewAnalysis, window, cx| {
                app.exit_loupe_fullscreen_if_needed(window);
                app.open_analysis_workspace(window, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::ViewLoupe, window, cx| {
                if let Some(idx) = app.active_selected_photo_index() {
                    app.open_in_loupe(idx, window, cx);
                }
            }))
            .on_action(cx.listener(|app, _: &menu_actions::ViewCaption, window, cx| {
                if let Some(idx) = app.active_selected_photo_index() {
                    app.open_in_caption(idx, window, cx);
                }
            }))
            .on_action(cx.listener(|app, _: &menu_actions::ViewCompare, window, cx| {
                app.open_in_compare(window, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::ViewFaces, window, cx| {
                app.exit_loupe_fullscreen_if_needed(window);
                let initial = app.filter_face_cluster;
                app.open_expanded_face_view(initial, window, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::ViewEdit, window, cx| {
                if let Some(idx) = app.active_selected_photo_index() {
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
                    tr!("RAW+JPEG stacking enabled").to_string()
                } else {
                    tr!("RAW+JPEG stacking disabled").to_string()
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
            .on_action(cx.listener(|app, _: &menu_actions::LabelBrown, window, cx| {
                app.set_color_for_selection(ColorLabel::Brown, window, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::LabelTrash, window, cx| {
                app.set_color_for_selection(ColorLabel::Trash, window, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::ToggleAutoAdvance, _, cx| {
                app.auto_advance = !app.auto_advance;
                cx.notify();
            }))
            .on_action(cx.listener(|app, _: &menu_actions::SaveMetadata, _, cx| {
                if app.mode == ViewMode::Edit {
                    app.persist_current_edits_to_xmp();
                    app.status_message = tr!("Saved edits to photo's XMP").to_string();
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
            .on_action(cx.listener(|app, _: &menu_actions::CopyPreviousPeopleOnly, _, cx| {
                app.copy_previous_people_only(cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::FixNextMetadataIssue, window, cx| {
                app.jump_to_next_metadata_issue(window, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::ToggleVariables, _, cx| {
                app.toggle_drawer(ActiveDrawer::Variables, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::QuickApplyTemplate, _, cx| {
                app.open_quick_template_modal(cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::ToggleTemplates, _, cx| {
                app.toggle_drawer(ActiveDrawer::Templates, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::ToggleKeywords, _, cx| {
                app.toggle_drawer(ActiveDrawer::Keywords, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::ToggleTeams, _, cx| {
                app.toggle_teams_library(cx);
            }))
            .on_action(
                cx.listener(|app, _: &menu_actions::ToggleMetadataTools, _, cx| {
                    app.active_drawer = if app.active_drawer == ActiveDrawer::MetadataTools {
                        ActiveDrawer::None
                    } else {
                        ActiveDrawer::MetadataTools
                    };
                    cx.notify();
                }),
            )
            .on_action(cx.listener(|app, _: &menu_actions::ScanFaces, window, cx| {
                app.show_face_bar = true;
                app.scan_faces_in_folder(window, cx);
            }))
            .on_action(
                cx.listener(|app, _: &menu_actions::ToggleExpandedFaces, window, cx| {
                    if app.mode == ViewMode::Faces {
                        app.mode = ViewMode::Browser;
                        cx.notify();
                    } else {
                        let initial = app.filter_face_cluster;
                        app.open_expanded_face_view(initial, window, cx);
                    }
                }),
            )
            .on_action(cx.listener(|app, _: &menu_actions::ApplyFaces, _, cx| {
                app.apply_named_faces_to_metadata(cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::OpenSettings, _, cx| {
                app.open_settings_window(SettingsTab::General, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::OpenTemplateEditor, _, cx| {
                app.open_settings_window(SettingsTab::Templates, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::OpenStructuredImport, _, cx| {
                app.open_settings_window(SettingsTab::StructuredImport, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::ImportLightroomCatalog, _, cx| {
                app.open_settings_window(SettingsTab::StructuredImport, cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::OpenKnownPeople, _, cx| {
                app.open_known_people_window(cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::OpenWebImport, _, cx| {
                app.open_web_import_modal(cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::OpenVideoPlayer, _, cx| {
                app.open_video_player_dialog(cx);
            }))
            .on_action(cx.listener(|app, _: &menu_actions::OpenVoiceTranscription, _, cx| {
                app.open_voice_transcription_modal(cx);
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
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|app, _, window, cx| {
                    app.focus_handle.focus(window, cx);
                }),
            )
            .on_key_down(cx.listener(|app, ev, window, cx| {
                // A press the app used must not also fire the menu item that shows the same
                // chord (macOS sends unhandled key equivalents on to the menu bar).
                app.key_unhandled = false;
                app.handle_key_down(ev, window, cx);
                if !app.key_unhandled {
                    cx.stop_propagation();
                }
            }))
            .on_modifiers_changed(cx.listener(|app, ev, window, cx| {
                app.layer_mute_modifiers_changed(ev, window, cx);
            }))
            .on_key_up(cx.listener(|app, ev, window, cx| {
                app.handle_key_up(ev, window, cx);
            }))
            .on_mouse_move(cx.listener(|app, ev: &MouseMoveEvent, window, cx| {
                app.update_edit_cursor_local(ev.position, cx);
                if app.speed_edit_held_key.is_some() && app.mode == ViewMode::Edit {
                    let mx: f32 = ev.position.x.into();
                    let param = app.speed_edit_param;
                    let (start_x, start_val) = match app.speed_edit_drag {
                        Some(pair) => pair,
                        None => {
                            let v = app.slider_current_value(param);
                            app.speed_edit_drag = Some((mx, v));
                            (mx, v)
                        }
                    };
                    if (mx - start_x).abs() >= 1.5 {
                        let new_val = compute_speed_edit_value(
                            param,
                            start_val,
                            mx - start_x,
                            ev.modifiers.shift,
                        );
                        app.speed_edit_hold_adjusted = true;
                        app.set_slider_value(param, new_val, false, window, cx);
                    }
                    return;
                }
                if let Some((start_x, start_val)) = app.speed_edit_drag {
                    if ev.dragging() && app.mode == ViewMode::Edit {
                        let mx: f32 = ev.position.x.into();
                        let param = app.speed_edit_param;
                        let new_val = compute_speed_edit_value(
                            param,
                            start_val,
                            mx - start_x,
                            ev.modifiers.shift,
                        );
                        app.set_slider_value(param, new_val, false, window, cx);
                    } else {
                        app.speed_edit_drag = None;
                        app.commit_speed_edit_gesture(window, cx);
                    }
                    return;
                }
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
                        app.finish_edit_drag(window, cx);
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
                        app.finish_edit_drag(window, cx);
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
                        app.finish_edit_drag(window, cx);
                    }
                } else if app.ai_box_drag_start.is_some() {
                    if ev.dragging() {
                        let mx: f32 = ev.position.x.into();
                        let my: f32 = ev.position.y.into();
                        if let Some(pt) = app.map_edit_viewport_point(mx, my) {
                            app.ai_box_drag_curr = Some(pt);
                            cx.notify();
                        }
                    } else {
                        let mx: f32 = ev.position.x.into();
                        let my: f32 = ev.position.y.into();
                        app.finish_ai_box_or_click_drag(mx, my, window, cx);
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
                                Some(MaskKind::AiMask) if app.brush_painting => {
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
                        app.finish_edit_drag(window, cx);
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
                } else if app.compare_wipe_dragging {
                    if ev.dragging() {
                        let b = app.compare_wipe_bounds.get();
                        let bw: f32 = b.size.width.into();
                        let ox: f32 = b.origin.x.into();
                        let mx: f32 = ev.position.x.into();
                        if bw > 20.0 {
                            app.compare_wipe_x = ((mx - ox) / bw).clamp(0.05, 0.95);
                            cx.notify();
                        }
                    } else {
                        app.compare_wipe_dragging = false;
                    }
                } else if let Some(ref mut drag) = app.map_drag {
                    if ev.dragging() {
                        let mx: f32 = ev.position.x.into();
                        let my: f32 = ev.position.y.into();
                        let dx = (mx - drag.start_x) as f64;
                        let dy = (my - drag.start_y) as f64;
                        if dx.abs() > 3.5 || dy.abs() > 3.5 {
                            drag.moved = true;
                        }
                        if drag.moved {
                            let panel = drag.panel;
                            let start_lat = drag.start_lat;
                            let start_lon = drag.start_lon;
                            let (_, z) = app.map_center_zoom(panel);
                            let (wx, wy) = lat_lon_to_world_px(start_lat, start_lon, z);
                            let (nlat, nlon) = world_px_to_lat_lon(wx - dx, wy - dy, z);
                            app.set_map_center_zoom(panel, (nlat, nlon), z);
                            cx.notify();
                        }
                    } else {
                        app.map_drag = None;
                    }
                } else if app.mode == ViewMode::Analysis
                    && app.analysis_mode == AnalysisWorkspaceMode::OsintEvidence
                {
                    let b = app.analysis_map_bounds.get();
                    let bw: f32 = b.size.width.into();
                    let bh: f32 = b.size.height.into();
                    let ox: f32 = b.origin.x.into();
                    let oy: f32 = b.origin.y.into();
                    let mx: f32 = ev.position.x.into();
                    let my: f32 = ev.position.y.into();
                    if bw > 20.0
                        && bh > 20.0
                        && mx >= ox
                        && mx <= ox + bw
                        && my >= oy
                        && my <= oy + bh
                    {
                        let ((clat, clon), z) = app.map_center_zoom(MapPanelId::Analysis);
                        let coord = viewport_px_to_lat_lon(
                            clat,
                            clon,
                            z,
                            bw as f64,
                            bh as f64,
                            (mx - ox) as f64,
                            (my - oy) as f64,
                        );
                        app.analysis_map_hover_coord = Some(coord);
                        cx.notify();
                    } else if app.analysis_map_hover_coord.take().is_some() {
                        cx.notify();
                    }
                } else if let Some(mut seam_drag) = app.planning_seam_drag.clone() {
                    if ev.dragging() && seam_drag.track_width > 20.0 {
                        let mx: f32 = ev.position.x.into();
                        if let Some(boundary) = compute_rolling_seam_boundary(
                            &seam_drag.seam,
                            seam_drag.start_x,
                            mx,
                            seam_drag.track_width,
                            app.planning_hours_mode,
                            app.planning_snap_interval.minutes(),
                        ) && boundary != seam_drag.current_boundary
                        {
                            seam_drag.current_boundary = boundary;
                            if let Some(left) =
                                app.mission_store.mission_mut(&seam_drag.seam.left_clip_id)
                            {
                                left.end_minute = boundary;
                            }
                            if let Some(right) =
                                app.mission_store.mission_mut(&seam_drag.seam.right_clip_id)
                            {
                                right.start_minute = boundary;
                            }
                            app.planning_seam_drag = Some(seam_drag);
                            cx.notify();
                        }
                    } else {
                        app.planning_seam_drag = None;
                        app.mission_store.sort_missions();
                        save_mission_store(&app.mission_store);
                        cx.notify();
                    }
                } else if let Some(drag) = app.planning_clip_drag.clone() {
                    if ev.dragging() && drag.track_width > 20.0 {
                        let mx: f32 = ev.position.x.into();
                        let dx = mx - drag.start_x;
                        let total_min = app.planning_hours_mode.total_minutes().max(60) as f32;
                        let delta_min = ((dx / drag.track_width) * total_min).round() as i32;
                        let step = app.planning_snap_interval.minutes();
                        let min_m = app.planning_hours_mode.start_minute();
                        let max_m = app.planning_hours_mode.end_minute();
                        if let Some(m) = app.mission_store.mission_mut(&drag.mission_id) {
                            match drag.kind {
                                PlanningClipDragKind::Move => {
                                    let dur = (drag.orig_end_minute - drag.orig_start_minute).max(15);
                                    let ns = snap_clip_move_magnetic(
                                        drag.orig_start_minute + delta_min,
                                        dur,
                                        &drag.neighbor_edges,
                                        step,
                                        min_m,
                                        max_m,
                                    );
                                    m.start_minute = ns;
                                    m.end_minute = (ns + dur).min(max_m);
                                }
                                PlanningClipDragKind::ResizeStart => {
                                    let ns = snap_minute_magnetic(
                                        drag.orig_start_minute + delta_min,
                                        step,
                                        &drag.neighbor_edges,
                                        min_m,
                                        drag.orig_end_minute - 15,
                                    );
                                    m.start_minute = ns;
                                }
                                PlanningClipDragKind::ResizeEnd => {
                                    let ne = snap_minute_magnetic(
                                        drag.orig_end_minute + delta_min,
                                        step,
                                        &drag.neighbor_edges,
                                        drag.orig_start_minute + 15,
                                        max_m,
                                    );
                                    m.end_minute = ne;
                                }
                            }
                            cx.notify();
                        }
                    } else {
                        app.planning_clip_drag = None;
                        save_mission_store(&app.mission_store);
                        cx.notify();
                    }
                } else if let Some(mut create) = app.planning_create_drag.clone() {
                    if ev.dragging() && create.track_width > 20.0 {
                        let mx: f32 = ev.position.x.into();
                        create.last_x = mx;
                        if create.space_held {
                            // Spacebar held: shift the clip in time while preserving duration,
                            // magnetically snapping to neighbor edges and clamping to timeline bounds (PR #160).
                            let min_m = app.planning_hours_mode.start_minute();
                            let max_m = app.planning_hours_mode.end_minute();
                            let total_m = (max_m - min_m).max(60) as f32;
                            let step = app.planning_snap_interval.minutes().max(15);
                            let delta_min =
                                (((mx - create.move_origin_x) / create.track_width) * total_m)
                                    .round() as i32;
                            let dur = create.move_duration_minutes.max(step);
                            let raw_start = create.move_origin_start_minute + delta_min;
                            let ns = snap_clip_move_magnetic(
                                raw_start,
                                dur,
                                &create.neighbor_edges,
                                step,
                                min_m,
                                max_m,
                            );
                            let ne = (ns + dur).min(max_m);
                            create.start_minute = ns;
                            create.end_minute = ne;
                            create.active = true;
                        } else if let Some((s, e)) = compute_drag_create_range(
                            create.start_x,
                            mx,
                            create.origin_x,
                            create.track_width,
                            app.planning_hours_mode,
                            app.planning_snap_interval.minutes(),
                            &create.neighbor_edges,
                        ) {
                            create.start_minute = s;
                            create.end_minute = e;
                            create.drag_from_left = mx >= create.start_x;
                            create.active = true;
                        } else {
                            create.active = false;
                        }
                        app.planning_create_drag = Some(create);
                        cx.notify();
                    } else {
                        app.planning_create_drag = None;
                        if create.space_held {
                            app.planning_post_drag_space_suppress_until =
                                Some(Instant::now() + std::time::Duration::from_millis(350));
                        }
                        if create.active {
                            let color = MissionColorPreset::ALL
                                [app.mission_store.missions.len() % MissionColorPreset::ALL.len()];
                            app.create_mission_on_day(
                                create.day,
                                create.start_minute,
                                create.end_minute,
                                "New Mission",
                                color,
                                &[],
                                cx,
                            );
                        } else {
                            cx.notify();
                        }
                    }
                } else if let Some(mid_ann_id) = app.analysis_dragging_arrow_mid_id {
                    if ev.dragging() {
                        let b = app.analysis_viewport_bounds.get();
                        let bw: f32 = b.size.width.into();
                        let bh: f32 = b.size.height.into();
                        if bw > 10.0 && bh > 10.0
                            && let Some(idx) = app.primary_index
                            && let Some(entry) = app.photos.get(idx)
                        {
                            let ox: f32 = b.origin.x.into();
                            let oy: f32 = b.origin.y.into();
                            let mx: f32 = ev.position.x.into();
                            let my: f32 = ev.position.y.into();
                            let nx = ((mx - ox) / bw).clamp(0.0, 1.0);
                            let ny = ((my - oy) / bh).clamp(0.0, 1.0);
                            let key = entry.path.to_string_lossy().to_string();
                            if let Some(list) = app.analysis_annotations.by_path.get_mut(&key)
                                && let Some(ann) = list.iter_mut().find(|a| a.id == mid_ann_id)
                            {
                                ann.curve_midpoint = Some([nx, ny]);
                                cx.notify();
                            }
                        }
                    } else {
                        app.analysis_dragging_arrow_mid_id = None;
                        app.commit_analysis_annotations();
                        cx.notify();
                    }
                } else if let Some(_start) = app.analysis_ann_drag_start {
                    if ev.dragging() {
                        let b = app.analysis_viewport_bounds.get();
                        let bw: f32 = b.size.width.into();
                        let bh: f32 = b.size.height.into();
                        if bw > 10.0 && bh > 10.0 {
                            let ox: f32 = b.origin.x.into();
                            let oy: f32 = b.origin.y.into();
                            let mx: f32 = ev.position.x.into();
                            let my: f32 = ev.position.y.into();
                            let nx = ((mx - ox) / bw).clamp(0.0, 1.0);
                            let ny = ((my - oy) / bh).clamp(0.0, 1.0);
                            app.analysis_ann_drag_curr = Some((nx, ny));
                            cx.notify();
                        }
                    }
                } else if let Some((sx, sy)) = app.analysis_region_drag_start {
                    if ev.dragging() {
                        let b = app.analysis_viewport_bounds.get();
                        let bw: f32 = b.size.width.into();
                        let bh: f32 = b.size.height.into();
                        if bw > 10.0 && bh > 10.0 {
                            let ox: f32 = b.origin.x.into();
                            let oy: f32 = b.origin.y.into();
                            let mx: f32 = ev.position.x.into();
                            let my: f32 = ev.position.y.into();
                            let nx = ((mx - ox) / bw).clamp(0.0, 1.0);
                            let ny = ((my - oy) / bh).clamp(0.0, 1.0);
                            app.analysis_region = Some([sx, sy, nx, ny]);
                            cx.notify();
                        }
                    } else {
                        app.analysis_region_drag_start = None;
                        app.refresh_analysis_render(window);
                        cx.notify();
                    }
                } else if app.mode == ViewMode::Analysis && app.analysis_loupe {
                    let b = app.analysis_viewport_bounds.get();
                    let bw: f32 = b.size.width.into();
                    let bh: f32 = b.size.height.into();
                    let ox: f32 = b.origin.x.into();
                    let oy: f32 = b.origin.y.into();
                    let mx: f32 = ev.position.x.into();
                    let my: f32 = ev.position.y.into();
                    if bw > 10.0 && bh > 10.0 && mx >= ox && mx <= ox + bw && my >= oy && my <= oy + bh {
                        let nx = ((mx - ox) / bw).clamp(0.0, 0.9999);
                        let ny = ((my - oy) / bh).clamp(0.0, 0.9999);
                        if let Some(idx) = app.primary_index
                            && let Some(entry) = app.photos.get(idx)
                            && let Some(thumb) = app.thumbnails.get(&entry.path)
                        {
                            let px_x = (nx * thumb.width as f32) as u32;
                            let px_y = (ny * thumb.height as f32) as u32;
                            let off = ((px_y * thumb.width + px_x) * 4) as usize;
                            if off + 3 < thumb.bgra.len() {
                                let cb = thumb.bgra[off];
                                let cg = thumb.bgra[off + 1];
                                let cr = thumb.bgra[off + 2];
                                let cy = ((54u32 * cr as u32 + 183u32 * cg as u32 + 19u32 * cb as u32)
                                    >> 8) as u8;
                                app.analysis_hover_sample = Some((px_x, px_y, cr, cg, cb, cy));
                                cx.notify();
                            }
                        }
                    } else if app.analysis_hover_sample.take().is_some() {
                        cx.notify();
                    }
                } else if let Some((sx, sy, spx, spy)) = app.pan_drag_start {
                    if ev.dragging() && app.zoom_level > 1.05 {
                        let mx: f32 = ev.position.x.into();
                        let my: f32 = ev.position.y.into();
                        let nx = (spx + (mx - sx)).clamp(-1600.0, 1600.0);
                        let ny = (spy + (my - sy)).clamp(-1200.0, 1200.0);
                        if app.pan_drag_is_candidate && !app.compare_sync_pan {
                            app.compare_cand_pan_x = nx;
                            app.compare_cand_pan_y = ny;
                        } else {
                            app.pan_x = nx;
                            app.pan_y = ny;
                        }
                        cx.notify();
                    } else {
                        app.pan_drag_start = None;
                        app.pan_drag_is_candidate = false;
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
                    app.pan_drag_is_candidate = false;
                    app.compare_wipe_dragging = false;
                    if app.ai_box_drag_start.is_some() {
                        let mx: f32 = _ev.position.x.into();
                        let my: f32 = _ev.position.y.into();
                        app.finish_ai_box_or_click_drag(mx, my, window, cx);
                    }
                    if app.layer_canvas_dragging {
                        app.layer_canvas_dragging = false;
                        app.layer_drag_start = None;
                        app.finish_edit_drag(window, cx);
                    }
                    if app.crop_drag_kind.take().is_some() {
                        app.crop_drag_start = None;
                        app.finish_edit_drag(window, cx);
                    }
                    if let Some(drag) = app.map_drag.take() {
                        if !drag.moved {
                            let b = app.map_bounds_cell(drag.panel).get();
                            let bw: f32 = b.size.width.into();
                            let bh: f32 = b.size.height.into();
                            let ox: f32 = b.origin.x.into();
                            let oy: f32 = b.origin.y.into();
                            let mx: f32 = _ev.position.x.into();
                            let my: f32 = _ev.position.y.into();
                            if bw > 20.0
                                && bh > 20.0
                                && mx >= ox
                                && mx <= ox + bw
                                && my >= oy
                                && my <= oy + bh
                            {
                                let ((clat, clon), z) = app.map_center_zoom(drag.panel);
                                let (lat, lon) = viewport_px_to_lat_lon(
                                    clat,
                                    clon,
                                    z,
                                    bw as f64,
                                    bh as f64,
                                    (mx - ox) as f64,
                                    (my - oy) as f64,
                                );
                                app.handle_map_click_coord(drag.panel, lat, lon, cx);
                            }
                        }
                    }
                    if app.planning_seam_drag.take().is_some() {
                        app.mission_store.sort_missions();
                        save_mission_store(&app.mission_store);
                        cx.notify();
                    }
                    if app.planning_clip_drag.take().is_some() {
                        app.mission_store.sort_missions();
                        save_mission_store(&app.mission_store);
                        cx.notify();
                    }
                    if let Some(create) = app.planning_create_drag.take() {
                        if create.space_held {
                            app.planning_post_drag_space_suppress_until =
                                Some(Instant::now() + std::time::Duration::from_millis(350));
                        }
                        if create.active {
                            let color = MissionColorPreset::ALL
                                [app.mission_store.missions.len() % MissionColorPreset::ALL.len()];
                            app.create_mission_on_day(
                                create.day,
                                create.start_minute,
                                create.end_minute,
                                "New Mission",
                                color,
                                &[],
                                cx,
                            );
                        } else {
                            cx.notify();
                        }
                    }
                    if app.analysis_dragging_arrow_mid_id.take().is_some() {
                        app.commit_analysis_annotations();
                        cx.notify();
                    }
                    if let (Some((x0, y0)), Some((x1, y1))) = (
                        app.analysis_ann_drag_start.take(),
                        app.analysis_ann_drag_curr.take(),
                    ) {
                        if let Some(idx) = app.primary_index
                            && let Some(entry) = app.photos.get(idx)
                        {
                            let key = entry.path.to_string_lossy().to_string();
                            let tool = app.analysis_ann_tool;
                            if matches!(
                                tool,
                                AnalysisAnnotationTool::Pin | AnalysisAnnotationTool::Text
                            ) || (x1 - x0).abs() > 0.01
                                || (y1 - y0).abs() > 0.01
                            {
                                let color_hex = match tool {
                                    AnalysisAnnotationTool::Pin => 0xf59e0b,
                                    AnalysisAnnotationTool::Text => 0xfbbf24,
                                    AnalysisAnnotationTool::Box => 0xef4444,
                                    AnalysisAnnotationTool::Ellipse => 0xa855f7,
                                    AnalysisAnnotationTool::Polygon => 0x10b981,
                                    AnalysisAnnotationTool::Arrow => 0x38bdf8,
                                    AnalysisAnnotationTool::Measure => 0x22d3ee,
                                    AnalysisAnnotationTool::Select => 0x3b82f6,
                                };
                                let new_id = app.analysis_annotations.add(
                                    &key,
                                    AnalysisAnnotation {
                                        tool,
                                        x0,
                                        y0,
                                        x1,
                                        y1,
                                        color_hex: app.analysis_annotation_color(color_hex),
                                        ..AnalysisAnnotation::default()
                                    },
                                );
                                app.analysis_selected_ann_ids.clear();
                                app.analysis_selected_ann_ids.insert(new_id);
                                app.commit_analysis_annotations();
                                app.status_message = tr!("Added %@ markup", crate::l10n::tr(tool.label()));
                            }
                        }
                        cx.notify();
                    }
                    if app.analysis_region_drag_start.take().is_some() {
                        if let Some(reg) = app.analysis_region
                            && ((reg[2] - reg[0]).abs() < 0.015 || (reg[3] - reg[1]).abs() < 0.015)
                        {
                            app.analysis_region = None;
                        }
                        app.refresh_analysis_render(window);
                        cx.notify();
                    }
                    if app.manual_face_drag_start.is_some() {
                        app.commit_manual_face_drag(cx);
                    }
                    if app.tone_curve_drag.take().is_some() {
                        app.finish_edit_drag(window, cx);
                    }
                    if app.speed_edit_drag.take().is_some() && app.speed_edit_held_key.is_none() {
                        app.commit_speed_edit_gesture(window, cx);
                    }
                    if app.active_drag.take().is_some() {
                        app.finish_edit_drag(window, cx);
                    }
                }),
            )
            .when(self.mode == ViewMode::Loupe, |root| {
                root.bg(rgb(0x000000))
                    .child(self.render_loupe_center(cx))
            })
            .when(self.mode != ViewMode::Loupe, |root| {
                root.child(self.render_top_bar(cx))
                    .child(
                        div()
                            .flex_1()
                            .w_full()
                            .flex()
                            .overflow_hidden()
                            .when(self.show_sidebar, |row| {
                                row.child(self.render_workspace_sidebar(cx))
                            })
                            .child(match self.mode {
                                ViewMode::Planning => {
                                    self.render_planning_center(cx).into_any_element()
                                }
                                ViewMode::Browser if self.structure.review.active => {
                                    self.render_metadata_review(cx).into_any_element()
                                }
                                ViewMode::Browser => {
                                    self.render_browser_center(cx).into_any_element()
                                }
                                ViewMode::Loupe => unreachable!(),
                                ViewMode::Caption => {
                                    self.render_caption_center(cx).into_any_element()
                                }
                                ViewMode::Compare => {
                                    self.render_compare_center(cx).into_any_element()
                                }
                                ViewMode::Deliver => {
                                    self.render_deliver_center(cx).into_any_element()
                                }
                                ViewMode::Analysis => {
                                    self.render_analysis_center(cx).into_any_element()
                                }
                                ViewMode::Faces => self.render_faces_center(cx).into_any_element(),
                                ViewMode::Edit => self.render_edit_center(cx).into_any_element(),
                            })
                            .children(self.render_drawer(cx))
                            .when(
                                self.show_inspector
                                    && !matches!(
                                        self.mode,
                                        ViewMode::Planning
                                            | ViewMode::Caption
                                            | ViewMode::Deliver
                                            | ViewMode::Analysis
                                            | ViewMode::Faces
                                    ),
                                |row| {
                                    row.child(match self.mode {
                                        ViewMode::Edit => {
                                            self.render_edit_inspector(cx).into_any_element()
                                        }
                                        ViewMode::Browser
                                        | ViewMode::Loupe
                                        | ViewMode::Compare
                                        | ViewMode::Planning
                                        | ViewMode::Caption
                                        | ViewMode::Deliver
                                        | ViewMode::Analysis
                                        | ViewMode::Faces => {
                                            self.render_metadata_inspector(cx).into_any_element()
                                        }
                                    })
                                },
                            ),
                    )
                    .when(self.mode != ViewMode::Browser || self.photos.is_empty(), |col| {
                        col.child(self.render_status_bar(cx))
                    })
            })
            .children(self.render_toolbar_popover(cx))
            .children(self.render_context_menu(cx))
            .children(self.render_tab_context_menu(cx))
            .children(self.render_deadline_profiles_sheet(cx))
            .children(self.render_face_scan_review_sheet(cx))
            .children(self.render_deadline_modals(cx))
            .children(self.render_name_prompt(cx))
            .children(self.render_activity_popover(window, cx))
            .children(self.render_shortcuts_modal(cx))
            .children(self.render_raw_metadata_modal(cx))
            .children(self.render_c2pa_detail_modal(cx))
            .children(self.render_whats_new_modal(cx))
            .children(self.render_quick_template_modal(cx))
            .children(self.render_conflict_recovery_modal(cx))
            .children(self.render_description_assistant_modal(cx))
            .children(self.render_voice_transcription_modal(cx))
            .children(self.render_video_player_modal(cx))
            .children(self.render_web_import_modal(cx))
            .children(self.render_match_setup_sheet(window, cx))
            .children(self.render_teams_library_sheet(window, cx))
            .children(self.render_person_names_import_sheet(cx))
            .when(crate::perf_log::enabled(), |root| root.child(crate::perf_log::paint_probe()))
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

    #[test]
    fn multi_frame_compare_grid_and_elimination_work() {
        assert_eq!(compare_grid_dims(1), (1, 1));
        assert_eq!(compare_grid_dims(2), (2, 1));
        assert_eq!(compare_grid_dims(3), (3, 1));
        assert_eq!(compare_grid_dims(4), (2, 2));
        assert_eq!(compare_grid_dims(6), (3, 2));
        assert_eq!(compare_grid_dims(9), (3, 3));
        assert_eq!(compare_grid_dims(12), (4, 3));

        let mut frames = vec![10, 11, 12];
        let mut undo = Vec::new();
        assert_eq!(eliminate_compare_frame(&mut frames, &mut undo, 11), Some(12));
        assert_eq!(frames, vec![10, 12]);
        assert_eq!(eliminate_compare_frame(&mut frames, &mut undo, 12), Some(10));
        assert_eq!(frames, vec![10]);
        // Never eliminates the final winning frame
        assert_eq!(eliminate_compare_frame(&mut frames, &mut undo, 10), Some(10));
        assert_eq!(frames, vec![10]);
        // Undo restores the last eliminated frame
        assert_eq!(undo_eliminate_compare_frame(&mut frames, &mut undo), Some(12));
        assert_eq!(frames, vec![10, 12]);
    }

    #[test]
    fn speed_edit_key_mapping_and_drag_math_work() {
        let bare = ShortcutModifiers::default();
        let alt = ShortcutModifiers {
            alt: true,
            ..Default::default()
        };
        let cmd = ShortcutModifiers {
            primary: true,
            ..Default::default()
        };

        assert_eq!(speed_edit_hold_param("q", bare), Some(SliderParam::Exposure));
        assert_eq!(speed_edit_hold_param("y", bare), Some(SliderParam::Temperature));
        assert_eq!(speed_edit_hold_param("l", bare), Some(SliderParam::Clarity));
        assert_eq!(speed_edit_hold_param("n", bare), Some(SliderParam::LumaNR));
        // Never collides with existing bare Edit shortcuts like A (Auto Tone) or R (Reset)
        assert_eq!(speed_edit_hold_param("a", bare), None);
        assert_eq!(speed_edit_hold_param("r", bare), None);
        assert_eq!(speed_edit_hold_param("q", cmd), None);
        // Alt+letter covers the full Speed Edit palette
        assert_eq!(speed_edit_hold_param("h", alt), Some(SliderParam::Highlights));
        assert_eq!(speed_edit_hold_param("s", alt), Some(SliderParam::Shadows));
        assert_eq!(speed_edit_hold_param("r", alt), Some(SliderParam::HighlightRecovery));
        assert_eq!(speed_edit_pinned_param("t"), Some(SliderParam::Temperature));

        // Dragging 240 px on Exposure (-6..6, span 12) moves +6.0 EV; fine mode (Shift) is 4x finer (+1.5 EV)
        let normal = compute_speed_edit_value(SliderParam::Exposure, 0.0, 240.0, false);
        let fine = compute_speed_edit_value(SliderParam::Exposure, 0.0, 240.0, true);
        assert!((normal - 6.0).abs() < 1e-4, "normal={normal}");
        assert!((fine - 1.5).abs() < 1e-4, "fine={fine}");

        // Clamping holds at slider bounds
        let clamped = compute_speed_edit_value(SliderParam::Contrast, 80.0, 400.0, false);
        assert!((clamped - 100.0).abs() < 1e-4);

        // Scroll math moves smoothly in the scroll direction (12.0 span * 80 / 800 = 1.2 EV)
        let scrolled = compute_speed_edit_scroll_value(SliderParam::Exposure, 0.0, 80.0, false);
        assert!((scrolled - 1.2).abs() < 1e-4);
    }

    #[test]
    fn beta10_workspace_tabs_and_focused_sidebar_rules() {
        assert_eq!(ViewMode::Planning.primary_workspace_tab(), Some(PrimaryWorkspaceTab::Planning));
        assert_eq!(ViewMode::Browser.primary_workspace_tab(), Some(PrimaryWorkspaceTab::Organize));
        assert_eq!(ViewMode::Edit.primary_workspace_tab(), Some(PrimaryWorkspaceTab::Develop));
        assert_eq!(ViewMode::Caption.primary_workspace_tab(), Some(PrimaryWorkspaceTab::Review));
        assert_eq!(ViewMode::Deliver.primary_workspace_tab(), Some(PrimaryWorkspaceTab::Deliver));
        assert_eq!(ViewMode::Analysis.primary_workspace_tab(), Some(PrimaryWorkspaceTab::Analysis));
        assert_eq!(ViewMode::Loupe.primary_workspace_tab(), None);
        assert_eq!(ViewMode::Compare.primary_workspace_tab(), None);
        assert_eq!(ViewMode::Faces.primary_workspace_tab(), None);

        // Focused workspaces auto-collapse left sidebar; Planning/Organize/Develop keep it
        assert!(!ViewMode::Planning.uses_focused_workspace());
        assert!(!ViewMode::Browser.uses_focused_workspace());
        assert!(!ViewMode::Edit.uses_focused_workspace());
        assert!(ViewMode::Caption.uses_focused_workspace());
        assert!(ViewMode::Deliver.uses_focused_workspace());
        assert!(ViewMode::Analysis.uses_focused_workspace());
        assert!(ViewMode::Compare.uses_focused_workspace());
    }

    #[test]
    fn beta10_develop_multi_scope_encode_decode_roundtrip() {
        assert_eq!(
            ScopeMode::decode_develop_expanded("waveform,vectorscope"),
            vec![ScopeMode::Waveform, ScopeMode::Vectorscope]
        );
        assert_eq!(ScopeMode::decode_develop_expanded("none"), Vec::<ScopeMode>::new());
        assert_eq!(ScopeMode::encode_develop_expanded(&[]), "none");
        assert_eq!(
            ScopeMode::encode_develop_expanded(&[ScopeMode::Parade, ScopeMode::Waveform]),
            "waveform,parade"
        );
        // SwiftUI spells the set in `ScopeMode.allCases` order; real preferences (2026-12-31)
        // held this value, and Rust rewrote it as "waveform,vectorscope,parade,chromaticity".
        let swift = "waveform,parade,vectorscope,chromaticity";
        assert_eq!(
            ScopeMode::encode_develop_expanded(&ScopeMode::decode_develop_expanded(swift)),
            swift
        );
        assert_eq!(
            ScopeMode::encode_develop_expanded(&[ScopeMode::Chromaticity, ScopeMode::Vectorscope]),
            "vectorscope,chromaticity"
        );
        assert_eq!(
            ScopeMode::decode_develop_order("chromaticity,parade"),
            vec![
                ScopeMode::Chromaticity,
                ScopeMode::Parade,
                ScopeMode::Waveform,
                ScopeMode::Vectorscope,
            ]
        );
    }
}
