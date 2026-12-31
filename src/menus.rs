//! The menu bar, after SwiftUI's `.commands`: App, File, Edit, View, Rating & Label, Metadata,
//! Upload, Window and Help, in SwiftUI's order, with Rust-only items after a separator at the end
//! of each menu.
//!
//! Items for shortcut-profile commands show the user's chords. Their key bindings are display-only
//! (a context that never matches), so key presses always go through `PhotoApp::handle_key_down`;
//! a press the app doesn't use falls through to the menu bar, and a menu click dispatches
//! [`RunShortcutCommand`], which runs the same code as the key.
//!
//! [`refresh`] rebuilds the bar and bindings; it runs when the keymap or Open Recent changes.

use crate::app::PhotoApp;
use crate::app::clean_feed_output::CleanFeedMenu;
use crate::keyboard::{Command, KeyChord, KeyMods, KeyOs, Keymap, Profile};
use crate::menu_actions;
use crate::metadata::ColorLabel;
use gpui::{
    Action, App, Context, KeyBinding, KeyBindingContextPredicate, Menu, MenuItem,
    OsAction, SystemMenuType, Window,
};
use std::path::PathBuf;
use std::rc::Rc;

/// A context no element declares: bindings with it only label menu items.
const DISPLAY_ONLY_CONTEXT: &str = "AagedalMenuDisplayOnly";

const FEATURE_GUIDE_URL: &str = crate::whats_new::FEATURE_GUIDE_URL;
const KNOWN_LIMITATIONS_URL: &str = crate::whats_new::LIMITATIONS_URL;

/// Runs a shortcut-profile command, exactly as its key would.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = apa_menu, no_json)]
pub struct RunShortcutCommand {
    pub command: Command,
}

/// Runs a fixed key (⌘Z, ⌘C…) in the main window, as if it were pressed there.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = apa_menu, no_json)]
pub struct PressChord {
    pub chord: KeyChord,
}

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = apa_menu, no_json)]
pub struct OpenRecentFolder {
    pub path: PathBuf,
}

gpui::actions!(
    apa_menu,
    [
        About,
        CheckForUpdates,
        KeyboardShortcuts,
        HideApp,
        HideOthers,
        ShowAll,
        CloseWindow,
        CloseTab,
        Minimize,
        Zoom,
        EnterFullScreen,
        ClearRecentFolders,
        FeatureGuide,
        KnownLimitations,
        WhatsNew,
        ShortcutCheatsheet,
        ToggleNearestNeighborScaling,
    ]
);

fn chord(key: &str, mods: KeyMods) -> KeyChord {
    KeyChord::new(key, mods)
}

/// A key binding to install: the chord, the action it labels, and whether it only labels.
pub struct BindingSpec {
    pub chord: KeyChord,
    pub action: Box<dyn Action>,
    pub display_only: bool,
}

struct Builder<'a> {
    profile: &'a Profile,
    os: KeyOs,
    bindings: Vec<BindingSpec>,
}

impl Builder<'_> {
    fn bind(&mut self, chord: &KeyChord, action: Box<dyn Action>, display_only: bool) {
        // AppKit menus can't match ⇧ with a character whose shifted form differs (⇧1 types
        // "!"); elsewhere GPUI matches keystrokes itself.
        let menu_ok = self.os != KeyOs::Mac || chord.menu_can_match();
        if menu_ok && chord.gpui_keystroke_for(self.os).is_some() {
            self.bindings.push(BindingSpec { chord: chord.clone(), action, display_only });
        }
    }

    /// An item for a profile command, labelled with its menu chord.
    fn cmd(&mut self, title: &str, command: Command) -> MenuItem {
        let menu_chord = match command.culling_action() {
            Some(action) => self.profile.menu_chord_for_culling(action),
            None => self.profile.menu_chord(command, self.os),
        };
        let action = RunShortcutCommand { command };
        if let Some(c) = menu_chord {
            self.bind(&c, Box::new(action.clone()), true);
        }
        MenuItem::action(title.to_string(), action)
    }

    /// An item for a fixed key.
    fn fixed<A: Action + Clone>(&mut self, title: &str, action: A, chord: Option<KeyChord>) -> MenuItem {
        if let Some(c) = chord {
            self.bind(&c, Box::new(action.clone()), true);
        }
        MenuItem::action(title.to_string(), action)
    }

    fn press(&mut self, title: &str, key: &str, mods: KeyMods, os_action: Option<OsAction>) -> MenuItem {
        let c = chord(key, mods);
        let action = PressChord { chord: c.clone() };
        self.bind(&c, Box::new(action.clone()), true);
        match os_action {
            Some(os) => MenuItem::os_action(title.to_string(), action, os),
            None => MenuItem::action(title.to_string(), action),
        }
    }
}

