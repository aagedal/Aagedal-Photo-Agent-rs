use super::*;

impl SettingsWindow {
    // Tab 1: General
    // -----------------------------------------------------------------------

    pub(super) fn render_general_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let app_ref = self.app.read(cx);
        let thumb_fill = app_ref.thumb_fill;
        let show_filename = app_ref.show_filename;
        let show_format_badge = app_ref.show_format_badge;
        let pair_raw_jpeg = app_ref.pair_raw_jpeg;
        let auto_advance = app_ref.auto_advance;
        let auto_save_metadata = app_ref.auto_save_metadata;
        let show_sidebar = app_ref.show_sidebar;
        let show_inspector = app_ref.show_inspector;
        let show_face_bar = app_ref.show_face_bar;
        let reopen_last = app_ref.reopen_last_folder;
        let sort_field = app_ref.sort_field;
        let sort_asc = app_ref.sort_ascending;
        let config_dir_str = app_config_dir().to_string_lossy().to_string();

        div()
            .flex()
            .flex_col()
            .gap_4()
            // Browser & Thumbnails
            .child(
                self.render_group_card("Browser Grid & Thumbnails").child(
                    Self::card_body()
                        .child(self.render_toggle_row(
                            "set-thumb-fill",
                            "Crop Thumbnails to Fill Square",
                            "Fill grid cells edge-to-edge instead of preserving full aspect ratio",
                            thumb_fill,
                            |win, cx| {
                                win.app.update(cx, |a, cx| {
                                    a.thumb_fill = !a.thumb_fill;
                                    a.save_workspace_settings();
                                    cx.notify();
                                });
                            },
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "set-show-filename",
                            "Show Filenames Below Thumbnails",
                            "Display file names under each card in Browser Grid",
                            show_filename,
                            |win, cx| {
                                win.app.update(cx, |a, cx| {
                                    a.show_filename = !a.show_filename;
                                    a.save_workspace_settings();
                                    cx.notify();
                                });
                            },
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "set-show-fmt",
                            "Show Format Badge (CR3 / NEF / JPG)",
                            "Show subtle file format pill on thumbnail corners",
                            show_format_badge,
                            |win, cx| {
                                win.app.update(cx, |a, cx| {
                                    a.show_format_badge = !a.show_format_badge;
                                    a.save_workspace_settings();
                                    cx.notify();
                                });
                            },
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "set-pair-raw",
                            "Pair RAW + JPEG Files",
                            "Stack matching RAW and JPEG captures into one grid item",
                            pair_raw_jpeg,
                            |win, cx| {
                                win.app.update(cx, |a, cx| {
                                    a.pair_raw_jpeg = !a.pair_raw_jpeg;
                                    a.save_workspace_settings();
                                    cx.notify();
                                });
                            },
                            cx,
                        )),
                ),
            )
            // Culling & Workflow
            .child(
                self.render_group_card("Culling & Metadata Workflow").child(
                    Self::card_body()
                        .child(self.render_toggle_row(
                            "set-auto-adv",
                            "Auto-Advance After Rating or Labeling",
                            "Automatically move to the next photo after pressing 0–9 (Photo Mechanic style)",
                            auto_advance,
                            |win, cx| {
                                win.app.update(cx, |a, cx| {
                                    a.auto_advance = !a.auto_advance;
                                    a.save_workspace_settings();
                                    cx.notify();
                                });
                            },
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "set-auto-save",
                            "Auto-Save Metadata When Switching Photos",
                            "Persist modified IPTC/XMP fields automatically when selecting another photo",
                            auto_save_metadata,
                            |win, cx| {
                                win.app.update(cx, |a, cx| {
                                    a.auto_save_metadata = !a.auto_save_metadata;
                                    a.save_workspace_settings();
                                    cx.notify();
                                });
                            },
                            cx,
                        ))
                        .child(Self::hairline())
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
                                                .child("Default Sort Order"),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(rgb(TEXT_MUTED))
                                                .child("Controls how newly opened folders are sorted"),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .children(
                                            [
                                                SortField::Name,
                                                SortField::Date,
                                                SortField::DateAdded,
                                                SortField::Rating,
                                                SortField::Size,
                                            ]
                                            .into_iter()
                                            .map(|sf| {
                                                let active = sort_field == sf;
                                                div()
                                                    .id(ElementId::Name(SharedString::from(
                                                        format!("set-sf-{sf:?}"),
                                                    )))
                                                    .px_2()
                                                    .py(px(3.0))
                                                    .rounded_sm()
                                                    .bg(if active {
                                                        rgb(ACCENT_BLUE)
                                                    } else {
                                                        rgb(BG_CARD)
                                                    })
                                                    .hover(|s| {
                                                        s.bg(if active {
                                                            rgb(ACCENT_BLUE)
                                                        } else {
                                                            rgb(BG_CARD_HOVER)
                                                        })
                                                    })
                                                    .text_size(px(11.0))
                                                    .text_color(if active {
                                                        rgb(0xffffff)
                                                    } else {
                                                        rgb(TEXT_SECONDARY)
                                                    })
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |win, _, _, cx| {
                                                        win.app.update(cx, |a, cx| {
                                                            a.sort_field = sf;
                                                            a.save_workspace_settings();
                                                            cx.notify();
                                                        });
                                                    }))
                                                    .child(sf.label())
                                            }),
                                        )
                                        .child(
                                            div()
                                                .id("set-sort-dir")
                                                .px_2()
                                                .py(px(3.0))
                                                .rounded_sm()
                                                .bg(rgb(BG_CARD))
                                                .border_1()
                                                .border_color(rgb(BORDER_HAIRLINE))
                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                .text_size(px(11.0))
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|win, _, _, cx| {
                                                    win.app.update(cx, |a, cx| {
                                                        a.sort_ascending = !a.sort_ascending;
                                                        a.save_workspace_settings();
                                                        cx.notify();
                                                    });
                                                }))
                                                .child(if sort_asc { "↑ Asc" } else { "↓ Desc" }),
                                        ),
                                ),
                        ),
                ),
            )
            // Panels & Startup
            .child(
                self.render_group_card("Panels & Storage").child(
                    Self::card_body()
                        .child(self.render_toggle_row(
                            "set-reopen-last",
                            "Reopen Last Folder on Launch",
                            "Automatically load your most recent shoot directory when launching",
                            reopen_last,
                            |win, cx| {
                                win.app.update(cx, |a, cx| {
                                    a.reopen_last_folder = !a.reopen_last_folder;
                                    a.save_workspace_settings();
                                    cx.notify();
                                });
                            },
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "set-show-sidebar",
                            "Show Left Sidebar",
                            "Favorites, mounted volumes, activity monitor, and live scopes",
                            show_sidebar,
                            |win, cx| {
                                win.app.update(cx, |a, cx| {
                                    a.show_sidebar = !a.show_sidebar;
                                    a.save_workspace_settings();
                                    cx.notify();
                                });
                            },
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "set-show-inspector",
                            "Show Right Inspector",
                            "IPTC/XMP Metadata Inspector in Browser/Loupe and Develop sliders in Edit",
                            show_inspector,
                            |win, cx| {
                                win.app.update(cx, |a, cx| {
                                    a.show_inspector = !a.show_inspector;
                                    a.save_workspace_settings();
                                    cx.notify();
                                });
                            },
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "set-show-face-bar",
                            "Show Face Strip Above Browser Grid",
                            "Quick horizontal face group bar with inline naming and filtering",
                            show_face_bar,
                            |win, cx| {
                                win.app.update(cx, |a, cx| {
                                    a.show_face_bar = !a.show_face_bar;
                                    a.save_workspace_settings();
                                    cx.notify();
                                });
                            },
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(
                            div()
                                .py_2()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_3()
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
                                                .child("Configuration & Library Folder"),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(rgb(TEXT_MUTED))
                                                .overflow_hidden()
                                                .whitespace_nowrap()
                                                .child(config_dir_str),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("set-open-cfg")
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
                                            let dir = app_config_dir();
                                            let _ = std::fs::create_dir_all(&dir);
                                            #[cfg(target_os = "macos")]
                                            let _ = std::process::Command::new("open").arg(&dir).spawn();
                                            #[cfg(target_os = "linux")]
                                            let _ = std::process::Command::new("xdg-open").arg(&dir).spawn();
                                            win.set_banner(true, "Opened configuration directory");
                                            cx.notify();
                                        }))
                                        .child("Reveal Folder"),
                                ),
                        ),
                ),
            )
    }

    // -----------------------------------------------------------------------
    // Tab 2: Metadata Defaults & Custom Variables
    // -----------------------------------------------------------------------

    pub(super) fn render_metadata_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let app_ref = self.app.read(cx);
        let default_dst = app_ref.default_digital_source_type;
        let sel_count = app_ref.selected_indices.len();
        let show_ed_extra = app_ref.show_inspector_editorial_extra;
        let show_contact = app_ref.show_inspector_contact;
        let show_loc_created = app_ref.show_inspector_loc_created;
        let show_loc_shown = app_ref.show_inspector_loc_shown;
        let custom_vars: Vec<(String, String)> = app_ref
            .custom_vars
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();

        let labeled_row = |label: &'static str, input: gpui::AnyElement| {
            div()
                .flex()
                .items_center()
                .gap_3()
                .py_1p5()
                .child(
                    div()
                        .w(px(148.0))
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(label),
                )
                .child(div().flex_1().child(input))
        };

        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                self.render_group_card("Visible Metadata Inspector Groups")
                    .child(
                        Self::card_body().child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap_2()
                                .py_1()
                                .children([
                                    ("vis-ed-extra", "Editorial & Wire Details", show_ed_extra, 0u8),
                                    ("vis-contact", "Creator Contact Info", show_contact, 1u8),
                                    ("vis-loc-created", "Location Created", show_loc_created, 2u8),
                                    ("vis-loc-shown", "Location Shown", show_loc_shown, 3u8),
                                ].into_iter().map(|(id, label, on, which)| {
                                    div()
                                        .id(id)
                                        .px_2p5()
                                        .py_1()
                                        .rounded_md()
                                        .bg(if on { rgb(ACCENT_BLUE_DIM) } else { rgb(BG_CARD) })
                                        .border_1()
                                        .border_color(if on {
                                            rgb(ACCENT_BLUE)
                                        } else {
                                            rgb(BORDER_HAIRLINE)
                                        })
                                        .text_xs()
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.app.update(cx, |a, cx| {
                                                match which {
                                                    0 => a.show_inspector_editorial_extra = !a.show_inspector_editorial_extra,
                                                    1 => a.show_inspector_contact = !a.show_inspector_contact,
                                                    2 => a.show_inspector_loc_created = !a.show_inspector_loc_created,
                                                    _ => a.show_inspector_loc_shown = !a.show_inspector_loc_shown,
                                                }
                                                a.save_workspace_settings();
                                                cx.notify();
                                            });
                                            cx.notify();
                                        }))
                                        .child(if on {
                                            format!("✓ {label}")
                                        } else {
                                            label.to_string()
                                        })
                                })),
                        ),
                    ),
            )
            .child(
                self.render_group_card("Default Editorial Stamp").child(
                    Self::card_body()
                        .child(labeled_row(
                            "Default Creator",
                            self.render_input(
                                SettingsInputId::DefaultCreator,
                                &self.default_creator_buf,
                                "e.g. Truls Aagedal",
                                false,
                                cx,
                            )
                            .into_any_element(),
                        ))
                        .child(Self::hairline())
                        .child(labeled_row(
                            "Default Copyright",
                            self.render_input(
                                SettingsInputId::DefaultCopyright,
                                &self.default_copyright_buf,
                                "e.g. © {year} {creator} / {agency}",
                                false,
                                cx,
                            )
                            .into_any_element(),
                        ))
                        .child(Self::hairline())
                        .child(labeled_row(
                            "Credit Line",
                            self.render_input(
                                SettingsInputId::DefaultCredit,
                                &self.default_credit_buf,
                                "e.g. Editorial Desk / Agency",
                                false,
                                cx,
                            )
                            .into_any_element(),
                        ))
                        .child(Self::hairline())
                        .child(labeled_row(
                            "Source",
                            self.render_input(
                                SettingsInputId::DefaultSource,
                                &self.default_source_buf,
                                "e.g. Staff Photographer",
                                false,
                                cx,
                            )
                            .into_any_element(),
                        ))
                        .child(Self::hairline())
                        .child(labeled_row(
                            "Rights Usage Terms",
                            self.render_input(
                                SettingsInputId::DefaultRights,
                                &self.default_rights_buf,
                                "e.g. Editorial use only",
                                false,
                                cx,
                            )
                            .into_any_element(),
                        ))
                        .child(Self::hairline())
                        .child(labeled_row(
                            "Caption Writer",
                            self.render_input(
                                SettingsInputId::DefaultCaptionWriter,
                                &self.default_caption_writer_buf,
                                "Initials or full name",
                                false,
                                cx,
                            )
                            .into_any_element(),
                        ))
                        .child(Self::hairline())
                        .child(
                            div()
                                .py_2()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .child(
                                    div()
                                        .w(px(148.0))
                                        .flex_shrink_0()
                                        .text_xs()
                                        .text_color(rgb(TEXT_SECONDARY))
                                        .child("Digital Source Type"),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .flex()
                                        .flex_wrap()
                                        .gap_1()
                                        .children(DigitalSourceType::ALL.into_iter().map(|dst| {
                                            let active = default_dst == dst;
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "set-def-dst-{dst:?}"
                                                ))))
                                                .px_2()
                                                .py(px(3.0))
                                                .rounded_sm()
                                                .bg(if active {
                                                    rgb(ACCENT_BLUE)
                                                } else {
                                                    rgb(BG_CARD)
                                                })
                                                .hover(|s| {
                                                    s.bg(if active {
                                                        rgb(ACCENT_BLUE)
                                                    } else {
                                                        rgb(BG_CARD_HOVER)
                                                    })
                                                })
                                                .text_size(px(10.5))
                                                .text_color(if active {
                                                    rgb(0xffffff)
                                                } else {
                                                    rgb(TEXT_SECONDARY)
                                                })
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |win, _, _, cx| {
                                                    win.app.update(cx, |a, cx| {
                                                        a.default_digital_source_type = dst;
                                                        a.save_workspace_settings();
                                                        cx.notify();
                                                    });
                                                }))
                                                .child(dst.label())
                                        })),
                                ),
                        )
                        .child(Self::hairline())
                        .child(
                            div()
                                .pt_2()
                                .pb_1()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(rgb(TEXT_MUTED))
                                        .child("Stamp fills blank creator/rights fields on selected photos without erasing captions."),
                                )
                                .child(
                                    div()
                                        .id("btn-stamp-defaults")
                                        .px_3()
                                        .py_1p5()
                                        .rounded_md()
                                        .bg(rgb(ACCENT_BLUE))
                                        .hover(|s| s.bg(rgb(0x2563eb)))
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(rgb(0xffffff))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|win, _, _, cx| {
                                            let n = win.app.update(cx, |a, cx| {
                                                a.stamp_metadata_defaults_to_selection(cx)
                                            });
                                            win.set_banner(
                                                true,
                                                format!("Stamped default IPTC fields onto {n} photo(s)"),
                                            );
                                            cx.notify();
                                        }))
                                        .child(format!("Stamp onto {sel_count} Selected")),
                                ),
                        ),
                ),
            )
            // Custom Variables
            .child(
                self.render_group_card("Custom {Variables}").child(
                    Self::card_body()
                        .gap_2()
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(rgb(TEXT_MUTED))
                                .child("Use {key} or {key|fallback} in templates, captions, rename recipes, and export filenames."),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(div().w(px(160.0)).child(self.render_input(
                                    SettingsInputId::NewVarKey,
                                    &self.new_var_key_buf,
                                    "variable key (e.g. agency)",
                                    false,
                                    cx,
                                )))
                                .child(div().flex_1().child(self.render_input(
                                    SettingsInputId::NewVarValue,
                                    &self.new_var_val_buf,
                                    "replacement value (Enter to save)",
                                    false,
                                    cx,
                                )))
                                .child(
                                    div()
                                        .id("set-add-var")
                                        .px_3()
                                        .py_1p5()
                                        .rounded_md()
                                        .bg(rgb(ACCENT_BLUE))
                                        .hover(|s| s.bg(rgb(0x2563eb)))
                                        .text_xs()
                                        .text_color(rgb(0xffffff))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|win, _, _, cx| {
                                            win.handle_submit(SettingsInputId::NewVarValue, cx);
                                            cx.notify();
                                        }))
                                        .child("+ Add"),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .children(custom_vars.into_iter().map(|(k, v)| {
                                    let k_rm = k.clone();
                                    div()
                                        .px_2p5()
                                        .py_1p5()
                                        .rounded_md()
                                        .bg(rgb(BG_CARD))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_3()
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .px_1p5()
                                                        .py(px(1.0))
                                                        .rounded_sm()
                                                        .bg(rgb(ACCENT_BLUE_DIM))
                                                        .text_xs()
                                                        .text_color(rgb(0x93c5fd))
                                                        .child(format!("{{{k}}}")),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .child(v),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "set-rm-var-{k}"
                                                ))))
                                                .px_1p5()
                                                .text_xs()
                                                .text_color(rgb(TEXT_MUTED))
                                                .hover(|s| s.text_color(rgb(ACCENT_RED)))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |win, _, _, cx| {
                                                    win.app.update(cx, |a, cx| {
                                                        a.custom_vars.remove(&k_rm);
                                                        save_custom_variables(&a.custom_vars);
                                                        cx.notify();
                                                    });
                                                }))
                                                .child("×"),
                                        )
                                })),
                        ),
                ),
            )
    }


}
