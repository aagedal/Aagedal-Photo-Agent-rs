// First, so `tr!` is in scope in every module below.
#[macro_use]
mod l10n;
mod locale_format;
mod activity_history;
mod ai_assist;
mod ai_mask_downloads;
mod ai_masking;
mod analysis;
mod anonymizer;
mod app;
mod app_paths;
#[cfg(target_os = "macos")]
mod apple_speech;
mod approved_keywords_settings;
mod atomic_json_store;
mod audio_capture;
mod browser_pane_session;
mod browser_pane_tree;
mod c2pa_signing;
mod camera_raw_settings;
mod caption_names;
mod caption_people;
mod compat_migrations;
mod coreml_auraface;
mod conflict_recovery;
mod deadline;
mod deadline_preflight;
mod deadline_profile_store;
mod delivery_journal;
mod delivery_plan;
mod delivery_staging;
mod delivery_upload;
mod delivery_workflow;
mod delivery_receipt;
mod delivery_receipts;
mod decoder;
mod develop_controls;
mod develop_fidelity;
mod device_sync;
mod dictation;
mod dng_converter;
mod edits;
mod exif_orientation;
mod export;
mod file_ops;
mod face_models;
mod face_data_store;
mod face_id;
mod face_scan_signature;
mod face_clustering;
mod face_doubt;
mod face_grid;
mod face_review_text;
mod face_review;
mod face_scan_review;
mod face_review_jersey;
mod faces;
mod folder_slots;
mod known_people;
mod known_people_package;
mod layer_id;
mod known_people_match;
mod swift_codec;
mod geo;
mod hdr_delivery;
mod gpu_edits;
mod import_ledger;
mod ingest;
mod jersey_crops;
mod jersey_data;
mod jersey_detect;
mod jersey_faces;
mod jersey_ocr;
mod jersey_resolve;
mod jersey_review;
mod jersey_scan;
mod inline_mentions;
mod keyboard;
mod keychain;
mod lightroom;
mod list_store;
mod list_watcher;
mod macos_edr;
mod mask_raster;
mod mcp;
mod newer_format;
mod match_roster;
mod match_setup;
mod mcp_authorization;
mod mcp_authorization_edit;
mod mcp_patch_apply;
mod mcp_planning;
mod mcp_teams;
mod mcp_templates;
mod menus;
mod metadata;
mod metadata_review_fields;
mod metadata_sidecar;
mod metadata_strip;
mod metadata_tools;
mod metadata_validation;
mod mission_compat;
mod mission_match_seed;
mod mission_plans_file;
mod pdf;
mod perf_log;
mod person_names_links;
mod person_names_team_import;
mod person_names_vocabulary;
mod person_shown_status;
mod planning;
mod recent_folders;
mod rename;
mod reservation_lock;
#[cfg(test)]
mod real_data_tests;
mod settings_window;
mod shortcuts;
mod removed_photo_cleanup;
mod sidecar_ownership;
mod photo_companions;
mod iptc_json;
mod metadata_write_policy;
mod pending_metadata;
mod photo_versions;
mod similarity;
mod match_quick_pick;
mod sports_match_variables;
mod structured_edit;
mod structured_import;
mod swift_bookmark;
mod swift_c2pa;
mod swift_codable;
mod swift_lists;
mod swift_deadline;
mod icu_date;
mod rename_recipe_store;
mod swift_rename_recipe;
mod swift_text;
mod swift_tz;
mod swift_defaults;
mod swift_ftp;
mod swift_json;
mod swift_layers;
mod swift_settings;
mod swift_templates;
mod swift_transfer_prefs;
mod swift_url;
mod swift_watermarks;
mod tone_points;
mod team_emblem;
mod team_review_queue;
mod team_storage;
mod teams;
mod teams_library;
mod teams_person_names;
mod template_apply_mode;
mod template_autocomplete;
mod template_preview;
mod templates;
#[cfg(test)]
mod test_support;
mod trash;
mod ui;
mod upload;
mod updater;
mod variable_provenance;
mod video_tools;
mod voice_memo;
mod voice_memo_transcript;
mod web_import;
mod whats_new;

