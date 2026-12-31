//! What the Settings window reads from, and opens in, the main window.
//!
//! SwiftUI edits export formats, FTP servers, watermarks and teams in Settings forms. Rust edits
//! them in the main window (Export and Upload drawers, the Teams Library sheet, Web Import), so
//! those Settings panes summarise the current values and open the editor there.

use super::*;

impl PhotoApp {
    /// Brings the main window forward (from the Settings window).
    pub(crate) fn activate_main_window(cx: &mut gpui::App) {
        if let Some(handle) = cx.windows().into_iter().find_map(|w| w.downcast::<PhotoApp>()) {
            let _ = handle.update(cx, |_, window, _| window.activate_window());
        }
    }

    pub(crate) fn team_store_for_settings(&self) -> &TeamStore {
        &self.team_store
    }

    pub(crate) fn export_presets_for_settings(&self) -> &[ExportPreset] {
        &self.export_presets
    }

    pub(crate) fn upload_destinations_for_settings(&self) -> &[UploadDestination] {
        &self.upload_destinations
    }

    /// Opens the Export drawer, on the preset that mirrors SwiftUI's export settings when there
    /// is one (Settings › Locations / Format / Watermarks).
    pub(crate) fn open_export_drawer_from_settings(&mut self, cx: &mut Context<Self>) {
        if let Some(preset) = self
            .export_presets
            .iter()
            .find(|p| p.name == crate::swift_transfer_prefs::DEFAULTS_PRESET_NAME)
        {
            self.export_preset = preset.clone();
        }
        self.active_drawer = ActiveDrawer::Export;
        cx.notify();
    }

    /// Opens the Upload drawer (Settings › FTP).
    pub(crate) fn open_upload_drawer_from_settings(&mut self, cx: &mut Context<Self>) {
        self.active_drawer = ActiveDrawer::Upload;
        cx.notify();
    }
}
