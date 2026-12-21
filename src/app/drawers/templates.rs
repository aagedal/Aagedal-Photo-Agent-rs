use super::super::*;

impl PhotoApp {
    pub(super) fn render_drawer_templates(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
                let tpl_count = self.templates.len();
                let is_editing = self.editing_template_index.is_some();
                div()
                    .id("drawer-tpls")
                    .w(px(364.0))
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
                                    .id("tpl-drawer-title")
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .tooltip(make_tooltip("Press ⌘T anywhere to quick-apply a template. Click a template's ⌃# badge to assign Control+1..9 shortcuts."))
                                    .child(icons::icon(icons::TEMPLATES, 13.0, ACCENT_BLUE))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child("Templates"),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        div()
                                            .id("btn-open-full-tpl-editor")
                                            .w(px(24.0))
                                            .h(px(24.0))
                                            .rounded_sm()
                                            .bg(rgb(ACCENT_BLUE))
                                            .hover(|s| s.bg(rgb(0x2563eb)))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .tooltip(make_tooltip("Open full Template Editor (Settings)"))
                                            .on_click(cx.listener(|app, _, _, cx| {
                                                app.open_settings_window(SettingsTab::Templates, cx);
                                            }))
                                            .child(icons::icon(icons::PEN_LINE, 12.0, 0xffffff)),
                                    )
                                    .child(
                                        div()
                                            .id("btn-import-tpls")
                                            .w(px(24.0))
                                            .h(px(24.0))
                                            .rounded_sm()
                                            .bg(rgb(BG_SURFACE))
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .border_1()
                                            .border_color(rgb(BORDER_SUBTLE))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .tooltip(make_tooltip("Import templates from JSON"))
                                            .on_click(cx.listener(|app, _, _, cx| {
                                                app.import_templates_dialog(cx);
                                            }))
                                            .child(icons::icon(icons::INGEST, 12.0, 0x93c5fd)),
                                    )
                                    .child(
                                        div()
                                            .id("btn-export-tpls")
                                            .w(px(24.0))
                                            .h(px(24.0))
                                            .rounded_sm()
                                            .bg(rgb(BG_SURFACE))
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .border_1()
                                            .border_color(rgb(BORDER_SUBTLE))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .tooltip(make_tooltip("Export templates to JSON"))
                                            .on_click(cx.listener(|app, _, _, cx| {
                                                app.export_templates_dialog(cx);
                                            }))
                                            .child(icons::icon(icons::UPLOAD, 12.0, 0x93c5fd)),
                                    )
                                    .child(
                                        div()
                                            .id("btn-close-tpl")
                                            .w(px(24.0))
                                            .h(px(24.0))
                                            .rounded_sm()
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .tooltip(make_tooltip("Close Templates drawer"))
                                            .on_click(cx.listener(|app, _, _, cx| {
                                                app.editing_template_index = None;
                                                app.active_drawer = ActiveDrawer::None;
                                                cx.notify();
                                            }))
                                            .child(icons::icon(icons::CLOSE_X, 12.0, TEXT_SECONDARY)),
                                    ),
                            ),
                    )
                    // Save current form as new or updated template
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .child(div().flex_1().child(self.render_text_box(
                                InputFieldId::NewTemplateName,
                                &self.new_template_name,
                                if is_editing {
                                    "Update template name (Enter)"
                                } else {
                                    "New template name (Enter to save)"
                                },
                                false,
                                cx,
                            )))
                            .child(
                                div()
                                    .id("btn-save-tpl")
                                    .px_2p5()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(rgb(ACCENT_BLUE))
                                    .text_xs()
                                    .text_color(rgb(0xffffff))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.handle_input_submit(
                                            InputFieldId::NewTemplateName,
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child(if is_editing { "Update" } else { "Save" }),
                            )
                            .when(is_editing, |r| {
                                r.child(
                                    div()
                                        .id("btn-cancel-edit-tpl")
                                        .px_1p5()
                                        .py_1()
                                        .rounded_sm()
                                        .bg(rgb(BG_CARD))
                                        .text_xs()
                                        .text_color(rgb(TEXT_MUTED))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|app, _, _, cx| {
                                            app.editing_template_index = None;
                                            app.new_template_name.clear();
                                            cx.notify();
                                        }))
                                        .child("Cancel"),
                                )
                            }),
                    )
                    .children(self.templates.iter().enumerate().map(|(i, tpl)| {
                        let sel = self.selected_indices.len();
                        let editing_this = self.editing_template_index == Some(i);
                        let assigning_this = self.assigning_template_shortcut == Some(i);
                        let assigned_slot = tpl.shortcut_slot;
                        let used_slots: Vec<u8> = self
                            .templates
                            .iter()
                            .enumerate()
                            .filter(|(idx, _)| *idx != i)
                            .filter_map(|(_, t)| t.shortcut_slot)
                            .collect();
                        let resolved_desc = if !tpl.description.is_empty() {
                            Some(self.resolve_preview_for_primary(&tpl.description))
                        } else {
                            None
                        };
                        let resolved_hl = if !tpl.headline.is_empty() {
                            Some(self.resolve_preview_for_primary(&tpl.headline))
                        } else {
                            None
                        };
                        div()
                            .p_2()
                            .rounded_md()
                            .bg(rgb(BG_CARD))
                            .border_1()
                            .border_color(if editing_this {
                                rgb(ACCENT_ORANGE)
                            } else if assigning_this {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(BORDER_SUBTLE)
                            })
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
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .child(
                                                div()
                                                    .id(ElementId::Name(SharedString::from(format!(
                                                        "tpl-hk-{i}"
                                                    ))))
                                                    .px_1p5()
                                                    .py(px(1.0))
                                                    .rounded_sm()
                                                    .bg(if assigned_slot.is_some() {
                                                        rgb(0x1f3254)
                                                    } else {
                                                        rgb(BG_CANVAS)
                                                    })
                                                    .border_1()
                                                    .border_color(if assigned_slot.is_some() || assigning_this {
                                                        rgb(ACCENT_BLUE)
                                                    } else {
                                                        rgb(BORDER_SUBTLE)
                                                    })
                                                    .hover(|s| s.bg(rgb(0x28416e)))
                                                    .text_size(px(10.0))
                                                    .text_color(if assigned_slot.is_some() {
                                                        rgb(0x93c5fd)
                                                    } else {
                                                        rgb(TEXT_MUTED)
                                                    })
                                                    .cursor_pointer()
                                                    .tooltip(make_tooltip(
                                                        "Assign Control + 1..9 keyboard shortcut to this template",
                                                    ))
                                                    .on_click(cx.listener(move |app, _, _, cx| {
                                                        app.assigning_template_shortcut =
                                                            if app.assigning_template_shortcut == Some(i) {
                                                                None
                                                            } else {
                                                                Some(i)
                                                            };
                                                        cx.notify();
                                                    }))
                                                    .child(match assigned_slot {
                                                        Some(s) => format!("⌃{s}"),
                                                        None => "+ ⌃#".to_string(),
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(rgb(TEXT_PRIMARY))
                                                    .child(tpl.name.clone()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .when(i > 0, |r| {
                                                r.child(
                                                    div()
                                                        .id(ElementId::Name(SharedString::from(
                                                            format!("tpl-up-{i}"),
                                                        )))
                                                        .px_1()
                                                        .text_xs()
                                                        .text_color(rgb(TEXT_MUTED))
                                                        .hover(|s| s.text_color(rgb(TEXT_PRIMARY)))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(move |app, _, _, cx| {
                                                            if i > 0 && i < app.templates.len() {
                                                                app.templates.swap(i - 1, i);
                                                                save_templates(&app.templates);
                                                                cx.notify();
                                                            }
                                                        }))
                                                        .child("▲"),
                                                )
                                            })
                                            .when(i + 1 < tpl_count, |r| {
                                                r.child(
                                                    div()
                                                        .id(ElementId::Name(SharedString::from(
                                                            format!("tpl-dn-{i}"),
                                                        )))
                                                        .px_1()
                                                        .text_xs()
                                                        .text_color(rgb(TEXT_MUTED))
                                                        .hover(|s| s.text_color(rgb(TEXT_PRIMARY)))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(move |app, _, _, cx| {
                                                            if i + 1 < app.templates.len() {
                                                                app.templates.swap(i, i + 1);
                                                                save_templates(&app.templates);
                                                                cx.notify();
                                                            }
                                                        }))
                                                        .child("▼"),
                                                )
                                            })
                                            .child(
                                                div()
                                                    .id(ElementId::Name(SharedString::from(
                                                        format!("ed-tpl-{i}"),
                                                    )))
                                                    .px_1()
                                                    .text_xs()
                                                    .text_color(rgb(0x93c5fd))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |app, _, _, cx| {
                                                        app.open_template_editor_at(i, cx);
                                                    }))
                                                    .child("Edit"),
                                            )
                                            .child(
                                                div()
                                                    .id(ElementId::Name(SharedString::from(
                                                        format!("rm-tpl-{i}"),
                                                    )))
                                                    .text_xs()
                                                    .text_color(rgb(TEXT_MUTED))
                                                    .hover(|s| s.text_color(rgb(0xe5484d)))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |app, _, _, cx| {
                                                        if i < app.templates.len() {
                                                            app.templates.remove(i);
                                                            if app.editing_template_index == Some(i) {
                                                                app.editing_template_index = None;
                                                            }
                                                            save_templates(&app.templates);
                                                            cx.notify();
                                                        }
                                                    }))
                                                    .child("×"),
                                            ),
                                    ),
                            )
                            .when(assigning_this, |card| {
                                card.child(
                                    div()
                                        .p_1p5()
                                        .rounded_sm()
                                        .bg(rgb(0x182030))
                                        .border_1()
                                        .border_color(rgb(ACCENT_BLUE))
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_size(px(9.5))
                                                .text_color(rgb(0x93c5fd))
                                                .child("Assign Control + 1..9 shortcut:"),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_wrap()
                                                .gap(px(3.0))
                                                .child(
                                                    div()
                                                        .id(ElementId::Name(SharedString::from(
                                                            format!("tpl-slot-{i}-none"),
                                                        )))
                                                        .px_1p5()
                                                        .py(px(1.5))
                                                        .rounded_sm()
                                                        .bg(if assigned_slot.is_none() {
                                                            rgb(ACCENT_BLUE)
                                                        } else {
                                                            rgb(BG_CARD)
                                                        })
                                                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                        .text_size(px(10.0))
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(move |app, _, _, cx| {
                                                            assign_template_shortcut(
                                                                &mut app.templates,
                                                                i,
                                                                None,
                                                            );
                                                            save_templates(&app.templates);
                                                            app.assigning_template_shortcut = None;
                                                            app.status_message =
                                                                "Cleared template keyboard shortcut"
                                                                    .to_string();
                                                            cx.notify();
                                                        }))
                                                        .child("None"),
                                                )
                                                .children((1u8..=9).map(|s| {
                                                    let is_this = assigned_slot == Some(s);
                                                    let is_taken = used_slots.contains(&s);
                                                    div()
                                                        .id(ElementId::Name(SharedString::from(
                                                            format!("tpl-slot-{i}-{s}"),
                                                        )))
                                                        .px_1p5()
                                                        .py(px(1.5))
                                                        .rounded_sm()
                                                        .bg(if is_this {
                                                            rgb(ACCENT_BLUE)
                                                        } else if is_taken {
                                                            rgb(0x28233a)
                                                        } else {
                                                            rgb(BG_CARD)
                                                        })
                                                        .hover(|st| st.bg(rgb(ACCENT_BLUE)))
                                                        .text_size(px(10.0))
                                                        .text_color(if is_this {
                                                            rgb(0xffffff)
                                                        } else if is_taken {
                                                            rgb(0xc4b5fd)
                                                        } else {
                                                            rgb(TEXT_PRIMARY)
                                                        })
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(move |app, _, _, cx| {
                                                            let tname = app
                                                                .templates
                                                                .get(i)
                                                                .map(|t| t.name.clone())
                                                                .unwrap_or_default();
                                                            assign_template_shortcut(
                                                                &mut app.templates,
                                                                i,
                                                                Some(s),
                                                            );
                                                            save_templates(&app.templates);
                                                            app.assigning_template_shortcut = None;
                                                            app.status_message = format!(
                                                                "Assigned ⌃{s} to template '{tname}'"
                                                            );
                                                            cx.notify();
                                                        }))
                                                        .child(format!("⌃{s}"))
                                                })),
                                        ),
                                )
                            })
                            // Per-field merge mode toggles
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_1()
                                    .child(
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "tpl-hlm-{i}"
                                            ))))
                                            .px_1p5()
                                            .py(px(1.0))
                                            .rounded_sm()
                                            .bg(rgb(BG_SURFACE))
                                            .border_1()
                                            .border_color(rgb(BORDER_SUBTLE))
                                            .text_size(px(10.0))
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                if let Some(t) = app.templates.get_mut(i) {
                                                    t.headline_mode = t.headline_mode.next();
                                                    save_templates(&app.templates);
                                                    cx.notify();
                                                }
                                            }))
                                            .child(format!("HL: {}", tpl.headline_mode.label())),
                                    )
                                    .child(
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "tpl-dm-{i}"
                                            ))))
                                            .px_1p5()
                                            .py(px(1.0))
                                            .rounded_sm()
                                            .bg(rgb(BG_SURFACE))
                                            .border_1()
                                            .border_color(rgb(BORDER_SUBTLE))
                                            .text_size(px(10.0))
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                if let Some(t) = app.templates.get_mut(i) {
                                                    t.description_mode = t.description_mode.next();
                                                    save_templates(&app.templates);
                                                    cx.notify();
                                                }
                                            }))
                                            .child(format!("Desc: {}", tpl.description_mode.label())),
                                    )
                                    .child(
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "tpl-kwm-{i}"
                                            ))))
                                            .px_1p5()
                                            .py(px(1.0))
                                            .rounded_sm()
                                            .bg(rgb(BG_SURFACE))
                                            .border_1()
                                            .border_color(rgb(BORDER_SUBTLE))
                                            .text_size(px(10.0))
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                if let Some(t) = app.templates.get_mut(i) {
                                                    t.append_keywords = !t.append_keywords;
                                                    save_templates(&app.templates);
                                                    cx.notify();
                                                }
                                            }))
                                            .child(if tpl.append_keywords {
                                                "KW: Append"
                                            } else {
                                                "KW: Replace"
                                            }),
                                    )
                                    .child(
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "tpl-pm-{i}"
                                            ))))
                                            .px_1p5()
                                            .py(px(1.0))
                                            .rounded_sm()
                                            .bg(rgb(BG_SURFACE))
                                            .border_1()
                                            .border_color(rgb(BORDER_SUBTLE))
                                            .text_size(px(10.0))
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                if let Some(t) = app.templates.get_mut(i) {
                                                    t.append_persons = !t.append_persons;
                                                    save_templates(&app.templates);
                                                    cx.notify();
                                                }
                                            }))
                                            .child(if tpl.append_persons {
                                                "People: Append"
                                            } else {
                                                "People: Replace"
                                            }),
                                    ),
                            )
                            .when_some(resolved_hl, |col, hl| {
                                col.child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(0xbfdbfe))
                                        .child(format!("HL → {hl}")),
                                )
                            })
                            .when_some(resolved_desc, |col, desc| {
                                col.child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(TEXT_SECONDARY))
                                        .child(desc),
                                )
                            })
                            .when(!tpl.copyright.is_empty(), |col| {
                                col.child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(TEXT_MUTED))
                                        .child(self.resolve_preview_for_primary(&tpl.copyright)),
                                )
                            })
                            .child(
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "apply-tpl-{i}"
                                    ))))
                                    .mt_1()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(rgb(ACCENT_BLUE))
                                    .text_xs()
                                    .text_color(rgb(0xffffff))
                                    .flex()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        app.apply_template_to_selection(i, cx);
                                    }))
                                    .child(format!("Apply to {sel} Selected")),
                            )
                    }))
                    .into_any_element()
    }
}
