//! The Settings sidebar (search field, SwiftUI's groups, rows with search hints), the "No
//! Results" state, which content each pane shows, and the Teams and Licenses panes. Quick
//! Lists, Watermarks, Locations, Format, FTP, Web Downloads and Updates are in
//! `summary_panes/`, one file each.
//!
//! Teams lives in the main window's Teams Library sheet, so its pane summarises it and opens
//! the sheet.

use super::sections::SETTINGS_GROUPS;
use super::*;
use gpui::{AnyElement, Div, Stateful};

/// A component listed under Licenses: name, what it does here (a catalog key), licence, link.
struct Component {
    name: &'static str,
    detail: &'static str,
    license: &'static str,
    url: &'static str,
}

const COMPONENTS: &[Component] = &[
    Component {
        name: "GPUI",
        detail: "User interface framework (Zed Industries)",
        license: "Apache-2.0",
        url: "https://github.com/zed-industries/zed",
    },
    Component {
        name: "wgpu",
        detail: "GPU rendering for Develop and the scopes",
        license: "MIT OR Apache-2.0",
        url: "https://github.com/gfx-rs/wgpu",
    },
    Component {
        name: "ONNX Runtime (ort)",
        detail: "Runs the face, masking and sports vision models on this computer",
        license: "MIT OR Apache-2.0",
        url: "https://github.com/pykeio/ort",
    },
    Component {
        name: "rawler",
        detail: "RAW file decoding",
        license: "LGPL-2.1",
        url: "https://github.com/dnglab/dnglab",
    },
    Component {
        name: "image",
        detail: "Image decoding and encoding",
        license: "MIT OR Apache-2.0",
        url: "https://github.com/image-rs/image",
    },
    Component {
        name: "jxl-oxide",
        detail: "JPEG XL decoding",
        license: "MIT OR Apache-2.0",
        url: "https://github.com/tirr-c/jxl-oxide",
    },
    Component {
        name: "ravif",
        detail: "AVIF encoding",
        license: "BSD-3-Clause",
        url: "https://github.com/kornelski/cavif-rs",
    },
    Component {
        name: "rusqlite and SQLite",
        detail: "Reading Lightroom catalogs",
        license: "MIT (SQLite: public domain)",
        url: "https://github.com/rusqlite/rusqlite",
    },
    Component {
        name: "cpal",
        detail: "Voice memo recording and playback",
        license: "Apache-2.0",
        url: "https://github.com/RustAudio/cpal",
    },
    Component {
        name: "rayon",
        detail: "Parallel processing",
        license: "MIT OR Apache-2.0",
        url: "https://github.com/rayon-rs/rayon",
    },
    Component {
        name: "AuraFace-v1 and SCRFD-10G",
        detail: "Face recognition and detection models, downloaded on request — fal.ai",
        license: "Apache-2.0",
        url: "https://huggingface.co/fal/AuraFace-v1",
    },
];

impl SettingsWindow {
    // -----------------------------------------------------------------------
    // Sidebar
    // -----------------------------------------------------------------------

    /// "Search Settings" with a clear button (⌘F focuses it, Esc clears it).
    pub(super) fn render_settings_search_field(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let has_text = !self.settings_search_buf.value.is_empty();
        div()
            .flex()
            .items_center()
            .gap_1p5()
            .child(icons::icon(icons::SEARCH, 13.0, TEXT_MUTED))
            .child(div().flex_1().min_w_0().child(self.render_input(
                SettingsInputId::SettingsSearch,
                &self.settings_search_buf,
                tr!("Search Settings"),
                false,
                cx,
            )))
            .when(has_text, |row| {
                row.child(
                    div()
                        .id("settings-search-clear")
                        .px_1()
                        .text_xs()
                        .text_color(rgb(TEXT_MUTED))
                        .hover(|s| s.text_color(rgb(TEXT_PRIMARY)))
                        .cursor_pointer()
                        .on_click(cx.listener(|win, _, _, cx| {
                            win.settings_search_buf.clear();
                            win.active_input = Some(SettingsInputId::SettingsSearch);
                            win.settings_search_changed(cx);
                            cx.notify();
                        }))
                        .child("✕"),
                )
            })
    }

