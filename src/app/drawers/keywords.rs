use super::super::*;

impl PhotoApp {
    pub(super) fn render_drawer_keywords(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
                let active_tags: HashSet<String> = self
                    .form
                    .keywords
                    .iter()
                    .map(|k| k.to_ascii_lowercase())
                    .collect();
                let active_subject_codes: HashSet<String> = self
                    .primary_index
                    .and_then(|i| self.photos.get(i))
                    .and_then(|e| self.metadata_map.get(&e.path))
                    .map(|m| m.subject_code.iter().cloned().collect())
                    .unwrap_or_default();
                let sel_count = self
                    .selected_indices
                    .len()
                    .max(usize::from(self.primary_index.is_some()));
                let q = self.keyword_filter_buf.value.trim().to_ascii_lowercase();

                div()
                    .id("drawer-keywords")
                    .w(px(356.0))
                    .h_full()
                    .flex_shrink_0()
                    .bg(rgb(BG_SURFACE))
                    .border_l_1()
                    .border_color(rgb(ACCENT_BLUE))
                    .overflow_y_scroll()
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
                                    .child("Keywords & IPTC Topics"),
                            )
                            .child(
                                div()
                                    .id("btn-close-kw")
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.active_drawer = ActiveDrawer::None;
                                        cx.notify();
                                    }))
                                    .child("Close ✕"),
                            ),
                    )
                    // Tab switch: My Keywords vs Official IPTC Media Topics (17 NewsCodes)
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .child(
                                div()
                                    .id("kw-tab-mine")
                                    .flex_1()
                                    .py_1()
                                    .rounded_sm()
                                    .text_xs()
                                    .flex()
                                    .justify_center()
                                    .cursor_pointer()
                                    .bg(if !self.keywords_show_media_topics {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .text_color(rgb(0xffffff))
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.keywords_show_media_topics = false;
                                        cx.notify();
                                    }))
                                    .child("My Keywords"),
                            )
                            .child(
                                div()
                                    .id("kw-tab-iptc")
                                    .flex_1()
                                    .py_1()
                                    .rounded_sm()
                                    .text_xs()
                                    .flex()
                                    .justify_center()
                                    .cursor_pointer()
                                    .bg(if self.keywords_show_media_topics {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .text_color(rgb(0xffffff))
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.keywords_show_media_topics = true;
                                        cx.notify();
                                    }))
                                    .child("IPTC Media Topics (17)"),
                            ),
                    )
                    // Live keyword / topic filter
                    .child(self.render_text_box(
                        InputFieldId::KeywordFilter,
                        &self.keyword_filter_buf,
                        "Filter tags or IPTC topics...",
                        false,
                        cx,
                    ))
                    .when(!self.keywords_show_media_topics, |col| {
                        let enabled_lists: Vec<(usize, &StructuredKeywordList)> = self
                            .structured_keyword_lists
                            .iter()
                            .enumerate()
                            .filter(|(_, l)| l.enabled)
                            .collect();
                        let active_list_pos = if enabled_lists.is_empty() {
                            0
                        } else {
                            self.active_keyword_list_idx.min(enabled_lists.len() - 1)
                        };
                        let active_entries: Vec<FlattenedKeywordEntry> = enabled_lists
                            .get(active_list_pos)
                            .map(|(_, list)| {
                                list.flatten()
                                    .into_iter()
                                    .filter(|e| {
                                        q.is_empty()
                                            || e.name.to_ascii_lowercase().contains(&q)
                                            || e.synonyms
                                                .iter()
                                                .any(|s| s.to_ascii_lowercase().contains(&q))
                                            || e.path
                                                .iter()
                                                .any(|p| p.to_ascii_lowercase().contains(&q))
                                    })
                                    .take(240)
                                    .collect()
                            })
                            .unwrap_or_default();

                        col.child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_1()
                                .text_xs()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .child(
                                            div()
                                                .id("btn-toggle-parent-kw")
                                                .px_1p5()
                                                .py(px(1.5))
                                                .rounded_sm()
                                                .cursor_pointer()
                                                .bg(if self.include_parent_keyword {
                                                    rgb(0x23385c)
                                                } else {
                                                    rgb(BG_CARD)
                                                })
                                                .border_1()
                                                .border_color(if self.include_parent_keyword {
                                                    rgb(ACCENT_BLUE)
                                                } else {
                                                    rgb(BORDER_SUBTLE)
                                                })
                                                .text_size(px(10.5))
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .on_click(cx.listener(|app, _, _, cx| {
                                                    app.include_parent_keyword =
                                                        !app.include_parent_keyword;
                                                    app.save_workspace_settings();
                                                    cx.notify();
                                                }))
                                                .child(if self.include_parent_keyword {
                                                    "Parents: ON"
                                                } else {
                                                    "Parents: OFF"
                                                }),
                                        )
                                        .child(
                                            div()
                                                .id("btn-toggle-syn-kw")
                                                .px_1p5()
                                                .py(px(1.5))
                                                .rounded_sm()
                                                .cursor_pointer()
                                                .bg(if self.include_keyword_synonyms {
                                                    rgb(0x23385c)
                                                } else {
                                                    rgb(BG_CARD)
                                                })
                                                .border_1()
                                                .border_color(if self.include_keyword_synonyms {
                                                    rgb(ACCENT_BLUE)
                                                } else {
                                                    rgb(BORDER_SUBTLE)
                                                })
                                                .text_size(px(10.5))
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .on_click(cx.listener(|app, _, _, cx| {
                                                    app.include_keyword_synonyms =
                                                        !app.include_keyword_synonyms;
                                                    app.save_workspace_settings();
                                                    cx.notify();
                                                }))
                                                .child(if self.include_keyword_synonyms {
                                                    "Synonyms: ON"
                                                } else {
                                                    "Synonyms: OFF"
                                                }),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("btn-manage-kw-lists")
                                        .px_2()
                                        .py(px(1.5))
                                        .rounded_sm()
                                        .bg(rgb(BG_CARD))
                                        .border_1()
                                        .border_color(rgb(BORDER_SUBTLE))
                                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                        .text_size(px(10.5))
                                        .text_color(rgb(0x93c5fd))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|app, _, _, cx| {
                                            app.open_settings_window(SettingsTab::Keywords, cx);
                                        }))
                                        .child("Import / Manage…"),
                                ),
                        )
                        // Active structured keyword list switcher
                        .when(enabled_lists.len() > 1, |c| {
                            c.child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_1()
                                    .children(enabled_lists.iter().enumerate().map(
                                        |(pos, (_, list))| {
                                            let active = pos == active_list_pos;
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "kw-list-pill-{pos}"
                                                ))))
                                                .px_2()
                                                .py(px(2.0))
                                                .rounded_full()
                                                .bg(if active {
                                                    rgb(ACCENT_BLUE)
                                                } else {
                                                    rgb(BG_CARD)
                                                })
                                                .text_size(px(10.5))
                                                .text_color(if active {
                                                    rgb(0xffffff)
                                                } else {
                                                    rgb(TEXT_SECONDARY)
                                                })
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |app, _, _, cx| {
                                                    app.active_keyword_list_idx = pos;
                                                    cx.notify();
                                                }))
                                                .child(list.name.clone())
                                        },
                                    )),
                            )
                        })
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(rgb(TEXT_MUTED))
                                .child(format!(
                                    "Click any keyword to toggle on {sel_count} photo(s)"
                                )),
                        )
                        // Hierarchical Structured Keywords List
                        .children(active_entries.into_iter().enumerate().map(|(ei, entry)| {
                            let indent = (entry.depth as f32) * 14.0;
                            let has_tag =
                                !entry.non_exportable
                                    && active_tags.contains(&entry.name.to_ascii_lowercase());
                            let non_exp = entry.non_exportable;
                            let entry_click = entry.clone();
                            div()
                                .id(ElementId::Name(SharedString::from(format!("skw-node-{ei}"))))
                                .pl(px(8.0 + indent))
                                .pr_2()
                                .py(px(3.5))
                                .rounded_sm()
                                .bg(if has_tag {
                                    rgb(0x1f3b2c)
                                } else if non_exp {
                                    rgb(BG_SURFACE)
                                } else {
                                    rgb(BG_CARD)
                                })
                                .border_1()
                                .border_color(if has_tag {
                                    rgb(ACCENT_GREEN)
                                } else if non_exp {
                                    rgb(BG_SURFACE)
                                } else {
                                    rgb(BORDER_SUBTLE)
                                })
                                .when(!non_exp, |d| {
                                    d.cursor_pointer()
                                        .hover(|s| {
                                            s.bg(if has_tag {
                                                rgb(0x264937)
                                            } else {
                                                rgb(BG_CARD_HOVER)
                                            })
                                        })
                                        .on_click(cx.listener(move |app, _, _, cx| {
                                            app.apply_structured_entry_to_selection(
                                                &entry_click,
                                                cx,
                                            );
                                        }))
                                })
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_1p5()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .overflow_hidden()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(if non_exp {
                                                    gpui::FontWeight::SEMIBOLD
                                                } else {
                                                    gpui::FontWeight::NORMAL
                                                })
                                                .text_color(if has_tag {
                                                    rgb(0x86efac)
                                                } else if non_exp {
                                                    rgb(TEXT_SECONDARY)
                                                } else {
                                                    rgb(TEXT_PRIMARY)
                                                })
                                                .child(if has_tag {
                                                    format!("✓ {}", entry.name)
                                                } else if non_exp {
                                                    format!("[{}]", entry.name)
                                                } else {
                                                    entry.name.clone()
                                                }),
                                        )
                                        .when(!entry.synonyms.is_empty(), |r| {
                                            r.child(
                                                div()
                                                    .text_size(px(10.0))
                                                    .text_color(rgb(0x93c5fd))
                                                    .child(format!(
                                                        "{{{}}}",
                                                        entry.synonyms.join(", ")
                                                    )),
                                            )
                                        }),
                                )
                        }))
                    })
                    .when(self.keywords_show_media_topics, |col| {
                        col.child(
                            div()
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
                                .child(format!(
                                    "Offline IPTC NewsCodes Media Topics — toggles IPTC SubjectCode + keyword on {sel_count} photo(s)"
                                )),
                        )
                        .children(IPTC_MEDIA_TOPICS.iter().enumerate().filter_map(|(gi, grp)| {
                            let grp_match = q.is_empty()
                                || grp.name.to_ascii_lowercase().contains(&q)
                                || grp.code.contains(&q);
                            let matching_topics: Vec<(usize, &'static str, &'static str)> = grp
                                .topics
                                .iter()
                                .enumerate()
                                .filter(|(_, (code, lbl))| {
                                    grp_match
                                        || lbl.to_ascii_lowercase().contains(&q)
                                        || code.contains(&q)
                                })
                                .map(|(ti, &(c, l))| (ti, c, l))
                                .collect();
                            if !grp_match && matching_topics.is_empty() {
                                return None;
                            }
                            let gcode = grp.code;
                            let gname = grp.name;
                            let g_active = active_subject_codes.contains(gcode);
                            Some(
                                div()
                                    .p_2()
                                    .rounded_md()
                                    .bg(rgb(BG_CARD))
                                    .border_1()
                                    .border_color(if g_active {
                                        rgb(ACCENT_GREEN)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .flex()
                                    .flex_col()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "iptc-grp-{gi}"
                                            ))))
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                app.toggle_media_topic_for_selection(
                                                    gcode, gname, cx,
                                                );
                                            }))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(if g_active {
                                                        rgb(0x86efac)
                                                    } else {
                                                        rgb(TEXT_PRIMARY)
                                                    })
                                                    .child(if g_active {
                                                        format!("✓ {}", grp.name)
                                                    } else {
                                                        grp.name.to_string()
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(10.0))
                                                    .text_color(rgb(TEXT_MUTED))
                                                    .child(grp.code),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .gap_1()
                                            .children(matching_topics.into_iter().map(
                                                |(ti, code, lbl)| {
                                                    let active = active_subject_codes.contains(code)
                                                        || active_tags
                                                            .contains(&lbl.to_ascii_lowercase());
                                                    div()
                                                        .id(ElementId::Name(SharedString::from(
                                                            format!("iptc-top-{gi}-{ti}"),
                                                        )))
                                                        .px_2()
                                                        .py(px(2.0))
                                                        .rounded_sm()
                                                        .text_xs()
                                                        .cursor_pointer()
                                                        .bg(if active {
                                                            rgb(0x1f3b2c)
                                                        } else {
                                                            rgb(BG_SURFACE)
                                                        })
                                                        .border_1()
                                                        .border_color(if active {
                                                            rgb(ACCENT_GREEN)
                                                        } else {
                                                            rgb(BORDER_SUBTLE)
                                                        })
                                                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                        .text_color(if active {
                                                            rgb(0x86efac)
                                                        } else {
                                                            rgb(TEXT_PRIMARY)
                                                        })
                                                        .on_click(cx.listener(
                                                            move |app, _, _, cx| {
                                                                app.toggle_media_topic_for_selection(
                                                                    code, lbl, cx,
                                                                );
                                                            },
                                                        ))
                                                        .child(if active {
                                                            format!("✓ {lbl}")
                                                        } else {
                                                            lbl.to_string()
                                                        })
                                                },
                                            )),
                                    ),
                            )
                        }))
                    })
                    .into_any_element()
    }
}
