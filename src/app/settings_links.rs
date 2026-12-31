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

    /// Settings › Format / Locations changed SwiftUI's export keys: the "Photo Agent defaults"
    /// preset follows them.
    pub(crate) fn refresh_swift_export_defaults(&mut self, cx: &mut Context<Self>) {
        crate::swift_transfer_prefs::sync_export_presets(&mut self.export_presets);
        let name = crate::swift_transfer_prefs::DEFAULTS_PRESET_NAME;
        if self.export_preset.name == name
            && let Some(preset) = self.export_presets.iter().find(|p| p.name == name)
        {
            self.export_preset = preset.clone();
        }
        cx.notify();
    }

    /// Settings › FTP › Edit: the Upload drawer on that server.
    pub(crate) fn edit_upload_destination_from_settings(&mut self, id: &str, cx: &mut Context<Self>) {
        self.sync_upload_from_inputs();
        if let Some(idx) = self.upload_destinations.iter().position(|d| d.id == id) {
            self.select_upload_destination(idx);
        }
        self.active_drawer = ActiveDrawer::Upload;
        cx.notify();
    }

    /// Settings › FTP › Add FTP Server: a new FTP server, opened in the Upload drawer.
    pub(crate) fn add_ftp_destination_from_settings(&mut self, cx: &mut Context<Self>) {
        self.sync_upload_from_inputs();
        let servers = self
            .upload_destinations
            .iter()
            .filter(|d| d.protocol != crate::upload::UploadProtocol::LocalFolder)
            .count();
        let dest = UploadDestination {
            // A saved name (user data), so it stays English.
            name: format!("FTP Server {}", servers + 1),
            protocol: crate::upload::UploadProtocol::Ftps,
            target: String::new(),
            ..UploadDestination::default()
        };
        self.upload_destinations.push(dest);
        let idx = self.upload_destinations.len() - 1;
        self.select_upload_destination(idx);
        save_upload_destinations(&self.upload_destinations);
        self.active_drawer = ActiveDrawer::Upload;
        cx.notify();
    }

    /// Settings › FTP › Delete (after confirmation). The last destination is kept: the Upload
    /// drawer always has one. Returns false when nothing was removed.
    pub(crate) fn delete_upload_destination_from_settings(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        let Some(idx) = self.upload_destinations.iter().position(|d| d.id == id) else {
            return false;
        };
        if self.upload_destinations.len() <= 1 {
            return false;
        }
        self.sync_upload_from_inputs();
        self.upload_destinations.remove(idx);
        let next = self.upload_dest_index.min(self.upload_destinations.len() - 1);
        self.select_upload_destination(next);
        save_upload_destinations(&self.upload_destinations);
        cx.notify();
        true
    }
}
