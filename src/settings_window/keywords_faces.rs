use super::*;

/// Shown when SwiftUI (or its MCP helper) holds the keyword-settings reservation.
const APPROVED_MODE_BUSY_MESSAGE: &str =
    "Approved keyword settings are being changed elsewhere. Try again in a moment.";

/// SwiftUI's `ApprovedListMode.allCases`, the "When typing a non-approved keyword" choices.
fn approved_picker_modes() -> impl Iterator<Item = ApprovedKeywordsMode> {
    ApprovedKeywordsMode::ALL
        .into_iter()
        .filter(|m| *m != ApprovedKeywordsMode::Off)
}

/// The mode the picker shows: the active one, or SwiftUI's saved mode (default Warn) while the
/// list is off, which turning the list on restores.
fn approved_picker_mode(
    active: ApprovedKeywordsMode,
    stored_raw: Option<&str>,
) -> ApprovedKeywordsMode {
    if active != ApprovedKeywordsMode::Off {
        return active;
    }
    crate::approved_keywords_settings::mode_from_swift(true, stored_raw)
}

/// `ApprovedListMode.displayName`.
fn approved_mode_title(mode: ApprovedKeywordsMode) -> &'static str {
    match mode {
        ApprovedKeywordsMode::Suggest => "Suggest only",
        ApprovedKeywordsMode::Strict => "Strict — reject",
        ApprovedKeywordsMode::Warn | ApprovedKeywordsMode::Off => "Warn",
    }
}

/// `ApprovedListMode.description`.
fn approved_mode_description(mode: ApprovedKeywordsMode) -> &'static str {
    match mode {
        ApprovedKeywordsMode::Suggest => {
            "Show suggestions while typing. Any keyword can be added; no warning for non-approved entries."
        }
        ApprovedKeywordsMode::Strict => {
            "Show suggestions and reject any keyword not in the approved list. Existing non-approved keywords on a photo are flagged but not removed."
        }
        ApprovedKeywordsMode::Warn | ApprovedKeywordsMode::Off => {
            "Show suggestions and visually flag any keyword that is not in the approved list. Non-approved keywords are still allowed."
        }
    }
}

impl SettingsWindow {
    /// The "Use approved keywords list" switch and the mode picker. Saved to SwiftUI's keys
    /// first; refused while SwiftUI or its MCP helper is changing keyword settings.
    fn set_approved_keywords_mode(&mut self, mode: ApprovedKeywordsMode, cx: &mut Context<Self>) {
        let saved = self.app.update(cx, |a, cx| {
            if !crate::app::save_approved_keywords_mode_setting(mode) {
                return false;
            }
            a.approved_keywords_mode = mode;
            a.save_workspace_settings();
            cx.notify();
            true
        });
        if !saved {
            self.set_banner(false, APPROVED_MODE_BUSY_MESSAGE);
        }
        cx.notify();
    }

    /// "Always allow keywords from a structured list" (SwiftUI's
    /// `approvedList.keywords.allowStructuredBypass`, written with its settings history).
    fn set_allow_structured_bypass(&mut self, allow: bool, cx: &mut Context<Self>) {
        let defaults = crate::swift_defaults::shared();
        if !crate::approved_keywords_settings::save_allow_structured_bypass(defaults, allow) {
            self.set_banner(false, APPROVED_MODE_BUSY_MESSAGE);
        }
        // The main window's `#` suggestions read the switch on their next lookup.
        self.app.update(cx, |_, cx| cx.notify());
        cx.notify();
    }

    /// Switch to the Keywords tab on a specific subtab (e.g. from the inline `#` missing-list
    /// hint, PR #169).
    pub fn select_keywords_subtab(&mut self, subtab: KeywordsSettingsSubtab, cx: &mut Context<Self>) {
        self.select_tab(SettingsTab::Keywords, cx);
        self.keywords_subtab = subtab;
        cx.notify();
    }

    // -----------------------------------------------------------------------