/// The menu bar and its key bindings for `profile`, with no external display.
#[cfg(test)]
pub fn build(profile: &Profile, os: KeyOs, recent: &[(String, PathBuf)]) -> (Vec<Menu>, Vec<BindingSpec>) {
    build_with(profile, os, recent, &CleanFeedMenu::default())
}

/// [`build`], with the Clean Feed items for the current displays.
pub fn build_with(
    profile: &Profile,
    os: KeyOs,
    recent: &[(String, PathBuf)],
    feed: &CleanFeedMenu,
) -> (Vec<Menu>, Vec<BindingSpec>) {
    use Command as C;
    const CMD: KeyMods = KeyMods::COMMAND;
    let cmd_shift = KeyMods::COMMAND | KeyMods::SHIFT;
    let mac = os == KeyOs::Mac;
    let mut b = Builder { profile, os, bindings: Vec::new() };

    // App menu.
    let mut app_items = vec![
        b.fixed("About Aagedal Photo Agent", About, None),
        MenuItem::action("Check for Updates…", CheckForUpdates),
        MenuItem::separator(),
        b.fixed("Settings…", menu_actions::OpenSettings, Some(chord(",", CMD))),
        b.fixed("Keyboard Shortcuts…", KeyboardShortcuts, Some(chord("k", CMD | KeyMods::OPTION))),
    ];
    if mac {
        app_items.extend([
            MenuItem::separator(),
            MenuItem::os_submenu("Services", SystemMenuType::Services),
            MenuItem::separator(),
            b.fixed("Hide Aagedal Photo Agent", HideApp, Some(chord("h", CMD))),
            b.fixed("Hide Others", HideOthers, Some(chord("h", CMD | KeyMods::OPTION))),
            b.fixed("Show All", ShowAll, None),
        ]);
    }
    app_items.extend([
        MenuItem::separator(),
        b.fixed("Quit Aagedal Photo Agent", menu_actions::Quit, Some(chord("q", CMD))),
    ]);
    // Off macOS, where there is no native menu bar, Quit and Settings keep real bindings so they
    // work from every window.
    if !mac {
        b.bind(&chord("q", CMD), Box::new(menu_actions::Quit), false);
        b.bind(&chord(",", CMD), Box::new(menu_actions::OpenSettings), false);
    }

    // File.
    let mut recent_items: Vec<MenuItem> = recent
        .iter()
        .map(|(name, path)| MenuItem::action(name.clone(), OpenRecentFolder { path: path.clone() }))
        .collect();
    if !recent_items.is_empty() {
        recent_items.push(MenuItem::separator());
    }
    recent_items.push(MenuItem::action("Clear Menu", ClearRecentFolders).disabled(recent.is_empty()));
    let file = Menu::new("File").items([
        b.cmd("Open Folder...", C::OpenFolder),
        MenuItem::submenu(Menu::new("Open Recent").items(recent_items)),
        b.cmd("Import from Web URL…", C::ShowWebImport),
        b.cmd("Import Photos...", C::ShowImport),
        b.cmd("Back Up Edited Files...", C::BackupEditedFiles),
        MenuItem::separator(),
        b.cmd("Render Selected", C::RenderSelected),
        b.cmd("Advanced Export Selected...", C::AdvancedExportSelected),
        b.cmd("Render All", C::RenderAll),
        MenuItem::separator(),
        b.cmd("Save as JPEG", C::SaveAsJpeg),
        b.cmd("Save as PNG", C::SaveAsPng),
        MenuItem::separator(),
        b.cmd("Rename...", C::RenameSelected),
        b.cmd("Duplicate", C::DuplicateSelected),
        b.cmd("Open in Editor", C::OpenInEditor),
        MenuItem::separator(),
        b.fixed("Close", CloseWindow, Some(chord("w", CMD))),
        MenuItem::separator(),
        b.cmd("Refresh Folder", C::RefreshFolder),
        b.cmd("Quick Export Selection", C::QuickExport),
        MenuItem::action("Export Metadata CSV...", menu_actions::ExportMetadataCsv),
        MenuItem::action("Export HTML Contact Sheet...", menu_actions::ExportContactSheet),
        MenuItem::action("Video Player & Still Extraction...", menu_actions::OpenVideoPlayer),
        MenuItem::action("Batch Transcribe Voice Memos...", menu_actions::OpenVoiceTranscription),
        MenuItem::action("Import Lightroom Catalog (.lrcat)...", menu_actions::ImportLightroomCatalog),
        MenuItem::action("Load Demo Assignment", menu_actions::LoadDemo),
        MenuItem::action("Manage Folder Trash...", menu_actions::ToggleTrash),
    ]);

    // Edit.
    let redo = if mac { chord("z", cmd_shift) } else { chord("y", CMD) };
    let edit = Menu::new("Edit").items([
        b.press("Undo", "z", CMD, Some(OsAction::Undo)),
        {
            let action = PressChord { chord: redo.clone() };
            b.bind(&redo, Box::new(action.clone()), true);
            MenuItem::os_action("Redo", action, OsAction::Redo)
        },
        MenuItem::separator(),
        b.press("Cut", "x", CMD, Some(OsAction::Cut)),
        b.press("Copy", "c", CMD, Some(OsAction::Copy)),
        b.press("Paste", "v", CMD, Some(OsAction::Paste)),
        b.press("Select All", "a", CMD, Some(OsAction::SelectAll)),
        MenuItem::separator(),
        b.cmd("Move to Trash", C::DeleteSelected),
        b.cmd("Move Rejected to Folder", C::MoveRejectedToFolder),
        MenuItem::separator(),
        b.cmd("Rotate Right", C::RotateClockwise),
        b.cmd("Rotate Left", C::RotateCounterclockwise),
        b.cmd("Add New Mask", C::AddNewMask),
        b.cmd("Remove or Reset Selected Edit Layer", C::RemoveOrResetSelectedEditLayer),
        MenuItem::separator(),
        b.cmd("Auto Draft", C::AutoDraft),
        b.cmd("Reset All Edits", C::ResetAllEdits),
        b.cmd("Remove All IPTC Metadata", C::RemoveAllIptc),
        MenuItem::separator(),
        b.cmd("Deselect Others", C::DeselectOthers),
        b.cmd("Copy Develop Settings", C::CopyDevelopSettings),
        b.cmd("Paste Develop Settings", C::PasteDevelopSettings),
        b.cmd("Copy Image Path(s)", C::CopyImagePaths),
        MenuItem::action("Auto Tone", menu_actions::AutoTone),
        b.cmd("Before / After", C::BeforeAfter),
        MenuItem::action("Clipping Overlay", menu_actions::ToggleClippingOverlay),
    ]);

    // View.
    let view = Menu::new("View").items([
        b.cmd("Toggle Sidebar", C::ToggleSidebar),
        MenuItem::separator(),
        b.cmd("Caption Workspace", C::OpenCaptionWorkspace),
        MenuItem::action("Planning", menu_actions::ViewPlanning),
        MenuItem::action("Deliver", menu_actions::ViewDeliver),
        MenuItem::action("Image Analysis", menu_actions::ViewAnalysis),
        b.cmd("Compare Two Images", C::CompareTwoImages),
        b.cmd("Metadata Review", C::MetadataReview),
        MenuItem::separator(),
        b.cmd("Previous Image", C::SelectPreviousImage),
        b.cmd("Next Image", C::SelectNextImage),
        MenuItem::separator(),
        b.cmd("New Tab", C::NewBrowserTab),
        MenuItem::action("Close Tab", CloseTab),
        b.cmd("Show Next Tab", C::ShowNextBrowserTab),
        b.cmd("Show Previous Tab", C::ShowPreviousBrowserTab),
        MenuItem::separator(),
        b.cmd("Toggle HDR", C::ToggleHdr),
        // SwiftUI's "Image Scaling" section.
        MenuItem::action("Nearest-Neighbor Scaling", ToggleNearestNeighborScaling)
            .checked(crate::app::image_scaling::nearest_neighbor_enabled()),
        MenuItem::separator(),
        b.cmd("Waveform", C::ScopeWaveform),
        b.cmd("Parade", C::ScopeParade),
        b.cmd("Vectorscope", C::ScopeVectorscope),
        b.cmd("Gamut", C::ScopeGamut),
        MenuItem::separator(),
        b.cmd("Toggle Gamut Clipping", C::ToggleGamutClipping),
        MenuItem::separator(),
    ]
    .into_iter()
    .chain({
        let toggle = b.cmd(feed.toggle_title(), C::ToggleCleanFeed);
        crate::app::clean_feed_output::menu_items(feed, toggle)
    })
    .chain([
        b.fixed(
            "Enter Full Screen",
            EnterFullScreen,
            Some(if mac { chord("f", KeyMods::CONTROL | CMD) } else { chord("f11", KeyMods::NONE) }),
        ),
        MenuItem::separator(),
        b.cmd("Organize", C::Organize),
        MenuItem::action("Develop", menu_actions::ViewEdit),
        MenuItem::action("Full Screen Loupe", menu_actions::ViewLoupe),
        MenuItem::action("Face Groups", menu_actions::ViewFaces),
        b.cmd("Toggle Inspector", C::ToggleInspector),
        b.cmd("Toggle Face Strip", C::ToggleFaces),
        MenuItem::action("Pair RAW + JPEG", menu_actions::TogglePairRawJpeg),
        b.cmd("Sort by Visual Similarity", C::SortBySimilarity),
        b.cmd("Clear All Filters", C::ClearFilters),
        b.cmd("Zoom In", C::ZoomIn),
        b.cmd("Zoom Out", C::ZoomOut),
    ]));

    // Rating & Label.
    let mut rating_items = vec![b.cmd("No Rating", C::ClearRating)];
    for (n, command) in Command::RATINGS.iter().enumerate().skip(1) {
        let title = if n == 1 { "1 Star".to_string() } else { format!("{n} Stars") };
        rating_items.push(b.cmd(&title, *command));
    }
    rating_items.push(MenuItem::separator());
    for (label, command) in ColorLabel::ALL.iter().zip(Command::LABELS.iter()) {
        let title = if *label == ColorLabel::None { "No Label" } else { label.display_name() };
        rating_items.push(b.cmd(title, *command));
    }
    rating_items.extend([
        MenuItem::separator(),
        b.cmd("Toggle Reject Flag", C::ToggleRejectFlag),
        b.cmd("Toggle Auto-Advance", C::ToggleAutoAdvance),
    ]);
    let rating = Menu::new("Rating & Label").items(rating_items);

    // Metadata.
    let mut metadata_items = vec![
        b.cmd("Process Variables", C::ProcessVariablesSelected),
        b.cmd("Process Variables in All Images", C::ProcessVariablesAll),
        MenuItem::separator(),
        b.cmd("Write All Pending Metadata", C::WriteAllPendingMetadata),
        MenuItem::separator(),
        b.cmd("Apply Template...", C::ShowTemplatePalette),
        MenuItem::separator(),
    ];
    for (i, command) in Command::TEMPLATES.iter().enumerate() {
        metadata_items.push(b.cmd(&format!("Apply Template {}", i + 1), *command));
    }
    metadata_items.extend([
        MenuItem::separator(),
        b.cmd("Variable Reference", C::ShowVariableReference),
        b.cmd("Show Raw Metadata", C::ShowRawMetadata),
        b.cmd("Structured Keywords", C::ShowStructuredKeywords),
        MenuItem::separator(),
        b.cmd("Render and Sign Selected", C::RenderAndSignSelected),
        MenuItem::separator(),
        b.cmd("Copy IPTC Metadata", C::CopyIptcMetadata),
        b.cmd("Paste IPTC Metadata", C::PasteIptcMetadata),
        MenuItem::separator(),
        b.cmd("Copy Previous Photo Metadata", C::CopyPreviousMetadata),
        b.cmd("Copy People Only", C::CopyPreviousPeopleOnly),
        b.cmd("Jump to Next Missing Field", C::NextMissingMetadata),
        b.cmd("Template Editor…", C::TemplateEditor),
        b.cmd("Templates", C::TemplatesDrawer),
        MenuItem::action("Structured Metadata Import (CSV/TSV/JSON)...", menu_actions::OpenStructuredImport),
        b.cmd("Teams Library…", C::TeamsDrawer),
        b.cmd("Batch Find & Replace / Shift Time…", C::MetadataTools),
        MenuItem::separator(),
        MenuItem::action("Scan Faces in Folder", menu_actions::ScanFaces),
        b.cmd("Expanded Face Group View…", C::ExpandedFaceGroups),
        MenuItem::action("Known People Library…", menu_actions::OpenKnownPeople),
        MenuItem::action("Apply Named Faces (L→R)", menu_actions::ApplyFaces),
    ]);
    let metadata = Menu::new("Metadata").items(metadata_items);

    let upload = Menu::new("Upload").items([
        b.cmd("Upload Selected", C::UploadSelected),
        b.cmd("Upload All", C::UploadAll),
    ]);

    let window_menu = Menu::new("Window").items([
        b.fixed("Minimize", Minimize, Some(chord("m", CMD))),
        b.fixed("Zoom", Zoom, None),
    ]);

    let mut help_items = vec![
        MenuItem::action("Photo Agent Feature Guide", FeatureGuide),
        MenuItem::action("Known Limitations", KnownLimitations),
        MenuItem::separator(),
        MenuItem::action("What's New in Photo Agent 3.0", WhatsNew),
        MenuItem::separator(),
        b.fixed(
            "Keyboard Shortcut Cheatsheet",
            ShortcutCheatsheet,
            Some(if mac { chord("?", CMD) } else { chord("/", cmd_shift) }),
        ),
    ];
    // Without a macOS app menu, About and Check for Updates… also live in Help.
    if !mac {
        help_items.extend([
            MenuItem::separator(),
            MenuItem::action("Check for Updates…", CheckForUpdates),
            MenuItem::action("About Aagedal Photo Agent", About),
        ]);
    }
    let help = Menu::new("Help").items(help_items);

    let menus = vec![
        Menu::new("Aagedal Photo Agent").items(app_items),
        file,
        edit,
        view,
        rating,
        metadata,
        upload,
        window_menu,
        help,
    ];
    (menus, b.bindings)
}

