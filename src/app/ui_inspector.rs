use super::*;

impl PhotoApp {
    // -------------------------------------------------------------------------
    // Right Inspector: Metadata Mode (matching Screenshot 1)
    // -------------------------------------------------------------------------

    pub(super) fn render_metadata_inspector(&self, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_metadata_inspector_inner(false, cx)
    }

    pub(super) fn render_metadata_inspector_inner(
        &self,
        review_mode: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let panel_width = if review_mode { 420.0 } else { 332.0 };
        if self.primary_index.is_none() || self.photos.is_empty() {
            return div()
                .id("metadata-inspector-empty")
                .w(px(panel_width))
                .h_full()
                .flex_shrink_0()
                .bg(rgb(0x1b1b1e))
                .border_l_1()
                .border_color(rgb(0x2d2d33))
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(rgb(TEXT_MUTED))
                .child("No image selected")
                .into_any_element();
        }

        let sel_count = self.selected_indices.len();
        let primary_meta = self
            .primary_index
            .and_then(|i| self.photos.get(i))
            .and_then(|e| self.metadata_map.get(&e.path));
        let cur_rating = primary_meta.map(|m| m.rating).unwrap_or(0);
        let cur_rejected = primary_meta.map(|m| m.rejected).unwrap_or(false);
        let cur_color = primary_meta
            .map(|m| m.color_label)
            .unwrap_or(ColorLabel::None);
        let (folder_kws, folder_persons) = self.folder_autocomplete_lists();
        let suggested_kws: Vec<String> = folder_kws
            .into_iter()
            .filter(|k| !self.form.keywords.iter().any(|ek| ek.eq_ignore_ascii_case(k)))
            .take(8)
            .collect();
        let suggested_persons: Vec<String> = folder_persons
            .iter()
            .filter(|p| !self.form.person_shown.iter().any(|ep| ep.eq_ignore_ascii_case(p)))
            .take(8)
            .cloned()
            .collect();
        let live_headline_preview = if self.form.headline.value.contains('{') {
            Some(self.resolve_preview_for_primary(&self.form.headline.value))
        } else {
            None
        };
        let live_desc_preview = if self.form.description.value.contains('{') {
            Some(self.resolve_preview_for_primary(&self.form.description.value))
        } else {
            None
        };

        let field_header = |label: &'static str, var_target: Option<InputFieldId>, cx: &mut Context<Self>| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .mt_1()
                .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child(label))
                .when_some(var_target, |row, target| {
                    row.child(
                        div()
                            .id(ElementId::Name(SharedString::from(format!(
                                "varbtn-{target:?}"
                            ))))
                            .size(px(18.0))
                            .rounded_sm()
                            .flex()
                            .items_center()
                            .justify_center()
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .cursor_pointer()
                            .tooltip(make_tooltip("Insert {variable} token"))
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.variable_target_field = target;
                                app.active_drawer = ActiveDrawer::Variables;
                                cx.notify();
                            }))
                            .child(icons::icon(icons::VARIABLES, 11.5, TEXT_MUTED)),
                    )
                })
        };

        let uploaded_dest = self
            .primary_index
            .and_then(|i| self.photos.get(i))
            .and_then(|e| self.uploaded_tracker.last_destination(&e.file_name))
            .map(str::to_string);
        let c2pa_banner: Option<(String, String)> = self
            .primary_index
            .and_then(|i| self.photos.get(i))
            .and_then(|e| self.technical_map.get(&e.path))
            .filter(|t| t.has_c2pa)
            .map(|t| {
                let mut detail = String::new();
                if let Some(ref generator) = t.c2pa_claim_generator {
                    detail.push_str(generator);
                }
                if let Some(ref author) = t.c2pa_author {
                    if !detail.is_empty() {
                        detail.push_str(" • ");
                    }
                    detail.push_str(author);
                }
                if t.c2pa_edited {
                    if !detail.is_empty() {
                        detail.push_str(" • ");
                    }
                    detail.push_str("Edited manifest");
                }
                if detail.is_empty() {
                    detail.push_str("Signed manifest detected");
                }
                (
                    "C2PA Content Credentials (XMP sidecar protected)".to_string(),
                    detail,
                )
            });

        let active_photo_faces: Vec<(u64, Option<String>, bool)> = self
            .primary_index
            .and_then(|i| self.photos.get(i))
            .map(|entry| {
                let mut rows: Vec<(f32, u64, Option<String>)> = self
                    .face_db
                    .detections
                    .iter()
                    .filter(|d| d.photo_name == entry.file_name)
                    .filter_map(|d| {
                        let c = self.face_db.clusters.iter().find(|x| x.id == d.cluster_id)?;
                        if c.ignored {
                            return None;
                        }
                        Some((d.bbox.x, c.id, c.name.clone()))
                    })
                    .collect();
                rows.sort_by(|a, b| a.0.total_cmp(&b.0));
                let mut seen_cids = HashSet::new();
                rows.into_iter()
                    .filter(|(_, cid, _)| seen_cids.insert(*cid))
                    .map(|(_, cid, name)| {
                        let in_form = name.as_deref().is_some_and(|n| {
                            self.form
                                .person_shown
                                .iter()
                                .any(|p| p.eq_ignore_ascii_case(n))
                        });
                        (cid, name, in_form)
                    })
                    .collect()
            })
            .unwrap_or_default();
        let prioritized_folder_people = self.prioritized_folder_people();
        let active_mission_title: Option<String> = self
            .active_folder_mission_context
            .as_ref()
            .map(|c| c.mission_title.clone())
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                self.current_dir
                    .as_deref()
                    .and_then(|d| self.mission_store.mission_for_folder(d))
                    .map(|m| m.display_title())
            });
        let active_folder_explicit_people: Vec<MissionPerson> = self
            .active_folder_mission_context
            .as_ref()
            .map(|c| c.prioritized_people.clone())
            .or_else(|| {
                self.current_dir
                    .as_deref()
                    .and_then(|d| self.mission_store.mission_for_folder(d))
                    .map(|m| m.prioritized_people.clone())
            })
            .unwrap_or_default();
        let add_person_focused = self.active_input == Some(InputFieldId::AddPerson);
        let add_person_query = self.form.add_person.value.trim();
        let person_shown_suggestions: Vec<PrioritizedSuggestion> =
            if add_person_focused || !add_person_query.is_empty() || !prioritized_folder_people.is_empty() {
                let prioritized_pairs: Vec<(String, Option<String>)> = prioritized_folder_people
                    .iter()
                    .map(|(p, src)| (p.name.clone(), Some((*src).to_string())))
                    .collect();
                let mut other_people: Vec<String> = self.structured_person_shown.all_searchable_names();
                for kp in &self.known_people.people {
                    other_people.push(kp.name.clone());
                }
                for fp in &folder_persons {
                    other_people.push(fp.clone());
                }
                let excl: HashSet<String> = self
                    .form
                    .person_shown
                    .iter()
                    .map(|p| normalize_person_key(p))
                    .collect();
                prioritized_suggestions(
                    add_person_query,
                    &prioritized_pairs,
                    &other_people,
                    &excl,
                    &HashSet::new(),
                    12,
                )
            } else {
                Vec::new()
            };
        let quick_editor_suggestions: Vec<(String, bool)> = if self.show_folder_people_editor
            && self.active_input == Some(InputFieldId::FolderQuickAddPerson)
            && !self.folder_quick_add_person_buf.value.trim().is_empty()
        {
            let q = self.folder_quick_add_person_buf.value.trim().to_lowercase();
            let existing_keys: HashSet<String> = active_folder_explicit_people
                .iter()
                .map(|p| normalize_person_key(&p.name))
                .collect();
            let mut out: Vec<(String, bool)> = Vec::new();
            for label in self.structured_person_shown.all_searchable_category_labels() {
                if label.to_lowercase().contains(&q) {
                    out.push((label, true));
                    if out.len() >= 4 {
                        break;
                    }
                }
            }
            for name in self.structured_person_shown.all_searchable_names() {
                let norm = normalize_person_key(&name);
                if !existing_keys.contains(&norm)
                    && norm.contains(&q)
                    && !out.iter().any(|(s, _)| s.eq_ignore_ascii_case(&name))
                {
                    out.push((name, false));
                    if out.len() >= 8 {
                        break;
                    }
                }
            }
            for kp in &self.known_people.people {
                let norm = normalize_person_key(&kp.name);
                if !existing_keys.contains(&norm)
                    && norm.contains(&q)
                    && !out.iter().any(|(s, _)| s.eq_ignore_ascii_case(&kp.name))
                {
                    out.push((kp.name.clone(), false));
                    if out.len() >= 10 {
                        break;
                    }
                }
            }
            out
        } else {
            Vec::new()
        };

        let tools_pop = self.toolbar_popover == ToolbarPopover::InspectorTools;
        let tools_bounds = self.inspector_tools_btn_bounds.clone();

        div()
            .id("metadata-inspector")
            .w(px(panel_width))
            .h_full()
            .flex_shrink_0()
            .bg(rgb(BG_SIDEBAR))
            .border_l_1()
            .border_color(rgb(BORDER_SUBTLE))
            .overflow_y_scroll()
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
        // Top bar: Star rating + Reject + Color label dots + compact C2PA/Delivered badges (hidden in Review mode where Status Bar owns rating/label)
            .when_some(
                self.primary_index
                    .and_then(|i| self.photos.get(i))
                    .and_then(|e| {
                        crate::voice_memo::discover_same_stem_wav(&e.path)
                            .map(|wav| (e.path.clone(), wav))
                    }),
                |col, (photo_path, wav_path)| {
                    let wav_name = wav_path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("memo.wav")
                        .to_string();
                    let linked = crate::voice_memo::voice_memo_record_path(&photo_path)
                        .is_some_and(|p| p.is_file());
                    let p_play = wav_path.clone();
                    let p_tx_photo = photo_path.clone();
                    let p_tx_wav = wav_path.clone();
                    let p_link_photo = photo_path.clone();
                    let p_link_wav = wav_path;
                    col.child(
                        div()
                            .p_1p5()
                            .rounded_sm()
                            .bg(rgb(0x1d2530))
                            .border_1()
                            .border_color(rgb(0x2f435e))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(rgb(0x93c5fd))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(format!(
                                        "Voice Memo: {wav_name}{}",
                                        if linked { " ✓" } else { "" }
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        div()
                                            .id("btn-vm-play")
                                            .px_1p5()
                                            .py(px(1.5))
                                            .rounded_sm()
                                            .bg(rgb(0x253858))
                                            .hover(|s| s.bg(rgb(0x2e456e)))
                                            .text_size(px(9.5))
                                            .text_color(rgb(0xffffff))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                match crate::voice_memo::spawn_voice_memo_playback(&p_play) {
                                                    Ok(_) => {
                                                        app.status_message = format!("Playing {wav_name}…");
                                                    }
                                                    Err(e) => {
                                                        app.status_message = format!("Voice playback: {e}");
                                                    }
                                                }
                                                cx.notify();
                                            }))
                                            .child("Play"),
                                    )
                                    .child(
                                        div()
                                            .id("btn-vm-transcribe")
                                            .px_1p5()
                                            .py(px(1.5))
                                            .rounded_sm()
                                            .bg(rgb(0x1d4ed8))
                                            .hover(|s| s.bg(rgb(0x2563eb)))
                                            .text_size(px(9.5))
                                            .text_color(rgb(0xffffff))
                                            .cursor_pointer()
                                            .tooltip(make_tooltip(
                                                "Transcribe WAV via FFmpeg Whisper + Silero VAD",
                                            ))
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                app.transcribe_single_voice_memo(
                                                    p_tx_photo.clone(),
                                                    p_tx_wav.clone(),
                                                    cx,
                                                );
                                            }))
                                            .child("Whisper"),
                                    )
                                    .child(
                                        div()
                                            .id("btn-vm-batch")
                                            .px_1p5()
                                            .py(px(1.5))
                                            .rounded_sm()
                                            .bg(rgb(0x272730))
                                            .hover(|s| s.bg(rgb(0x343440)))
                                            .text_size(px(9.5))
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .cursor_pointer()
                                            .tooltip(make_tooltip("Open Batch Folder Transcription"))
                                            .on_click(cx.listener(|app, _, _, cx| {
                                                app.open_voice_transcription_modal(cx);
                                            }))
                                            .child("Batch"),
                                    )
                                    .when(!linked, |r| {
                                        r.child(
                                            div()
                                                .id("btn-vm-link")
                                                .px_1p5()
                                                .py(px(1.5))
                                                .rounded_sm()
                                                .bg(rgb(0x14532d))
                                                .hover(|s| s.bg(rgb(0x166534)))
                                                .text_size(px(9.5))
                                                .text_color(rgb(0xffffff))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |app, _, _, cx| {
                                                    match crate::voice_memo::associate_voice_memo(
                                                        &p_link_photo,
                                                        &p_link_wav,
                                                    ) {
                                                        Ok(rec) => {
                                                            app.status_message = format!(
                                                                "Linked {} (SHA-256 verified)",
                                                                rec.audio_file_name
                                                            );
                                                        }
                                                        Err(e) => {
                                                            app.status_message =
                                                                format!("Link voice memo failed: {e}");
                                                        }
                                                    }
                                                    cx.notify();
                                                }))
                                                .child("Link"),
                                        )
                                    }),
                            ),
                    )
                },
            )
            .when(!review_mode, |col| {
                col.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .pb_2()
                        .border_b_1()
                        .border_color(rgb(BORDER_SUBTLE))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(2.0))
                                .children((1u8..=5).map(|star| {
                                    let lit = cur_rating >= star;
                                    div()
                                        .id(ElementId::Name(SharedString::from(format!(
                                            "set-star-{star}"
                                        ))))
                                        .size(px(16.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .tooltip(make_tooltip(format!("Set {star}-star rating ({star})")))
                                        .on_click(cx.listener(move |app, _, window, cx| {
                                            app.set_rating_for_selection(star, window, cx);
                                        }))
                                        .child(icons::icon(
                                            if lit {
                                                icons::STAR_FILLED
                                            } else {
                                                icons::STAR_OUTLINE
                                            },
                                            12.5,
                                            if lit { ACCENT_STAR } else { TEXT_MUTED },
                                        ))
                                }))
                                .when_some(uploaded_dest.clone(), |row, dest_name| {
                                    row.child(
                                        div()
                                            .id("insp-delivered-badge")
                                            .ml_1()
                                            .size(px(16.0))
                                            .rounded_full()
                                            .bg(rgb(0x1b2d4a))
                                            .border_1()
                                            .border_color(rgb(ACCENT_BLUE))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .tooltip(make_tooltip(format!("Delivered to {dest_name}")))
                                            .child(icons::icon(icons::CHECK, 9.5, 0x60a5fa)),
                                    )
                                })
                                .when_some(c2pa_banner.clone(), |row, (title, detail)| {
                                    row.child(
                                        div()
                                            .id("insp-c2pa-badge")
                                            .ml_1()
                                            .px(px(4.0))
                                            .py(px(0.5))
                                            .rounded_sm()
                                            .bg(rgb(0x123234))
                                            .border_1()
                                            .border_color(rgb(0x14b8a6))
                                            .text_size(px(9.0))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(0x99f6e4))
                                            .cursor_pointer()
                                            .tooltip(make_tooltip(format!("{title} — {detail} (click to inspect)")))
                                            .on_click(cx.listener(|app, _, _, cx| {
                                                app.show_c2pa_detail_modal = true;
                                                cx.notify();
                                            }))
                                            .child("CR"),
                                    )
                                })
                                .child(
                                    div()
                                        .id("btn-insp-ai-desc")
                                        .ml_1()
                                        .px_1p5()
                                        .py(px(1.0))
                                        .rounded_sm()
                                        .bg(rgb(0x23334c))
                                        .border_1()
                                        .border_color(rgb(ACCENT_BLUE))
                                        .text_size(px(9.5))
                                        .text_color(rgb(0x93c5fd))
                                        .cursor_pointer()
                                        .tooltip(make_tooltip(
                                            "Open Local AI Description Assistant (VLM caption & headline draft)",
                                        ))
                                        .on_click(cx.listener(|app, _, _, cx| {
                                            app.open_description_assistant(cx);
                                        }))
                                        .child("AI Draft"),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    div()
                                        .id("btn-meta-reject")
                                        .size(px(18.0))
                                        .rounded_sm()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .bg(if cur_rejected {
                                            rgb(0x991b1b)
                                        } else {
                                            rgb(BG_CARD)
                                        })
                                        .border_1()
                                        .border_color(if cur_rejected {
                                            rgb(0xe5484d)
                                        } else {
                                            rgb(BORDER_SUBTLE)
                                        })
                                        .tooltip(make_tooltip(if cur_rejected {
                                            "Clear Reject flag (X)"
                                        } else {
                                            "Reject photo (X)"
                                        }))
                                        .on_click(cx.listener(|app, _, window, cx| {
                                            app.toggle_reject_for_selection(window, cx);
                                        }))
                                        .child(icons::icon(
                                            icons::CLOSE_X,
                                            10.0,
                                            if cur_rejected { 0xffffff } else { TEXT_MUTED },
                                        )),
                                )
                                .children(ColorLabel::ALL.iter().skip(1).copied().map(|col| {
                                    let active = cur_color == col;
                                    div()
                                        .id(ElementId::Name(SharedString::from(format!(
                                            "set-col-{col:?}"
                                        ))))
                                        .size(px(11.5))
                                        .rounded_full()
                                        .bg(rgb(col.rgb_hex()))
                                        .border_2()
                                        .border_color(if active {
                                            rgb(0xffffff)
                                        } else {
                                            rgb(BG_SIDEBAR)
                                        })
                                        .cursor_pointer()
                                        .tooltip(make_tooltip(format!("Label: {}", col.display_name())))
                                        .on_click(cx.listener(move |app, _, window, cx| {
                                            app.set_color_for_selection(col, window, cx);
                                        }))
                                })),
                        ),
                )
            })
            // Unified Save + Copy/Paste + Tools ▾ Row (consolidating 2 stacked rows into 1 clean bar)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .when(!review_mode, |row| {
                        row.child(
                            div()
                                .id("btn-apply-meta")
                                .flex_1()
                                .h(px(26.0))
                                .px_2()
                                .rounded_sm()
                                .bg(if self.form.dirty || sel_count > 1 {
                                    rgb(ACCENT_BLUE)
                                } else {
                                    rgb(BG_CARD)
                                })
                                .border_1()
                                .border_color(if self.form.dirty || sel_count > 1 {
                                    rgb(ACCENT_BLUE)
                                } else {
                                    rgb(BORDER_SUBTLE)
                                })
                                .text_xs()
                                .text_color(rgb(0xffffff))
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap_1()
                                .cursor_pointer()
                                .tooltip(make_tooltip(if sel_count > 1 {
                                    format!(
                                        "Batch mode ({sel_count} photos): only edited fields & added/removed tags apply to all selected (⌘S)"
                                    )
                                } else {
                                    "Save IPTC / XMP metadata (⌘S)".to_string()
                                }))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.apply_form_to_selection(false, cx);
                                }))
                                .child(icons::icon(icons::CHECK, 12.0, 0xffffff))
                                .child(if sel_count > 1 {
                                    format!("Apply ({sel_count})")
                                } else if self.form.dirty {
                                    "Save *".to_string()
                                } else {
                                    "Save".to_string()
                                }),
                        )
                    })
                    .when(review_mode, |row| {
                        row.child(
                            div()
                                .flex_1()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(TEXT_SECONDARY))
                                        .child("IPTC METADATA"),
                                )
                                .when_some(c2pa_banner.clone(), |r, (title, detail)| {
                                    r.child(
                                        div()
                                            .id("rev-c2pa-badge")
                                            .px(px(4.0))
                                            .py(px(0.5))
                                            .rounded_sm()
                                            .bg(rgb(0x123234))
                                            .border_1()
                                            .border_color(rgb(0x14b8a6))
                                            .text_size(px(9.0))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(0x99f6e4))
                                            .cursor_pointer()
                                            .tooltip(make_tooltip(format!("{title} — {detail} (click to inspect)")))
                                            .on_click(cx.listener(|app, _, _, cx| {
                                                app.show_c2pa_detail_modal = true;
                                                cx.notify();
                                            }))
                                            .child("CR"),
                                    )
                                })
                                .child(
                                    div()
                                        .id("btn-insp-ai-desc")
                                        .ml_1()
                                        .px_1p5()
                                        .py(px(1.0))
                                        .rounded_sm()
                                        .bg(rgb(0x23334c))
                                        .border_1()
                                        .border_color(rgb(ACCENT_BLUE))
                                        .text_size(px(9.5))
                                        .text_color(rgb(0x93c5fd))
                                        .cursor_pointer()
                                        .tooltip(make_tooltip(
                                            "Open Local AI Description Assistant (VLM caption & headline draft)",
                                        ))
                                        .on_click(cx.listener(|app, _, _, cx| {
                                            app.open_description_assistant(cx);
                                        }))
                                        .child("AI Draft"),
                                ),
                        )
                    })
                    .child(
                        div()
                            .id("btn-expand-vars")
                            .size(px(26.0))
                            .rounded_sm()
                            .bg(rgb(BG_CARD))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .tooltip(make_tooltip("Expand {variables} & Save (⇧⌘S)"))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.apply_form_to_selection(true, cx);
                            }))
                            .child(icons::icon(icons::VARIABLES, 13.0, TEXT_PRIMARY)),
                    )
                    .child(
                        div()
                            .id("btn-copy-meta")
                            .size(px(26.0))
                            .rounded_sm()
                            .bg(rgb(BG_CARD))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .tooltip(make_tooltip("Copy IPTC Metadata (⌘C)"))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.copied_metadata = Some(app.form.to_snapshot_metadata());
                                app.status_message = "Copied metadata to clipboard".to_string();
                                cx.notify();
                            }))
                            .child(icons::icon(icons::COPY, 13.0, TEXT_SECONDARY)),
                    )
                    .when(self.copied_metadata.is_some(), |row| {
                        row.child(
                            div()
                                .id("btn-paste-meta")
                                .size(px(26.0))
                                .rounded_sm()
                                .bg(rgb(BG_CARD))
                                .border_1()
                                .border_color(rgb(ACCENT_GREEN))
                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .tooltip(make_tooltip("Paste Metadata to Selection (⌘V)"))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.paste_copied_metadata_to_selection(cx);
                                }))
                                .child(icons::icon(icons::PASTE, 13.0, ACCENT_GREEN)),
                        )
                    })
                    .when(!review_mode, |row| {
                        row.child(
                            div()
                                .id("btn-open-caption-desk")
                                .size(px(26.0))
                                .rounded_sm()
                                .bg(rgb(BG_CARD))
                                .border_1()
                                .border_color(rgb(BORDER_SUBTLE))
                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .tooltip(make_tooltip("Open Review / Caption Desk"))
                                .on_click(cx.listener(|app, _, window, cx| {
                                    if let Some(idx) = app.primary_index {
                                        app.open_in_caption(idx, window, cx);
                                    }
                                }))
                                .child(icons::icon(icons::PEN_LINE, 12.5, 0x93c5fd)),
                        )
                    })
                    .child(
                        div()
                            .id("insp-tools-menu")
                            .relative()
                            .h(px(26.0))
                            .px_1p5()
                            .rounded_sm()
                            .bg(if tools_pop {
                                rgb(0x253858)
                            } else {
                                rgb(BG_CARD)
                            })
                            .border_1()
                            .border_color(if tools_pop {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(BORDER_SUBTLE)
                            })
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .flex()
                            .items_center()
                            .gap(px(3.0))
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .cursor_pointer()
                            .tooltip(make_tooltip(
                                "Metadata Tools (Templates, Structured Keywords, Import, Find & Replace, Revert)",
                            ))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.toolbar_popover =
                                    if app.toolbar_popover == ToolbarPopover::InspectorTools {
                                        ToolbarPopover::None
                                    } else {
                                        ToolbarPopover::InspectorTools
                                    };
                                cx.notify();
                            }))
                            .child(
                                canvas(
                                    move |bounds, _, _| {
                                        tools_bounds.set(bounds);
                                    },
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            )
                            .child(icons::icon(icons::TEMPLATES, 12.0, TEXT_SECONDARY))
                            .child(icons::icon(icons::CHEVRON_DOWN, 9.0, TEXT_MUTED)),
                    ),
            )
            // Faces-in-Selected-Image strip (L→R; click to tag into Person Shown or name)
            .when(!active_photo_faces.is_empty(), |col| {
                col.child(
                    div()
                        .p_1p5()
                        .rounded_md()
                        .bg(rgb(0x1f1f26))
                        .border_1()
                        .border_color(rgb(0x2e2e3a))
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .text_size(px(10.0))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(TEXT_SECONDARY))
                                        .child(icons::icon(icons::FACE_SCAN, 11.0, 0x93c5fd))
                                        .child(format!(
                                            "FACES IN PHOTO ({})",
                                            active_photo_faces.len()
                                        )),
                                )
                                .child(
                                    div()
                                        .text_size(px(9.5))
                                        .text_color(rgb(TEXT_MUTED))
                                        .child("L → R"),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap_1()
                                .children(active_photo_faces.into_iter().map(
                                    |(cid, name_opt, in_form)| {
                                        let av = self.face_avatars.get(&cid).cloned();
                                        let label = name_opt
                                            .clone()
                                            .unwrap_or_else(|| format!("Unnamed #{cid}"));
                                        let name_click = name_opt.clone();
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "insp-face-{cid}"
                                            ))))
                                            .px_1p5()
                                            .py(px(2.0))
                                            .rounded_full()
                                            .bg(if in_form {
                                                rgb(0x1c3528)
                                            } else if name_opt.is_some() {
                                                rgb(0x242a3a)
                                            } else {
                                                rgb(BG_CARD)
                                            })
                                            .border_1()
                                            .border_color(if in_form {
                                                rgb(ACCENT_GREEN)
                                            } else if name_opt.is_some() {
                                                rgb(0x3a527a)
                                            } else {
                                                rgb(BORDER_SUBTLE)
                                            })
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .text_size(px(10.5))
                                            .text_color(if in_form {
                                                rgb(0x86efac)
                                            } else if name_opt.is_some() {
                                                rgb(TEXT_PRIMARY)
                                            } else {
                                                rgb(TEXT_MUTED)
                                            })
                                            .cursor_pointer()
                                            .tooltip(make_tooltip(if in_form {
                                                "Already in Person Shown"
                                            } else if name_opt.is_some() {
                                                "Click to add to Person Shown"
                                            } else {
                                                "Click to name this face group"
                                            }))
                                            .on_click(cx.listener(move |app, _, window, cx| {
                                                if let Some(ref nm) = name_click {
                                                    app.form.add_person_in_form(nm);
                                                    cx.notify();
                                                } else {
                                                    app.open_expanded_face_view(
                                                        Some(cid),
                                                        window,
                                                        cx,
                                                    );
                                                    app.face_rename_buf.set_value("");
                                                    app.active_input = Some(
                                                        InputFieldId::RenameFaceCluster(cid),
                                                    );
                                                    cx.notify();
                                                }
                                            }))
                                            .when_some(av, |row, img_arc| {
                                                row.child(
                                                    div()
                                                        .size(px(14.0))
                                                        .rounded_full()
                                                        .overflow_hidden()
                                                        .flex_shrink_0()
                                                        .child(
                                                            img(img_arc)
                                                                .size_full()
                                                                .object_fit(ObjectFit::Cover),
                                                        ),
                                                )
                                            })
                                            .child(if in_form {
                                                format!("✓ {label}")
                                            } else if name_opt.is_some() {
                                                format!("+ {label}")
                                            } else {
                                                label
                                            })
                                    },
                                )),
                        ),
                )
            })
            // Headline
            .child(field_header("Headline", Some(InputFieldId::Headline), cx))
            .child(self.render_text_box(
                InputFieldId::Headline,
                &self.form.headline,
                "Enter headline",
                false,
                cx,
            ))
            .when_some(live_headline_preview, |col, resolved| {
                col.child(
                    div()
                        .px_2()
                        .py(px(3.0))
                        .rounded_sm()
                        .bg(rgb(0x182234))
                        .border_1()
                        .border_color(rgb(0x283e63))
                        .text_xs()
                        .text_color(rgb(0xbfdbfe))
                        .child(format!("Preview: {resolved}")),
                )
            })
            // Description
            .child(field_header(
                "Description",
                Some(InputFieldId::Description),
                cx,
            ))
            .child(self.render_text_box(
                InputFieldId::Description,
                &self.form.description,
                "{dateCaptured:YYYY-MM-DD}, {city}: {personsLeftToRight}",
                true,
                cx,
            ))
            .when_some(live_desc_preview, |col, resolved| {
                col.child(
                    div()
                        .px_2()
                        .py(px(3.0))
                        .rounded_sm()
                        .bg(rgb(0x182234))
                        .border_1()
                        .border_color(rgb(0x283e63))
                        .text_xs()
                        .text_color(rgb(0xbfdbfe))
                        .child(format!("Preview: {resolved}")),
                )
            })
            // Keywords chips + add input
            .child(field_header("Keywords", None, cx))
            .when(!self.form.keywords.is_empty(), |col| {
                col.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .children(self.form.keywords.iter().enumerate().map(|(i, kw)| {
                            let kw_rm = kw.clone();
                            div()
                                .max_w_full()
                                .min_w_0()
                                .px_2()
                                .py(px(2.0))
                                .rounded_full()
                                .bg(rgb(BG_CARD))
                                .border_1()
                                .border_color(rgb(BORDER_SUBTLE))
                                .flex()
                                .items_center()
                                .gap_1()
                                .text_xs()
                                .text_color(rgb(TEXT_PRIMARY))
                                .child(
                                    div()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .child(kw.clone()),
                                )
                                .child(
                                    div()
                                        .id(ElementId::Name(SharedString::from(format!(
                                            "rm-kw-{i}"
                                        ))))
                                        .flex_shrink_0()
                                        .text_color(rgb(TEXT_MUTED))
                                        .hover(|s| s.text_color(rgb(0xe5484d)))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |app, _, _, cx| {
                                            app.form.remove_keyword_in_form(&kw_rm);
                                            cx.notify();
                                        }))
                                        .child("×"),
                                )
                        })),
                )
            })
            // Multi-select partial keywords (present on some selected photos — click to promote to all)
            .when(self.form.is_multi && !self.form.partial_keywords.is_empty(), |col| {
                col.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .children(self.form.partial_keywords.iter().enumerate().map(
                            |(i, (kw, cnt))| {
                                let kw_prom = kw.clone();
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "prom-kw-{i}"
                                    ))))
                                    .max_w_full()
                                    .min_w_0()
                                    .px_1p5()
                                    .py(px(1.5))
                                    .rounded_full()
                                    .bg(rgb(0x211e18))
                                    .border_1()
                                    .border_color(rgb(0x5c4b2c))
                                    .hover(|s| {
                                        s.bg(rgb(0x2d281f)).border_color(rgb(ACCENT_ORANGE))
                                    })
                                    .text_size(px(10.5))
                                    .text_color(rgb(0xfdba74))
                                    .cursor_pointer()
                                    .tooltip(make_tooltip(format!(
                                        "Present on {cnt}/{sel_count} selected photos — click to apply to all"
                                    )))
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        app.form.promote_partial_keyword(&kw_prom);
                                        cx.notify();
                                    }))
                                    .child(format!("+ {kw} ({cnt}/{sel_count})"))
                            },
                        )),
                )
            })
            .child(self.render_text_box(
                InputFieldId::AddKeyword,
                &self.form.add_keyword,
                "Add keyword (press Enter)",
                false,
                cx,
            ))
            .when(!self.form.add_keyword.value.trim().is_empty(), |col| {
                let struct_hits: Vec<FlattenedKeywordEntry> = search_structured_keywords(
                    &self.structured_keyword_lists,
                    self.form.add_keyword.value.trim(),
                    6,
                )
                .into_iter()
                .filter(|e| {
                    !self
                        .form
                        .keywords
                        .iter()
                        .any(|ek| ek.eq_ignore_ascii_case(&e.name))
                })
                .collect();
                col.when(!struct_hits.is_empty(), |c| {
                    c.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .children(struct_hits.into_iter().enumerate().map(|(i, entry)| {
                                let label = entry.display_path();
                                let list_name = entry.list_name.clone();
                                let entry_apply = entry.clone();
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "struct-sug-kw-{i}"
                                    ))))
                                    .px_1p5()
                                    .py(px(1.0))
                                    .rounded_full()
                                    .bg(rgb(0x1b2940))
                                    .border_1()
                                    .border_color(rgb(0x36507a))
                                    .hover(|s| s.bg(rgb(0x253959)))
                                    .text_size(px(10.5))
                                    .text_color(rgb(0xbfdbfe))
                                    .cursor_pointer()
                                    .tooltip(make_tooltip(format!("From {list_name}: {label}")))
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        for tag in entry_apply.resolved_tags(
                                            app.include_parent_keyword,
                                            app.include_keyword_synonyms,
                                        ) {
                                            app.form.add_keyword_in_form(&tag);
                                        }
                                        app.form.add_keyword.clear();
                                        cx.notify();
                                    }))
                                    .child(format!("+ {label}"))
                            })),
                    )
                })
            })
            .when(!suggested_kws.is_empty(), |col| {
                col.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .children(suggested_kws.iter().enumerate().map(|(i, skw)| {
                            let skw_add = skw.clone();
                            div()
                                .id(ElementId::Name(SharedString::from(format!("sug-kw-{i}"))))
                                .px_1p5()
                                .py(px(1.0))
                                .rounded_full()
                                .bg(rgb(0x1f232b))
                                .border_1()
                                .border_color(rgb(0x2e3542))
                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                .text_xs()
                                .text_color(rgb(TEXT_SECONDARY))
                                .cursor_pointer()
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    app.form.add_keyword_in_form(&skw_add);
                                    cx.notify();
                                }))
                                .child(format!("+ {skw}"))
                        })),
                )
            })
            // Person Shown chips + add input + Priority People editor & Team Manager buttons
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .mt_1()
                    .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child("Person Shown"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .id("btn-insp-folder-people")
                                    .px_1p5()
                                    .py(px(1.0))
                                    .rounded_sm()
                                    .bg(if self.show_folder_people_editor {
                                        rgb(0x283a56)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .border_1()
                                    .border_color(if self.show_folder_people_editor {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                    .text_size(px(10.0))
                                    .text_color(rgb(0xbfdbfe))
                                    .cursor_pointer()
                                    .tooltip(make_tooltip(
                                        "Edit prioritized people for this folder / linked mission",
                                    ))
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.show_folder_people_editor =
                                            !app.show_folder_people_editor;
                                        cx.notify();
                                    }))
                                    .child(if active_folder_explicit_people.is_empty() {
                                        "Priority".to_string()
                                    } else {
                                        format!("Priority ({})", active_folder_explicit_people.len())
                                    }),
                            )
                            .child(
                                div()
                                    .id("btn-insp-open-teams")
                                    .px_1p5()
                                    .py(px(1.0))
                                    .rounded_sm()
                                    .bg(if self.active_drawer == ActiveDrawer::Teams {
                                        rgb(0x283a56)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                    .text_size(px(10.0))
                                    .text_color(rgb(0x93c5fd))
                                    .cursor_pointer()
                                    .tooltip(make_tooltip("Open Team Manager & Rosters (Shift+T)"))
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.active_drawer = if app.active_drawer == ActiveDrawer::Teams {
                                            ActiveDrawer::None
                                        } else {
                                            ActiveDrawer::Teams
                                        };
                                        cx.notify();
                                    }))
                                    .child(if self.team_store.active_team_ids.is_empty() {
                                        "Teams".to_string()
                                    } else {
                                        format!("Teams ({})", self.team_store.active_team_ids.len())
                                    }),
                            ),
                    ),
            )
            // Inline Folder Priority People quick editor (synced two-way with linked Mission)
            .when(self.show_folder_people_editor, |col| {
                let buckets = group_mission_people_by_category(&active_folder_explicit_people);
                let title_label = active_mission_title
                    .as_deref()
                    .map(|t| format!("Mission priority · {t}"))
                    .unwrap_or_else(|| "Folder Priority People".to_string());
                let has_undo = self.folder_quick_people_undo.is_some();
                let has_any = !active_folder_explicit_people.is_empty();
                let owner_for_clear = self
                    .active_folder_mission_owner
                    .clone()
                    .or_else(|| self.current_dir.clone());
                let owner_for_undo = owner_for_clear.clone();
                let owner_for_rm = owner_for_clear.clone();
                let existing_people_clone = active_folder_explicit_people.clone();

                col.child(
                    div()
                        .w_full()
                        .p_2()
                        .rounded_md()
                        .bg(rgb(0x161b24))
                        .border_1()
                        .border_color(rgb(0x2b3c58))
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_1()
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .text_size(px(10.0))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(0x93c5fd))
                                        .child(title_label),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .when(has_undo, |r| {
                                            let owner_u = owner_for_undo.clone();
                                            r.child(
                                                div()
                                                    .id("btn-insp-fp-undo")
                                                    .px_1p5()
                                                    .py(px(1.0))
                                                    .rounded_sm()
                                                    .bg(rgb(BG_CARD))
                                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                    .text_size(px(9.5))
                                                    .text_color(rgb(0x93c5fd))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |app, _, _, cx| {
                                                        if let (Some(owner), Some(prev)) = (
                                                            owner_u.clone(),
                                                            app.folder_quick_people_undo.take(),
                                                        ) {
                                                            app.commit_active_folder_people(
                                                                owner, prev, false, cx,
                                                            );
                                                        }
                                                    }))
                                                    .child("Undo"),
                                            )
                                        })
                                        .when(has_any, |r| {
                                            let owner_c = owner_for_clear.clone();
                                            r.child(
                                                div()
                                                    .id("btn-insp-fp-clear")
                                                    .px_1p5()
                                                    .py(px(1.0))
                                                    .rounded_sm()
                                                    .bg(rgb(0x3a1d24))
                                                    .hover(|s| s.bg(rgb(0x52222c)))
                                                    .text_size(px(9.5))
                                                    .text_color(rgb(0xfca5a5))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |app, _, _, cx| {
                                                        if let Some(owner) = owner_c.clone() {
                                                            app.commit_active_folder_people(
                                                                owner,
                                                                Vec::new(),
                                                                true,
                                                                cx,
                                                            );
                                                        }
                                                    }))
                                                    .child("Clear"),
                                            )
                                        }),
                                ),
                        )
                        .child(self.render_text_box(
                            InputFieldId::FolderQuickAddPerson,
                            &self.folder_quick_add_person_buf,
                            "Add person or SPS category (Enter)…",
                            false,
                            cx,
                        ))
                        .when(!quick_editor_suggestions.is_empty(), |box_col| {
                            box_col.child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_1()
                                    .children(quick_editor_suggestions.into_iter().enumerate().map(
                                        |(i, (val, is_cat))| {
                                            let val_add = val.clone();
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "insp-fp-sug-{i}"
                                                ))))
                                                .px_1p5()
                                                .py(px(1.5))
                                                .rounded_full()
                                                .bg(if is_cat {
                                                    rgb(0x1f3629)
                                                } else {
                                                    rgb(0x1f2b3f)
                                                })
                                                .border_1()
                                                .border_color(if is_cat {
                                                    rgb(0x2f6b47)
                                                } else {
                                                    rgb(0x36507a)
                                                })
                                                .hover(|s| s.bg(rgb(0x2a3b57)))
                                                .text_size(px(10.0))
                                                .text_color(if is_cat {
                                                    rgb(0x86efac)
                                                } else {
                                                    rgb(0xbfdbfe)
                                                })
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |app, _, _, cx| {
                                                    app.add_person_or_category_to_active_folder(
                                                        &val_add, cx,
                                                    );
                                                    app.folder_quick_add_person_buf.clear();
                                                    cx.notify();
                                                }))
                                                .child(format!("+ {val}"))
                                        },
                                    )),
                            )
                        })
                        .when(buckets.is_empty(), |box_col| {
                            box_col.child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(rgb(TEXT_MUTED))
                                    .child("No prioritized people yet — add names or Structured Person Shown categories above."),
                            )
                        })
                        .children(buckets.into_iter().enumerate().map(|(bi, bucket)| {
                            let visible_limit = 20usize;
                            let total = bucket.people.len();
                            let bkey = bucket.key.clone();
                            let expanded_all = self.folder_expanded_categories.contains(&bkey);
                            let show_cnt = if expanded_all {
                                total
                            } else {
                                total.min(visible_limit)
                            };
                            let hidden = total.saturating_sub(show_cnt);
                            let owner_rm = owner_for_rm.clone();
                            let existing_for_bucket = existing_people_clone.clone();
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_size(px(9.5))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(rgb(TEXT_MUTED))
                                        .child(format!("{} ({total})", bucket.title)),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .gap_1()
                                        .children(
                                            bucket
                                                .people
                                                .into_iter()
                                                .take(show_cnt)
                                                .enumerate()
                                                .map(|(pi, person)| {
                                                    let pkey = normalize_person_key(&person.name);
                                                    let owner_p = owner_rm.clone();
                                                    let all_p = existing_for_bucket.clone();
                                                    div()
                                                        .px_1p5()
                                                        .py(px(1.5))
                                                        .rounded_full()
                                                        .bg(rgb(0x1b2940))
                                                        .border_1()
                                                        .border_color(rgb(0x36507a))
                                                        .flex()
                                                        .items_center()
                                                        .gap_1()
                                                        .text_size(px(10.0))
                                                        .text_color(rgb(0xbfdbfe))
                                                        .child(person.name)
                                                        .child(
                                                            div()
                                                                .id(ElementId::Name(
                                                                    SharedString::from(format!(
                                                                        "insp-fp-rm-{bi}-{pi}"
                                                                    )),
                                                                ))
                                                                .text_color(rgb(TEXT_MUTED))
                                                                .hover(|s| {
                                                                    s.text_color(rgb(0xe5484d))
                                                                })
                                                                .cursor_pointer()
                                                                .on_click(cx.listener(
                                                                    move |app, _, _, cx| {
                                                                        if let Some(owner) =
                                                                            owner_p.clone()
                                                                        {
                                                                            let next: Vec<
                                                                                MissionPerson,
                                                                            > = all_p
                                                                                .iter()
                                                                                .filter(|x| {
                                                                                    normalize_person_key(
                                                                                        &x.name,
                                                                                    ) != pkey
                                                                                })
                                                                                .cloned()
                                                                                .collect();
                                                                            app.commit_active_folder_people(
                                                                                owner, next, true,
                                                                                cx,
                                                                            );
                                                                        }
                                                                    },
                                                                ))
                                                                .child("×"),
                                                        )
                                                }),
                                        )
                                        .when(hidden > 0 || expanded_all, |row| {
                                            let bk = bkey.clone();
                                            row.child(
                                                div()
                                                    .id(ElementId::Name(SharedString::from(
                                                        format!("insp-fp-more-{bi}"),
                                                    )))
                                                    .px_1p5()
                                                    .py(px(1.5))
                                                    .rounded_full()
                                                    .bg(rgb(BG_CARD))
                                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                    .text_size(px(9.5))
                                                    .text_color(rgb(0x93c5fd))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |app, _, _, cx| {
                                                        if !app
                                                            .folder_expanded_categories
                                                            .remove(&bk)
                                                        {
                                                            app.folder_expanded_categories
                                                                .insert(bk.clone());
                                                        }
                                                        cx.notify();
                                                    }))
                                                    .child(if expanded_all {
                                                        "Show less".to_string()
                                                    } else {
                                                        format!("Show {hidden} more")
                                                    }),
                                            )
                                        }),
                                )
                        })),
                )
            })
            .when(!self.form.person_shown.is_empty(), |col| {
                col.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .children(self.form.person_shown.iter().enumerate().map(|(i, person)| {
                            let person_rm = person.clone();
                            div()
                                .max_w_full()
                                .min_w_0()
                                .px_2()
                                .py(px(2.0))
                                .rounded_full()
                                .bg(rgb(0x28233a))
                                .border_1()
                                .border_color(rgb(0x5b4699))
                                .flex()
                                .items_center()
                                .gap_1()
                                .text_xs()
                                .text_color(rgb(TEXT_PRIMARY))
                                .child(
                                    div()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .child(person.clone()),
                                )
                                .child(
                                    div()
                                        .id(ElementId::Name(SharedString::from(format!(
                                            "rm-per-{i}"
                                        ))))
                                        .flex_shrink_0()
                                        .text_color(rgb(TEXT_MUTED))
                                        .hover(|s| s.text_color(rgb(0xe5484d)))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |app, _, _, cx| {
                                            app.form.remove_person_in_form(&person_rm);
                                            cx.notify();
                                        }))
                                        .child("×"),
                                )
                        })),
                )
            })
            // Multi-select partial Person Shown tags (click to promote to all selected)
            .when(self.form.is_multi && !self.form.partial_persons.is_empty(), |col| {
                col.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .children(self.form.partial_persons.iter().enumerate().map(
                            |(i, (person, cnt))| {
                                let p_prom = person.clone();
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "prom-per-{i}"
                                    ))))
                                    .max_w_full()
                                    .min_w_0()
                                    .px_1p5()
                                    .py(px(1.5))
                                    .rounded_full()
                                    .bg(rgb(0x231d30))
                                    .border_1()
                                    .border_color(rgb(0x5b4699))
                                    .hover(|s| s.bg(rgb(0x302644)))
                                    .text_size(px(10.5))
                                    .text_color(rgb(0xd8b4fe))
                                    .cursor_pointer()
                                    .tooltip(make_tooltip(format!(
                                        "Present on {cnt}/{sel_count} selected photos — click to apply to all"
                                    )))
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        app.form.promote_partial_person(&p_prom);
                                        cx.notify();
                                    }))
                                    .child(format!("+ {person} ({cnt}/{sel_count})"))
                            },
                        )),
                )
            })
            .child(self.render_text_box(
                InputFieldId::AddPerson,
                &self.form.add_person,
                "Add person or team code (e.g. 9, nor9 — Enter)",
                false,
                cx,
            ))
            .when_some(
                {
                    let team_hits: Vec<_> = self
                        .team_store
                        .search_members(&self.form.add_person.value, 6)
                        .into_iter()
                        .filter(|m| {
                            !self
                                .form
                                .person_shown
                                .iter()
                                .any(|ep| ep.eq_ignore_ascii_case(&m.member.name))
                        })
                        .collect();
                    if team_hits.is_empty() {
                        None
                    } else {
                        Some(team_hits)
                    }
                },
                |col, team_hits| {
                    col.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .children(team_hits.into_iter().enumerate().map(|(i, m)| {
                                let name_add = m.member.name.clone();
                                let label = m.display_label();
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "sug-team-per-{i}"
                                    ))))
                                    .px_1p5()
                                    .py(px(1.0))
                                    .rounded_full()
                                    .bg(rgb(0x1b2b42))
                                    .border_1()
                                    .border_color(rgb(0x365580))
                                    .hover(|s| s.bg(rgb(0x253b5c)))
                                    .text_xs()
                                    .text_color(rgb(0xbfdbfe))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        app.form.add_person_in_form(&name_add);
                                        app.form.add_person.clear();
                                        cx.notify();
                                    }))
                                    .child(format!("+ {label}"))
                            })),
                    )
                },
            )
            .when(!person_shown_suggestions.is_empty(), |col| {
                let header_text = if add_person_query.is_empty() {
                    if let Some(ref mt) = active_mission_title {
                        Some(format!("Mission priority · {mt}:"))
                    } else if !self.team_store.active_team_ids.is_empty() {
                        Some("Match roster priority:".to_string())
                    } else {
                        None
                    }
                } else {
                    None
                };
                col.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_1()
                        .when_some(header_text, |row, hdr| {
                            row.child(
                                div()
                                    .text_size(px(9.5))
                                    .text_color(rgb(0x93c5fd))
                                    .child(hdr),
                            )
                        })
                        .children(person_shown_suggestions.iter().enumerate().map(|(i, sug)| {
                            let name_add = sug.canonical.clone();
                            let badge = sug.badge.clone();
                            let is_mission = badge.as_deref() == Some("Mission");
                            let is_roster = badge.as_deref() == Some("Roster");
                            let (bg, border, fg) = if is_mission {
                                (0x1b2940, 0x36507a, 0xbfdbfe)
                            } else if is_roster {
                                (0x1b3329, 0x2f6b47, 0x86efac)
                            } else {
                                (0x221e32, 0x3f3366, 0xc4b5fd)
                            };
                            div()
                                .id(ElementId::Name(SharedString::from(format!(
                                    "sug-prio-per-{i}"
                                ))))
                                .px_1p5()
                                .py(px(1.5))
                                .rounded_full()
                                .bg(rgb(bg))
                                .border_1()
                                .border_color(rgb(border))
                                .hover(|s| s.bg(rgb(0x283a56)))
                                .flex()
                                .items_center()
                                .gap_1()
                                .text_size(px(10.5))
                                .text_color(rgb(fg))
                                .cursor_pointer()
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    if let Some(act) =
                                        app.structured_person_shown.activation_for_name(&name_add)
                                    {
                                        for v in &act.values {
                                            app.form.add_person_in_form(v);
                                        }
                                        for rk in &act.related_keywords {
                                            app.form.add_keyword_in_form(rk);
                                        }
                                        if app.structured_person_shown_categories_as_keywords {
                                            for ck in &act.category_keywords {
                                                app.form.add_keyword_in_form(ck);
                                            }
                                        }
                                    } else {
                                        app.form.add_person_in_form(&name_add);
                                    }
                                    app.form.add_person.clear();
                                    cx.notify();
                                }))
                                .child(format!("+ {}", sug.canonical))
                                .when_some(badge, |chip, b| {
                                    chip.child(
                                        div()
                                            .px_1()
                                            .rounded_sm()
                                            .bg(rgba(0x00000044))
                                            .text_size(px(8.5))
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(b),
                                    )
                                })
                        })),
                )
            })
            .when(
                person_shown_suggestions.is_empty() && !suggested_persons.is_empty(),
                |col| {
                    col.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .children(suggested_persons.iter().enumerate().map(|(i, sp)| {
                                let sp_add = sp.clone();
                                div()
                                    .id(ElementId::Name(SharedString::from(format!("sug-per-{i}"))))
                                    .px_1p5()
                                    .py(px(1.0))
                                    .rounded_full()
                                    .bg(rgb(0x221e32))
                                    .border_1()
                                    .border_color(rgb(0x3f3366))
                                    .hover(|s| s.bg(rgb(0x2e2845)))
                                    .text_xs()
                                    .text_color(rgb(0xc4b5fd))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        app.form.add_person_in_form(&sp_add);
                                        cx.notify();
                                    }))
                                    .child(format!("+ {sp}"))
                            })),
                    )
                },
            )
            // Copyright
            .child(field_header("Copyright", Some(InputFieldId::Copyright), cx))
            .child(self.render_text_box(
                InputFieldId::Copyright,
                &self.form.copyright,
                "© {year} Name / Agency",
                false,
                cx,
            ))
            // Creator
            .child(field_header("Creator", Some(InputFieldId::Creator), cx))
            .child(self.render_text_box(
                InputFieldId::Creator,
                &self.form.creator,
                "Separate multiple creators with semicolons",
                false,
                cx,
            ))
            // Rights Usage Terms (multi-line)
            .child(field_header(
                "Rights Usage Terms",
                Some(InputFieldId::RightsUsageTerms),
                cx,
            ))
            .child(self.render_text_box(
                InputFieldId::RightsUsageTerms,
                &self.form.rights_usage_terms,
                "Enter permitted uses or restrictions",
                true,
                cx,
            ))
            // Collapsible: Editorial Details (hideable from Settings → Metadata)
            .when(self.show_inspector_editorial_extra, |col| {
                col.child(
                    div()
                        .id("toggle-editorial-extra")
                        .mt_1()
                        .py_1()
                        .text_xs()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(rgb(TEXT_PRIMARY))
                        .cursor_pointer()
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.expand_editorial_extra = !app.expand_editorial_extra;
                            cx.notify();
                        }))
                        .child(if self.expand_editorial_extra {
                            "▾ Editorial & Wire Details"
                        } else {
                            "▸ Editorial & Wire Details"
                        }),
                )
            })
            .when(
                self.show_inspector_editorial_extra && self.expand_editorial_extra,
                |col| {
                col.child(
                    div()
                        .pl_2()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(self.render_text_box(
                            InputFieldId::Title,
                            &self.form.title,
                            "Title / Object Name (dc:title)",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::ExtendedDescription,
                            &self.form.extended_description,
                            "Extended Description / Accessibility Alt Text",
                            true,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::DateCreated,
                            &self.form.date_created,
                            "Date Created (ISO 8601 e.g. 2026-06-15T14:30:00+02:00)",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::Urgency,
                            &self.form.urgency,
                            "Wire Urgency (1=High .. 8=Low)",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::Event,
                            &self.form.event,
                            "Event / Assignment",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::Instructions,
                            &self.form.instructions,
                            "Special Instructions / Embargo",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::JobId,
                            &self.form.job_id,
                            "Transmission Ref / Job ID",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::CaptionWriter,
                            &self.form.caption_writer,
                            "Caption Writer",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::CreatorJobTitle,
                            &self.form.creator_job_title,
                            "Creator's Job Title",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::OrganisationInImage,
                            &self.form.organisation_in_image,
                            "Organisation Shown (semicolon separated)",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::WebStatement,
                            &self.form.web_statement,
                            "Web Statement of Rights (URL)",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::DigitalImageGuid,
                            &self.form.digital_image_guid,
                            "Digital Image GUID",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::ImageSupplierName,
                            &self.form.image_supplier_name,
                            "Image Supplier Name (PLUS)",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::ImageSupplierId,
                            &self.form.image_supplier_id,
                            "Image Supplier ID (PLUS)",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::ImageSupplierImageId,
                            &self.form.image_supplier_image_id,
                            "Image Supplier Image ID (PLUS)",
                            false,
                            cx,
                        )),
                )
            })
            // Collapsible: Creator Contact Information (hideable from Settings → Metadata)
            .when(self.show_inspector_contact, |col| {
                col.child(
                    div()
                        .id("toggle-contact")
                        .mt_1()
                        .py_1()
                        .text_xs()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(rgb(TEXT_PRIMARY))
                        .cursor_pointer()
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.expand_contact = !app.expand_contact;
                            cx.notify();
                        }))
                        .child(if self.expand_contact {
                            "▾ Creator Contact Information"
                        } else {
                            "▸ Creator Contact Information"
                        }),
                )
            })
            .when(self.show_inspector_contact && self.expand_contact, |col| {
                col.child(
                    div()
                        .pl_2()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(self.render_text_box(
                            InputFieldId::Credit,
                            &self.form.credit,
                            "Credit / Agency",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::Source,
                            &self.form.source,
                            "Source",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::ContactEmail,
                            &self.form.contact_email,
                            "Email",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::ContactPhone,
                            &self.form.contact_phone,
                            "Phone",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::ContactWebsite,
                            &self.form.contact_website,
                            "Website",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::ContactCity,
                            &self.form.contact_city,
                            "Contact City",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::ContactCountry,
                            &self.form.contact_country,
                            "Contact Country",
                            false,
                            cx,
                        )),
                )
            })
            // Collapsible: Location Created (hideable from Settings → Metadata)
            .when(self.show_inspector_loc_created, |col| {
                col.child(
                    div()
                        .id("toggle-loc-created")
                        .py_1()
                        .text_xs()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(rgb(TEXT_PRIMARY))
                        .cursor_pointer()
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.expand_loc_created = !app.expand_loc_created;
                            cx.notify();
                        }))
                        .child(if self.expand_loc_created {
                            "▾ Location Created"
                        } else {
                            "▸ Location Created"
                        }),
                )
            })
            .when(
                self.show_inspector_loc_created && self.expand_loc_created,
                |col| {
                col.child(
                    div()
                        .pl_2()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(self.render_text_box(
                            InputFieldId::LocCreatedSublocation,
                            &self.form.loc_created_sublocation,
                            "Sublocation / Venue",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::LocCreatedCity,
                            &self.form.loc_created_city,
                            "City",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::LocCreatedState,
                            &self.form.loc_created_state,
                            "State / Province",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::LocCreatedCountry,
                            &self.form.loc_created_country,
                            "Country",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::LocCreatedCountryCode,
                            &self.form.loc_created_country_code,
                            "Country ISO Code (e.g. NOR)",
                            false,
                            cx,
                        )),
                )
            })
            // Collapsible: Location Shown (hideable from Settings → Metadata)
            .when(self.show_inspector_loc_shown, |col| {
                col.child(
                    div()
                        .id("toggle-loc-shown")
                        .py_1()
                        .text_xs()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(rgb(TEXT_PRIMARY))
                        .cursor_pointer()
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.expand_loc_shown = !app.expand_loc_shown;
                            cx.notify();
                        }))
                        .child(if self.expand_loc_shown {
                            "▾ Location Shown"
                        } else {
                            "▸ Location Shown"
                        }),
                )
            })
            .when(self.show_inspector_loc_shown && self.expand_loc_shown, |col| {
                col.child(
                    div()
                        .pl_2()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(self.render_text_box(
                            InputFieldId::LocShownSublocation,
                            &self.form.loc_shown_sublocation,
                            "Sublocation Shown",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::LocShownCity,
                            &self.form.loc_shown_city,
                            "City Shown",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::LocShownState,
                            &self.form.loc_shown_state,
                            "State Shown",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::LocShownCountry,
                            &self.form.loc_shown_country,
                            "Country Shown",
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::LocShownCountryCode,
                            &self.form.loc_shown_country_code,
                            "Country ISO Code",
                            false,
                            cx,
                        )),
                )
            })
            // Digital Source Type selector (IPTC NewsCodes)
            .child(field_header("Digital Source Type", None, cx))
            .child(
                div()
                    .id("btn-digital-source")
                    .w_full()
                    .px_2()
                    .py_1p5()
                    .rounded_sm()
                    .bg(rgb(BG_CARD))
                    .border_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_xs()
                    .text_color(rgb(TEXT_PRIMARY))
                    .cursor_pointer()
                    .tooltip(make_tooltip("IPTC NewsCodes Digital Source Type (click to cycle)"))
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.form.digital_source_type = app.form.digital_source_type.next();
                        app.form.touched_digital_source = true;
                        app.form.dirty = true;
                        cx.notify();
                    }))
                    .child(self.form.digital_source_type.label())
                    .child(icons::icon(icons::CHEVRON_DOWN, 11.0, TEXT_MUTED)),
            )
            // Location + Inline Search / Unified Coordinates / Format Menu & Interactive Map (PR #149)
            .child({
                let gps_coords = self.form_gps_coords();
                let geo_key = gps_coords.map(|(lat, lon)| geocode_cache_key(lat, lon));
                let geo_result = geo_key.as_ref().and_then(|k| self.geocode_cache.get(k)).cloned();
                let geo_loading = geo_key.as_ref().is_some_and(|k| self.geocode_inflight.contains(k));
                let fmt_idx = self.gps_coord_format;
                let format_coord_string = |lat: f64, lon: f64, fmt: u8| -> String {
                    match fmt {
                        1 => format_dms(lat, lon),
                        2 => {
                            let fmt_ddm = |v: f64, pos: char, neg: char| {
                                let h = if v < 0.0 { neg } else { pos };
                                let a = v.abs();
                                let d = a.floor() as u32;
                                let m = (a - d as f64) * 60.0;
                                format!("{d}° {m:.4}' {h}")
                            };
                            format!(
                                "{} {}",
                                fmt_ddm(lat, 'N', 'S'),
                                fmt_ddm(lon, 'E', 'W')
                            )
                        }
                        _ => format!("{lat:.6}, {lon:.6}"),
                    }
                };
                let fmt_label = match fmt_idx {
                    1 => "DMS",
                    2 => "DDM",
                    _ => "DD",
                };
                div()
                    .mt_1()
                    .flex()
                    .flex_col()
                    .gap_1p5()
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
                                    .flex_shrink_0()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .child(icons::icon(
                                        icons::MAP_PIN,
                                        11.0,
                                        if gps_coords.is_some() { ACCENT_BLUE } else { TEXT_MUTED },
                                    ))
                                    .child("Location"),
                            )
                            // Inline unified place search + coordinate input right on header row (PR #149)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(90.0))
                                    .child(self.render_text_box(
                                        InputFieldId::GpsMapSearch,
                                        &self.gps_map_search_buf,
                                        "Place or lat, lon…",
                                        false,
                                        cx,
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(2.0))
                                    .flex_shrink_0()
                                    .child(
                                        div()
                                            .id("btn-insp-map-search-hdr")
                                            .size(px(20.0))
                                            .rounded_sm()
                                            .bg(rgb(BG_CARD))
                                            .border_1()
                                            .border_color(rgb(BORDER_SUBTLE))
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .tooltip(make_tooltip("Apply coordinates or search place"))
                                            .on_click(cx.listener(|app, _, window, cx| {
                                                let q = app.gps_map_search_buf.value.trim().to_string();
                                                if q.is_empty() {
                                                    return;
                                                }
                                                if let Some((lat, lon)) = parse_lat_lon_pair(&q) {
                                                    app.form.gps_lat.set_value(format!("{lat:.6}"));
                                                    app.form.gps_lon.set_value(format!("{lon:.6}"));
                                                    app.form.mark_touched(InputFieldId::GpsLat);
                                                    app.form.mark_touched(InputFieldId::GpsLon);
                                                    app.sync_inspector_map_from_form();
                                                    app.status_message = format!("Set GPS to {lat:.6}, {lon:.6}");
                                                    cx.notify();
                                                } else {
                                                    app.request_forward_geocode(MapPanelId::Inspector, q, window, cx);
                                                }
                                            }))
                                            .child(icons::icon(icons::SEARCH, 10.5, TEXT_PRIMARY)),
                                    )
                                    .when_some(gps_coords, |row, (lat, lon)| {
                                        let copy_text = format_coord_string(lat, lon, fmt_idx);
                                        row.child(
                                            div()
                                                .id("btn-insp-copy-gps")
                                                .px_1()
                                                .h(px(20.0))
                                                .rounded_sm()
                                                .bg(rgb(BG_CARD))
                                                .border_1()
                                                .border_color(rgb(BORDER_SUBTLE))
                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_size(px(9.5))
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .cursor_pointer()
                                                .tooltip(make_tooltip(format!("Copy {fmt_label}: {copy_text}")))
                                                .on_click(cx.listener(move |app, _, _, cx| {
                                                    cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone()));
                                                    app.status_message = format!("Copied GPS ({fmt_label}): {copy_text}");
                                                    cx.notify();
                                                }))
                                                .child("Copy"),
                                        )
                                        .child(
                                            div()
                                                .id("btn-insp-gps-fmt")
                                                .px_1()
                                                .h(px(20.0))
                                                .rounded_sm()
                                                .bg(if self.show_gps_format_menu {
                                                    rgb(0x1f3254)
                                                } else {
                                                    rgb(BG_CARD)
                                                })
                                                .border_1()
                                                .border_color(rgb(BORDER_SUBTLE))
                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_size(px(9.0))
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .cursor_pointer()
                                                .tooltip(make_tooltip("Coordinate format (DD / DMS / DDM)"))
                                                .on_click(cx.listener(|app, _, _, cx| {
                                                    app.show_gps_format_menu = !app.show_gps_format_menu;
                                                    cx.notify();
                                                }))
                                                .child(fmt_label),
                                        )
                                        .child(
                                            div()
                                                .id("btn-insp-revgeo")
                                                .size(px(20.0))
                                                .rounded_sm()
                                                .bg(rgb(BG_CARD))
                                                .border_1()
                                                .border_color(if geo_loading {
                                                    rgb(ACCENT_ORANGE)
                                                } else {
                                                    rgb(BORDER_SUBTLE)
                                                })
                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .tooltip(make_tooltip(
                                                    "Reverse geocode GPS → Location Created (Shift+Click → Location Shown)",
                                                ))
                                                .on_click(cx.listener(move |app, ev: &gpui::ClickEvent, _, cx| {
                                                    let to_shown = ev.modifiers().shift;
                                                    app.request_reverse_geocode(lat, lon, None, Some(to_shown), false, cx);
                                                }))
                                                .child(icons::icon(
                                                    icons::GLOBE_LOCATE,
                                                    11.5,
                                                    if geo_loading { ACCENT_ORANGE } else { 0x93c5fd },
                                                )),
                                        )
                                        .child(
                                            div()
                                                .id("btn-insp-clear-gps")
                                                .size(px(20.0))
                                                .rounded_sm()
                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .tooltip(make_tooltip("Clear GPS coordinates"))
                                                .on_click(cx.listener(|app, _, _, cx| {
                                                    app.form.gps_lat.clear();
                                                    app.form.gps_lon.clear();
                                                    app.form.mark_touched(InputFieldId::GpsLat);
                                                    app.form.mark_touched(InputFieldId::GpsLon);
                                                    cx.notify();
                                                }))
                                                .child(icons::icon(icons::CLOSE_X, 10.0, TEXT_MUTED)),
                                        )
                                    })
                                    .child(
                                        div()
                                            .id("btn-insp-toggle-map")
                                            .size(px(20.0))
                                            .rounded_sm()
                                            .bg(if self.show_inspector_gps_map {
                                                rgb(0x1f3254)
                                            } else {
                                                rgb(BG_CARD)
                                            })
                                            .border_1()
                                            .border_color(if self.show_inspector_gps_map {
                                                rgb(ACCENT_BLUE)
                                            } else {
                                                rgb(BORDER_SUBTLE)
                                            })
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .tooltip(make_tooltip("Toggle interactive GPS map"))
                                            .on_click(cx.listener(|app, _, _, cx| {
                                                app.show_inspector_gps_map = !app.show_inspector_gps_map;
                                                app.sync_inspector_map_from_form();
                                                cx.notify();
                                            }))
                                            .child(icons::icon(
                                                icons::MAP_PIN,
                                                11.5,
                                                if self.show_inspector_gps_map {
                                                    0x93c5fd
                                                } else {
                                                    TEXT_SECONDARY
                                                },
                                            )),
                                    ),
                            ),
                    )
                    .when(self.show_gps_format_menu, |col| {
                        col.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .children([(0u8, "Decimal (DD)"), (1u8, "DMS"), (2u8, "DDM")].into_iter().map(
                                    |(idx_opt, lbl)| {
                                        let active = fmt_idx == idx_opt;
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!("gps-fmt-{idx_opt}"))))
                                            .flex_1()
                                            .py(px(2.0))
                                            .rounded_sm()
                                            .bg(if active { rgb(0x23385c) } else { rgb(BG_CARD) })
                                            .border_1()
                                            .border_color(if active { rgb(ACCENT_BLUE) } else { rgb(BORDER_SUBTLE) })
                                            .flex()
                                            .justify_center()
                                            .text_size(px(9.5))
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                app.gps_coord_format = idx_opt;
                                                app.show_gps_format_menu = false;
                                                cx.notify();
                                            }))
                                            .child(lbl)
                                    },
                                )),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .gap_1p5()
                            .child(div().flex_1().child(self.render_text_box(
                                InputFieldId::GpsLat,
                                &self.form.gps_lat,
                                "Lat",
                                false,
                                cx,
                            )))
                            .child(div().flex_1().child(self.render_text_box(
                                InputFieldId::GpsLon,
                                &self.form.gps_lon,
                                "Lon",
                                false,
                                cx,
                            ))),
                    )
                    .when(self.show_inspector_gps_map, |col| {
                        col.child(self.render_interactive_map(
                            MapPanelId::Inspector,
                            Some(164.0),
                            gps_coords,
                            &[],
                            None,
                            cx,
                        ))
                        .when_some(geo_result, |c, geo| {
                            let geo_apply = geo.clone();
                            let geo_apply_shown = geo.clone();
                            c.child(
                                div()
                                    .id("insp-geo-pill")
                                    .px_2()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(rgb(0x1b2434))
                                    .border_1()
                                    .border_color(rgb(0x2a3b58))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_1()
                                    .tooltip(make_tooltip(geo.display_name.clone()))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_ellipsis()
                                            .text_size(px(10.5))
                                            .text_color(rgb(0xbfdbfe))
                                            .child(geo.short_label()),
                                    )
                                    .child(
                                        div()
                                            .id("btn-insp-geo-fill-created")
                                            .size(px(18.0))
                                            .rounded_sm()
                                            .bg(rgb(0x1f3a60))
                                            .hover(|s| s.bg(rgb(ACCENT_BLUE)))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .tooltip(make_tooltip("Fill IPTC Location Created"))
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                app.apply_geocode_to_form(&geo_apply, false, cx);
                                            }))
                                            .child(icons::icon(icons::CHECK, 10.0, 0xffffff)),
                                    )
                                    .child(
                                        div()
                                            .id("btn-insp-geo-fill-shown")
                                            .size(px(18.0))
                                            .rounded_sm()
                                            .bg(rgb(BG_CARD))
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .tooltip(make_tooltip("Fill IPTC Location Shown"))
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                app.apply_geocode_to_form(&geo_apply_shown, true, cx);
                                            }))
                                            .child(icons::icon(icons::MAP_PIN, 10.0, 0x93c5fd)),
                                    ),
                            )
                        })
                    })
            })
            .into_any_element()
    }


}