    pub(super) fn render_keywords_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active_subtab = self.keywords_subtab;
        div()
            .flex()
            .flex_col()
            .gap_3p5()
            // Segmented subtab bar: Structured Keywords | Approved Keywords | Import & Backup
            .child(
                div()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .p(px(2.0))
                            .rounded_md()
                            .bg(rgb(BG_GROUP))
                            .border_1()
                            .border_color(rgb(BORDER_HAIRLINE))
                            .gap(px(2.0))
                            .children(KeywordsSettingsSubtab::ALL.into_iter().map(|st| {
                                let active = active_subtab == st;
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "kw-subtab-{st:?}"
                                    ))))
                                    .px_3p5()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(if active { rgb(ACCENT_BLUE) } else { rgb(BG_GROUP) })
                                    .hover(|s| {
                                        s.bg(if active {
                                            rgb(ACCENT_BLUE)
                                        } else {
                                            rgb(BG_CARD_HOVER)
                                        })
                                    })
                                    .text_xs()
                                    .font_weight(if active {
                                        gpui::FontWeight::SEMIBOLD
                                    } else {
                                        gpui::FontWeight::MEDIUM
                                    })
                                    .text_color(if active {
                                        rgb(0xffffff)
                                    } else {
                                        rgb(TEXT_SECONDARY)
                                    })
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |win, _, _, cx| {
                                        win.keywords_subtab = st;
                                        cx.notify();
                                    }))
                                    .child(st.title())
                            })),
                    ),
            )
            .child(match active_subtab {
                KeywordsSettingsSubtab::Structured => {
                    self.render_structured_keywords_subtab(cx).into_any_element()
                }
                KeywordsSettingsSubtab::Approved => {
                    self.render_approved_keywords_subtab(cx).into_any_element()
                }
                KeywordsSettingsSubtab::Backup => {
                    self.render_keywords_backup_subtab(cx).into_any_element()
                }
            })
    }

    fn render_approved_keywords_subtab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (mode, approved, load_error, storage_unavailable) = {
            let a = self.app.read(cx);
            (
                a.approved_keywords_mode,
                a.approved_keywords.clone(),
                a.approved_keywords_read_error().map(str::to_string),
                crate::app::lists_storage_unavailable(),
            )
        };
        let enabled = mode != ApprovedKeywordsMode::Off;
        let allow_structured_bypass =
            crate::approved_keywords_settings::allow_structured_bypass(crate::swift_defaults::shared());
        let picker_mode = approved_picker_mode(
            mode,
            crate::swift_defaults::shared()
                .string(crate::approved_keywords_settings::MODE_KEY)
                .as_deref(),
        );
        div()
            .flex()
            .flex_col()
            .gap_3p5()
            .child(
                self.render_group_card("Approved Keywords Controlled Vocabulary")
                    .child(
                        Self::card_body()
                            .gap_2()
                            .child(self.render_toggle_row(
                                "appkw-enabled",
                                "Use approved keywords list",
                                "Optional controlled vocabulary for newsrooms and agencies. When enabled, non-approved keywords can be suggested, flagged with a warning, or blocked.",
                                enabled,
                                move |win, cx| {
                                    let next = if enabled {
                                        ApprovedKeywordsMode::Off
                                    } else {
                                        picker_mode
                                    };
                                    win.set_approved_keywords_mode(next, cx);
                                },
                                cx,
                            ))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(if enabled {
                                                rgb(TEXT_PRIMARY)
                                            } else {
                                                rgb(TEXT_MUTED)
                                            })
                                            .child("When typing a non-approved keyword"),
                                    )
                                    .children(approved_picker_modes().map(|m| {
                                        let active = picker_mode == m;
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "appkw-mode-{}",
                                                m.label()
                                            ))))
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .py(px(2.0))
                                            .text_size(px(11.5))
                                            .text_color(if enabled {
                                                rgb(TEXT_PRIMARY)
                                            } else {
                                                rgb(TEXT_MUTED)
                                            })
                                            .child(
                                                div()
                                                    .size(px(12.0))
                                                    .rounded_full()
                                                    .border_1()
                                                    .border_color(if active && enabled {
                                                        rgb(ACCENT_BLUE)
                                                    } else {
                                                        rgb(BORDER_STRONG)
                                                    })
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .when(active, |d| {
                                                        d.child(
                                                            div().size(px(6.0)).rounded_full().bg(if enabled {
                                                                rgb(ACCENT_BLUE)
                                                            } else {
                                                                rgb(TEXT_MUTED)
                                                            }),
                                                        )
                                                    }),
                                            )
                                            .child(approved_mode_title(m))
                                            .when(enabled && !active, |d| {
                                                d.cursor_pointer().on_click(cx.listener(move |win, _, _, cx| {
                                                    win.set_approved_keywords_mode(m, cx);
                                                }))
                                            })
                                    }))
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(approved_mode_description(picker_mode)),
                                    ),
                            )
                            // SwiftUI disables the switch while the list is off.
                            .child(
                                div()
                                    .when(!enabled, |d| d.opacity(0.5))
                                    .child(self.render_toggle_row(
                                        "appkw-structured-bypass",
                                        "Always allow keywords from a structured list",
                                        "When on, keywords picked from the structured-keywords tree bypass approved-list validation. When off, they are validated like any other source.",
                                        allow_structured_bypass,
                                        move |win, cx| {
                                            if enabled {
                                                win.set_allow_structured_bypass(!allow_structured_bypass, cx);
                                            }
                                        },
                                        cx,
                                    )),
                            )
                            .child(Self::hairline())
                            .when(storage_unavailable, |card| {
                                card.child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(rgb(0xf59e0b))
                                        .child("⚠ iCloud Drive is unavailable — changes can't be saved until it's back."),
                                )
                            })
                            .when_some(load_error, |card, err| {
                                card.child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(rgb(0xf59e0b))
                                        .child(format!("⚠ {err}")),
                                )
                            })
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(div().flex_1().child(self.render_input(
                                        SettingsInputId::ApprovedKwAdd,
                                        &self.approved_kw_add_buf,
                                        "Add approved keyword(s), comma-separated (Enter)…",
                                        false,
                                        cx,
                                    )))
                                    .child(
                                        div()
                                            .id("appkw-add-btn")
                                            .px_3()
                                            .py_1()
                                            .rounded_md()
                                            .bg(rgb(ACCENT_BLUE))
                                            .text_xs()
                                            .text_color(rgb(0xffffff))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|win, _, _, cx| {
                                                win.handle_submit(SettingsInputId::ApprovedKwAdd, cx);
                                                cx.notify();
                                            }))
                                            .child("+ Add"),
                                    ),
                            )
                            .child(if approved.is_empty() {
                                div()
                                    .py_3()
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .child("No approved keywords configured yet.")
                                    .into_any_element()
                            } else {
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_1p5()
                                    .children(approved.into_iter().enumerate().map(|(i, kw)| {
                                        let kw_rm = kw.clone();
                                        div()
                                            .px_2()
                                            .py(px(2.5))
                                            .rounded_full()
                                            .bg(rgb(BG_CARD))
                                            .border_1()
                                            .border_color(rgb(BORDER_HAIRLINE))
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .text_xs()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child(kw)
                                            .child(
                                                div()
                                                    .id(ElementId::Name(SharedString::from(format!(
                                                        "appkw-rm-{i}"
                                                    ))))
                                                    .text_color(rgb(TEXT_MUTED))
                                                    .hover(|s| s.text_color(rgb(ACCENT_RED)))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |win, _, _, cx| {
                                                        let saved = win.app.update(cx, |a, cx| {
                                                            let saved = a.update_approved_keywords(|list| {
                                                                list.retain(|k| k != &kw_rm)
                                                            });
                                                            if saved.is_ok() {
                                                                a.save_workspace_settings();
                                                            }
                                                            cx.notify();
                                                            saved
                                                        });
                                                        if let Err(err) = saved {
                                                            win.set_banner(false, err.message(APPROVED_KEYWORDS_TITLE));
                                                            cx.notify();
                                                        }
                                                    }))
                                                    .child("×"),
                                            )
                                    }))
                                    .into_any_element()
                            }),
                    ),
            )
    }

    fn render_keywords_backup_subtab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap_3p5()
            .child(
                self.render_group_card("Import / Export Keyword & Person Shown Lists")
                    .child(
                        Self::card_body()
                            .gap_2p5()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .id("kw-bak-import")
                                            .px_3()
                                            .py_1p5()
                                            .rounded_md()
                                            .bg(rgb(ACCENT_BLUE))
                                            .hover(|s| s.bg(rgb(0x2563eb)))
                                            .text_xs()
                                            .text_color(rgb(0xffffff))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|win, _, _, cx| {
                                                win.pick_structured_keyword_file(cx);
                                            }))
                                            .child("Import Structured List…"),
                                    )
                                    .child(
                                        div()
                                            .id("kw-bak-export")
                                            .px_3()
                                            .py_1p5()
                                            .rounded_md()
                                            .bg(rgb(BG_CARD))
                                            .border_1()
                                            .border_color(rgb(BORDER_HAIRLINE))
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .text_xs()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|win, _, _, cx| {
                                                win.export_selected_keyword_list(cx);
                                            }))
                                            .child("Export Active List (.txt)…"),
                                    )
                                    .child(
                                        div()
                                            .id("kw-bak-open-full")
                                            .px_3()
                                            .py_1p5()
                                            .rounded_md()
                                            .bg(rgb(BG_CARD))
                                            .border_1()
                                            .border_color(rgb(BORDER_HAIRLINE))
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .text_xs()
                                            .text_color(rgb(0x93c5fd))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|win, _, _, cx| {
                                                win.select_tab(SettingsTab::StructuredImport, cx);
                                            }))
                                            .child("Full App Backup / Restore…"),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(rgb(TEXT_MUTED))
                                    .child("Export and import Photo Mechanic-style .txt trees or open Full App Backup to bundle all structured keyword lists, templates, teams, and Known People."),
                            ),
                    ),
            )
    }

    pub(super) fn render_structured_person_shown_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::person_names_vocabulary::{
            CategoryLanguage, CategoryLanguageSetting, PICKER_HELP, PICKER_LABEL, picker_option_label,
        };
        use super::structured_editor::EditorTarget;
        let (list, cats_as_kw, load_error, storage_unavailable) = {
            let a = self.app.read(cx);
            (
                a.structured_person_shown.clone(),
                a.structured_person_shown_categories_as_keywords,
                a.person_names_read_error().map(str::to_string),
                crate::app::lists_storage_unavailable(),
            )
        };
        let leaf_count = list.count_leaves();
        let search = self.person_search_buf.value.trim().to_string();
        let language = CategoryLanguageSetting::load();
        // SwiftUI's iCloud preference sync would revert these keys, so Rust keeps its own value.
        let defaults = crate::swift_defaults::shared();
        let sync_shadowed = defaults.is_sync_shadowed("structuredPersonShown.categoriesAsKeywords")
            || defaults.is_sync_shadowed(crate::person_names_vocabulary::CATEGORY_LANGUAGE_DEFAULTS_KEY);
        let language_label = picker_option_label(language, &list.nodes);
        let language_menu_open = self.structured_editor.language_menu_open;
        let confirm_clear = self.structured_editor.confirm_clear_person_names;
        let language_options: Vec<CategoryLanguageSetting> = std::iter::once(CategoryLanguageSetting::Automatic)
            .chain(CategoryLanguage::ALL.into_iter().map(CategoryLanguageSetting::Fixed))
            .collect();

        let language_picker = div()
            .relative()
            .child(
                div()
                    .id("sps-category-language")
                    .px_2()
                    .py(px(3.0))
                    .rounded_sm()
                    .bg(rgb(BG_CARD))
                    .border_1()
                    .border_color(rgb(BORDER_HAIRLINE))
                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                    .cursor_pointer()
                    .text_size(px(11.0))
                    .text_color(rgb(TEXT_PRIMARY))
                    .tooltip(move |_, cx| {
                        use gpui::AppContext as _;
                        cx.new(|_| super::structured_editor::TooltipText(PICKER_HELP)).into()
                    })
                    .on_click(cx.listener(|win, _, _, cx| {
                        win.structured_editor.language_menu_open = !win.structured_editor.language_menu_open;
                        cx.notify();
                    }))
                    .child(format!("{PICKER_LABEL}: {language_label} ▾")),
            )
            .when(language_menu_open, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(26.0))
                        .left_0()
                        .w(px(190.0))
                        .p_1()
                        .rounded_md()
                        .bg(rgb(0x232329))
                        .border_1()
                        .border_color(rgb(0x3a3a44))
                        .shadow_lg()
                        .flex()
                        .flex_col()
                        .gap(px(1.0))
                        .children(language_options.into_iter().enumerate().map(|(i, option)| {
                            let active = option == language;
                            div()
                                .id(ElementId::Name(SharedString::from(format!("sps-lang-{i}"))))
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .text_xs()
                                .text_color(rgb(TEXT_PRIMARY))
                                .when(active, |d| d.bg(rgb(ACCENT_BLUE_DIM)))
                                .hover(|s| s.bg(rgb(ACCENT_BLUE)))
                                .cursor_pointer()
                                .when(i == 1, |d| d.border_t_1().border_color(rgb(0x35353f)))
                                .on_click(cx.listener(move |win, _, _, cx| {
                                    win.structured_editor.language_menu_open = false;
                                    if let Err(err) = option.save() {
                                        win.set_banner(false, format!("Couldn't save the language: {err}"));
                                    }
                                    cx.notify();
                                }))
                                .child(picker_option_label(option, &list.nodes))
                        })),
                )
            });

        div()
            .flex()
            .flex_col()
            .gap_3p5()
            // Top bar: toggle + language + Import / Export / Clear
            .child(
                self.render_group_card("Person Names")
                    .child(
                        Self::card_body()
                            .gap_2()
                            .child(self.render_toggle_row(
                                "set-sps-cats-as-kw",
                                "Add category names as keywords",
                                "When picking a person from Person Names, also add the parent category path as Keywords.",
                                cats_as_kw,
                                |win, cx| {
                                    win.app.update(cx, |a, cx| {
                                        a.structured_person_shown_categories_as_keywords =
                                            !a.structured_person_shown_categories_as_keywords;
                                        crate::app::save_categories_as_keywords_setting(
                                            a.structured_person_shown_categories_as_keywords,
                                        );
                                        a.save_workspace_settings();
                                        cx.notify();
                                    });
                                },
                                cx,
                            ))
                            .child(Self::hairline())
                            .child(
                                div()
                                    .py_1()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(language_picker)
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .child(
                                                div()
                                                    .id("sps-import-file")
                                                    .px_2p5()
                                                    .py_1()
                                                    .rounded_md()
                                                    .bg(rgb(ACCENT_BLUE))
                                                    .hover(|s| s.bg(rgb(0x2563eb)))
                                                    .text_xs()
                                                    .text_color(rgb(0xffffff))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|win, _, _, cx| {
                                                        win.pick_structured_person_shown_file(cx);
                                                    }))
                                                    .child("Import from File…"),
                                            )
                                            .when(!list.nodes.is_empty(), |r| {
                                                r.child(
                                                    div()
                                                        .id("sps-export-file")
                                                        .px_2p5()
                                                        .py_1()
                                                        .rounded_md()
                                                        .bg(rgb(BG_CARD))
                                                        .border_1()
                                                        .border_color(rgb(BORDER_HAIRLINE))
                                                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                        .text_xs()
                                                        .text_color(rgb(0x93c5fd))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(|win, _, _, cx| {
                                                            win.export_structured_person_shown(cx);
                                                        }))
                                                        .child("Export to File…"),
                                                )
                                                .child(
                                                    div()
                                                        .id("sps-clear")
                                                        .px_2p5()
                                                        .py_1()
                                                        .rounded_md()
                                                        .bg(rgb(0x361d22))
                                                        .hover(|s| s.bg(rgb(0x4c222a)))
                                                        .text_xs()
                                                        .text_color(rgb(0xfca5a5))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(|win, _, _, cx| {
                                                            win.pending_sps_import_path = None;
                                                            win.structured_editor.confirm_clear_person_names = true;
                                                            cx.notify();
                                                        }))
                                                        .child("Clear"),
                                                )
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(rgb(TEXT_MUTED))
                                    .child("Group names under [Categories], add @titles for caption variables, {Synonyms} for alternate spellings, and attach #keywords that should be applied alongside a person."),
                            )
                            .when(sync_shadowed, |card| {
                                card.child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(rgb(TEXT_MUTED))
                                        .child("These Person Names settings are saved in this app only while iCloud preference sync is on; the SwiftUI app keeps its synced value."),
                                )
                            })
                            .when(storage_unavailable, |card| {
                                card.child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(rgb(0xf59e0b))
                                        .child("⚠ iCloud Drive is unavailable — changes can't be saved until it's back."),
                                )
                            })
                            .when_some(load_error, |card, err| {
                                card.child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(rgb(0xf59e0b))
                                        .child(format!("⚠ {err}")),
                                )
                            })
                            .when(confirm_clear, |card| {
                                card.child(
                                    div()
                                        .p_2()
                                        .rounded_md()
                                        .bg(rgb(0x361d22))
                                        .border_1()
                                        .border_color(rgb(0x7f1d1d))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                        .text_color(rgb(0xfca5a5))
                                                        .child("Clear Person Names?"),
                                                )
                                                .child(div().text_size(px(11.0)).text_color(rgb(0xfecaca)).child(
                                                    if leaf_count > 0 {
                                                        format!("All Person Names ({leaf_count} names) will be removed. Export first if you may need them again.")
                                                    } else {
                                                        "All Person Names will be removed.".to_string()
                                                    },
                                                )),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .gap_1p5()
                                                .flex_shrink_0()
                                                .child(
                                                    div()
                                                        .id("sps-clear-cancel")
                                                        .px_2()
                                                        .py(px(3.0))
                                                        .rounded_sm()
                                                        .bg(rgb(BG_CARD))
                                                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                        .text_xs()
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(|win, _, _, cx| {
                                                            win.structured_editor.confirm_clear_person_names = false;
                                                            cx.notify();
                                                        }))
                                                        .child("Cancel"),
                                                )
                                                .child(
                                                    div()
                                                        .id("sps-clear-confirm")
                                                        .px_2()
                                                        .py(px(3.0))
                                                        .rounded_sm()
                                                        .bg(rgb(0x991b1b))
                                                        .hover(|s| s.bg(rgb(0xb91c1c)))
                                                        .text_xs()
                                                        .text_color(rgb(0xffffff))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(|win, _, _, cx| {
                                                            win.structured_editor.confirm_clear_person_names = false;
                                                            let saved = win.app.update(cx, |a, cx| {
                                                                let saved = a.clear_person_names();
                                                                cx.notify();
                                                                saved
                                                            });
                                                            match saved {
                                                                Ok(()) => {
                                                                    win.structured_editor.drop_draft(EditorTarget::PersonNames);
                                                                    win.set_banner(true, "Cleared Person Names")
                                                                }
                                                                Err(err) => win.set_banner(false, err.message(PERSON_NAMES_TITLE)),
                                                            }
                                                            cx.notify();
                                                        }))
                                                        .child("Clear"),
                                                ),
                                        ),
                                )
                            })
                            .when_some(self.pending_sps_import_path.clone(), |card, pending_path| {
                                let fname = path_file_name(&pending_path);
                                let path_confirm = pending_path.clone();
                                card.child(
                                    div()
                                        .p_2()
                                        .rounded_md()
                                        .bg(rgb(0x332214))
                                        .border_1()
                                        .border_color(rgb(0xd97706))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            div()
                                                .flex_1()
                                                .text_xs()
                                                .text_color(rgb(0xfde68a))
                                                .child(format!(
                                                    "Replace current Person Names tree ({leaf_count} names) with “{fname}”?"
                                                )),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_1p5()
                                                .flex_shrink_0()
                                                .child(
                                                    div()
                                                        .id("sps-import-cancel")
                                                        .px_2()
                                                        .py(px(3.0))
                                                        .rounded_sm()
                                                        .bg(rgb(BG_CARD))
                                                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                        .text_xs()
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(|win, _, _, cx| {
                                                            win.pending_sps_import_path = None;
                                                            cx.notify();
                                                        }))
                                                        .child("Cancel"),
                                                )
                                                .child(
                                                    div()
                                                        .id("sps-import-confirm")
                                                        .px_2()
                                                        .py(px(3.0))
                                                        .rounded_sm()
                                                        .bg(rgb(0x991b1b))
                                                        .hover(|s| s.bg(rgb(0xb91c1c)))
                                                        .text_xs()
                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                        .text_color(rgb(0xffffff))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(move |win, _, _, cx| {
                                                            win.perform_structured_person_shown_import(
                                                                path_confirm.clone(),
                                                                cx,
                                                            );
                                                        }))
                                                        .child("Replace"),
                                                ),
                                        ),
                                )
                            }),
                    ),
            )
            // Inline embedded tree editor
            .child(
                self.render_group_card("Inline Person Tree Editor")
                    .child(
                        Self::card_body()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .gap_1p5()
                                    .child(div().w(px(130.0)).child(self.render_input(
                                        SettingsInputId::PersonNewCategory,
                                        &self.person_new_cat_buf,
                                        "[Category]",
                                        false,
                                        cx,
                                    )))
                                    .child(div().flex_1().child(self.render_input(
                                        SettingsInputId::PersonNewName,
                                        &self.person_new_name_buf,
                                        "Person name (Enter)",
                                        false,
                                        cx,
                                    )))
                                    .child(div().w(px(135.0)).child(self.render_input(
                                        SettingsInputId::PersonNewTitle,
                                        &self.person_new_title_buf,
                                        "@title (optional)",
                                        false,
                                        cx,
                                    )))
                                    .child(div().w(px(130.0)).child(self.render_input(
                                        SettingsInputId::PersonRelatedKw,
                                        &self.person_related_kw_buf,
                                        "#related keywords",
                                        false,
                                        cx,
                                    )))
                                    .child(
                                        div()
                                            .id("sps-add-entry")
                                            .px_2p5()
                                            .py_1()
                                            .rounded_md()
                                            .bg(rgb(ACCENT_BLUE))
                                            .text_xs()
                                            .text_color(rgb(0xffffff))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|win, _, _, cx| {
                                                win.handle_submit(SettingsInputId::PersonNewName, cx);
                                                cx.notify();
                                            }))
                                            .child("+ Add"),
                                    ),
                            )
                            .child(self.render_input(
                                SettingsInputId::PersonSearch,
                                &self.person_search_buf,
                                "Search names, titles, or synonyms…",
                                false,
                                cx,
                            ))
                            .child(self.render_structured_tree_editor(EditorTarget::PersonNames, &search, cx)),
                    ),
            )
    }

    fn render_structured_keywords_subtab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (lists, inc_parents, inc_syns) = {
            let a = self.app.read(cx);
            (
                a.structured_keyword_lists.clone(),
                a.include_parent_keyword,
                a.include_keyword_synonyms,
            )
        };
        let active_idx = if lists.is_empty() {
            0
        } else {
            self.selected_kw_list_index.min(lists.len() - 1)
        };
        let active_list = lists.get(active_idx).cloned();
        let kw_search = self.kw_search_buf.value.trim().to_string();

        div()
            .flex()
            .flex_col()
            .gap_3p5()
            // Tagging behavior toggles
            .child(
                self.render_group_card("Structured Keyword Behavior").child(
                    Self::card_body()
                        .child(self.render_toggle_row(
                            "set-kw-parents",
                            "Include Exportable Parent Categories",
                            "Automatically include parent terms along the branch (skipping [Non-Exportable] headers)",
                            inc_parents,
                            |win, cx| {
                                win.app.update(cx, |a, cx| {
                                    a.include_parent_keyword = !a.include_parent_keyword;
                                    a.save_workspace_settings();
                                    cx.notify();
                                });
                            },
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "set-kw-syns",
                            "Include {Synonyms} When Applying Keywords",
                            "Also write Photo Mechanic / Lightroom {synonym} terms to IPTC dc:subject",
                            inc_syns,
                            |win, cx| {
                                win.app.update(cx, |a, cx| {
                                    a.include_keyword_synonyms = !a.include_keyword_synonyms;
                                    a.save_workspace_settings();
                                    cx.notify();
                                });
                            },
                            cx,
                        )),
                ),
            )
            // Master-detail keyword lists
            .child(
                div()
                    .flex()
                    .gap_3p5()
                    // Left: Lists
                    .child(
                        div()
                            .w(px(236.0))
                            .flex_shrink_0()
                            .rounded_lg()
                            .bg(rgb(BG_GROUP))
                            .border_1()
                            .border_color(rgb(BORDER_HAIRLINE))
                            .p_2p5()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child("Keyword Lists"),
                                    )
                                    .child(
                                        div()
                                            .id("set-kw-import-btn")
                                            .px_2()
                                            .py(px(3.0))
                                            .rounded_md()
                                            .bg(rgb(ACCENT_BLUE))
                                            .hover(|s| s.bg(rgb(0x2563eb)))
                                            .text_size(px(10.5))
                                            .text_color(rgb(0xffffff))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|win, _, _, cx| {
                                                win.pick_structured_keyword_file(cx);
                                            }))
                                            .child("Import .txt / .json"),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap_1()
                                    .child(div().flex_1().child(self.render_input(
                                        SettingsInputId::KwNewListName,
                                        &self.kw_new_list_buf,
                                        "New list name (Enter)…",
                                        false,
                                        cx,
                                    ))),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .children(lists.iter().enumerate().map(|(i, list)| {
                                        let sel = i == active_idx;
                                        let enabled = list.enabled;
                                        let count = list.count_nodes();
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "kw-list-row-{i}"
                                            ))))
                                            .px_2()
                                            .py_1p5()
                                            .rounded_md()
                                            .bg(if sel { rgb(ACCENT_BLUE_DIM) } else { rgb(BG_GROUP) })
                                            .border_1()
                                            .border_color(if sel { rgb(ACCENT_BLUE) } else { rgb(BG_GROUP) })
                                            .hover(|s| s.bg(if sel { rgb(ACCENT_BLUE_DIM) } else { rgb(BG_CARD) }))
                                            .cursor_pointer()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap_2()
                                            .on_click(cx.listener(move |win, _, _, cx| {
                                                win.request_keyword_list_switch(i, cx);
                                            }))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .flex()
                                                    .flex_col()
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_weight(gpui::FontWeight::MEDIUM)
                                                            .text_color(if enabled { rgb(TEXT_PRIMARY) } else { rgb(TEXT_MUTED) })
                                                            .overflow_hidden()
                                                            .whitespace_nowrap()
                                                            .child(list.name.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(10.0))
                                                            .text_color(rgb(TEXT_MUTED))
                                                            .child(format!("{count} terms · {}", list.source_format)),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .id(ElementId::Name(SharedString::from(format!(
                                                        "kw-list-en-{i}"
                                                    ))))
                                                    .px_1p5()
                                                    .py(px(1.5))
                                                    .rounded_full()
                                                    .bg(if enabled { rgb(0x1f3b2c) } else { rgb(BG_CARD) })
                                                    .text_size(px(9.5))
                                                    .text_color(if enabled { rgb(0x86efac) } else { rgb(TEXT_MUTED) })
                                                    .on_click(cx.listener(move |win, _, _, cx| {
                                                        cx.stop_propagation();
                                                        let saved = win.app.update(cx, |a, cx| {
                                                            let saved = a.update_keyword_lists(|lists| {
                                                                if let Some(l) = lists.get_mut(i) {
                                                                    l.enabled = !l.enabled;
                                                                }
                                                            });
                                                            cx.notify();
                                                            saved
                                                        });
                                                        if let Err(err) = saved {
                                                            win.set_banner(false, err.message(KEYWORD_LISTS_TITLE));
                                                            cx.notify();
                                                        }
                                                    }))
                                                    .child(if enabled { "ON" } else { "OFF" }),
                                            )
                                    })),
                            ),
                    )
                    // Right: Tree Preview & Add Entry
                    .child(if let Some(list) = active_list {
                        div()
                            .flex_1()
                            .min_w_0()
                            .rounded_lg()
                            .bg(rgb(BG_GROUP))
                            .border_1()
                            .border_color(rgb(BORDER_HAIRLINE))
                            .p_3()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child(list.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .child(
                                                div()
                                                    .id("kw-export-pm")
                                                    .px_2()
                                                    .py(px(3.0))
                                                    .rounded_sm()
                                                    .bg(rgb(BG_CARD))
                                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                    .text_size(px(10.5))
                                                    .text_color(rgb(0x93c5fd))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|win, _, _, cx| {
                                                        win.export_selected_keyword_list(cx);
                                                    }))
                                                    .child("Export PM .txt"),
                                            )
                                            // My Keywords is SwiftUI's built-in keywords.txt list; it can't be deleted.
                                            .when(list.id != crate::swift_lists::MY_KEYWORDS_LIST_ID, |r| {
                                                r.child(
                                                    div()
                                                        .id("kw-del-list")
                                                        .px_2()
                                                        .py(px(3.0))
                                                        .rounded_sm()
                                                        .bg(rgb(0x361d22))
                                                        .hover(|s| s.bg(rgb(0x4c222a)))
                                                        .text_size(px(10.5))
                                                        .text_color(rgb(0xfca5a5))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(move |win, _, _, cx| {
                                                            win.request_delete_keyword_list(active_idx, cx);
                                                        }))
                                                        .child("Delete"),
                                                )
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap_1p5()
                                    .child(div().w(px(140.0)).child(self.render_input(
                                        SettingsInputId::KwNewCategory,
                                        &self.kw_new_cat_buf,
                                        "Parent category",
                                        false,
                                        cx,
                                    )))
                                    .child(div().flex_1().child(self.render_input(
                                        SettingsInputId::KwNewTag,
                                        &self.kw_new_tag_buf,
                                        "Child keyword (Enter to add)",
                                        false,
                                        cx,
                                    )))
                                    .child(
                                        div()
                                            .id("kw-add-node-btn")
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
                                            .on_click(cx.listener(|win, _, _, cx| {
                                                win.handle_submit(SettingsInputId::KwNewTag, cx);
                                                cx.notify();
                                            }))
                                            .child("+ Add"),
                                    ),
                            )
                            .child(self.render_input(
                                SettingsInputId::KwSearch,
                                &self.kw_search_buf,
                                "Search terms or synonyms in this list…",
                                false,
                                cx,
                            ))
                            .child(self.render_structured_tree_editor(
                                super::structured_editor::EditorTarget::KeywordList,
                                &kw_search,
                                cx,
                            ))
                            .into_any_element()
                    } else {
                        div().flex_1().into_any_element()
                    }),
            )
    }

    // -----------------------------------------------------------------------
    // Tab 5: Faces & Known People Library
    // -----------------------------------------------------------------------

    pub(super) fn render_faces_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (
            threshold,
            auto_match,
            show_boxes,
            tiled_detection,
            downloading_models,
            dl_progress,
            dl_status,
            people,
            named_in_folder,
        ) = {
            let a = self.app.read(cx);
            let named_cnt = a
                .face_db
                .clusters
                .iter()
                .filter(|c| !c.ignored && c.name.is_some())
                .count();
            (
                a.face_similarity_threshold,
                a.auto_match_known_people,
                a.show_face_boxes,
                a.face_tiled_detection,
                a.face_model_download.is_downloading(),
                a.face_model_download.progress(),
                a.face_model_download_status.clone(),
                a.known_people.people.clone(),
                named_cnt,
            )
        };
        let neural_status = self.neural_face_status;
        let eff_thr = effective_similarity_threshold(threshold, neural_status.auraface_installed);
        // Face settings Rust writes that SwiftUI syncs through iCloud (see swift_defaults).
        let shadowed_face_settings: Vec<&str> = {
            let defaults = crate::swift_defaults::shared();
            [
                (crate::faces::FACE_TILED_DETECTION_KEY, "Thorough Tiled Detection"),
                (crate::faces::FACE_MIN_QUALITY_KEY, "the Sharpness filter"),
            ]
            .into_iter()
            .filter(|(key, _)| defaults.is_sync_shadowed(key))
            .map(|(_, label)| label)
            .collect()
        };

        let q = self.known_search_buf.value.trim().to_ascii_lowercase();
        let filtered_people: Vec<_> = people
            .into_iter()
            .filter(|p| q.is_empty() || p.name.to_ascii_lowercase().contains(&q))
            .collect();

        let model_row = |id_prefix: &'static str,
                         title: &'static str,
                         subtitle: String,
                         installed: bool,
                         kind: FaceModelKind,
                         cx: &mut Context<Self>| {
            div()
                .py_2()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .px_1p5()
                                        .py(px(1.0))
                                        .rounded_sm()
                                        .bg(if installed {
                                            rgb(0x163826)
                                        } else {
                                            rgb(0x3a2a16)
                                        })
                                        .text_size(px(10.0))
                                        .text_color(if installed {
                                            rgb(0x86efac)
                                        } else {
                                            rgb(0xfcd34d)
                                        })
                                        .child(if installed {
                                            "Installed ✓"
                                        } else {
                                            "Not Installed"
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(rgb(TEXT_MUTED))
                                .child(subtitle),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .when(!installed, |row| {
                            row.child(
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "{id_prefix}-dl"
                                    ))))
                                    .px_2p5()
                                    .py(px(4.0))
                                    .rounded_sm()
                                    .bg(if downloading_models {
                                        rgb(BG_CARD)
                                    } else {
                                        rgb(ACCENT_BLUE)
                                    })
                                    .text_size(px(11.0))
                                    .text_color(rgb(0xffffff))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |win, _, _, cx| {
                                        win.app.update(cx, |a, cx| {
                                            a.download_face_models(Some(kind), cx);
                                        });
                                        cx.notify();
                                    }))
                                    .child("Download"),
                            )
                        })
                        .when(installed, |row| {
                            row.child(
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "{id_prefix}-rm"
                                    ))))
                                    .px_2()
                                    .py(px(4.0))
                                    .rounded_sm()
                                    .bg(rgb(BG_CARD))
                                    .hover(|s| s.bg(rgb(0x452227)))
                                    .text_size(px(10.5))
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |win, _, _, cx| {
                                        win.app.update(cx, |a, cx| {
                                            a.remove_face_model(kind, cx);
                                        });
                                        cx.notify();
                                    }))
                                    .child("Remove"),
                            )
                        }),
                )
        };

        div()
            .flex()
            .flex_col()
            .gap_4()
            .when(self.active_tab == SettingsTab::FaceRecognition, |d| d.child(
                self.render_group_card("Neural Face Recognition Models (ONNX Runtime)")
                    .child(
                        Self::card_body()
                            .child(
                                div()
                                    .py_1p5()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .text_size(px(11.0))
                                                    .text_color(rgb(TEXT_SECONDARY))
                                                    .child(format!(
                                                        "Detector: {}  •  Recognizer: {}",
                                                        neural_status.detector_label(),
                                                        neural_status.recognizer_label()
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(10.5))
                                                    .text_color(rgb(TEXT_MUTED))
                                                    .child(format!(
                                                        "Models folder: {} (Apache-2.0, SHA-256 verified, runs 100% offline)",
                                                        models_dir().display()
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(10.5))
                                                    .text_color(rgb(TEXT_MUTED))
                                                    .child(
                                                        "Missing models download automatically from Hugging Face after launch. Removing a model (or cancelling a download) here stops that until you download again.",
                                                    ),
                                            ),
                                    )
                                    .child(if downloading_models {
                                        div()
                                            .id("face-models-cancel")
                                            .px_2p5()
                                            .py(px(4.0))
                                            .rounded_sm()
                                            .bg(rgb(0x4a2026))
                                            .text_size(px(11.0))
                                            .text_color(rgb(0xfca5a5))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|win, _, _, cx| {
                                                win.app.update(cx, |a, cx| {
                                                    a.cancel_face_model_download(cx);
                                                });
                                                cx.notify();
                                            }))
                                            .child("Cancel")
                                            .into_any_element()
                                    } else if !(neural_status.scrfd_installed
                                        && neural_status.auraface_installed)
                                    {
                                        div()
                                            .id("face-models-download-all")
                                            .px_2p5()
                                            .py(px(4.0))
                                            .rounded_sm()
                                            .bg(rgb(ACCENT_BLUE))
                                            .text_size(px(11.0))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(rgb(0xffffff))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|win, _, _, cx| {
                                                win.app.update(cx, |a, cx| {
                                                    a.download_face_models(None, cx);
                                                });
                                                cx.notify();
                                            }))
                                            .child("Download Both (~278 MB)")
                                            .into_any_element()
                                    } else {
                                        div()
                                            .text_xs()
                                            .text_color(rgb(0x86efac))
                                            .child("All Neural Models Ready ✓")
                                            .into_any_element()
                                    }),
                            )
                            .when_some(dl_progress, |body, progress| {
                                body.child(
                                    div()
                                        .py_1()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .flex_1()
                                                .h(px(4.0))
                                                .rounded_full()
                                                .bg(rgb(BG_INPUT))
                                                .overflow_hidden()
                                                .child(
                                                    div()
                                                        .h_full()
                                                        .w(gpui::relative(progress.clamp(0.0, 1.0)))
                                                        .bg(rgb(ACCENT_BLUE)),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .text_size(px(11.0))
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .child(crate::face_models::face_model_progress_label(
                                                    progress,
                                                )),
                                        ),
                                )
                            })
                            .when_some(dl_status, |body, msg| {
                                body.child(
                                    div()
                                        .px_2()
                                        .py_1()
                                        .rounded_sm()
                                        .bg(rgb(BG_INPUT))
                                        .text_size(px(11.0))
                                        .text_color(rgb(0x93c5fd))
                                        .child(msg),
                                )
                            })
                            .child(Self::hairline())
                            .child(model_row(
                                "scrfd",
                                SCRFD_10G_SPEC.display_name,
                                format!(
                                    "~{} MB • CNN face detection + 5-point eye/nose/mouth alignment landmarks",
                                    SCRFD_10G_SPEC.approx_mb
                                ),
                                neural_status.scrfd_installed,
                                FaceModelKind::Scrfd10gDetector,
                                cx,
                            ))
                            .child(Self::hairline())
                            .child(model_row(
                                "auraface",
                                AURAFACE_SPEC.display_name,
                                format!(
                                    "~{} MB • Same AuraFace-v1 ResNet-100 embedding space as upstream macOS 3.0",
                                    AURAFACE_SPEC.approx_mb
                                ),
                                neural_status.auraface_installed,
                                FaceModelKind::AuraFaceRecognizer,
                                cx,
                            )),
                    ),
            ))
            .when(self.active_tab == SettingsTab::FaceRecognition, |d| d.child(
                self.render_group_card("Face Detection & Clustering").child(
                    Self::card_body()
                        .child(
                            div()
                                .py_2()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .child(format!(
                                                    "Grouping Similarity Threshold ({:.0}%{})",
                                                    eff_thr * 100.0,
                                                    if neural_status.auraface_installed {
                                                        " ArcFace"
                                                    } else {
                                                        ""
                                                    }
                                                )),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(rgb(TEXT_MUTED))
                                                .child("Higher values split more cautiously; lower values merge more aggressively."),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .children(
                                            (if neural_status.auraface_installed {
                                                [
                                                    ("Loose 24%", 0.24f32),
                                                    ("Balanced 30%", 0.30),
                                                    ("Strict 38%", 0.38),
                                                ]
                                            } else {
                                                [
                                                    ("Loose 72%", 0.72f32),
                                                    ("Balanced 80%", 0.80),
                                                    ("Strict 88%", 0.88),
                                                ]
                                            })
                                            .into_iter()
                                            .map(|(lbl, val)| {
                                                let active = (eff_thr - val).abs() < 0.025;
                                                div()
                                                    .id(ElementId::Name(SharedString::from(format!(
                                                        "face-thr-{lbl}"
                                                    ))))
                                                    .px_2()
                                                    .py(px(3.0))
                                                    .rounded_sm()
                                                    .bg(if active { rgb(ACCENT_BLUE) } else { rgb(BG_CARD) })
                                                    .text_size(px(10.5))
                                                    .text_color(if active { rgb(0xffffff) } else { rgb(TEXT_SECONDARY) })
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |win, _, _, cx| {
                                                        win.app.update(cx, |a, cx| {
                                                            a.face_similarity_threshold = val;
                                                            a.save_workspace_settings();
                                                            cx.notify();
                                                        });
                                                    }))
                                                    .child(lbl)
                                            }),
                                        )
                                        .child(
                                            div()
                                                .id("face-recluster-now")
                                                .ml_1()
                                                .px_2p5()
                                                .py(px(3.0))
                                                .rounded_sm()
                                                .bg(rgb(ACCENT_BLUE_DIM))
                                                .border_1()
                                                .border_color(rgb(ACCENT_BLUE))
                                                .hover(|s| s.bg(rgb(0x28416e)))
                                                .text_size(px(10.5))
                                                .text_color(rgb(0xdbeafe))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|win, _, _, cx| {
                                                    let n = win.app.update(cx, |a, cx| {
                                                        a.recluster_unnamed_faces(cx)
                                                    });
                                                    win.set_banner(
                                                        true,
                                                        format!("Re-clustered unnamed faces into {n} group(s)"),
                                                    );
                                                    cx.notify();
                                                }))
                                                .child("Re-cluster Unnamed"),
                                        ),
                                ),
                        )
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "set-face-tiled",
                            "Thorough Tiled Detection (Group Shots — 4096 px)",
                            "Scan an overlapping 3×2 tile grid in addition to the full image to recover small/distant crowd faces",
                            tiled_detection,
                            |win, cx| {
                                win.app.update(cx, |a, cx| {
                                    a.face_tiled_detection = !a.face_tiled_detection;
                                    let _ = crate::swift_defaults::shared()
                                        .set_bool(crate::faces::FACE_TILED_DETECTION_KEY, a.face_tiled_detection);
                                    a.save_workspace_settings();
                                    cx.notify();
                                });
                            },
                            cx,
                        ))
                        .when(!shadowed_face_settings.is_empty(), |card| {
                            let subject = shadowed_face_settings.join(" and ");
                            let mut subject_chars = subject.chars();
                            let subject: String = subject_chars
                                .next()
                                .map(|c| c.to_uppercase().chain(subject_chars).collect())
                                .unwrap_or_default();
                            let verb = if shadowed_face_settings.len() > 1 { "are" } else { "is" };
                            card.child(
                                div()
                                    .pb_2()
                                    .text_size(px(10.5))
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(format!(
                                        "{subject} {verb} saved in this app only while iCloud preference sync is on; the SwiftUI app keeps its synced value."
                                    )),
                            )
                        })
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "set-auto-match-kp",
                            "Auto-Match Known People After Scanning",
                            "Automatically recognize and name faces that match your global Known People library",
                            auto_match,
                            |win, cx| {
                                win.app.update(cx, |a, cx| {
                                    a.auto_match_known_people = !a.auto_match_known_people;
                                    a.save_workspace_settings();
                                    cx.notify();
                                });
                            },
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "set-show-face-boxes",
                            "Show Face Bounding Boxes in Loupe",
                            "Overlay detected face rectangles and person labels when previewing full-screen",
                            show_boxes,
                            |win, cx| {
                                win.app.update(cx, |a, cx| {
                                    a.show_face_boxes = !a.show_face_boxes;
                                    a.save_workspace_settings();
                                    cx.notify();
                                });
                            },
                            cx,
                        )),
                ),
            ))
            // Global Known People Library
            .when(self.active_tab == SettingsTab::KnownPeople, |d| d.child(
                self.render_group_card("Global Known People Library").child(
                    Self::card_body()
                        .gap_2p5()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(div().w(px(240.0)).child(self.render_input(
                                    SettingsInputId::KnownPeopleSearch,
                                    &self.known_search_buf,
                                    "Search known people…",
                                    false,
                                    cx,
                                )))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .id("kp-save-all-folder")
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
                                                .on_click(cx.listener(|win, _, _, cx| {
                                                    let saved = win.app.update(cx, |a, cx| {
                                                        a.save_all_named_clusters_to_known_people(cx)
                                                    });
                                                    win.set_banner(
                                                        true,
                                                        format!("Saved {saved} named person(s) into Known People library"),
                                                    );
                                                    cx.notify();
                                                }))
                                                .child(format!("Save {named_in_folder} Folder Named")),
                                        )
                                        .child(
                                            div()
                                                .id("kp-match-folder-now")
                                                .px_2p5()
                                                .py_1()
                                                .rounded_md()
                                                .bg(rgb(ACCENT_BLUE))
                                                .hover(|s| s.bg(rgb(0x2563eb)))
                                                .text_xs()
                                                .text_color(rgb(0xffffff))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|win, _, _, cx| {
                                                    let matched = win.app.update(cx, |a, cx| {
                                                        a.match_folder_against_known_people(cx)
                                                    });
                                                    win.set_banner(
                                                        true,
                                                        format!("Auto-matched {matched} face group(s) in current folder"),
                                                    );
                                                    cx.notify();
                                                }))
                                                .child("Match Folder Now"),
                                        ),
                                ),
                        )
                        .child(if filtered_people.is_empty() {
                            div()
                                .py_6()
                                .flex()
                                .justify_center()
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
                                .child("No saved Known People yet. Name face groups in any shoot and click 'Save Folder Named' or bookmark a group in Face Groups View.")
                                .into_any_element()
                        } else {
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .children(filtered_people.into_iter().map(|person| {
                                    let pid = person.id;
                                    let is_renaming = self.active_input
                                        == Some(SettingsInputId::RenameKnownPerson(pid));
                                    let name_seed = person.name.clone();
                                    div()
                                        .px_2p5()
                                        .py_1p5()
                                        .rounded_md()
                                        .bg(rgb(BG_CARD))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(if is_renaming {
                                            div().w(px(260.0)).child(self.render_input(
                                                SettingsInputId::RenameKnownPerson(pid),
                                                &self.known_rename_buf,
                                                "Person name (Enter)",
                                                false,
                                                cx,
                                            ))
                                        } else {
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .child(person.name.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .px_1p5()
                                                        .py(px(1.0))
                                                        .rounded_full()
                                                        .bg(rgb(BG_GROUP))
                                                        .text_size(px(10.0))
                                                        .text_color(rgb(TEXT_MUTED))
                                                        .child(format!(
                                                            "{} sample(s)",
                                                            person.sample_count()
                                                        )),
                                                )
                                        })
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_1p5()
                                                .child(
                                                    div()
                                                        .id(ElementId::Name(SharedString::from(
                                                            format!("kp-ren-{pid}"),
                                                        )))
                                                        .px_2()
                                                        .py(px(2.0))
                                                        .rounded_sm()
                                                        .bg(rgb(BG_GROUP))
                                                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                        .text_size(px(10.5))
                                                        .text_color(rgb(0x93c5fd))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(move |win, _, _, cx| {
                                                            win.known_rename_buf.set_value(name_seed.clone());
                                                            win.active_input = Some(
                                                                SettingsInputId::RenameKnownPerson(pid),
                                                            );
                                                            cx.notify();
                                                        }))
                                                        .child("Rename"),
                                                )
                                                .child(
                                                    div()
                                                        .id(ElementId::Name(SharedString::from(
                                                            format!("kp-del-{pid}"),
                                                        )))
                                                        .px_1p5()
                                                        .py(px(2.0))
                                                        .rounded_sm()
                                                        .text_xs()
                                                        .text_color(rgb(TEXT_MUTED))
                                                        .hover(|s| s.text_color(rgb(ACCENT_RED)))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(move |win, _, _, cx| {
                                                            win.app.update(cx, |a, cx| {
                                                                a.known_people.delete_person(pid);
                                                                a.save_known_people_logged();
                                                                cx.notify();
                                                            });
                                                        }))
                                                        .child("×"),
                                                ),
                                        )
                                }))
                                .into_any_element()
                        }),
                ),
            ))
    }

    // -----------------------------------------------------------------------
    // Tab 6: Structured Metadata Import (CSV/TSV/JSON) + PM Code Replacements + Backup

}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approved_picker_restores_swiftui_mode_and_texts() {
        use ApprovedKeywordsMode::*;
        assert_eq!(approved_picker_mode(Strict, Some("suggest")), Strict);
        assert_eq!(approved_picker_mode(Off, Some("suggest")), Suggest);
        assert_eq!(approved_picker_mode(Off, Some("strict")), Strict);
        assert_eq!(approved_picker_mode(Off, None), Warn);
        assert_eq!(approved_picker_mode(Off, Some("bogus")), Warn);
        assert_eq!(
            approved_picker_modes()
                .map(approved_mode_title)
                .collect::<Vec<_>>(),
            ["Suggest only", "Warn", "Strict — reject"]
        );
        assert!(approved_mode_description(Warn).starts_with("Show suggestions and visually flag"));
    }
}