/// Rebuilds the menu bar and key bindings from the current keymap and Open Recent list.
pub fn refresh(cx: &mut App) {
    let (profile, os) = {
        let keymap = cx.global::<Keymap>();
        (keymap.profile().clone(), keymap.os())
    };
    let recent: Vec<(String, PathBuf)> = crate::recent_folders::load(crate::swift_defaults::shared())
        .into_iter()
        .filter_map(|f| f.path().map(|p| (f.name.clone(), p)))
        .collect();
    let feed = cx.try_global::<CleanFeedMenu>().cloned().unwrap_or_default();
    let (menus, specs) = build_with(&profile, os, &recent, &feed);
    let display_only = KeyBindingContextPredicate::parse(DISPLAY_ONLY_CONTEXT).ok().map(Rc::new);
    let bindings: Vec<KeyBinding> = specs
        .into_iter()
        .filter_map(|spec| {
            let keystrokes = spec.chord.gpui_keystroke_for(os)?;
            let predicate = if spec.display_only { display_only.clone() } else { None };
            KeyBinding::load(&keystrokes, spec.action, predicate, false, None, cx).ok()
        })
        .collect();
    cx.clear_key_bindings();
    cx.bind_keys(bindings);
    cx.set_menus(menus);
}

/// Runs `f` on the main window's app.
fn with_main_app(cx: &mut App, f: impl FnOnce(&mut PhotoApp, &mut Window, &mut Context<PhotoApp>)) {
    let handle = cx.windows().into_iter().find_map(|w| w.downcast::<PhotoApp>());
    if let Some(handle) = handle {
        let _ = handle.update(cx, |app, window, cx| f(app, window, cx));
    }
}

