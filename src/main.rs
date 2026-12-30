mod ai_assist;
mod ai_mask_downloads;
mod ai_masking;
mod analysis;
mod app;
mod app_paths;
#[cfg(target_os = "macos")]
mod apple_speech;
mod approved_keywords_settings;
mod atomic_json_store;
mod audio_capture;
mod c2pa_signing;
mod camera_raw_settings;
mod caption_names;
mod compat_migrations;
mod conflict_recovery;
mod deadline;
mod decoder;
mod develop_controls;
mod device_sync;
mod dictation;
mod dng_converter;
mod edits;
mod export;
mod face_models;
mod face_data_store;
mod face_id;
mod face_scan_signature;
mod face_clustering;
mod face_doubt;
mod face_review;
mod faces;
mod known_people;
mod known_people_match;
mod swift_codec;
mod geo;
mod gpu_edits;
mod import_ledger;
mod ingest;
mod jersey_crops;
mod jersey_data;
mod jersey_detect;
mod jersey_ocr;
mod jersey_resolve;
mod jersey_review;
mod jersey_scan;
mod inline_mentions;
mod keychain;
mod lightroom;
mod list_store;
mod list_watcher;
mod macos_edr;
mod mcp;
mod match_roster;
mod match_setup;
mod mcp_teams;
mod metadata;
mod metadata_sidecar;
mod metadata_tools;
mod mission_compat;
mod pdf;
mod person_names_links;
mod person_names_team_import;
mod person_names_vocabulary;
mod planning;
mod rename;
mod reservation_lock;
mod settings_window;
mod shortcuts;
mod similarity;
mod structured_edit;
mod structured_import;
mod swift_c2pa;
mod swift_codable;
mod swift_lists;
mod swift_deadline;
mod swift_defaults;
mod swift_ftp;
mod swift_json;
mod swift_settings;
mod swift_templates;
mod swift_transfer_prefs;
mod swift_url;
mod team_storage;
mod teams;
mod teams_person_names;
mod template_autocomplete;
mod template_preview;
mod templates;
mod trash;
mod ui;
mod upload;
mod variable_provenance;
mod video_tools;
mod voice_memo;
mod web_import;