    /// SwiftUI's sidebar groups, filtered by the search; each row shows up to two matching
    /// terms under its title.
    pub(super) fn render_settings_sidebar_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self.settings_search_buf.value.clone();
        let displayed = SettingsTab::search_selection(self.active_tab, &query);
        let mut list = div()
            .id("settings-sidebar-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_2p5()
            .pb_3()
            .flex()
            .flex_col()
            .gap(px(2.0));
        for (group, tabs) in SETTINGS_GROUPS {
            let matches: Vec<SettingsTab> =
                tabs.iter().copied().filter(|t| t.matches_query(&query)).collect();
            if matches.is_empty() {
                continue;
            }
            list = list.child(
                div()
                    .pt_2p5()
                    .pb_1()
                    .px_1p5()
                    .text_size(px(10.5))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(TEXT_MUTED))
                    .child(tr(group)),
            );
            for tab in matches {
                let active = displayed == Some(tab);
                let hints = tab.matching_terms(&query);
                list = list.child(
                    div()
                        .id(ElementId::Name(SharedString::from(format!("set-tab-{tab:?}"))))
                        .px_2p5()
                        .py_1p5()
                        .rounded_md()
                        .bg(if active { rgb(ACCENT_BLUE) } else { rgb(BG_SIDEBAR) })
                        .hover(|s| s.bg(if active { rgb(ACCENT_BLUE) } else { rgb(0x27272e) }))
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .cursor_pointer()
                        .on_click(cx.listener(move |win, _, _, cx| {
                            win.select_tab_from_sidebar(tab, cx);
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2p5()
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
                                ),
                        )
                        .when(!hints.is_empty(), |row| {
                            row.child(
                                div()
                                    .pl(px(25.0))
                                    .text_size(px(10.5))
                                    .text_color(if active {
                                        rgb(0xdbeafe)
                                    } else {
                                        rgb(TEXT_MUTED)
                                    })
                                    .line_clamp(2)
                                    .child(
                                        hints.iter().take(2).copied().collect::<Vec<_>>().join(", "),
                                    ),
                            )
                        }),
                );
            }
        }
        list
    }