/// Whether the key window is the main window (not Settings or another panel).
fn main_window_is_active(cx: &App) -> bool {
    cx.active_window().is_some_and(|w| w.downcast::<PhotoApp>().is_some())
}

/// Installs the menu bar, its bindings and the global action handlers, and keeps them in step
/// with the keymap.
pub fn install(cx: &mut App) {
    cx.on_action(|a: &RunShortcutCommand, cx| {
        let command = a.command;
        with_main_app(cx, move |app, window, cx| app.run_menu_command(command, window, cx));
    });
    cx.on_action(|a: &PressChord, cx| {
        // Other windows handle their own keys; a fixed item only acts on the main window.
        if main_window_is_active(cx) {
            let chord = a.chord.clone();
            with_main_app(cx, move |app, window, cx| app.menu_press_chord(&chord, window, cx));
        }
    });
    cx.on_action(|a: &OpenRecentFolder, cx| {
        let path = a.path.clone();
        with_main_app(cx, move |app, window, cx| app.menu_open_recent(path, window, cx));
    });
    cx.on_action(|_: &ClearRecentFolders, cx| {
        crate::recent_folders::clear(crate::swift_defaults::shared());
        refresh(cx);
    });
    cx.on_action(|_: &menu_actions::Quit, cx| {
        if cx.windows().into_iter().any(|w| w.downcast::<PhotoApp>().is_some()) {
            with_main_app(cx, |app, window, cx| app.menu_request_quit(window, cx));
        } else {
            cx.quit();
        }
    });
    cx.on_action(|_: &menu_actions::OpenSettings, cx| {
        with_main_app(cx, |app, _, cx| app.menu_open_settings(false, cx));
    });
    cx.on_action(|_: &KeyboardShortcuts, cx| {
        with_main_app(cx, |app, _, cx| app.menu_open_settings(true, cx));
    });
    cx.on_action(|_: &ToggleNearestNeighborScaling, cx| {
        crate::app::image_scaling::toggle_nearest_neighbor(cx);
        with_main_app(cx, |_, _, cx| cx.notify());
    });
    cx.on_action(|_: &ShortcutCheatsheet, cx| {
        with_main_app(cx, |app, _, cx| app.menu_toggle_cheatsheet(cx));
    });
    cx.on_action(|_: &menu_actions::CopyPreviousPeopleOnly, cx| {
        with_main_app(cx, |app, window, cx| {
            app.perform_menu_action(crate::shortcuts::ShortcutAction::CopyPreviousPeopleOnly, window, cx)
        });
    });
    cx.on_action(|_: &CloseTab, cx| {
        with_main_app(cx, |app, window, cx| app.menu_close_tab(window, cx));
    });
    cx.on_action(|_: &CloseWindow, cx| {
        let Some(active) = cx.active_window() else {
            return;
        };
        if active.downcast::<PhotoApp>().is_some() {
            with_main_app(cx, |app, window, cx| app.menu_close_tab_or_window(window, cx));
        } else {
            let _ = active.update(cx, |_, window, _| window.remove_window());
        }
    });
    cx.on_action(|_: &Minimize, cx| {
        if let Some(active) = cx.active_window() {
            let _ = active.update(cx, |_, window, _| window.minimize_window());
        }
    });
    cx.on_action(|_: &Zoom, cx| {
        if let Some(active) = cx.active_window() {
            let _ = active.update(cx, |_, window, _| window.zoom_window());
        }
    });
    cx.on_action(|_: &EnterFullScreen, cx| {
        if let Some(active) = cx.active_window() {
            let _ = active.update(cx, |_, window, _| window.toggle_fullscreen());
        }
    });
    cx.on_action(|_: &HideApp, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.on_action(|_: &FeatureGuide, cx| cx.open_url(FEATURE_GUIDE_URL));
    cx.on_action(|_: &KnownLimitations, cx| cx.open_url(KNOWN_LIMITATIONS_URL));
    cx.on_action(|_: &WhatsNew, cx| crate::app::whats_new_window::open_whats_new_window(cx));
    cx.on_action(|_: &About, cx| show_about(cx));
    cx.on_action(|_: &CheckForUpdates, cx| crate::updater::check_for_updates(cx));
    crate::updater::schedule_launch_check(cx);
    crate::app::clean_feed_output::install(cx);

    cx.observe_global::<Keymap>(refresh).detach();
    refresh(cx);
}

fn show_about(cx: &mut App) {
    #[cfg(target_os = "macos")]
    {
        let _ = cx;
        // SAFETY: AppKit's shared application and standard About panel, on the main thread
        // (menu actions run there).
        unsafe {
            use objc2::runtime::AnyObject;
            use objc2::{class, msg_send};
            let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
            if !app.is_null() {
                let _: () = msg_send![app, orderFrontStandardAboutPanel: std::ptr::null::<AnyObject>()];
            }
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let version = env!("CARGO_PKG_VERSION");
        with_main_app(cx, move |app, _, cx| {
            app.menu_show_status(format!("Aagedal Photo Agent {version}"), cx)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keyboard::Preset;

    fn titles(menu: &Menu) -> Vec<String> {
        menu.items
            .iter()
            .filter_map(|item| match item {
                MenuItem::Action { name, .. } => Some(name.to_string()),
                MenuItem::Submenu(m) => Some(m.name.to_string()),
                _ => None,
            })
            .collect()
    }

    fn shows(specs: &[BindingSpec], command: Command, chord: &str) -> bool {
        specs.iter().any(|s| {
            s.action.partial_eq(&RunShortcutCommand { command }) && s.chord.to_string() == chord
        })
    }

    #[test]
    fn check_for_updates_follows_about() {
        let profile = Preset::PhotoAgent.profile(KeyOs::Mac);
        let (menus, _) = build(&profile, KeyOs::Mac, &[]);
        let app = titles(&menus[0]);
        assert_eq!(&app[..2], ["About Aagedal Photo Agent", "Check for Updates…"]);
        assert!(!titles(&menus[8]).contains(&"Check for Updates…".to_string()));
        let profile = Preset::PhotoAgent.profile(KeyOs::Other);
        let (menus, _) = build(&profile, KeyOs::Other, &[]);
        let help = titles(menus.last().unwrap());
        assert!(help.ends_with(&["Check for Updates…".to_string(), "About Aagedal Photo Agent".to_string()]));
    }

    #[test]
    fn menus_follow_swiftui_order_and_show_profile_chords() {
        let profile = Preset::PhotoAgent.profile(KeyOs::Mac);
        let (menus, specs) = build(&profile, KeyOs::Mac, &[]);
        let names: Vec<String> = menus.iter().map(|m| m.name.to_string()).collect();
        assert_eq!(
            names,
            ["Aagedal Photo Agent", "File", "Edit", "View", "Rating & Label", "Metadata", "Upload", "Window", "Help"]
        );
        let file = titles(&menus[1]);
        assert_eq!(
            &file[..6],
            [
                "Open Folder...",
                "Open Recent",
                "Import from Web URL…",
                "Import Photos...",
                "Back Up Edited Files...",
                "Render Selected"
            ]
        );
        let rating = titles(&menus[4]);
        assert_eq!(&rating[..2], ["No Rating", "1 Star"]);
        assert!(rating.contains(&"Trash".to_string()) && rating.contains(&"Brown".to_string()));

        let cmd = |key: &str, mods: KeyMods| KeyChord::new(key, mods).to_string();
        assert!(shows(&specs, Command::RenderSelected, &cmd("s", KeyMods::COMMAND)));
        assert!(shows(&specs, Command::WriteAllPendingMetadata, &cmd("w", KeyMods::COMMAND | KeyMods::SHIFT)));
        assert!(shows(&specs, Command::TemplateOne, &cmd("1", KeyMods::CONTROL)));
        // Bare culling keys stay with the router, never on menu items.
        assert!(!specs.iter().any(|s| s.action.partial_eq(&RunShortcutCommand { command: Command::RateThree })));
        // On macOS every binding only labels a menu item.
        assert!(specs.iter().all(|s| s.display_only));
    }

    #[test]
    fn linux_menus_use_ctrl_shift_alternates() {
        let profile = Preset::PhotoAgent.profile(KeyOs::Other);
        let (_, specs) = build(&profile, KeyOs::Other, &[]);
        let cmd = |key: &str, mods: KeyMods| KeyChord::new(key, mods).to_string();
        assert!(shows(&specs, Command::TemplateOne, &cmd("1", KeyMods::COMMAND | KeyMods::SHIFT)));
        assert!(shows(&specs, Command::RenderSelected, &cmd("s", KeyMods::COMMAND)));
        // Quit and Settings keep working bindings off macOS.
        assert!(specs.iter().any(|s| s.action.partial_eq(&menu_actions::Quit) && !s.display_only));
    }
}
