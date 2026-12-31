//! Export & Publishing › Locations (SwiftUI `SettingsView.locationsTab`): where exports and
//! RAW archives go, under SwiftUI's keys (`exportLocationMode`, `exportCustomSubfolderName`,
//! `rawArchiveLocationMode`). Folders SwiftUI stores as security-scoped bookmarks are shown
//! but not chosen here: a bookmark this app made wouldn't open the folder for SwiftUI.

use super::*;
use crate::swift_defaults::DefaultsValue;
use crate::swift_settings::{ExportLocationMode, SwiftRawEnum, keys};

const RAW_ARCHIVE_LOCATION_MODE: &str = "rawArchiveLocationMode";
const RAW_ARCHIVE_SOURCE_ROOT_BOOKMARK: &str = "rawArchiveSourceRootBookmark";
const RAW_ARCHIVE_ROOT_BOOKMARK: &str = "rawArchiveRootBookmark";
const IMPORT_DESTINATION_BOOKMARK: &str = "importDestinationBookmark";
const EXPORT_SPECIFIC_FOLDER_BOOKMARK: &str = "exportSpecificFolderBookmark";

const EXPORT_MODES: [(ExportLocationMode, &str); 5] = [
    (ExportLocationMode::AskOnSave, "Ask on Save"),
    (ExportLocationMode::SpecificFolder, "Specific Folder"),
    (ExportLocationMode::SameAsOriginal, "Same Folder as Original"),
    (ExportLocationMode::CustomSubfolder, "Custom Sub-folder"),
    (ExportLocationMode::FormatSubfolder, "Sub-folder Named After Format"),
];

fn export_mode_description(mode: ExportLocationMode) -> &'static str {
    match mode {
        ExportLocationMode::AskOnSave => tr!("Choose a destination folder each time you export. Files are written directly into the folder you pick."),
        ExportLocationMode::SpecificFolder => tr!("Write every export directly into the folder you choose here, wherever the source photos are."),
        ExportLocationMode::SameAsOriginal => tr!("Write exported files alongside each source file, in the same folder."),
        ExportLocationMode::CustomSubfolder => tr!("Write into a sub-folder of the source folder with a name you choose."),
        ExportLocationMode::FormatSubfolder => tr!("Write into a sub-folder automatically named after the export format (e.g. Edited_JPEG)."),
    }
}

/// SwiftUI `RAWArchiveLocationMode`.
const RAW_ARCHIVE_MODES: [(&str, &str); 3] = [
    ("workFolderArchive", "Archive Sub-folder in Work Folder"),
    ("mirroredArchiveRoot", "Separate Archive with Mirrored Structure"),
    ("askEveryTime", "Ask Every Time"),
];

fn raw_archive_description(raw: &str) -> &'static str {
    match raw {
        "mirroredArchiveRoot" => tr!("Mirror the source folder's path below the main ingest folder into a separate Archive root."),
        "askEveryTime" => tr!("Choose one destination folder whenever you start a RAW archive batch."),
        _ => tr!("Save into an Archive sub-folder inside the folder containing each source RAW."),
    }
}

/// SwiftUI `EditedImageRenderer.isUsableSubfolderName`: a relative name that stays inside the
/// photo's folder once `.` and `..` are resolved.
pub(super) fn is_usable_subfolder_name(name: &str) -> bool {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.starts_with('/') {
        return false;
    }
    let mut depth: Vec<&str> = Vec::new();
    for part in trimmed.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if depth.pop().is_none() {
                    return false;
                }
            }
            other => depth.push(other),
        }
    }
    !depth.is_empty()
}

fn bookmark_path(key: &str) -> Option<std::path::PathBuf> {
    crate::swift_defaults::shared()
        .data(key)
        .and_then(|bytes| crate::swift_bookmark::bookmark_path(&bytes))
}

impl SettingsWindow {
    pub(super) fn load_export_subfolder_name(&mut self) {
        let name = crate::swift_defaults::shared()
            .string(keys::EXPORT_CUSTOM_SUBFOLDER_NAME)
            .unwrap_or_else(|| "Exports".to_string());
        if self.summary_panes.export_subfolder.value != name {
            self.summary_panes.export_subfolder.set_value(name);
        }
    }

    pub(super) fn commit_export_subfolder_name(&mut self, cx: &mut Context<Self>) {
        let name = self.summary_panes.export_subfolder.value.clone();
        self.write_swift_pref(keys::EXPORT_CUSTOM_SUBFOLDER_NAME, DefaultsValue::String(name));
        self.export_prefs_changed(cx);
    }

    fn path_row(label: &'static str, path: Option<std::path::PathBuf>) -> Div {
        let missing = path.is_none();
        Self::form_row(
            label,
            div()
                .text_xs()
                .text_color(if missing { rgb(ACCENT_RED) } else { rgb(TEXT_SECONDARY) })
                .child(
                    path.map(|p| p.display().to_string())
                        .unwrap_or_else(|| tr!("Not Selected").to_string()),
                ),
        )
    }

