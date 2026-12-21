use crate::app::{PhotoApp, SortField};
use crate::face_models::{
    AURAFACE_SPEC, FaceModelKind, NeuralFaceStatus, SCRFD_10G_SPEC, models_dir,
};
use crate::faces::effective_similarity_threshold;
use crate::lightroom::{
    LightroomApplyReport, LightroomCatalog, LightroomImportOptions, LightroomPreviewStats,
    apply_lightroom_catalog, build_lightroom_preview, read_lightroom_catalog,
};
use crate::metadata::{ColorLabel, DigitalSourceType};
use crate::rename::path_file_name;
use crate::shortcuts::{
    CUSTOMIZABLE_COMMANDS, KeyChord, KeyboardLayoutKind, SHORTCUT_GROUPS, ShortcutCategory,
    ShortcutContext, ShortcutModifiers, ShortcutPresetKind, ShortcutProfile,
    export_shortcut_profile_to_path, import_shortcut_profile_from_path, keyboard_rows,
    save_shortcut_profile,
};
use crate::structured_import::{
    MetadataImportMergeMode, StructuredImportPreview, StructuredKeywordList,
    StructuredKeywordNode, StructuredMetadataBatch, build_import_preview, export_app_backup,
    export_structured_keywords_text, import_app_backup, import_structured_keyword_file,
    parse_pm_code_replacements, parse_structured_metadata_file, save_structured_keyword_lists,
};
use crate::templates::{
    FieldApplyMode, MetadataTemplate, app_config_dir, assign_template_shortcut,
    export_templates_to_path, import_templates_from_path, save_custom_variables, save_templates,
};
use crate::ui::icons;
use crate::ui::text_input::{TextFieldBuffer, TextKeyAction};
use gpui::prelude::FluentBuilder;
use gpui::{
    App, Context, ElementId, Entity, FocusHandle, InteractiveElement, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, ParentElement, PathPromptOptions, Render, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Window, WindowControlArea, div, px, rgb,
};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

// Native macOS Settings darkroom palette (matches SwiftUI SettingsView)
const BG_WINDOW: u32 = 0x18181b;
const BG_SIDEBAR: u32 = 0x1d1d21;
const BG_GROUP: u32 = 0x222227;
const BG_CARD: u32 = 0x2a2a30;
const BG_CARD_HOVER: u32 = 0x33333b;
const BG_INPUT: u32 = 0x161619;
const BORDER_HAIRLINE: u32 = 0x2f2f37;
const BORDER_STRONG: u32 = 0x42424d;
const TEXT_PRIMARY: u32 = 0xefeff4;
const TEXT_SECONDARY: u32 = 0xa4a4b2;
const TEXT_MUTED: u32 = 0x727280;
const ACCENT_BLUE: u32 = 0x3b82f6;
const ACCENT_BLUE_DIM: u32 = 0x213659;
const ACCENT_GREEN: u32 = 0x30a46c;
const ACCENT_RED: u32 = 0xe5484d;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    General,
    Metadata,
    Templates,
    Keywords,
    Faces,
    StructuredImport,
    Shortcuts,
}

impl SettingsTab {
    pub const ALL: [Self; 7] = [
        Self::General,
        Self::Metadata,
        Self::Templates,
        Self::Keywords,
        Self::Faces,
        Self::StructuredImport,
        Self::Shortcuts,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Metadata => "Metadata",
            Self::Templates => "Templates",
            Self::Keywords => "Keywords",
            Self::Faces => "Faces & People",
            Self::StructuredImport => "Import & Backup",
            Self::Shortcuts => "Shortcuts",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            Self::General => "Workspace appearance, culling workflow, and startup preferences",
            Self::Metadata => "Default IPTC stamp values and custom {variable} tokens",
            Self::Templates => "Create, organize, and edit reusable IPTC/XMP metadata templates",
            Self::Keywords => "Manage Photo Mechanic & Lightroom hierarchical structured keyword lists",
            Self::Faces => "Face clustering sensitivity and global Known People identity library",
            Self::StructuredImport => "Import Lightroom catalogs (.lrcat), CSV/TSV/JSON metadata, PM codes, and backups",
            Self::Shortcuts => "Search keyboard shortcuts and review assigned Control+1–9 templates",
        }
    }

    pub fn icon(self) -> &'static [u8] {
        match self {
            Self::General => icons::SETTINGS,
            Self::Metadata => icons::META_FILTER_CIRCLE,
            Self::Templates => icons::TEMPLATES,
            Self::Keywords => icons::TAG_LIST,
            Self::Faces => icons::FACE_SCAN,
            Self::StructuredImport => icons::STRUCTURED_DOC,
            Self::Shortcuts => icons::KEYBOARD,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum SettingsInputId {
    // Metadata defaults & custom vars
    DefaultCreator,
    DefaultCopyright,
    DefaultCredit,
    DefaultSource,
    DefaultRights,
    DefaultCaptionWriter,
    NewVarKey,
    NewVarValue,
    // Template Editor
    TplSearch,
    TplName,
    TplHeadline,
    TplDescription,
    TplEvent,
    TplInstructions,
    TplJobId,
    TplAddKeyword,
    TplAddPerson,
    TplCreators,
    TplCopyright,
    TplRights,
    TplCredit,
    TplSource,
    TplCaptionWriter,
    TplCreatorJobTitle,
    TplLocCreatedSubloc,
    TplLocCreatedCity,
    TplLocCreatedState,
    TplLocCreatedCountry,
    TplLocCreatedCode,
    TplLocShownSubloc,
    TplLocShownCity,
    TplLocShownState,
    TplLocShownCountry,
    TplLocShownCode,
    TplGpsLat,
    TplGpsLon,
    TplGeoSearch,
    // Structured Keywords
    KwNewListName,
    KwNewCategory,
    KwNewTag,
    KwSearch,
    // Faces / Known People
    KnownPeopleSearch,
    RenameKnownPerson(u64),
    // Shortcuts search
    ShortcutSearch,
}

/// Independent editable form buffer for the Template Editor so editing a template never
/// disturbs the main window's active photo Metadata Inspector.
#[derive(Debug, Clone)]
struct TemplateEditorBuffers {
    name: TextFieldBuffer,
    headline: TextFieldBuffer,
    description: TextFieldBuffer,
    event: TextFieldBuffer,
    instructions: TextFieldBuffer,
    job_id: TextFieldBuffer,
    add_keyword: TextFieldBuffer,
    add_person: TextFieldBuffer,
    creators: TextFieldBuffer,
    copyright: TextFieldBuffer,
    rights_usage_terms: TextFieldBuffer,
    credit: TextFieldBuffer,
    source: TextFieldBuffer,
    caption_writer: TextFieldBuffer,
    creator_job_title: TextFieldBuffer,
    loc_created_subloc: TextFieldBuffer,
    loc_created_city: TextFieldBuffer,
    loc_created_state: TextFieldBuffer,
    loc_created_country: TextFieldBuffer,
    loc_created_code: TextFieldBuffer,
    loc_shown_subloc: TextFieldBuffer,
    loc_shown_city: TextFieldBuffer,
    loc_shown_state: TextFieldBuffer,
    loc_shown_country: TextFieldBuffer,
    loc_shown_code: TextFieldBuffer,
    gps_lat: TextFieldBuffer,
    gps_lon: TextFieldBuffer,
    geo_search: TextFieldBuffer,
}

impl Default for TemplateEditorBuffers {
    fn default() -> Self {
        Self {
            name: TextFieldBuffer::single_line(""),
            headline: TextFieldBuffer::single_line(""),
            description: TextFieldBuffer::multi_line(""),
            event: TextFieldBuffer::single_line(""),
            instructions: TextFieldBuffer::single_line(""),
            job_id: TextFieldBuffer::single_line(""),
            add_keyword: TextFieldBuffer::single_line(""),
            add_person: TextFieldBuffer::single_line(""),
            creators: TextFieldBuffer::single_line(""),
            copyright: TextFieldBuffer::single_line(""),
            rights_usage_terms: TextFieldBuffer::single_line(""),
            credit: TextFieldBuffer::single_line(""),
            source: TextFieldBuffer::single_line(""),
            caption_writer: TextFieldBuffer::single_line(""),
            creator_job_title: TextFieldBuffer::single_line(""),
            loc_created_subloc: TextFieldBuffer::single_line(""),
            loc_created_city: TextFieldBuffer::single_line(""),
            loc_created_state: TextFieldBuffer::single_line(""),
            loc_created_country: TextFieldBuffer::single_line(""),
            loc_created_code: TextFieldBuffer::single_line(""),
            loc_shown_subloc: TextFieldBuffer::single_line(""),
            loc_shown_city: TextFieldBuffer::single_line(""),
            loc_shown_state: TextFieldBuffer::single_line(""),
            loc_shown_country: TextFieldBuffer::single_line(""),
            loc_shown_code: TextFieldBuffer::single_line(""),
            gps_lat: TextFieldBuffer::single_line(""),
            gps_lon: TextFieldBuffer::single_line(""),
            geo_search: TextFieldBuffer::single_line(""),
        }
    }
}

impl TemplateEditorBuffers {
    fn load_from(&mut self, tpl: &MetadataTemplate) {
        self.name.set_value(&tpl.name);
        self.headline.set_value(&tpl.headline);
        self.description.set_value(&tpl.description);
        self.event.set_value(&tpl.event);
        self.instructions.set_value(&tpl.instructions);
        self.job_id.set_value(&tpl.job_id);
        self.add_keyword.clear();
        self.add_person.clear();
        self.creators.set_value(tpl.creators.join(", "));
        self.copyright.set_value(&tpl.copyright);
        self.rights_usage_terms.set_value(&tpl.rights_usage_terms);
        self.credit.set_value(&tpl.credit);
        self.source.set_value(&tpl.source);
        self.caption_writer.set_value(&tpl.caption_writer);
        self.creator_job_title.set_value(&tpl.creator_job_title);
        self.loc_created_subloc
            .set_value(&tpl.location_created.sublocation);
        self.loc_created_city.set_value(&tpl.location_created.city);
        self.loc_created_state
            .set_value(&tpl.location_created.state);
        self.loc_created_country
            .set_value(&tpl.location_created.country);
        self.loc_created_code
            .set_value(&tpl.location_created.country_code);
        self.loc_shown_subloc
            .set_value(&tpl.location_shown.sublocation);
        self.loc_shown_city.set_value(&tpl.location_shown.city);
        self.loc_shown_state.set_value(&tpl.location_shown.state);
        self.loc_shown_country
            .set_value(&tpl.location_shown.country);
        self.loc_shown_code
            .set_value(&tpl.location_shown.country_code);
        self.gps_lat.set_value(
            tpl.gps_latitude
                .map(|v| format!("{v:.6}"))
                .unwrap_or_default(),
        );
        self.gps_lon.set_value(
            tpl.gps_longitude
                .map(|v| format!("{v:.6}"))
                .unwrap_or_default(),
        );
        self.geo_search.clear();
    }

    fn write_into(&self, tpl: &mut MetadataTemplate) {
        let trimmed_name = self.name.value.trim();
        if !trimmed_name.is_empty() {
            tpl.name = trimmed_name.to_string();
        }
        tpl.headline = self.headline.value.clone();
        tpl.description = self.description.value.clone();
        tpl.event = self.event.value.clone();
        tpl.instructions = self.instructions.value.clone();
        tpl.job_id = self.job_id.value.clone();
        tpl.creators = self
            .creators
            .value
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        tpl.copyright = self.copyright.value.clone();
        tpl.rights_usage_terms = self.rights_usage_terms.value.clone();
        tpl.credit = self.credit.value.clone();
        tpl.source = self.source.value.clone();
        tpl.caption_writer = self.caption_writer.value.clone();
        tpl.creator_job_title = self.creator_job_title.value.clone();
        tpl.location_created.sublocation = self.loc_created_subloc.value.clone();
        tpl.location_created.city = self.loc_created_city.value.clone();
        tpl.location_created.state = self.loc_created_state.value.clone();
        tpl.location_created.country = self.loc_created_country.value.clone();
        tpl.location_created.country_code = self.loc_created_code.value.clone();
        tpl.location_shown.sublocation = self.loc_shown_subloc.value.clone();
        tpl.location_shown.city = self.loc_shown_city.value.clone();
        tpl.location_shown.state = self.loc_shown_state.value.clone();
        tpl.location_shown.country = self.loc_shown_country.value.clone();
        tpl.location_shown.country_code = self.loc_shown_code.value.clone();
        tpl.gps_latitude = self
            .gps_lat
            .value
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && (-90.0..=90.0).contains(v));
        tpl.gps_longitude = self
            .gps_lon
            .value
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && (-180.0..=180.0).contains(v));
    }
}

pub struct SettingsWindow {
    app: Entity<PhotoApp>,
    _app_sub: Subscription,
    focus_handle: FocusHandle,
    active_tab: SettingsTab,
    active_input: Option<SettingsInputId>,
    last_tpl_var_target: SettingsInputId,
    banner_message: Option<(bool, String)>,

    // Metadata defaults buffers
    default_creator_buf: TextFieldBuffer,
    default_copyright_buf: TextFieldBuffer,
    default_credit_buf: TextFieldBuffer,
    default_source_buf: TextFieldBuffer,
    default_rights_buf: TextFieldBuffer,
    default_caption_writer_buf: TextFieldBuffer,
    new_var_key_buf: TextFieldBuffer,
    new_var_val_buf: TextFieldBuffer,

    // Template Editor state
    selected_template_index: usize,
    tpl_search_buf: TextFieldBuffer,
    tpl_buf: TemplateEditorBuffers,
    tpl_show_locations: bool,

    // Structured Keywords state
    selected_kw_list_index: usize,
    kw_new_list_buf: TextFieldBuffer,
    kw_new_cat_buf: TextFieldBuffer,
    kw_new_tag_buf: TextFieldBuffer,
    kw_search_buf: TextFieldBuffer,

    // Faces / Known People state
    known_search_buf: TextFieldBuffer,
    known_rename_buf: TextFieldBuffer,

    // Structured Metadata Import state
    import_batch: Option<StructuredMetadataBatch>,
    import_preview: StructuredImportPreview,
    import_merge_mode: MetadataImportMergeMode,

    // Lightroom Classic Catalog (.lrcat) Import state
    lr_catalog: Option<LightroomCatalog>,
    lr_preview: Option<LightroomPreviewStats>,
    lr_options: LightroomImportOptions,
    lr_busy: bool,
    lr_status_detail: String,
    lr_cancel: Arc<AtomicBool>,
    lr_last_report: Option<LightroomApplyReport>,

    // Shortcuts search & interactive visual keyboard layout map
    shortcut_search_buf: TextFieldBuffer,
    kb_layout: KeyboardLayoutKind,
    kb_context: ShortcutContext,
    kb_mods: ShortcutModifiers,
    kb_selected_key: Option<String>,
    kb_recording_cmd: Option<String>,
}

impl SettingsWindow {
    pub fn new(
        app: Entity<PhotoApp>,
        initial_tab: SettingsTab,
        initial_template_index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);

        let _app_sub = cx.observe(&app, |this, _, cx| {
            this.refresh_import_preview(cx);
            cx.notify();
        });

        let (defaults, sel_tpl_idx, active_tpl) = {
            let a = app.read(cx);
            let idx = initial_template_index
                .unwrap_or(0)
                .min(a.templates.len().saturating_sub(1));
            (a.export_workspace_settings(), idx, a.templates.get(idx).cloned())
        };

        let mut tpl_buf = TemplateEditorBuffers::default();
        if let Some(ref t) = active_tpl {
            tpl_buf.load_from(t);
        }

