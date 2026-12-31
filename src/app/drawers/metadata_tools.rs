use super::super::*;

impl PhotoApp {
    pub(super) fn render_drawer_metadata_tools(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
                let target_indices = self.metadata_tools_target_indices();
                let target_count = target_indices.len();
                let sel_count = self
                    .selected_indices
                    .len()
                    .max(usize::from(self.primary_index.is_some()));
                let vis_count = self.visible_indices().len();

                // Cached Find & Replace preview (updated in PhotoApp::render only when inputs change)
                let fr_preview_res = &self.meta_tools_preview_cached;

                // Live Date / Time Shift preview
                let shift_offset = self.current_date_shift_offset();
                let shift_previews: Vec<(String, String, String)> = if self.meta_tools_tab == 1 {
                    let empty_meta = PhotoMetadata::default();
                    let empty_tech = TechnicalMeta::default();
                    target_indices
                        .iter()
                        .take(5)
                        .filter_map(|&idx| self.photos.get(idx))
                        .filter_map(|e| {
                            let m = self.metadata_map.get(&e.path).unwrap_or(&empty_meta);
                            let t = self.technical_map.get(&e.path).unwrap_or(&empty_tech);
                            let before = effective_timestamp(m, t)?;
                            let after = if shift_offset.is_zero() {
                                before.to_string()
                            } else {
                                shift_timestamp_string(before, shift_offset)?
                            };
                            Some((e.file_name.clone(), before.to_string(), after))
                        })
                        .collect()
                } else {
                    Vec::new()
                };

                let field_toggle = |id: &'static str,
                                    label: &'static str,
                                    active: bool,
                                    on_toggle: fn(&mut FindReplaceFields),
                                    cx: &mut Context<Self>| {
                    div()
                        .id(id)
                        .px_2()
                        .py(px(2.0))
                        .rounded_sm()
                        .text_xs()
                        .cursor_pointer()
                        .bg(if active {
                            rgb(0x1f3254)
                        } else {
                            rgb(BG_CARD)
                        })
                        .border_1()
                        .border_color(if active {
                            rgb(ACCENT_BLUE)
                        } else {
                            rgb(BORDER_SUBTLE)
                        })
                        .text_color(if active {
                            rgb(TEXT_PRIMARY)
                        } else {
                            rgb(TEXT_MUTED)
                        })
                        .on_click(cx.listener(move |app, _, _, cx| {
                            on_toggle(&mut app.meta_find_fields);
                            cx.notify();
                        }))
                        .child(label)
                };

                let shift_preset = |id: &'static str,
                                    label: &'static str,
                                    d: i64,
                                    h: i64,
                                    m: i64,
                                    s: i64,
                                    cx: &mut Context<Self>| {
                    div()
                        .id(id)
                        .px_2()
                        .py(px(2.0))
                        .rounded_sm()
                        .bg(rgb(BG_CARD))
                        .border_1()
                        .border_color(rgb(BORDER_SUBTLE))
                        .hover(|st| st.bg(rgb(BG_CARD_HOVER)))
                        .text_xs()
                        .text_color(rgb(TEXT_PRIMARY))
                        .cursor_pointer()
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.shift_days_buf.set_value(d.to_string());
                            app.shift_hours_buf.set_value(h.to_string());
                            app.shift_minutes_buf.set_value(m.to_string());
                            app.shift_seconds_buf.set_value(s.to_string());
                            cx.notify();
                        }))
                        .child(label)
                };

                div()
                    .id("drawer-meta-tools")
                    .w(px(344.0))
                    .h_full()
                    .flex_shrink_0()
                    .bg(rgb(BG_SIDEBAR))
                    .border_l_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .overflow_y_scroll()
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_2p5()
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
                                    .child(tr!("Batch Metadata Tools")),
                            )
                            .child(
                                div()
                                    .id("btn-close-meta-tools")
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.active_drawer = ActiveDrawer::None;
                                        cx.notify();
                                    }))
                                    .child(tr!("Close")),
                            ),
                    )
                    // Tab bar: Find & Replace | Shift Date / Time
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .child(
                                div()
                                    .id("mt-tab-find")
                                    .flex_1()
                                    .py_1()
                                    .rounded_sm()
                                    .text_xs()
                                    .flex()
                                    .justify_center()
                                    .cursor_pointer()
                                    .bg(if self.meta_tools_tab == 0 {
                                        rgb(0x1f3254)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .border_1()
                                    .border_color(if self.meta_tools_tab == 0 {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.meta_tools_tab = 0;
                                        cx.notify();
                                    }))
                                    .child(tr!("Find & Replace")),
                            )
                            .child(
                                div()
                                    .id("mt-tab-time")
                                    .flex_1()
                                    .py_1()
                                    .rounded_sm()
                                    .text_xs()
                                    .flex()
                                    .justify_center()
                                    .cursor_pointer()
                                    .bg(if self.meta_tools_tab == 1 {
                                        rgb(0x1f3254)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .border_1()
                                    .border_color(if self.meta_tools_tab == 1 {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.meta_tools_tab = 1;
                                        cx.notify();
                                    }))
                                    .child(tr!("Shift Date / Time")),
                            ),
                    )
                    // Scope toggle: Selected vs All Visible
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .child(
                                div()
                                    .id("mt-scope-sel")
                                    .flex_1()
                                    .py(px(3.0))
                                    .rounded_sm()
                                    .text_xs()
                                    .flex()
                                    .justify_center()
                                    .cursor_pointer()
                                    .bg(if !self.meta_find_all_visible {
                                        rgb(0x23385c)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .border_1()
                                    .border_color(if !self.meta_find_all_visible {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.meta_find_all_visible = false;
                                        cx.notify();
                                    }))
                                    .child(tr!("Selected (%lld)", sel_count)),
                            )
                            .child(
                                div()
                                    .id("mt-scope-all")
                                    .flex_1()
                                    .py(px(3.0))
                                    .rounded_sm()
                                    .text_xs()
                                    .flex()
                                    .justify_center()
                                    .cursor_pointer()
                                    .bg(if self.meta_find_all_visible {
                                        rgb(0x23385c)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .border_1()
                                    .border_color(if self.meta_find_all_visible {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.meta_find_all_visible = true;
                                        cx.notify();
                                    }))
                                    .child(tr!("All Visible (%lld)", vis_count)),
                            ),
                    )
                    .when(self.meta_tools_tab == 0, |col| {
                        col.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child(tr!("Find")))
                                .child(self.render_text_box(
                                    InputFieldId::MetaFindText,
                                    &self.meta_find_buf,
                                    tr!("Text or regex to find..."),
                                    false,
                                    cx,
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(TEXT_SECONDARY))
                                        .child(tr!("Replace With")),
                                )
                                .child(self.render_text_box(
                                    InputFieldId::MetaReplaceText,
                                    &self.meta_replace_buf,
                                    tr!("Replacement text..."),
                                    false,
                                    cx,
                                )),
                        )
                        // Match option pills
                        .child(
                            div()
                                .flex()
                                .gap_1()
                                .child(
                                    div()
                                        .id("mt-opt-case")
                                        .flex_1()
                                        .py(px(2.0))
                                        .rounded_sm()
                                        .text_xs()
                                        .flex()
                                        .justify_center()
                                        .cursor_pointer()
                                        .bg(if self.meta_find_case_sensitive {
                                            rgb(0x1f3254)
                                        } else {
                                            rgb(BG_CARD)
                                        })
                                        .border_1()
                                        .border_color(if self.meta_find_case_sensitive {
                                            rgb(ACCENT_BLUE)
                                        } else {
                                            rgb(BORDER_SUBTLE)
                                        })
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .on_click(cx.listener(|app, _, _, cx| {
                                            app.meta_find_case_sensitive =
                                                !app.meta_find_case_sensitive;
                                            cx.notify();
                                        }))
                                        .child(tr!("Aa Case")),
                                )
                                .child(
                                    div()
                                        .id("mt-opt-word")
                                        .flex_1()
                                        .py(px(2.0))
                                        .rounded_sm()
                                        .text_xs()
                                        .flex()
                                        .justify_center()
                                        .cursor_pointer()
                                        .bg(if self.meta_find_whole_word {
                                            rgb(0x1f3254)
                                        } else {
                                            rgb(BG_CARD)
                                        })
                                        .border_1()
                                        .border_color(if self.meta_find_whole_word {
                                            rgb(ACCENT_BLUE)
                                        } else {
                                            rgb(BORDER_SUBTLE)
                                        })
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .on_click(cx.listener(|app, _, _, cx| {
                                            app.meta_find_whole_word = !app.meta_find_whole_word;
                                            cx.notify();
                                        }))
                                        .child(tr!("Whole Word")),
                                )
                                .child(
                                    div()
                                        .id("mt-opt-regex")
                                        .flex_1()
                                        .py(px(2.0))
                                        .rounded_sm()
                                        .text_xs()
                                        .flex()
                                        .justify_center()
                                        .cursor_pointer()
                                        .bg(if self.meta_find_use_regex {
                                            rgb(0x1f3254)
                                        } else {
                                            rgb(BG_CARD)
                                        })
                                        .border_1()
                                        .border_color(if self.meta_find_use_regex {
                                            rgb(ACCENT_BLUE)
                                        } else {
                                            rgb(BORDER_SUBTLE)
                                        })
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .on_click(cx.listener(|app, _, _, cx| {
                                            app.meta_find_use_regex = !app.meta_find_use_regex;
                                            cx.notify();
                                        }))
                                        .child(tr!(".* Regex")),
                                ),
                        )
                        // Target metadata fields
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .child(tr!("Fields to Search")),
                                        )
                                        .child(
                                            div()
                                                .id("mt-fields-all")
                                                .text_xs()
                                                .text_color(rgb(ACCENT_BLUE))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|app, _, _, cx| {
                                                    app.meta_find_fields = FindReplaceFields::all();
                                                    cx.notify();
                                                }))
                                                .child(tr!("All")),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .gap_1()
                                        .child(field_toggle(
                                            "mt-f-hl",
                                            tr!("Headline"),
                                            self.meta_find_fields.headline,
                                            |f| f.headline = !f.headline,
                                            cx,
                                        ))
                                        .child(field_toggle(
                                            "mt-f-ti",
                                            tr!("Title"),
                                            self.meta_find_fields.title,
                                            |f| f.title = !f.title,
                                            cx,
                                        ))
                                        .child(field_toggle(
                                            "mt-f-de",
                                            tr!("Caption"),
                                            self.meta_find_fields.description,
                                            |f| f.description = !f.description,
                                            cx,
                                        ))
                                        .child(field_toggle(
                                            "mt-f-kw",
                                            tr!("Keywords"),
                                            self.meta_find_fields.keywords,
                                            |f| f.keywords = !f.keywords,
                                            cx,
                                        ))
                                        .child(field_toggle(
                                            "mt-f-pe",
                                            tr!("People"),
                                            self.meta_find_fields.person_shown,
                                            |f| f.person_shown = !f.person_shown,
                                            cx,
                                        ))
                                        .child(field_toggle(
                                            "mt-f-ev",
                                            tr!("Event"),
                                            self.meta_find_fields.event,
                                            |f| f.event = !f.event,
                                            cx,
                                        ))
                                        .child(field_toggle(
                                            "mt-f-lo",
                                            tr!("Location"),
                                            self.meta_find_fields.location,
                                            |f| f.location = !f.location,
                                            cx,
                                        ))
                                        .child(field_toggle(
                                            "mt-f-cr",
                                            tr!("Credits"),
                                            self.meta_find_fields.credits_and_rights,
                                            |f| f.credits_and_rights = !f.credits_and_rights,
                                            cx,
                                        ))
                                        .child(field_toggle(
                                            "mt-f-in",
                                            tr!("Instructions"),
                                            self.meta_find_fields.instructions,
                                            |f| f.instructions = !f.instructions,
                                            cx,
                                        )),
                                ),
                        )
                        // Live Match Preview
                        .child(match fr_preview_res {
                            Err(err) => div()
                                .p_2()
                                .rounded_sm()
                                .bg(rgb(0x3f1d24))
                                .border_1()
                                .border_color(rgb(0xe5484d))
                                .text_xs()
                                .text_color(rgb(0xfecaca))
                                .child(err.clone())
                                .into_any_element(),
                            Ok((photos_hit, total_hits, samples)) => {
                                let photos_hit = *photos_hit;
                                let total_hits = *total_hits;
                                div()
                                .flex()
                                .flex_col()
                                .gap_1p5()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(if total_hits > 0 {
                                            rgb(0x86efac)
                                        } else {
                                            rgb(TEXT_MUTED)
                                        })
                                        .child(if self.meta_find_buf.value.is_empty() {
                                            tr!("Ready to search across %lld photo(s)", target_count)
                                        } else if total_hits > 0 {
                                            tr!("%lld match(es) in %lld of %lld photo(s)", total_hits, photos_hit, target_count)
                                        } else {
                                            tr!("No matches across %lld photo(s)", target_count)
                                        }),
                                )
                                .children(samples.iter().map(|s| {
                                    div()
                                        .p_1p5()
                                        .rounded_sm()
                                        .bg(rgb(BG_SURFACE))
                                        .border_1()
                                        .border_color(rgb(BORDER_SUBTLE))
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.0))
                                        .text_xs()
                                        .child(
                                            div()
                                                .text_color(rgb(TEXT_MUTED))
                                                .child(format!(
                                                    "{} · {} ({}×)",
                                                    s.file_name, s.field_label, s.replacements
                                                )),
                                        )
                                        .child(
                                            div()
                                                .text_color(rgb(0xfca5a5))
                                                .child(format!("− {}", s.before)),
                                        )
                                        .child(
                                            div()
                                                .text_color(rgb(0x86efac))
                                                .child(format!("+ {}", s.after)),
                                        )
                                }))
                                .child(
                                    div()
                                        .id("btn-exec-find-replace")
                                        .mt_1()
                                        .py_2()
                                        .rounded_sm()
                                        .bg(if total_hits > 0 {
                                            rgb(ACCENT_BLUE)
                                        } else {
                                            rgb(BG_CARD)
                                        })
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(if total_hits > 0 {
                                            rgb(0xffffff)
                                        } else {
                                            rgb(TEXT_MUTED)
                                        })
                                        .flex()
                                        .justify_center()
                                        .cursor_pointer()
                                        .on_click(cx.listener(|app, _, _, cx| {
                                            app.execute_batch_find_replace(cx);
                                        }))
                                        .child(if total_hits > 0 {
                                            tr!("Replace %lld Match(es) & Save XMP", total_hits)
                                        } else {
                                            tr!("Replace Matches").to_string()
                                        }),
                                )
                                .into_any_element()
                            }
                        })
                    })
                    .when(self.meta_tools_tab == 1, |col| {
                        col.child(
                            div()
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
                                .child(tr!("Sync camera body clocks or adjust timezones across selected photos. Writes updated Date Created to IPTC + XMP.")),
                        )
                        .child(
                            div()
                                .flex()
                                .gap_1()
                                .child(
                                    div()
                                        .flex_1()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.0))
                                        .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child(tr!("Days")))
                                        .child(self.render_text_box(
                                            InputFieldId::ShiftDays,
                                            &self.shift_days_buf,
                                            "0",
                                            false,
                                            cx,
                                        )),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.0))
                                        .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child(tr!("Hours")))
                                        .child(self.render_text_box(
                                            InputFieldId::ShiftHours,
                                            &self.shift_hours_buf,
                                            "0",
                                            false,
                                            cx,
                                        )),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.0))
                                        .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child(tr!("Min")))
                                        .child(self.render_text_box(
                                            InputFieldId::ShiftMinutes,
                                            &self.shift_minutes_buf,
                                            "0",
                                            false,
                                            cx,
                                        )),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.0))
                                        .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child(tr!("Sec")))
                                        .child(self.render_text_box(
                                            InputFieldId::ShiftSeconds,
                                            &self.shift_seconds_buf,
                                            "0",
                                            false,
                                            cx,
                                        )),
                                ),
                        )
                        // Quick presets
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap_1()
                                .child(shift_preset("sh-m1d", "-1d", -1, 0, 0, 0, cx))
                                .child(shift_preset("sh-m1h", "-1h", 0, -1, 0, 0, cx))
                                .child(shift_preset("sh-p1h", "+1h", 0, 1, 0, 0, cx))
                                .child(shift_preset("sh-p1d", "+1d", 1, 0, 0, 0, cx))
                                .child(shift_preset("sh-zero", tr!("Reset"), 0, 0, 0, 0, cx)),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(0x93c5fd))
                                .child(tr!("Delta: %@", shift_offset.summary())),
                        )
                        // Before -> After timestamp preview
                        .children(shift_previews.into_iter().map(|(fname, before, after)| {
                            div()
                                .p_1p5()
                                .rounded_sm()
                                .bg(rgb(BG_SURFACE))
                                .border_1()
                                .border_color(rgb(BORDER_SUBTLE))
                                .flex()
                                .flex_col()
                                .gap(px(1.0))
                                .text_xs()
                                .child(div().text_color(rgb(TEXT_PRIMARY)).child(fname))
                                .child(div().text_color(rgb(TEXT_MUTED)).child(tr!("Now: %@", before)))
                                .child(div().text_color(rgb(0x86efac)).child(tr!("New: %@", after)))
                        }))
                        .child(
                            div()
                                .id("btn-exec-date-shift")
                                .mt_1()
                                .py_2()
                                .rounded_sm()
                                .bg(if !shift_offset.is_zero() && target_count > 0 {
                                    rgb(ACCENT_BLUE)
                                } else {
                                    rgb(BG_CARD)
                                })
                                .text_xs()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(if !shift_offset.is_zero() && target_count > 0 {
                                    rgb(0xffffff)
                                } else {
                                    rgb(TEXT_MUTED)
                                })
                                .flex()
                                .justify_center()
                                .cursor_pointer()
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.execute_batch_date_shift(cx);
                                }))
                                .child(tr!("Shift Date on %lld Photo(s)", target_count)),
                        )
                    })
                    .into_any_element()
    }
}
