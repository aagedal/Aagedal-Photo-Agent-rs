//! Neural face model download surfaces (SwiftUI PR #170): sidebar progress strip, face bar
//! indicator / notice, and the Face Groups view banner. All read `PhotoApp::face_model_download`.

use super::*;

/// Background tint for missing / offline / failed notices (SwiftUI `Color.orange.opacity(0.08)`).
const NOTICE_ORANGE_BG: u32 = 0xf59e0b14;
const LINK_BLUE: u32 = 0x93c5fd;

fn progress_track(fraction: f32) -> gpui::Div {
    div()
        .h(px(4.0))
        .rounded_full()
        .bg(rgb(0x16161a))
        .overflow_hidden()
        .child(
            div()
                .h_full()
                .w(relative(fraction.clamp(0.0, 1.0)))
                .bg(rgb(ACCENT_BLUE)),
        )
}

fn notice_icon(availability: FaceModelAvailability) -> gpui::Svg {
    match availability {
        FaceModelAvailability::Downloading(_) => icons::icon(icons::ARROW_DOWN, 13.0, ACCENT_BLUE),
        FaceModelAvailability::Offline => icons::icon(icons::GLOBE_LOCATE, 13.0, ACCENT_ORANGE),
        _ => icons::icon(icons::ALERT_TRIANGLE, 13.0, ACCENT_ORANGE),
    }
}

impl PhotoApp {
    /// Helper text for the ingest "Post-Import: Scan Faces" toggle (SwiftUI `ImportView`).
    pub(super) fn ingest_face_scan_help_text(&self) -> String {
        if !self.ingest_config.scan_faces_after_import {
            return tr!("Leave face scanning manual after import.").to_string();
        }
        if !self.face_model_download.availability().is_available() {
            return tr!(
                "Requires the AuraFace model (download in Settings ▸ Faces & People) for accurate face matching; until then scans use the basic fallback detector."
            )
            .to_string();
        }
        if self.ingest_config.auto_draft_after_import {
            return tr!("Runs Auto Draft first, then starts face scanning automatically in the background.").to_string();
        }
        tr!("Starts face scanning automatically in the background after import.").to_string()
    }

    fn face_model_settings_link(
        &self,
        id: &'static str,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .flex_shrink_0()
            .text_size(px(10.5))
            .text_color(rgb(LINK_BLUE))
            .cursor_pointer()
            .hover(|s| s.underline())
            .tooltip(make_tooltip(tr!("Open Settings ▸ Faces & People")))
            .on_click(cx.listener(|app, _, _, cx| {
                app.open_settings_window(SettingsTab::FaceRecognition, cx);
            }))
            .child(label)
    }

    fn face_model_download_button(
        &self,
        id: &'static str,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .flex_shrink_0()
            .px_2()
            .py(px(3.0))
            .rounded_sm()
            .bg(rgb(ACCENT_BLUE))
            .hover(|s| s.bg(rgb(0x2563eb)))
            .text_size(px(11.0))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(rgb(0xffffff))
            .cursor_pointer()
            .tooltip(make_tooltip(tr!(
                "Download %@ from Hugging Face (SHA-256 verified, runs offline afterwards)",
                self.face_model_download.installed.missing_summary()
            )))
            .on_click(cx.listener(|app, _, _, cx| {
                app.download_face_models(None, cx);
            }))
            .child(label)
    }

