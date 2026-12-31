use super::*;

/// Independent editable form buffer for the Template Editor so editing a template never
/// disturbs the main window's active photo Metadata Inspector.
#[derive(Debug, Clone)]
pub(super) struct TemplateEditorBuffers {
    pub(super) name: TextFieldBuffer,
    pub(super) headline: TextFieldBuffer,
    pub(super) description: TextFieldBuffer,
    pub(super) event: TextFieldBuffer,
    pub(super) instructions: TextFieldBuffer,
    pub(super) job_id: TextFieldBuffer,
    pub(super) add_keyword: TextFieldBuffer,
    pub(super) add_person: TextFieldBuffer,
    pub(super) creators: TextFieldBuffer,
    pub(super) copyright: TextFieldBuffer,
    pub(super) rights_usage_terms: TextFieldBuffer,
    pub(super) credit: TextFieldBuffer,
    pub(super) source: TextFieldBuffer,
    pub(super) caption_writer: TextFieldBuffer,
    pub(super) creator_job_title: TextFieldBuffer,
    pub(super) loc_created_subloc: TextFieldBuffer,
    pub(super) loc_created_city: TextFieldBuffer,
    pub(super) loc_created_state: TextFieldBuffer,
    pub(super) loc_created_country: TextFieldBuffer,
    pub(super) loc_created_code: TextFieldBuffer,
    pub(super) loc_shown_subloc: TextFieldBuffer,
    pub(super) loc_shown_city: TextFieldBuffer,
    pub(super) loc_shown_state: TextFieldBuffer,
    pub(super) loc_shown_country: TextFieldBuffer,
    pub(super) loc_shown_code: TextFieldBuffer,
    pub(super) gps_lat: TextFieldBuffer,
    pub(super) gps_lon: TextFieldBuffer,
    pub(super) geo_search: TextFieldBuffer,
}

impl Default for TemplateEditorBuffers {
    fn default() -> Self {
        Self {
            name: TextFieldBuffer::single_line(""),
            headline: TextFieldBuffer::single_line(""),
            description: TextFieldBuffer::multi_line(""),
            event: TextFieldBuffer::single_line(""),
            instructions: TextFieldBuffer::single_line(""),
            job_id: TextFieldBuffer::single_line(""),
            add_keyword: TextFieldBuffer::single_line(""),
            add_person: TextFieldBuffer::single_line(""),
            creators: TextFieldBuffer::single_line(""),
            copyright: TextFieldBuffer::single_line(""),
            rights_usage_terms: TextFieldBuffer::single_line(""),
            credit: TextFieldBuffer::single_line(""),
            source: TextFieldBuffer::single_line(""),
            caption_writer: TextFieldBuffer::single_line(""),
            creator_job_title: TextFieldBuffer::single_line(""),
            loc_created_subloc: TextFieldBuffer::single_line(""),
            loc_created_city: TextFieldBuffer::single_line(""),
            loc_created_state: TextFieldBuffer::single_line(""),
            loc_created_country: TextFieldBuffer::single_line(""),
            loc_created_code: TextFieldBuffer::single_line(""),
            loc_shown_subloc: TextFieldBuffer::single_line(""),
            loc_shown_city: TextFieldBuffer::single_line(""),
            loc_shown_state: TextFieldBuffer::single_line(""),
            loc_shown_country: TextFieldBuffer::single_line(""),
            loc_shown_code: TextFieldBuffer::single_line(""),
            gps_lat: TextFieldBuffer::single_line(""),
            gps_lon: TextFieldBuffer::single_line(""),
            geo_search: TextFieldBuffer::single_line(""),
        }
    }
}

impl TemplateEditorBuffers {
    pub(super) fn load_from(&mut self, tpl: &MetadataTemplate) {
        self.name.set_value(&tpl.name);
        self.headline.set_value(&tpl.headline);
        self.description.set_value(&tpl.description);
        self.event.set_value(&tpl.event);
        self.instructions.set_value(&tpl.instructions);
        self.job_id.set_value(&tpl.job_id);
        self.add_keyword.clear();
        self.add_person.clear();
        self.creators.set_value(tpl.creators.join(", "));
        self.copyright.set_value(&tpl.copyright);
        self.rights_usage_terms.set_value(&tpl.rights_usage_terms);
        self.credit.set_value(&tpl.credit);
        self.source.set_value(&tpl.source);
        self.caption_writer.set_value(&tpl.caption_writer);
        self.creator_job_title.set_value(&tpl.creator_job_title);
        self.loc_created_subloc
            .set_value(&tpl.location_created.sublocation);
        self.loc_created_city.set_value(&tpl.location_created.city);
        self.loc_created_state
            .set_value(&tpl.location_created.state);
        self.loc_created_country
            .set_value(&tpl.location_created.country);
        self.loc_created_code
            .set_value(&tpl.location_created.country_code);
        self.loc_shown_subloc
            .set_value(&tpl.location_shown.sublocation);
        self.loc_shown_city.set_value(&tpl.location_shown.city);
        self.loc_shown_state.set_value(&tpl.location_shown.state);
        self.loc_shown_country
            .set_value(&tpl.location_shown.country);
        self.loc_shown_code
            .set_value(&tpl.location_shown.country_code);
        self.gps_lat.set_value(
            tpl.gps_latitude
                .map(|v| format!("{v:.6}"))
                .unwrap_or_default(),
        );
        self.gps_lon.set_value(
            tpl.gps_longitude
                .map(|v| format!("{v:.6}"))
                .unwrap_or_default(),
        );
        self.geo_search.clear();
    }

    /// Every buffer's text, in a fixed order, to tell typed-but-uncommitted edits apart.
    fn values(&self) -> [&str; 28] {
        [
            &self.name.value, &self.headline.value, &self.description.value, &self.event.value,
            &self.instructions.value, &self.job_id.value, &self.add_keyword.value,
            &self.add_person.value, &self.creators.value, &self.copyright.value,
            &self.rights_usage_terms.value, &self.credit.value, &self.source.value,
            &self.caption_writer.value, &self.creator_job_title.value,
            &self.loc_created_subloc.value, &self.loc_created_city.value,
            &self.loc_created_state.value, &self.loc_created_country.value,
            &self.loc_created_code.value, &self.loc_shown_subloc.value,
            &self.loc_shown_city.value, &self.loc_shown_state.value,
            &self.loc_shown_country.value, &self.loc_shown_code.value, &self.gps_lat.value,
            &self.gps_lon.value, &self.geo_search.value,
        ]
    }

    /// Whether the buffers hold text that isn't in `tpl` yet (compared with what loading `tpl`
    /// would show, so formatting such as rounded GPS never counts as an edit).
    pub(super) fn differs_from(&self, tpl: &MetadataTemplate) -> bool {
        let mut fresh = Self::default();
        fresh.load_from(tpl);
        self.values() != fresh.values()
    }