        Self {
            app,
            _app_sub,
            focus_handle,
            active_tab: initial_tab,
            active_input: None,
            last_tpl_var_target: SettingsInputId::TplDescription,
            banner_message: None,
            default_creator_buf: TextFieldBuffer::single_line(defaults.default_creator),
            default_copyright_buf: TextFieldBuffer::single_line(defaults.default_copyright),
            default_credit_buf: TextFieldBuffer::single_line(defaults.default_credit),
            default_source_buf: TextFieldBuffer::single_line(defaults.default_source),
            default_rights_buf: TextFieldBuffer::single_line(defaults.default_rights_usage_terms),
            default_caption_writer_buf: TextFieldBuffer::single_line(
                defaults.default_caption_writer,
            ),
            new_var_key_buf: TextFieldBuffer::single_line(""),
            new_var_val_buf: TextFieldBuffer::single_line(""),
            selected_template_index: sel_tpl_idx,
            tpl_search_buf: TextFieldBuffer::single_line(""),
            tpl_buf,
            tpl_show_locations: false,
            selected_kw_list_index: 0,
            kw_new_list_buf: TextFieldBuffer::single_line(""),
            kw_new_cat_buf: TextFieldBuffer::single_line(""),
            kw_new_tag_buf: TextFieldBuffer::single_line(""),
            kw_search_buf: TextFieldBuffer::single_line(""),
            known_search_buf: TextFieldBuffer::single_line(""),
            known_rename_buf: TextFieldBuffer::single_line(""),
            import_batch: None,
            import_preview: StructuredImportPreview::default(),
            import_merge_mode: MetadataImportMergeMode::FillEmpty,
            lr_catalog: None,
            lr_preview: None,
            lr_options: LightroomImportOptions::default(),
            lr_busy: false,
            lr_status_detail: String::new(),
            lr_cancel: Arc::new(AtomicBool::new(false)),
            lr_last_report: None,
            shortcut_search_buf: TextFieldBuffer::single_line(""),
            kb_layout: KeyboardLayoutKind::Ansi,
            kb_context: ShortcutContext::Browser,
            kb_mods: ShortcutModifiers::default(),
            kb_selected_key: Some("e".to_string()),
            kb_recording_cmd: None,
        }
    }

    pub fn select_tab(&mut self, tab: SettingsTab, cx: &mut Context<Self>) {
        self.active_tab = tab;
        self.active_input = None;
        if tab == SettingsTab::Templates {
            self.sync_selected_template_into_buffers(cx);
        } else if tab == SettingsTab::StructuredImport {
            self.refresh_import_preview(cx);
        }
        cx.notify();
    }

    pub fn open_template_at(&mut self, idx: usize, cx: &mut Context<Self>) {
        self.active_tab = SettingsTab::Templates;
        self.selected_template_index = idx;
        self.active_input = None;
        self.sync_selected_template_into_buffers(cx);
        cx.notify();
    }

    fn set_banner(&mut self, ok: bool, msg: impl Into<String>) {
        self.banner_message = Some((ok, msg.into()));
    }

    fn sync_selected_template_into_buffers(&mut self, cx: &mut Context<Self>) {
        let tpl = {
            let a = self.app.read(cx);
            if a.templates.is_empty() {
                None
            } else {
                let idx = self.selected_template_index.min(a.templates.len() - 1);
                self.selected_template_index = idx;
                Some(a.templates[idx].clone())
            }
        };
        if let Some(t) = tpl {
            self.tpl_buf.load_from(&t);
        }
    }

    fn commit_template_buffers(&mut self, cx: &mut Context<Self>) {
        let idx = self.selected_template_index;
        let bufs = self.tpl_buf.clone();
        self.app.update(cx, |app, cx| {
            if let Some(tpl) = app.templates.get_mut(idx) {
                bufs.write_into(tpl);
                save_templates(&app.templates);
                cx.notify();
            }
        });
    }

    fn geocode_template_location(&mut self, query: Option<String>, cx: &mut Context<Self>) {
        let tpl_idx = self.selected_template_index;
        if let Some(q) = query {
            let trimmed = q.trim().to_string();
            if trimmed.is_empty() {
                return;
            }
            if let Some((lat, lon)) = crate::geo::parse_lat_lon_pair(&trimmed) {
                self.tpl_buf.gps_lat.set_value(format!("{lat:.6}"));
                self.tpl_buf.gps_lon.set_value(format!("{lon:.6}"));
                self.commit_template_buffers(cx);
                self.geocode_template_location(None, cx);
                return;
            }
            self.set_banner(true, format!("Searching \"{trimmed}\"…"));
            cx.notify();
            cx.spawn(async move |this, cx| {
                let res = cx
                    .background_executor()
                    .spawn(async move { crate::geo::forward_geocode(&trimmed) })
                    .await;
                let _ = this.update(cx, |win, cx| {
                    match res {
                        Ok(Some(geo)) => {
                            if win.selected_template_index == tpl_idx {
                                win.tpl_buf.gps_lat.set_value(format!("{:.6}", geo.lat));
                                win.tpl_buf.gps_lon.set_value(format!("{:.6}", geo.lon));
                                if !geo.sublocation.is_empty() {
                                    win.tpl_buf.loc_created_subloc.set_value(&geo.sublocation);
                                }
                                if !geo.city.is_empty() {
                                    win.tpl_buf.loc_created_city.set_value(&geo.city);
                                }
                                if !geo.state.is_empty() {
                                    win.tpl_buf.loc_created_state.set_value(&geo.state);
                                }
                                if !geo.country.is_empty() {
                                    win.tpl_buf.loc_created_country.set_value(&geo.country);
                                }
                                if !geo.country_code.is_empty() {
                                    win.tpl_buf.loc_created_code.set_value(&geo.country_code);
                                }
                                win.commit_template_buffers(cx);
                            }
                            win.set_banner(true, format!("Geocoded: {}", geo.short_label()));
                        }
                        Ok(None) => {
                            win.set_banner(false, "No geocoding results found");
                        }
                        Err(err) => {
                            win.set_banner(false, format!("Geocode failed: {err}"));
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        } else {
            let lat = self.tpl_buf.gps_lat.value.trim().parse::<f64>().ok();
            let lon = self.tpl_buf.gps_lon.value.trim().parse::<f64>().ok();
            let (Some(lat), Some(lon)) = (lat, lon) else {
                self.set_banner(false, "Enter valid GPS Latitude and Longitude first");
                cx.notify();
                return;
            };
            self.set_banner(true, format!("Reverse geocoding {lat:.4}, {lon:.4}…"));
            cx.notify();
            cx.spawn(async move |this, cx| {
                let res = cx
                    .background_executor()
                    .spawn(async move { crate::geo::reverse_geocode(lat, lon) })
                    .await;
                let _ = this.update(cx, |win, cx| {
                    match res {
                        Ok(geo) => {
                            if win.selected_template_index == tpl_idx {
                                if !geo.sublocation.is_empty() {
                                    win.tpl_buf.loc_created_subloc.set_value(&geo.sublocation);
                                }
                                if !geo.city.is_empty() {
                                    win.tpl_buf.loc_created_city.set_value(&geo.city);
                                }
                                if !geo.state.is_empty() {
                                    win.tpl_buf.loc_created_state.set_value(&geo.state);
                                }
                                if !geo.country.is_empty() {
                                    win.tpl_buf.loc_created_country.set_value(&geo.country);
                                }
                                if !geo.country_code.is_empty() {
                                    win.tpl_buf.loc_created_code.set_value(&geo.country_code);
                                }
                                win.commit_template_buffers(cx);
                            }
                            win.set_banner(true, format!("Reverse geocoded: {}", geo.short_label()));
                        }
                        Err(err) => {
                            win.set_banner(false, format!("Reverse geocode failed: {err}"));
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    fn commit_metadata_defaults(&mut self, cx: &mut Context<Self>) {
        let creator = self.default_creator_buf.value.clone();
        let copyright = self.default_copyright_buf.value.clone();
        let credit = self.default_credit_buf.value.clone();
        let source = self.default_source_buf.value.clone();
        let rights = self.default_rights_buf.value.clone();
        let writer = self.default_caption_writer_buf.value.clone();
        self.app.update(cx, |app, cx| {
            app.default_creator = creator;
            app.default_copyright = copyright;
            app.default_credit = credit;
            app.default_source = source;
            app.default_rights_usage_terms = rights;
            app.default_caption_writer = writer;
            app.save_workspace_settings();
            cx.notify();
        });
    }

    fn refresh_import_preview(&mut self, cx: &Context<Self>) {
        if let Some(ref batch) = self.import_batch {
            let names: Vec<String> = self
                .app
                .read(cx)
                .photos
                .iter()
                .map(|p| p.file_name.clone())
                .collect();
            self.import_preview = build_import_preview(batch, &names);
        }
        if let Some(ref catalog) = self.lr_catalog {
            let cur_dir = self.app.read(cx).current_dir_snapshot();
            self.lr_preview = Some(build_lightroom_preview(catalog, cur_dir.as_deref()));
        }
    }

    fn buffer_mut(&mut self, id: SettingsInputId) -> Option<&mut TextFieldBuffer> {
        match id {
            SettingsInputId::DefaultCreator => Some(&mut self.default_creator_buf),
            SettingsInputId::DefaultCopyright => Some(&mut self.default_copyright_buf),
            SettingsInputId::DefaultCredit => Some(&mut self.default_credit_buf),
            SettingsInputId::DefaultSource => Some(&mut self.default_source_buf),
            SettingsInputId::DefaultRights => Some(&mut self.default_rights_buf),
            SettingsInputId::DefaultCaptionWriter => Some(&mut self.default_caption_writer_buf),
            SettingsInputId::NewVarKey => Some(&mut self.new_var_key_buf),
            SettingsInputId::NewVarValue => Some(&mut self.new_var_val_buf),
            SettingsInputId::TplSearch => Some(&mut self.tpl_search_buf),
            SettingsInputId::TplName => Some(&mut self.tpl_buf.name),
            SettingsInputId::TplHeadline => Some(&mut self.tpl_buf.headline),
            SettingsInputId::TplDescription => Some(&mut self.tpl_buf.description),
            SettingsInputId::TplEvent => Some(&mut self.tpl_buf.event),
            SettingsInputId::TplInstructions => Some(&mut self.tpl_buf.instructions),
            SettingsInputId::TplJobId => Some(&mut self.tpl_buf.job_id),
            SettingsInputId::TplAddKeyword => Some(&mut self.tpl_buf.add_keyword),
            SettingsInputId::TplAddPerson => Some(&mut self.tpl_buf.add_person),
            SettingsInputId::TplCreators => Some(&mut self.tpl_buf.creators),
            SettingsInputId::TplCopyright => Some(&mut self.tpl_buf.copyright),
            SettingsInputId::TplRights => Some(&mut self.tpl_buf.rights_usage_terms),
            SettingsInputId::TplCredit => Some(&mut self.tpl_buf.credit),
            SettingsInputId::TplSource => Some(&mut self.tpl_buf.source),
            SettingsInputId::TplCaptionWriter => Some(&mut self.tpl_buf.caption_writer),
            SettingsInputId::TplCreatorJobTitle => Some(&mut self.tpl_buf.creator_job_title),
            SettingsInputId::TplLocCreatedSubloc => Some(&mut self.tpl_buf.loc_created_subloc),
            SettingsInputId::TplLocCreatedCity => Some(&mut self.tpl_buf.loc_created_city),
            SettingsInputId::TplLocCreatedState => Some(&mut self.tpl_buf.loc_created_state),
            SettingsInputId::TplLocCreatedCountry => Some(&mut self.tpl_buf.loc_created_country),
            SettingsInputId::TplLocCreatedCode => Some(&mut self.tpl_buf.loc_created_code),
            SettingsInputId::TplLocShownSubloc => Some(&mut self.tpl_buf.loc_shown_subloc),
            SettingsInputId::TplLocShownCity => Some(&mut self.tpl_buf.loc_shown_city),
            SettingsInputId::TplLocShownState => Some(&mut self.tpl_buf.loc_shown_state),
            SettingsInputId::TplLocShownCountry => Some(&mut self.tpl_buf.loc_shown_country),
            SettingsInputId::TplLocShownCode => Some(&mut self.tpl_buf.loc_shown_code),
            SettingsInputId::TplGpsLat => Some(&mut self.tpl_buf.gps_lat),
            SettingsInputId::TplGpsLon => Some(&mut self.tpl_buf.gps_lon),
            SettingsInputId::TplGeoSearch => Some(&mut self.tpl_buf.geo_search),
            SettingsInputId::KwNewListName => Some(&mut self.kw_new_list_buf),
            SettingsInputId::KwNewCategory => Some(&mut self.kw_new_cat_buf),
            SettingsInputId::KwNewTag => Some(&mut self.kw_new_tag_buf),
            SettingsInputId::KwSearch => Some(&mut self.kw_search_buf),
            SettingsInputId::KnownPeopleSearch => Some(&mut self.known_search_buf),
            SettingsInputId::RenameKnownPerson(_) => Some(&mut self.known_rename_buf),
            SettingsInputId::ShortcutSearch => Some(&mut self.shortcut_search_buf),
        }
    }

    fn is_template_field(id: SettingsInputId) -> bool {
        matches!(
            id,
            SettingsInputId::TplName
                | SettingsInputId::TplHeadline
                | SettingsInputId::TplDescription
                | SettingsInputId::TplEvent
                | SettingsInputId::TplInstructions
                | SettingsInputId::TplJobId
                | SettingsInputId::TplCreators
                | SettingsInputId::TplCopyright
                | SettingsInputId::TplRights
                | SettingsInputId::TplCredit
                | SettingsInputId::TplSource
                | SettingsInputId::TplCaptionWriter
                | SettingsInputId::TplCreatorJobTitle
                | SettingsInputId::TplLocCreatedSubloc
                | SettingsInputId::TplLocCreatedCity
                | SettingsInputId::TplLocCreatedState
                | SettingsInputId::TplLocCreatedCountry
                | SettingsInputId::TplLocCreatedCode
                | SettingsInputId::TplLocShownSubloc
                | SettingsInputId::TplLocShownCity
                | SettingsInputId::TplLocShownState
                | SettingsInputId::TplLocShownCountry
                | SettingsInputId::TplLocShownCode
                | SettingsInputId::TplGpsLat
                | SettingsInputId::TplGpsLon
        )
    }

    fn is_default_meta_field(id: SettingsInputId) -> bool {
        matches!(
            id,
            SettingsInputId::DefaultCreator
                | SettingsInputId::DefaultCopyright
                | SettingsInputId::DefaultCredit
                | SettingsInputId::DefaultSource
                | SettingsInputId::DefaultRights
                | SettingsInputId::DefaultCaptionWriter
        )
    }

    fn handle_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let cmd = event.keystroke.modifiers.platform || event.keystroke.modifiers.control;
        let key = event.keystroke.key.as_str();

        // Live keystroke recording mode for custom command rebinding
        if let Some(cmd_id) = self.kb_recording_cmd.clone() {
            if key == "escape" {
                self.kb_recording_cmd = None;
                self.set_banner(true, "Cancelled shortcut recording");
                cx.notify();
                return;
            }
            // Ignore bare modifier keys while user prepares chord
            if matches!(
                key,
                "shift" | "control" | "alt" | "platform" | "super" | "meta" | "capslock"
            ) {
                return;
            }
            #[cfg(target_os = "macos")]
            let primary_mod = event.keystroke.modifiers.platform;
            #[cfg(not(target_os = "macos"))]
            let primary_mod = event.keystroke.modifiers.control || event.keystroke.modifiers.platform;
            #[cfg(target_os = "macos")]
            let ctrl_mod = event.keystroke.modifiers.control;
            #[cfg(not(target_os = "macos"))]
            let ctrl_mod = false;

            let chord = KeyChord::new(
                key,
                primary_mod,
                ctrl_mod,
                event.keystroke.modifiers.shift,
                event.keystroke.modifiers.alt,
            );
            let mut prof = self.app.read(cx).shortcut_profile.clone();
            match prof.set_command_binding(&cmd_id, chord.clone()) {
                Ok(()) => {
                    save_shortcut_profile(&prof);
                    self.app.update(cx, |a, cx| {
                        a.shortcut_profile = prof;
                        cx.notify();
                    });
                    self.kb_selected_key = Some(chord.key.clone());
                    self.kb_mods = ShortcutModifiers {
                        primary: chord.primary,
                        control: chord.control,
                        shift: chord.shift,
                        alt: chord.alt,
                    };
                    self.set_banner(
                        true,
                        format!("Bound '{cmd_id}' to {}", chord.display_label()),
                    );
                }
                Err(msg) => {
                    self.set_banner(false, msg);
                }
            }
            self.kb_recording_cmd = None;
            cx.notify();
            return;
        }

        // Cmd/Ctrl+W closes Settings window cleanly
        if cmd && key.eq_ignore_ascii_case("w") {
            window.remove_window();
            return;
        }

        if let Some(field) = self.active_input {
            let clip = cx.read_from_clipboard().and_then(|c| c.text());
            let mut pending_clip = None;
            let action = if let Some(buf) = self.buffer_mut(field) {
                buf.handle_key(event, clip, |item| pending_clip = Some(item))
            } else {
                TextKeyAction::Ignored
            };
            if let Some(item) = pending_clip {
                cx.write_to_clipboard(item);
            }
            match action {
                TextKeyAction::Changed => {
                    if Self::is_template_field(field) {
                        self.commit_template_buffers(cx);
                    } else if Self::is_default_meta_field(field) {
                        self.commit_metadata_defaults(cx);
                    }
                    cx.notify();
                }
                TextKeyAction::Submit | TextKeyAction::SubmitAndNext { .. } => {
                    self.handle_submit(field, cx);
                    cx.notify();
                }
                TextKeyAction::Cancel => {
                    self.active_input = None;
                    cx.notify();
                }
                TextKeyAction::Tab(_) => {
                    self.active_input = None;
                    cx.notify();
                }
                TextKeyAction::Ignored => {}
            }
            return;
        }

        if key == "escape" {
            window.remove_window();
        }
    }

    fn handle_submit(&mut self, field: SettingsInputId, cx: &mut Context<Self>) {
        match field {
            SettingsInputId::NewVarKey | SettingsInputId::NewVarValue => {
                let k = self.new_var_key_buf.value.trim().to_string();
                let v = self.new_var_val_buf.value.trim().to_string();
                if !k.is_empty() && !v.is_empty() {
                    self.app.update(cx, |app, cx| {
                        app.custom_vars.insert(k.clone(), v.clone());
                        save_custom_variables(&app.custom_vars);
                        cx.notify();
                    });
                    self.new_var_key_buf.clear();
                    self.new_var_val_buf.clear();
                    self.set_banner(true, format!("Saved custom variable {{{k}}} = {v}"));
                }
            }
            SettingsInputId::TplGeoSearch => {
                let q = self.tpl_buf.geo_search.value.clone();
                self.geocode_template_location(Some(q), cx);
            }
            SettingsInputId::TplAddKeyword => {
                let tag = self.tpl_buf.add_keyword.value.trim().to_string();
                if !tag.is_empty() {
                    let idx = self.selected_template_index;
                    self.app.update(cx, |app, cx| {
                        if let Some(tpl) = app.templates.get_mut(idx) {
                            for part in tag.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                                if !tpl
                                    .keywords
                                    .iter()
                                    .any(|k| k.eq_ignore_ascii_case(part))
                                {
                                    tpl.keywords.push(part.to_string());
                                }
                            }
                            save_templates(&app.templates);
                            cx.notify();
                        }
                    });
                    self.tpl_buf.add_keyword.clear();
                }
            }
            SettingsInputId::TplAddPerson => {
                let person = self.tpl_buf.add_person.value.trim().to_string();
                if !person.is_empty() {
                    let idx = self.selected_template_index;
                    self.app.update(cx, |app, cx| {
                        if let Some(tpl) = app.templates.get_mut(idx) {
                            for part in person.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                                if !tpl
                                    .person_shown
                                    .iter()
                                    .any(|p| p.eq_ignore_ascii_case(part))
                                {
                                    tpl.person_shown.push(part.to_string());
                                }
                            }
                            save_templates(&app.templates);
                            cx.notify();
                        }
                    });
                    self.tpl_buf.add_person.clear();
                }
            }
            SettingsInputId::KwNewListName => {
                let name = self.kw_new_list_buf.value.trim().to_string();
                if !name.is_empty() {
                    let slug: String = name
                        .chars()
                        .map(|c| {
                            if c.is_ascii_alphanumeric() {
                                c.to_ascii_lowercase()
                            } else {
                                '-'
                            }
                        })
                        .collect();
                    let new_idx = self.app.update(cx, |app, cx| {
                        app.structured_keyword_lists.push(StructuredKeywordList {
                            id: format!("custom-{}", slug.trim_matches('-')),
                            name: name.clone(),
                            enabled: true,
                            source_format: "custom".to_string(),
                            nodes: Vec::new(),
                        });
                        save_structured_keyword_lists(&app.structured_keyword_lists);
                        cx.notify();
                        app.structured_keyword_lists.len().saturating_sub(1)
                    });
                    self.selected_kw_list_index = new_idx;
                    self.kw_new_list_buf.clear();
                    self.set_banner(true, format!("Created structured keyword list '{name}'"));
                }
            }
            SettingsInputId::KwNewCategory | SettingsInputId::KwNewTag => {
                let cat_name = self.kw_new_cat_buf.value.trim().to_string();
                let tag_name = self.kw_new_tag_buf.value.trim().to_string();
                let list_idx = self.selected_kw_list_index;
                if !cat_name.is_empty() || !tag_name.is_empty() {
                    self.app.update(cx, |app, cx| {
                        if let Some(list) = app.structured_keyword_lists.get_mut(list_idx) {
                            if !cat_name.is_empty() {
                                if let Some(cat_node) = list
                                    .nodes
                                    .iter_mut()
                                    .find(|n| n.name.eq_ignore_ascii_case(&cat_name))
                                {
                                    if !tag_name.is_empty()
                                        && !cat_node
                                            .children
                                            .iter()
                                            .any(|c| c.name.eq_ignore_ascii_case(&tag_name))
                                    {
                                        cat_node.children.push(StructuredKeywordNode {
                                            name: tag_name.clone(),
                                            ..Default::default()
                                        });
                                    }
                                } else {
                                    let mut node = StructuredKeywordNode {
                                        name: cat_name.clone(),
                                        non_exportable: false,
                                        synonyms: Vec::new(),
                                        children: Vec::new(),
                                    };
                                    if !tag_name.is_empty() {
                                        node.children.push(StructuredKeywordNode {
                                            name: tag_name.clone(),
                                            ..Default::default()
                                        });
                                    }
                                    list.nodes.push(node);
                                }
                            } else if !tag_name.is_empty() {
                                list.nodes.push(StructuredKeywordNode {
                                    name: tag_name.clone(),
                                    ..Default::default()
                                });
                            }
                            save_structured_keyword_lists(&app.structured_keyword_lists);
                            cx.notify();
                        }
                    });
                    self.kw_new_tag_buf.clear();
                    self.set_banner(true, "Added structured keyword entry");
                }
            }
            SettingsInputId::RenameKnownPerson(pid) => {
                let new_name = self.known_rename_buf.value.trim().to_string();
                if !new_name.is_empty() {
                    self.app.update(cx, |app, cx| {
                        if app.known_people.rename_person(pid, &new_name) {
                            app.known_people.save();
                            cx.notify();
                        }
                    });
                    self.set_banner(true, format!("Renamed Known Person to '{new_name}'"));
                }
                self.active_input = None;
            }
            _ => {
                if Self::is_template_field(field) {
                    self.commit_template_buffers(cx);
                } else if Self::is_default_meta_field(field) {
                    self.commit_metadata_defaults(cx);
                }
                self.active_input = None;
            }
        }
    }

    fn insert_var_into_template(&mut self, token: &str, cx: &mut Context<Self>) {
        let target = match self.active_input {
            Some(id) if Self::is_template_field(id) => id,
            _ => self.last_tpl_var_target,
        };
        if let Some(buf) = self.buffer_mut(target) {
            buf.insert_str(token);
        }
        self.active_input = Some(target);
        self.commit_template_buffers(cx);
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // File Dialog Actions (Structured Keywords, Structured Metadata, Backups)
    // -----------------------------------------------------------------------

    fn pick_structured_keyword_file(&mut self, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Import Photo Mechanic / Lightroom Structured Keywords (.txt or .json)".into()),
        });
        let app_handle = self.app.clone();
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await {
                let mut imported_lists = Vec::new();
                let mut last_err = None;
                for p in paths {
                    match import_structured_keyword_file(&p) {
                        Ok(lists) => imported_lists.extend(lists),
                        Err(e) => last_err = Some(format!("{}: {e}", path_file_name(&p))),
                    }
                }
                if !imported_lists.is_empty() {
                    let count = imported_lists.len();
                    let nodes: usize = imported_lists.iter().map(|l| l.count_nodes()).sum();
                    let new_idx = app_handle.update(cx, |app, cx| {
                        for list in imported_lists {
                            if let Some(existing) = app
                                .structured_keyword_lists
                                .iter_mut()
                                .find(|l| l.name.eq_ignore_ascii_case(&list.name))
                            {
                                *existing = list;
                            } else {
                                app.structured_keyword_lists.push(list);
                            }
                        }
                        save_structured_keyword_lists(&app.structured_keyword_lists);
                        app.status_message = format!(
                            "Imported {count} structured keyword list(s) ({nodes} nodes)"
                        );
                        cx.notify();
                        app.structured_keyword_lists.len().saturating_sub(1)
                    });
                    let _ = this.update(cx, |win, cx| {
                        win.selected_kw_list_index = new_idx;
                        win.set_banner(
                            true,
                            format!("Imported {count} structured keyword list(s) ({nodes} terms)"),
                        );
                        cx.notify();
                    });
                } else if let Some(err) = last_err {
                    let _ = this.update(cx, |win, cx| {
                        win.set_banner(false, format!("Keyword import failed: {err}"));
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }

    fn export_selected_keyword_list(&mut self, cx: &mut Context<Self>) {
        let list_opt = self
            .app
            .read(cx)
            .structured_keyword_lists
            .get(self.selected_kw_list_index)
            .cloned();
        let Some(list) = list_opt else { return };
        let dir = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let suggested = format!("{}.txt", list.name.replace(' ', "_"));
        let receiver = cx.prompt_for_new_path(&dir, Some(&suggested));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(path))) = receiver.await {
                let text = export_structured_keywords_text(&list);
                let res = std::fs::write(&path, text);
                let _ = this.update(cx, |win, cx| {
                    match res {
                        Ok(()) => win.set_banner(
                            true,
                            format!("Exported '{}' to {}", list.name, path_file_name(&path)),
                        ),
                        Err(e) => win.set_banner(false, format!("Export failed: {e}")),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn pick_lightroom_catalog_file(&mut self, cx: &mut Context<Self>) {
        if self.lr_busy {
            return;
        }
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Select Lightroom Classic Catalog (.lrcat)".into()),
        });
        let app_handle = self.app.clone();
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await
                && let Some(path) = paths.into_iter().next()
            {
                let cur_dir = app_handle.read_with(cx, |app, _| app.current_dir_snapshot());
                let _ = this.update(cx, |win, cx| {
                    win.lr_busy = true;
                    win.lr_last_report = None;
                    win.lr_status_detail = format!("Reading {}…", path_file_name(&path));
                    cx.notify();
                });

                let read_res = cx
                    .background_executor()
                    .spawn(async move {
                        let catalog = read_lightroom_catalog(&path)?;
                        let preview = build_lightroom_preview(&catalog, cur_dir.as_deref());
                        Ok::<(LightroomCatalog, LightroomPreviewStats), anyhow::Error>((
                            catalog, preview,
                        ))
                    })
                    .await;

                let _ = this.update(cx, |win, cx| {
                    win.lr_busy = false;
                    win.lr_status_detail.clear();
                    match read_res {
                        Ok((catalog, preview)) => {
                            let msg = format!(
                                "Loaded {} — {} photo(s) on disk ({} missing), {} keyword terms",
                                preview.catalog_name,
                                preview.matched_on_disk,
                                preview.missing_on_disk,
                                preview.keyword_tree_nodes
                            );
                            win.lr_catalog = Some(catalog);
                            win.lr_preview = Some(preview);
                            win.set_banner(true, msg);
                        }
                        Err(err) => {
                            win.set_banner(false, format!("Could not read Lightroom catalog: {err}"));
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn apply_lightroom_catalog_import(&mut self, cx: &mut Context<Self>) {
        if self.lr_busy {
            return;
        }
        let Some(catalog) = self.lr_catalog.clone() else {
            return;
        };
        let opts = self.lr_options.clone();
        let cur_dir = self.app.read(cx).current_dir_snapshot();
        let cancel = Arc::new(AtomicBool::new(false));
        self.lr_cancel = Arc::clone(&cancel);
        self.lr_busy = true;
        self.lr_last_report = None;
        self.lr_status_detail = format!("Importing {}…", catalog.catalog_name);
        cx.notify();

        let app_handle = self.app.clone();
        cx.spawn(async move |this, cx| {
            let cat_bg = catalog.clone();
            let opts_bg = opts.clone();
            let dir_bg = cur_dir.clone();
            let mut report = cx
                .background_executor()
                .spawn(async move {
                    apply_lightroom_catalog(&cat_bg, &opts_bg, dir_bg.as_deref(), &cancel)
                })
                .await;

            let _ = app_handle.update(cx, |app, cx| {
                app.finalize_lightroom_import(&catalog, &opts, &mut report, cx);
            });

            let _ = this.update(cx, |win, cx| {
                win.lr_busy = false;
                win.lr_status_detail.clear();
                let banner = if report.cancelled {
                    format!(
                        "Lightroom import cancelled — {} photo(s) updated before stop",
                        report.photos_updated
                    )
                } else {
                    format!(
                        "Lightroom import complete: {} updated, {} unchanged, {} keyword terms, {} favorite(s) added",
                        report.photos_updated,
                        report.photos_skipped_unchanged,
                        report.keyword_nodes_imported,
                        report.favorites_added
                    )
                };
                win.set_banner(report.photos_failed == 0 && !report.cancelled, banner);
                win.lr_last_report = Some(report);
                cx.notify();
            });
        })
        .detach();
    }

    fn cancel_lightroom_import(&mut self, cx: &mut Context<Self>) {
        self.lr_cancel.store(true, Ordering::Relaxed);
        self.lr_status_detail = "Cancelling Lightroom import…".to_string();
        cx.notify();
    }

    fn pick_structured_metadata_file(&mut self, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Select Structured Metadata File (CSV, TSV, or JSON)".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await
                && let Some(path) = paths.into_iter().next()
            {
                let parsed = parse_structured_metadata_file(&path);
                let _ = this.update(cx, |win, cx| {
                    match parsed {
                        Ok(batch) => {
                            let rows = batch.rows.len();
                            let fmt = batch.format_label.clone();
                            win.import_batch = Some(batch);
                            win.refresh_import_preview(cx);
                            let matched = win.import_preview.matched.len();
                            win.set_banner(
                                true,
                                format!("Loaded {rows} rows ({fmt}) — {matched} photo(s) matched in current folder"),
                            );
                        }
                        Err(e) => {
                            win.set_banner(false, format!("Could not parse metadata file: {e}"));
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn apply_structured_metadata_import(&mut self, cx: &mut Context<Self>) {
        let Some(batch) = self.import_batch.clone() else {
            return;
        };
        let preview = self.import_preview.clone();
        let mode = self.import_merge_mode;
        if preview.matched.is_empty() {
            self.set_banner(false, "No matching photos in the currently open folder.");
            cx.notify();
            return;
        }
        let updated = self.app.update(cx, |app, cx| {
            app.apply_structured_metadata_batch(&batch, &preview, mode, cx)
        });
        self.set_banner(
            true,
            format!("Imported structured metadata and saved IPTC/XMP for {updated} photo(s)"),
        );
        cx.notify();
    }

    fn pick_pm_code_replacements_file(&mut self, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import Photo Mechanic Code Replacement File (.txt)".into()),
        });
        let app_handle = self.app.clone();
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await
                && let Some(path) = paths.into_iter().next()
            {
                let res = std::fs::read_to_string(&path).map(|t| parse_pm_code_replacements(&t));
                match res {
                    Ok(map) if !map.is_empty() => {
                        let count = map.len();
                        let _ = app_handle.update(cx, |app, cx| {
                            for (k, v) in map {
                                app.custom_vars.insert(k, v);
                            }
                            save_custom_variables(&app.custom_vars);
                            app.status_message =
                                format!("Imported {count} Photo Mechanic code replacement(s)");
                            cx.notify();
                        });
                        let _ = this.update(cx, |win, cx| {
                            win.set_banner(
                                true,
                                format!("Imported {count} code replacement(s) into Custom Variables"),
                            );
                            cx.notify();
                        });
                    }
                    Ok(_) => {
                        let _ = this.update(cx, |win, cx| {
                            win.set_banner(
                                false,
                                "No tab-separated code\\tvalue entries found in file",
                            );
                            cx.notify();
                        });
                    }
                    Err(e) => {
                        let _ = this.update(cx, |win, cx| {
                            win.set_banner(false, format!("Failed to read file: {e}"));
                            cx.notify();
                        });
                    }
                }
            }
        })
        .detach();
    }

    fn export_full_backup(&mut self, cx: &mut Context<Self>) {
        let bundle = self.app.read(cx).build_app_backup_bundle();
        let dir = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let receiver = cx.prompt_for_new_path(&dir, Some("aagedal-photo-agent.apabackup.json"));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(path))) = receiver.await {
                let res = export_app_backup(&path, &bundle);
                let _ = this.update(cx, |win, cx| {
                    match res {
                        Ok(()) => win.set_banner(
                            true,
                            format!("Exported complete library backup to {}", path_file_name(&path)),
                        ),
                        Err(e) => win.set_banner(false, format!("Backup export failed: {e}")),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn import_full_backup(&mut self, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Restore Complete Library Backup (.apabackup.json)".into()),
        });
        let app_handle = self.app.clone();
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await
                && let Some(path) = paths.into_iter().next()
            {
                match import_app_backup(&path) {
                    Ok(bundle) => {
                        let tpl_n = bundle.templates.len();
                        let kw_n = bundle.structured_keyword_lists.len();
                        let people_n = bundle.known_people.people.len();
                        let _ = app_handle.update(cx, |app, cx| {
                            app.restore_app_backup_bundle(bundle, cx);
                        });
                        let _ = this.update(cx, |win, cx| {
                            win.sync_selected_template_into_buffers(cx);
                            win.set_banner(
                                true,
                                format!("Restored backup: {tpl_n} templates, {kw_n} keyword lists, {people_n} known people"),
                            );
                            cx.notify();
                        });
                    }
                    Err(e) => {
                        let _ = this.update(cx, |win, cx| {
                            win.set_banner(false, format!("Backup restore failed: {e}"));
                            cx.notify();
                        });
                    }
                }
            }
        })
        .detach();
    }

    // -----------------------------------------------------------------------
    // Shared SwiftUI-Style Form Primitives
    // -----------------------------------------------------------------------

    fn render_input(
        &self,
        id: SettingsInputId,
        buf: &TextFieldBuffer,
        placeholder: &'static str,
        multiline: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let focused = self.active_input == Some(id);
        let empty = buf.value.is_empty();
        div()
            .id(ElementId::Name(SharedString::from(format!("set-in-{id:?}"))))
            .w_full()
            .min_h(if multiline { px(68.0) } else { px(28.0) })
            .px_2p5()
            .py_1()
            .rounded_md()
            .bg(rgb(BG_INPUT))
            .border_1()
            .border_color(if focused {
                rgb(ACCENT_BLUE)
            } else {
                rgb(BORDER_HAIRLINE)
            })
            .hover(|s| {
                s.border_color(if focused {
                    rgb(ACCENT_BLUE)
                } else {
                    rgb(BORDER_STRONG)
                })
            })
            .cursor_text()
            .text_xs()
            .text_color(if empty && !focused {
                rgb(TEXT_MUTED)
            } else {
                rgb(TEXT_PRIMARY)
            })
            .overflow_hidden()
            .when(!multiline, |d| d.flex().items_center().whitespace_nowrap())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |win, _, _, cx| {
                    win.active_input = Some(id);
                    if Self::is_template_field(id) {
                        win.last_tpl_var_target = id;
                    }
                    cx.notify();
                }),
            )
            .child(if empty && !focused {
                placeholder.to_string()
            } else {
                buf.display_with_caret(focused)
            })
    }

    fn render_toggle_row(
        &self,
        id: &'static str,
        title: &'static str,
        subtitle: &'static str,
        checked: bool,
        on_toggle: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .py_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(rgb(TEXT_PRIMARY))
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(TEXT_MUTED))
                            .child(subtitle),
                    ),
            )
            // macOS-style sliding toggle pill
            .child(
                div()
                    .id(id)
                    .w(px(36.0))
                    .h(px(20.0))
                    .rounded_full()
                    .p(px(2.0))
                    .flex()
                    .items_center()
                    .when(checked, |d| d.justify_end())
                    .when(!checked, |d| d.justify_start())
                    .bg(if checked {
                        rgb(ACCENT_BLUE)
                    } else {
                        rgb(0x3a3a44)
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |win, _, _, cx| {
                        on_toggle(win, cx);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .size(px(16.0))
                            .rounded_full()
                            .bg(rgb(0xffffff)),
                    ),
            )
    }

    fn render_group_card(&self, title: &'static str) -> gpui::Div {
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_1p5()
            .child(
                div()
                    .px_1()
                    .text_size(px(11.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(title),
            )
    }

    fn card_body() -> gpui::Div {
        div()
            .w_full()
            .px_3p5()
            .py_2()
            .rounded_lg()
            .bg(rgb(BG_GROUP))
            .border_1()
            .border_color(rgb(BORDER_HAIRLINE))
            .flex()
            .flex_col()
    }

    fn hairline() -> gpui::Div {
        div().w_full().h(px(1.0)).bg(rgb(BORDER_HAIRLINE))
    }

    // -----------------------------------------------------------------------
    // Tab 1: General
    // -----------------------------------------------------------------------

    fn render_general_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let app_ref = self.app.read(cx);
        let thumb_fill = app_ref.thumb_fill;
        let show_filename = app_ref.show_filename;
        let show_format_badge = app_ref.show_format_badge;
        let pair_raw_jpeg = app_ref.pair_raw_jpeg;
        let auto_advance = app_ref.auto_advance;
        let auto_save_metadata = app_ref.auto_save_metadata;
        let show_sidebar = app_ref.show_sidebar;
        let show_inspector = app_ref.show_inspector;
        let show_face_bar = app_ref.show_face_bar;
        let reopen_last = app_ref.reopen_last_folder;
        let sort_field = app_ref.sort_field;
        let sort_asc = app_ref.sort_ascending;
        let config_dir_str = app_config_dir().to_string_lossy().to_string();

        div()
            .flex()
            .flex_col()
            .gap_4()
            // Browser & Thumbnails
            .child(
                self.render_group_card("Browser Grid & Thumbnails").child(
                    Self::card_body()
                        .child(self.render_toggle_row(
                            "set-thumb-fill",
                            "Crop Thumbnails to Fill Square",
                            "Fill grid cells edge-to-edge instead of preserving full aspect ratio",
                            thumb_fill,
                            |win, cx| {
                                win.app.update(cx, |a, cx| {
                                    a.thumb_fill = !a.thumb_fill;
                                    a.save_workspace_settings();
                                    cx.notify();
                                });
                            },
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "set-show-filename",
                            "Show Filenames Below Thumbnails",
                            "Display file names under each card in Browser Grid",
                            show_filename,
                            |win, cx| {
                                win.app.update(cx, |a, cx| {
                                    a.show_filename = !a.show_filename;
                                    a.save_workspace_settings();
                                    cx.notify();
                                });
                            },
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "set-show-fmt",
                            "Show Format Badge (CR3 / NEF / JPG)",
                            "Show subtle file format pill on thumbnail corners",
                            show_format_badge,
                            |win, cx| {
                                win.app.update(cx, |a, cx| {
                                    a.show_format_badge = !a.show_format_badge;
                                    a.save_workspace_settings();
                                    cx.notify();
                                });
                            },
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "set-pair-raw",
                            "Pair RAW + JPEG Files",
                            "Stack matching RAW and JPEG captures into one grid item",
                            pair_raw_jpeg,
                            |win, cx| {
                                win.app.update(cx, |a, cx| {
                                    a.pair_raw_jpeg = !a.pair_raw_jpeg;
                                    a.save_workspace_settings();
                                    cx.notify();
                                });
                            },
                            cx,
                        )),
                ),
            )
            // Culling & Workflow
            .child(
                self.render_group_card("Culling & Metadata Workflow").child(
                    Self::card_body()
                        .child(self.render_toggle_row(
                            "set-auto-adv",
                            "Auto-Advance After Rating or Labeling",
                            "Automatically move to the next photo after pressing 0–9 (Photo Mechanic style)",
                            auto_advance,
                            |win, cx| {
                                win.app.update(cx, |a, cx| {
                                    a.auto_advance = !a.auto_advance;
                                    a.save_workspace_settings();
                                    cx.notify();
                                });
                            },
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "set-auto-save",
                            "Auto-Save Metadata When Switching Photos",
                            "Persist modified IPTC/XMP fields automatically when selecting another photo",
                            auto_save_metadata,
                            |win, cx| {
                                win.app.update(cx, |a, cx| {
                                    a.auto_save_metadata = !a.auto_save_metadata;
                                    a.save_workspace_settings();
                                    cx.notify();
                                });
                            },
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(
                            div()
                                .py_2()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .child("Default Sort Order"),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(rgb(TEXT_MUTED))
                                                .child("Controls how newly opened folders are sorted"),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .children(
                                            [
                                                SortField::Name,
                                                SortField::Date,
                                                SortField::DateAdded,
                                                SortField::Rating,
                                                SortField::Size,
                                            ]
                                            .into_iter()
                                            .map(|sf| {
                                                let active = sort_field == sf;
                                                div()
                                                    .id(ElementId::Name(SharedString::from(
                                                        format!("set-sf-{sf:?}"),
                                                    )))
                                                    .px_2()
                                                    .py(px(3.0))
                                                    .rounded_sm()
                                                    .bg(if active {
                                                        rgb(ACCENT_BLUE)
                                                    } else {
                                                        rgb(BG_CARD)
                                                    })
                                                    .hover(|s| {
                                                        s.bg(if active {
                                                            rgb(ACCENT_BLUE)
                                                        } else {
                                                            rgb(BG_CARD_HOVER)
                                                        })
                                                    })
                                                    .text_size(px(11.0))
                                                    .text_color(if active {
                                                        rgb(0xffffff)
                                                    } else {
                                                        rgb(TEXT_SECONDARY)
                                                    })
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |win, _, _, cx| {
                                                        win.app.update(cx, |a, cx| {
                                                            a.sort_field = sf;
                                                            a.save_workspace_settings();
                                                            cx.notify();
                                                        });
                                                    }))
                                                    .child(sf.label())
                                            }),
                                        )
                                        .child(
                                            div()
                                                .id("set-sort-dir")
                                                .px_2()
                                                .py(px(3.0))
                                                .rounded_sm()
                                                .bg(rgb(BG_CARD))
                                                .border_1()
                                                .border_color(rgb(BORDER_HAIRLINE))
                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                .text_size(px(11.0))
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|win, _, _, cx| {
                                                    win.app.update(cx, |a, cx| {
                                                        a.sort_ascending = !a.sort_ascending;
                                                        a.save_workspace_settings();
                                                        cx.notify();
                                                    });
                                                }))
                                                .child(if sort_asc { "↑ Asc" } else { "↓ Desc" }),
                                        ),
                                ),
                        ),
                ),
            )
            // Panels & Startup
            .child(
                self.render_group_card("Panels & Storage").child(
                    Self::card_body()
                        .child(self.render_toggle_row(
                            "set-reopen-last",
                            "Reopen Last Folder on Launch",
                            "Automatically load your most recent shoot directory when launching",
                            reopen_last,
                            |win, cx| {
                                win.app.update(cx, |a, cx| {
                                    a.reopen_last_folder = !a.reopen_last_folder;
                                    a.save_workspace_settings();
                                    cx.notify();
                                });
                            },
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "set-show-sidebar",
                            "Show Left Sidebar",
                            "Favorites, mounted volumes, activity monitor, and live scopes",
                            show_sidebar,
                            |win, cx| {
                                win.app.update(cx, |a, cx| {
                                    a.show_sidebar = !a.show_sidebar;
                                    a.save_workspace_settings();
                                    cx.notify();
                                });
                            },
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "set-show-inspector",
                            "Show Right Inspector",
                            "IPTC/XMP Metadata Inspector in Browser/Loupe and Develop sliders in Edit",
                            show_inspector,
                            |win, cx| {
                                win.app.update(cx, |a, cx| {
                                    a.show_inspector = !a.show_inspector;
                                    a.save_workspace_settings();
                                    cx.notify();
                                });
                            },
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "set-show-face-bar",
                            "Show Face Strip Above Browser Grid",
                            "Quick horizontal face group bar with inline naming and filtering",
                            show_face_bar,
                            |win, cx| {
                                win.app.update(cx, |a, cx| {
                                    a.show_face_bar = !a.show_face_bar;
                                    a.save_workspace_settings();
                                    cx.notify();
                                });
                            },
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(
                            div()
                                .py_2()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .child("Configuration & Library Folder"),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(rgb(TEXT_MUTED))
                                                .overflow_hidden()
                                                .whitespace_nowrap()
                                                .child(config_dir_str),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("set-open-cfg")
                                        .px_2p5()
                                        .py_1()
                                        .rounded_md()
                                        .bg(rgb(BG_CARD))
                                        .border_1()
                                        .border_color(rgb(BORDER_HAIRLINE))
                                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                        .text_xs()
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|win, _, _, cx| {
                                            let dir = app_config_dir();
                                            let _ = std::fs::create_dir_all(&dir);
                                            #[cfg(target_os = "macos")]
                                            let _ = std::process::Command::new("open").arg(&dir).spawn();
                                            #[cfg(target_os = "linux")]
                                            let _ = std::process::Command::new("xdg-open").arg(&dir).spawn();
                                            win.set_banner(true, "Opened configuration directory");
                                            cx.notify();
                                        }))
                                        .child("Reveal Folder"),
                                ),
                        ),
                ),
            )
    }

    // -----------------------------------------------------------------------
    // Tab 2: Metadata Defaults & Custom Variables
    // -----------------------------------------------------------------------

    fn render_metadata_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let app_ref = self.app.read(cx);
        let default_dst = app_ref.default_digital_source_type;
        let sel_count = app_ref.selected_indices.len();
        let show_ed_extra = app_ref.show_inspector_editorial_extra;
        let show_contact = app_ref.show_inspector_contact;
        let show_loc_created = app_ref.show_inspector_loc_created;
        let show_loc_shown = app_ref.show_inspector_loc_shown;
        let custom_vars: Vec<(String, String)> = app_ref
            .custom_vars
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();

        let labeled_row = |label: &'static str, input: gpui::AnyElement| {
            div()
                .flex()
                .items_center()
                .gap_3()
                .py_1p5()
                .child(
                    div()
                        .w(px(148.0))
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(label),
                )
                .child(div().flex_1().child(input))
        };

        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                self.render_group_card("Visible Metadata Inspector Groups")
                    .child(
                        Self::card_body().child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap_2()
                                .py_1()
                                .children([
                                    ("vis-ed-extra", "Editorial & Wire Details", show_ed_extra, 0u8),
                                    ("vis-contact", "Creator Contact Info", show_contact, 1u8),
                                    ("vis-loc-created", "Location Created", show_loc_created, 2u8),
                                    ("vis-loc-shown", "Location Shown", show_loc_shown, 3u8),
                                ].into_iter().map(|(id, label, on, which)| {
                                    div()
                                        .id(id)
                                        .px_2p5()
                                        .py_1()
                                        .rounded_md()
                                        .bg(if on { rgb(ACCENT_BLUE_DIM) } else { rgb(BG_CARD) })
                                        .border_1()
                                        .border_color(if on {
                                            rgb(ACCENT_BLUE)
                                        } else {
                                            rgb(BORDER_HAIRLINE)
                                        })
                                        .text_xs()
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.app.update(cx, |a, cx| {
                                                match which {
                                                    0 => a.show_inspector_editorial_extra = !a.show_inspector_editorial_extra,
                                                    1 => a.show_inspector_contact = !a.show_inspector_contact,
                                                    2 => a.show_inspector_loc_created = !a.show_inspector_loc_created,
                                                    _ => a.show_inspector_loc_shown = !a.show_inspector_loc_shown,
                                                }
                                                a.save_workspace_settings();
                                                cx.notify();
                                            });
                                            cx.notify();
                                        }))
                                        .child(if on {
                                            format!("✓ {label}")
                                        } else {
                                            label.to_string()
                                        })
                                })),
                        ),
                    ),
            )
            .child(
                self.render_group_card("Default Editorial Stamp").child(
                    Self::card_body()
                        .child(labeled_row(
                            "Default Creator",
                            self.render_input(
                                SettingsInputId::DefaultCreator,
                                &self.default_creator_buf,
                                "e.g. Truls Aagedal",
                                false,
                                cx,
                            )
                            .into_any_element(),
                        ))
                        .child(Self::hairline())
                        .child(labeled_row(
                            "Default Copyright",
                            self.render_input(
                                SettingsInputId::DefaultCopyright,
                                &self.default_copyright_buf,
                                "e.g. © {year} {creator} / {agency}",
                                false,
                                cx,
                            )
                            .into_any_element(),
                        ))
                        .child(Self::hairline())
                        .child(labeled_row(
                            "Credit Line",
                            self.render_input(
                                SettingsInputId::DefaultCredit,
                                &self.default_credit_buf,
                                "e.g. Editorial Desk / Agency",
                                false,
                                cx,
                            )
                            .into_any_element(),
                        ))
                        .child(Self::hairline())
                        .child(labeled_row(
                            "Source",
                            self.render_input(
                                SettingsInputId::DefaultSource,
                                &self.default_source_buf,
                                "e.g. Staff Photographer",
                                false,
                                cx,
                            )
                            .into_any_element(),
                        ))
                        .child(Self::hairline())
                        .child(labeled_row(
                            "Rights Usage Terms",
                            self.render_input(
                                SettingsInputId::DefaultRights,
                                &self.default_rights_buf,
                                "e.g. Editorial use only",
                                false,
                                cx,
                            )
                            .into_any_element(),
                        ))
                        .child(Self::hairline())
                        .child(labeled_row(
                            "Caption Writer",
                            self.render_input(
                                SettingsInputId::DefaultCaptionWriter,
                                &self.default_caption_writer_buf,
                                "Initials or full name",
                                false,
                                cx,
                            )
                            .into_any_element(),
                        ))
                        .child(Self::hairline())
                        .child(
                            div()
                                .py_2()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .child(
                                    div()
                                        .w(px(148.0))
                                        .flex_shrink_0()
                                        .text_xs()
                                        .text_color(rgb(TEXT_SECONDARY))
                                        .child("Digital Source Type"),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .flex()
                                        .flex_wrap()
                                        .gap_1()
                                        .children(DigitalSourceType::ALL.into_iter().map(|dst| {
                                            let active = default_dst == dst;
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "set-def-dst-{dst:?}"
                                                ))))
                                                .px_2()
                                                .py(px(3.0))
                                                .rounded_sm()
                                                .bg(if active {
                                                    rgb(ACCENT_BLUE)
                                                } else {
                                                    rgb(BG_CARD)
                                                })
                                                .hover(|s| {
                                                    s.bg(if active {
                                                        rgb(ACCENT_BLUE)
                                                    } else {
                                                        rgb(BG_CARD_HOVER)
                                                    })
                                                })
                                                .text_size(px(10.5))
                                                .text_color(if active {
                                                    rgb(0xffffff)
                                                } else {
                                                    rgb(TEXT_SECONDARY)
                                                })
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |win, _, _, cx| {
                                                    win.app.update(cx, |a, cx| {
                                                        a.default_digital_source_type = dst;
                                                        a.save_workspace_settings();
                                                        cx.notify();
                                                    });
                                                }))
                                                .child(dst.label())
                                        })),
                                ),
                        )
                        .child(Self::hairline())
                        .child(
                            div()
                                .pt_2()
                                .pb_1()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(rgb(TEXT_MUTED))
                                        .child("Stamp fills blank creator/rights fields on selected photos without erasing captions."),
                                )
                                .child(
                                    div()
                                        .id("btn-stamp-defaults")
                                        .px_3()
                                        .py_1p5()
                                        .rounded_md()
                                        .bg(rgb(ACCENT_BLUE))
                                        .hover(|s| s.bg(rgb(0x2563eb)))
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(rgb(0xffffff))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|win, _, _, cx| {
                                            let n = win.app.update(cx, |a, cx| {
                                                a.stamp_metadata_defaults_to_selection(cx)
                                            });
                                            win.set_banner(
                                                true,
                                                format!("Stamped default IPTC fields onto {n} photo(s)"),
                                            );
                                            cx.notify();
                                        }))
                                        .child(format!("Stamp onto {sel_count} Selected")),
                                ),
                        ),
                ),
            )
            // Custom Variables
            .child(
                self.render_group_card("Custom {Variables}").child(
                    Self::card_body()
                        .gap_2()
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(rgb(TEXT_MUTED))
                                .child("Use {key} or {key|fallback} in templates, captions, rename recipes, and export filenames."),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(div().w(px(160.0)).child(self.render_input(
                                    SettingsInputId::NewVarKey,
                                    &self.new_var_key_buf,
                                    "variable key (e.g. agency)",
                                    false,
                                    cx,
                                )))
                                .child(div().flex_1().child(self.render_input(
                                    SettingsInputId::NewVarValue,
                                    &self.new_var_val_buf,
                                    "replacement value (Enter to save)",
                                    false,
                                    cx,
                                )))
                                .child(
                                    div()
                                        .id("set-add-var")
                                        .px_3()
                                        .py_1p5()
                                        .rounded_md()
                                        .bg(rgb(ACCENT_BLUE))
                                        .hover(|s| s.bg(rgb(0x2563eb)))
                                        .text_xs()
                                        .text_color(rgb(0xffffff))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|win, _, _, cx| {
                                            win.handle_submit(SettingsInputId::NewVarValue, cx);
                                            cx.notify();
                                        }))
                                        .child("+ Add"),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .children(custom_vars.into_iter().map(|(k, v)| {
                                    let k_rm = k.clone();
                                    div()
                                        .px_2p5()
                                        .py_1p5()
                                        .rounded_md()
                                        .bg(rgb(BG_CARD))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_3()
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .px_1p5()
                                                        .py(px(1.0))
                                                        .rounded_sm()
                                                        .bg(rgb(ACCENT_BLUE_DIM))
                                                        .text_xs()
                                                        .text_color(rgb(0x93c5fd))
                                                        .child(format!("{{{k}}}")),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .child(v),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "set-rm-var-{k}"
                                                ))))
                                                .px_1p5()
                                                .text_xs()
                                                .text_color(rgb(TEXT_MUTED))
                                                .hover(|s| s.text_color(rgb(ACCENT_RED)))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |win, _, _, cx| {
                                                    win.app.update(cx, |a, cx| {
                                                        a.custom_vars.remove(&k_rm);
                                                        save_custom_variables(&a.custom_vars);
                                                        cx.notify();
                                                    });
                                                }))
                                                .child("×"),
                                        )
                                })),
                        ),
                ),
            )
    }

    fn render_mode_pill(
        &self,
        id: &'static str,
        current: FieldApplyMode,
        on_set: impl Fn(&mut Self, FieldApplyMode, &mut Context<Self>) + Copy + 'static,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .rounded_md()
            .bg(rgb(BG_INPUT))
            .p(px(2.0))
            .gap(px(2.0))
            .border_1()
            .border_color(rgb(BORDER_HAIRLINE))
            .children(
                [
                    (FieldApplyMode::Replace, "Replace"),
                    (FieldApplyMode::Append, "Append"),
                    (FieldApplyMode::SkipIfEmpty, "Keep"),
                ]
                .into_iter()
                .map(|(m, lbl)| {
                    let active = current == m;
                    div()
                        .id(ElementId::Name(SharedString::from(format!("{id}-{m:?}"))))
                        .px_2()
                        .py(px(2.0))
                        .rounded_sm()
                        .bg(if active {
                            rgb(ACCENT_BLUE)
                        } else {
                            rgb(BG_INPUT)
                        })
                        .text_size(px(10.0))
                        .text_color(if active {
                            rgb(0xffffff)
                        } else {
                            rgb(TEXT_MUTED)
                        })
                        .cursor_pointer()
                        .on_click(cx.listener(move |win, _, _, cx| {
                            on_set(win, m, cx);
                            cx.notify();
                        }))
                        .child(lbl)
                }),
            )
    }

    // -----------------------------------------------------------------------
    // Tab 3: Full Spacious Master-Detail Metadata Template Editor
    // -----------------------------------------------------------------------

    fn render_templates_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (templates, sel_count, live_preview) = {
            let a = self.app.read(cx);
            let tpls = a.templates.clone();
            let sel = a.selected_indices.len();
            let preview = tpls.get(self.selected_template_index).map(|t| {
                (
                    a.resolve_preview_for_primary(&t.headline),
                    a.resolve_preview_for_primary(&t.description),
                    a.resolve_preview_for_primary(&t.copyright),
                )
            });
            (tpls, sel, preview)
        };

        let tpl_count = templates.len();
        let active_idx = if tpl_count == 0 {
            0
        } else {
            self.selected_template_index.min(tpl_count - 1)
        };
        let active_tpl = templates.get(active_idx).cloned();
        let q = self.tpl_search_buf.value.trim().to_ascii_lowercase();

        let used_slots: Vec<u8> = templates
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != active_idx)
            .filter_map(|(_, t)| t.shortcut_slot)
            .collect();

        // Quick variable tokens for inline insertion inside the Template Editor
        let quick_vars = [
            "{dateCaptured:YYYY-MM-DD}",
            "{city}",
            "{country}",
            "{sublocation}",
            "{persons}",
            "{personsLeftToRight}",
            "{creator}",
            "{agency}",
            "{event}",
            "{camera}",
            "{year}",
            "{seq:3}",
        ];

        div()
            .flex_1()
            .min_h(px(520.0))
            .flex()
            .gap_3p5()
            // LEFT MASTER LIST
            .child(
                div()
                    .w(px(228.0))
                    .flex_shrink_0()
                    .rounded_lg()
                    .bg(rgb(BG_GROUP))
                    .border_1()
                    .border_color(rgb(BORDER_HAIRLINE))
                    .p_2p5()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(self.render_input(
                        SettingsInputId::TplSearch,
                        &self.tpl_search_buf,
                        "Filter templates…",
                        false,
                        cx,
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .id("tpl-ed-new")
                                    .flex_1()
                                    .py_1()
                                    .rounded_md()
                                    .bg(rgb(ACCENT_BLUE))
                                    .hover(|s| s.bg(rgb(0x2563eb)))
                                    .flex()
                                    .justify_center()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(rgb(0xffffff))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|win, _, _, cx| {
                                        let new_idx = win.app.update(cx, |a, cx| {
                                            let n = a.templates.len() + 1;
                                            a.templates.push(MetadataTemplate {
                                                name: format!("Untitled Template {n}"),
                                                append_keywords: true,
                                                append_persons: true,
                                                digital_source_type: DigitalSourceType::DigitalCapture,
                                                ..Default::default()
                                            });
                                            save_templates(&a.templates);
                                            cx.notify();
                                            a.templates.len() - 1
                                        });
                                        win.selected_template_index = new_idx;
                                        win.sync_selected_template_into_buffers(cx);
                                        win.active_input = Some(SettingsInputId::TplName);
                                        cx.notify();
                                    }))
                                    .child("+ New"),
                            )
                            .child(
                                div()
                                    .id("tpl-ed-from-photo")
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .bg(rgb(BG_CARD))
                                    .border_1()
                                    .border_color(rgb(BORDER_HAIRLINE))
                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                    .text_xs()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|win, _, _, cx| {
                                        let new_idx = win.app.update(cx, |a, cx| {
                                            let snap = a.active_photo_metadata_snapshot();
                                            let n = a.templates.len() + 1;
                                            let mut tpl = MetadataTemplate::from_metadata(
                                                format!("From Photo {n}"),
                                                &snap,
                                            );
                                            tpl.append_keywords = true;
                                            tpl.append_persons = true;
                                            a.templates.push(tpl);
                                            save_templates(&a.templates);
                                            cx.notify();
                                            a.templates.len() - 1
                                        });
                                        win.selected_template_index = new_idx;
                                        win.sync_selected_template_into_buffers(cx);
                                        win.set_banner(true, "Created template from active photo metadata");
                                        cx.notify();
                                    }))
                                    .child("From Photo"),
                            ),
                    )
                    // Template List
                    .child(
                        div()
                            .id("tpl-master-list")
                            .flex_1()
                            .min_h(px(320.0))
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .children(templates.iter().enumerate().filter_map(|(i, tpl)| {
                                if !q.is_empty()
                                    && !tpl.name.to_ascii_lowercase().contains(&q)
                                    && !tpl.headline.to_ascii_lowercase().contains(&q)
                                {
                                    return None;
                                }
                                let selected = i == active_idx;
                                let slot = tpl.shortcut_slot;
                                Some(
                                    div()
                                        .id(ElementId::Name(SharedString::from(format!(
                                            "tpl-row-{i}"
                                        ))))
                                        .px_2()
                                        .py_1p5()
                                        .rounded_md()
                                        .bg(if selected {
                                            rgb(ACCENT_BLUE_DIM)
                                        } else {
                                            rgb(BG_GROUP)
                                        })
                                        .border_1()
                                        .border_color(if selected {
                                            rgb(ACCENT_BLUE)
                                        } else {
                                            rgb(BG_GROUP)
                                        })
                                        .hover(|s| {
                                            s.bg(if selected {
                                                rgb(ACCENT_BLUE_DIM)
                                            } else {
                                                rgb(BG_CARD)
                                            })
                                        })
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_1p5()
                                        .on_click(cx.listener(move |win, _, _, cx| {
                                            win.selected_template_index = i;
                                            win.active_input = None;
                                            win.sync_selected_template_into_buffers(cx);
                                            cx.notify();
                                        }))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .flex()
                                                .flex_col()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(if selected {
                                                            gpui::FontWeight::SEMIBOLD
                                                        } else {
                                                            gpui::FontWeight::MEDIUM
                                                        })
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .overflow_hidden()
                                                        .whitespace_nowrap()
                                                        .child(tpl.name.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(10.0))
                                                        .text_color(rgb(TEXT_MUTED))
                                                        .overflow_hidden()
                                                        .whitespace_nowrap()
                                                        .child(if !tpl.headline.is_empty() {
                                                            tpl.headline.clone()
                                                        } else if !tpl.keywords.is_empty() {
                                                            format!("{} keywords", tpl.keywords.len())
                                                        } else {
                                                            "Metadata fields".to_string()
                                                        }),
                                                ),
                                        )
                                        .when_some(slot, |r, s| {
                                            r.child(
                                                div()
                                                    .px_1p5()
                                                    .py(px(1.0))
                                                    .rounded_sm()
                                                    .bg(rgb(0x1b2d4a))
                                                    .text_size(px(10.0))
                                                    .text_color(rgb(0x93c5fd))
                                                    .child(format!("⌃{s}")),
                                            )
                                        }),
                                )
                            })),
                    )
                    // Footer Import / Export / Reorder
                    .child(Self::hairline())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_1()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        div()
                                            .id("tpl-ed-import")
                                            .px_2()
                                            .py(px(3.0))
                                            .rounded_sm()
                                            .bg(rgb(BG_CARD))
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .text_size(px(10.5))
                                            .text_color(rgb(0x93c5fd))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|win, _, _, cx| {
                                                let receiver = cx.prompt_for_paths(PathPromptOptions {
                                                    files: true,
                                                    directories: false,
                                                    multiple: false,
                                                    prompt: Some("Import Templates JSON".into()),
                                                });
                                                let app_h = win.app.clone();
                                                cx.spawn(async move |this, cx| {
                                                    if let Ok(Ok(Some(paths))) = receiver.await
                                                        && let Some(p) = paths.into_iter().next()
                                                    {
                                                        match import_templates_from_path(&p) {
                                                            Ok((imp, vars)) => {
                                                                let n = imp.len();
                                                                let _ = app_h.update(cx, |a, cx| {
                                                                    for t in imp {
                                                                        if let Some(ex) = a.templates.iter_mut().find(|x| x.name.eq_ignore_ascii_case(&t.name)) {
                                                                            *ex = t;
                                                                        } else {
                                                                            a.templates.push(t);
                                                                        }
                                                                    }
                                                                    save_templates(&a.templates);
                                                                    if let Some(vm) = vars {
                                                                        for (k, v) in vm {
                                                                            a.custom_vars.entry(k).or_insert(v);
                                                                        }
                                                                        save_custom_variables(&a.custom_vars);
                                                                    }
                                                                    cx.notify();
                                                                });
                                                                let _ = this.update(cx, |w, cx| {
                                                                    w.sync_selected_template_into_buffers(cx);
                                                                    w.set_banner(true, format!("Imported {n} template(s)"));
                                                                    cx.notify();
                                                                });
                                                            }
                                                            Err(e) => {
                                                                let _ = this.update(cx, |w, cx| {
                                                                    w.set_banner(false, format!("Import failed: {e}"));
                                                                    cx.notify();
                                                                });
                                                            }
                                                        }
                                                    }
                                                })
                                                .detach();
                                            }))
                                            .child("Import"),
                                    )
                                    .child(
                                        div()
                                            .id("tpl-ed-export")
                                            .px_2()
                                            .py(px(3.0))
                                            .rounded_sm()
                                            .bg(rgb(BG_CARD))
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .text_size(px(10.5))
                                            .text_color(rgb(0x93c5fd))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|win, _, _, cx| {
                                                let (tpls, vars) = {
                                                    let a = win.app.read(cx);
                                                    (a.templates.clone(), a.custom_vars.clone())
                                                };
                                                let dir = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
                                                let receiver = cx.prompt_for_new_path(&dir, Some("apa-templates.json"));
                                                cx.spawn(async move |this, cx| {
                                                    if let Ok(Ok(Some(p))) = receiver.await {
                                                        let res = export_templates_to_path(&p, &tpls, &vars);
                                                        let _ = this.update(cx, |w, cx| {
                                                            match res {
                                                                Ok(()) => w.set_banner(true, format!("Exported {} templates", tpls.len())),
                                                                Err(e) => w.set_banner(false, format!("Export failed: {e}")),
                                                            }
                                                            cx.notify();
                                                        });
                                                    }
                                                })
                                                .detach();
                                            }))
                                            .child("Export"),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .when(active_idx > 0, |r| {
                                        r.child(
                                            div()
                                                .id("tpl-ed-up")
                                                .px_1p5()
                                                .py(px(2.0))
                                                .rounded_sm()
                                                .bg(rgb(BG_CARD))
                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                .text_size(px(10.0))
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |win, _, _, cx| {
                                                    win.app.update(cx, |a, cx| {
                                                        if active_idx > 0 && active_idx < a.templates.len() {
                                                            a.templates.swap(active_idx - 1, active_idx);
                                                            save_templates(&a.templates);
                                                            cx.notify();
                                                        }
                                                    });
                                                    win.selected_template_index = active_idx - 1;
                                                    cx.notify();
                                                }))
                                                .child("▲"),
                                        )
                                    })
                                    .when(active_idx + 1 < tpl_count, |r| {
                                        r.child(
                                            div()
                                                .id("tpl-ed-dn")
                                                .px_1p5()
                                                .py(px(2.0))
                                                .rounded_sm()
                                                .bg(rgb(BG_CARD))
                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                .text_size(px(10.0))
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |win, _, _, cx| {
                                                    win.app.update(cx, |a, cx| {
                                                        if active_idx + 1 < a.templates.len() {
                                                            a.templates.swap(active_idx, active_idx + 1);
                                                            save_templates(&a.templates);
                                                            cx.notify();
                                                        }
                                                    });
                                                    win.selected_template_index = active_idx + 1;
                                                    cx.notify();
                                                }))
                                                .child("▼"),
                                        )
                                    }),
                            ),
                    ),
            )
            // RIGHT DETAIL TEMPLATE EDITOR
            .child(if let Some(tpl) = active_tpl {
                let assigned_slot = tpl.shortcut_slot;
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_3()
                    // Template Header Bar (Name + Duplicate/Delete + Apply)
                    .child(
                        Self::card_body()
                            .gap_2p5()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(div().flex_1().child(self.render_input(
                                        SettingsInputId::TplName,
                                        &self.tpl_buf.name,
                                        "Template Name",
                                        false,
                                        cx,
                                    )))
                                    .child(
                                        div()
                                            .id("tpl-ed-dup")
                                            .px_2p5()
                                            .py_1()
                                            .rounded_md()
                                            .bg(rgb(BG_CARD))
                                            .border_1()
                                            .border_color(rgb(BORDER_HAIRLINE))
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .text_xs()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |win, _, _, cx| {
                                                let new_idx = win.app.update(cx, |a, cx| {
                                                    if let Some(mut copy) = a.templates.get(active_idx).cloned() {
                                                        copy.name = format!("{} Copy", copy.name);
                                                        copy.shortcut_slot = None;
                                                        a.templates.push(copy);
                                                        save_templates(&a.templates);
                                                        cx.notify();
                                                        return Some(a.templates.len() - 1);
                                                    }
                                                    None
                                                });
                                                if let Some(ni) = new_idx {
                                                    win.selected_template_index = ni;
                                                    win.sync_selected_template_into_buffers(cx);
                                                    cx.notify();
                                                }
                                            }))
                                            .child("Duplicate"),
                                    )
                                    .child(
                                        div()
                                            .id("tpl-ed-apply-now")
                                            .px_3()
                                            .py_1()
                                            .rounded_md()
                                            .bg(rgb(ACCENT_BLUE))
                                            .hover(|s| s.bg(rgb(0x2563eb)))
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(rgb(0xffffff))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |win, _, _, cx| {
                                                win.app.update(cx, |a, cx| {
                                                    a.apply_template_to_selection(active_idx, cx);
                                                });
                                                win.set_banner(
                                                    true,
                                                    format!("Applied template to {sel_count} selected photo(s)"),
                                                );
                                                cx.notify();
                                            }))
                                            .child(format!("Apply to {sel_count}")),
                                    )
                                    .child(
                                        div()
                                            .id("tpl-ed-del")
                                            .px_2()
                                            .py_1()
                                            .rounded_md()
                                            .bg(rgb(0x361d22))
                                            .border_1()
                                            .border_color(rgb(0x6b2530))
                                            .hover(|s| s.bg(rgb(0x4c222a)))
                                            .text_xs()
                                            .text_color(rgb(0xfca5a5))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |win, _, _, cx| {
                                                win.app.update(cx, |a, cx| {
                                                    if active_idx < a.templates.len() {
                                                        a.templates.remove(active_idx);
                                                        save_templates(&a.templates);
                                                        cx.notify();
                                                    }
                                                });
                                                win.selected_template_index =
                                                    active_idx.saturating_sub(1);
                                                win.sync_selected_template_into_buffers(cx);
                                                cx.notify();
                                            }))
                                            .child("Delete"),
                                    ),
                            )
                            // Shortcut slot picker (None, ⌃1..⌃9)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .child("Quick-Apply Shortcut:"),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(3.0))
                                            .child(
                                                div()
                                                    .id("tpl-slot-none")
                                                    .px_2()
                                                    .py(px(2.0))
                                                    .rounded_sm()
                                                    .bg(if assigned_slot.is_none() {
                                                        rgb(ACCENT_BLUE)
                                                    } else {
                                                        rgb(BG_CARD)
                                                    })
                                                    .text_size(px(10.5))
                                                    .text_color(if assigned_slot.is_none() {
                                                        rgb(0xffffff)
                                                    } else {
                                                        rgb(TEXT_MUTED)
                                                    })
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |win, _, _, cx| {
                                                        win.app.update(cx, |a, cx| {
                                                            assign_template_shortcut(
                                                                &mut a.templates,
                                                                active_idx,
                                                                None,
                                                            );
                                                            save_templates(&a.templates);
                                                            cx.notify();
                                                        });
                                                    }))
                                                    .child("None"),
                                            )
                                            .children((1u8..=9).map(|s| {
                                                let is_this = assigned_slot == Some(s);
                                                let taken = used_slots.contains(&s);
                                                div()
                                                    .id(ElementId::Name(SharedString::from(
                                                        format!("tpl-slot-ed-{s}"),
                                                    )))
                                                    .px_1p5()
                                                    .py(px(2.0))
                                                    .rounded_sm()
                                                    .bg(if is_this {
                                                        rgb(ACCENT_BLUE)
                                                    } else if taken {
                                                        rgb(0x28233a)
                                                    } else {
                                                        rgb(BG_CARD)
                                                    })
                                                    .hover(|st| st.bg(rgb(ACCENT_BLUE)))
                                                    .text_size(px(10.5))
                                                    .text_color(if is_this {
                                                        rgb(0xffffff)
                                                    } else if taken {
                                                        rgb(0xc4b5fd)
                                                    } else {
                                                        rgb(TEXT_SECONDARY)
                                                    })
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |win, _, _, cx| {
                                                        win.app.update(cx, |a, cx| {
                                                            assign_template_shortcut(
                                                                &mut a.templates,
                                                                active_idx,
                                                                Some(s),
                                                            );
                                                            save_templates(&a.templates);
                                                            cx.notify();
                                                        });
                                                    }))
                                                    .child(format!("⌃{s}"))
                                            })),
                                    ),
                            ),
                    )
                    // Inline Variable Insertion Chips
                    .child(
                        div()
                            .px_2p5()
                            .py_2()
                            .rounded_lg()
                            .bg(rgb(0x1b2230))
                            .border_1()
                            .border_color(rgb(0x2c3d5e))
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(0x93c5fd))
                                    .child("Insert {Variable} into Focused Field:"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_1()
                                    .children(quick_vars.into_iter().enumerate().map(|(vi, tok)| {
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "tpl-qvar-{vi}"
                                            ))))
                                            .px_1p5()
                                            .py(px(2.0))
                                            .rounded_sm()
                                            .bg(rgb(0x22304a))
                                            .hover(|s| s.bg(rgb(0x2d4368)))
                                            .text_size(px(10.5))
                                            .text_color(rgb(0xdbeafe))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |win, _, _, cx| {
                                                win.insert_var_into_template(tok, cx);
                                            }))
                                            .child(tok)
                                    })),
                            ),
                    )
                    // Editorial & Caption Card
                    .child(
                        self.render_group_card("Editorial & Caption").child(
                            Self::card_body()
                                .gap_2()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .child("Headline"),
                                        )
                                        .child(self.render_mode_pill(
                                            "tpl-hl-mode",
                                            tpl.headline_mode,
                                            move |win, m, cx| {
                                                win.app.update(cx, |a, cx| {
                                                    if let Some(t) = a.templates.get_mut(active_idx) {
                                                        t.headline_mode = m;
                                                        save_templates(&a.templates);
                                                        cx.notify();
                                                    }
                                                });
                                            },
                                            cx,
                                        )),
                                )
                                .child(self.render_input(
                                    SettingsInputId::TplHeadline,
                                    &self.tpl_buf.headline,
                                    "Headline (supports {event}, {city}, {dateCaptured:YYYY-MM-DD})",
                                    false,
                                    cx,
                                ))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .child("Description / Caption"),
                                        )
                                        .child(self.render_mode_pill(
                                            "tpl-desc-mode",
                                            tpl.description_mode,
                                            move |win, m, cx| {
                                                win.app.update(cx, |a, cx| {
                                                    if let Some(t) = a.templates.get_mut(active_idx) {
                                                        t.description_mode = m;
                                                        save_templates(&a.templates);
                                                        cx.notify();
                                                    }
                                                });
                                            },
                                            cx,
                                        )),
                                )
                                .child(self.render_input(
                                    SettingsInputId::TplDescription,
                                    &self.tpl_buf.description,
                                    "{dateCaptured:YYYY-MM-DD}, {city}: {personsLeftToRight}. Photo: {creator} / {agency}",
                                    true,
                                    cx,
                                ))
                                .child(
                                    div()
                                        .flex()
                                        .gap_2()
                                        .child(
                                            div()
                                                .flex_1()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .text_size(px(11.0))
                                                        .text_color(rgb(TEXT_MUTED))
                                                        .child("Event"),
                                                )
                                                .child(self.render_input(
                                                    SettingsInputId::TplEvent,
                                                    &self.tpl_buf.event,
                                                    "Event name",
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
                                                        .text_size(px(11.0))
                                                        .text_color(rgb(TEXT_MUTED))
                                                        .child("Job ID"),
                                                )
                                                .child(self.render_input(
                                                    SettingsInputId::TplJobId,
                                                    &self.tpl_buf.job_id,
                                                    "Assignment / Job ID",
                                                    false,
                                                    cx,
                                                )),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(rgb(TEXT_MUTED))
                                                .child("Special Instructions"),
                                        )
                                        .child(self.render_input(
                                            SettingsInputId::TplInstructions,
                                            &self.tpl_buf.instructions,
                                            "Embargo or desk instructions",
                                            false,
                                            cx,
                                        )),
                                ),
                        ),
                    )
                    // Keywords & People Card
                    .child(
                        self.render_group_card("Keywords & Person Shown").child(
                            Self::card_body()
                                .gap_2p5()
                                // Keywords
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .child("Keywords"),
                                        )
                                        .child(
                                            div()
                                                .id("tpl-ed-kw-mode")
                                                .px_2()
                                                .py(px(2.0))
                                                .rounded_sm()
                                                .bg(rgb(BG_CARD))
                                                .border_1()
                                                .border_color(rgb(BORDER_HAIRLINE))
                                                .text_size(px(10.5))
                                                .text_color(rgb(0x93c5fd))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |win, _, _, cx| {
                                                    win.app.update(cx, |a, cx| {
                                                        if let Some(t) = a.templates.get_mut(active_idx) {
                                                            t.append_keywords = !t.append_keywords;
                                                            save_templates(&a.templates);
                                                            cx.notify();
                                                        }
                                                    });
                                                }))
                                                .child(if tpl.append_keywords {
                                                    "Mode: Append"
                                                } else {
                                                    "Mode: Replace"
                                                }),
                                        ),
                                )
                                .when(!tpl.keywords.is_empty(), |col| {
                                    col.child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .gap_1()
                                            .children(tpl.keywords.iter().enumerate().map(|(ki, kw)| {
                                                div()
                                                    .px_2()
                                                    .py(px(2.0))
                                                    .rounded_full()
                                                    .bg(rgb(BG_CARD))
                                                    .border_1()
                                                    .border_color(rgb(BORDER_HAIRLINE))
                                                    .flex()
                                                    .items_center()
                                                    .gap_1()
                                                    .text_size(px(11.0))
                                                    .text_color(rgb(TEXT_PRIMARY))
                                                    .child(kw.clone())
                                                    .child(
                                                        div()
                                                            .id(ElementId::Name(SharedString::from(
                                                                format!("tpl-kw-rm-{ki}"),
                                                            )))
                                                            .text_color(rgb(TEXT_MUTED))
                                                            .hover(|s| s.text_color(rgb(ACCENT_RED)))
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(move |win, _, _, cx| {
                                                                win.app.update(cx, |a, cx| {
                                                                    if let Some(t) = a.templates.get_mut(active_idx)
                                                                        && ki < t.keywords.len()
                                                                    {
                                                                        t.keywords.remove(ki);
                                                                        save_templates(&a.templates);
                                                                        cx.notify();
                                                                    }
                                                                });
                                                            }))
                                                            .child("×"),
                                                    )
                                            })),
                                    )
                                })
                                .child(self.render_input(
                                    SettingsInputId::TplAddKeyword,
                                    &self.tpl_buf.add_keyword,
                                    "Add keyword(s) separated by comma, then press Enter…",
                                    false,
                                    cx,
                                ))
                                .child(Self::hairline())
                                // Persons
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .child("Person Shown"),
                                        )
                                        .child(
                                            div()
                                                .id("tpl-ed-p-mode")
                                                .px_2()
                                                .py(px(2.0))
                                                .rounded_sm()
                                                .bg(rgb(BG_CARD))
                                                .border_1()
                                                .border_color(rgb(BORDER_HAIRLINE))
                                                .text_size(px(10.5))
                                                .text_color(rgb(0x93c5fd))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |win, _, _, cx| {
                                                    win.app.update(cx, |a, cx| {
                                                        if let Some(t) = a.templates.get_mut(active_idx) {
                                                            t.append_persons = !t.append_persons;
                                                            save_templates(&a.templates);
                                                            cx.notify();
                                                        }
                                                    });
                                                }))
                                                .child(if tpl.append_persons {
                                                    "Mode: Append"
                                                } else {
                                                    "Mode: Replace"
                                                }),
                                        ),
                                )
                                .when(!tpl.person_shown.is_empty(), |col| {
                                    col.child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .gap_1()
                                            .children(tpl.person_shown.iter().enumerate().map(|(pi, p)| {
                                                div()
                                                    .px_2()
                                                    .py(px(2.0))
                                                    .rounded_full()
                                                    .bg(rgb(0x1f2f45))
                                                    .border_1()
                                                    .border_color(rgb(0x36507a))
                                                    .flex()
                                                    .items_center()
                                                    .gap_1()
                                                    .text_size(px(11.0))
                                                    .text_color(rgb(0xdbeafe))
                                                    .child(p.clone())
                                                    .child(
                                                        div()
                                                            .id(ElementId::Name(SharedString::from(
                                                                format!("tpl-p-rm-{pi}"),
                                                            )))
                                                            .text_color(rgb(TEXT_MUTED))
                                                            .hover(|s| s.text_color(rgb(ACCENT_RED)))
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(move |win, _, _, cx| {
                                                                win.app.update(cx, |a, cx| {
                                                                    if let Some(t) = a.templates.get_mut(active_idx)
                                                                        && pi < t.person_shown.len()
                                                                    {
                                                                        t.person_shown.remove(pi);
                                                                        save_templates(&a.templates);
                                                                        cx.notify();
                                                                    }
                                                                });
                                                            }))
                                                            .child("×"),
                                                    )
                                            })),
                                    )
                                })
                                .child(self.render_input(
                                    SettingsInputId::TplAddPerson,
                                    &self.tpl_buf.add_person,
                                    "Add person shown, then press Enter…",
                                    false,
                                    cx,
                                )),
                        ),
                    )
                    // Creator & Rights Card
                    .child(
                        self.render_group_card("Creator, Rights & Rating").child(
                            Self::card_body()
                                .gap_2()
                                .child(
                                    div()
                                        .flex()
                                        .gap_2()
                                        .child(
                                            div()
                                                .flex_1()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(div().text_size(px(11.0)).text_color(rgb(TEXT_MUTED)).child("Creators"))
                                                .child(self.render_input(SettingsInputId::TplCreators, &self.tpl_buf.creators, "Photographer name(s)", false, cx)),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(div().text_size(px(11.0)).text_color(rgb(TEXT_MUTED)).child("Copyright"))
                                                .child(self.render_input(SettingsInputId::TplCopyright, &self.tpl_buf.copyright, "© {year} {creator} / {agency}", false, cx)),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .gap_2()
                                        .child(
                                            div()
                                                .flex_1()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(div().text_size(px(11.0)).text_color(rgb(TEXT_MUTED)).child("Credit Line"))
                                                .child(self.render_input(SettingsInputId::TplCredit, &self.tpl_buf.credit, "{agency}", false, cx)),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(div().text_size(px(11.0)).text_color(rgb(TEXT_MUTED)).child("Source"))
                                                .child(self.render_input(SettingsInputId::TplSource, &self.tpl_buf.source, "{agency}", false, cx)),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .gap_2()
                                        .child(
                                            div()
                                                .flex_1()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(div().text_size(px(11.0)).text_color(rgb(TEXT_MUTED)).child("Rights Usage Terms"))
                                                .child(self.render_input(SettingsInputId::TplRights, &self.tpl_buf.rights_usage_terms, "Editorial use only", false, cx)),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(div().text_size(px(11.0)).text_color(rgb(TEXT_MUTED)).child("Caption Writer"))
                                                .child(self.render_input(SettingsInputId::TplCaptionWriter, &self.tpl_buf.caption_writer, "Writer initials", false, cx)),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(div().text_size(px(11.0)).text_color(rgb(TEXT_MUTED)).child("Creator Job Title"))
                                                .child(self.render_input(SettingsInputId::TplCreatorJobTitle, &self.tpl_buf.creator_job_title, "e.g. Photojournalist", false, cx)),
                                        ),
                                )
                                // Rating + Color Label overrides
                                .child(
                                    div()
                                        .pt_1()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_1()
                                                .child(div().text_size(px(11.0)).text_color(rgb(TEXT_MUTED)).mr_1().child("Rating:"))
                                                .child(
                                                    div()
                                                        .id("tpl-rate-keep")
                                                        .px_1p5()
                                                        .py(px(2.0))
                                                        .rounded_sm()
                                                        .bg(if tpl.rating.is_none() { rgb(ACCENT_BLUE) } else { rgb(BG_CARD) })
                                                        .text_size(px(10.0))
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(move |win, _, _, cx| {
                                                            win.app.update(cx, |a, cx| {
                                                                if let Some(t) = a.templates.get_mut(active_idx) {
                                                                    t.rating = None;
                                                                    save_templates(&a.templates);
                                                                    cx.notify();
                                                                }
                                                            });
                                                        }))
                                                        .child("Keep"),
                                                )
                                                .children((1u8..=5).map(|r| {
                                                    let active = tpl.rating == Some(r);
                                                    div()
                                                        .id(ElementId::Name(SharedString::from(format!("tpl-rate-{r}"))))
                                                        .px_1p5()
                                                        .py(px(2.0))
                                                        .rounded_sm()
                                                        .bg(if active { rgb(0x4a3b14) } else { rgb(BG_CARD) })
                                                        .text_size(px(10.5))
                                                        .text_color(if active { rgb(0xf5b82e) } else { rgb(TEXT_MUTED) })
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(move |win, _, _, cx| {
                                                            win.app.update(cx, |a, cx| {
                                                                if let Some(t) = a.templates.get_mut(active_idx) {
                                                                    t.rating = Some(r);
                                                                    save_templates(&a.templates);
                                                                    cx.notify();
                                                                }
                                                            });
                                                        }))
                                                        .child(format!("{r}★"))
                                                })),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_1()
                                                .child(div().text_size(px(11.0)).text_color(rgb(TEXT_MUTED)).mr_1().child("Label:"))
                                                .child(
                                                    div()
                                                        .id("tpl-lbl-keep")
                                                        .px_1p5()
                                                        .py(px(2.0))
                                                        .rounded_sm()
                                                        .bg(if tpl.color_label.is_none() { rgb(ACCENT_BLUE) } else { rgb(BG_CARD) })
                                                        .text_size(px(10.0))
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(move |win, _, _, cx| {
                                                            win.app.update(cx, |a, cx| {
                                                                if let Some(t) = a.templates.get_mut(active_idx) {
                                                                    t.color_label = None;
                                                                    save_templates(&a.templates);
                                                                    cx.notify();
                                                                }
                                                            });
                                                        }))
                                                        .child("Keep"),
                                                )
                                                .children(ColorLabel::ALL.iter().skip(1).copied().map(|col| {
                                                    let active = tpl.color_label == Some(col);
                                                    div()
                                                        .id(ElementId::Name(SharedString::from(format!("tpl-lbl-{col:?}"))))
                                                        .size(px(14.0))
                                                        .rounded_full()
                                                        .bg(rgb(col.rgb_hex()))
                                                        .border_2()
                                                        .border_color(if active { rgb(0xffffff) } else { rgb(BG_GROUP) })
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(move |win, _, _, cx| {
                                                            win.app.update(cx, |a, cx| {
                                                                if let Some(t) = a.templates.get_mut(active_idx) {
                                                                    t.color_label = Some(col);
                                                                    save_templates(&a.templates);
                                                                    cx.notify();
                                                                }
                                                            });
                                                        }))
                                                })),
                                        ),
                                ),
                        ),
                    )
                    // Collapsible Locations Card
                    .child(
                        Self::card_body()
                            .gap_2()
                            .child(
                                div()
                                    .id("tpl-toggle-locs")
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|win, _, _, cx| {
                                        win.tpl_show_locations = !win.tpl_show_locations;
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .child(icons::icon(icons::MAP_PIN, 13.0, ACCENT_BLUE))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(rgb(TEXT_PRIMARY))
                                                    .child("Locations & GPS Preprogramming"),
                                            )
                                            .when(!self.tpl_buf.gps_lat.value.trim().is_empty() && !self.tpl_buf.gps_lon.value.trim().is_empty(), |row| {
                                                row.child(
                                                    div()
                                                        .px_1p5()
                                                        .py(px(1.0))
                                                        .rounded_sm()
                                                        .bg(rgb(0x1e2e24))
                                                        .text_size(px(9.5))
                                                        .text_color(rgb(0x6ee7b7))
                                                        .child(format!("{}, {}", self.tpl_buf.gps_lat.value.trim(), self.tpl_buf.gps_lon.value.trim())),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(if self.tpl_show_locations { "Hide ▴" } else { "Expand ▾" }),
                                    ),
                            )
                            .when(self.tpl_show_locations, |col| {
                                let has_gps = !self.tpl_buf.gps_lat.value.trim().is_empty()
                                    || !self.tpl_buf.gps_lon.value.trim().is_empty();
                                col.child(Self::hairline())
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .child(div().flex_1().child(self.render_input(
                                                SettingsInputId::TplGeoSearch,
                                                &self.tpl_buf.geo_search,
                                                "Search place / venue or paste lat, lon (Enter)",
                                                false,
                                                cx,
                                            )))
                                            .child(
                                                div()
                                                    .id("tpl-geo-search-btn")
                                                    .w(px(26.0))
                                                    .h(px(26.0))
                                                    .rounded_sm()
                                                    .bg(rgb(BG_CARD))
                                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                    .border_1()
                                                    .border_color(rgb(BORDER_HAIRLINE))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|win, _, _, cx| {
                                                        let q = win.tpl_buf.geo_search.value.clone();
                                                        win.geocode_template_location(Some(q), cx);
                                                    }))
                                                    .child(icons::icon(icons::SEARCH, 12.0, TEXT_PRIMARY)),
                                            )
                                            .child(div().w(px(92.0)).child(self.render_input(
                                                SettingsInputId::TplGpsLat,
                                                &self.tpl_buf.gps_lat,
                                                "Lat",
                                                false,
                                                cx,
                                            )))
                                            .child(div().w(px(92.0)).child(self.render_input(
                                                SettingsInputId::TplGpsLon,
                                                &self.tpl_buf.gps_lon,
                                                "Lon",
                                                false,
                                                cx,
                                            )))
                                            .child(
                                                div()
                                                    .id("tpl-geo-reverse-btn")
                                                    .w(px(26.0))
                                                    .h(px(26.0))
                                                    .rounded_sm()
                                                    .bg(rgb(0x1f3a5c))
                                                    .hover(|s| s.bg(rgb(0x274c78)))
                                                    .border_1()
                                                    .border_color(rgb(ACCENT_BLUE))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|win, _, _, cx| {
                                                        win.geocode_template_location(None, cx);
                                                    }))
                                                    .child(icons::icon(icons::GLOBE_LOCATE, 12.0, 0x93c5fd)),
                                            )
                                            .when(has_gps, |row| {
                                                row.child(
                                                    div()
                                                        .id("tpl-geo-clear-btn")
                                                        .w(px(26.0))
                                                        .h(px(26.0))
                                                        .rounded_sm()
                                                        .bg(rgb(BG_CARD))
                                                        .hover(|s| s.bg(rgb(0x451a1a)))
                                                        .border_1()
                                                        .border_color(rgb(BORDER_HAIRLINE))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(|win, _, _, cx| {
                                                            win.tpl_buf.gps_lat.clear();
                                                            win.tpl_buf.gps_lon.clear();
                                                            win.commit_template_buffers(cx);
                                                            cx.notify();
                                                        }))
                                                        .child(icons::icon(icons::CLOSE_X, 11.0, TEXT_SECONDARY)),
                                                )
                                            }),
                                    )
                                    .child(div().text_size(px(10.5)).text_color(rgb(TEXT_SECONDARY)).child("Location Created"))
                                    .child(
                                        div()
                                            .flex()
                                            .gap_1p5()
                                            .child(div().flex_1().child(self.render_input(SettingsInputId::TplLocCreatedSubloc, &self.tpl_buf.loc_created_subloc, "Sublocation / Venue", false, cx)))
                                            .child(div().flex_1().child(self.render_input(SettingsInputId::TplLocCreatedCity, &self.tpl_buf.loc_created_city, "City", false, cx)))
                                            .child(div().w(px(92.0)).child(self.render_input(SettingsInputId::TplLocCreatedState, &self.tpl_buf.loc_created_state, "State", false, cx)))
                                            .child(div().flex_1().child(self.render_input(SettingsInputId::TplLocCreatedCountry, &self.tpl_buf.loc_created_country, "Country", false, cx)))
                                            .child(div().w(px(58.0)).child(self.render_input(SettingsInputId::TplLocCreatedCode, &self.tpl_buf.loc_created_code, "ISO", false, cx))),
                                    )
                                    .child(div().text_size(px(10.5)).text_color(rgb(TEXT_SECONDARY)).child("Location Shown"))
                                    .child(
                                        div()
                                            .flex()
                                            .gap_1p5()
                                            .child(div().flex_1().child(self.render_input(SettingsInputId::TplLocShownSubloc, &self.tpl_buf.loc_shown_subloc, "Sublocation", false, cx)))
                                            .child(div().flex_1().child(self.render_input(SettingsInputId::TplLocShownCity, &self.tpl_buf.loc_shown_city, "City", false, cx)))
                                            .child(div().w(px(92.0)).child(self.render_input(SettingsInputId::TplLocShownState, &self.tpl_buf.loc_shown_state, "State", false, cx)))
                                            .child(div().flex_1().child(self.render_input(SettingsInputId::TplLocShownCountry, &self.tpl_buf.loc_shown_country, "Country", false, cx)))
                                            .child(div().w(px(58.0)).child(self.render_input(SettingsInputId::TplLocShownCode, &self.tpl_buf.loc_shown_code, "ISO", false, cx))),
                                    )
                            }),
                    )
                    // Live Resolved Preview Card
                    .when_some(live_preview, |col, (hl, desc, cpy)| {
                        col.child(
                            div()
                                .p_3()
                                .rounded_lg()
                                .bg(rgb(0x17202b))
                                .border_1()
                                .border_color(rgb(0x284166))
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(0x93c5fd))
                                        .child("Live Preview (Evaluated on Active Photo)"),
                                )
                                .when(!hl.trim().is_empty(), |c| {
                                    c.child(div().text_xs().font_weight(gpui::FontWeight::MEDIUM).text_color(rgb(TEXT_PRIMARY)).child(format!("Headline: {hl}")))
                                })
                                .when(!desc.trim().is_empty(), |c| {
                                    c.child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child(desc))
                                })
                                .when(!cpy.trim().is_empty(), |c| {
                                    c.child(div().text_size(px(11.0)).text_color(rgb(TEXT_MUTED)).child(cpy))
                                }),
                        )
                    })
                    .into_any_element()
            } else {
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_sm()
                    .text_color(rgb(TEXT_MUTED))
                    .child("Select a template or click '+ New' to create one.")
                    .into_any_element()
            })
    }

    // -----------------------------------------------------------------------
    // Tab 4: Structured Keywords & Controlled Vocabularies
    // -----------------------------------------------------------------------

    fn render_keywords_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (lists, inc_parents, inc_syns) = {
            let a = self.app.read(cx);
            (
                a.structured_keyword_lists.clone(),
                a.include_parent_keyword,
                a.include_keyword_synonyms,
            )
        };
        let active_idx = if lists.is_empty() {
            0
        } else {
            self.selected_kw_list_index.min(lists.len() - 1)
        };
        let active_list = lists.get(active_idx).cloned();
        let q = self.kw_search_buf.value.trim().to_ascii_lowercase();

        div()
            .flex()
            .flex_col()
            .gap_3p5()
            // Tagging behavior toggles
            .child(
                self.render_group_card("Structured Keyword Behavior").child(
                    Self::card_body()
                        .child(self.render_toggle_row(
                            "set-kw-parents",
                            "Include Exportable Parent Categories",
                            "Automatically include parent terms along the branch (skipping [Non-Exportable] headers)",
                            inc_parents,
                            |win, cx| {
                                win.app.update(cx, |a, cx| {
                                    a.include_parent_keyword = !a.include_parent_keyword;
                                    a.save_workspace_settings();
                                    cx.notify();
                                });
                            },
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "set-kw-syns",
                            "Include {Synonyms} When Applying Keywords",
                            "Also write Photo Mechanic / Lightroom {synonym} terms to IPTC dc:subject",
                            inc_syns,
                            |win, cx| {
                                win.app.update(cx, |a, cx| {
                                    a.include_keyword_synonyms = !a.include_keyword_synonyms;
                                    a.save_workspace_settings();
                                    cx.notify();
                                });
                            },
                            cx,
                        )),
                ),
            )
            // Master-detail keyword lists
            .child(
                div()
                    .flex()
                    .gap_3p5()
                    // Left: Lists
                    .child(
                        div()
                            .w(px(236.0))
                            .flex_shrink_0()
                            .rounded_lg()
                            .bg(rgb(BG_GROUP))
                            .border_1()
                            .border_color(rgb(BORDER_HAIRLINE))
                            .p_2p5()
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
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child("Keyword Lists"),
                                    )
                                    .child(
                                        div()
                                            .id("set-kw-import-btn")
                                            .px_2()
                                            .py(px(3.0))
                                            .rounded_md()
                                            .bg(rgb(ACCENT_BLUE))
                                            .hover(|s| s.bg(rgb(0x2563eb)))
                                            .text_size(px(10.5))
                                            .text_color(rgb(0xffffff))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|win, _, _, cx| {
                                                win.pick_structured_keyword_file(cx);
                                            }))
                                            .child("Import .txt / .json"),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap_1()
                                    .child(div().flex_1().child(self.render_input(
                                        SettingsInputId::KwNewListName,
                                        &self.kw_new_list_buf,
                                        "New list name (Enter)…",
                                        false,
                                        cx,
                                    ))),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .children(lists.iter().enumerate().map(|(i, list)| {
                                        let sel = i == active_idx;
                                        let enabled = list.enabled;
                                        let count = list.count_nodes();
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "kw-list-row-{i}"
                                            ))))
                                            .px_2()
                                            .py_1p5()
                                            .rounded_md()
                                            .bg(if sel { rgb(ACCENT_BLUE_DIM) } else { rgb(BG_GROUP) })
                                            .border_1()
                                            .border_color(if sel { rgb(ACCENT_BLUE) } else { rgb(BG_GROUP) })
                                            .hover(|s| s.bg(if sel { rgb(ACCENT_BLUE_DIM) } else { rgb(BG_CARD) }))
                                            .cursor_pointer()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap_2()
                                            .on_click(cx.listener(move |win, _, _, cx| {
                                                win.selected_kw_list_index = i;
                                                cx.notify();
                                            }))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .flex()
                                                    .flex_col()
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_weight(gpui::FontWeight::MEDIUM)
                                                            .text_color(if enabled { rgb(TEXT_PRIMARY) } else { rgb(TEXT_MUTED) })
                                                            .overflow_hidden()
                                                            .whitespace_nowrap()
                                                            .child(list.name.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(10.0))
                                                            .text_color(rgb(TEXT_MUTED))
                                                            .child(format!("{count} terms · {}", list.source_format)),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .id(ElementId::Name(SharedString::from(format!(
                                                        "kw-list-en-{i}"
                                                    ))))
                                                    .px_1p5()
                                                    .py(px(1.5))
                                                    .rounded_full()
                                                    .bg(if enabled { rgb(0x1f3b2c) } else { rgb(BG_CARD) })
                                                    .text_size(px(9.5))
                                                    .text_color(if enabled { rgb(0x86efac) } else { rgb(TEXT_MUTED) })
                                                    .on_click(cx.listener(move |win, _, _, cx| {
                                                        cx.stop_propagation();
                                                        win.app.update(cx, |a, cx| {
                                                            if let Some(l) = a.structured_keyword_lists.get_mut(i) {
                                                                l.enabled = !l.enabled;
                                                                save_structured_keyword_lists(&a.structured_keyword_lists);
                                                                cx.notify();
                                                            }
                                                        });
                                                    }))
                                                    .child(if enabled { "ON" } else { "OFF" }),
                                            )
                                    })),
                            ),
                    )
                    // Right: Tree Preview & Add Entry
                    .child(if let Some(list) = active_list {
                        let entries: Vec<_> = list
                            .flatten()
                            .into_iter()
                            .filter(|e| {
                                q.is_empty()
                                    || e.name.to_ascii_lowercase().contains(&q)
                                    || e.synonyms
                                        .iter()
                                        .any(|s| s.to_ascii_lowercase().contains(&q))
                            })
                            .take(180)
                            .collect();
                        div()
                            .flex_1()
                            .min_w_0()
                            .rounded_lg()
                            .bg(rgb(BG_GROUP))
                            .border_1()
                            .border_color(rgb(BORDER_HAIRLINE))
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
                                            .child(list.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .child(
                                                div()
                                                    .id("kw-export-pm")
                                                    .px_2()
                                                    .py(px(3.0))
                                                    .rounded_sm()
                                                    .bg(rgb(BG_CARD))
                                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                    .text_size(px(10.5))
                                                    .text_color(rgb(0x93c5fd))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|win, _, _, cx| {
                                                        win.export_selected_keyword_list(cx);
                                                    }))
                                                    .child("Export PM .txt"),
                                            )
                                            .when(lists.len() > 1, |r| {
                                                r.child(
                                                    div()
                                                        .id("kw-del-list")
                                                        .px_2()
                                                        .py(px(3.0))
                                                        .rounded_sm()
                                                        .bg(rgb(0x361d22))
                                                        .hover(|s| s.bg(rgb(0x4c222a)))
                                                        .text_size(px(10.5))
                                                        .text_color(rgb(0xfca5a5))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(move |win, _, _, cx| {
                                                            win.app.update(cx, |a, cx| {
                                                                if active_idx < a.structured_keyword_lists.len()
                                                                    && a.structured_keyword_lists.len() > 1
                                                                {
                                                                    a.structured_keyword_lists.remove(active_idx);
                                                                    save_structured_keyword_lists(&a.structured_keyword_lists);
                                                                    cx.notify();
                                                                }
                                                            });
                                                            win.selected_kw_list_index = active_idx.saturating_sub(1);
                                                            cx.notify();
                                                        }))
                                                        .child("Delete"),
                                                )
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap_1p5()
                                    .child(div().w(px(140.0)).child(self.render_input(
                                        SettingsInputId::KwNewCategory,
                                        &self.kw_new_cat_buf,
                                        "Parent category",
                                        false,
                                        cx,
                                    )))
                                    .child(div().flex_1().child(self.render_input(
                                        SettingsInputId::KwNewTag,
                                        &self.kw_new_tag_buf,
                                        "Child keyword (Enter to add)",
                                        false,
                                        cx,
                                    )))
                                    .child(
                                        div()
                                            .id("kw-add-node-btn")
                                            .px_2p5()
                                            .py_1()
                                            .rounded_md()
                                            .bg(rgb(BG_CARD))
                                            .border_1()
                                            .border_color(rgb(BORDER_HAIRLINE))
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .text_xs()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|win, _, _, cx| {
                                                win.handle_submit(SettingsInputId::KwNewTag, cx);
                                                cx.notify();
                                            }))
                                            .child("+ Add"),
                                    ),
                            )
                            .child(self.render_input(
                                SettingsInputId::KwSearch,
                                &self.kw_search_buf,
                                "Search terms or synonyms in this list…",
                                false,
                                cx,
                            ))
                            .child(
                                div()
                                    .id("kw-tree-preview")
                                    .max_h(px(300.0))
                                    .overflow_y_scroll()
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.0))
                                    .children(entries.into_iter().map(|entry| {
                                        let indent = (entry.depth as f32) * 16.0;
                                        div()
                                            .pl(px(6.0 + indent))
                                            .pr_2()
                                            .py(px(3.0))
                                            .rounded_sm()
                                            .bg(if entry.non_exportable {
                                                rgb(0x1f2026)
                                            } else {
                                                rgb(BG_CARD)
                                            })
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap_1p5()
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_weight(if entry.non_exportable {
                                                                gpui::FontWeight::SEMIBOLD
                                                            } else {
                                                                gpui::FontWeight::NORMAL
                                                            })
                                                            .text_color(if entry.non_exportable {
                                                                rgb(TEXT_SECONDARY)
                                                            } else {
                                                                rgb(TEXT_PRIMARY)
                                                            })
                                                            .child(if entry.non_exportable {
                                                                format!("[{}]", entry.name)
                                                            } else {
                                                                entry.name
                                                            }),
                                                    )
                                                    .when(!entry.synonyms.is_empty(), |r| {
                                                        r.child(
                                                            div()
                                                                .text_size(px(10.0))
                                                                .text_color(rgb(0x93c5fd))
                                                                .child(format!(
                                                                    "{{{}}}",
                                                                    entry.synonyms.join(", ")
                                                                )),
                                                        )
                                                    }),
                                            )
                                            .when(entry.non_exportable, |r| {
                                                r.child(
                                                    div()
                                                        .text_size(px(9.5))
                                                        .text_color(rgb(TEXT_MUTED))
                                                        .child("category"),
                                                )
                                            })
                                    })),
                            )
                            .into_any_element()
                    } else {
                        div().flex_1().into_any_element()
                    }),
            )
    }

    // -----------------------------------------------------------------------
    // Tab 5: Faces & Known People Library
    // -----------------------------------------------------------------------

    fn render_faces_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (
            threshold,
            auto_match,
            show_boxes,
            tiled_detection,
            downloading_models,
            dl_status,
            people,
            named_in_folder,
        ) = {
            let a = self.app.read(cx);
            let named_cnt = a
                .face_db
                .clusters
                .iter()
                .filter(|c| !c.ignored && c.name.is_some())
                .count();
            (
                a.face_similarity_threshold,
                a.auto_match_known_people,
                a.show_face_boxes,
                a.face_tiled_detection,
                a.is_downloading_face_models,
                a.face_model_download_status.clone(),
                a.known_people.people.clone(),
                named_cnt,
            )
        };
        let neural_status = NeuralFaceStatus::probe();
        let eff_thr = effective_similarity_threshold(threshold, neural_status.auraface_installed);

        let q = self.known_search_buf.value.trim().to_ascii_lowercase();
        let filtered_people: Vec<_> = people
            .into_iter()
            .filter(|p| q.is_empty() || p.name.to_ascii_lowercase().contains(&q))
            .collect();

        let model_row = |id_prefix: &'static str,
                         title: &'static str,
                         subtitle: String,
                         installed: bool,
                         kind: FaceModelKind,
                         cx: &mut Context<Self>| {
            div()
                .py_2()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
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
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .px_1p5()
                                        .py(px(1.0))
                                        .rounded_sm()
                                        .bg(if installed {
                                            rgb(0x163826)
                                        } else {
                                            rgb(0x3a2a16)
                                        })
                                        .text_size(px(10.0))
                                        .text_color(if installed {
                                            rgb(0x86efac)
                                        } else {
                                            rgb(0xfcd34d)
                                        })
                                        .child(if installed {
                                            "Installed ✓"
                                        } else {
                                            "Not Installed"
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(rgb(TEXT_MUTED))
                                .child(subtitle),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .when(!installed, |row| {
                            row.child(
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "{id_prefix}-dl"
                                    ))))
                                    .px_2p5()
                                    .py(px(4.0))
                                    .rounded_sm()
                                    .bg(if downloading_models {
                                        rgb(BG_CARD)
                                    } else {
                                        rgb(ACCENT_BLUE)
                                    })
                                    .text_size(px(11.0))
                                    .text_color(rgb(0xffffff))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |win, _, window, cx| {
                                        win.app.update(cx, |a, cx| {
                                            a.download_face_models(Some(kind), window, cx);
                                        });
                                        cx.notify();
                                    }))
                                    .child("Download"),
                            )
                        })
                        .when(installed, |row| {
                            row.child(
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "{id_prefix}-rm"
                                    ))))
                                    .px_2()
                                    .py(px(4.0))
                                    .rounded_sm()
                                    .bg(rgb(BG_CARD))
                                    .hover(|s| s.bg(rgb(0x452227)))
                                    .text_size(px(10.5))
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |win, _, _, cx| {
                                        win.app.update(cx, |a, cx| {
                                            a.remove_face_model(kind, cx);
                                        });
                                        cx.notify();
                                    }))
                                    .child("Remove"),
                            )
                        }),
                )
        };

        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                self.render_group_card("Neural Face Recognition Models (ONNX Runtime)")
                    .child(
                        Self::card_body()
                            .child(
                                div()
                                    .py_1p5()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .text_size(px(11.0))
                                                    .text_color(rgb(TEXT_SECONDARY))
                                                    .child(format!(
                                                        "Detector: {}  •  Recognizer: {}",
                                                        neural_status.detector_label(),
                                                        neural_status.recognizer_label()
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(10.5))
                                                    .text_color(rgb(TEXT_MUTED))
                                                    .child(format!(
                                                        "Models folder: {} (Apache-2.0, SHA-256 verified, runs 100% offline)",
                                                        models_dir().display()
                                                    )),
                                            ),
                                    )
                                    .child(if downloading_models {
                                        div()
                                            .id("face-models-cancel")
                                            .px_2p5()
                                            .py(px(4.0))
                                            .rounded_sm()
                                            .bg(rgb(0x4a2026))
                                            .text_size(px(11.0))
                                            .text_color(rgb(0xfca5a5))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|win, _, _, cx| {
                                                win.app.update(cx, |a, cx| {
                                                    a.cancel_face_model_download(cx);
                                                });
                                                cx.notify();
                                            }))
                                            .child("Cancel")
                                            .into_any_element()
                                    } else if !(neural_status.scrfd_installed
                                        && neural_status.auraface_installed)
                                    {
                                        div()
                                            .id("face-models-download-all")
                                            .px_2p5()
                                            .py(px(4.0))
                                            .rounded_sm()
                                            .bg(rgb(ACCENT_BLUE))
                                            .text_size(px(11.0))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(rgb(0xffffff))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|win, _, window, cx| {
                                                win.app.update(cx, |a, cx| {
                                                    a.download_face_models(None, window, cx);
                                                });
                                                cx.notify();
                                            }))
                                            .child("Download Both (~278 MB)")
                                            .into_any_element()
                                    } else {
                                        div()
                                            .text_xs()
                                            .text_color(rgb(0x86efac))
                                            .child("All Neural Models Ready ✓")
                                            .into_any_element()
                                    }),
                            )
                            .when_some(dl_status, |body, msg| {
                                body.child(
                                    div()
                                        .px_2()
                                        .py_1()
                                        .rounded_sm()
                                        .bg(rgb(BG_INPUT))
                                        .text_size(px(11.0))
                                        .text_color(rgb(0x93c5fd))
                                        .child(msg),
                                )
                            })
                            .child(Self::hairline())
                            .child(model_row(
                                "scrfd",
                                SCRFD_10G_SPEC.display_name,
                                format!(
                                    "~{} MB • CNN face detection + 5-point eye/nose/mouth alignment landmarks",
                                    SCRFD_10G_SPEC.approx_mb
                                ),
                                neural_status.scrfd_installed,
                                FaceModelKind::Scrfd10gDetector,
                                cx,
                            ))
                            .child(Self::hairline())
                            .child(model_row(
                                "auraface",
                                AURAFACE_SPEC.display_name,
                                format!(
                                    "~{} MB • Same AuraFace-v1 ResNet-100 embedding space as upstream macOS 3.0",
                                    AURAFACE_SPEC.approx_mb
                                ),
                                neural_status.auraface_installed,
                                FaceModelKind::AuraFaceRecognizer,
                                cx,
                            )),
                    ),
            )
            .child(
                self.render_group_card("Face Detection & Clustering").child(
                    Self::card_body()
                        .child(
                            div()
                                .py_2()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .child(format!(
                                                    "Grouping Similarity Threshold ({:.0}%{})",
                                                    eff_thr * 100.0,
                                                    if neural_status.auraface_installed {
                                                        " ArcFace"
                                                    } else {
                                                        ""
                                                    }
                                                )),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(rgb(TEXT_MUTED))
                                                .child("Higher values split more cautiously; lower values merge more aggressively."),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .children(
                                            (if neural_status.auraface_installed {
                                                [
                                                    ("Loose 24%", 0.24f32),
                                                    ("Balanced 30%", 0.30),
                                                    ("Strict 38%", 0.38),
                                                ]
                                            } else {
                                                [
                                                    ("Loose 72%", 0.72f32),
                                                    ("Balanced 80%", 0.80),
                                                    ("Strict 88%", 0.88),
                                                ]
                                            })
                                            .into_iter()
                                            .map(|(lbl, val)| {
                                                let active = (eff_thr - val).abs() < 0.025;
                                                div()
                                                    .id(ElementId::Name(SharedString::from(format!(
                                                        "face-thr-{lbl}"
                                                    ))))
                                                    .px_2()
                                                    .py(px(3.0))
                                                    .rounded_sm()
                                                    .bg(if active { rgb(ACCENT_BLUE) } else { rgb(BG_CARD) })
                                                    .text_size(px(10.5))
                                                    .text_color(if active { rgb(0xffffff) } else { rgb(TEXT_SECONDARY) })
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |win, _, _, cx| {
                                                        win.app.update(cx, |a, cx| {
                                                            a.face_similarity_threshold = val;
                                                            a.save_workspace_settings();
                                                            cx.notify();
                                                        });
                                                    }))
                                                    .child(lbl)
                                            }),
                                        )
                                        .child(
                                            div()
                                                .id("face-recluster-now")
                                                .ml_1()
                                                .px_2p5()
                                                .py(px(3.0))
                                                .rounded_sm()
                                                .bg(rgb(ACCENT_BLUE_DIM))
                                                .border_1()
                                                .border_color(rgb(ACCENT_BLUE))
                                                .hover(|s| s.bg(rgb(0x28416e)))
                                                .text_size(px(10.5))
                                                .text_color(rgb(0xdbeafe))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|win, _, _, cx| {
                                                    let n = win.app.update(cx, |a, cx| {
                                                        a.recluster_unnamed_faces(cx)
                                                    });
                                                    win.set_banner(
                                                        true,
                                                        format!("Re-clustered unnamed faces into {n} group(s)"),
                                                    );
                                                    cx.notify();
                                                }))
                                                .child("Re-cluster Unnamed"),
                                        ),
                                ),
                        )
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "set-face-tiled",
                            "Thorough Tiled Detection (Group Shots — 4096 px)",
                            "Scan an overlapping 3×2 tile grid in addition to the full image to recover small/distant crowd faces",
                            tiled_detection,
                            |win, cx| {
                                win.app.update(cx, |a, cx| {
                                    a.face_tiled_detection = !a.face_tiled_detection;
                                    a.save_workspace_settings();
                                    cx.notify();
                                });
                            },
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "set-auto-match-kp",
                            "Auto-Match Known People After Scanning",
                            "Automatically recognize and name faces that match your global Known People library",
                            auto_match,
                            |win, cx| {
                                win.app.update(cx, |a, cx| {
                                    a.auto_match_known_people = !a.auto_match_known_people;
                                    a.save_workspace_settings();
                                    cx.notify();
                                });
                            },
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "set-show-face-boxes",
                            "Show Face Bounding Boxes in Loupe",
                            "Overlay detected face rectangles and person labels when previewing full-screen",
                            show_boxes,
                            |win, cx| {
                                win.app.update(cx, |a, cx| {
                                    a.show_face_boxes = !a.show_face_boxes;
                                    a.save_workspace_settings();
                                    cx.notify();
                                });
                            },
                            cx,
                        )),
                ),
            )
            // Global Known People Library
            .child(
                self.render_group_card("Global Known People Library").child(
                    Self::card_body()
                        .gap_2p5()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(div().w(px(240.0)).child(self.render_input(
                                    SettingsInputId::KnownPeopleSearch,
                                    &self.known_search_buf,
                                    "Search known people…",
                                    false,
                                    cx,
                                )))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .id("kp-save-all-folder")
                                                .px_2p5()
                                                .py_1()
                                                .rounded_md()
                                                .bg(rgb(BG_CARD))
                                                .border_1()
                                                .border_color(rgb(BORDER_HAIRLINE))
                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                .text_xs()
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|win, _, _, cx| {
                                                    let saved = win.app.update(cx, |a, cx| {
                                                        a.save_all_named_clusters_to_known_people(cx)
                                                    });
                                                    win.set_banner(
                                                        true,
                                                        format!("Saved {saved} named person(s) into Known People library"),
                                                    );
                                                    cx.notify();
                                                }))
                                                .child(format!("Save {named_in_folder} Folder Named")),
                                        )
                                        .child(
                                            div()
                                                .id("kp-match-folder-now")
                                                .px_2p5()
                                                .py_1()
                                                .rounded_md()
                                                .bg(rgb(ACCENT_BLUE))
                                                .hover(|s| s.bg(rgb(0x2563eb)))
                                                .text_xs()
                                                .text_color(rgb(0xffffff))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|win, _, _, cx| {
                                                    let matched = win.app.update(cx, |a, cx| {
                                                        a.match_folder_against_known_people(cx)
                                                    });
                                                    win.set_banner(
                                                        true,
                                                        format!("Auto-matched {matched} face group(s) in current folder"),
                                                    );
                                                    cx.notify();
                                                }))
                                                .child("Match Folder Now"),
                                        ),
                                ),
                        )
                        .child(if filtered_people.is_empty() {
                            div()
                                .py_6()
                                .flex()
                                .justify_center()
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
                                .child("No saved Known People yet. Name face groups in any shoot and click 'Save Folder Named' or bookmark a group in Face Groups View.")
                                .into_any_element()
                        } else {
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .children(filtered_people.into_iter().map(|person| {
                                    let pid = person.id;
                                    let is_renaming = self.active_input
                                        == Some(SettingsInputId::RenameKnownPerson(pid));
                                    let name_seed = person.name.clone();
                                    div()
                                        .px_2p5()
                                        .py_1p5()
                                        .rounded_md()
                                        .bg(rgb(BG_CARD))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(if is_renaming {
                                            div().w(px(260.0)).child(self.render_input(
                                                SettingsInputId::RenameKnownPerson(pid),
                                                &self.known_rename_buf,
                                                "Person name (Enter)",
                                                false,
                                                cx,
                                            ))
                                        } else {
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .child(person.name.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .px_1p5()
                                                        .py(px(1.0))
                                                        .rounded_full()
                                                        .bg(rgb(BG_GROUP))
                                                        .text_size(px(10.0))
                                                        .text_color(rgb(TEXT_MUTED))
                                                        .child(format!(
                                                            "{} sample(s)",
                                                            person.sample_count
                                                        )),
                                                )
                                        })
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_1p5()
                                                .child(
                                                    div()
                                                        .id(ElementId::Name(SharedString::from(
                                                            format!("kp-ren-{pid}"),
                                                        )))
                                                        .px_2()
                                                        .py(px(2.0))
                                                        .rounded_sm()
                                                        .bg(rgb(BG_GROUP))
                                                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                        .text_size(px(10.5))
                                                        .text_color(rgb(0x93c5fd))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(move |win, _, _, cx| {
                                                            win.known_rename_buf.set_value(name_seed.clone());
                                                            win.active_input = Some(
                                                                SettingsInputId::RenameKnownPerson(pid),
                                                            );
                                                            cx.notify();
                                                        }))
                                                        .child("Rename"),
                                                )
                                                .child(
                                                    div()
                                                        .id(ElementId::Name(SharedString::from(
                                                            format!("kp-del-{pid}"),
                                                        )))
                                                        .px_1p5()
                                                        .py(px(2.0))
                                                        .rounded_sm()
                                                        .text_xs()
                                                        .text_color(rgb(TEXT_MUTED))
                                                        .hover(|s| s.text_color(rgb(ACCENT_RED)))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(move |win, _, _, cx| {
                                                            win.app.update(cx, |a, cx| {
                                                                a.known_people.delete_person(pid);
                                                                a.known_people.save();
                                                                cx.notify();
                                                            });
                                                        }))
                                                        .child("×"),
                                                ),
                                        )
                                }))
                                .into_any_element()
                        }),
                ),
            )
    }

    // -----------------------------------------------------------------------
    // Tab 6: Structured Metadata Import (CSV/TSV/JSON) + PM Code Replacements + Backup
    // -----------------------------------------------------------------------

    fn render_lightroom_import_card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let cur_dir_label = self
            .app
            .read(cx)
            .current_dir_snapshot()
            .and_then(|p| p.file_name().and_then(|s| s.to_str()).map(String::from));
        let busy = self.lr_busy;
        let opts = self.lr_options.clone();

        let pill = |bg_hex: u32, fg_hex: u32, label: String| {
            div()
                .px_2()
                .py(px(1.5))
                .rounded_full()
                .bg(rgb(bg_hex))
                .text_size(px(10.5))
                .text_color(rgb(fg_hex))
                .child(label)
        };

        self.render_group_card("Lightroom Classic Catalog Import (.lrcat)").child(
            Self::card_body()
                .gap_2p5()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .child("Import Metadata, Keywords & Edits from a Lightroom Classic Catalog"),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(rgb(TEXT_MUTED))
                                        .child("Reads a safe read-only copy of your .lrcat file (never modifies Lightroom's database) and writes IPTC/XMP sidecars, Structured Keywords, and optional Develop edits."),
                                ),
                        )
                        .child(
                            div()
                                .id("btn-pick-lrcat")
                                .px_3()
                                .py_1p5()
                                .rounded_md()
                                .bg(if busy { rgb(BG_CARD) } else { rgb(ACCENT_BLUE) })
                                .hover(|s| if busy { s } else { s.bg(rgb(0x2563eb)) })
                                .text_xs()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(rgb(0xffffff))
                                .cursor_pointer()
                                .on_click(cx.listener(|win, _, _, cx| {
                                    win.pick_lightroom_catalog_file(cx);
                                }))
                                .child(if busy {
                                    "Working…"
                                } else {
                                    "Choose .lrcat Catalog…"
                                }),
                        ),
                )
                .when(!self.lr_status_detail.is_empty(), |col| {
                    col.child(
                        div()
                            .px_2p5()
                            .py_1p5()
                            .rounded_md()
                            .bg(rgb(ACCENT_BLUE_DIM))
                            .border_1()
                            .border_color(rgb(ACCENT_BLUE))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(0xdbeafe))
                                    .child(self.lr_status_detail.clone()),
                            )
                            .when(busy, |row| {
                                row.child(
                                    div()
                                        .id("btn-cancel-lrcat")
                                        .px_2()
                                        .py(px(2.0))
                                        .rounded_sm()
                                        .bg(rgb(ACCENT_RED))
                                        .text_size(px(10.5))
                                        .text_color(rgb(0xffffff))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|win, _, _, cx| {
                                            win.cancel_lightroom_import(cx);
                                        }))
                                        .child("Cancel"),
                                )
                            }),
                    )
                })
                .when_some(self.lr_preview.clone(), |col, preview| {
                    let target_count = if opts.scope_to_current_folder {
                        preview.in_current_folder
                    } else {
                        preview.matched_on_disk
                    };
                    let can_import = !busy
                        && (target_count > 0
                            || (opts.import_keywords_tree && preview.keyword_tree_nodes > 0)
                            || (opts.add_roots_to_favorites && preview.existing_roots > 0));
                    let scope_sub: &'static str = if cur_dir_label.is_some() {
                        "Only write XMP/IPTC for photos inside the currently open folder instead of the entire catalog."
                    } else {
                        "Open a photo folder first to limit catalog writes to a single folder."
                    };

                    col.child(Self::hairline())
                        // Catalog header + primary action buttons
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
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
                                                .child(preview.catalog_name.clone()),
                                        )
                                        .child(pill(
                                            0x1f3b2c,
                                            0x86efac,
                                            format!("{} on disk", preview.matched_on_disk),
                                        ))
                                        .when(preview.missing_on_disk > 0, |r| {
                                            r.child(pill(
                                                0x3b2d16,
                                                0xfcd34d,
                                                format!("{} missing", preview.missing_on_disk),
                                            ))
                                        })
                                        .when(preview.is_locked, |r| {
                                            r.child(pill(
                                                0x451a1a,
                                                0xfca5a5,
                                                "Catalog Open in LR".to_string(),
                                            ))
                                        }),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .id("btn-clear-lrcat")
                                                .px_2p5()
                                                .py_1()
                                                .rounded_md()
                                                .bg(rgb(BG_CARD))
                                                .border_1()
                                                .border_color(rgb(BORDER_HAIRLINE))
                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                .text_xs()
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|win, _, _, cx| {
                                                    if !win.lr_busy {
                                                        win.lr_catalog = None;
                                                        win.lr_preview = None;
                                                        win.lr_last_report = None;
                                                        cx.notify();
                                                    }
                                                }))
                                                .child("Clear"),
                                        )
                                        .child(
                                            div()
                                                .id("btn-apply-lrcat")
                                                .px_3()
                                                .py_1()
                                                .rounded_md()
                                                .bg(if can_import {
                                                    rgb(ACCENT_GREEN)
                                                } else {
                                                    rgb(BG_CARD)
                                                })
                                                .text_xs()
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(rgb(0xffffff))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |win, _, _, cx| {
                                                    if can_import {
                                                        win.apply_lightroom_catalog_import(cx);
                                                    }
                                                }))
                                                .child(format!("Import Catalog ({target_count})")),
                                        ),
                                ),
                        )
                        // Compact breakdown pills
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap_1()
                                .when(cur_dir_label.is_some(), |r| {
                                    r.child(pill(
                                        ACCENT_BLUE_DIM,
                                        0x93c5fd,
                                        format!("{} in open folder", preview.in_current_folder),
                                    ))
                                })
                                .when(preview.rated_count > 0, |r| {
                                    r.child(pill(BG_CARD, TEXT_SECONDARY, format!("{} rated", preview.rated_count)))
                                })
                                .when(preview.rejected_count > 0, |r| {
                                    r.child(pill(BG_CARD, TEXT_SECONDARY, format!("{} rejected", preview.rejected_count)))
                                })
                                .when(preview.labeled_count > 0, |r| {
                                    r.child(pill(BG_CARD, TEXT_SECONDARY, format!("{} labeled", preview.labeled_count)))
                                })
                                .when(preview.with_iptc_text > 0, |r| {
                                    r.child(pill(BG_CARD, TEXT_SECONDARY, format!("{} captioned", preview.with_iptc_text)))
                                })
                                .when(preview.with_keywords > 0, |r| {
                                    r.child(pill(BG_CARD, TEXT_SECONDARY, format!("{} keyworded", preview.with_keywords)))
                                })
                                .when(preview.with_people > 0, |r| {
                                    r.child(pill(BG_CARD, TEXT_SECONDARY, format!("{} with people", preview.with_people)))
                                })
                                .when(preview.with_gps > 0, |r| {
                                    r.child(pill(BG_CARD, TEXT_SECONDARY, format!("{} GPS", preview.with_gps)))
                                })
                                .when(preview.with_develop_edits > 0, |r| {
                                    r.child(pill(BG_CARD, TEXT_SECONDARY, format!("{} edited", preview.with_develop_edits)))
                                })
                                .when(preview.virtual_copies > 0, |r| {
                                    r.child(pill(BG_CARD, TEXT_SECONDARY, format!("{} virtual copies", preview.virtual_copies)))
                                })
                                .when(preview.keyword_tree_nodes > 0, |r| {
                                    r.child(pill(BG_CARD, TEXT_SECONDARY, format!("{} keyword terms", preview.keyword_tree_nodes)))
                                })
                                .when(preview.person_keyword_nodes > 0, |r| {
                                    r.child(pill(BG_CARD, TEXT_SECONDARY, format!("{} person keywords", preview.person_keyword_nodes)))
                                }),
                        )
                        // Merge mode selector
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .children(MetadataImportMergeMode::ALL.into_iter().map(|m| {
                                            let active = opts.merge_mode == m;
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "lr-mode-{m:?}"
                                                ))))
                                                .px_2p5()
                                                .py_1()
                                                .rounded_md()
                                                .bg(if active { rgb(ACCENT_BLUE_DIM) } else { rgb(BG_CARD) })
                                                .border_1()
                                                .border_color(if active { rgb(ACCENT_BLUE) } else { rgb(BORDER_HAIRLINE) })
                                                .text_xs()
                                                .text_color(if active { rgb(0xdbeafe) } else { rgb(TEXT_SECONDARY) })
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |win, _, _, cx| {
                                                    win.lr_options.merge_mode = m;
                                                    cx.notify();
                                                }))
                                                .child(m.label())
                                        })),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(rgb(TEXT_MUTED))
                                        .child(opts.merge_mode.description()),
                                ),
                        )
                        // Import option toggles
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "lr-opt-kw-tree",
                            "Import Hierarchical Keyword Tree",
                            "Adds Lightroom's keyword hierarchy, non-exportable categories, and synonyms to Structured Keywords.",
                            opts.import_keywords_tree,
                            |win, _| win.lr_options.import_keywords_tree = !win.lr_options.import_keywords_tree,
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "lr-opt-person-kw",
                            "Map Person Keywords to Person Shown",
                            "Copies Lightroom Person-type keywords directly into IPTC Person Shown (Iptc4xmpExt:PersonInImage).",
                            opts.map_person_keywords_to_persons_shown,
                            |win, _| {
                                win.lr_options.map_person_keywords_to_persons_shown =
                                    !win.lr_options.map_person_keywords_to_persons_shown
                            },
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "lr-opt-parent-kw",
                            "Include Exportable Parent Keywords",
                            "Follows Lightroom's Include Containing Keywords flag when writing dc:subject tags.",
                            opts.include_parent_keywords,
                            |win, _| win.lr_options.include_parent_keywords = !win.lr_options.include_parent_keywords,
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "lr-opt-syn-kw",
                            "Include Keyword Synonyms",
                            "Also writes Lightroom keyword synonyms into each photo's IPTC Keywords.",
                            opts.include_keyword_synonyms,
                            |win, _| win.lr_options.include_keyword_synonyms = !win.lr_options.include_keyword_synonyms,
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "lr-opt-develop",
                            "Import Develop Edits & Virtual Copies",
                            "Translates Lightroom exposure, tone, WB, HSL, curves, crop & rotation into XMP edits, and saves Virtual Copies as named Versions.",
                            opts.import_develop_edits,
                            |win, _| win.lr_options.import_develop_edits = !win.lr_options.import_develop_edits,
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "lr-opt-favs",
                            "Add Existing Root Folders to Favorites",
                            "Pins found catalog root folders to the left sidebar Favorites list for quick browsing.",
                            opts.add_roots_to_favorites,
                            |win, _| win.lr_options.add_roots_to_favorites = !win.lr_options.add_roots_to_favorites,
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "lr-opt-scope",
                            "Limit to Currently Open Folder Only",
                            scope_sub,
                            opts.scope_to_current_folder,
                            |win, _| win.lr_options.scope_to_current_folder = !win.lr_options.scope_to_current_folder,
                            cx,
                        ))
                        // Root folders summary
                        .when(!preview.root_entries.is_empty(), |c| {
                            c.child(Self::hairline()).child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(format!(
                                                "Catalog Root Folders ({}/{} found on disk)",
                                                preview.existing_roots, preview.total_roots
                                            )),
                                    )
                                    .child(
                                        div()
                                            .id("lr-roots-list")
                                            .max_h(px(110.0))
                                            .overflow_y_scroll()
                                            .flex()
                                            .flex_col()
                                            .gap(px(3.0))
                                            .children(preview.root_entries.iter().map(|(path, exists)| {
                                                div()
                                                    .px_2()
                                                    .py_1()
                                                    .rounded_sm()
                                                    .bg(rgb(BG_INPUT))
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap_2()
                                                    .text_size(px(11.0))
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .overflow_hidden()
                                                            .whitespace_nowrap()
                                                            .text_color(if *exists {
                                                                rgb(TEXT_PRIMARY)
                                                            } else {
                                                                rgb(TEXT_MUTED)
                                                            })
                                                            .child(path.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(10.0))
                                                            .text_color(if *exists {
                                                                rgb(0x86efac)
                                                            } else {
                                                                rgb(0xfcd34d)
                                                            })
                                                            .child(if *exists {
                                                                "Found"
                                                            } else {
                                                                "Offline / Missing"
                                                            }),
                                                    )
                                            })),
                                    ),
                            )
                        })
                        // Warnings
                        .when(!preview.warnings.is_empty(), |c| {
                            c.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .children(preview.warnings.iter().map(|w| {
                                        div()
                                            .px_2p5()
                                            .py_1()
                                            .rounded_sm()
                                            .bg(rgb(0x3b2d16))
                                            .text_size(px(11.0))
                                            .text_color(rgb(0xfcd34d))
                                            .child(w.clone())
                                    })),
                            )
                        })
                })
                // Post-apply report
                .when_some(self.lr_last_report.clone(), |col, report| {
                    col.child(Self::hairline()).child(
                        div()
                            .px_2p5()
                            .py_2()
                            .rounded_md()
                            .bg(rgb(BG_INPUT))
                            .border_1()
                            .border_color(if report.photos_failed > 0 {
                                rgb(0x7f1d1d)
                            } else {
                                rgb(0x1f3b2c)
                            })
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(if report.photos_failed > 0 {
                                        rgb(0xfca5a5)
                                    } else {
                                        rgb(0x86efac)
                                    })
                                    .child(format!(
                                        "Last Import: {} updated • {} unchanged • {} missing • {} failed",
                                        report.photos_updated,
                                        report.photos_skipped_unchanged,
                                        report.photos_missing,
                                        report.photos_failed
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .child(format!(
                                        "Develop edits applied: {} • Virtual copies saved as Versions: {} • Keyword terms imported: {} • Favorites added: {}",
                                        report.develop_edits_applied,
                                        report.virtual_copies_saved_as_versions,
                                        report.keyword_nodes_imported,
                                        report.favorites_added
                                    )),
                            )
                            .when(!report.errors.is_empty(), |box_col| {
                                box_col.children(report.errors.iter().take(5).map(|e| {
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(rgb(0xfca5a5))
                                        .child(format!("• {e}"))
                                }))
                            }),
                    )
                }),
        )
    }

    fn render_structured_import_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let folder_count = self.app.read(cx).photos.len();

        div()
            .flex()
            .flex_col()
            .gap_4()
            // Lightroom Classic Catalog (.lrcat) Import
            .child(self.render_lightroom_import_card(cx))
            // Structured Photo Metadata Batch Import
            .child(
                self.render_group_card("Structured Metadata Import (CSV / TSV / JSON)").child(
                    Self::card_body()
                        .gap_2p5()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .child(
                                    div()
                                        .flex_1()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .child("Import Structured IPTC/XMP Metadata into Current Folder"),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(rgb(TEXT_MUTED))
                                                .child(format!(
                                                    "Auto-maps Filename/Stem, Headline, Description, Keywords, Person Shown, Creator, Copyright, Location, Rating & Label across {folder_count} photo(s)."
                                                )),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("btn-pick-struct-meta")
                                        .px_3()
                                        .py_1p5()
                                        .rounded_md()
                                        .bg(rgb(ACCENT_BLUE))
                                        .hover(|s| s.bg(rgb(0x2563eb)))
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(rgb(0xffffff))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|win, _, _, cx| {
                                            win.pick_structured_metadata_file(cx);
                                        }))
                                        .child("Choose CSV / TSV / JSON…"),
                                ),
                        )
                        // Merge mode segmented selector
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .children(MetadataImportMergeMode::ALL.into_iter().map(|m| {
                                            let active = self.import_merge_mode == m;
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "imp-mode-{m:?}"
                                                ))))
                                                .px_2p5()
                                                .py_1()
                                                .rounded_md()
                                                .bg(if active { rgb(ACCENT_BLUE_DIM) } else { rgb(BG_CARD) })
                                                .border_1()
                                                .border_color(if active { rgb(ACCENT_BLUE) } else { rgb(BORDER_HAIRLINE) })
                                                .text_xs()
                                                .text_color(if active { rgb(0xdbeafe) } else { rgb(TEXT_SECONDARY) })
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |win, _, _, cx| {
                                                    win.import_merge_mode = m;
                                                    cx.notify();
                                                }))
                                                .child(m.label())
                                        })),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(rgb(TEXT_MUTED))
                                        .child(self.import_merge_mode.description()),
                                ),
                        )
                        // Loaded batch preview
                        .when_some(self.import_batch.clone(), |col, batch| {
                            let matched_n = self.import_preview.matched.len();
                            let unmatched_n = self.import_preview.unmatched_filenames.len();
                            col.child(Self::hairline())
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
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
                                                        .child(format!("{} ({})", batch.source_name, batch.format_label)),
                                                )
                                                .child(
                                                    div()
                                                        .px_2()
                                                        .py(px(1.5))
                                                        .rounded_full()
                                                        .bg(rgb(0x1f3b2c))
                                                        .text_size(px(10.5))
                                                        .text_color(rgb(0x86efac))
                                                        .child(format!("{matched_n} matched")),
                                                )
                                                .when(unmatched_n > 0, |r| {
                                                    r.child(
                                                        div()
                                                            .px_2()
                                                            .py(px(1.5))
                                                            .rounded_full()
                                                            .bg(rgb(0x3b2d16))
                                                            .text_size(px(10.5))
                                                            .text_color(rgb(0xfcd34d))
                                                            .child(format!("{unmatched_n} unmatched")),
                                                    )
                                                }),
                                        )
                                        .child(
                                            div()
                                                .id("btn-apply-struct-import")
                                                .px_3()
                                                .py_1()
                                                .rounded_md()
                                                .bg(if matched_n > 0 { rgb(ACCENT_GREEN) } else { rgb(BG_CARD) })
                                                .text_xs()
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(rgb(0xffffff))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|win, _, _, cx| {
                                                    win.apply_structured_metadata_import(cx);
                                                }))
                                                .child(format!("Import & Save ({matched_n})")),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .gap_1()
                                        .children(batch.detected_columns.iter().take(16).map(|c| {
                                            div()
                                                .px_1p5()
                                                .py(px(1.0))
                                                .rounded_sm()
                                                .bg(rgb(BG_CARD))
                                                .text_size(px(10.0))
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .child(c.clone())
                                        })),
                                )
                                .when(!self.import_preview.matched.is_empty(), |c| {
                                    c.child(
                                        div()
                                            .id("struct-import-preview-list")
                                            .max_h(px(170.0))
                                            .overflow_y_scroll()
                                            .flex()
                                            .flex_col()
                                            .gap(px(3.0))
                                            .children(self.import_preview.matched.iter().take(60).map(|m| {
                                                div()
                                                    .px_2()
                                                    .py_1()
                                                    .rounded_sm()
                                                    .bg(rgb(BG_INPUT))
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap_2()
                                                    .text_size(px(11.0))
                                                    .child(
                                                        div()
                                                            .font_weight(gpui::FontWeight::MEDIUM)
                                                            .text_color(rgb(0x93c5fd))
                                                            .child(m.photo_name.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .overflow_hidden()
                                                            .whitespace_nowrap()
                                                            .text_color(rgb(TEXT_SECONDARY))
                                                            .child(m.summary.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(10.0))
                                                            .text_color(rgb(TEXT_MUTED))
                                                            .child(format!("{} fields", m.field_count)),
                                                    )
                                            })),
                                    )
                                })
                        }),
                ),
            )
            // Photo Mechanic Code Replacements
            .child(
                self.render_group_card("Photo Mechanic Code Replacements").child(
                    Self::card_body().child(
                        div()
                            .py_1p5()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child("Import Tab-Delimited Code Replacement (.txt)"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(rgb(TEXT_MUTED))
                                            .child("Loads code\\tvalue pairs directly into Custom {Variables} for rapid caption expansion."),
                                    ),
                            )
                            .child(
                                div()
                                    .id("btn-import-pm-codes")
                                    .px_3()
                                    .py_1p5()
                                    .rounded_md()
                                    .bg(rgb(BG_CARD))
                                    .border_1()
                                    .border_color(rgb(BORDER_HAIRLINE))
                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                    .text_xs()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|win, _, _, cx| {
                                        win.pick_pm_code_replacements_file(cx);
                                    }))
                                    .child("Import Code File…"),
                            ),
                    ),
                ),
            )
            // Complete Library Backup & Restore
            .child(
                self.render_group_card("Complete Library Backup & Sync Archive").child(
                    Self::card_body().child(
                        div()
                            .py_1p5()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child("Portable Settings, Templates, Keywords, Rosters & Known People"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(rgb(TEXT_MUTED))
                                            .child("Export or restore a single .apabackup.json file to move your setup between machines."),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .id("btn-backup-export")
                                            .px_2p5()
                                            .py_1p5()
                                            .rounded_md()
                                            .bg(rgb(BG_CARD))
                                            .border_1()
                                            .border_color(rgb(BORDER_HAIRLINE))
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .text_xs()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|win, _, _, cx| {
                                                win.export_full_backup(cx);
                                            }))
                                            .child("Export Backup…"),
                                    )
                                    .child(
                                        div()
                                            .id("btn-backup-import")
                                            .px_2p5()
                                            .py_1p5()
                                            .rounded_md()
                                            .bg(rgb(BG_CARD))
                                            .border_1()
                                            .border_color(rgb(BORDER_HAIRLINE))
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .text_xs()
                                            .text_color(rgb(0x93c5fd))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|win, _, _, cx| {
                                                win.import_full_backup(cx);
                                            }))
                                            .child("Restore Backup…"),
                                    ),
                            ),
                    ),
                ),
            )
    }

    // -----------------------------------------------------------------------
    // Tab 7: Keyboard Shortcuts
    // -----------------------------------------------------------------------

    fn render_shortcuts_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let q = self.shortcut_search_buf.value.trim().to_ascii_lowercase();
        let (active_preset, active_profile_name, profile_snapshot, assigned_templates): (
            ShortcutPresetKind,
            String,
            ShortcutProfile,
            Vec<(u8, String)>,
        ) = {
            let a = self.app.read(cx);
            let mut v: Vec<(u8, String)> = a
                .templates
                .iter()
                .filter_map(|t| t.shortcut_slot.map(|s| (s, t.name.clone())))
                .collect();
            v.sort_by_key(|(s, _)| *s);
            (
                a.shortcut_profile.preset,
                a.shortcut_profile.name.clone(),
                a.shortcut_profile.clone(),
                v,
            )
        };

        let kb_rows = keyboard_rows(self.kb_layout);
        let kb_ctx = self.kb_context;
        let kb_mods = self.kb_mods;
        let sel_key_bindings: Vec<(String, &'static str, ShortcutCategory)> = self
            .kb_selected_key
            .as_deref()
            .map(|k| profile_snapshot.all_bindings_for_key(k, kb_ctx))
            .unwrap_or_default();

        let mod_pill = |id: &'static str,
                        label: &'static str,
                        active: bool,
                        on_toggle: Box<dyn Fn(&mut SettingsWindow) + 'static>,
                        cx: &mut Context<Self>| {
            div()
                .id(id)
                .px_2()
                .py(px(2.0))
                .rounded_sm()
                .text_size(px(10.5))
                .cursor_pointer()
                .bg(if active { rgb(ACCENT_BLUE_DIM) } else { rgb(BG_CARD) })
                .border_1()
                .border_color(if active {
                    rgb(ACCENT_BLUE)
                } else {
                    rgb(BORDER_HAIRLINE)
                })
                .text_color(if active {
                    rgb(0x93c5fd)
                } else {
                    rgb(TEXT_SECONDARY)
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    on_toggle(this);
                    cx.notify();
                }))
                .child(label)
        };

        div()
            .flex()
            .flex_col()
            .gap_3p5()
            // Interactive ANSI/ISO Visual Keyboard Map (matches SwiftUI ⌥⌘K keyboard view!)
            .child(
                self.render_group_card("Interactive Keyboard Map (ANSI / ISO)")
                    .child(
                        Self::card_body()
                            // Controls Row: Layout (ANSI/ISO) | Context | Modifier Layer Toggles
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .py_1()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .children(KeyboardLayoutKind::ALL.into_iter().map(|lay| {
                                                let active = self.kb_layout == lay;
                                                div()
                                                    .id(ElementId::Name(SharedString::from(format!(
                                                        "kb-lay-{lay:?}"
                                                    ))))
                                                    .px_2()
                                                    .py(px(2.0))
                                                    .rounded_sm()
                                                    .text_size(px(10.5))
                                                    .cursor_pointer()
                                                    .bg(if active {
                                                        rgb(ACCENT_BLUE_DIM)
                                                    } else {
                                                        rgb(BG_CARD)
                                                    })
                                                    .border_1()
                                                    .border_color(if active {
                                                        rgb(ACCENT_BLUE)
                                                    } else {
                                                        rgb(BORDER_HAIRLINE)
                                                    })
                                                    .text_color(rgb(TEXT_PRIMARY))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.kb_layout = lay;
                                                        cx.notify();
                                                    }))
                                                    .child(lay.label())
                                            })),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .children([
                                                ("Browser", ShortcutContext::Browser),
                                                ("Loupe", ShortcutContext::Loupe),
                                                ("Edit", ShortcutContext::Edit),
                                                ("Compare", ShortcutContext::Compare),
                                            ].into_iter().map(|(lbl, ctx_kind)| {
                                                let active = self.kb_context == ctx_kind;
                                                div()
                                                    .id(ElementId::Name(SharedString::from(format!(
                                                        "kb-ctx-{lbl}"
                                                    ))))
                                                    .px_1p5()
                                                    .py(px(2.0))
                                                    .rounded_sm()
                                                    .text_size(px(10.0))
                                                    .cursor_pointer()
                                                    .bg(if active {
                                                        rgb(0x28364e)
                                                    } else {
                                                        rgb(BG_CARD)
                                                    })
                                                    .border_1()
                                                    .border_color(if active {
                                                        rgb(ACCENT_BLUE)
                                                    } else {
                                                        rgb(BORDER_HAIRLINE)
                                                    })
                                                    .text_color(if active {
                                                        rgb(0xbfdbfe)
                                                    } else {
                                                        rgb(TEXT_SECONDARY)
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.kb_context = ctx_kind;
                                                        cx.notify();
                                                    }))
                                                    .child(lbl)
                                            })),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .child(mod_pill(
                                                "kb-mod-base",
                                                "Base",
                                                !kb_mods.primary
                                                    && !kb_mods.shift
                                                    && !kb_mods.alt
                                                    && !kb_mods.control,
                                                Box::new(|w| w.kb_mods = ShortcutModifiers::default()),
                                                cx,
                                            ))
                                            .child(mod_pill(
                                                "kb-mod-pri",
                                                "⌘/Ctrl",
                                                kb_mods.primary,
                                                Box::new(|w| w.kb_mods.primary = !w.kb_mods.primary),
                                                cx,
                                            ))
                                            .child(mod_pill(
                                                "kb-mod-shift",
                                                "⇧ Shift",
                                                kb_mods.shift,
                                                Box::new(|w| w.kb_mods.shift = !w.kb_mods.shift),
                                                cx,
                                            ))
                                            .child(mod_pill(
                                                "kb-mod-alt",
                                                "⌥ Alt",
                                                kb_mods.alt,
                                                Box::new(|w| w.kb_mods.alt = !w.kb_mods.alt),
                                                cx,
                                            ))
                                            .child(mod_pill(
                                                "kb-mod-ctrl",
                                                "⌃ Ctrl",
                                                kb_mods.control,
                                                Box::new(|w| w.kb_mods.control = !w.kb_mods.control),
                                                cx,
                                            )),
                                    ),
                            )
                            // Color Legend
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_3()
                                    .pb_1()
                                    .children(ShortcutCategory::ALL.into_iter().map(|cat| {
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .size(px(8.0))
                                                    .rounded_sm()
                                                    .bg(rgb(cat.border_hex())),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(10.0))
                                                    .text_color(rgb(TEXT_MUTED))
                                                    .child(cat.label()),
                                            )
                                    })),
                            )
                            // Visual 5-Row Proportional Keyboard Chassis
                            .child(
                                div()
                                    .p_2()
                                    .rounded_lg()
                                    .bg(rgb(0x141417))
                                    .border_1()
                                    .border_color(rgb(0x2a2a32))
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.0))
                                    .children(kb_rows.into_iter().enumerate().map(|(ri, row)| {
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "kb-row-{ri}"
                                            ))))
                                            .w_full()
                                            .flex()
                                            .items_center()
                                            .gap(px(3.5))
                                            .children(row.into_iter().map(|kc| {
                                                let bound = profile_snapshot
                                                    .inspect_key_for_mods(kc.code, kb_mods, kb_ctx);
                                                let is_sel = self
                                                    .kb_selected_key
                                                    .as_deref()
                                                    .is_some_and(|s| s.eq_ignore_ascii_case(kc.code));
                                                let (bg_hex, border_hex, hint_txt) = match bound {
                                                    Some((short_lbl, _desc, cat)) => (
                                                        cat.fill_hex(),
                                                        cat.border_hex(),
                                                        Some(short_lbl),
                                                    ),
                                                    None => (0x222227, 0x303038, None),
                                                };
                                                let code_owned = kc.code.to_string();
                                                let key_w = (kc.width_u * 40.0).round();
                                                div()
                                                    .id(ElementId::Name(SharedString::from(format!(
                                                        "kb-cap-{ri}-{}",
                                                        kc.code
                                                    ))))
                                                    .w(px(key_w))
                                                    .h(px(38.0))
                                                    .flex_grow(kc.width_u)
                                                    .px_1()
                                                    .py(px(2.0))
                                                    .rounded_md()
                                                    .bg(rgb(bg_hex))
                                                    .border_1()
                                                    .border_color(if is_sel {
                                                        rgb(0xffffff)
                                                    } else {
                                                        rgb(border_hex)
                                                    })
                                                    .hover(|s| s.border_color(rgb(0xffffff)))
                                                    .cursor_pointer()
                                                    .flex()
                                                    .flex_col()
                                                    .justify_between()
                                                    .overflow_hidden()
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.kb_selected_key =
                                                            Some(code_owned.clone());
                                                        cx.notify();
                                                    }))
                                                    .child(
                                                        div()
                                                            .text_size(px(10.0))
                                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                                            .text_color(if bound.is_some() {
                                                                rgb(0xffffff)
                                                            } else {
                                                                rgb(TEXT_MUTED)
                                                            })
                                                            .whitespace_nowrap()
                                                            .child(kc.label),
                                                    )
                                                    .when_some(hint_txt, |cap, hint| {
                                                        cap.child(
                                                            div()
                                                                .text_size(px(8.5))
                                                                .text_color(rgb(0xe4e4e7))
                                                                .whitespace_nowrap()
                                                                .overflow_hidden()
                                                                .child(hint),
                                                        )
                                                    })
                                            }))
                                    })),
                            )
                            // Selected Keycap Inspector Strip
                            .when_some(self.kb_selected_key.clone(), |body, sel_k| {
                                body.child(
                                    div()
                                        .mt_1()
                                        .p_2()
                                        .rounded_md()
                                        .bg(rgb(0x1b1b20))
                                        .border_1()
                                        .border_color(rgb(BORDER_HAIRLINE))
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_size(px(10.5))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .child(format!(
                                                    "Key [{}] in {:?} mode",
                                                    sel_k.to_ascii_uppercase(),
                                                    kb_ctx
                                                )),
                                        )
                                        .when(sel_key_bindings.is_empty(), |box_el| {
                                            box_el.child(
                                                div()
                                                    .text_size(px(10.5))
                                                    .text_color(rgb(TEXT_MUTED))
                                                    .child("No bindings on this key in the selected view mode."),
                                            )
                                        })
                                        .when(!sel_key_bindings.is_empty(), |box_el| {
                                            box_el.child(
                                                div()
                                                    .flex()
                                                    .flex_wrap()
                                                    .gap_1p5()
                                                    .children(sel_key_bindings.into_iter().map(
                                                        |(chord_lbl, desc, cat)| {
                                                            div()
                                                                .px_2()
                                                                .py(px(2.0))
                                                                .rounded_sm()
                                                                .bg(rgb(cat.fill_hex()))
                                                                .border_1()
                                                                .border_color(rgb(cat.border_hex()))
                                                                .flex()
                                                                .items_center()
                                                                .gap_1p5()
                                                                .text_size(px(10.5))
                                                                .child(
                                                                    div()
                                                                        .font_weight(
                                                                            gpui::FontWeight::SEMIBOLD,
                                                                        )
                                                                        .text_color(rgb(0xffffff))
                                                                        .child(chord_lbl),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .text_color(rgb(0xe4e4e7))
                                                                        .child(desc),
                                                                )
                                                        },
                                                    )),
                                            )
                                        }),
                                )
                            }),
                    ),
            )
            // Customizable Command Bindings (Live Click-to-Record Rebinding!)
            .child(
                self.render_group_card("Custom Command Bindings (Click Record & Press Any Key Chord)")
                    .child(Self::card_body().children(
                        CUSTOMIZABLE_COMMANDS
                            .iter()
                            .filter(|cmd| {
                                q.is_empty()
                                    || cmd.label.to_ascii_lowercase().contains(&q)
                                    || cmd.id.to_ascii_lowercase().contains(&q)
                            })
                            .enumerate()
                            .map(|(i, cmd)| {
                                let is_recording =
                                    self.kb_recording_cmd.as_deref() == Some(cmd.id);
                                let custom_chord = profile_snapshot
                                    .bindings
                                    .get(cmd.id)
                                    .and_then(|b| b.primary.as_ref())
                                    .map(|c| c.display_label());
                                let cmd_id_rec = cmd.id.to_string();
                                let cmd_id_rst = cmd.id.to_string();
                                div()
                                    .flex()
                                    .flex_col()
                                    .when(i > 0, |d| d.child(Self::hairline()))
                                    .child(
                                        div()
                                            .py_1()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap_2()
                                                    .child(
                                                        div()
                                                            .size(px(7.0))
                                                            .rounded_full()
                                                            .bg(rgb(cmd.category.border_hex())),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(rgb(TEXT_PRIMARY))
                                                            .child(cmd.label),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap_1p5()
                                                    .child(
                                                        div()
                                                            .id(ElementId::Name(
                                                                SharedString::from(format!(
                                                                    "sc-rec-{}",
                                                                    cmd.id
                                                                )),
                                                            ))
                                                            .px_2()
                                                            .py(px(2.0))
                                                            .rounded_sm()
                                                            .cursor_pointer()
                                                            .bg(if is_recording {
                                                                rgb(0x4c1d24)
                                                            } else if custom_chord.is_some() {
                                                                rgb(ACCENT_BLUE_DIM)
                                                            } else {
                                                                rgb(BG_CARD)
                                                            })
                                                            .border_1()
                                                            .border_color(if is_recording {
                                                                rgb(ACCENT_RED)
                                                            } else if custom_chord.is_some() {
                                                                rgb(ACCENT_BLUE)
                                                            } else {
                                                                rgb(BORDER_HAIRLINE)
                                                            })
                                                            .text_size(px(10.5))
                                                            .text_color(rgb(TEXT_PRIMARY))
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    this.active_input = None;
                                                                    this.focus_handle
                                                                        .focus(window, cx);
                                                                    this.kb_recording_cmd =
                                                                        if this
                                                                            .kb_recording_cmd
                                                                            .as_deref()
                                                                            == Some(
                                                                                cmd_id_rec.as_str(),
                                                                            )
                                                                        {
                                                                            None
                                                                        } else {
                                                                            Some(cmd_id_rec.clone())
                                                                        };
                                                                    cx.notify();
                                                                },
                                                            ))
                                                            .child(if is_recording {
                                                                "Press key chord… (Esc)".to_string()
                                                            } else {
                                                                custom_chord.clone().unwrap_or_else(
                                                                    || "Default · Rebind".to_string(),
                                                                )
                                                            }),
                                                    )
                                                    .when(custom_chord.is_some(), |r| {
                                                        r.child(
                                                            div()
                                                                .id(ElementId::Name(
                                                                    SharedString::from(format!(
                                                                        "sc-rst-{}",
                                                                        cmd.id
                                                                    )),
                                                                ))
                                                                .px_1p5()
                                                                .py(px(2.0))
                                                                .rounded_sm()
                                                                .bg(rgb(BG_CARD))
                                                                .hover(|s| {
                                                                    s.bg(rgb(BG_CARD_HOVER))
                                                                })
                                                                .text_size(px(10.0))
                                                                .text_color(rgb(TEXT_MUTED))
                                                                .cursor_pointer()
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        let mut prof = this
                                                                            .app
                                                                            .read(cx)
                                                                            .shortcut_profile
                                                                            .clone();
                                                                        prof.clear_command_binding(
                                                                            &cmd_id_rst,
                                                                        );
                                                                        save_shortcut_profile(
                                                                            &prof,
                                                                        );
                                                                        this.app.update(
                                                                            cx,
                                                                            |a, cx| {
                                                                                a.shortcut_profile =
                                                                                    prof;
                                                                                cx.notify();
                                                                            },
                                                                        );
                                                                        cx.notify();
                                                                    },
                                                                ))
                                                                .child("Reset"),
                                                        )
                                                    }),
                                            ),
                                    )
                            }),
                    )),
            )
            .child(
                self.render_group_card("Shortcut Preset & .apkeys Profile")
                    .child(
                        Self::card_body()
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_2()
                                    .py_1()
                                    .children(ShortcutPresetKind::BUILTINS.into_iter().map(
                                        |preset| {
                                            let is_active = active_preset == preset;
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "sc-preset-{preset:?}"
                                                ))))
                                                .px_2p5()
                                                .py_1()
                                                .rounded_md()
                                                .bg(if is_active {
                                                    rgb(ACCENT_BLUE_DIM)
                                                } else {
                                                    rgb(BG_CARD)
                                                })
                                                .border_1()
                                                .border_color(if is_active {
                                                    rgb(ACCENT_BLUE)
                                                } else {
                                                    rgb(BORDER_HAIRLINE)
                                                })
                                                .text_xs()
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let prof = ShortcutProfile::from_preset(preset);
                                                    save_shortcut_profile(&prof);
                                                    this.app.update(cx, |a, cx| {
                                                        a.shortcut_profile = prof;
                                                        cx.notify();
                                                    });
                                                    this.banner_message = Some((
                                                        false,
                                                        format!(
                                                            "Switched shortcuts to {}",
                                                            preset.label()
                                                        ),
                                                    ));
                                                    cx.notify();
                                                }))
                                                .child(preset.label())
                                        },
                                    )),
                            )
                            .child(Self::hairline())
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .py_1()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .child(format!("Active profile: {active_profile_name}")),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .id("sc-export-apkeys")
                                                    .px_2()
                                                    .py_1()
                                                    .rounded_sm()
                                                    .bg(rgb(BG_CARD))
                                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                    .text_xs()
                                                    .text_color(rgb(TEXT_PRIMARY))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        let out = app_config_dir()
                                                            .join("exported_shortcuts.apkeys");
                                                        let prof = this
                                                            .app
                                                            .read(cx)
                                                            .shortcut_profile
                                                            .clone();
                                                        match export_shortcut_profile_to_path(
                                                            &prof, &out,
                                                        ) {
                                                            Ok(()) => {
                                                                this.banner_message = Some((
                                                                    false,
                                                                    format!(
                                                                        "Exported .apkeys to {}",
                                                                        out.display()
                                                                    ),
                                                                ));
                                                            }
                                                            Err(e) => {
                                                                this.banner_message = Some((
                                                                    true,
                                                                    format!("Export failed: {e}"),
                                                                ));
                                                            }
                                                        }
                                                        cx.notify();
                                                    }))
                                                    .child("Export .apkeys"),
                                            )
                                            .child(
                                                div()
                                                    .id("sc-import-apkeys")
                                                    .px_2()
                                                    .py_1()
                                                    .rounded_sm()
                                                    .bg(rgb(BG_CARD))
                                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                    .text_xs()
                                                    .text_color(rgb(TEXT_PRIMARY))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(
                                                        |_this, _, window, cx| {
                                                            let rx = cx.prompt_for_paths(
                                                                PathPromptOptions {
                                                                    files: true,
                                                                    directories: false,
                                                                    multiple: false,
                                                                    prompt: Some(
                                                                        "Import .apkeys Shortcut Profile"
                                                                            .into(),
                                                                    ),
                                                                },
                                                            );
                                                            cx.spawn_in(window, async move |this, cx| {
                                                                if let Ok(Ok(Some(paths))) = rx.await
                                                                    && let Some(p) =
                                                                        paths.into_iter().next()
                                                                {
                                                                    let _ = this.update_in(
                                                                        cx,
                                                                        |win, _, cx| {
                                                                            match import_shortcut_profile_from_path(&p) {
                                                                                Ok((prof, dropped)) => {
                                                                                    save_shortcut_profile(&prof);
                                                                                    let name = prof.name.clone();
                                                                                    win.app.update(cx, |a, cx| {
                                                                                        a.shortcut_profile = prof;
                                                                                        cx.notify();
                                                                                    });
                                                                                    win.banner_message = Some((
                                                                                        false,
                                                                                        if dropped > 0 {
                                                                                            format!("Imported '{name}' ({dropped} reserved/duplicate chord(s) skipped)")
                                                                                        } else {
                                                                                            format!("Imported shortcut profile '{name}'")
                                                                                        },
                                                                                    ));
                                                                                }
                                                                                Err(e) => {
                                                                                    win.banner_message = Some((
                                                                                        true,
                                                                                        format!("Import failed: {e}"),
                                                                                    ));
                                                                                }
                                                                            }
                                                                            cx.notify();
                                                                        },
                                                                    );
                                                                }
                                                            })
                                                            .detach();
                                                        },
                                                    ))
                                                    .child("Import .apkeys…"),
                                            ),
                                    ),
                            ),
                    ),
            )
            .child(self.render_input(
                SettingsInputId::ShortcutSearch,
                &self.shortcut_search_buf,
                "Search keyboard shortcuts by action or key…",
                false,
                cx,
            ))
            .when(!assigned_templates.is_empty(), |col| {
                col.child(
                    self.render_group_card("Assigned Control + 1–9 Template Shortcuts")
                        .child(
                            Self::card_body().child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_2()
                                    .py_1()
                                    .children(assigned_templates.into_iter().map(|(s, name)| {
                                        div()
                                            .px_2()
                                            .py_1()
                                            .rounded_md()
                                            .bg(rgb(BG_CARD))
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .child(
                                                div()
                                                    .px_1p5()
                                                    .py(px(1.0))
                                                    .rounded_sm()
                                                    .bg(rgb(ACCENT_BLUE_DIM))
                                                    .text_size(px(10.5))
                                                    .text_color(rgb(0x93c5fd))
                                                    .child(format!("⌃{s}")),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(rgb(TEXT_PRIMARY))
                                                    .child(name),
                                            )
                                    })),
                            ),
                        ),
                )
            })
            .children(SHORTCUT_GROUPS.iter().filter_map(|group| {
                let items: Vec<_> = group
                    .items
                    .iter()
                    .filter(|doc| {
                        q.is_empty()
                            || doc.description.to_ascii_lowercase().contains(&q)
                            || doc.keys.to_ascii_lowercase().contains(&q)
                            || group.title.to_ascii_lowercase().contains(&q)
                    })
                    .collect();
                if items.is_empty() {
                    return None;
                }
                Some(
                    self.render_group_card(group.title).child(
                        Self::card_body().children(items.into_iter().enumerate().map(|(i, doc)| {
                            div()
                                .flex()
                                .flex_col()
                                .when(i > 0, |d| d.child(Self::hairline()))
                                .child(
                                    div()
                                        .py_1p5()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_3()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .child(doc.description),
                                        )
                                        .child(
                                            div()
                                                .px_2()
                                                .py(px(2.0))
                                                .rounded_sm()
                                                .bg(rgb(BG_CARD))
                                                .border_1()
                                                .border_color(rgb(BORDER_HAIRLINE))
                                                .text_size(px(11.0))
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .whitespace_nowrap()
                                                .child(doc.keys),
                                        ),
                                )
                        })),
                    ),
                )
            }))
    }
}

