//! The face bar's Scan button (SwiftUI `FaceBarView.triggerConfiguredScan`, 23839ccd): the
//! Faces and Jerseys toggles beside it decide what a click scans, Option+click (Alt+click off
//! macOS) forces a full rescan, the tooltip explains which, and a right-click opens the rescan
//! menu (`rescanMenuItems`), which opens the native face-scan review
//! (`face_scan_review_sheet.rs`).

use super::context_menu::CtxItem;
use super::*;
use crate::jersey_scan::{ConfiguredScan, configured_scan};

impl PhotoApp {
    /// Face scanning is on (SwiftUI `scanFacesEnabled`, on by default for the session).
    pub(crate) fn scan_faces_enabled(&self) -> bool {
        !self.sports.scan_faces_off
    }

    /// Jersey OCR is on (SwiftUI `scanJerseysEnabled`, restored per folder).
    pub(crate) fn scan_jerseys_enabled(&self) -> bool {
        self.sports.jersey_choice.enabled
    }

    pub(crate) fn toggle_scan_faces(&mut self, cx: &mut Context<Self>) {
        if self.any_face_scan_running() {
            return;
        }
        self.sports.scan_faces_off = !self.sports.scan_faces_off;
        cx.notify();
    }

    pub(crate) fn toggle_scan_jerseys(&mut self, cx: &mut Context<Self>) {
        if self.any_face_scan_running() {
            return;
        }
        self.sports.jersey_choice.enabled = !self.sports.jersey_choice.enabled;
        cx.notify();
    }

    /// A face scan or jersey pass runs (in any folder): SwiftUI's `isScanning`.
    pub(crate) fn any_face_scan_running(&self) -> bool {
        self.is_scanning_faces || self.sports.jersey_pass.is_some()
    }

    /// SwiftUI `canStartConfiguredScan`.
    pub(crate) fn can_start_configured_scan(&self) -> bool {
        self.current_dir.is_some()
            && !self.photos.is_empty()
            && !self.any_face_scan_running()
            && !self.face_model_download.is_downloading()
            && (self.scan_faces_enabled() || self.scan_jerseys_enabled())
    }

    /// Runs the scan the toggles ask for. `force_full` is Option+click.
    pub(crate) fn trigger_configured_scan(
        &mut self,
        force_full: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_start_configured_scan() {
            return;
        }
        let faces = self.scan_faces_enabled();
        let jerseys = self.scan_jerseys_enabled();
        match configured_scan(jerseys, faces, self.can_add_jersey_numbers()) {
            ConfiguredScan::AddJerseyNumbers => self.add_jersey_numbers(false, window, cx),
            // `startFaceAndJerseyScan`: keeps groups and names and adds the numbers, unless
            // forced (or the faces were never scanned).
            ConfiguredScan::StartFaceAndJerseyScan => self.add_jersey_numbers(force_full, window, cx),
            ConfiguredScan::FacesOnly if force_full => {
                self.face_db.scanned_photos.clear();
                self.scan_faces_in_folder(window, cx);
            }
            ConfiguredScan::FacesOnly => {
                if !self.scan_faces_in_folder_with(true, window, cx) {
                    self.status_message = tr!("No new photos to scan for faces").to_string();
                }
            }
        }
        cx.notify();
    }

    /// SwiftUI `scanButtonTooltip`.
    pub(crate) fn face_scan_button_tooltip(&self) -> String {
        if self.current_dir.is_none() {
            return tr!("Open a folder with photos to scan for faces.").to_string();
        }
        if self.photos.is_empty() {
            return tr!("No photos in this folder to scan.").to_string();
        }
        if self.any_face_scan_running() {
            let here = self.face_scan_dir.as_ref() == self.current_dir.as_ref() || self.jersey_scanning_here();
            return if here {
                tr!("Scanning faces in folder…").to_string()
            } else {
                tr!("Another folder is being face-scanned. Follow or cancel it in Activity.").to_string()
            };
        }
        let faces = self.scan_faces_enabled();
        let jerseys = self.scan_jerseys_enabled();
        if !faces && !jerseys {
            return tr!("Enable Faces or Jerseys next to Scan to start.").to_string();
        }
        if jerseys && self.can_add_jersey_numbers() {
            return if faces {
                force_full_hint(
                    tr!("Scan new photos for faces and add jersey numbers, keeping your face groups and names. Option+click to rescan everything."),
                    tr!("Scan new photos for faces and add jersey numbers, keeping your face groups and names. Alt+click to rescan everything."),
                )
            } else {
                tr!("Scan for jersey numbers only. Your face groups and names are kept.").to_string()
            };
        }
        if jerseys {
            return force_full_hint(
                tr!("Scan this folder for faces and jersey numbers (jersey OCR takes longer). Option+click to force a full rescan."),
                tr!("Scan this folder for faces and jersey numbers (jersey OCR takes longer). Alt+click to force a full rescan."),
            );
        }
        force_full_hint(
            tr!("Scan faces in new images. Option+click to force a full face rescan."),
            tr!("Scan faces in new images. Alt+click to force a full face rescan."),
        )
    }