    pub(super) fn write_into(&self, tpl: &mut MetadataTemplate) {
        let trimmed_name = self.name.value.trim();
        if !trimmed_name.is_empty() {
            tpl.name = trimmed_name.to_string();
        }
        tpl.headline = self.headline.value.clone();
        tpl.description = self.description.value.clone();
        tpl.event = self.event.value.clone();
        tpl.instructions = self.instructions.value.clone();
        tpl.job_id = self.job_id.value.clone();
        tpl.creators = self
            .creators
            .value
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        tpl.copyright = self.copyright.value.clone();
        tpl.rights_usage_terms = self.rights_usage_terms.value.clone();
        tpl.credit = self.credit.value.clone();
        tpl.source = self.source.value.clone();
        tpl.caption_writer = self.caption_writer.value.clone();
        tpl.creator_job_title = self.creator_job_title.value.clone();
        tpl.location_created.sublocation = self.loc_created_subloc.value.clone();
        tpl.location_created.city = self.loc_created_city.value.clone();
        tpl.location_created.state = self.loc_created_state.value.clone();
        tpl.location_created.country = self.loc_created_country.value.clone();
        tpl.location_created.country_code = self.loc_created_code.value.clone();
        tpl.location_shown.sublocation = self.loc_shown_subloc.value.clone();
        tpl.location_shown.city = self.loc_shown_city.value.clone();
        tpl.location_shown.state = self.loc_shown_state.value.clone();
        tpl.location_shown.country = self.loc_shown_country.value.clone();
        tpl.location_shown.country_code = self.loc_shown_code.value.clone();
        tpl.gps_latitude = self
            .gps_lat
            .value
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && (-90.0..=90.0).contains(v));
        tpl.gps_longitude = self
            .gps_lon
            .value
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && (-180.0..=180.0).contains(v));
    }
}


impl SettingsWindow {
    /// The id of the template the editor shows.
    pub(crate) fn selected_template_id(&self, templates: &[MetadataTemplate]) -> Option<String> {
        templates.get(self.selected_template_index).map(|t| t.id.clone())
    }

    /// Whether the template editor holds typing that isn't saved yet, which a live reload
    /// of the library must not overwrite.
    pub(crate) fn template_editor_has_unsaved_edits(&self, templates: &[MetadataTemplate]) -> bool {
        templates
            .get(self.selected_template_index)
            .is_some_and(|tpl| self.tpl_buf.differs_from(tpl))
    }

    /// After the app reloaded the library from disk: keep the same template selected (by id)
    /// and show its current values.
    pub(crate) fn templates_reloaded(&mut self, selected_id: Option<String>, cx: &mut Context<Self>) {
        if let Some(id) = selected_id {
            let index = self.app.read(cx).templates.iter().position(|t| t.id == id);
            if let Some(index) = index {
                self.selected_template_index = index;
            }
        }
        self.sync_selected_template_into_buffers(cx);
        cx.notify();
    }

    pub(super) fn render_mode_pill(
        &self,
        id: &'static str,
        current: FieldApplyMode,
        on_set: impl Fn(&mut Self, FieldApplyMode, &mut Context<Self>) + Copy + 'static,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .rounded_md()
            .bg(rgb(BG_INPUT))
            .p(px(2.0))
            .gap(px(2.0))
            .border_1()
            .border_color(rgb(BORDER_HAIRLINE))
            .children(
                [
                    (FieldApplyMode::Replace, tr!("Replace")),
                    (FieldApplyMode::Append, tr!("Append")),
                    (FieldApplyMode::SkipIfEmpty, tr!("Keep")),
                ]
                .into_iter()
                .map(|(m, lbl)| {
                    let active = current == m;
                    div()
                        .id(ElementId::Name(SharedString::from(format!("{id}-{m:?}"))))
                        .px_2()
                        .py(px(2.0))
                        .rounded_sm()
                        .bg(if active {
                            rgb(ACCENT_BLUE)
                        } else {
                            rgb(BG_INPUT)
                        })
                        .text_size(px(10.0))
                        .text_color(if active {
                            rgb(0xffffff)
                        } else {
                            rgb(TEXT_MUTED)
                        })
                        .cursor_pointer()
                        .on_click(cx.listener(move |win, _, _, cx| {
                            on_set(win, m, cx);
                            cx.notify();
                        }))
                        .child(lbl)
                }),
            )
    }

    // -----------------------------------------------------------------------
    // Tab 3: Full Spacious Master-Detail Metadata Template Editor
    // -----------------------------------------------------------------------

    pub(super) fn render_templates_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (templates, sel_count, live_preview) = {
            let a = self.app.read(cx);
            let tpls = a.templates.clone();
            let sel = a.selected_indices.len();
            let preview = tpls.get(self.selected_template_index).map(|t| {
                (
                    a.resolve_preview_for_primary(&t.headline),
                    a.resolve_preview_for_primary(&t.description),
                    a.resolve_preview_for_primary(&t.copyright),
                )
            });
            (tpls, sel, preview)
        };

        let tpl_count = templates.len();
        let active_idx = if tpl_count == 0 {
            0
        } else {
            self.selected_template_index.min(tpl_count - 1)
        };
        let active_tpl = templates.get(active_idx).cloned();
        let preview_tpl = active_tpl.clone().filter(|_| self.tpl_live.show_preview);
        let q = self.tpl_search_buf.value.trim().to_ascii_lowercase();

