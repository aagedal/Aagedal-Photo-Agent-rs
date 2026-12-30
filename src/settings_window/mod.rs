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
use crate::template_preview::TemplatePreviewSampleField;
use crate::keyboard::KeyChord;
use crate::shortcuts::{
    KeyboardLayoutKind, ShortcutCategory, ShortcutContext, ShortcutModifiers, keyboard_rows,
};
use crate::structured_import::{
    MetadataImportMergeMode, StructuredImportPreview, StructuredKeywordList,
    StructuredKeywordNode, StructuredMetadataBatch, build_import_preview,
    export_app_backup, export_structured_keywords_text, import_app_backup,
    import_structured_keyword_file, parse_pm_code_replacements, parse_structured_metadata_file,
};
use crate::app::{APPROVED_KEYWORDS_TITLE, KEYWORD_LISTS_TITLE, PERSON_NAMES_TITLE};
use crate::templates::{
    ApprovedKeywordsMode, FieldApplyMode, MetadataFieldId, MetadataRequirementLevel,
    MetadataTemplate, app_config_dir, assign_template_shortcut, export_templates_to_path,
    import_templates_from_path, save_custom_variables, save_templates,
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

use crate::ui::theme::{
    ACCENT_BLUE, ACCENT_GREEN, SETTINGS_ACCENT_BLUE_DIM as ACCENT_BLUE_DIM,
    SETTINGS_ACCENT_RED as ACCENT_RED, SETTINGS_BG_CARD as BG_CARD,
    SETTINGS_BG_CARD_HOVER as BG_CARD_HOVER, SETTINGS_BG_GROUP as BG_GROUP,
    SETTINGS_BG_INPUT as BG_INPUT, SETTINGS_BG_SIDEBAR as BG_SIDEBAR,
    SETTINGS_BG_WINDOW as BG_WINDOW, SETTINGS_BORDER_HAIRLINE as BORDER_HAIRLINE,
    SETTINGS_BORDER_STRONG as BORDER_STRONG, SETTINGS_TEXT_MUTED as TEXT_MUTED,
    SETTINGS_TEXT_PRIMARY as TEXT_PRIMARY, SETTINGS_TEXT_SECONDARY as TEXT_SECONDARY,
};

mod caption_names;
mod develop;
mod general_meta;
mod import;
mod keywords_faces;
mod shortcuts;
mod structured_editor;
mod template_live;
mod templates;
mod transcription;

pub use self::develop::DevelopSettingsSubtab;
use self::template_live::TemplateLiveEditorState;
use self::templates::TemplateEditorBuffers;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetadataSettingsSubtab {
    General,
    Fields,
    Variables,
}

impl MetadataSettingsSubtab {
    pub const ALL: [Self; 3] = [Self::General, Self::Fields, Self::Variables];

    pub fn title(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Fields => "Metadata Fields",
            Self::Variables => "Variables",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeywordsSettingsSubtab {
    Structured,
    Approved,
    Backup,
}

impl KeywordsSettingsSubtab {
    pub const ALL: [Self; 3] = [Self::Structured, Self::Approved, Self::Backup];

    pub fn title(self) -> &'static str {
        match self {
            Self::Structured => "Structured Keywords",
            Self::Approved => "Approved Keywords",
            Self::Backup => "Import & Backup",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    General,
    Metadata,
    Templates,
    Keywords,
    StructuredPersonShown,
    Faces,
    Transcription,
    Develop,
    ToolsSync,
    StructuredImport,
    Shortcuts,
}

impl SettingsTab {
    pub const ALL: [Self; 11] = [
        Self::General,
        Self::Metadata,
        Self::Templates,
        Self::Keywords,
        Self::StructuredPersonShown,
        Self::Faces,
        Self::Transcription,
        Self::Develop,
        Self::ToolsSync,
        Self::StructuredImport,
        Self::Shortcuts,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Metadata => "Metadata",
            Self::Templates => "Templates",
            Self::Keywords => "Keywords",
            Self::StructuredPersonShown => "Person Names",
            Self::Faces => "Faces & People",
            Self::Transcription => "Transcription & AI",
            Self::Develop => "Develop",
            Self::ToolsSync => "Codecs, C2PA & Sync",
            Self::StructuredImport => "Import & Backup",
            Self::Shortcuts => "Shortcuts",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            Self::General => "Workspace appearance, culling workflow, and startup preferences",
            Self::Metadata => "Default IPTC stamp values, custom {variables}, and customizable Metadata Fields",
            Self::Templates => "Create, organize, and edit reusable IPTC/XMP metadata templates",
            Self::Keywords => "Structured Keyword trees, Approved Keywords vocabulary, and list backups",
            Self::StructuredPersonShown => "Photo Mechanic-style person tree with [Categories], {Synonyms}, and #keywords",
            Self::Faces => "Face clustering sensitivity and global Known People identity library",
            Self::Transcription => "FFmpeg Whisper + Silero VAD voice memos, VLM Auto Draft & Description Assistant, and ONNX models",
            Self::Develop => "Global Develop section order, optional slider visibility, and AI mask model downloads",
            Self::ToolsSync => "AVIF/JXL HDR codecs, C2PA PKCS#12 signing, Adobe DNG Converter fallback, and cross-device sync",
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
            Self::StructuredPersonShown => icons::TEAM_USERS,
            Self::Faces => icons::FACE_SCAN,
            Self::Transcription => icons::EDIT_SPARK,
            Self::Develop => icons::SLIDERS,
            Self::ToolsSync => icons::SHIELD_CHECK,
            Self::StructuredImport => icons::STRUCTURED_DOC,
            Self::Shortcuts => icons::KEYBOARD,
        }
    }

    const METADATA_FIELDS_SUBTAB_TERMS: &'static [&'static str] = &[
        "Visible and required fields",
        "Metadata Fields",
        "Headline minimum length",
        "Description minimum length",
        "Reset Layout to Defaults",
        "Editorial & Wire Details",
        "Creator Contact Information",
        "Creator Contact Info",
        "Location Created",
        "Location Shown",
        "Headline",
        "Description",
        "Extended Description",
        "Keywords",
        "Person Shown",
        "Creators",
        "Copyright",
        "Rights Usage Terms",
        "Credit",
        "Source",
        "Caption Writer",
        "Job ID",
        "Event",
        "City",
        "State",
        "Country",
        "Sublocation",
        "Digital Source Type",
    ];

    const METADATA_VARIABLES_SUBTAB_TERMS: &'static [&'static str] = &[
        "Variables",
        "Initials",
        "List Variable Separators",
        "Separators",
        "Final separator",
        "Conditional Prefixes & Suffixes",
        "Conditional Prefixes",
        "Affixes",
        "Prefix",
        "Suffix",
        "persons:title",
        "persons:titleFirst",
        "persons:titleAfter",
        "Left-to-Right Names",
        "From left",
        "Fra venstre",
        "Phrase",
    ];

    const STRUCTURED_KEYWORDS_SUBTAB_TERMS: &'static [&'static str] = &[
        "Structured Keywords",
        "Structured Keyword Lists",
        "IPTC Media Topics",
        "Parent Categories",
        "Synonyms",
        "List & IPTC Options",
        "Active lists",
    ];

    const APPROVED_KEYWORDS_SUBTAB_TERMS: &'static [&'static str] = &[
        "Approved Keywords",
        "Approved list",
        "When typing a non-approved keyword",
        "Always allow keywords from a structured list",
    ];

    const BACKUP_KEYWORDS_SUBTAB_TERMS: &'static [&'static str] = &[
        "Import & Backup",
        "Import / Export",
        "Export lists",
        "Restore from Backup",
        "Backup",
    ];

    pub fn search_terms(self) -> Vec<&'static str> {
        match self {
            Self::General => vec![
                "General",
                "Browser",
                "Thumbnails",
                "Always show sub-folders in browser",
                "Sub-folders",
                "Auto-Advance",
                "Auto-Save",
                "RAW",
                "Sort Order",
                "Sidebar",
                "Startup",
            ],
            Self::Metadata => {
                let mut terms = vec![
                    "Metadata",
                    "Default Creator",
                    "Copyright",
                    "Custom Variables",
                    "Place-name language",
                    "Reverse Geocoding",
                ];
                terms.extend_from_slice(Self::METADATA_FIELDS_SUBTAB_TERMS);
                terms.extend_from_slice(Self::METADATA_VARIABLES_SUBTAB_TERMS);
                terms
            }
            Self::Templates => vec!["Templates", "Metadata Templates", "Presets", "Variables"],
            Self::Keywords => {
                let mut terms = vec!["Keywords"];
                terms.extend_from_slice(Self::STRUCTURED_KEYWORDS_SUBTAB_TERMS);
                terms.extend_from_slice(Self::APPROVED_KEYWORDS_SUBTAB_TERMS);
                terms.extend_from_slice(Self::BACKUP_KEYWORDS_SUBTAB_TERMS);
                terms
            }
            Self::StructuredPersonShown => vec![
                "Person Names",
                // Legacy name kept as a search alias (PR #168 rename).
                "Structured Person Shown",
                "Person Shown",
                "Add category names as keywords",
                "category names",
                "Alternate spellings",
                "Related keywords",
                "Import from File",
                "Export to File",
                "Clear",
            ],
            Self::Faces => vec![
                "Faces",
                "Face Recognition",
                "Known People",
                "AuraFace",
                "SCRFD",
                "Similarity Threshold",
                "Tiled Detection",
                "Auto-Match",
            ],
            Self::Transcription => vec![
                "Transcription",
                "Whisper",
                "Silero VAD",
                "FFmpeg",
                "Voice Memo",
                "VLM",
                "Ollama",
                "AI",
                "Description Assistant",
                "OCR",
                "Sports Vision",
            ],
            Self::Develop => Self::develop_search_terms(),
            Self::ToolsSync => vec![
                "C2PA",
                "Signing",
                "PKCS12",
                "p12",
                "pfx",
                "AVIF",
                "JPEG XL",
                "JXL",
                "HDR",
                "DNG Converter",
                "Sync",
                "iCloud",
            ],
            Self::StructuredImport => vec![
                "Import",
                "Backup",
                "Lightroom",
                "lrcat",
                "CSV",
                "TSV",
                "JSON",
                "Code Replacements",
            ],
            Self::Shortcuts => vec!["Shortcuts", "Keyboard", "Keybindings", "Control"],
        }
    }

    fn normalized_query_tokens(query: &str, stop_words: &[&str]) -> Vec<String> {
        let raw: Vec<String> = query
            .trim()
            .split_whitespace()
            .map(|t| t.to_lowercase())
            .collect();
        let filtered: Vec<String> = raw
            .iter()
            .filter(|tok| tok.as_str() != "&" && !stop_words.contains(&tok.as_str()))
            .cloned()
            .collect();
        if filtered.is_empty() { raw } else { filtered }
    }

    pub fn recommended_metadata_subtab(query: &str) -> MetadataSettingsSubtab {
        let tokens = Self::normalized_query_tokens(query, &["metadata"]);
        if tokens.is_empty() {
            return MetadataSettingsSubtab::General;
        }
        let matches_vars = tokens.iter().all(|tok| {
            Self::METADATA_VARIABLES_SUBTAB_TERMS
                .iter()
                .any(|term| term.to_lowercase().contains(tok.as_str()))
        });
        if matches_vars {
            return MetadataSettingsSubtab::Variables;
        }
        let matches_fields = tokens.iter().all(|tok| {
            Self::METADATA_FIELDS_SUBTAB_TERMS
                .iter()
                .any(|term| term.to_lowercase().contains(tok.as_str()))
        });
        if matches_fields {
            MetadataSettingsSubtab::Fields
        } else {
            MetadataSettingsSubtab::General
        }
    }

    pub fn recommended_keywords_subtab(query: &str) -> KeywordsSettingsSubtab {
        let tokens = Self::normalized_query_tokens(query, &["keywords", "keyword", "lists", "list"]);
        if tokens.is_empty() {
            return KeywordsSettingsSubtab::Structured;
        }
        let score = |terms: &[&str]| -> usize {
            tokens
                .iter()
                .filter(|tok| terms.iter().any(|t| t.to_lowercase().contains(tok.as_str())))
                .count()
        };
        let approved_score = score(Self::APPROVED_KEYWORDS_SUBTAB_TERMS);
        let backup_score = score(Self::BACKUP_KEYWORDS_SUBTAB_TERMS);
        let structured_score = score(Self::STRUCTURED_KEYWORDS_SUBTAB_TERMS);
        if approved_score == tokens.len() && approved_score > structured_score {
            return KeywordsSettingsSubtab::Approved;
        }
        if backup_score == tokens.len() && backup_score > structured_score {
            return KeywordsSettingsSubtab::Backup;
        }
        if approved_score > structured_score && approved_score >= backup_score {
            return KeywordsSettingsSubtab::Approved;
        }
        if backup_score > structured_score && backup_score > approved_score {
            return KeywordsSettingsSubtab::Backup;
        }
        KeywordsSettingsSubtab::Structured
    }

    pub fn matches_query(self, query: &str) -> bool {
        let tokens = Self::normalized_query_tokens(query, &[]);
        if tokens.is_empty() {
            return true;
        }
        let terms = self.search_terms();
        tokens.iter().all(|tok| {
            terms
                .iter()
                .any(|term| term.to_lowercase().contains(tok.as_str()))
        })
    }

    pub fn search_selection(current: Self, query: &str) -> Self {
        if query.trim().is_empty() {
            return current;
        }
        if current.matches_query(query) {
            return current;
        }
        // A tab naming the whole phrase wins over scattered token matches ("Person Names" vs
        // Metadata's "Person Shown" + "Left-to-Right Names").
        let phrase = query.trim().to_lowercase();
        Self::ALL
            .into_iter()
            .find(|t| {
                t.search_terms()
                    .iter()
                    .any(|term| term.to_lowercase().contains(&phrase))
            })
            .or_else(|| Self::ALL.into_iter().find(|t| t.matches_query(query)))
            .unwrap_or(current)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum SettingsInputId {
    // Settings global search
    SettingsSearch,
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
    TplSample(TemplatePreviewSampleField),
    // Structured Keywords & Approved Keywords
    KwNewListName,
    KwNewCategory,
    KwNewTag,
    KwSearch,
    ApprovedKwAdd,
    // Structured Person Shown
    PersonNewCategory,
    PersonNewName,
    PersonNewTitle,
    PersonRelatedKw,
    PersonSearch,
    /// Search field of the structured editors' Move to Category… sheet.
    MoveSheetSearch,
    /// Inline rename field of a structured editor row.
    StructuredRename,
    /// Field of a structured editor row's title or synonym popover.
    StructuredPopover,
    // Metadata -> Variables (Initials, List Separators, Conditional Affixes)
    UserInitials,
    VarSepPerson,
    VarSepPersonFinal,
    VarSepTitleAfter,
    VarSepTitleAfterFinal,
    VarSepKeyword,
    VarSepKeywordFinal,
    CaptionNamePhrase,
    CaptionNameConjunction,
    VarAffixToken,
    VarAffixPrefix,
    VarAffixSuffix,
    // Faces / Known People
    KnownPeopleSearch,
    RenameKnownPerson(crate::face_id::PersonId),
    // Shortcuts search
    ShortcutSearch,
    ShortcutPresetName,
    // Transcription & AI
    TxFfmpegPath,
    TxWhisperModel,
    TxVadModel,
    VlmEndpointUrl,
    VlmModelName,
    VlmApiKey,
    // Codecs, C2PA & Sync
    C2paToolPath,
    C2paAuthor,
    C2paTsaUrl,
    C2paP12Passphrase,
    DngConverterPath,
    SyncFolderPath,
}


pub struct SettingsWindow {
    app: Entity<PhotoApp>,
    _app_sub: Subscription,
    focus_handle: FocusHandle,
    active_tab: SettingsTab,
    metadata_subtab: MetadataSettingsSubtab,
    keywords_subtab: KeywordsSettingsSubtab,
    settings_search_buf: TextFieldBuffer,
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
    tpl_live: TemplateLiveEditorState,

    // Structured Keywords & Approved Keywords state
    selected_kw_list_index: usize,
    kw_new_list_buf: TextFieldBuffer,
    kw_new_cat_buf: TextFieldBuffer,
    kw_new_tag_buf: TextFieldBuffer,
    kw_search_buf: TextFieldBuffer,
    approved_kw_add_buf: TextFieldBuffer,

    // Structured Person Shown inline editor state
    person_new_cat_buf: TextFieldBuffer,
    person_new_name_buf: TextFieldBuffer,
    person_new_title_buf: TextFieldBuffer,
    person_related_kw_buf: TextFieldBuffer,
    person_search_buf: TextFieldBuffer,
    pending_sps_import_path: Option<PathBuf>,
    structured_editor: structured_editor::StructuredEditorState,

    // Metadata -> Variables subtab buffers (Initials, List Separators, Conditional Affixes)
    user_initials_buf: TextFieldBuffer,
    var_sep_person_buf: TextFieldBuffer,
    var_sep_person_final_buf: TextFieldBuffer,
    var_sep_title_after_buf: TextFieldBuffer,
    var_sep_title_after_final_buf: TextFieldBuffer,
    var_sep_keyword_buf: TextFieldBuffer,
    var_sep_keyword_final_buf: TextFieldBuffer,
    caption_name_phrase_buf: TextFieldBuffer,
    caption_name_conjunction_buf: TextFieldBuffer,
    var_affix_token_buf: TextFieldBuffer,
    var_affix_prefix_buf: TextFieldBuffer,
    var_affix_suffix_buf: TextFieldBuffer,

    // Read-only sibling-app discovered Whisper & Description models (PR #165)
    discovered_whisper_models: Vec<crate::voice_memo::DiscoveredWhisperModel>,
    discovered_desc_models: Vec<crate::ai_assist::DiscoveredDescriptionModel>,

    // Faces / Known People state
    known_search_buf: TextFieldBuffer,
    known_rename_buf: TextFieldBuffer,
    neural_face_status: NeuralFaceStatus,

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
    kb_recording: Option<(crate::keyboard::Command, usize)>,
    kb_pending: Option<shortcuts::KbPending>,
    kb_name_prompt: Option<shortcuts::KbNamePrompt>,
    kb_preset_name_buf: TextFieldBuffer,
    kb_pane: shortcuts::KbPane,
    kb_category: Option<crate::keyboard::Category>,

    // Settings → Develop (Sliders reorder / visibility, Masking Models)
    develop: develop::DevelopSettingsState,

    // Transcription, VLM AI, C2PA Signing, DNG Converter & Cross-Device Sync
    tx_settings: crate::voice_memo::TranscriptionSettings,
    tx_ffmpeg_buf: TextFieldBuffer,
    tx_whisper_model_buf: TextFieldBuffer,
    tx_vad_model_buf: TextFieldBuffer,
    tx_language_buf: TextFieldBuffer,
    vlm_settings: crate::ai_assist::VlmSettings,
    vlm_endpoint_buf: TextFieldBuffer,
    vlm_model_buf: TextFieldBuffer,
    vlm_apikey_buf: TextFieldBuffer,
    c2pa_settings: crate::c2pa_signing::C2paSigningSettings,
    c2pa_tool_buf: TextFieldBuffer,
    c2pa_author_buf: TextFieldBuffer,
    c2pa_tsa_buf: TextFieldBuffer,
    c2pa_p12_pass_buf: TextFieldBuffer,
    dng_settings: crate::dng_converter::DngConverterSettings,
    dng_path_buf: TextFieldBuffer,
    sync_settings: crate::device_sync::DeviceSyncSettings,
    sync_folder_buf: TextFieldBuffer,
}

impl SettingsWindow {
    pub fn new(
        app: Entity<PhotoApp>,
        initial_tab: SettingsTab,
        initial_template_index: Option<usize>,
        initial_metadata_subtab: Option<MetadataSettingsSubtab>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);

        // The close button asks before dropping unsaved list edits, like ⌘W.
        let this = cx.entity().downgrade();
        window.on_window_should_close(cx, move |_, cx| {
            this.update(cx, |win, cx| win.settings_close_allowed(cx))
                .unwrap_or(true)
        });

        let _app_sub = cx.observe(&app, |this, _, cx| {
            this.reconcile_keyword_selection(cx);
            this.refresh_import_preview(cx);
            if this.active_tab == SettingsTab::Faces {
                this.neural_face_status = NeuralFaceStatus::probe();
            }
            cx.notify();
        });

        let (defaults, sel_tpl_idx, active_tpl, user_initials, var_seps) = {
            let a = app.read(cx);
            let idx = initial_template_index
                .unwrap_or(0)
                .min(a.templates.len().saturating_sub(1));
            (
                a.export_workspace_settings(),
                idx,
                a.templates.get(idx).cloned(),
                a.user_initials.clone(),
                a.variable_list_separators.clone(),
            )
        };
        let discovered_whisper_models = crate::voice_memo::discover_shared_whisper_models();
        let discovered_desc_models = crate::ai_assist::discover_shared_description_models();

        let mut tpl_buf = TemplateEditorBuffers::default();
        if let Some(ref t) = active_tpl {
            tpl_buf.load_from(t);
        }
        let tpl_live = TemplateLiveEditorState::new(&user_initials);

        let tx_settings = crate::voice_memo::load_transcription_settings();
        let vlm_settings = crate::ai_assist::load_vlm_settings();
        let c2pa_settings = crate::c2pa_signing::load_c2pa_settings();
        let dng_settings = crate::dng_converter::load_dng_converter_settings();
        let sync_settings = crate::device_sync::load_device_sync_settings();

        Self {
            app,
            _app_sub,
            focus_handle,
            active_tab: initial_tab,
            metadata_subtab: initial_metadata_subtab.unwrap_or(MetadataSettingsSubtab::General),
            keywords_subtab: KeywordsSettingsSubtab::Structured,
            settings_search_buf: TextFieldBuffer::single_line(""),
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
            tpl_live,
            selected_kw_list_index: 0,
            kw_new_list_buf: TextFieldBuffer::single_line(""),
            kw_new_cat_buf: TextFieldBuffer::single_line(""),
            kw_new_tag_buf: TextFieldBuffer::single_line(""),
            kw_search_buf: TextFieldBuffer::single_line(""),
            approved_kw_add_buf: TextFieldBuffer::single_line(""),
            person_new_cat_buf: TextFieldBuffer::single_line(""),
            person_new_name_buf: TextFieldBuffer::single_line(""),
            person_new_title_buf: TextFieldBuffer::single_line(""),
            person_related_kw_buf: TextFieldBuffer::single_line(""),
            person_search_buf: TextFieldBuffer::single_line(""),
            pending_sps_import_path: None,
            structured_editor: Default::default(),
            user_initials_buf: TextFieldBuffer::single_line(user_initials),
            caption_name_phrase_buf: TextFieldBuffer::single_line(
                crate::caption_names::current_settings().direction_phrase,
            ),
            caption_name_conjunction_buf: TextFieldBuffer::single_line(
                crate::caption_names::current_settings().conjunction,
            ),
            var_sep_person_buf: TextFieldBuffer::single_line(var_seps.person_separator),
            var_sep_person_final_buf: TextFieldBuffer::single_line(var_seps.person_final_separator),
            var_sep_title_after_buf: TextFieldBuffer::single_line(
                var_seps.person_title_after_separator,
            ),
            var_sep_title_after_final_buf: TextFieldBuffer::single_line(
                var_seps.person_title_after_final_separator,
            ),
            var_sep_keyword_buf: TextFieldBuffer::single_line(var_seps.keyword_separator),
            var_sep_keyword_final_buf: TextFieldBuffer::single_line(
                var_seps.keyword_final_separator,
            ),
            var_affix_token_buf: TextFieldBuffer::single_line("{persons:titleFirst}"),
            var_affix_prefix_buf: TextFieldBuffer::single_line(""),
            var_affix_suffix_buf: TextFieldBuffer::single_line(""),
            discovered_whisper_models,
            discovered_desc_models,
            known_search_buf: TextFieldBuffer::single_line(""),
            known_rename_buf: TextFieldBuffer::single_line(""),
            neural_face_status: NeuralFaceStatus::probe(),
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
            kb_recording: None,
            kb_pending: None,
            kb_name_prompt: None,
            kb_preset_name_buf: TextFieldBuffer::single_line(""),
            kb_pane: shortcuts::KbPane::default(),
            kb_category: None,
            develop: Default::default(),
            tx_ffmpeg_buf: TextFieldBuffer::single_line(tx_settings.ffmpeg_path.clone()),
            tx_whisper_model_buf: TextFieldBuffer::single_line(
                tx_settings.whisper_model_path.clone(),
            ),
            tx_vad_model_buf: TextFieldBuffer::single_line(
                tx_settings.silero_vad_model_path.clone(),
            ),
            tx_language_buf: TextFieldBuffer::single_line(tx_settings.language.clone()),
            tx_settings,
            vlm_endpoint_buf: TextFieldBuffer::single_line(vlm_settings.endpoint_url.clone()),
            vlm_model_buf: TextFieldBuffer::single_line(vlm_settings.model_name.clone()),
            vlm_apikey_buf: TextFieldBuffer::single_line(vlm_settings.api_key.clone()),
            vlm_settings,
            c2pa_tool_buf: TextFieldBuffer::single_line(c2pa_settings.c2patool_path.clone()),
            c2pa_author_buf: TextFieldBuffer::single_line(c2pa_settings.author_name.clone()),
            c2pa_tsa_buf: TextFieldBuffer::single_line(c2pa_settings.tsa_url.clone()),
            c2pa_p12_pass_buf: TextFieldBuffer::single_line(""),
            c2pa_settings,
            dng_path_buf: TextFieldBuffer::single_line(dng_settings.converter_path.clone()),
            dng_settings,
            sync_folder_buf: TextFieldBuffer::single_line(sync_settings.sync_folder.clone()),
            sync_settings,
        }
    }

    pub fn select_tab(&mut self, tab: SettingsTab, cx: &mut Context<Self>) {
        self.active_tab = tab;
        self.active_input = None;
        let q = self.settings_search_buf.value.clone();
        self.sync_subtab_for_search(&q, tab);
        if tab == SettingsTab::Templates {
            self.sync_selected_template_into_buffers(cx);
        } else if tab == SettingsTab::StructuredImport {
            self.refresh_import_preview(cx);
        } else if tab == SettingsTab::Faces {
            self.neural_face_status = NeuralFaceStatus::probe();
        }
        cx.notify();
    }

    pub fn select_metadata_subtab(
        &mut self,
        subtab: MetadataSettingsSubtab,
        cx: &mut Context<Self>,
    ) {
        self.active_tab = SettingsTab::Metadata;
        self.metadata_subtab = subtab;
        self.active_input = None;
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
        let initials = self.user_initials_buf.value.clone();
        self.app.update(cx, |app, cx| {
            app.default_creator = creator;
            app.default_copyright = copyright;
            app.default_credit = credit;
            app.default_source = source;
            app.default_rights_usage_terms = rights;
            app.default_caption_writer = writer;
            app.user_initials = initials;
            app.save_workspace_settings();
            cx.notify();
        });
    }

    fn commit_variable_list_separators(&mut self, cx: &mut Context<Self>) {
        let p_sep = self.var_sep_person_buf.value.clone();
        let p_fin = self.var_sep_person_final_buf.value.clone();
        let ta_sep = self.var_sep_title_after_buf.value.clone();
        let ta_fin = self.var_sep_title_after_final_buf.value.clone();
        let kw_sep = self.var_sep_keyword_buf.value.clone();
        let kw_fin = self.var_sep_keyword_final_buf.value.clone();
        self.app.update(cx, |app, cx| {
            app.variable_list_separators.person_separator = p_sep;
            app.variable_list_separators.person_final_separator = p_fin;
            app.variable_list_separators.person_title_after_separator = ta_sep;
            app.variable_list_separators.person_title_after_final_separator = ta_fin;
            app.variable_list_separators.keyword_separator = kw_sep;
            app.variable_list_separators.keyword_final_separator = kw_fin;
            crate::variable_provenance::save_variable_list_separators(
                &app.variable_list_separators,
            );
            cx.notify();
        });
    }

    /// Left-to-Right Names phrase and conjunction (SwiftUI c143b45c).
    fn commit_caption_name_list(&mut self, cx: &mut Context<Self>) {
        crate::caption_names::save_custom_words(
            &self.caption_name_phrase_buf.value,
            &self.caption_name_conjunction_buf.value,
        );
        self.app.update(cx, |_, cx| cx.notify());
    }

    fn is_var_sep_field(id: SettingsInputId) -> bool {
        matches!(
            id,
            SettingsInputId::VarSepPerson
                | SettingsInputId::VarSepPersonFinal
                | SettingsInputId::VarSepTitleAfter
                | SettingsInputId::VarSepTitleAfterFinal
                | SettingsInputId::VarSepKeyword
                | SettingsInputId::VarSepKeywordFinal
        )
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
            SettingsInputId::SettingsSearch => Some(&mut self.settings_search_buf),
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
            SettingsInputId::TplSample(f) => Some(self.tpl_live.sample_buf_mut(f)),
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
            SettingsInputId::ApprovedKwAdd => Some(&mut self.approved_kw_add_buf),
            SettingsInputId::PersonNewCategory => Some(&mut self.person_new_cat_buf),
            SettingsInputId::PersonNewName => Some(&mut self.person_new_name_buf),
            SettingsInputId::PersonNewTitle => Some(&mut self.person_new_title_buf),
            SettingsInputId::PersonRelatedKw => Some(&mut self.person_related_kw_buf),
            SettingsInputId::PersonSearch => Some(&mut self.person_search_buf),
            SettingsInputId::MoveSheetSearch => {
                self.structured_editor.move_sheet.as_mut().map(|s| &mut s.query)
            }
            SettingsInputId::StructuredRename => Some(&mut self.structured_editor.rename_buf),
            SettingsInputId::StructuredPopover => Some(&mut self.structured_editor.popover_buf),
            SettingsInputId::UserInitials => Some(&mut self.user_initials_buf),
            SettingsInputId::VarSepPerson => Some(&mut self.var_sep_person_buf),
            SettingsInputId::VarSepPersonFinal => Some(&mut self.var_sep_person_final_buf),
            SettingsInputId::VarSepTitleAfter => Some(&mut self.var_sep_title_after_buf),
            SettingsInputId::VarSepTitleAfterFinal => Some(&mut self.var_sep_title_after_final_buf),
            SettingsInputId::VarSepKeyword => Some(&mut self.var_sep_keyword_buf),
            SettingsInputId::VarSepKeywordFinal => Some(&mut self.var_sep_keyword_final_buf),
            SettingsInputId::CaptionNamePhrase => Some(&mut self.caption_name_phrase_buf),
            SettingsInputId::CaptionNameConjunction => {
                Some(&mut self.caption_name_conjunction_buf)
            }
            SettingsInputId::VarAffixToken => Some(&mut self.var_affix_token_buf),
            SettingsInputId::VarAffixPrefix => Some(&mut self.var_affix_prefix_buf),
            SettingsInputId::VarAffixSuffix => Some(&mut self.var_affix_suffix_buf),
            SettingsInputId::KnownPeopleSearch => Some(&mut self.known_search_buf),
            SettingsInputId::RenameKnownPerson(_) => Some(&mut self.known_rename_buf),
            SettingsInputId::ShortcutSearch => Some(&mut self.shortcut_search_buf),
            SettingsInputId::ShortcutPresetName => Some(&mut self.kb_preset_name_buf),
            SettingsInputId::TxFfmpegPath => Some(&mut self.tx_ffmpeg_buf),
            SettingsInputId::TxWhisperModel => Some(&mut self.tx_whisper_model_buf),
            SettingsInputId::TxVadModel => Some(&mut self.tx_vad_model_buf),
            SettingsInputId::VlmEndpointUrl => Some(&mut self.vlm_endpoint_buf),
            SettingsInputId::VlmModelName => Some(&mut self.vlm_model_buf),
            SettingsInputId::VlmApiKey => Some(&mut self.vlm_apikey_buf),
            SettingsInputId::C2paToolPath => Some(&mut self.c2pa_tool_buf),
            SettingsInputId::C2paAuthor => Some(&mut self.c2pa_author_buf),
            SettingsInputId::C2paTsaUrl => Some(&mut self.c2pa_tsa_buf),
            SettingsInputId::C2paP12Passphrase => Some(&mut self.c2pa_p12_pass_buf),
            SettingsInputId::DngConverterPath => Some(&mut self.dng_path_buf),
            SettingsInputId::SyncFolderPath => Some(&mut self.sync_folder_buf),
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
                | SettingsInputId::UserInitials
        )
    }

    fn handle_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();

        // Recording a shortcut takes every key, including ones menus would handle, so reserved
        // chords can be explained rather than run.
        if self.kb_recording.is_some() && self.active_input.is_none() {
            self.kb_record_key(event, cx);
            cx.stop_propagation();
            return;
        }
        let mods = crate::keyboard::canonical_modifiers(&event.keystroke.modifiers);

        // Cmd/Ctrl+W closes Settings, asking first when list edits are unsaved.
        // Keys this window uses are consumed, so a menu item with the same chord can't also run
        // in the main window.
        if crate::keyboard::is_command_chord(&event.keystroke, "w") {
            cx.stop_propagation();
            self.request_close_settings(window, cx);
            return;
        }

        // Structured list editors: Move sheet keys, and ⇧⌘T (Move To…).
        if self.handle_move_sheet_key(key, cx) {
            cx.stop_propagation();
            return;
        }
        if mods == crate::keyboard::KeyMods::COMMAND | crate::keyboard::KeyMods::SHIFT
            && key.eq_ignore_ascii_case("t")
            && self.move_selected_row_shortcut(cx)
        {
            cx.stop_propagation();
            return;
        }
        // Their alerts, rename and popover fields, ⌘S / ⌘N and row keys.
        if self.handle_structured_editor_key(event, cx) {
            cx.stop_propagation();
            return;
        }

        if let Some(field) = self.active_input {
            if self.handle_template_autocomplete_key(field, event, cx) {
                cx.stop_propagation();
                return;
            }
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
            if !matches!(action, TextKeyAction::Ignored) {
                cx.stop_propagation();
            }
            match action {
                TextKeyAction::Changed => {
                    if field == SettingsInputId::SettingsSearch {
                        let q = self.settings_search_buf.value.clone();
                        let next_tab = SettingsTab::search_selection(self.active_tab, &q);
                        self.active_tab = next_tab;
                        self.sync_subtab_for_search(&q, next_tab);
                    } else if Self::is_template_field(field) {
                        self.commit_template_buffers(cx);
                    } else if let SettingsInputId::TplSample(f) = field {
                        self.tpl_live.commit_sample_field(f);
                    } else if Self::is_default_meta_field(field) {
                        self.commit_metadata_defaults(cx);
                    } else if Self::is_var_sep_field(field) {
                        self.commit_variable_list_separators(cx);
                    } else if matches!(
                        field,
                        SettingsInputId::CaptionNamePhrase
                            | SettingsInputId::CaptionNameConjunction
                    ) {
                        self.commit_caption_name_list(cx);
                    } else if field == SettingsInputId::MoveSheetSearch {
                        self.move_sheet_query_changed();
                    }
                    self.refresh_template_autocomplete(field, true);
                    cx.notify();
                }
                TextKeyAction::CursorMoved => {
                    self.refresh_template_autocomplete(field, false);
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
            cx.stop_propagation();
            self.request_close_settings(window, cx);
        }
    }

    fn handle_submit(&mut self, field: SettingsInputId, cx: &mut Context<Self>) {
        match field {
            SettingsInputId::ShortcutPresetName => self.kb_submit_name(cx),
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
                    let saved = self.app.update(cx, |app, cx| {
                        let saved = app.update_keyword_lists(|lists| {
                            lists.push(StructuredKeywordList {
                                id: format!("custom-{}", slug.trim_matches('-')),
                                name: name.clone(),
                                enabled: true,
                                source_format: "custom".to_string(),
                                nodes: Vec::new(),
                            });
                            lists.len().saturating_sub(1)
                        });
                        cx.notify();
                        saved
                    });
                    match saved {
                        Ok(new_idx) => {
                            self.kw_new_list_buf.clear();
                            self.request_keyword_list_switch(new_idx, cx);
                            self.set_banner(true, format!("Created structured keyword list '{name}'"));
                        }
                        Err(err) => self.set_banner(false, err.message(KEYWORD_LISTS_TITLE)),
                    }
                }
            }
            SettingsInputId::KwNewCategory | SettingsInputId::KwNewTag => {
                let cat_name = self.kw_new_cat_buf.value.trim().to_string();
                let tag_name = self.kw_new_tag_buf.value.trim().to_string();
                if !cat_name.is_empty() || !tag_name.is_empty() {
                    let saved = {
                        let saved = self.edit_draft_list(structured_editor::EditorTarget::KeywordList, |list| {
                        {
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
                                        ..Default::default()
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
                        }
                        }, cx);
                        saved
                    };
                    match saved {
                        Ok(()) => {
                            self.kw_new_tag_buf.clear();
                            self.set_banner(true, "Added a structured keyword entry — review and Save to commit.");
                        }
                        Err(err) => self.set_banner(false, err.message(KEYWORD_LISTS_TITLE)),
                    }
                }
            }
            SettingsInputId::ApprovedKwAdd => {
                let raw = self.approved_kw_add_buf.value.trim().to_string();
                if !raw.is_empty() {
                    let saved = self.app.update(cx, |app, cx| {
                        let saved = app.update_approved_keywords(|list| {
                            let mut added = 0usize;
                            for tok in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                                if !list.iter().any(|k| k.eq_ignore_ascii_case(tok)) {
                                    list.push(tok.to_string());
                                    added += 1;
                                }
                            }
                            added
                        });
                        if saved.is_ok() {
                            // Mirror for backups and device sync of the workspace settings.
                            app.save_workspace_settings();
                        }
                        cx.notify();
                        saved
                    });
                    match saved {
                        Ok(added) => {
                            self.approved_kw_add_buf.clear();
                            if added > 0 {
                                self.set_banner(true, format!("Added {added} approved keyword(s)"));
                            }
                        }
                        Err(err) => self.set_banner(false, err.message(APPROVED_KEYWORDS_TITLE)),
                    }
                }
            }
            SettingsInputId::PersonNewCategory
            | SettingsInputId::PersonNewName
            | SettingsInputId::PersonNewTitle
            | SettingsInputId::PersonRelatedKw => {
                let cat_name = self.person_new_cat_buf.value.trim().to_string();
                let person_name = self.person_new_name_buf.value.trim().to_string();
                let person_title = crate::structured_import::sanitized_structured_title(Some(
                    &self.person_new_title_buf.value,
                ));
                let rel_kw = self.person_related_kw_buf.value.trim().to_string();
                if !cat_name.is_empty() || !person_name.is_empty() {
                    let saved = {
                        let saved = self.edit_draft_list(structured_editor::EditorTarget::PersonNames, |list| {
                        let related: Vec<String> = rel_kw
                            .split(',')
                            .map(|s| s.trim().trim_start_matches('#').trim().to_string())
                            .filter(|s| !s.is_empty())
                            .collect();
                        if !cat_name.is_empty() {
                            if let Some(cat_node) = list
                                .nodes
                                .iter_mut()
                                .find(|n| n.non_exportable && n.name.eq_ignore_ascii_case(&cat_name))
                            {
                                if !person_name.is_empty() {
                                    if let Some(existing) = cat_node
                                        .children
                                        .iter_mut()
                                        .find(|c| {
                                            crate::structured_import::canonical_keyword_key(&c.name)
                                                == crate::structured_import::canonical_keyword_key(
                                                    &person_name,
                                                )
                                        })
                                    {
                                        if person_title.is_some() {
                                            existing.title = person_title.clone();
                                        }
                                        for rk in &related {
                                            if !existing
                                                .related_keywords
                                                .iter()
                                                .any(|x| x.eq_ignore_ascii_case(rk))
                                            {
                                                existing.related_keywords.push(rk.clone());
                                            }
                                        }
                                    } else {
                                        cat_node.children.push(StructuredKeywordNode {
                                            name: person_name.clone(),
                                            title: person_title.clone(),
                                            related_keywords: related,
                                            ..Default::default()
                                        });
                                    }
                                }
                            } else {
                                let mut cat_node = StructuredKeywordNode {
                                    name: cat_name.clone(),
                                    non_exportable: true,
                                    ..Default::default()
                                };
                                if !person_name.is_empty() {
                                    cat_node.children.push(StructuredKeywordNode {
                                        name: person_name.clone(),
                                        title: person_title.clone(),
                                        related_keywords: related,
                                        ..Default::default()
                                    });
                                }
                                list.nodes.push(cat_node);
                            }
                        } else if !person_name.is_empty() {
                            if !list.set_title_for_person(&person_name, person_title.as_deref()) {
                                list.nodes.push(StructuredKeywordNode {
                                    name: person_name.clone(),
                                    title: person_title.clone(),
                                    related_keywords: related,
                                    ..Default::default()
                                });
                            }
                        }
                        }, cx);
                        saved
                    };
                    match saved {
                        Ok(()) => {
                            self.person_new_name_buf.clear();
                            self.person_new_title_buf.clear();
                            self.person_related_kw_buf.clear();
                            self.set_banner(true, "Updated the Person Names tree — review and Save to commit.");
                        }
                        Err(err) => self.set_banner(false, err.message(PERSON_NAMES_TITLE)),
                    }
                }
            }
            SettingsInputId::VarAffixToken
            | SettingsInputId::VarAffixPrefix
            | SettingsInputId::VarAffixSuffix => {
                let tok = self.var_affix_token_buf.value.trim().to_string();
                let pfx = self.var_affix_prefix_buf.value.clone();
                let sfx = self.var_affix_suffix_buf.value.clone();
                if !tok.is_empty() {
                    let rule = crate::variable_provenance::VariableAffixRule::new(tok, pfx, sfx);
                    let canon = rule.canonical_key();
                    self.app.update(cx, |app, cx| {
                        if let Some(ex) = app
                            .variable_affix_rules
                            .iter_mut()
                            .find(|r| r.canonical_key() == canon)
                        {
                            ex.prefix = rule.prefix;
                            ex.suffix = rule.suffix;
                            ex.is_enabled = true;
                        } else {
                            app.variable_affix_rules.push(rule);
                        }
                        crate::variable_provenance::save_variable_affix_rules(
                            &app.variable_affix_rules,
                        );
                        cx.notify();
                    });
                    self.var_affix_prefix_buf.clear();
                    self.var_affix_suffix_buf.clear();
                    self.set_banner(true, "Saved conditional variable affix rule");
                }
            }
            SettingsInputId::RenameKnownPerson(pid) => {
                let new_name = self.known_rename_buf.value.trim().to_string();
                if !new_name.is_empty() {
                    self.app.update(cx, |app, cx| {
                        if app.known_people.rename_person(pid, &new_name) {
                            app.save_known_people_logged();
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

    fn sync_subtab_for_search(&mut self, query: &str, tab: SettingsTab) {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return;
        }
        match tab {
            SettingsTab::Metadata => {
                self.metadata_subtab = SettingsTab::recommended_metadata_subtab(trimmed);
            }
            SettingsTab::Keywords => {
                self.keywords_subtab = SettingsTab::recommended_keywords_subtab(trimmed);
            }
            SettingsTab::Develop => self.set_develop_subtab_for_search(trimmed),
            _ => {}
        }
    }

    fn pick_structured_person_shown_file(&mut self, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose a Person Names file (.txt or .json)".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update(cx, |win, cx| {
                    let has_existing = !win.app.read(cx).structured_person_shown.nodes.is_empty();
                    if has_existing {
                        win.pending_sps_import_path = Some(path);
                        cx.notify();
                    } else {
                        win.perform_structured_person_shown_import(path, cx);
                    }
                });
            }
        })
        .detach();
    }

    fn perform_structured_person_shown_import(
        &mut self,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) {
        self.pending_sps_import_path = None;
        match import_structured_keyword_file(&path) {
            Ok(mut lists) if !lists.is_empty() => {
                let mut imported = lists.remove(0);
                imported.id = "structured-person-shown".to_string();
                imported.name = "Structured Person Shown".to_string();
                let count = imported.count_leaves();
                let saved = self.app.update(cx, |app, cx| {
                    let saved = app.update_person_names(|list| *list = imported);
                    cx.notify();
                    saved
                });
                match saved {
                    Ok(()) => {
                        self.structured_editor
                            .drop_draft(structured_editor::EditorTarget::PersonNames);
                        self.set_banner(true, format!("Imported Person Names ({count} names)"))
                    }
                    Err(err) => self.set_banner(false, err.message(PERSON_NAMES_TITLE)),
                }
            }
            Ok(_) => {}
            Err(e) => {
                self.set_banner(false, format!("Import failed: {e}"));
            }
        }
        cx.notify();
    }

    fn export_structured_person_shown(&mut self, cx: &mut Context<Self>) {
        let list = self.app.read(cx).structured_person_shown.clone();
        let dir = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let receiver = cx.prompt_for_new_path(&dir, Some("Person Names.txt"));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(path))) = receiver.await {
                let text = export_structured_keywords_text(&list);
                let res = std::fs::write(&path, text);
                let _ = this.update(cx, |win, cx| {
                    match res {
                        Ok(()) => win.set_banner(
                            true,
                            format!("Exported Person Names to {}", path_file_name(&path)),
                        ),
                        Err(e) => win.set_banner(false, format!("Export failed: {e}")),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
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
                    let saved = app_handle.update(cx, |app, cx| {
                        let saved = app.update_keyword_lists(|lists| {
                            let mut last_idx = 0;
                            for list in imported_lists {
                                if let Some(pos) = lists
                                    .iter()
                                    .position(|l| l.name.eq_ignore_ascii_case(&list.name))
                                {
                                    // Keep the existing list's id (My Keywords stays keywords.txt).
                                    lists[pos].nodes = list.nodes;
                                    last_idx = pos;
                                } else {
                                    lists.push(list);
                                    last_idx = lists.len() - 1;
                                }
                            }
                            last_idx
                        });
                        if saved.is_ok() {
                            app.status_message = format!(
                                "Imported {count} structured keyword list(s) ({nodes} nodes)"
                            );
                        }
                        cx.notify();
                        saved
                    });
                    let _ = this.update(cx, |win, cx| {
                        match saved {
                            Ok(new_idx) => {
                                win.request_keyword_list_switch(new_idx, cx);
                                win.set_banner(
                                    true,
                                    format!("Imported {count} structured keyword list(s) ({nodes} terms)"),
                                );
                            }
                            Err(err) => win.set_banner(false, err.message(KEYWORD_LISTS_TITLE)),
                        }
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
                                app.code_replacements.insert(k.clone(), v.clone());
                                app.custom_vars.insert(k, v);
                            }
                            crate::templates::save_code_replacements(&app.code_replacements);
                            save_custom_variables(&app.custom_vars);
                            app.status_message = format!(
                                "Imported {count} Photo Mechanic code replacement(s) (\\code\\ & {{code}})"
                            );
                            cx.notify();
                        });
                        let _ = this.update(cx, |win, cx| {
                            win.set_banner(
                                true,
                                format!("Imported {count} code replacement(s) for \\code\\ and {{code}}"),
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

    /// A group card whose settings are shared with SwiftUI's preferences. While iCloud
    /// preference sync keeps a Rust change from reaching SwiftUI (D6), the card says so.
    fn render_synced_group_card(&self, title: &'static str, keys: &[&str]) -> gpui::Div {
        self.render_group_card(title)
            .children(crate::swift_settings::shadow_note(keys).map(|note| {
                div()
                    .px_1()
                    .text_size(px(10.5))
                    .text_color(rgb(TEXT_MUTED))
                    .child(format!("☁︎ {note}"))
            }))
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
}

impl Render for SettingsWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.apply_pending_structured_request(window, cx);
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
                            .px_2p5()
                            .pb_2()
                            .child(self.render_input(
                                SettingsInputId::SettingsSearch,
                                &self.settings_search_buf,
                                "Search settings…",
                                false,
                                cx,
                            )),
                    )
                    .child(
                        div()
                            .flex_1()
                            .px_2p5()
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .children(
                                SettingsTab::ALL
                                    .into_iter()
                                    .filter(|tab| tab.matches_query(&self.settings_search_buf.value))
                                    .map(|tab| {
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
                                    .on_click(cx.listener(|win, _, window, cx| {
                                        win.request_close_settings(window, cx);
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
                                SettingsTab::StructuredPersonShown => {
                                    self.render_structured_person_shown_tab(cx).into_any_element()
                                }
                                SettingsTab::Faces => self.render_faces_tab(cx).into_any_element(),
                                SettingsTab::Transcription => {
                                    self.render_transcription_tab(cx).into_any_element()
                                }
                                SettingsTab::Develop => {
                                    self.render_develop_tab(cx).into_any_element()
                                }
                                SettingsTab::ToolsSync => {
                                    self.render_tools_sync_tab(cx).into_any_element()
                                }
                                SettingsTab::StructuredImport => {
                                    self.render_structured_import_tab(cx).into_any_element()
                                }
                                SettingsTab::Shortcuts => {
                                    self.render_shortcuts_tab(cx).into_any_element()
                                }
                            }),
                    ),
            )
            .children(self.render_structured_editor_overlays(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_search_routes_controls_to_their_reorganized_tabs() {
        assert!(SettingsTab::StructuredPersonShown.matches_query("Person Names"));
        assert!(!SettingsTab::Faces.matches_query("Person Names"));
        assert!(!SettingsTab::Keywords.matches_query("Person Names"));
        // The legacy "Structured Person Shown" name still finds the renamed tab.
        assert!(SettingsTab::StructuredPersonShown.matches_query("Structured Person Shown"));
        assert!(!SettingsTab::Faces.matches_query("Structured Person Shown"));
        assert!(SettingsTab::StructuredPersonShown.matches_query("Import from File"));
        assert!(SettingsTab::StructuredPersonShown.matches_query("category names"));
        assert!(SettingsTab::Keywords.matches_query("restore backup"));
        assert!(SettingsTab::Metadata.matches_query("Metadata Fields"));
        assert_eq!(
            SettingsTab::search_selection(SettingsTab::General, "Person Names"),
            SettingsTab::StructuredPersonShown
        );
        assert_eq!(
            SettingsTab::search_selection(SettingsTab::General, "Structured Person Shown"),
            SettingsTab::StructuredPersonShown
        );
        assert_eq!(SettingsTab::StructuredPersonShown.label(), "Person Names");
    }

    #[test]
    fn subtab_search_routing_handles_multi_token_queries_and_new_labels() {
        assert!(SettingsTab::General.matches_query("sub-folders"));
        assert!(SettingsTab::Keywords.matches_query("Import & Backup"));
        assert!(
            SettingsTab::Keywords
                .matches_query("Always allow keywords from a structured list")
        );
        assert!(SettingsTab::Keywords.matches_query("List & IPTC Options"));
        assert!(SettingsTab::Metadata.matches_query("Creator Contact Information"));

        assert_eq!(
            SettingsTab::recommended_keywords_subtab("approved list"),
            KeywordsSettingsSubtab::Approved
        );
        assert_eq!(
            SettingsTab::recommended_keywords_subtab("keywords backup"),
            KeywordsSettingsSubtab::Backup
        );
        assert_eq!(
            SettingsTab::recommended_keywords_subtab("Import & Backup"),
            KeywordsSettingsSubtab::Backup
        );
        assert_eq!(
            SettingsTab::recommended_keywords_subtab("export lists"),
            KeywordsSettingsSubtab::Backup
        );
        assert_eq!(
            SettingsTab::recommended_keywords_subtab("IPTC Media Topics"),
            KeywordsSettingsSubtab::Structured
        );

        assert_eq!(
            SettingsTab::recommended_metadata_subtab("Creator Contact Information"),
            MetadataSettingsSubtab::Fields
        );
        assert_eq!(
            SettingsTab::recommended_metadata_subtab("minimum length"),
            MetadataSettingsSubtab::Fields
        );
        assert_eq!(
            SettingsTab::recommended_metadata_subtab("place-name language"),
            MetadataSettingsSubtab::General
        );
        // PR #165: Settings search routes List Variable Separators & Conditional Prefixes to Metadata -> Variables
        assert_eq!(
            SettingsTab::recommended_metadata_subtab("List Variable Separators"),
            MetadataSettingsSubtab::Variables
        );
        assert_eq!(
            SettingsTab::recommended_metadata_subtab("Conditional Prefixes"),
            MetadataSettingsSubtab::Variables
        );
        assert_eq!(
            SettingsTab::recommended_metadata_subtab("Initials"),
            MetadataSettingsSubtab::Variables
        );
    }

    /// Mirrors SwiftUI `SettingsSearchTests` Develop expectations (PR #166).
    #[test]
    fn develop_search_routes_masking_models_and_sliders_subtabs() {
        assert_eq!(SettingsTab::Develop.label(), "Develop");
        assert!(SettingsTab::Develop.matches_query("halation"));
        assert!(SettingsTab::Develop.matches_query("BiRefNet"));
        assert!(SettingsTab::Develop.matches_query("SkySeg"));
        assert!(SettingsTab::Develop.matches_query("SAM 2.1 Large"));
        assert!(SettingsTab::Develop.matches_query("Masking Models"));
        assert!(SettingsTab::Develop.matches_query("Develop Sliders"));
        assert!(SettingsTab::Develop.matches_query("Reset Order"));
        assert!(SettingsTab::Develop.matches_query("Hue / Saturation / Density"));
        assert!(SettingsTab::Develop.matches_query("Grain Size"));

        // The AI mask model terms moved out of Transcription & AI with the download UI.
        for term in ["BiRefNet", "SkySeg", "SAM 2.1", "Masking Models", "AI Mask"] {
            assert!(!SettingsTab::Transcription.matches_query(term), "{term}");
        }
        assert!(SettingsTab::Transcription.matches_query("Whisper"));
        assert_eq!(
            SettingsTab::search_selection(SettingsTab::Transcription, "BiRefNet"),
            SettingsTab::Develop
        );

        assert_eq!(
            SettingsTab::recommended_develop_subtab("BiRefNet"),
            DevelopSettingsSubtab::MaskingModels
        );
        assert_eq!(
            SettingsTab::recommended_develop_subtab("SkySeg"),
            DevelopSettingsSubtab::MaskingModels
        );
        assert_eq!(
            SettingsTab::recommended_develop_subtab("SAM 2.1 Large"),
            DevelopSettingsSubtab::MaskingModels
        );
        assert_eq!(
            SettingsTab::recommended_develop_subtab("Masking Models"),
            DevelopSettingsSubtab::MaskingModels
        );
        assert_eq!(
            SettingsTab::recommended_develop_subtab("develop download all"),
            DevelopSettingsSubtab::MaskingModels
        );
        assert_eq!(
            SettingsTab::recommended_develop_subtab("halation"),
            DevelopSettingsSubtab::Sliders
        );
        assert_eq!(
            SettingsTab::recommended_develop_subtab("Develop Sliders"),
            DevelopSettingsSubtab::Sliders
        );
        assert_eq!(
            SettingsTab::recommended_develop_subtab("develop"),
            DevelopSettingsSubtab::Sliders
        );
    }
}