use app::PhotoApp;
use gpui::{
    App, AppContext, Bounds, KeyBinding, Menu, MenuItem, SystemMenuType, TitlebarOptions,
    WindowBounds, WindowOptions, point, px, size,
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
            LabelOrange,
            LabelYellow,
            LabelGreen,
            LabelCyan,
            LabelBlue,
            LabelPurple,
            LabelPink,
            LabelGray,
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

fn build_app_menus() -> Vec<Menu> {
    use menu_actions::*;
    vec![
        Menu::new("Aagedal Photo Agent").items([
            MenuItem::action("Settings...", OpenSettings),
            MenuItem::action("Keyboard Shortcuts...", ShowShortcuts),
            MenuItem::separator(),
            MenuItem::os_submenu("Services", SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action("Quit Aagedal Photo Agent", Quit),
        ]),
        Menu::new("File").items([
            MenuItem::action("Open Folder...", OpenFolder),
            MenuItem::action("Ingest / Import Photos...", ToggleIngest),
            MenuItem::action("Web Import / Downloads...", OpenWebImport),
            MenuItem::action("Video Player & Still Extraction...", OpenVideoPlayer),
            MenuItem::action("Batch Transcribe Voice Memos (Whisper)...", OpenVoiceTranscription),
            MenuItem::action("Import Lightroom Catalog (.lrcat)...", ImportLightroomCatalog),
            MenuItem::action("Load Demo Assignment", LoadDemo),
            MenuItem::action("Refresh Folder", RefreshFolder),
            MenuItem::separator(),
            MenuItem::action("Batch Rename...", ToggleRename),
            MenuItem::action("Export Studio...", ToggleExport),
            MenuItem::action("Quick Export Selection", QuickExport),
            MenuItem::action("Export Metadata CSV...", ExportMetadataCsv),
            MenuItem::action("Export HTML Contact Sheet...", ExportContactSheet),
            MenuItem::separator(),
            MenuItem::action("Move to Trash", MoveToTrash),
            MenuItem::action("Manage Folder Trash...", ToggleTrash),
        ]),
        Menu::new("Edit").items([
            MenuItem::action("Undo", Undo),
            MenuItem::action("Redo", Redo),
            MenuItem::separator(),
            MenuItem::action("Select All Visible", SelectAll),
            MenuItem::action("Deselect Others", DeselectOthers),
            MenuItem::separator(),
            MenuItem::action("Copy Metadata", CopyMetadata),
            MenuItem::action("Paste Metadata", PasteMetadata),
            MenuItem::action("Copy Edit Adjustments", CopyEdits),
            MenuItem::action("Paste Edit Adjustments", PasteEdits),
            MenuItem::action("Copy Image Path(s)", CopyImagePaths),
            MenuItem::separator(),
            MenuItem::action("Auto Tone", AutoTone),
            MenuItem::action("Before / After Original", ToggleBeforeAfter),
            MenuItem::action("Clipping Overlay (J)", ToggleClippingOverlay),
            MenuItem::action("Reset Edits", ResetEdits),
        ]),
        Menu::new("View").items([
            MenuItem::action("Planning Workspace", ViewPlanning),
            MenuItem::action("Organize (Browser Grid)", ViewBrowser),
            MenuItem::action("Develop (Edit)", ViewEdit),
            MenuItem::action("Review (Caption Workspace)", ViewCaption),
            MenuItem::action("Deliver Workspace", ViewDeliver),
            MenuItem::action("Analysis Workspace", ViewAnalysis),
            MenuItem::separator(),
            MenuItem::action("Loupe Preview", ViewLoupe),
            MenuItem::action("Side-by-Side Compare", ViewCompare),
            MenuItem::action("Face Groups View", ViewFaces),
            MenuItem::separator(),
            MenuItem::action("Toggle Left Sidebar", ToggleSidebar),
            MenuItem::action("Toggle Right Inspector", ToggleInspector),
            MenuItem::action("Toggle Face Strip", ToggleFaceBar),
            MenuItem::action("Pair RAW + JPEG", TogglePairRawJpeg),
            MenuItem::separator(),
            MenuItem::action("Sort by Visual Similarity", SortBySimilarity),
            MenuItem::action("Clear All Filters", ClearFilters),
        ]),
        Menu::new("Rating & Label").items([
            MenuItem::action("Clear Rating (0)", Rate0),
            MenuItem::action("★  1 Star", Rate1),
            MenuItem::action("★★  2 Stars", Rate2),
            MenuItem::action("★★★  3 Stars", Rate3),
            MenuItem::action("★★★★  4 Stars", Rate4),
            MenuItem::action("★★★★★  5 Stars", Rate5),
            MenuItem::action("Toggle Reject Flag", ToggleReject),
            MenuItem::separator(),
            MenuItem::action("Label: None", LabelNone),
            MenuItem::action("Label: Red", LabelRed),
            MenuItem::action("Label: Orange", LabelOrange),
            MenuItem::action("Label: Yellow", LabelYellow),
            MenuItem::action("Label: Green", LabelGreen),
            MenuItem::action("Label: Cyan", LabelCyan),
            MenuItem::action("Label: Blue", LabelBlue),
            MenuItem::action("Label: Purple", LabelPurple),
            MenuItem::action("Label: Pink", LabelPink),
            MenuItem::action("Label: Gray", LabelGray),
            MenuItem::separator(),
            MenuItem::action("Toggle Auto-Advance", ToggleAutoAdvance),
        ]),
        Menu::new("Metadata").items([
            MenuItem::action("Save Metadata", SaveMetadata),
            MenuItem::action("Save & Expand {Variables}", SaveAndExpandMetadata),
            MenuItem::action("Copy Previous Photo Metadata", CopyPreviousMetadata),
            MenuItem::action(
                if cfg!(target_os = "macos") {
                    "Copy People Only (⌃⇧P)"
                } else {
                    "Copy People Only (Ctrl+Alt+Shift+P)"
                },
                CopyPreviousPeopleOnly,
            ),
            MenuItem::action("Jump to Next Missing Field", FixNextMetadataIssue),
            MenuItem::separator(),
            MenuItem::action("Variables { }...", ToggleVariables),
            MenuItem::action("Quick-Apply Metadata Template (⌘T)...", QuickApplyTemplate),
            MenuItem::action("Template Editor (⇧⌘T)...", OpenTemplateEditor),
            MenuItem::action("Structured Metadata Import (CSV/TSV/JSON)...", OpenStructuredImport),
            MenuItem::action("Import Lightroom Catalog (.lrcat)...", ImportLightroomCatalog),
            MenuItem::action("Structured Keywords & IPTC Topics...", ToggleKeywords),
            MenuItem::action("Team Manager & Rosters...", ToggleTeams),
            MenuItem::action("Batch Find & Replace / Shift Time...", ToggleMetadataTools),
            MenuItem::separator(),
            MenuItem::action("Scan Faces in Folder", ScanFaces),
            MenuItem::action("Expanded Face Group View...", ToggleExpandedFaces),
            MenuItem::action("Known People Library...", OpenKnownPeople),
            MenuItem::action("Apply Named Faces (L→R)", ApplyFaces),
        ]),
        Menu::new("Delivery").items([
            MenuItem::action("Upload / Delivery Queue...", ToggleUpload),
            MenuItem::action("Batch Rename...", ToggleRename),
        ]),
        Menu::new("Window").items([
            MenuItem::action("Minimize", MinimizeWindow),
            MenuItem::action("Zoom", ZoomWindow),
        ]),
        Menu::new("Help").items([MenuItem::action("Keyboard Shortcuts", ShowShortcuts)]),
    ]
}

fn main() {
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
        cx.on_action(|_: &menu_actions::Quit, cx| cx.quit());
        #[cfg(target_os = "macos")]
        cx.bind_keys([
            KeyBinding::new("cmd-q", menu_actions::Quit, None),
            KeyBinding::new("cmd-,", menu_actions::OpenSettings, None),
        ]);
        #[cfg(not(target_os = "macos"))]
        cx.bind_keys([
            KeyBinding::new("ctrl-q", menu_actions::Quit, None),
            KeyBinding::new("ctrl-,", menu_actions::OpenSettings, None),
        ]);
        cx.set_menus(build_app_menus());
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