    pub(in crate::settings_window) fn render_locations_pane(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let d = crate::swift_defaults::shared();
        let mode: ExportLocationMode = d
            .string(keys::EXPORT_LOCATION_MODE)
            .and_then(|s| ExportLocationMode::from_raw(&s))
            .unwrap_or(ExportLocationMode::DEFAULT);
        if self.active_input != Some(SettingsInputId::SummaryPane(PaneInput::ExportSubfolderName)) {
            self.load_export_subfolder_name();
        }

        let mut export = Self::card_body()
            .child(Self::form_row(
                tr!("Save Exported Files"),
                Self::choice_list(
                    "loc-export-mode",
                    &EXPORT_MODES,
                    mode,
                    |win, m, cx| {
                        win.write_swift_pref(
                            keys::EXPORT_LOCATION_MODE,
                            DefaultsValue::String(m.raw().to_string()),
                        );
                        win.export_prefs_changed(cx);
                    },
                    cx,
                ),
            ))
            .child(Self::pane_caption(export_mode_description(mode)));
        match mode {
            ExportLocationMode::SpecificFolder => {
                export = export
                    .child(Self::path_row(tr!("Export Folder"), bookmark_path(EXPORT_SPECIFIC_FOLDER_BOOKMARK)))
                    .child(Self::pane_caption(
                        tr!("Choose the folder in Photo Agent's Settings › Locations, or give an export preset its own folder in the Export drawer."),
                    ));
            }
            ExportLocationMode::CustomSubfolder => {
                export = export.child(Self::form_row(
                    tr!("Sub-folder Name"),
                    div().w(px(220.0)).child(self.render_pane_input(
                        PaneInput::ExportSubfolderName,
                        "Exports",
                        cx,
                    )),
                ));
                if !is_usable_subfolder_name(&self.summary_panes.export_subfolder.value) {
                    export = export.child(Self::pane_warning(
                        tr!("⚠ Enter a folder name inside the photo’s folder. Until then, exports go to “Exports”."),
                    ));
                }
            }
            _ => {}
        }

        let archive_mode = {
            let stored = d.string(RAW_ARCHIVE_LOCATION_MODE);
            RAW_ARCHIVE_MODES
                .iter()
                .map(|(raw, _)| *raw)
                .find(|raw| stored.as_deref() == Some(*raw))
                .unwrap_or("workFolderArchive")
        };
        let mut archive = Self::card_body()
            .child(Self::form_row(
                tr!("Save RAW Archives"),
                Self::choice_list(
                    "loc-raw-archive",
                    &RAW_ARCHIVE_MODES,
                    archive_mode,
                    |win, raw, _cx| {
                        win.write_swift_pref(RAW_ARCHIVE_LOCATION_MODE, DefaultsValue::String(raw.to_string()));
                    },
                    cx,
                ),
            ))
            .child(Self::pane_caption(raw_archive_description(archive_mode)))
            .child(Self::pane_caption(
                tr!("Matching XMP sidecars are copied unchanged. Develop edits are not baked into archive pixels."),
            ))
            .child(Self::pane_caption(
                tr!("For C2PA-protected RAW files, a configured identity in Signing adds a new archive signature and retains the source credential as a parent ingredient. Otherwise, you will be warned before creating unsigned archives."),
            ));
        if archive_mode == "mirroredArchiveRoot" {
            let source_root = bookmark_path(RAW_ARCHIVE_SOURCE_ROOT_BOOKMARK)
                .or_else(|| bookmark_path(IMPORT_DESTINATION_BOOKMARK));
            archive = archive
                .child(Self::path_row(tr!("Main Ingest Folder"), source_root))
                .child(Self::path_row(tr!("Separate Archive Root"), bookmark_path(RAW_ARCHIVE_ROOT_BOOKMARK)))
                .child(Self::pane_caption(
                    tr!("For example, Photos/2026/07/Shoot/RAW becomes Archive/2026/07/Shoot/RAW."),
                ))
                .child(Self::pane_caption(
                    tr!("The main ingest folder follows the Import destination unless you choose an override here. Choose these folders in Photo Agent."),
                ));
        }
        archive = archive.child(Self::pane_caption(
            tr!("Archive RAW as… runs in Photo Agent; this app keeps the setting for it."),
        ));

        Self::pane_stack()
            .child(
                self.render_synced_group_card(
                    tr!("Export Location"),
                    &[keys::EXPORT_LOCATION_MODE, keys::EXPORT_CUSTOM_SUBFOLDER_NAME],
                )
                .child(export),
            )
            .child(self.render_group_card(tr!("RAW Archive Location")).child(archive))
            .child(Self::pane_caption(
                tr!("Shared with Photo Agent. This app's “Photo Agent defaults” export preset follows the export location; other export presets choose their own."),
            ))
            .child(Self::button_row().child(
                Self::pane_button("locations-open-export", tr!("Edit Export Presets…"))
                    .on_click(cx.listener(|win, _, _, cx| win.open_export_drawer(cx))),
            ))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn option_labels_are_translated() {
        super::super::assert_labels_translated(
            EXPORT_MODES.iter().map(|(_, l)| *l).chain(RAW_ARCHIVE_MODES.iter().map(|(_, l)| *l)),
            &[],
        );
    }

    #[test]
    fn subfolder_names_must_stay_inside_the_photo_folder() {
        assert!(is_usable_subfolder_name("Exports"));
        assert!(is_usable_subfolder_name(" Web/Small "));
        assert!(is_usable_subfolder_name("a/../b"));
        assert!(!is_usable_subfolder_name(""));
        assert!(!is_usable_subfolder_name("   "));
        assert!(!is_usable_subfolder_name("/tmp/out"));
        assert!(!is_usable_subfolder_name("."));
        assert!(!is_usable_subfolder_name(".."));
        assert!(!is_usable_subfolder_name("a/../../b"));
    }
}