    /// The Scan button's right-click menu (SwiftUI `rescanMenuItems`).
    pub(crate) fn open_face_scan_menu(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let scanning = self.any_face_scan_running();
        let has_photos = self.current_dir.is_some() && !self.photos.is_empty();
        let has_jerseys = self.folder_has_jersey_data();
        let can_review = self.current_dir.is_some() && !scanning && !self.face_scan_review_running();
        let items = vec![
            CtxItem::action(tr!("Review Authorized Face Scan…"), |app, _window, cx| app.open_face_scan_review(cx))
                .enabled(can_review),
            CtxItem::Separator,
            CtxItem::action(tr!("Rescan Faces (Force Full)"), |app, window, cx| {
                app.run_face_menu_action(super::face_workspace::FaceMenuAction::RescanFaces, window, cx);
            })
            .enabled(has_photos && !scanning),
            CtxItem::action(tr!("Scan Jerseys Only"), |app, window, cx| {
                app.run_face_menu_action(super::face_workspace::FaceMenuAction::ScanJerseys, window, cx);
            })
            .enabled(!scanning && self.can_add_jersey_numbers()),
            CtxItem::action(tr!("Rescan Faces + Jerseys (Force Full)"), |app, window, cx| {
                app.run_face_menu_action(super::face_workspace::FaceMenuAction::ScanFacesAndJerseys { force_full: true }, window, cx);
            })
            .enabled(has_photos && !scanning),
            CtxItem::Separator,
            CtxItem::action(tr!("Delete Jersey Data…"), |app, window, cx| {
                app.run_jersey_menu_action(super::jersey_workspace::JerseyMenuAction::DeleteJerseyData, window, cx);
            })
            .destructive()
            .enabled(!scanning && has_jerseys),
            CtxItem::action(
                if has_jerseys { tr!("Delete Face & Jersey Data") } else { tr!("Delete Face Data") },
                |app, window, cx| {
                    app.run_face_menu_action(super::face_workspace::FaceMenuAction::DeleteAllFaceData, window, cx);
                },
            )
            .destructive()
            .enabled(self.current_dir.is_some() && !scanning),
        ];
        self.open_context_menu(position, items, window, cx);
    }
}

/// macOS says Option+click; elsewhere the same modifier is Alt.
fn force_full_hint(mac: &str, other: &str) -> String {
    if cfg!(target_os = "macos") { mac } else { other }.to_string()
}

/// SF Symbol `person.crop.circle`.
const ICON_PERSON_CIRCLE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><circle cx="12" cy="10" r="3"/><path d="M6.2 18.4c1.2-2.2 3.3-3.4 5.8-3.4s4.6 1.2 5.8 3.4"/></svg>"##;

impl PhotoApp {
    /// The Faces and Jerseys toggles stacked beside Scan (SwiftUI `scanTargetToggles`).
    pub(super) fn render_face_scan_target_toggles(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let scanning = self.any_face_scan_running();
        let toggle = |id: &'static str, icon: &'static [u8], on: bool, tip: &'static str| {
            div()
                .id(id)
                .size(px(22.0))
                .rounded(px(5.0))
                .flex()
                .items_center()
                .justify_center()
                .bg(if on { rgb(ACCENT_BLUE) } else { rgb(BG_CARD) })
                .when(!scanning, |d| d.cursor_pointer().hover(|s| s.opacity(0.85)))
                .when(scanning, |d| d.opacity(0.5))
                .tooltip(make_tooltip(tip))
                .child(icons::icon(icon, 12.0, if on { 0xffffff } else { TEXT_MUTED }))
        };
        let faces = self.scan_faces_enabled();
        let jerseys = self.scan_jerseys_enabled();
        div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                toggle(
                    "btn-scan-target-faces",
                    ICON_PERSON_CIRCLE,
                    faces,
                    if faces {
                        tr!("Face scanning enabled (click to toggle)")
                    } else {
                        tr!("Face scanning disabled (click to enable)")
                    },
                )
                .on_click(cx.listener(|app, _, _, cx| app.toggle_scan_faces(cx))),
            )
            .child(
                toggle(
                    "btn-scan-target-jerseys",
                    super::ui_review_queue::ICON_TSHIRT,
                    jerseys,
                    if jerseys {
                        tr!("Jersey/bib OCR enabled (click to toggle)")
                    } else {
                        tr!("Jersey/bib OCR disabled (click to enable)")
                    },
                )
                .on_click(cx.listener(|app, _, _, cx| app.toggle_scan_jerseys(cx))),
            )
    }
}