    /// SwiftUI's `ContentUnavailableView.search(text:)`.
    pub(super) fn render_no_search_results(query: &str) -> AnyElement {
        div()
            .pt_16()
            .flex()
            .flex_col()
            .items_center()
            .gap_2()
            .child(icons::icon(icons::SEARCH, 28.0, TEXT_MUTED))
            .child(
                div()
                    .text_base()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(TEXT_PRIMARY))
                    .child(tr!("No Results for “%@”", query.trim())),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(TEXT_MUTED))
                    .child(tr!("Check the spelling or try a new search.")),
            )
            .into_any_element()
    }

    // -----------------------------------------------------------------------
    // Pane contents
    // -----------------------------------------------------------------------

    /// What a pane shows. Panes that share a former tab's renderer show only their own cards
    /// there (the cards check `active_tab`, which follows the search's pick).
    pub(super) fn render_settings_pane(&mut self, tab: SettingsTab, cx: &mut Context<Self>) -> AnyElement {
        match tab {
            SettingsTab::General | SettingsTab::RawDecoding => {
                self.render_general_tab(cx).into_any_element()
            }
            SettingsTab::Automation => self.render_automation_pane(cx),
            SettingsTab::Transcription | SettingsTab::DescriptionAssistant => {
                self.render_transcription_tab(cx).into_any_element()
            }
            SettingsTab::DescriptionModels => self
                .render_group_card(tr!("Description Models"))
                .child(Self::card_body().py_3().child(self.render_description_models_block(cx)))
                .into_any_element(),
            SettingsTab::Develop => self.render_develop_tab(cx).into_any_element(),
            SettingsTab::Metadata => self.render_metadata_tab(cx).into_any_element(),
            SettingsTab::Keywords => self.render_keywords_tab(cx).into_any_element(),
            SettingsTab::StructuredPersonShown => {
                self.render_structured_person_shown_tab(cx).into_any_element()
            }
            SettingsTab::QuickLists => self.render_quick_lists_pane(cx),
            SettingsTab::Templates => self.render_templates_tab(cx).into_any_element(),
            SettingsTab::Watermarks => self.render_watermarks_pane(cx),
            SettingsTab::StructuredImport => self.render_structured_import_tab(cx).into_any_element(),
            SettingsTab::FaceRecognition => div()
                .flex()
                .flex_col()
                .gap_4()
                .child(self.render_faces_tab(cx))
                .child(self.render_sports_vision_card(cx))
                .into_any_element(),
            SettingsTab::KnownPeople => self.render_known_people_pane(cx),
            SettingsTab::Teams => self.render_teams_pane(cx),
            SettingsTab::Locations => self.render_locations_pane(cx),
            SettingsTab::Format => div()
                .flex()
                .flex_col()
                .gap_4()
                .child(self.render_format_pane(cx))
                .child(self.render_tools_sync_tab(cx))
                .into_any_element(),
            SettingsTab::Ftp => self.render_ftp_pane(cx),
            SettingsTab::WebDownloads => self.render_web_downloads_pane(cx),
            SettingsTab::Updates => self.render_updates_pane(cx),
            SettingsTab::Signing | SettingsTab::Sync => {
                self.render_tools_sync_tab(cx).into_any_element()
            }
            SettingsTab::Shortcuts => self.render_shortcuts_pointer(cx).into_any_element(),
            SettingsTab::Licenses => self.render_licenses_pane(),
        }
    }

    // -----------------------------------------------------------------------
    // Shared bits of the new panes
    // -----------------------------------------------------------------------

    /// SwiftUI's `LabeledContent`: a label on the left, the value on the right.
    pub(super) fn labeled_row(label: impl Into<SharedString>, value: impl Into<SharedString>) -> Div {
        div()
            .py_1p5()
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(TEXT_PRIMARY))
                    .child(label.into()),
            )
            .child(
                div()
                    .min_w_0()
                    .text_xs()
                    .text_color(rgb(TEXT_SECONDARY))
                    .text_right()
                    .child(value.into()),
            )
    }

    fn caption(text: impl Into<SharedString>) -> Div {
        div()
            .py_1()
            .text_size(px(11.0))
            .text_color(rgb(TEXT_MUTED))
            .child(text.into())
    }

    pub(super) fn pane_button(id: &'static str, label: &'static str) -> Stateful<Div> {
        div()
            .id(id)
            .flex_shrink_0()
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
            .child(label)
    }

    /// A row of buttons, right-aligned like SwiftUI's form buttons.
    pub(super) fn button_row() -> Div {
        div().pt_1p5().pb_1().flex().justify_end().gap_2()
    }

    pub(super) fn open_export_drawer(&mut self, cx: &mut Context<Self>) {
        self.app.update(cx, |a, cx| a.open_export_drawer_from_settings(cx));
        PhotoApp::activate_main_window(cx);
    }

    // -----------------------------------------------------------------------
    // People and Groups › Teams
    // -----------------------------------------------------------------------

    /// SwiftUI embeds the Teams library here; Rust's lives in the main window, so the pane
    /// summarises it and opens the Teams Library sheet.
    fn render_teams_pane(&self, cx: &mut Context<Self>) -> AnyElement {
        let (team_count, player_count, active) = {
            let app = self.app.read(cx);
            let store = app.team_store_for_settings();
            (
                store.teams.len(),
                store.teams.iter().map(|t| t.members.len()).sum::<usize>(),
                store.active_teams().into_iter().map(|t| t.name.clone()).collect::<Vec<_>>(),
            )
        };
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                self.render_group_card(tr!("Teams")).child(
                    Self::card_body()
                        .child(Self::labeled_row(
                            tr!("Teams Library"),
                            if team_count == 0 {
                                tr!("Empty").to_string()
                            } else {
                                let teams = if team_count == 1 {
                                    tr!("1 team").to_string()
                                } else {
                                    tr!("%lld teams", team_count)
                                };
                                let players = if player_count == 1 {
                                    tr!("1 player").to_string()
                                } else {
                                    tr!("%lld players", player_count)
                                };
                                format!("{teams}, {players}")
                            },
                        ))
                        .child(Self::labeled_row(
                            tr!("Active for number lookup"),
                            if active.is_empty() {
                                tr!("None").to_string()
                            } else {
                                active.join(", ")
                            },
                        ))
                        .child(Self::caption(tr!(
                            "Team rosters, kits and jersey numbers for sports tagging. Typing a number (9, #9 or nor9) in Person Shown or a face name looks it up in the active teams."
                        )))
                        .child(Self::button_row().child(
                            Self::pane_button("teams-open-library", tr!("Open Teams Library…"))
                                .on_click(cx.listener(|win, _, _, cx| {
                                    win.app.update(cx, |a, cx| a.open_teams_library_sheet(false, cx));
                                    PhotoApp::activate_main_window(cx);
                                })),
                        )),
                ),
            )
            .into_any_element()
    }

    // -----------------------------------------------------------------------
    // Application › Licenses
    // -----------------------------------------------------------------------

    fn render_licenses_pane(&self) -> AnyElement {
        let mut body = Self::card_body();
        for (i, c) in COMPONENTS.iter().enumerate() {
            let url = c.url;
            body = body.child(
                div()
                    .py_1p5()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .when(i > 0, |d| d.border_t_1().border_color(rgb(BORDER_HAIRLINE)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(1.0))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child(c.name),
                            )
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(tr(c.detail)),
                            ),
                    )
                    .child(
                        div()
                            .id(ElementId::Name(SharedString::from(format!("license-{i}"))))
                            .text_xs()
                            .text_color(rgb(0x93c5fd))
                            .cursor_pointer()
                            .hover(|s| s.underline())
                            .on_click(move |_, _, cx| cx.open_url(url))
                            .child(c.license),
                    ),
            );
        }
        for spec in crate::ai_masking::AI_MASK_MODEL_SPECS {
            body = body.child(
                div()
                    .py_1p5()
                    .border_t_1()
                    .border_color(rgb(BORDER_HAIRLINE))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(1.0))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child(spec.model_title),
                            )
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(tr!("AI masking model, downloaded on request")),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(spec.license_name),
                    ),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child(tr!(
                "Aagedal Photo Agent %@ (Rust)",
                env!("CARGO_PKG_VERSION")
            )))
            .child(self.render_group_card(tr!("Open Source Components")).child(body))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn license_details_are_translated() {
        let missing = super::super::untranslated_keys(COMPONENTS.iter().map(|c| c.detail));
        assert!(missing.is_empty(), "untranslated licence details:\n{}", missing.join("\n"));
    }
}