use app::PhotoApp;
use gpui::{
    App, AppContext, Bounds, TitlebarOptions, WindowBounds, WindowOptions, point, px, size,
};
use std::path::PathBuf;

pub mod menu_actions {
    use gpui::actions;

    actions!(
        aagedal_photo_agent,
        [
            Quit,
            OpenFolder,
            LoadDemo,
            RefreshFolder,
            ToggleIngest,
            ToggleExport,
            QuickExport,
            ExportMetadataCsv,
            ExportContactSheet,
            ToggleUpload,
            ToggleRename,
            ToggleTrash,
            MoveToTrash,
            Undo,
            Redo,
            SelectAll,
            DeselectOthers,
            CopyMetadata,
            PasteMetadata,
            CopyEdits,
            PasteEdits,
            CopyImagePaths,
            AutoTone,
            ResetEdits,
            ToggleBeforeAfter,
            ToggleClippingOverlay,
            ViewPlanning,
            ViewBrowser,
            ViewLoupe,
            ViewCaption,
            ViewCompare,
            ViewDeliver,
            ViewAnalysis,
            ViewFaces,
            ViewEdit,
            ToggleSidebar,
            ToggleInspector,
            ToggleFaceBar,
            TogglePairRawJpeg,
            SortBySimilarity,
            Rate0,
            Rate1,
            Rate2,
            Rate3,
            Rate4,
            Rate5,
            ToggleReject,
            LabelNone,
            LabelRed,
            LabelYellow,
            LabelGreen,
            LabelBlue,
            LabelPurple,
            LabelCyan,
            LabelBrown,
            LabelTrash,
            ToggleAutoAdvance,
            ClearFilters,
            SaveMetadata,
            SaveAndExpandMetadata,
            CopyPreviousMetadata,
            CopyPreviousPeopleOnly,
            FixNextMetadataIssue,
            ToggleVariables,
            ToggleTemplates,
            QuickApplyTemplate,
            ToggleKeywords,
            ToggleTeams,
            ToggleMetadataTools,
            ScanFaces,
            ApplyFaces,
            ToggleExpandedFaces,
            OpenSettings,
            OpenTemplateEditor,
            OpenStructuredImport,
            ImportLightroomCatalog,
            OpenKnownPeople,
            OpenWebImport,
            OpenVideoPlayer,
            OpenVoiceTranscription,
            ShowShortcuts,
            MinimizeWindow,
            ZoomWindow,
        ]
    );
}

fn main() {
    perf_log::init();
    l10n::init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let initial_dir = match args.first().map(|s| s.as_str()) {
        Some("--demo") => decoder::ensure_demo_folder().ok(),
        Some(path_str) => {
            let p = PathBuf::from(path_str);
            if p.is_dir() {
                Some(p)
            } else if p.is_file() {
                p.parent().map(PathBuf::from)
            } else {
                eprintln!("Path not found: {path_str}");
                None
            }
        }
        None => None,
    };

    gpui_platform::application().run(move |cx: &mut App| {
        cx.set_global(keyboard::Keymap::load_shared());
        menus::install(cx);
        cx.activate(true);
        #[cfg(target_os = "macos")]
        {
            const APP_ICON_DOCK_PNG: &[u8] = include_bytes!("../assets/AppIcon-dock.png");
            macos_edr::set_application_icon_png(APP_ICON_DOCK_PNG);
        }

        let bounds = Bounds::centered(None, size(px(1480.0), px(920.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("Aagedal Photo Agent".into()),
                appears_transparent: true,
                traffic_light_position: Some(point(px(14.0), px(18.0))),
            }),
            app_owns_titlebar_drag: true,
            ..Default::default()
        };

        cx.open_window(options, move |window, cx| {
            window.set_window_title("Aagedal Photo Agent");
            cx.new(|cx| PhotoApp::new(initial_dir, window, cx))
        })
        .detach();
    });
}
