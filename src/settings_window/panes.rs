//! The Settings sidebar (search field, SwiftUI's groups, rows with search hints), the "No
//! Results" state, which content each pane shows, and the panes SwiftUI has that the Rust
//! settings didn't: Quick Lists, Watermarks, Teams, Locations, Format, FTP, Web Downloads and
//! Licenses.
//!
//! Most of those settings live elsewhere in Rust (the Export and Upload drawers, the Teams
//! Library sheet, Web Import), so their panes show the current values and open the editor in
//! the main window. SwiftUI's export settings are read through `swift_transfer_prefs`, the same
//! mapping the "Photo Agent defaults" export preset uses.

use super::sections::SETTINGS_GROUPS;
use super::*;
use crate::app_paths::SharedLibrary;
use gpui::{AnyElement, Div, Stateful};

/// SwiftUI `QuickListType`: raw value (the `quick/<raw>.txt` file) and display name.
const QUICK_LISTS: [(&str, &str); 8] = [
    ("keywords", "Keywords"),
    ("personShown", "Person Shown"),
    ("copyright", "Copyright"),
    ("creator", "Creator"),
    ("credit", "Credit"),
    ("city", "City"),
    ("country", "Country"),
    ("event", "Event"),
];

/// A component listed under Licenses: name, what it does here, licence, link.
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
                "Search Settings",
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
                    .child(group),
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
                    .child(format!("No Results for “{}”", query.trim())),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(TEXT_MUTED))
                    .child("Check the spelling or try a new search."),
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
                .render_group_card("Description Models")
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
            SettingsTab::KnownPeople => self.render_faces_tab(cx).into_any_element(),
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

    /// The SwiftUI export settings, as the export preset Rust builds from them.
    fn swift_export_defaults(&self, cx: &App) -> crate::export::ExportPreset {
        let app = self.app.read(cx);
        let base = app
            .export_presets_for_settings()
            .iter()
            .find(|p| p.name == crate::swift_transfer_prefs::DEFAULTS_PRESET_NAME)
            .cloned()
            .unwrap_or_default();
        crate::swift_transfer_prefs::export_preset_from_swift(crate::swift_defaults::shared(), &base)
    }

    fn open_export_drawer(&mut self, cx: &mut Context<Self>) {
        self.app.update(cx, |a, cx| a.open_export_drawer_from_settings(cx));
        PhotoApp::activate_main_window(cx);
    }

    // -----------------------------------------------------------------------
    // Library & Metadata › Quick Lists
    // -----------------------------------------------------------------------

    /// SwiftUI's Quick Lists: entry counts of `Lists/quick/<list>.txt`. Rust doesn't edit quick
    /// lists yet, so the pane is read-only and points at Photo Agent for edits.
    fn render_quick_lists_pane(&self, cx: &mut Context<Self>) -> AnyElement {
        let dir = SharedLibrary::Lists.dir().join("quick");
        let mut body = Self::card_body();
        for (raw, name) in QUICK_LISTS {
            let path = dir.join(format!("{raw}.txt"));
            let value = match crate::swift_lists::read_managed_list_file(&path) {
                crate::list_store::ListFileRead::Missing => "No list".to_string(),
                crate::list_store::ListFileRead::Unreadable(err) => err,
                crate::list_store::ListFileRead::Bytes(bytes) => {
                    match crate::swift_lists::decode_managed_text(&bytes) {
                        Ok(text) => {
                            let n = crate::swift_lists::parse_approved_list(text).len();
                            format!("{n} {}", if n == 1 { "entry" } else { "entries" })
                        }
                        Err(err) => err,
                    }
                }
            };
            body = body.child(Self::labeled_row(name, value));
        }
        let reveal_dir = dir.clone();
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                self.render_group_card("Quick Lists").child(
                    body.child(Self::caption(
                        "Autocomplete lists for metadata fields, shared with Photo Agent. Edit them in Photo Agent's Settings › Quick Lists; this app reads them.",
                    ))
                    .child(Self::button_row().child(
                        Self::pane_button("quick-lists-reveal", "Show in Finder").on_click(
                            cx.listener(move |_, _, _, cx| {
                                cx.reveal_path(&reveal_dir);
                            }),
                        ),
                    )),
                ),
            )
            .into_any_element()
    }

    // -----------------------------------------------------------------------
    // Library & Metadata › Watermarks
    // -----------------------------------------------------------------------

    /// Watermarks are part of Rust's export presets (text or image, position, size, opacity).
    fn render_watermarks_pane(&self, cx: &mut Context<Self>) -> AnyElement {
        let presets: Vec<crate::export::ExportPreset> =
            self.app.read(cx).export_presets_for_settings().to_vec();
        let mut body = Self::card_body();
        let with_watermark: Vec<_> = presets.iter().filter(|p| p.watermark_enabled).collect();
        if with_watermark.is_empty() {
            body = body.child(Self::caption("No export preset adds a watermark."));
        }
        for p in with_watermark {
            let kind = match (&p.watermark_image_path, p.watermark_text.trim().is_empty()) {
                (Some(img), _) => format!("Image: {}", path_file_name(img)),
                (None, false) => format!("Text: “{}”", p.watermark_text.trim()),
                (None, true) => "Empty".to_string(),
            };
            body = body.child(Self::labeled_row(
                p.name.clone(),
                format!(
                    "{kind} · {} · {:.0}% opacity",
                    p.watermark_position.label(),
                    p.watermark_opacity * 100.0
                ),
            ));
        }
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                self.render_group_card("Watermarks").child(
                    body.child(Self::caption(
                        "Each export preset can add a text or PNG watermark. Develop layers can add one to a single photo.",
                    ))
                    .child(Self::button_row().child(
                        Self::pane_button("watermarks-open-export", "Edit in Export…")
                            .on_click(cx.listener(|win, _, _, cx| win.open_export_drawer(cx))),
                    )),
                ),
            )
            .into_any_element()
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
                self.render_group_card("Teams").child(
                    Self::card_body()
                        .child(Self::labeled_row(
                            "Teams Library",
                            if team_count == 0 {
                                "Empty".to_string()
                            } else {
                                format!(
                                    "{team_count} {}, {player_count} {}",
                                    if team_count == 1 { "team" } else { "teams" },
                                    if player_count == 1 { "player" } else { "players" }
                                )
                            },
                        ))
                        .child(Self::labeled_row(
                            "Active for number lookup",
                            if active.is_empty() {
                                "None".to_string()
                            } else {
                                active.join(", ")
                            },
                        ))
                        .child(Self::caption(
                            "Team rosters, kits and jersey numbers for sports tagging. Typing a number (9, #9 or nor9) in Person Shown or a face name looks it up in the active teams.",
                        ))
                        .child(Self::button_row().child(
                            Self::pane_button("teams-open-library", "Open Teams Library…")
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
    // Export & Publishing › Locations / Format
    // -----------------------------------------------------------------------

    fn render_locations_pane(&self, cx: &mut Context<Self>) -> AnyElement {
        use crate::export::ExportLocationMode;
        let preset = self.swift_export_defaults(cx);
        let mut body = Self::card_body().child(Self::labeled_row(
            "Save Exported Files",
            preset.location_mode.label(),
        ));
        match preset.location_mode {
            ExportLocationMode::CustomSubfolder => {
                body = body.child(Self::labeled_row(
                    "Sub-folder Name",
                    preset.custom_subfolder_name.clone(),
                ));
            }
            ExportLocationMode::SpecificFolder => {
                body = body.child(Self::labeled_row(
                    "Export Folder",
                    preset
                        .specific_folder_path
                        .as_deref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| "Not chosen".to_string()),
                ));
            }
            _ => {}
        }
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                self.render_synced_group_card(
                    "Export Location",
                    &[
                        crate::swift_settings::keys::EXPORT_LOCATION_MODE,
                        crate::swift_settings::keys::EXPORT_CUSTOM_SUBFOLDER_NAME,
                    ],
                )
                .child(
                    body.child(Self::caption(
                        "Shared with Photo Agent's export settings (the “Photo Agent defaults” export preset). Each export preset can choose its own location.",
                    ))
                    .child(Self::button_row().child(
                        Self::pane_button("locations-open-export", "Edit in Export…")
                            .on_click(cx.listener(|win, _, _, cx| win.open_export_drawer(cx))),
                    )),
                ),
            )
            .child(
                self.render_group_card("RAW Archive Location").child(
                    Self::card_body().child(Self::caption(
                        "Archiving RAW files as DNG isn't available in this app yet; Photo Agent keeps its RAW archive settings.",
                    )),
                ),
            )
            .into_any_element()
    }

    fn render_format_pane(&self, cx: &mut Context<Self>) -> AnyElement {
        let preset = self.swift_export_defaults(cx);
        use crate::export::ExportFormat;
        let quality = if matches!(
            preset.format,
            ExportFormat::Jpeg | ExportFormat::Avif | ExportFormat::Jxl
        ) {
            format!("{}", preset.jpeg_quality)
        } else {
            "—".to_string()
        };
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                self.render_synced_group_card(
                    "Default Export Format",
                    &[
                        crate::swift_settings::keys::EXPORT_FORMAT_SDR,
                        crate::swift_settings::keys::EXPORT_QUALITY_SDR,
                        crate::swift_settings::keys::EXPORT_COLOR_GAMUT_SDR,
                        crate::swift_settings::keys::EXPORT_RESOLUTION_LIMIT,
                        crate::swift_settings::keys::EXPORT_EDIT_VERSIONS_MODE,
                    ],
                )
                .child(
                    Self::card_body()
                        .child(Self::labeled_row("Default Format", preset.format.label()))
                        .child(Self::labeled_row("Quality", quality))
                        .child(Self::labeled_row("Color Gamut", preset.color_space.label()))
                        .child(Self::labeled_row("Dynamic Range", preset.hdr_mode.label()))
                        .child(Self::labeled_row(
                            "Maximum Long Edge",
                            preset
                                .max_long_edge
                                .map(|px| format!("{px} px"))
                                .unwrap_or_else(|| "Original".to_string()),
                        ))
                        .child(Self::labeled_row("Export Versions", preset.edit_versions_mode.label()))
                        .child(Self::caption(
                            "Shared with Photo Agent's export settings (the “Photo Agent defaults” export preset). HEIC, TIFF compression and the HDR format choice stay as Photo Agent set them.",
                        ))
                        .child(Self::button_row().child(
                            Self::pane_button("format-open-export", "Edit in Export…")
                                .on_click(cx.listener(|win, _, _, cx| win.open_export_drawer(cx))),
                        )),
                ),
            )
            .into_any_element()
    }

    // -----------------------------------------------------------------------
    // Export & Publishing › FTP
    // -----------------------------------------------------------------------

    /// SwiftUI's FTP servers (Rust reads and writes the same `ftpConnections`, with passwords in
    /// the keychain); edited in the Upload drawer.
    fn render_ftp_pane(&self, cx: &mut Context<Self>) -> AnyElement {
        use crate::upload::UploadProtocol;
        let servers: Vec<crate::upload::UploadDestination> = self
            .app
            .read(cx)
            .upload_destinations_for_settings()
            .iter()
            .filter(|d| d.protocol != UploadProtocol::LocalFolder)
            .cloned()
            .collect();
        let mut body = Self::card_body();
        if servers.is_empty() {
            body = body.child(Self::caption("No FTP servers configured"));
        }
        for d in &servers {
            let scheme = match d.protocol {
                UploadProtocol::Sftp => "sftp",
                UploadProtocol::Ftps => "ftps",
                _ => "ftp",
            };
            body = body.child(Self::labeled_row(
                d.name.clone(),
                format!("{scheme}://{} · {}", d.target, d.render_mode.label()),
            ));
        }
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                self.render_synced_group_card(
                    "FTP Servers",
                    &[crate::swift_settings::keys::FTP_CONNECTIONS],
                )
                .child(
                    body.child(Self::caption(
                        "Shared with Photo Agent. Each server chooses what to render before upload (RAW & Edited, All, or Skip Edited).",
                    ))
                    .child(Self::button_row().child(
                        Self::pane_button("ftp-open-upload", "Edit in Upload…").on_click(
                            cx.listener(|win, _, _, cx| {
                                win.app.update(cx, |a, cx| a.open_upload_drawer_from_settings(cx));
                                PhotoApp::activate_main_window(cx);
                            }),
                        ),
                    )),
                ),
            )
            .into_any_element()
    }

    // -----------------------------------------------------------------------
    // Export & Publishing › Web Downloads
    // -----------------------------------------------------------------------

    /// SwiftUI bundles gallery-dl and yt-dlp; Rust's Web Import reads image links from a page
    /// itself, so there is nothing to install or update.
    fn render_web_downloads_pane(&self, cx: &mut Context<Self>) -> AnyElement {
        let history = crate::web_import::load_web_import_history();
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                self.render_group_card("Web Download Tools").child(
                    Self::card_body()
                        .child(Self::labeled_row("Web Import", "Built in"))
                        .child(Self::labeled_row(
                            "Downloaded so far",
                            format!("{} images", history.records.len()),
                        ))
                        .child(Self::caption(
                            "Web Import finds the images on a web page and downloads the ones you pick into the open folder. Photo Agent's gallery-dl and yt-dlp tools (Instagram and X posts, video) aren't part of this app.",
                        ))
                        .child(Self::button_row().child(
                            Self::pane_button("web-downloads-open", "Open Web Import…").on_click(
                                cx.listener(|win, _, _, cx| {
                                    win.app.update(cx, |a, cx| a.open_web_import_modal(cx));
                                    PhotoApp::activate_main_window(cx);
                                }),
                            ),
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
                                    .child(c.detail),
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
                                    .child("AI masking model, downloaded on request"),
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
            .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child(format!(
                "Aagedal Photo Agent {} (Rust)",
                env!("CARGO_PKG_VERSION")
            )))
            .child(self.render_group_card("Open Source Components").child(body))
            .into_any_element()
    }
}