impl Render for SettingsWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(target_os = "macos")]
        let top_inset = 36.0_f32;
        #[cfg(not(target_os = "macos"))]
        let top_inset = 14.0_f32;

        let start_drag = |ev: &MouseDownEvent, window: &mut Window, _: &mut App| {
            if ev.click_count >= 2 {
                window.titlebar_double_click();
            } else {
                window.start_window_move();
            }
        };

        div()
            .id("settings-window-root")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(rgb(BG_WINDOW))
            .text_color(rgb(TEXT_PRIMARY))
            .flex()
            .overflow_hidden()
            .on_key_down(cx.listener(Self::handle_key_down))
            // Left macOS NavigationSplitView Sidebar
            .child(
                div()
                    .w(px(210.0))
                    .h_full()
                    .flex_shrink_0()
                    .bg(rgb(BG_SIDEBAR))
                    .border_r_1()
                    .border_color(rgb(BORDER_HAIRLINE))
                    .flex()
                    .flex_col()
                    // Draggable traffic-light top zone
                    .child(
                        div()
                            .h(px(top_inset))
                            .w_full()
                            .flex_shrink_0()
                            .window_control_area(WindowControlArea::Drag)
                            .on_mouse_down(MouseButton::Left, start_drag),
                    )
                    .child(
                        div()
                            .px_3p5()
                            .pb_2()
                            .text_size(px(11.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_MUTED))
                            .child("SETTINGS"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .px_2p5()
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .children(SettingsTab::ALL.into_iter().map(|tab| {
                                let active = self.active_tab == tab;
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "set-tab-{tab:?}"
                                    ))))
                                    .px_2p5()
                                    .py_1p5()
                                    .rounded_md()
                                    .bg(if active {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BG_SIDEBAR)
                                    })
                                    .hover(|s| {
                                        s.bg(if active {
                                            rgb(ACCENT_BLUE)
                                        } else {
                                            rgb(0x27272e)
                                        })
                                    })
                                    .flex()
                                    .items_center()
                                    .gap_2p5()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |win, _, _, cx| {
                                        win.select_tab(tab, cx);
                                    }))
                                    .child(icons::icon(
                                        tab.icon(),
                                        15.0,
                                        if active { 0xffffff } else { TEXT_SECONDARY },
                                    ))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(if active {
                                                gpui::FontWeight::SEMIBOLD
                                            } else {
                                                gpui::FontWeight::MEDIUM
                                            })
                                            .text_color(if active {
                                                rgb(0xffffff)
                                            } else {
                                                rgb(TEXT_PRIMARY)
                                            })
                                            .child(tab.label()),
                                    )
                            })),
                    )
                    .child(
                        div()
                            .px_3p5()
                            .py_2p5()
                            .border_t_1()
                            .border_color(rgb(BORDER_HAIRLINE))
                            .text_size(px(10.5))
                            .text_color(rgb(TEXT_MUTED))
                            .child("Aagedal Photo Agent · Rust"),
                    ),
            )
            // Right Detail Area
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    // Draggable Detail Header
                    .child(
                        div()
                            .h(px(58.0))
                            .w_full()
                            .flex_shrink_0()
                            .px_6()
                            .border_b_1()
                            .border_color(rgb(BORDER_HAIRLINE))
                            .bg(rgb(0x1b1b1f))
                            .flex()
                            .items_center()
                            .justify_between()
                            .window_control_area(WindowControlArea::Drag)
                            .on_mouse_down(MouseButton::Left, start_drag)
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_base()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child(self.active_tab.label()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(self.active_tab.subtitle()),
                                    ),
                            )
                            .child(
                                div()
                                    .id("btn-close-settings-win")
                                    .px_2p5()
                                    .py_1()
                                    .rounded_md()
                                    .bg(rgb(BG_CARD))
                                    .border_1()
                                    .border_color(rgb(BORDER_HAIRLINE))
                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|_, _, window, _| {
                                        window.remove_window();
                                    }))
                                    .child("Done"),
                            ),
                    )
                    // Optional feedback toast banner
                    .when_some(self.banner_message.clone(), |col, (ok, msg)| {
                        col.child(
                            div()
                                .mx_6()
                                .mt_3()
                                .px_3()
                                .py_1p5()
                                .rounded_md()
                                .bg(if ok { rgb(0x183024) } else { rgb(0x3a1c22) })
                                .border_1()
                                .border_color(if ok { rgb(ACCENT_GREEN) } else { rgb(ACCENT_RED) })
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(if ok { rgb(0x86efac) } else { rgb(0xfca5a5) })
                                        .child(msg),
                                )
                                .child(
                                    div()
                                        .id("btn-dismiss-set-banner")
                                        .text_xs()
                                        .text_color(rgb(TEXT_MUTED))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|win, _, _, cx| {
                                            win.banner_message = None;
                                            cx.notify();
                                        }))
                                        .child("✕"),
                                ),
                        )
                    })
                    // Scrollable Content Pane
                    .child(
                        div()
                            .id("settings-scroll-body")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .px_6()
                            .py_5()
                            .child(match self.active_tab {
                                SettingsTab::General => {
                                    self.render_general_tab(cx).into_any_element()
                                }
                                SettingsTab::Metadata => {
                                    self.render_metadata_tab(cx).into_any_element()
                                }
                                SettingsTab::Templates => {
                                    self.render_templates_tab(cx).into_any_element()
                                }
                                SettingsTab::Keywords => {
                                    self.render_keywords_tab(cx).into_any_element()
                                }
                                SettingsTab::Faces => self.render_faces_tab(cx).into_any_element(),
                                SettingsTab::StructuredImport => {
                                    self.render_structured_import_tab(cx).into_any_element()
                                }
                                SettingsTab::Shortcuts => {
                                    self.render_shortcuts_tab(cx).into_any_element()
                                }
                            }),
                    ),
            )
    }
}
