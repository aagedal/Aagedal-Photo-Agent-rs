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
                .child(tr!("No image selected"))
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

        // `extra`: buttons before the {variable} button (the Description mic).
        let field_header = |label: &'static str,
                            var_target: Option<InputFieldId>,
                            extra: Option<gpui::AnyElement>,
                            cx: &mut Context<Self>| {
            let buttons = div().flex().items_center().gap(px(2.0)).children(extra);
            div()
                .flex()
                .items_center()
                .justify_between()
                .mt_1()
                .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child(label))
                .child(buttons.when_some(var_target, |row, target| {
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
                            .tooltip(make_tooltip(tr!("Insert {variable} token")))
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.variable_target_field = target;
                                app.active_drawer = ActiveDrawer::Variables;
                                cx.notify();
                            }))
                            .child(icons::icon(icons::VARIABLES, 11.5, TEXT_MUTED)),
                    )
                }))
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
                    detail.push_str(tr!("Edited manifest"));
                }
                if detail.is_empty() {
                    detail.push_str(tr!("Signed manifest detected"));
                }
                (
                    tr!("C2PA Content Credentials (XMP sidecar protected)").to_string(),
                    detail,
                )
            });

        let active_photo_faces: Vec<(crate::face_id::GroupId, Option<String>, bool)> = self
            .primary_index
            .and_then(|i| self.photos.get(i))
            .map(|entry| {
                let mut rows: Vec<(f32, crate::face_id::GroupId, Option<String>)> = self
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
        let prioritized_for_typeahead = self.prioritized_typeahead_entries();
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
        let priority_strip = self.render_priority_people_strip(cx);
        let has_priority_strip = priority_strip.is_some();
        let person_shown_suggestions: Vec<PrioritizedSuggestion> =
            if add_person_focused || !add_person_query.is_empty() || !prioritized_for_typeahead.is_empty() {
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
                // SwiftUI MetadataPanel `personShownEditor`: slot badges, codes, 16 rows.
                prioritized_suggestions_with_codes(
                    add_person_query,
                    &prioritized_for_typeahead,
                    &other_people,
                    &excl,
                    &HashSet::new(),
                    16,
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

        // PR #161: Explicit write button label (XMP sidecar only for all-RAW selections),
        // C2PA force-embed availability (non-RAW C2PA images), and save confirmation badge.
        let selected_paths: Vec<PathBuf> = self
            .selected_indices_in_display_order()
            .into_iter()
            .filter_map(|i| self.photos.get(i).map(|e| e.path.clone()))
            .collect();
        let all_selected_raw = !selected_paths.is_empty()
            && selected_paths
                .iter()
                .all(|p| crate::decoder::is_raw_path(p));
        let can_force_embed_c2pa = selected_paths.iter().any(|p| {
            !crate::decoder::is_raw_path(p)
                && self
                    .technical_map
                    .get(p)
                    .is_some_and(|t| t.has_c2pa)
        });
        let show_save_confirmed = self
            .metadata_save_confirm_until
            .is_some_and(|until| Instant::now() < until);
        let save_confirm_tip = if self.last_saved_destination.is_empty() {
            tr!("Metadata saved").to_string()
        } else {
            self.last_saved_destination.clone()
        };

        // PR #162–#165: Tracked variable provenance spans & live staleness
        let prov_spans = self.primary_provenance_spans_with_staleness();
        let stale_span_count = prov_spans.iter().filter(|(_, _, s)| s.is_stale()).count();
        self.provenance_anchors.remember_staleness(
            prov_spans.iter().map(|(_, span, s)| (span.id.clone(), s.clone())),
        );
        let has_tracked_spans = !prov_spans.is_empty();
        let person_titles = self.person_titles_map();
        let active_mention = self.active_inline_mention_state();
        let mention_hint = self.visible_inline_mention_hint();
        let tx_lang_cur = if self.whisper_language.trim().is_empty() {
            "auto".to_string()
        } else {
            self.whisper_language.clone()
        };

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
                        crate::voice_memo::cached_same_stem_wav(&e.path)
                            .map(|wav| (e.path.clone(), wav))
                    }),
                |col, (photo_path, wav_path)| {
                    let wav_name = wav_path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("memo.wav")
                        .to_string();
                    let linked =
                        crate::sidecar_ownership::voice_memo_record_path(&photo_path)
                            .is_some_and(|p| p.is_file());
                    let p_play = wav_path.clone();
                    let p_tx_photo = photo_path;
                    let p_tx_wav = wav_path;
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
                                    .child(tr!("Voice Memo: %@%@", wav_name, if linked { " ✓" } else { "" })),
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
                                                        app.status_message = tr!("Playing %@…", wav_name);
                                                    }
                                                    Err(e) => {
                                                        app.status_message = tr!("Voice playback: %@", e);
                                                    }
                                                }
                                                cx.notify();
                                            }))
                                            .child(tr!("Play")),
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
                                                tr!("Transcribe the voice memo with the provider chosen in Settings → Transcription"),
                                            ))
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                app.transcribe_single_voice_memo(
                                                    p_tx_photo.clone(),
                                                    p_tx_wav.clone(),
                                                    cx,
                                                );
                                            }))
                                            .child(tr!("Transcribe")),
                                    )
                                    .child(
                                        div()
                                            .id("btn-vm-lang")
                                            .px_1p5()
                                            .py(px(1.5))
                                            .rounded_sm()
                                            .bg(rgb(0x272730))
                                            .hover(|s| s.bg(rgb(0x343440)))
                                            .text_size(px(9.5))
                                            .text_color(rgb(0x93c5fd))
                                            .cursor_pointer()
                                            .tooltip(make_tooltip(
                                                tr!("Cycle transcription language (synced with Settings → Transcription)"),
                                            ))
                                            .on_click(cx.listener(|app, _, _, cx| {
                                                const LANGS: &[&str] =
                                                    &["auto", "en", "no", "sv", "da", "de", "fr"];
                                                let cur = app.whisper_language.trim();
                                                let pos = LANGS
                                                    .iter()
                                                    .position(|l| l.eq_ignore_ascii_case(cur))
                                                    .unwrap_or(0);
                                                let next = LANGS[(pos + 1) % LANGS.len()];
                                                app.whisper_language = next.to_string();
                                                let mut tx =
                                                    crate::voice_memo::load_transcription_settings();
                                                tx.language = next.to_string();
                                                let _ = crate::voice_memo::save_transcription_settings(&tx);
                                                let _ = crate::dictation::DictationSettings::save_whisper_language(
                                                    crate::swift_defaults::shared(),
                                                    next,
                                                );
                                                app.save_workspace_settings();
                                                app.status_message =
                                                    tr!("Transcription language: %@", next);
                                                cx.notify();
                                            }))
                                            .child(tx_lang_cur.clone()),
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
                                            .tooltip(make_tooltip(tr!("Open Batch Folder Transcription")))
                                            .on_click(cx.listener(|app, _, _, cx| {
                                                app.open_voice_transcription_modal(cx);
                                            }))
                                            .child(tr!("Batch")),
                                    )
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
                                        .tooltip(make_tooltip(tr!("Set %lld-star rating (%lld)", star, star)))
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
                                            .tooltip(make_tooltip(tr!("Delivered to %@", dest_name)))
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
                                            .tooltip(make_tooltip(tr!("%@ — %@ (click to inspect)", title, detail)))
                                            .on_click(cx.listener(|app, _, _, cx| {
                                                app.show_c2pa_detail_modal = true;
                                                cx.notify();
                                            }))
                                            .child("CR"),
                                    )
                                })
                                .when(crate::ai_assist::DESCRIPTION_ASSISTANT_AVAILABLE, |d| d.child(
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
                                            tr!("Open Local AI Description Assistant (VLM caption & headline draft)"),
                                        ))
                                        .on_click(cx.listener(|app, _, _, cx| {
                                            app.open_description_assistant(cx);
                                        }))
                                        .child(tr!("AI Draft")),
                                )),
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
                                        .tooltip(make_tooltip(commands::with_shortcut(
                                            cx,
                                            if cur_rejected { tr!("Clear Reject flag") } else { tr!("Reject photo") },
                                            crate::keyboard::Command::ToggleRejectFlag,
                                        )))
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
                                        .tooltip(make_tooltip(tr!("Label: %@", col.localized_name())))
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
                                    tr!("Batch mode (%lld photos): %@ (⌘S)", sel_count, if all_selected_raw {
                                            tr!("Write metadata to XMP sidecar")
                                        } else {
                                            tr!("Write metadata to image")
                                        })
                                } else if all_selected_raw {
                                    tr!("Write metadata to XMP sidecar (⌘S)").to_string()
                                } else {
                                    tr!("Write metadata to image (⌘S)").to_string()
                                }))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.apply_form_to_selection(false, cx);
                                }))
                                .child(icons::icon(icons::CHECK, 12.0, 0xffffff))
                                .child(if sel_count > 1 {
                                    tr!("Apply (%lld)", sel_count)
                                } else if self.form.dirty {
                                    format!("{} *", tr!("Save"))
                                } else {
                                    tr!("Save").to_string()
                                }),
                        )
                    })
                    .when(show_save_confirmed, |row| {
                        row.child(
                            div()
                                .id("insp-save-confirmed")
                                .size(px(24.0))
                                .rounded_full()
                                .bg(rgb(0x14532d))
                                .border_1()
                                .border_color(rgb(ACCENT_GREEN))
                                .flex()
                                .items_center()
                                .justify_center()
                                .tooltip(make_tooltip(save_confirm_tip.clone()))
                                .child(icons::icon(icons::CHECK, 11.5, 0x86efac)),
                        )
                    })
                    .when(can_force_embed_c2pa, |row| {
                        row.child(
                            div()
                                .id("btn-c2pa-force-embed")
                                .size(px(26.0))
                                .rounded_sm()
                                .bg(if self.show_c2pa_force_embed_popover {
                                    rgb(0x7c2d12)
                                } else {
                                    rgb(0x3a2410)
                                })
                                .border_1()
                                .border_color(rgb(ACCENT_ORANGE))
                                .hover(|s| s.bg(rgb(0x5c3416)))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .tooltip(make_tooltip(
                                    tr!("C2PA protected: Force-embed metadata directly into image (invalidates Content Credentials)"),
                                ))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.show_c2pa_force_embed_popover =
                                        !app.show_c2pa_force_embed_popover;
                                    cx.notify();
                                }))
                                .child(icons::icon(icons::INGEST, 12.5, ACCENT_ORANGE)),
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
                                        .child(tr!("IPTC METADATA")),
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
                                            .tooltip(make_tooltip(tr!("%@ — %@ (click to inspect)", title, detail)))
                                            .on_click(cx.listener(|app, _, _, cx| {
                                                app.show_c2pa_detail_modal = true;
                                                cx.notify();
                                            }))
                                            .child("CR"),
                                    )
                                })
                                .when(crate::ai_assist::DESCRIPTION_ASSISTANT_AVAILABLE, |d| d.child(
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
                                            tr!("Open Local AI Description Assistant (VLM caption & headline draft)"),
                                        ))
                                        .on_click(cx.listener(|app, _, _, cx| {
                                            app.open_description_assistant(cx);
                                        }))
                                        .child(tr!("AI Draft")),
                                )),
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
                            .tooltip(make_tooltip(tr!("Process & Expand {variables} directly to file/XMP (⇧⌘S)")))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.apply_form_to_selection(true, cx);
                            }))
                            .child(icons::icon(icons::VARIABLES, 13.0, TEXT_PRIMARY)),
                    )
                    .child(
                        div()
                            .id("btn-toggle-prov-overlay")
                            .h(px(26.0))
                            .px_1p5()
                            .rounded_sm()
                            .bg(if self.show_variable_provenance_overlay {
                                rgb(0x253858)
                            } else if stale_span_count > 0 {
                                rgb(0x3a2a12)
                            } else {
                                rgb(BG_CARD)
                            })
                            .border_1()
                            .border_color(if stale_span_count > 0 {
                                rgb(ACCENT_ORANGE)
                            } else if self.show_variable_provenance_overlay {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(BORDER_SUBTLE)
                            })
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .flex()
                            .items_center()
                            .gap(px(3.0))
                            .text_size(px(10.0))
                            .text_color(if stale_span_count > 0 {
                                rgb(0xfdba74)
                            } else if self.show_variable_provenance_overlay {
                                rgb(0xbfdbfe)
                            } else {
                                rgb(TEXT_SECONDARY)
                            })
                            .cursor_pointer()
                            .tooltip(make_tooltip(if stale_span_count > 0 {
                                tr!("Toggle { } Variables provenance overlay (%lld stale variable(s) ready to update)", stale_span_count)
                            } else if has_tracked_spans {
                                tr!("Toggle { } Variables provenance overlay (%lld tracked variable(s))", prov_spans.len())
                            } else {
                                tr!("Toggle { } Variables provenance overlay (tracks resolved template variables)").to_string()
                            }))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.show_variable_provenance_overlay =
                                    !app.show_variable_provenance_overlay;
                                let _ = crate::swift_defaults::shared().set_bool(
                                    crate::swift_settings::keys::SHOW_METADATA_VARIABLE_PROVENANCE,
                                    app.show_variable_provenance_overlay,
                                );
                                cx.notify();
                            }))
                            .child("{ }")
                            .when(stale_span_count > 0, |r| {
                                r.child(
                                    div()
                                        .size(px(6.0))
                                        .rounded_full()
                                        .bg(rgb(ACCENT_ORANGE)),
                                )
                            }),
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
                            .tooltip(make_tooltip(tr!("Copy IPTC Metadata (⌘C)")))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.copied_metadata = Some(app.form.to_snapshot_metadata());
                                app.status_message = tr!("Copied metadata to clipboard").to_string();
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
                                .tooltip(make_tooltip(tr!("Paste Metadata to Selection (⌘V)")))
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
                                .tooltip(make_tooltip(tr!("Open Review / Caption Desk")))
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
                                tr!("Metadata Tools (Templates, Structured Keywords, Import, Find & Replace, Revert)"),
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
            // C2PA Force-Embed Warning Confirmation Popover (PR #161)
            .when(self.show_c2pa_force_embed_popover && can_force_embed_c2pa, |col| {
                col.child(
                    div()
                        .p_2()
                        .rounded_md()
                        .bg(rgb(0x2d1b10))
                        .border_1()
                        .border_color(rgb(ACCENT_ORANGE))
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(0xfdba74))
                                .child(tr!("Embed into C2PA-signed image?")),
                        )
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(rgb(TEXT_SECONDARY))
                                .child(tr!("Writing metadata directly into this file invalidates its cryptographic Content Credentials signature. Normal Save preserves C2PA by writing an XMP sidecar.")),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_end()
                                .gap_1p5()
                                .child(
                                    div()
                                        .id("btn-c2pa-embed-cancel")
                                        .px_2()
                                        .py(px(3.0))
                                        .rounded_sm()
                                        .bg(rgb(BG_CARD))
                                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                        .text_xs()
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|app, _, _, cx| {
                                            app.show_c2pa_force_embed_popover = false;
                                            cx.notify();
                                        }))
                                        .child(tr!("Cancel")),
                                )
                                .child(
                                    div()
                                        .id("btn-c2pa-embed-confirm")
                                        .px_2()
                                        .py(px(3.0))
                                        .rounded_sm()
                                        .bg(rgb(0xc2410c))
                                        .hover(|s| s.bg(rgb(0xea580c)))
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(0xffffff))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|app, _, _, cx| {
                                            app.force_embed_c2pa_for_selection(cx);
                                        }))
                                        .child(tr!("Force Embed")),
                                ),
                        ),
                )
            })
            // Display-only Tracked Variable Provenance Overlay (PR #162, #164, #165)
            .when(self.show_variable_provenance_overlay, |col| {
                col.child(
                    div()
                        .p_2()
                        .rounded_md()
                        .bg(rgb(0x181c26))
                        .border_1()
                        .border_color(if stale_span_count > 0 {
                            rgb(ACCENT_ORANGE)
                        } else {
                            rgb(0x2b3e5c)
                        })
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
                                        .text_size(px(10.5))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(if stale_span_count > 0 {
                                            rgb(0xfdba74)
                                        } else {
                                            rgb(0x93c5fd)
                                        })
                                        .child(if prov_spans.is_empty() {
                                            tr!("{ } Tracked Variables (none)").to_string()
                                        } else if stale_span_count > 0 {
                                            tr!("{ } Tracked Variables (%lld · %lld stale)", prov_spans.len(), stale_span_count)
                                        } else {
                                            tr!("{ } Tracked Variables (%lld · up to date)", prov_spans.len())
                                        }),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .when(stale_span_count > 0, |r| {
                                            r.child(
                                                div()
                                                    .id("btn-prov-update-all")
                                                    .px_1p5()
                                                    .py(px(1.5))
                                                    .rounded_sm()
                                                    .bg(rgb(0x9a3412))
                                                    .hover(|s| s.bg(rgb(0xc2410c)))
                                                    .text_size(px(9.5))
                                                    .text_color(rgb(0xffffff))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|app, _, _, cx| {
                                                        app.apply_form_to_selection(true, cx);
                                                    }))
                                                    .child(tr!("Update All")),
                                            )
                                        })
                                        .child(
                                            div()
                                                .id("btn-prov-open-settings")
                                                .px_1p5()
                                                .py(px(1.5))
                                                .rounded_sm()
                                                .bg(rgb(BG_CARD))
                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                .text_size(px(9.5))
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .cursor_pointer()
                                                .tooltip(make_tooltip(
                                                    tr!("Open Settings → Metadata → Variables (Affixes & List Separators)"),
                                                ))
                                                .on_click(cx.listener(|app, _, _, cx| {
                                                    app.open_settings_variables(cx);
                                                }))
                                                .child(tr!("Rules…")),
                                        ),
                                ),
                        )
                        .when(prov_spans.is_empty(), |box_el| {
                            box_el.child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(tr!("Apply a template with Process Instantly or press ⇧⌘S to track variable spans in .photo_metadata/.")),
                            )
                        })
                        .children(prov_spans.iter().enumerate().map(|(si, (fk, span, stale))| {
                            let is_stale = stale.is_stale();
                            let field_lbl = MetadataVariableProvenance::field_display_name(fk);
                            let fk_upd = fk.clone();
                            let sid_upd = span.id.clone();
                            let fk_det = fk.clone();
                            let sid_det = span.id.clone();
                            let is_anchor = span.is_empty_anchor();
                            let can_move_to_caret = is_anchor
                                && self
                                    .provenance_caret_location(fk)
                                    .is_some_and(|caret| caret != span.location);
                            let anchor_button = |id: String, label: &'static str, tip: &'static str, how: provenance_anchors::AnchorMove| {
                                let fk = fk.clone();
                                let sid = span.id.clone();
                                div()
                                    .id(ElementId::Name(SharedString::from(id)))
                                    .px_1()
                                    .py(px(1.0))
                                    .rounded_sm()
                                    .bg(rgb(BG_CARD))
                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                    .text_size(px(9.5))
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .cursor_pointer()
                                    .tooltip(make_tooltip(tip))
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        app.move_provenance_span(&fk, &sid, how, cx);
                                    }))
                                    .child(label)
                            };
                            let current_preview = if span.rendered_text.is_empty() {
                                tr!("(empty anchor)").to_string()
                            } else {
                                span.rendered_text.clone()
                            };
                            let diff_preview = match stale {
                                VariableSpanStaleness::Stale {
                                    new_rendered_text, ..
                                } => Some(if new_rendered_text.is_empty() {
                                    tr!("→ (empty)").to_string()
                                } else {
                                    format!("→ {new_rendered_text}")
                                }),
                                VariableSpanStaleness::StaleNeedsAsyncLookup => {
                                    Some(tr!("→ GPS changed (re-process)").to_string())
                                }
                                VariableSpanStaleness::Fresh => None,
                            };
                            div()
                                .px_1p5()
                                .py(px(3.0))
                                .rounded_sm()
                                .bg(if is_stale {
                                    rgb(0x2b2012)
                                } else {
                                    rgb(0x1f2533)
                                })
                                .border_1()
                                .border_color(if is_stale {
                                    rgb(ACCENT_ORANGE)
                                } else {
                                    rgb(0x324666)
                                })
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_size(px(10.0))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(if is_stale {
                                                    rgb(0xfdba74)
                                                } else {
                                                    rgb(0x93c5fd)
                                                })
                                                .child(format!("{} · {field_lbl}", span.variable_token)),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_1()
                                                .when(is_anchor, |r| {
                                                    r.child(anchor_button(
                                                        format!("prov-left-{si}"),
                                                        "←",
                                                        tr!("Move anchor left (or swap order with previous anchor)"),
                                                        provenance_anchors::AnchorMove::Nudge(-1),
                                                    ))
                                                    .child(anchor_button(
                                                        format!("prov-right-{si}"),
                                                        "→",
                                                        tr!("Move anchor right (or swap order with next anchor)"),
                                                        provenance_anchors::AnchorMove::Nudge(1),
                                                    ))
                                                })
                                                .when(can_move_to_caret, |r| {
                                                    r.child(anchor_button(
                                                        format!("prov-caret-{si}"),
                                                        tr!("Move to Caret"),
                                                        tr!("Move this empty anchor to the current text cursor position"),
                                                        provenance_anchors::AnchorMove::ToCaret,
                                                    ))
                                                })
                                                .when(is_stale, |r| {
                                                    r.child(
                                                        div()
                                                            .id(ElementId::Name(SharedString::from(
                                                                format!("prov-upd-{si}"),
                                                            )))
                                                            .px_1p5()
                                                            .py(px(1.0))
                                                            .rounded_sm()
                                                            .bg(rgb(ACCENT_BLUE))
                                                            .text_size(px(9.5))
                                                            .text_color(rgb(0xffffff))
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(
                                                                move |app, _, _, cx| {
                                                                    app.reprocess_single_provenance_span(
                                                                        &fk_upd, &sid_upd, cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child(tr!("Update")),
                                                    )
                                                })
                                                .child(
                                                    div()
                                                        .id(ElementId::Name(SharedString::from(
                                                            format!("prov-det-{si}"),
                                                        )))
                                                        .px_1()
                                                        .py(px(1.0))
                                                        .rounded_sm()
                                                        .bg(rgb(BG_CARD))
                                                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                        .text_size(px(9.5))
                                                        .text_color(rgb(TEXT_MUTED))
                                                        .cursor_pointer()
                                                        .tooltip(make_tooltip(if is_anchor {
                                                            tr!("Remove this empty variable anchor")
                                                        } else {
                                                            tr!("Keep the text as manual text and stop tracking this variable")
                                                        }))
                                                        .on_click(cx.listener(
                                                            move |app, _, _, cx| {
                                                                app.detach_single_provenance_span(
                                                                    &fk_det, &sid_det, cx,
                                                                );
                                                            },
                                                        ))
                                                        .child(if is_anchor { tr!("Remove Anchor") } else { tr!("Detach") }),
                                                ),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.0))
                                        .text_color(rgb(TEXT_SECONDARY))
                                        .child(current_preview),
                                )
                                .when_some(diff_preview, |c, dp| {
                                    c.child(
                                        div()
                                            .text_size(px(10.0))
                                            .text_color(rgb(0xfdba74))
                                            .child(dp),
                                    )
                                })
                                .when(is_anchor && !is_stale, |c| {
                                    c.child(
                                        div()
                                            .text_size(px(9.5))
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(provenance_anchors::EMPTY_ANCHOR_HELP),
                                    )
                                })
                        })),
                )
            })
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
                                        .child(tr!("FACES IN PHOTO (%lld)", active_photo_faces.len())),
                                )
                                .child(
                                    div()
                                        .text_size(px(9.5))
                                        .text_color(rgb(TEXT_MUTED))
                                        .child(tr!("L → R")),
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
                                            .unwrap_or_else(|| tr!("Unnamed").to_string());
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
                                                tr!("Already in Person Shown")
                                            } else if name_opt.is_some() {
                                                tr!("Click to add to Person Shown")
                                            } else {
                                                tr!("Click to name this face group")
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
            .child(field_header(tr!("Headline"), Some(InputFieldId::Headline), None, cx))
            .child(self.render_text_box(
                InputFieldId::Headline,
                &self.form.headline,
                tr!("Enter headline"),
                false,
                cx,
            ))
            .when_some(
                active_mention
                    .as_ref()
                    .filter(|(fid, _, _)| *fid == InputFieldId::Headline)
                    .cloned(),
                |col, (fid, q, matches)| {
                    col.child(self.render_inline_mention_popover(fid, q, matches, cx))
                },
            )
            .when_some(
                mention_hint.filter(|h| h.field_id == InputFieldId::Headline),
                |col, hint| col.child(self.render_inline_mention_missing_list_hint(hint, cx)),
            )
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
                        .child(tr!("Preview: %@", resolved)),
                )
            })
            // Description
            .child(field_header(
                tr!("Description"),
                Some(InputFieldId::Description),
                Some(self.render_dictation_mic_button(cx).into_any_element()),
                cx,
            ))
            .child(self.render_text_box(
                InputFieldId::Description,
                &self.form.description,
                tr!("{dateCaptured:YYYY-MM-DD}, {city}: {persons:titleFirst} (type @person or #keyword)"),
                true,
                cx,
            ))
            .when_some(
                active_mention
                    .as_ref()
                    .filter(|(fid, _, _)| *fid == InputFieldId::Description)
                    .cloned(),
                |col, (fid, q, matches)| {
                    col.child(self.render_inline_mention_popover(fid, q, matches, cx))
                },
            )
            .when_some(
                mention_hint.filter(|h| h.field_id == InputFieldId::Description),
                |col, hint| col.child(self.render_inline_mention_missing_list_hint(hint, cx)),
            )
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
                        .child(tr!("Preview: %@", resolved)),
                )
            })
            // Keywords chips + compact action popover (Copy / Show in List or Add to List / Remove, PR #163)
            .child(field_header(tr!("Keywords"), None, None, cx))
            .when(!self.form.keywords.is_empty(), |col| {
                let active_kw_pop = self
                    .active_chip_popover
                    .and_then(|(is_p, idx)| (!is_p).then_some(idx))
                    .and_then(|idx| self.form.keywords.get(idx).map(|kw| (idx, kw.clone())));
                col.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .children(self.form.keywords.iter().enumerate().map(|(i, kw)| {
                            let kw_rm = kw.clone();
                            let selected_chip = self.active_chip_popover == Some((false, i));
                            div()
                                .id(ElementId::Name(SharedString::from(format!(
                                    "kw-chip-{i}"
                                ))))
                                .max_w_full()
                                .min_w_0()
                                .px_2()
                                .py(px(2.0))
                                .rounded_full()
                                .bg(if selected_chip {
                                    rgb(0x253858)
                                } else {
                                    rgb(BG_CARD)
                                })
                                .border_1()
                                .border_color(if selected_chip {
                                    rgb(ACCENT_BLUE)
                                } else {
                                    rgb(BORDER_SUBTLE)
                                })
                                .hover(|s| s.border_color(rgb(0x60a5fa)))
                                .flex()
                                .items_center()
                                .gap_1()
                                .text_xs()
                                .text_color(rgb(TEXT_PRIMARY))
                                .cursor_pointer()
                                .tooltip(make_tooltip(tr!("Click for Copy / Structured List actions")))
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    app.active_chip_popover =
                                        if app.active_chip_popover == Some((false, i)) {
                                            None
                                        } else {
                                            Some((false, i))
                                        };
                                    cx.notify();
                                }))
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
                                            cx.stop_propagation();
                                            app.active_chip_popover = None;
                                            app.form.remove_keyword_in_form(&kw_rm);
                                            cx.notify();
                                        }))
                                        .child("×"),
                                )
                        })),
                )
                .when_some(active_kw_pop, |c, (_, kw_text)| {
                    let in_list = self
                        .structured_keyword_lists
                        .iter()
                        .any(|l| l.contains_canonical_name(&kw_text));
                    let kw_copy = kw_text.clone();
                    let kw_list = kw_text.clone();
                    let kw_del = kw_text.clone();
                    c.child(
                        div()
                            .px_2()
                            .py(px(4.0))
                            .rounded_md()
                            .bg(rgb(0x1a202c))
                            .border_1()
                            .border_color(rgb(0x36507a))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_1p5()
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_size(px(10.5))
                                    .text_color(rgb(0xbfdbfe))
                                    .child(kw_text),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        div()
                                            .id("kw-pop-copy")
                                            .size(px(22.0))
                                            .rounded_sm()
                                            .bg(rgb(BG_CARD))
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .tooltip(make_tooltip(tr!("Copy keyword")))
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    kw_copy.clone(),
                                                ));
                                                app.active_chip_popover = None;
                                                app.status_message =
                                                    tr!("Copied '%@'", kw_copy);
                                                cx.notify();
                                            }))
                                            .child(icons::icon(icons::COPY, 11.5, TEXT_PRIMARY)),
                                    )
                                    .child(
                                        div()
                                            .id("kw-pop-list")
                                            .h(px(22.0))
                                            .px_1p5()
                                            .rounded_sm()
                                            .bg(rgb(BG_CARD))
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .flex()
                                            .items_center()
                                            .gap(px(3.0))
                                            .text_size(px(10.0))
                                            .text_color(rgb(0x93c5fd))
                                            .cursor_pointer()
                                            .tooltip(make_tooltip(if in_list {
                                                tr!("Show in Structured Keywords")
                                            } else {
                                                tr!("Add to Structured Keywords")
                                            }))
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                app.active_chip_popover = None;
                                                let name = kw_list.clone();
                                                app.request_structured_list(
                                                    StructuredListKind::Keywords,
                                                    if in_list {
                                                        StructuredListRequestKind::ShowEntry(name)
                                                    } else {
                                                        StructuredListRequestKind::Add(name)
                                                    },
                                                    cx,
                                                );
                                            }))
                                            .child(if in_list { tr!("Show") } else { tr!("+ List") }),
                                    )
                                    .child(
                                        div()
                                            .id("kw-pop-rm")
                                            .size(px(22.0))
                                            .rounded_sm()
                                            .bg(rgb(0x3a1d20))
                                            .hover(|s| s.bg(rgb(0x5c2328)))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .tooltip(make_tooltip(tr!("Remove keyword")))
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                app.form.remove_keyword_in_form(&kw_del);
                                                app.active_chip_popover = None;
                                                cx.notify();
                                            }))
                                            .child(icons::icon(icons::TRASH, 11.0, 0xfca5a5)),
                                    ),
                            ),
                    )
                })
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
                                    .tooltip(make_tooltip(tr!("Present on %lld/%lld selected photos — click to apply to all", cnt, sel_count)))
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
                tr!("Add keyword (press Enter)"),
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
                                    .tooltip(make_tooltip(tr!("From %@: %@", list_name, label)))
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        let policy = app.approved_keyword_policy();
                                        for tag in entry_apply.resolved_tags(
                                            app.include_parent_keyword,
                                            app.include_keyword_synonyms,
                                        ) {
                                            if policy.allows(app.keyword_is_approved(&tag), true) {
                                                app.form.add_keyword_in_form(&tag);
                                            }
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
            // Priority strip: every folder priority slot as a toggle (SwiftUI MP:467-760)
            .children(priority_strip)
            // Person Shown chips + add input + Priority People editor & Team Manager buttons
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .mt_1()
                    .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child(tr!("Person Shown")))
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
                                        tr!("Edit prioritized people for this folder / linked mission"),
                                    ))
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.show_folder_people_editor =
                                            !app.show_folder_people_editor;
                                        cx.notify();
                                    }))
                                    .child(if active_folder_explicit_people.is_empty() {
                                        tr!("Priority").to_string()
                                    } else {
                                        tr!("Priority (%lld)", active_folder_explicit_people.len())
                                    }),
                            )
                            .child(
                                div()
                                    .id("btn-insp-open-teams")
                                    .px_1p5()
                                    .py(px(1.0))
                                    .rounded_sm()
                                    .bg(if self.teams_library_open() {
                                        rgb(0x283a56)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                    .text_size(px(10.0))
                                    .text_color(rgb(0x93c5fd))
                                    .cursor_pointer()
                                    .tooltip(make_tooltip(tr!("Open the Teams Library (Shift+T)")))
                                    .on_click(cx.listener(|app, _, _, cx| app.toggle_teams_library(cx)))
                                    .child(if self.team_store.active_team_ids.is_empty() {
                                        tr!("Teams").to_string()
                                    } else {
                                        tr!("Teams (%lld)", self.team_store.active_team_ids.len())
                                    }),
                            ),
                    ),
            )
            // Inline Folder Priority People quick editor (synced two-way with linked Mission)
            .when(self.show_folder_people_editor, |col| {
                let buckets = group_mission_people_by_category(&active_folder_explicit_people);
                let title_label = active_mission_title
                    .as_deref()
                    .map(|t| tr!("Mission priority · %@", t))
                    .unwrap_or_else(|| tr!("Folder Priority People").to_string());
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
                                                    .child(tr!("Undo")),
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
                                                    .child(tr!("Clear")),
                                            )
                                        }),
                                ),
                        )
                        .child(self.render_text_box(
                            InputFieldId::FolderQuickAddPerson,
                            &self.folder_quick_add_person_buf,
                            tr!("Add person or SPS category (Enter)…"),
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
                                    .child(tr!("No prioritized people yet — add names or Person Names categories above.")),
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
                                                        tr!("Show less").to_string()
                                                    } else {
                                                        tr!("Show %lld more", hidden)
                                                    }),
                                            )
                                        }),
                                )
                        })),
                )
            })
            .when(!self.form.person_shown.is_empty(), |col| {
                let active_per_pop = self
                    .active_chip_popover
                    .and_then(|(is_p, idx)| is_p.then_some(idx))
                    .and_then(|idx| self.form.person_shown.get(idx).map(|p| (idx, p.clone())));
                col.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .children(self.form.person_shown.iter().enumerate().map(|(i, person)| {
                            let person_rm = person.clone();
                            let p_title = person_titles
                                .get(&crate::structured_import::canonical_keyword_key(person))
                                .cloned();
                            let selected_chip = self.active_chip_popover == Some((true, i));
                            div()
                                .id(ElementId::Name(SharedString::from(format!(
                                    "per-chip-{i}"
                                ))))
                                .max_w_full()
                                .min_w_0()
                                .px_2()
                                .py(px(2.0))
                                .rounded_full()
                                .bg(if selected_chip {
                                    rgb(0x3a2d5c)
                                } else {
                                    rgb(0x28233a)
                                })
                                .border_1()
                                .border_color(if selected_chip {
                                    rgb(0xa78bfa)
                                } else {
                                    rgb(0x5b4699)
                                })
                                .hover(|s| s.border_color(rgb(0xc4b5fd)))
                                .flex()
                                .items_center()
                                .gap_1()
                                .text_xs()
                                .text_color(rgb(TEXT_PRIMARY))
                                .cursor_pointer()
                                .tooltip(make_tooltip(if let Some(ref t) = p_title {
                                    tr!("%@ (%@) — click for Copy / Structured List actions", person, t)
                                } else {
                                    tr!("Click for Copy / Structured List actions").to_string()
                                }))
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    app.active_chip_popover =
                                        if app.active_chip_popover == Some((true, i)) {
                                            None
                                        } else {
                                            Some((true, i))
                                        };
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .child(person.clone()),
                                )
                                .when_some(p_title, |chip, t| {
                                    chip.child(
                                        div()
                                            .flex_shrink_0()
                                            .text_size(px(10.0))
                                            .text_color(rgb(0xc4b5fd))
                                            .child(format!("· {t}")),
                                    )
                                })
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
                                            cx.stop_propagation();
                                            app.active_chip_popover = None;
                                            app.form.remove_person_in_form(&person_rm);
                                            cx.notify();
                                        }))
                                        .child("×"),
                                )
                        })),
                )
                .when_some(active_per_pop, |c, (_, person_text)| {
                    let in_list = self
                        .structured_person_shown
                        .contains_canonical_name(&person_text);
                    let p_title = person_titles
                        .get(&crate::structured_import::canonical_keyword_key(&person_text))
                        .cloned();
                    let p_copy = person_text.clone();
                    let p_list = person_text.clone();
                    let p_del = person_text.clone();
                    c.child(
                        div()
                            .px_2()
                            .py(px(4.0))
                            .rounded_md()
                            .bg(rgb(0x211b30))
                            .border_1()
                            .border_color(rgb(0x6d55b8))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_1p5()
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_size(px(10.5))
                                    .text_color(rgb(0xe9d5ff))
                                    .child(if let Some(t) = p_title {
                                        format!("{person_text} — {t}")
                                    } else {
                                        person_text
                                    }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        div()
                                            .id("per-pop-copy")
                                            .size(px(22.0))
                                            .rounded_sm()
                                            .bg(rgb(BG_CARD))
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .tooltip(make_tooltip(tr!("Copy person name")))
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    p_copy.clone(),
                                                ));
                                                app.active_chip_popover = None;
                                                app.status_message =
                                                    tr!("Copied '%@'", p_copy);
                                                cx.notify();
                                            }))
                                            .child(icons::icon(icons::COPY, 11.5, TEXT_PRIMARY)),
                                    )
                                    .child(
                                        div()
                                            .id("per-pop-list")
                                            .h(px(22.0))
                                            .px_1p5()
                                            .rounded_sm()
                                            .bg(rgb(BG_CARD))
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .flex()
                                            .items_center()
                                            .gap(px(3.0))
                                            .text_size(px(10.0))
                                            .text_color(rgb(0xc4b5fd))
                                            .cursor_pointer()
                                            .tooltip(make_tooltip(if in_list {
                                                tr!("Show in Person Names")
                                            } else {
                                                tr!("Add to Person Names")
                                            }))
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                app.active_chip_popover = None;
                                                let name = p_list.clone();
                                                app.request_structured_list(
                                                    StructuredListKind::PersonNames,
                                                    if in_list {
                                                        StructuredListRequestKind::ShowEntry(name)
                                                    } else {
                                                        StructuredListRequestKind::Add(name)
                                                    },
                                                    cx,
                                                );
                                            }))
                                            .child(if in_list { tr!("Show") } else { tr!("+ List") }),
                                    )
                                    .child(
                                        div()
                                            .id("per-pop-rm")
                                            .size(px(22.0))
                                            .rounded_sm()
                                            .bg(rgb(0x3a1d20))
                                            .hover(|s| s.bg(rgb(0x5c2328)))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .tooltip(make_tooltip(tr!("Remove person")))
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                app.form.remove_person_in_form(&p_del);
                                                app.active_chip_popover = None;
                                                cx.notify();
                                            }))
                                            .child(icons::icon(icons::TRASH, 11.0, 0xfca5a5)),
                                    ),
                            ),
                    )
                })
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
                                    .tooltip(make_tooltip(tr!("Present on %lld/%lld selected photos — click to apply to all", cnt, sel_count)))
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
                tr!("Add person or team code (e.g. 9, nor9 — Enter)"),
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
            // With the priority strip showing, this list is only the typeahead for the typed name.
            .when(
                !person_shown_suggestions.is_empty()
                    && (!add_person_query.is_empty() || !has_priority_strip),
                |col| {
                let header_text = if add_person_query.is_empty() {
                    if let Some(ref mt) = active_mission_title {
                        Some(tr!("Mission priority · %@:", mt))
                    } else if !self.team_store.active_team_ids.is_empty() {
                        Some(tr!("Match roster priority:").to_string())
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
                            let is_mission = badge.as_deref() == Some(tr!("Mission"));
                            let is_roster = badge.as_deref() == Some(tr!("Roster"));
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
            .children(self.render_previous_photo_people_strip(cx))
            // Copyright
            .child(field_header(tr!("Copyright"), Some(InputFieldId::Copyright), None, cx))
            .child(self.render_text_box(
                InputFieldId::Copyright,
                &self.form.copyright,
                tr!("© {year} Name / Agency"),
                false,
                cx,
            ))
            // Creator
            .child(field_header(tr!("Creator"), Some(InputFieldId::Creator), None, cx))
            .child(self.render_text_box(
                InputFieldId::Creator,
                &self.form.creator,
                tr!("Separate multiple creators with semicolons"),
                false,
                cx,
            ))
            // Rights Usage Terms (multi-line)
            .child(field_header(
                tr!("Rights Usage Terms"),
                Some(InputFieldId::RightsUsageTerms),
                None,
                cx,
            ))
            .child(self.render_text_box(
                InputFieldId::RightsUsageTerms,
                &self.form.rights_usage_terms,
                tr!("Enter permitted uses or restrictions"),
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
                            format!("▾ {}", tr!("Editorial & Wire Details"))
                        } else {
                            format!("▸ {}", tr!("Editorial & Wire Details"))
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
                            tr!("Title / Object Name (dc:title)"),
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::ExtendedDescription,
                            &self.form.extended_description,
                            tr!("Extended Description / Accessibility Alt Text (@person or #keyword)"),
                            true,
                            cx,
                        ))
                        .when_some(
                            active_mention
                                .as_ref()
                                .filter(|(fid, _, _)| *fid == InputFieldId::ExtendedDescription)
                                .cloned(),
                            |col, (fid, q, matches)| {
                                col.child(self.render_inline_mention_popover(fid, q, matches, cx))
                            },
                        )
                        .when_some(
                            mention_hint
                                .filter(|h| h.field_id == InputFieldId::ExtendedDescription),
                            |col, hint| {
                                col.child(self.render_inline_mention_missing_list_hint(hint, cx))
                            },
                        )
                        .child(self.render_text_box(
                            InputFieldId::DateCreated,
                            &self.form.date_created,
                            tr!("Date Created (ISO 8601 e.g. 2026-06-15T14:30:00+02:00)"),
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::Urgency,
                            &self.form.urgency,
                            tr!("Wire Urgency (1=High .. 8=Low)"),
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::Event,
                            &self.form.event,
                            tr!("Event / Assignment"),
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::Instructions,
                            &self.form.instructions,
                            tr!("Special Instructions / Embargo"),
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::JobId,
                            &self.form.job_id,
                            tr!("Transmission Ref / Job ID"),
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::CaptionWriter,
                            &self.form.caption_writer,
                            tr!("Caption Writer"),
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::CreatorJobTitle,
                            &self.form.creator_job_title,
                            tr!("Creator's Job Title"),
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::OrganisationInImage,
                            &self.form.organisation_in_image,
                            tr!("Organisation Shown (semicolon separated)"),
                            false,
                            cx,
                        ))
                        .children(self.vocabulary_text_boxes(cx))
                        .child(self.render_text_box(
                            InputFieldId::WebStatement,
                            &self.form.web_statement,
                            tr!("Web Statement of Rights (URL)"),
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::DigitalImageGuid,
                            &self.form.digital_image_guid,
                            tr!("Digital Image GUID"),
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::ImageSupplierName,
                            &self.form.image_supplier_name,
                            tr!("Image Supplier Name (PLUS)"),
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::ImageSupplierId,
                            &self.form.image_supplier_id,
                            tr!("Image Supplier ID (PLUS)"),
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::ImageSupplierImageId,
                            &self.form.image_supplier_image_id,
                            tr!("Image Supplier Image ID (PLUS)"),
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
                            format!("▾ {}", tr!("Creator Contact Information"))
                        } else {
                            format!("▸ {}", tr!("Creator Contact Information"))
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
                            tr!("Credit / Agency"),
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::Source,
                            &self.form.source,
                            tr!("Source"),
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::ContactEmail,
                            &self.form.contact_email,
                            tr!("Email"),
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::ContactPhone,
                            &self.form.contact_phone,
                            tr!("Phone"),
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::ContactWebsite,
                            &self.form.contact_website,
                            tr!("Website"),
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::ContactCity,
                            &self.form.contact_city,
                            tr!("Contact City"),
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::ContactCountry,
                            &self.form.contact_country,
                            tr!("Contact Country"),
                            false,
                            cx,
                        )),
                )
            })
            // Collapsible: Location — the legacy `photoshop:City`/`State`/`Country`,
            // `Iptc4xmpCore:Location`/`CountryCode` fields. SwiftUI keeps these in its main field
            // list, so Settings → Metadata's "Location Created" toggle doesn't hide them.
            .child(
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
                        format!("▾ {}", tr!("Location"))
                    } else {
                        format!("▸ {}", tr!("Location"))
                    }),
            )
            .when(self.expand_loc_created, |col| {
                col.child(
                    div()
                        .pl_2()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(self.render_text_box(
                            InputFieldId::LocCreatedSublocation,
                            &self.form.loc_created_sublocation,
                            tr!("Sublocation / Venue"),
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::LocCreatedCity,
                            &self.form.loc_created_city,
                            tr!("City"),
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::LocCreatedState,
                            &self.form.loc_created_state,
                            tr!("State / Province"),
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::LocCreatedCountry,
                            &self.form.loc_created_country,
                            tr!("Country"),
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::LocCreatedCountryCode,
                            &self.form.loc_created_country_code,
                            tr!("Country ISO Code (e.g. NOR)"),
                            false,
                            cx,
                        )),
                )
            })
            // Collapsible: Location Created — the structured `Iptc4xmpExt:LocationCreated` list
            // (SwiftUI's structured editorial editor; hideable from Settings → Metadata).
            .when(self.show_inspector_loc_created, |col| {
                col.child(
                    div()
                        .id("toggle-struct-loc-created")
                        .py_1()
                        .text_xs()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(rgb(TEXT_PRIMARY))
                        .cursor_pointer()
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.expand_struct_loc_created = !app.expand_struct_loc_created;
                            cx.notify();
                        }))
                        .child(if self.expand_struct_loc_created {
                            format!("▾ {}", tr!("Location Created"))
                        } else {
                            format!("▸ {}", tr!("Location Created"))
                        }),
                )
            })
            .when(
                self.show_inspector_loc_created && self.expand_struct_loc_created,
                |col| {
                    if self.form.is_multi {
                        return col.child(
                            div()
                                .pl_2()
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
                                .child(tr!("Structured locations can be edited one image at a time.")),
                        );
                    }
                    let extra = self.form.extra_locations_created;
                    col.child(
                        div()
                            .pl_2()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(self.render_text_box(
                                InputFieldId::StructLocCreatedSublocation,
                                &self.form.struct_loc_created_sublocation,
                                tr!("Sublocation Created"),
                                false,
                                cx,
                            ))
                            .child(self.render_text_box(
                                InputFieldId::StructLocCreatedCity,
                                &self.form.struct_loc_created_city,
                                tr!("City Created"),
                                false,
                                cx,
                            ))
                            .child(self.render_text_box(
                                InputFieldId::StructLocCreatedState,
                                &self.form.struct_loc_created_state,
                                tr!("State Created"),
                                false,
                                cx,
                            ))
                            .child(self.render_text_box(
                                InputFieldId::StructLocCreatedCountry,
                                &self.form.struct_loc_created_country,
                                tr!("Country Created"),
                                false,
                                cx,
                            ))
                            .child(self.render_text_box(
                                InputFieldId::StructLocCreatedCountryCode,
                                &self.form.struct_loc_created_country_code,
                                tr!("Country ISO Code"),
                                false,
                                cx,
                            ))
                            .when(extra > 0, |d| {
                                d.child(
                                    div().text_xs().text_color(rgb(TEXT_MUTED)).child(if extra == 1 {
                                        tr!("+1 more location kept as written").to_string()
                                    } else {
                                        tr!("+%lld more locations kept as written", extra)
                                    }),
                                )
                            }),
                    )
                },
            )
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
                            format!("▾ {}", tr!("Location Shown"))
                        } else {
                            format!("▸ {}", tr!("Location Shown"))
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
                            tr!("Sublocation Shown"),
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::LocShownCity,
                            &self.form.loc_shown_city,
                            tr!("City Shown"),
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::LocShownState,
                            &self.form.loc_shown_state,
                            tr!("State Shown"),
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::LocShownCountry,
                            &self.form.loc_shown_country,
                            tr!("Country Shown"),
                            false,
                            cx,
                        ))
                        .child(self.render_text_box(
                            InputFieldId::LocShownCountryCode,
                            &self.form.loc_shown_country_code,
                            tr!("Country ISO Code"),
                            false,
                            cx,
                        )),
                )
            })
            // Digital Source Type selector (IPTC NewsCodes)
            .child(field_header(tr!("Digital Source Type"), None, None, cx))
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
                    .tooltip(make_tooltip(tr!("IPTC NewsCodes Digital Source Type (click to cycle)")))
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.form.digital_source_type = app.form.digital_source_type.next();
                        app.form.touched_digital_source = true;
                        app.form.dirty = true;
                        cx.notify();
                    }))
                    .child(self.form.digital_source_type.localized_label())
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
                                    .child(tr!("Location")),
                            )
                            // Inline unified place search + coordinate input right on header row (PR #149)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(90.0))
                                    .child(self.render_text_box(
                                        InputFieldId::GpsMapSearch,
                                        &self.gps_map_search_buf,
                                        tr!("Place or lat, lon…"),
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
                                            .tooltip(make_tooltip(tr!("Apply coordinates or search place")))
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
                                                    app.status_message = tr!("Set GPS to %.6f, %.6f", lat, lon);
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
                                                .tooltip(make_tooltip(tr!("Copy %@: %@", fmt_label, copy_text)))
                                                .on_click(cx.listener(move |app, _, _, cx| {
                                                    cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone()));
                                                    app.status_message = tr!("Copied GPS (%@): %@", fmt_label, copy_text);
                                                    cx.notify();
                                                }))
                                                .child(tr!("Copy")),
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
                                                .tooltip(make_tooltip(tr!("Coordinate format (DD / DMS / DDM)")))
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
                                                    tr!("Reverse geocode GPS → Location Created (Shift+Click → Location Shown)"),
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
                                                .tooltip(make_tooltip(tr!("Clear GPS coordinates")))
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
                                            .tooltip(make_tooltip(tr!("Toggle interactive GPS map")))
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
                                .children([(0u8, tr!("Decimal (DD)")), (1u8, "DMS"), (2u8, "DDM")].into_iter().map(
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
                                tr!("Lat"),
                                false,
                                cx,
                            )))
                            .child(div().flex_1().child(self.render_text_box(
                                InputFieldId::GpsLon,
                                &self.form.gps_lon,
                                tr!("Lon"),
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
                                            .tooltip(make_tooltip(tr!("Fill IPTC Location Created")))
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
                                            .tooltip(make_tooltip(tr!("Fill IPTC Location Shown")))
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