    /// Always-visible strip above the sidebar footer while a face model downloads (SwiftUI
    /// `AuraFaceDownloadSidebarStatus`).
    pub(super) fn render_face_model_sidebar_strip(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let progress = self.face_model_download.progress()?;
        Some(
            div()
                .id("sidebar-face-model-download")
                .border_t_1()
                .border_color(rgb(0x2d2d33))
                .px_3()
                .py_1p5()
                .flex()
                .flex_col()
                .gap_1()
                .tooltip(make_tooltip(self.face_model_download.expanded_message()))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(icons::icon(icons::ARROW_DOWN, 11.0, TEXT_SECONDARY))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_xs()
                                .text_color(rgb(TEXT_SECONDARY))
                                .child(face_model_progress_label(progress)),
                        )
                        .child(self.face_model_settings_link(
                            "sidebar-face-model-settings",
                            tr!("Settings"),
                            cx,
                        )),
                )
                .child(progress_track(progress).w_full())
                .into_any_element(),
        )
    }

    /// Downloading indicator for the collapsed face bar.
    pub(super) fn render_face_model_collapsed_indicator(&self) -> Option<gpui::AnyElement> {
        let progress = self.face_model_download.progress()?;
        Some(
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .child(progress_track(progress).w(px(56.0)))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_MUTED))
                        .whitespace_nowrap()
                        .child(face_model_progress_label(progress)),
                )
                .into_any_element(),
        )
    }

    /// Live progress shown in place of the face bar scan button while the model downloads.
    pub(super) fn render_face_model_scan_slot(&self) -> Option<gpui::AnyElement> {
        let progress = self.face_model_download.progress()?;
        Some(
            div()
                .id("face-model-scan-slot")
                .w(px(52.0))
                .h(px(28.0))
                .flex_shrink_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(3.0))
                .tooltip(make_tooltip(self.face_model_download.expanded_message()))
                .child(progress_track(progress).w(px(44.0)))
                .child(
                    div()
                        .text_size(px(9.0))
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(if face_model_progress_is_preparing(progress) {
                            tr!("Preparing").to_string()
                        } else {
                            format!("{}%", face_model_progress_percent(progress))
                        }),
                )
                .into_any_element(),
        )
    }

    /// Inline status at the start of the face bar while the model downloads or is missing
    /// (SwiftUI `faceBarModelNotice`).
    pub(super) fn render_face_model_bar_notice(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let availability = self.face_model_download.availability();
        match availability {
            FaceModelAvailability::Ready => None,
            FaceModelAvailability::Downloading(progress) => Some(
                div()
                    .id("face-bar-model-downloading")
                    .flex_shrink_0()
                    .px_2p5()
                    .py_2()
                    .rounded_md()
                    .bg(rgb(BG_CARD))
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .tooltip(make_tooltip(self.face_model_download.expanded_message()))
                    .child(notice_icon(availability))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .whitespace_nowrap()
                                    .child(if face_model_progress_is_preparing(progress) {
                                        tr!("Preparing face recognition model…").to_string()
                                    } else {
                                        tr!(
                                            "Downloading face recognition model (%lld%%)",
                                            face_model_progress_percent(progress)
                                        )
                                    }),
                            )
                            .child(progress_track(progress).w(px(170.0))),
                    )
                    .into_any_element(),
            ),
            _ => Some(
                div()
                    .id("face-bar-model-missing")
                    .flex_shrink_0()
                    .max_w(px(520.0))
                    .px_2p5()
                    .py(px(7.0))
                    .rounded_md()
                    .bg(rgba(NOTICE_ORANGE_BG))
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .child(notice_icon(availability))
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
                                    .child(self.face_model_download.missing_title()),
                            )
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .line_clamp(2)
                                    .child(self.face_model_download.missing_subtitle()),
                            ),
                    )
                    .child(self.face_model_download_button(
                        "face-bar-download-model",
                        if availability == FaceModelAvailability::NotInstalled {
                            tr!("Download")
                        } else {
                            tr!("Retry")
                        },
                        cx,
                    ))
                    .child(self.face_model_settings_link(
                        "face-bar-open-face-settings",
                        tr!("Settings…"),
                        cx,
                    ))
                    .into_any_element(),
            ),
        }
    }

    /// Full-width banner at the top of the Face Groups view while the model downloads or is
    /// missing (SwiftUI `expandedModelStatusBanner`).
    pub(super) fn render_face_model_expanded_banner(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let availability = self.face_model_download.availability();
        let message = self.face_model_download.expanded_message();
        let row = div()
            .w_full()
            .flex_shrink_0()
            .px_3()
            .py(px(7.0))
            .border_b_1()
            .border_color(rgb(BORDER_SUBTLE))
            .flex()
            .items_center()
            .gap_2p5();
        match availability {
            FaceModelAvailability::Ready => None,
            FaceModelAvailability::Downloading(progress) => Some(
                row.child(notice_icon(availability))
                    .child(
                        div()
                            .min_w_0()
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(message),
                    )
                    .child(progress_track(progress).w(px(120.0)).flex_shrink_0())
                    .child(div().flex_1())
                    .child(self.face_model_settings_link(
                        "faces-view-face-settings",
                        tr!("Face Recognition Settings"),
                        cx,
                    ))
                    .into_any_element(),
            ),
            _ => Some(
                row.bg(rgba(NOTICE_ORANGE_BG))
                    .child(notice_icon(availability))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(rgb(TEXT_PRIMARY))
                            .child(message),
                    )
                    .child(self.face_model_download_button(
                        "faces-view-download-model",
                        if availability == FaceModelAvailability::NotInstalled {
                            tr!("Download Model")
                        } else {
                            tr!("Retry Download")
                        },
                        cx,
                    ))
                    .child(self.face_model_settings_link(
                        "faces-view-open-face-settings",
                        tr!("Face Recognition Settings"),
                        cx,
                    ))
                    .into_any_element(),
            ),
        }
    }
}