        let used_slots: Vec<u8> = templates
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != active_idx)
            .filter_map(|(_, t)| t.shortcut_slot)
            .collect();

        // Quick variable tokens for inline insertion inside the Template Editor
        let quick_vars = [
            "{dateCaptured:YYYY-MM-DD}",
            "{city}",
            "{country}",
            "{sublocation}",
            "{persons}",
            "{persons:title}",
            "{persons:titleFirst}",
            "{persons:titleAfter}",
            "{personsLeftToRight}",
            "{initials}",
            "{creator}",
            "{agency}",
            "{event}",
            "{camera}",
            "{year}",
            "{seq:3}",
        ];

        div()
            .flex_1()
            .min_h(px(520.0))
            .flex()
            .gap_3p5()
            // LEFT MASTER LIST
            .child(
                div()
                    .w(px(if self.tpl_live.show_preview { 196.0 } else { 228.0 }))
                    .flex_shrink_0()
                    .rounded_lg()
                    .bg(rgb(BG_GROUP))
                    .border_1()
                    .border_color(rgb(BORDER_HAIRLINE))
                    .p_2p5()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(self.render_input(
                        SettingsInputId::TplSearch,
                        &self.tpl_search_buf,
                        tr!("Filter templates…"),
                        false,
                        cx,
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .id("tpl-ed-new")
                                    .flex_1()
                                    .py_1()
                                    .rounded_md()
                                    .bg(rgb(ACCENT_BLUE))
                                    .hover(|s| s.bg(rgb(0x2563eb)))
                                    .flex()
                                    .justify_center()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(rgb(0xffffff))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|win, _, _, cx| {
                                        let new_idx = win.app.update(cx, |a, cx| {
                                            let n = a.templates.len() + 1;
                                            a.templates.push(MetadataTemplate {
                                                name: tr!("Untitled Template %lld", n),
                                                append_keywords: true,
                                                append_persons: true,
                                                digital_source_type: DigitalSourceType::DigitalCapture,
                                                ..Default::default()
                                            });
                                            save_templates(&a.templates);
                                            cx.notify();
                                            a.templates.len() - 1
                                        });
                                        win.selected_template_index = new_idx;
                                        win.sync_selected_template_into_buffers(cx);
                                        win.active_input = Some(SettingsInputId::TplName);
                                        cx.notify();
                                    }))
                                    .child(tr!("+ New")),
                            )
                            .child(
                                div()
                                    .id("tpl-ed-from-photo")
                                    .px_2()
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
                                        let new_idx = win.app.update(cx, |a, cx| {
                                            let snap = a.active_photo_metadata_snapshot();
                                            let n = a.templates.len() + 1;
                                            let mut tpl = MetadataTemplate::from_metadata(
                                                tr!("From Photo %lld", n),
                                                &snap,
                                            );
                                            tpl.append_keywords = true;
                                            tpl.append_persons = true;
                                            a.templates.push(tpl);
                                            save_templates(&a.templates);
                                            cx.notify();
                                            a.templates.len() - 1
                                        });
                                        win.selected_template_index = new_idx;
                                        win.sync_selected_template_into_buffers(cx);
                                        win.set_banner(true, tr!("Created template from active photo metadata"));
                                        cx.notify();
                                    }))
                                    .child(tr!("From Photo")),
                            ),
                    )
                    // Template List
                    .child(
                        div()
                            .id("tpl-master-list")
                            .flex_1()
                            .min_h(px(320.0))
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .children(templates.iter().enumerate().filter_map(|(i, tpl)| {
                                if !q.is_empty()
                                    && !tpl.name.to_ascii_lowercase().contains(&q)
                                    && !tpl.headline.to_ascii_lowercase().contains(&q)
                                {
                                    return None;
                                }
                                let selected = i == active_idx;
                                let slot = tpl.shortcut_slot;
                                Some(
                                    div()
                                        .id(ElementId::Name(SharedString::from(format!(
                                            "tpl-row-{i}"
                                        ))))
                                        .px_2()
                                        .py_1p5()
                                        .rounded_md()
                                        .bg(if selected {
                                            rgb(ACCENT_BLUE_DIM)
                                        } else {
                                            rgb(BG_GROUP)
                                        })
                                        .border_1()
                                        .border_color(if selected {
                                            rgb(ACCENT_BLUE)
                                        } else {
                                            rgb(BG_GROUP)
                                        })
                                        .hover(|s| {
                                            s.bg(if selected {
                                                rgb(ACCENT_BLUE_DIM)
                                            } else {
                                                rgb(BG_CARD)
                                            })
                                        })
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_1p5()
                                        .on_click(cx.listener(move |win, _, _, cx| {
                                            win.selected_template_index = i;
                                            win.active_input = None;
                                            win.sync_selected_template_into_buffers(cx);
                                            cx.notify();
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
                                                        .font_weight(if selected {
                                                            gpui::FontWeight::SEMIBOLD
                                                        } else {
                                                            gpui::FontWeight::MEDIUM
                                                        })
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .overflow_hidden()
                                                        .whitespace_nowrap()
                                                        .child(tpl.name.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(10.0))
                                                        .text_color(rgb(TEXT_MUTED))
                                                        .overflow_hidden()
                                                        .whitespace_nowrap()
                                                        .child(if !tpl.headline.is_empty() {
                                                            tpl.headline.clone()
                                                        } else if !tpl.keywords.is_empty() {
                                                            tr!("%lld keywords", tpl.keywords.len())
                                                        } else {
                                                            tr!("Metadata fields").to_string()
                                                        }),
                                                ),
                                        )
                                        .when_some(slot, |r, s| {
                                            r.child(
                                                div()
                                                    .px_1p5()
                                                    .py(px(1.0))
                                                    .rounded_sm()
                                                    .bg(rgb(0x1b2d4a))
                                                    .text_size(px(10.0))
                                                    .text_color(rgb(0x93c5fd))
                                                    .child(format!("⌃{s}")),
                                            )
                                        }),
                                )
                            })),
                    )
                    // Footer Import / Export / Reorder
                    .child(Self::hairline())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_1()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        div()
                                            .id("tpl-ed-import")
                                            .px_2()
                                            .py(px(3.0))
                                            .rounded_sm()
                                            .bg(rgb(BG_CARD))
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .text_size(px(10.5))
                                            .text_color(rgb(0x93c5fd))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|win, _, _, cx| {
                                                let receiver = cx.prompt_for_paths(PathPromptOptions {
                                                    files: true,
                                                    directories: false,
                                                    multiple: false,
                                                    prompt: Some(tr!("Import Templates JSON").into()),
                                                });
                                                let app_h = win.app.clone();
                                                cx.spawn(async move |this, cx| {
                                                    if let Ok(Ok(Some(paths))) = receiver.await
                                                        && let Some(p) = paths.into_iter().next()
                                                    {
                                                        match import_templates_from_path(&p) {
                                                            Ok((imp, vars)) => {
                                                                let n = imp.len();
                                                                let _ = app_h.update(cx, |a, cx| {
                                                                    for t in imp {
                                                                        if let Some(ex) = a.templates.iter_mut().find(|x| x.id == t.id || x.name.eq_ignore_ascii_case(&t.name)) {
                                                                            *ex = t;
                                                                        } else {
                                                                            a.templates.push(t);
                                                                        }
                                                                    }
                                                                    save_templates(&a.templates);
                                                                    if let Some(vm) = vars {
                                                                        for (k, v) in vm {
                                                                            a.custom_vars.entry(k).or_insert(v);
                                                                        }
                                                                        save_custom_variables(&a.custom_vars);
                                                                    }
                                                                    cx.notify();
                                                                });
                                                                let _ = this.update(cx, |w, cx| {
                                                                    w.sync_selected_template_into_buffers(cx);
                                                                    w.set_banner(true, tr!("Imported %lld template(s)", n));
                                                                    cx.notify();
                                                                });
                                                            }
                                                            Err(e) => {
                                                                let _ = this.update(cx, |w, cx| {
                                                                    w.set_banner(false, tr!("Import failed: %@", e));
                                                                    cx.notify();
                                                                });
                                                            }
                                                        }
                                                    }
                                                })
                                                .detach();
                                            }))
                                            .child(tr!("Import")),
                                    )
                                    .child(
                                        div()
                                            .id("tpl-ed-export")
                                            .px_2()
                                            .py(px(3.0))
                                            .rounded_sm()
                                            .bg(rgb(BG_CARD))
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .text_size(px(10.5))
                                            .text_color(rgb(0x93c5fd))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|win, _, _, cx| {
                                                let (tpls, vars) = {
                                                    let a = win.app.read(cx);
                                                    (a.templates.clone(), a.custom_vars.clone())
                                                };
                                                let dir = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
                                                let receiver = cx.prompt_for_new_path(&dir, Some("AagedalTemplates.json"));
                                                cx.spawn(async move |this, cx| {
                                                    if let Ok(Ok(Some(p))) = receiver.await {
                                                        let res = export_templates_to_path(&p, &tpls, &vars);
                                                        let _ = this.update(cx, |w, cx| {
                                                            match res {
                                                                Ok(()) => w.set_banner(true, tr!("Exported %lld templates", tpls.len())),
                                                                Err(e) => w.set_banner(false, tr!("Export failed: %@", e)),
                                                            }
                                                            cx.notify();
                                                        });
                                                    }
                                                })
                                                .detach();
                                            }))
                                            .child(tr!("Export")),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .when(active_idx > 0, |r| {
                                        r.child(
                                            div()
                                                .id("tpl-ed-up")
                                                .px_1p5()
                                                .py(px(2.0))
                                                .rounded_sm()
                                                .bg(rgb(BG_CARD))
                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                .text_size(px(10.0))
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |win, _, _, cx| {
                                                    win.app.update(cx, |a, cx| {
                                                        if active_idx > 0 && active_idx < a.templates.len() {
                                                            a.templates.swap(active_idx - 1, active_idx);
                                                            save_templates(&a.templates);
                                                            cx.notify();
                                                        }
                                                    });
                                                    win.selected_template_index = active_idx - 1;
                                                    cx.notify();
                                                }))
                                                .child("▲"),
                                        )
                                    })
                                    .when(active_idx + 1 < tpl_count, |r| {
                                        r.child(
                                            div()
                                                .id("tpl-ed-dn")
                                                .px_1p5()
                                                .py(px(2.0))
                                                .rounded_sm()
                                                .bg(rgb(BG_CARD))
                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                .text_size(px(10.0))
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |win, _, _, cx| {
                                                    win.app.update(cx, |a, cx| {
                                                        if active_idx + 1 < a.templates.len() {
                                                            a.templates.swap(active_idx, active_idx + 1);
                                                            save_templates(&a.templates);
                                                            cx.notify();
                                                        }
                                                    });
                                                    win.selected_template_index = active_idx + 1;
                                                    cx.notify();
                                                }))
                                                .child("▼"),
                                        )
                                    }),
                            ),
                    ),
            )
            // RIGHT DETAIL TEMPLATE EDITOR
            .child(if let Some(tpl) = active_tpl {
                let assigned_slot = tpl.shortcut_slot;
                let process_instantly = tpl.process_instantly;
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_3()
                    // Template Header Bar (Name + Process Instantly + Duplicate/Delete + Apply)
                    .child(
                        Self::card_body()
                            .gap_2p5()
                            .child(self.render_toggle_row(
                                "tpl-process-instantly",
                                tr!("Process Variables Instantly (Track Provenance)"),
                                tr!("Resolve {variables} on apply and track spans in .photo_metadata/ (clean text written to IPTC/XMP)"),
                                process_instantly,
                                move |win, cx| {
                                    win.app.update(cx, |a, cx| {
                                        if let Some(t) = a.templates.get_mut(active_idx) {
                                            t.process_instantly = !t.process_instantly;
                                            save_templates(&a.templates);
                                            cx.notify();
                                        }
                                    });
                                },
                                cx,
                            ))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(div().flex_1().child(self.render_input(
                                        SettingsInputId::TplName,
                                        &self.tpl_buf.name,
                                        tr!("Template Name"),
                                        false,
                                        cx,
                                    )))
                                    .child(self.render_template_preview_toggle(cx))
                                    .child(
                                        div()
                                            .id("tpl-ed-dup")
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
                                            .on_click(cx.listener(move |win, _, _, cx| {
                                                let new_idx = win.app.update(cx, |a, cx| {
                                                    if let Some(mut copy) = a.templates.get(active_idx).cloned() {
                                                        copy.id = crate::swift_codable::new_uuid();
                                                        copy.name = tr!("%@ Copy", copy.name);
                                                        copy.shortcut_slot = None;
                                                        a.templates.push(copy);
                                                        save_templates(&a.templates);
                                                        cx.notify();
                                                        return Some(a.templates.len() - 1);
                                                    }
                                                    None
                                                });
                                                if let Some(ni) = new_idx {
                                                    win.selected_template_index = ni;
                                                    win.sync_selected_template_into_buffers(cx);
                                                    cx.notify();
                                                }
                                            }))
                                            .child(tr!("Duplicate")),
                                    )
                                    .child(
                                        div()
                                            .id("tpl-ed-apply-now")
                                            .px_3()
                                            .py_1()
                                            .rounded_md()
                                            .bg(rgb(ACCENT_BLUE))
                                            .hover(|s| s.bg(rgb(0x2563eb)))
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(rgb(0xffffff))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |win, _, _, cx| {
                                                win.app.update(cx, |a, cx| {
                                                    a.apply_template_to_selection(active_idx, cx);
                                                });
                                                win.set_banner(
                                                    true,
                                                    tr!("Applied template to %lld selected photo(s)", sel_count),
                                                );
                                                cx.notify();
                                            }))
                                            .child(tr!("Apply to %lld", sel_count)),
                                    )
                                    .child(
                                        div()
                                            .id("tpl-ed-del")
                                            .px_2()
                                            .py_1()
                                            .rounded_md()
                                            .bg(rgb(0x361d22))
                                            .border_1()
                                            .border_color(rgb(0x6b2530))
                                            .hover(|s| s.bg(rgb(0x4c222a)))
                                            .text_xs()
                                            .text_color(rgb(0xfca5a5))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |win, _, _, cx| {
                                                win.app.update(cx, |a, cx| {
                                                    if active_idx < a.templates.len() {
                                                        a.templates.remove(active_idx);
                                                        save_templates(&a.templates);
                                                        cx.notify();
                                                    }
                                                });
                                                win.selected_template_index =
                                                    active_idx.saturating_sub(1);
                                                win.sync_selected_template_into_buffers(cx);
                                                cx.notify();
                                            }))
                                            .child(tr!("Delete")),
                                    ),
                            )
                            // Shortcut slot picker (None, ⌃1..⌃9)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .child(tr!("Quick-Apply Shortcut:")),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(3.0))
                                            .child(
                                                div()
                                                    .id("tpl-slot-none")
                                                    .px_2()
                                                    .py(px(2.0))
                                                    .rounded_sm()
                                                    .bg(if assigned_slot.is_none() {
                                                        rgb(ACCENT_BLUE)
                                                    } else {
                                                        rgb(BG_CARD)
                                                    })
                                                    .text_size(px(10.5))
                                                    .text_color(if assigned_slot.is_none() {
                                                        rgb(0xffffff)
                                                    } else {
                                                        rgb(TEXT_MUTED)
                                                    })
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |win, _, _, cx| {
                                                        win.app.update(cx, |a, cx| {
                                                            assign_template_shortcut(
                                                                &mut a.templates,
                                                                active_idx,
                                                                None,
                                                            );
                                                            save_templates(&a.templates);
                                                            cx.notify();
                                                        });
                                                    }))
                                                    .child(tr!("None")),
                                            )
                                            .children((1u8..=9).map(|s| {
                                                let is_this = assigned_slot == Some(s);
                                                let taken = used_slots.contains(&s);
                                                div()
                                                    .id(ElementId::Name(SharedString::from(
                                                        format!("tpl-slot-ed-{s}"),
                                                    )))
                                                    .px_1p5()
                                                    .py(px(2.0))
                                                    .rounded_sm()
                                                    .bg(if is_this {
                                                        rgb(ACCENT_BLUE)
                                                    } else if taken {
                                                        rgb(0x28233a)
                                                    } else {
                                                        rgb(BG_CARD)
                                                    })
                                                    .hover(|st| st.bg(rgb(ACCENT_BLUE)))
                                                    .text_size(px(10.5))
                                                    .text_color(if is_this {
                                                        rgb(0xffffff)
                                                    } else if taken {
                                                        rgb(0xc4b5fd)
                                                    } else {
                                                        rgb(TEXT_SECONDARY)
                                                    })
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |win, _, _, cx| {
                                                        win.app.update(cx, |a, cx| {
                                                            assign_template_shortcut(
                                                                &mut a.templates,
                                                                active_idx,
                                                                Some(s),
                                                            );
                                                            save_templates(&a.templates);
                                                            cx.notify();
                                                        });
                                                    }))
                                                    .child(format!("⌃{s}"))
                                            })),
                                    ),
                            ),
                    )
                    // Inline Variable Insertion Chips
                    .child(
                        div()
                            .px_2p5()
                            .py_2()
                            .rounded_lg()
                            .bg(rgb(0x1b2230))
                            .border_1()
                            .border_color(rgb(0x2c3d5e))
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(0x93c5fd))
                                    .child(tr!("Insert {Variable} into Focused Field:")),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_1()
                                    .children(quick_vars.into_iter().enumerate().map(|(vi, tok)| {
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "tpl-qvar-{vi}"
                                            ))))
                                            .px_1p5()
                                            .py(px(2.0))
                                            .rounded_sm()
                                            .bg(rgb(0x22304a))
                                            .hover(|s| s.bg(rgb(0x2d4368)))
                                            .text_size(px(10.5))
                                            .text_color(rgb(0xdbeafe))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |win, _, _, cx| {
                                                win.insert_var_into_template(tok, cx);
                                            }))
                                            .child(tok)
                                    })),
                            ),
                    )
                    // Editorial & Caption Card
                    .child(
                        self.render_group_card(tr!("Editorial & Caption")).child(
                            Self::card_body()
                                .gap_2()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .child(tr!("Headline")),
                                        )
                                        .child(self.render_mode_pill(
                                            "tpl-hl-mode",
                                            tpl.headline_mode,
                                            move |win, m, cx| {
                                                win.app.update(cx, |a, cx| {
                                                    if let Some(t) = a.templates.get_mut(active_idx) {
                                                        t.headline_mode = m;
                                                        save_templates(&a.templates);
                                                        cx.notify();
                                                    }
                                                });
                                            },
                                            cx,
                                        )),
                                )
                                .child(self.render_tpl_input(
                                    SettingsInputId::TplHeadline,
                                    &self.tpl_buf.headline,
                                    tr!("Headline (supports {event}, {city}, {dateCaptured:YYYY-MM-DD})"),
                                    false,
                                    cx,
                                ))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .child(tr!("Description / Caption")),
                                        )
                                        .child(self.render_mode_pill(
                                            "tpl-desc-mode",
                                            tpl.description_mode,
                                            move |win, m, cx| {
                                                win.app.update(cx, |a, cx| {
                                                    if let Some(t) = a.templates.get_mut(active_idx) {
                                                        t.description_mode = m;
                                                        save_templates(&a.templates);
                                                        cx.notify();
                                                    }
                                                });
                                            },
                                            cx,
                                        )),
                                )
                                .child(self.render_tpl_input(
                                    SettingsInputId::TplDescription,
                                    &self.tpl_buf.description,
                                    "{dateCaptured:YYYY-MM-DD}, {city}: {personsLeftToRight}. Photo: {creator} / {agency}",
                                    true,
                                    cx,
                                ))
                                .child(
                                    div()
                                        .flex()
                                        .gap_2()
                                        .child(
                                            div()
                                                .flex_1()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .text_size(px(11.0))
                                                        .text_color(rgb(TEXT_MUTED))
                                                        .child(tr!("Event")),
                                                )
                                                .child(self.render_tpl_input(
                                                    SettingsInputId::TplEvent,
                                                    &self.tpl_buf.event,
                                                    tr!("Event name"),
                                                    false,
                                                    cx,
                                                )),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .text_size(px(11.0))
                                                        .text_color(rgb(TEXT_MUTED))
                                                        .child(tr!("Job ID")),
                                                )
                                                .child(self.render_tpl_input(
                                                    SettingsInputId::TplJobId,
                                                    &self.tpl_buf.job_id,
                                                    tr!("Assignment / Job ID"),
                                                    false,
                                                    cx,
                                                )),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(rgb(TEXT_MUTED))
                                                .child(tr!("Special Instructions")),
                                        )
                                        .child(self.render_tpl_input(
                                            SettingsInputId::TplInstructions,
                                            &self.tpl_buf.instructions,
                                            tr!("Embargo or desk instructions"),
                                            false,
                                            cx,
                                        )),
                                ),
                        ),
                    )
                    // Keywords & People Card
                    .child(
                        self.render_group_card(tr!("Keywords & Person Shown")).child(
                            Self::card_body()
                                .gap_2p5()
                                // Keywords
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .child(tr!("Keywords")),
                                        )
                                        .child(
                                            div()
                                                .id("tpl-ed-kw-mode")
                                                .px_2()
                                                .py(px(2.0))
                                                .rounded_sm()
                                                .bg(rgb(BG_CARD))
                                                .border_1()
                                                .border_color(rgb(BORDER_HAIRLINE))
                                                .text_size(px(10.5))
                                                .text_color(rgb(0x93c5fd))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |win, _, _, cx| {
                                                    win.app.update(cx, |a, cx| {
                                                        if let Some(t) = a.templates.get_mut(active_idx) {
                                                            t.append_keywords = !t.append_keywords;
                                                            save_templates(&a.templates);
                                                            cx.notify();
                                                        }
                                                    });
                                                }))
                                                .child(if tpl.append_keywords {
                                                    tr!("Mode: Append")
                                                } else {
                                                    tr!("Mode: Replace")
                                                }),
                                        ),
                                )
                                .when(!tpl.keywords.is_empty(), |col| {
                                    col.child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .gap_1()
                                            .children(tpl.keywords.iter().enumerate().map(|(ki, kw)| {
                                                div()
                                                    .px_2()
                                                    .py(px(2.0))
                                                    .rounded_full()
                                                    .bg(rgb(BG_CARD))
                                                    .border_1()
                                                    .border_color(rgb(BORDER_HAIRLINE))
                                                    .flex()
                                                    .items_center()
                                                    .gap_1()
                                                    .text_size(px(11.0))
                                                    .text_color(rgb(TEXT_PRIMARY))
                                                    .child(kw.clone())
                                                    .child(
                                                        div()
                                                            .id(ElementId::Name(SharedString::from(
                                                                format!("tpl-kw-rm-{ki}"),
                                                            )))
                                                            .text_color(rgb(TEXT_MUTED))
                                                            .hover(|s| s.text_color(rgb(ACCENT_RED)))
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(move |win, _, _, cx| {
                                                                win.app.update(cx, |a, cx| {
                                                                    if let Some(t) = a.templates.get_mut(active_idx)
                                                                        && ki < t.keywords.len()
                                                                    {
                                                                        t.keywords.remove(ki);
                                                                        save_templates(&a.templates);
                                                                        cx.notify();
                                                                    }
                                                                });
                                                            }))
                                                            .child("×"),
                                                    )
                                            })),
                                    )
                                })
                                .child(self.render_tpl_input(
                                    SettingsInputId::TplAddKeyword,
                                    &self.tpl_buf.add_keyword,
                                    tr!("Add keyword(s) separated by comma, then press Enter…"),
                                    false,
                                    cx,
                                ))
                                .child(Self::hairline())
                                // Persons
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .child(tr!("Person Shown")),
                                        )
                                        .child(
                                            div()
                                                .id("tpl-ed-p-mode")
                                                .px_2()
                                                .py(px(2.0))
                                                .rounded_sm()
                                                .bg(rgb(BG_CARD))
                                                .border_1()
                                                .border_color(rgb(BORDER_HAIRLINE))
                                                .text_size(px(10.5))
                                                .text_color(rgb(0x93c5fd))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |win, _, _, cx| {
                                                    win.app.update(cx, |a, cx| {
                                                        if let Some(t) = a.templates.get_mut(active_idx) {
                                                            t.append_persons = !t.append_persons;
                                                            save_templates(&a.templates);
                                                            cx.notify();
                                                        }
                                                    });
                                                }))
                                                .child(if tpl.append_persons {
                                                    tr!("Mode: Append")
                                                } else {
                                                    tr!("Mode: Replace")
                                                }),
                                        ),
                                )
                                .when(!tpl.person_shown.is_empty(), |col| {
                                    col.child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .gap_1()
                                            .children(tpl.person_shown.iter().enumerate().map(|(pi, p)| {
                                                div()
                                                    .px_2()
                                                    .py(px(2.0))
                                                    .rounded_full()
                                                    .bg(rgb(0x1f2f45))
                                                    .border_1()
                                                    .border_color(rgb(0x36507a))
                                                    .flex()
                                                    .items_center()
                                                    .gap_1()
                                                    .text_size(px(11.0))
                                                    .text_color(rgb(0xdbeafe))
                                                    .child(p.clone())
                                                    .child(
                                                        div()
                                                            .id(ElementId::Name(SharedString::from(
                                                                format!("tpl-p-rm-{pi}"),
                                                            )))
                                                            .text_color(rgb(TEXT_MUTED))
                                                            .hover(|s| s.text_color(rgb(ACCENT_RED)))
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(move |win, _, _, cx| {
                                                                win.app.update(cx, |a, cx| {
                                                                    if let Some(t) = a.templates.get_mut(active_idx)
                                                                        && pi < t.person_shown.len()
                                                                    {
                                                                        t.person_shown.remove(pi);
                                                                        save_templates(&a.templates);
                                                                        cx.notify();
                                                                    }
                                                                });
                                                            }))
                                                            .child("×"),
                                                    )
                                            })),
                                    )
                                })
                                .child(self.render_tpl_input(
                                    SettingsInputId::TplAddPerson,
                                    &self.tpl_buf.add_person,
                                    tr!("Add person shown, then press Enter…"),
                                    false,
                                    cx,
                                )),
                        ),
                    )
                    // Creator & Rights Card
                    .child(
                        self.render_group_card(tr!("Creator, Rights & Rating")).child(
                            Self::card_body()
                                .gap_2()
                                .child(
                                    div()
                                        .flex()
                                        .gap_2()
                                        .child(
                                            div()
                                                .flex_1()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(div().text_size(px(11.0)).text_color(rgb(TEXT_MUTED)).child(tr!("Creators")))
                                                .child(self.render_tpl_input(SettingsInputId::TplCreators, &self.tpl_buf.creators, tr!("Photographer name(s)"), false, cx)),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(div().text_size(px(11.0)).text_color(rgb(TEXT_MUTED)).child(tr!("Copyright")))
                                                .child(self.render_tpl_input(SettingsInputId::TplCopyright, &self.tpl_buf.copyright, "© {year} {creator} / {agency}", false, cx)),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .gap_2()
                                        .child(
                                            div()
                                                .flex_1()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(div().text_size(px(11.0)).text_color(rgb(TEXT_MUTED)).child(tr!("Credit Line")))
                                                .child(self.render_tpl_input(SettingsInputId::TplCredit, &self.tpl_buf.credit, "{agency}", false, cx)),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(div().text_size(px(11.0)).text_color(rgb(TEXT_MUTED)).child(tr!("Source")))
                                                .child(self.render_tpl_input(SettingsInputId::TplSource, &self.tpl_buf.source, "{agency}", false, cx)),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .gap_2()
                                        .child(
                                            div()
                                                .flex_1()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(div().text_size(px(11.0)).text_color(rgb(TEXT_MUTED)).child(tr!("Rights Usage Terms")))
                                                .child(self.render_tpl_input(SettingsInputId::TplRights, &self.tpl_buf.rights_usage_terms, tr!("Editorial use only"), false, cx)),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(div().text_size(px(11.0)).text_color(rgb(TEXT_MUTED)).child(tr!("Caption Writer")))
                                                .child(self.render_tpl_input(SettingsInputId::TplCaptionWriter, &self.tpl_buf.caption_writer, tr!("Writer initials"), false, cx)),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(div().text_size(px(11.0)).text_color(rgb(TEXT_MUTED)).child(tr!("Creator Job Title")))
                                                .child(self.render_tpl_input(SettingsInputId::TplCreatorJobTitle, &self.tpl_buf.creator_job_title, tr!("e.g. Photojournalist"), false, cx)),
                                        ),
                                )
                                // Rating + Color Label overrides
                                .child(
                                    div()
                                        .pt_1()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_1()
                                                .child(div().text_size(px(11.0)).text_color(rgb(TEXT_MUTED)).mr_1().child(tr!("Rating:")))
                                                .child(
                                                    div()
                                                        .id("tpl-rate-keep")
                                                        .px_1p5()
                                                        .py(px(2.0))
                                                        .rounded_sm()
                                                        .bg(if tpl.rating.is_none() { rgb(ACCENT_BLUE) } else { rgb(BG_CARD) })
                                                        .text_size(px(10.0))
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(move |win, _, _, cx| {
                                                            win.app.update(cx, |a, cx| {
                                                                if let Some(t) = a.templates.get_mut(active_idx) {
                                                                    t.rating = None;
                                                                    save_templates(&a.templates);
                                                                    cx.notify();
                                                                }
                                                            });
                                                        }))
                                                        .child(tr!("Keep")),
                                                )
                                                .children((1u8..=5).map(|r| {
                                                    let active = tpl.rating == Some(r);
                                                    div()
                                                        .id(ElementId::Name(SharedString::from(format!("tpl-rate-{r}"))))
                                                        .px_1p5()
                                                        .py(px(2.0))
                                                        .rounded_sm()
                                                        .bg(if active { rgb(0x4a3b14) } else { rgb(BG_CARD) })
                                                        .text_size(px(10.5))
                                                        .text_color(if active { rgb(0xf5b82e) } else { rgb(TEXT_MUTED) })
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(move |win, _, _, cx| {
                                                            win.app.update(cx, |a, cx| {
                                                                if let Some(t) = a.templates.get_mut(active_idx) {
                                                                    t.rating = Some(r);
                                                                    save_templates(&a.templates);
                                                                    cx.notify();
                                                                }
                                                            });
                                                        }))
                                                        .child(format!("{r}★"))
                                                })),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_1()
                                                .child(div().text_size(px(11.0)).text_color(rgb(TEXT_MUTED)).mr_1().child(tr!("Label:")))
                                                .child(
                                                    div()
                                                        .id("tpl-lbl-keep")
                                                        .px_1p5()
                                                        .py(px(2.0))
                                                        .rounded_sm()
                                                        .bg(if tpl.color_label.is_none() { rgb(ACCENT_BLUE) } else { rgb(BG_CARD) })
                                                        .text_size(px(10.0))
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(move |win, _, _, cx| {
                                                            win.app.update(cx, |a, cx| {
                                                                if let Some(t) = a.templates.get_mut(active_idx) {
                                                                    t.color_label = None;
                                                                    save_templates(&a.templates);
                                                                    cx.notify();
                                                                }
                                                            });
                                                        }))
                                                        .child(tr!("Keep")),
                                                )
                                                .children(ColorLabel::ALL.iter().skip(1).copied().map(|col| {
                                                    let active = tpl.color_label == Some(col);
                                                    div()
                                                        .id(ElementId::Name(SharedString::from(format!("tpl-lbl-{col:?}"))))
                                                        .size(px(14.0))
                                                        .rounded_full()
                                                        .bg(rgb(col.rgb_hex()))
                                                        .border_2()
                                                        .border_color(if active { rgb(0xffffff) } else { rgb(BG_GROUP) })
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(move |win, _, _, cx| {
                                                            win.app.update(cx, |a, cx| {
                                                                if let Some(t) = a.templates.get_mut(active_idx) {
                                                                    t.color_label = Some(col);
                                                                    save_templates(&a.templates);
                                                                    cx.notify();
                                                                }
                                                            });
                                                        }))
                                                })),
                                        ),
                                ),
                        ),
                    )
                    // Collapsible Locations Card
                    .child(
                        Self::card_body()
                            .gap_2()
                            .child(
                                div()
                                    .id("tpl-toggle-locs")
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|win, _, _, cx| {
                                        win.tpl_show_locations = !win.tpl_show_locations;
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .child(icons::icon(icons::MAP_PIN, 13.0, ACCENT_BLUE))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(rgb(TEXT_PRIMARY))
                                                    .child(tr!("Locations & GPS Preprogramming")),
                                            )
                                            .when(!self.tpl_buf.gps_lat.value.trim().is_empty() && !self.tpl_buf.gps_lon.value.trim().is_empty(), |row| {
                                                row.child(
                                                    div()
                                                        .px_1p5()
                                                        .py(px(1.0))
                                                        .rounded_sm()
                                                        .bg(rgb(0x1e2e24))
                                                        .text_size(px(9.5))
                                                        .text_color(rgb(0x6ee7b7))
                                                        .child(format!("{}, {}", self.tpl_buf.gps_lat.value.trim(), self.tpl_buf.gps_lon.value.trim())),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(if self.tpl_show_locations {
                                                format!("{} ▴", tr!("Hide"))
                                            } else {
                                                format!("{} ▾", tr!("Expand"))
                                            }),
                                    ),
                            )
                            .when(self.tpl_show_locations, |col| {
                                let has_gps = !self.tpl_buf.gps_lat.value.trim().is_empty()
                                    || !self.tpl_buf.gps_lon.value.trim().is_empty();
                                col.child(Self::hairline())
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .child(div().flex_1().child(self.render_input(
                                                SettingsInputId::TplGeoSearch,
                                                &self.tpl_buf.geo_search,
                                                tr!("Search place / venue or paste lat, lon (Enter)"),
                                                false,
                                                cx,
                                            )))
                                            .child(
                                                div()
                                                    .id("tpl-geo-search-btn")
                                                    .w(px(26.0))
                                                    .h(px(26.0))
                                                    .rounded_sm()
                                                    .bg(rgb(BG_CARD))
                                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                    .border_1()
                                                    .border_color(rgb(BORDER_HAIRLINE))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|win, _, _, cx| {
                                                        let q = win.tpl_buf.geo_search.value.clone();
                                                        win.geocode_template_location(Some(q), cx);
                                                    }))
                                                    .child(icons::icon(icons::SEARCH, 12.0, TEXT_PRIMARY)),
                                            )
                                            .child(div().w(px(92.0)).child(self.render_input(
                                                SettingsInputId::TplGpsLat,
                                                &self.tpl_buf.gps_lat,
                                                tr!("Lat"),
                                                false,
                                                cx,
                                            )))
                                            .child(div().w(px(92.0)).child(self.render_input(
                                                SettingsInputId::TplGpsLon,
                                                &self.tpl_buf.gps_lon,
                                                tr!("Lon"),
                                                false,
                                                cx,
                                            )))
                                            .child(
                                                div()
                                                    .id("tpl-geo-reverse-btn")
                                                    .w(px(26.0))
                                                    .h(px(26.0))
                                                    .rounded_sm()
                                                    .bg(rgb(0x1f3a5c))
                                                    .hover(|s| s.bg(rgb(0x274c78)))
                                                    .border_1()
                                                    .border_color(rgb(ACCENT_BLUE))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|win, _, _, cx| {
                                                        win.geocode_template_location(None, cx);
                                                    }))
                                                    .child(icons::icon(icons::GLOBE_LOCATE, 12.0, 0x93c5fd)),
                                            )
                                            .when(has_gps, |row| {
                                                row.child(
                                                    div()
                                                        .id("tpl-geo-clear-btn")
                                                        .w(px(26.0))
                                                        .h(px(26.0))
                                                        .rounded_sm()
                                                        .bg(rgb(BG_CARD))
                                                        .hover(|s| s.bg(rgb(0x451a1a)))
                                                        .border_1()
                                                        .border_color(rgb(BORDER_HAIRLINE))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(|win, _, _, cx| {
                                                            win.tpl_buf.gps_lat.clear();
                                                            win.tpl_buf.gps_lon.clear();
                                                            win.commit_template_buffers(cx);
                                                            cx.notify();
                                                        }))
                                                        .child(icons::icon(icons::CLOSE_X, 11.0, TEXT_SECONDARY)),
                                                )
                                            }),
                                    )
                                    .child(div().text_size(px(10.5)).text_color(rgb(TEXT_SECONDARY)).child(tr!("Location Created")))
                                    .child(
                                        div()
                                            .flex()
                                            .gap_1p5()
                                            .child(div().flex_1().child(self.render_tpl_input(SettingsInputId::TplLocCreatedSubloc, &self.tpl_buf.loc_created_subloc, tr!("Sublocation / Venue"), false, cx)))
                                            .child(div().flex_1().child(self.render_tpl_input(SettingsInputId::TplLocCreatedCity, &self.tpl_buf.loc_created_city, tr!("City"), false, cx)))
                                            .child(div().w(px(92.0)).child(self.render_tpl_input(SettingsInputId::TplLocCreatedState, &self.tpl_buf.loc_created_state, tr!("State"), false, cx)))
                                            .child(div().flex_1().child(self.render_tpl_input(SettingsInputId::TplLocCreatedCountry, &self.tpl_buf.loc_created_country, tr!("Country"), false, cx)))
                                            .child(div().w(px(58.0)).child(self.render_tpl_input(SettingsInputId::TplLocCreatedCode, &self.tpl_buf.loc_created_code, "ISO", false, cx))),
                                    )
                                    .child(div().text_size(px(10.5)).text_color(rgb(TEXT_SECONDARY)).child(tr!("Location Shown")))
                                    .child(
                                        div()
                                            .flex()
                                            .gap_1p5()
                                            .child(div().flex_1().child(self.render_tpl_input(SettingsInputId::TplLocShownSubloc, &self.tpl_buf.loc_shown_subloc, tr!("Sublocation"), false, cx)))
                                            .child(div().flex_1().child(self.render_tpl_input(SettingsInputId::TplLocShownCity, &self.tpl_buf.loc_shown_city, tr!("City"), false, cx)))
                                            .child(div().w(px(92.0)).child(self.render_tpl_input(SettingsInputId::TplLocShownState, &self.tpl_buf.loc_shown_state, tr!("State"), false, cx)))
                                            .child(div().flex_1().child(self.render_tpl_input(SettingsInputId::TplLocShownCountry, &self.tpl_buf.loc_shown_country, tr!("Country"), false, cx)))
                                            .child(div().w(px(58.0)).child(self.render_tpl_input(SettingsInputId::TplLocShownCode, &self.tpl_buf.loc_shown_code, "ISO", false, cx))),
                                    )
                            }),
                    )
                    // Live Resolved Preview Card
                    .when_some(live_preview, |col, (hl, desc, cpy)| {
                        col.child(
                            div()
                                .p_3()
                                .rounded_lg()
                                .bg(rgb(0x17202b))
                                .border_1()
                                .border_color(rgb(0x284166))
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(0x93c5fd))
                                        .child(tr!("Live Preview (Evaluated on Active Photo)")),
                                )
                                .when(!hl.trim().is_empty(), |c| {
                                    c.child(div().text_xs().font_weight(gpui::FontWeight::MEDIUM).text_color(rgb(TEXT_PRIMARY)).child(tr!("Headline: %@", hl)))
                                })
                                .when(!desc.trim().is_empty(), |c| {
                                    c.child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child(desc))
                                })
                                .when(!cpy.trim().is_empty(), |c| {
                                    c.child(div().text_size(px(11.0)).text_color(rgb(TEXT_MUTED)).child(cpy))
                                }),
                        )
                    })
                    .into_any_element()
            } else {
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_sm()
                    .text_color(rgb(TEXT_MUTED))
                    .child(tr!("Select a template or click '+ New' to create one."))
                    .into_any_element()
            })
            // RIGHT LIVE PREVIEW COLUMN (PR #168)
            .when_some(preview_tpl, |row, tpl| {
                row.child(self.render_template_preview_column(&tpl, cx))
            })
    }

    // -----------------------------------------------------------------------
    // Tab 4: Structured Keywords & Controlled Vocabularies

}

#[cfg(test)]
mod live_reload_tests {
    use super::*;

    #[test]
    fn only_typing_counts_as_an_unsaved_template_edit() {
        let tpl = MetadataTemplate {
            name: "Desk".into(),
            creators: vec!["Kari".into(), "Ola".into()],
            gps_latitude: Some(59.123_456_789),
            ..Default::default()
        };
        let mut bufs = TemplateEditorBuffers::default();
        bufs.load_from(&tpl);
        assert!(!bufs.differs_from(&tpl), "rounded GPS and joined creators are not edits");
        bufs.headline.insert_str("New");
        assert!(bufs.differs_from(&tpl));
        bufs.load_from(&tpl);
        bufs.add_keyword.insert_str("half-typed");
        assert!(bufs.differs_from(&tpl), "an unadded keyword is typing too");
    }
}
