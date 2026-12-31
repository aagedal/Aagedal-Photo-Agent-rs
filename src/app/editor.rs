use super::*;

impl PhotoApp {
    // -------------------------------------------------------------------------
    // Editor pipeline (RAW linear development, sliders, XMP save, export)
    // -------------------------------------------------------------------------

    pub(super) fn effective_raw_decode_profile(&self, path: &Path) -> RawDecodeProfile {
        self.edits
            .get(path)
            .and_then(|e| e.raw_decode_profile)
            .unwrap_or(self.default_raw_decode_profile)
    }

    /// Returns the secondary photo index for live color-matching comparison in Develop.
    pub(super) fn develop_color_match_partner_index(&self) -> Option<usize> {
        let primary = self.primary_index?;
        if let Some(&other) = self.selected_indices.iter().find(|&&i| i != primary) {
            return Some(other);
        }
        if primary + 1 < self.photos.len() {
            Some(primary + 1)
        } else if primary > 0 {
            Some(primary - 1)
        } else {
            None
        }
    }

    pub(super) fn set_per_image_raw_decode_profile(
        &mut self,
        profile: Option<RawDecodeProfile>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = self.editing_path.clone() else {
            return;
        };
        self.update_current_edits(
            |s| {
                s.raw_decode_profile = profile;
            },
            true,
            window,
            cx,
        );
        // Force a fresh RAW decode with the new profile if this is a RAW photo
        if let Some(idx) = self.photos.iter().position(|p| p.path == path)
            && self.photos[idx].is_raw
        {
            self.working = None;
            self.working_proxy_interactive = None;
            self.edit_base_cache = None;
            self.open_in_editor(idx, window, cx);
        } else {
            let label = profile.map(|p| p.label()).unwrap_or(tr!("Default"));
            self.status_message = tr!("RAW Decode Profile: %@", label);
            cx.notify();
        }
    }

    /// Flush any active Develop slider, curve, crop, mask, or speed-edit drag back to the current
    /// photo/layer before switching photos or layers (SwiftUI PR #154 `0f11082d`).
    pub(super) fn flush_active_develop_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let had_drag = self.active_drag.is_some()
            || self.tone_curve_drag.is_some()
            || self.crop_drag_kind.is_some()
            || self.layer_canvas_dragging
            || self.speed_edit_drag.is_some();
        if had_drag {
            self.active_drag = None;
            self.tone_curve_drag = None;
            self.crop_drag_kind = None;
            self.crop_drag_start = None;
            self.layer_canvas_dragging = false;
            self.layer_drag_start = None;
            self.ai_box_drag_start = None;
            self.ai_box_drag_start_px = None;
            self.ai_box_drag_curr = None;
            self.speed_edit_drag = None;
            self.finish_edit_drag(window, cx);
        }
    }

    pub(super) fn open_in_editor(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.photos.get(index).cloned() else {
            return;
        };
        if is_view_only_path(&entry.path) {
            self.status_message = tr!("%@ is view-only (PSD/PSB) — open in Loupe (Space) to inspect", entry.file_name);
            cx.notify();
            return;
        }
        self.flush_active_develop_drag(window, cx);
        self.exit_loupe_fullscreen_if_needed(window);
        if self.mode == ViewMode::Edit {
            if self.editing_path.as_ref() != Some(&entry.path) {
                self.persist_current_edits_to_xmp();
            }
        } else {
            self.maybe_auto_save_dirty_form(cx);
        }
        self.close_detached_scopes_if_leaving(ViewMode::Edit, cx);
        // Preserve multi-selection when opening Develop on one of several selected photos
        // so live Multi-Select Global Editing applies across the entire selection!
        if !(self.selected_indices.len() > 1 && self.selected_indices.contains(&index)) {
            self.selected_indices.clear();
            self.selected_indices.insert(index);
        }
        self.primary_index = Some(index);
        self.sync_form_from_selection();
        self.set_main_view_mode(ViewMode::Edit);
        self.focus_handle.focus(window, cx);
        self.show_before = false;
        self.active_input = None;
        self.selected_layer_id = None;
        self.brush_painting = false;
        self.layer_canvas_dragging = false;
        self.layer_drag_start = None;
        self.ai_box_drag_start = None;
        self.ai_box_drag_start_px = None;
        self.ai_box_drag_curr = None;
        self.ai_mask_request_seq = self.ai_mask_request_seq.wrapping_add(1);
        self.ai_mask_busy = false;
        self.edit_cursor_local = None;

        if self.editing_path.as_ref() == Some(&entry.path) && self.working.is_some() {
            self.reprocess_preview(window, cx);
            return;
        }

        self.editing_path = Some(entry.path.clone());
        self.working = None;
        self.working_proxy_interactive = None;
        self.edit_base_cache = None;
        self.rendered_hdr_linear = None;
        if let Some(old) = self.rendered_preview.take() {
            let _ = window.drop_image(old);
        }
        self.edit_load_gen += 1;
        let generation = self.edit_load_gen;
        self.is_developing_raw = entry.is_raw;
        self.activity_text = tr!("Developing %@...", entry.file_name);
        self.status_message = if entry.is_raw {
            tr!("Opening %@ — developing linear RAW...", entry.file_name)
        } else {
            tr!("Loading %@...", entry.file_name)
        };
        cx.notify();

        let decoder = self.decoder.clone();
        let path = entry.path.clone();
        let is_raw = entry.is_raw;
        let raw_profile = self.effective_raw_decode_profile(&entry.path);

        cx.spawn_in(window, async move |this, cx| {
            if is_raw {
                let dec_fast = decoder.clone();
                let p_fast = path.clone();
                let fast_res = cx
                    .background_executor()
                    .spawn(async move { dec_fast.load_fast_preview(&p_fast, 1600) })
                    .await;

                if let Ok(fast_working) = fast_res {
                    let keep = this
                        .update_in(cx, |app, window, cx| {
                            if app.edit_load_gen != generation {
                                return false;
                            }
                            let proxy_interactive = (fast_working.linear.width.max(fast_working.linear.height) > INTERACTIVE_DRAG_MAX_EDGE)
                                .then(|| fast_working.linear.downscale_max_edge(INTERACTIVE_DRAG_MAX_EDGE));
                            app.working = Some(fast_working);
                            app.working_proxy_interactive = proxy_interactive;
                            app.edit_base_cache = None;
                            app.reprocess_preview(window, cx);
                            true
                        })
                        .unwrap_or(false);
                    if !keep {
                        return;
                    }
                }
            }

            let dec_full = decoder.clone();
            let p_full = path.clone();
            let full_res = cx
                .background_executor()
                .spawn(async move {
                    dec_full.load_linear_working_with_profile(&p_full, WORKING_MAX_EDGE, raw_profile)
                })
                .await;

            let _ = this.update_in(cx, |app, window, cx| {
                if app.edit_load_gen != generation {
                    return;
                }
                app.is_developing_raw = false;
                app.activity_text = "Idle".to_string();
                match full_res {
                    Ok(decoded) => {
                        if let Some(tech) = app.technical_map.get_mut(&entry.path) {
                            tech.width = decoded.meta.orig_width;
                            tech.height = decoded.meta.orig_height;
                            if tech.camera.is_none() {
                                tech.camera = decoded.meta.camera.clone();
                            }
                            if tech.lens.is_none() {
                                tech.lens = decoded.meta.lens.clone();
                            }
                        }
                        let is_hdr_source = decoded.meta.is_hdr;
                        app.status_message = if is_hdr_source {
                            tr!(
                                "Developed %@ (%lld×%lld linear HDR) in %.0f ms",
                                entry.file_name,
                                decoded.linear.width,
                                decoded.linear.height,
                                decoded.total_ms
                            )
                        } else {
                            tr!(
                                "Developed %@ (%lld×%lld linear proxy) in %.0f ms",
                                entry.file_name,
                                decoded.linear.width,
                                decoded.linear.height,
                                decoded.total_ms
                            )
                        };
                        // Auto-enable HDR editing when opening an HDR image with no prior edits
                        if is_hdr_source {
                            let ed = app.edits.entry(entry.path.clone()).or_default();
                            if !ed.hdr_enabled && ed.is_identity() {
                                ed.hdr_enabled = true;
                            }
                            if app.scope_scale == ScopeScale::Sdr {
                                app.scope_scale = ScopeScale::HdrStops;
                            }
                        }
                        let proxy_interactive = (decoded.linear.width.max(decoded.linear.height) > INTERACTIVE_DRAG_MAX_EDGE)
                            .then(|| decoded.linear.downscale_max_edge(INTERACTIVE_DRAG_MAX_EDGE));
                        app.working = Some(decoded);
                        app.working_proxy_interactive = proxy_interactive;
                        app.edit_base_cache = None;
                        app.reprocess_preview(window, cx);
                    }
                    Err(err) => {
                        app.status_message = tr!("Decode error: %@", err);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub(super) fn current_edits(&self) -> EditSettings {
        self.editing_path
            .as_ref()
            .and_then(|p| self.edits.get(p).cloned())
            .unwrap_or_default()
    }

    pub(super) fn push_edit_undo(&mut self, path: &PathBuf, prev: EditSettings) {
        let stack = self.edit_undo_stack.entry(path.clone()).or_default();
        if stack.last() != Some(&prev) {
            stack.push(prev);
            if stack.len() > 64 {
                stack.remove(0);
            }
        }
        self.edit_redo_stack.remove(path);
    }

    pub(super) fn validate_selected_layer_id(&mut self) {
        if let Some(lid) = self.selected_layer_id {
            let exists = self
                .current_edits()
                .layers
                .iter()
                .any(|l| l.id == lid);
            if !exists {
                self.selected_layer_id = None;
                self.brush_painting = false;
            }
        }
    }

    pub(super) fn undo_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.editing_path.clone() else {
            return;
        };
        let Some(prev) = self
            .edit_undo_stack
            .get_mut(&path)
            .and_then(|stack| stack.pop())
        else {
            self.status_message = tr!("Nothing to undo in Edit mode").to_string();
            cx.notify();
            return;
        };
        let cur = self.edits.get(&path).cloned().unwrap_or_default();
        self.edit_redo_stack
            .entry(path.clone())
            .or_default()
            .push(cur);
        self.edits.insert(path.clone(), prev);
        self.validate_selected_layer_id();
        self.persist_current_edits_to_xmp();
        self.invalidate_preview_cache(&path, window);
        self.reprocess_preview(window, cx);
        self.status_message = tr!("Undid edit adjustment").to_string();
    }

    pub(super) fn redo_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.editing_path.clone() else {
            return;
        };
        let Some(next) = self
            .edit_redo_stack
            .get_mut(&path)
            .and_then(|stack| stack.pop())
        else {
            self.status_message = tr!("Nothing to redo").to_string();
            cx.notify();
            return;
        };
        let cur = self.edits.get(&path).cloned().unwrap_or_default();
        self.edit_undo_stack
            .entry(path.clone())
            .or_default()
            .push(cur);
        self.edits.insert(path.clone(), next);
        self.validate_selected_layer_id();
        self.persist_current_edits_to_xmp();
        self.invalidate_preview_cache(&path, window);
        self.reprocess_preview(window, cx);
        self.status_message = tr!("Redid edit adjustment").to_string();
    }

    pub(super) fn update_current_edits(
        &mut self,
        mutate: impl FnOnce(&mut EditSettings),
        persist_xmp: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = self.editing_path.clone() else {
            return;
        };
        let prev = self.edits.get(&path).cloned().unwrap_or_default();
        if persist_xmp && self.active_drag.is_none() {
            self.push_edit_undo(&path, prev.clone());
        }
        let entry = self.edits.entry(path.clone()).or_default();
        mutate(entry);
        let after = entry.clone();

        // Multi-Select Live Global Editing (matching SwiftUI commit e1a0aac7):
        // When >1 photos are selected and editing Global layer, selectively propagate only
        // the touched global fields to all other selected photos without clobbering their
        // untouched adjustments, local masks, watermarks, crops, or versions.
        let mut secondary_updated = 0usize;
        if self.mode == ViewMode::Edit
            && self.selected_indices.len() > 1
            && self.selected_layer_id.is_none()
        {
            let patch = DevelopMultiSelectGlobalPatch::diff(&prev, &after);
            if !patch.is_empty() {
                let secondary_paths: Vec<PathBuf> = self
                    .selected_indices
                    .iter()
                    .filter_map(|&idx| self.photos.get(idx))
                    .map(|p| p.path.clone())
                    .filter(|p| p != &path)
                    .collect();
                for sp in secondary_paths {
                    let target = self.edits.entry(sp.clone()).or_default();
                    let before_s = target.clone();
                    if persist_xmp && self.active_drag.is_none() {
                        self.push_edit_undo(&sp, before_s);
                    }
                    let target_mut = self.edits.entry(sp.clone()).or_default();
                    patch.apply_to(target_mut);
                    let updated_copy = target_mut.clone();
                    secondary_updated += 1;
                    if persist_xmp {
                        let meta_clone = self.metadata_map.entry(sp.clone()).or_default().clone();
                        self.enqueue_metadata_write(sp.clone(), meta_clone, Some(updated_copy));
                        self.invalidate_preview_cache(&sp, window);
                    }
                }
            }
        }

        if persist_xmp {
            self.persist_current_edits_to_xmp();
            self.invalidate_preview_cache(&path, window);
            if secondary_updated > 0 {
                self.status_message = tr!("Applied Global edit to %lld selected photos", secondary_updated + 1);
            }
        }
        self.show_before = false;
        self.reprocess_preview(window, cx);
    }

    pub(super) fn rotate_selection(&mut self, quarter_turns_delta: u8, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode == ViewMode::Edit && self.editing_path.is_some() {
            self.update_current_edits(
                |s| {
                    s.rotation_quarter_turns =
                        (s.rotation_quarter_turns + quarter_turns_delta) % 4;
                },
                true,
                window,
                cx,
            );
            self.status_message = tr!("Rotated photo 90° (saved to XMP)").to_string();
            return;
        }

        let targets: Vec<usize> = if self.selected_indices.is_empty() {
            self.primary_index.into_iter().collect()
        } else {
            self.selected_indices.iter().copied().collect()
        };
        if targets.is_empty() {
            return;
        }
        let count = targets.len();
        for idx in &targets {
            if let Some(entry) = self.photos.get(*idx) {
                let path = entry.path.clone();
                let ed = self.edits.entry(path.clone()).or_default();
                ed.rotation_quarter_turns = (ed.rotation_quarter_turns + quarter_turns_delta) % 4;
                let ed_copy = ed.clone();
                let meta_clone = self.metadata_map.entry(path.clone()).or_default().clone();
                self.enqueue_metadata_write(path.clone(), meta_clone, Some(ed_copy));
                self.invalidate_preview_cache(&path, window);
            }
        }
        if matches!(self.mode, ViewMode::Loupe | ViewMode::Compare | ViewMode::Caption)
            && let Some(idx) = self.primary_index
        {
            self.ensure_loupe_and_neighbors_loaded(idx, window, cx);
        }
        self.status_message = tr!("Rotated %lld photo(s) 90° (saved to XMP)", count);
        cx.notify();
    }

    pub(super) fn apply_auto_tone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(working) = &self.working else {
            return;
        };
        let face_boxes: Vec<(f32, f32, f32, f32)> = self
            .editing_path
            .as_ref()
            .and_then(|p| p.file_name().and_then(|s| s.to_str()))
            .map(|fname| {
                self.face_db
                    .detections
                    .iter()
                    .filter(|d| d.photo_name == fname)
                    .map(|d| (d.bbox.x, d.bbox.y, d.bbox.w, d.bbox.h))
                    .collect()
            })
            .unwrap_or_default();
        let draft = working
            .linear
            .compute_auto_draft(self.current_edits(), &face_boxes);
        if let Some(path) = self.editing_path.clone() {
            if draft.is_unsure {
                self.auto_draft_unsure.insert(path);
            } else {
                self.auto_draft_unsure.remove(&path);
            }
        }
        let msg = draft.summary;
        self.update_current_edits(|s| *s = draft.settings, true, window, cx);
        self.status_message = msg;
    }

    pub(super) fn toggle_develop_section_mute(
        &mut self,
        section: DevelopSection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.develop_muted_sections.remove(&section) {
            self.develop_muted_sections.insert(section);
        }
        self.reprocess_preview(window, cx);
    }

    pub(super) fn save_current_as_develop_template(&mut self, name: String, cx: &mut Context<Self>) {
        let trimmed = name.trim().to_string();
        let label = if trimmed.is_empty() {
            format!("Develop Preset {}", self.develop_templates.len() + 1)
        } else {
            trimmed
        };
        let mut settings = self.current_edits();
        settings.versions.clear();
        settings.redactions.clear();
        let tpl = DevelopTemplate {
            name: label.clone(),
            settings,
            include_crop: self.develop_template_include_crop,
            ..DevelopTemplate::default()
        };
        self.develop_templates.push(tpl);
        save_develop_templates(&self.develop_templates);
        self.new_develop_template_name_buf.clear();
        self.status_message = tr!("Saved Develop template '%@'", label);
        cx.notify();
    }

    pub(super) fn apply_develop_template_by_index(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tpl) = self.develop_templates.get(index).cloned() else {
            return;
        };
        let name = tpl.name.clone();
        self.update_current_edits(
            |s| {
                tpl.apply_to(s);
            },
            true,
            window,
            cx,
        );
        self.status_message = tr!("Applied Develop template '%@'", name);
    }

    pub(super) fn delete_develop_template_by_index(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.develop_templates.len() {
            let removed = self.develop_templates.remove(index);
            save_develop_templates(&self.develop_templates);
            self.status_message = tr!("Deleted Develop template '%@'", removed.name);
            cx.notify();
        }
    }

    /// Queue selected photos (or explicit paths, e.g. post-import) into the appendable background
    /// face-aware Auto Draft batch worker. Calling while already running appends new photos live.
    pub(super) fn enqueue_auto_draft_paths(
        &mut self,
        paths: Vec<PathBuf>,
        chain_face_scan_after: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() {
            return;
        }
        let mut added = 0usize;
        if let Ok(mut q) = self.auto_draft_queue.lock() {
            for p in paths {
                if !q.contains(&p) {
                    q.push_back(p);
                    added += 1;
                }
            }
        }
        if added == 0 {
            return;
        }
        self.auto_draft_total += added;

        if self.is_running_auto_draft {
            self.status_message = tr!("Appended %lld photo(s) to running Auto Draft queue", added);
            self.log_activity(self.status_message.clone(), false);
            cx.notify();
            return;
        }

        self.is_running_auto_draft = true;
        self.auto_draft_cancel.store(false, Ordering::Relaxed);
        self.auto_draft_done = 0;
        self.auto_draft_total = added;
        self.activity_text = tr!("Auto Draft: 0/%lld photos...", added);
        self.status_message = tr!("Running Auto Draft across %lld photo(s)...", added);
        self.log_activity(self.status_message.clone(), false);
        cx.notify();

        let queue = Arc::clone(&self.auto_draft_queue);
        let cancel = Arc::clone(&self.auto_draft_cancel);
        let decoder = self.decoder.clone();
        let default_raw_profile = self.default_raw_decode_profile;

        cx.spawn_in(window, async move |this, cx| {
            let mut processed = 0usize;
            let mut unsure_count = 0usize;
            let mut failed = 0usize;
            let mut cancelled = false;

            loop {
                if cancel.load(Ordering::Relaxed) {
                    cancelled = true;
                    if let Ok(mut q) = queue.lock() {
                        q.clear();
                    }
                    break;
                }
                let next_path = queue.lock().ok().and_then(|mut q| q.pop_front());
                let Some(path) = next_path else {
                    break;
                };

                // Pull cached edits, metadata, and face detections if loaded in UI
                let mut snapshot: Option<(EditSettings, PhotoMetadata, Vec<(f32, f32, f32, f32)>)> =
                    None;
                let _ = this.update_in(cx, |app, _window, _cx| {
                    let base_ed = app.edits.get(&path).cloned().unwrap_or_default();
                    let meta = app.metadata_map.get(&path).cloned().unwrap_or_default();
                    let faces = path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .map(|fname| {
                            app.face_db
                                .detections
                                .iter()
                                .filter(|d| d.photo_name == fname)
                                .map(|d| (d.bbox.x, d.bbox.y, d.bbox.w, d.bbox.h))
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default();
                    snapshot = Some((base_ed, meta, faces));
                });

                let (base_ed, meta_snap, cached_faces) =
                    snapshot.unwrap_or_else(|| (EditSettings::default(), PhotoMetadata::default(), Vec::new()));
                let dec = decoder.clone();
                let path_bg = path.clone();
                let raw_profile = base_ed
                    .raw_decode_profile
                    .unwrap_or(default_raw_profile);

                let item_res = cx
                    .background_executor()
                    .spawn(async move {
                        let working =
                            dec.load_linear_working_with_profile(&path_bg, 1280, raw_profile)?;
                        let face_boxes = if !cached_faces.is_empty() {
                            cached_faces
                        } else if let Ok(dyn_img) = dec.load_preview_dynamic(&path_bg, 1280) {
                            detect_faces_in_image(&dyn_img)
                                .into_iter()
                                .map(|(b, _, _)| (b.x, b.y, b.w, b.h))
                                .collect()
                        } else {
                            Vec::new()
                        };
                        let draft = working.linear.compute_auto_draft(base_ed, &face_boxes);
                        let meta_to_write = if meta_snap.has_descriptive_content()
                            || meta_snap.rating > 0
                            || meta_snap.color_label != ColorLabel::None
                        {
                            meta_snap
                        } else {
                            read_metadata(&path_bg).metadata
                        };
                        Ok::<_, anyhow::Error>((draft, meta_to_write))
                    })
                    .await;

                processed += 1;
                match item_res {
                    Ok((draft, meta_to_write)) => {
                        if draft.is_unsure {
                            unsure_count += 1;
                        }
                        let _ = this.update_in(cx, |app, window, cx| {
                            app.auto_draft_done = processed;
                            app.activity_text =
                                tr!("Auto Draft: %lld/%lld photos...", processed, app.auto_draft_total);
                            // Route persistence through the serialized `apa-meta-writer` thread so
                            // Auto Draft never races concurrent manual metadata edits.
                            app.enqueue_metadata_write(
                                path.clone(),
                                meta_to_write,
                                Some(draft.settings.clone()),
                            );
                            if app.photos.iter().any(|p| p.path == path) {
                                app.edits.insert(path.clone(), draft.settings.clone());
                                if draft.is_unsure {
                                    app.auto_draft_unsure.insert(path.clone());
                                } else {
                                    app.auto_draft_unsure.remove(&path);
                                }
                                app.invalidate_preview_cache(&path, window);
                                if app.editing_path.as_ref() == Some(&path)
                                    && app.mode == ViewMode::Edit
                                {
                                    app.reprocess_preview(window, cx);
                                } else {
                                    cx.notify();
                                }
                            } else {
                                cx.notify();
                            }
                        });
                    }
                    Err(_) => {
                        failed += 1;
                        let _ = this.update_in(cx, |app, _window, cx| {
                            app.auto_draft_done = processed;
                            cx.notify();
                        });
                    }
                }
            }

            let _ = this.update_in(cx, |app, window, cx| {
                app.is_running_auto_draft = false;
                app.activity_text = "Idle".to_string();
                let msg = if cancelled {
                    tr!("Auto Draft cancelled after %lld photo(s) (%lld flagged, %lld failed)", processed, unsure_count, failed)
                } else if unsure_count > 0 || failed > 0 {
                    tr!("Auto Draft complete: %lld photo(s) (%lld flagged for review, %lld failed)", processed, unsure_count, failed)
                } else {
                    tr!("Auto Draft complete: %lld photo(s)", processed)
                };
                app.status_message = msg.clone();
                app.log_activity(msg, failed > 0);
                if !cancelled && chain_face_scan_after {
                    app.scan_faces_in_folder(window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn export_all_versions_for_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.flush_active_develop_drag(window, cx);
        if self.mode == ViewMode::Edit {
            self.persist_current_edits_to_xmp();
        }
        self.sync_export_preset_from_inputs();
        let indices: Vec<usize> = if self.selected_indices.is_empty() {
            self.primary_index.into_iter().collect()
        } else {
            self.selected_indices.iter().copied().collect()
        };
        if indices.is_empty() {
            self.status_message = tr!("Select at least one photo to export versions").to_string();
            cx.notify();
            return;
        }
        let default_raw_profile = self.default_raw_decode_profile;
        let base_folder = self
            .current_dir
            .clone()
            .unwrap_or_else(|| dirs::picture_dir().unwrap_or_else(|| PathBuf::from(".")));
        let default_dir = resolve_export_output_dir(&base_folder.join("placeholder.jpg"), &self.export_preset)
            .unwrap_or_else(|| base_folder.join("Exports"));
        let jobs: Vec<_> = indices
            .into_iter()
            .filter_map(|i| self.photos.get(i))
            .map(|e| {
                let mut settings = self.edits.get(&e.path).cloned().unwrap_or_default();
                if settings.raw_decode_profile.is_none() {
                    settings.raw_decode_profile = Some(default_raw_profile);
                }
                (
                    e.path.clone(),
                    settings,
                    self.metadata_map.get(&e.path).cloned().unwrap_or_default(),
                    self.technical_map.get(&e.path).cloned().unwrap_or_default(),
                )
            })
            .collect();
        let decoder = self.decoder.clone();
        let preset = self.export_preset.clone();
        let custom_vars = self.custom_vars.clone();

        self.activity_text = tr!("Exporting all named versions (%lld photo(s))...", jobs.len());
        self.status_message = self.activity_text.clone();
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let mut total_files = 0usize;
                    let mut failed = 0usize;
                    for (idx, (path, edits, meta, tech)) in jobs.into_iter().enumerate() {
                        match export_all_named_versions(
                            &*decoder,
                            &path,
                            &default_dir,
                            &edits,
                            &meta,
                            &tech,
                            &custom_vars,
                            idx + 1,
                            &preset,
                        ) {
                            Ok(files) => total_files += files.len(),
                            Err(_) => failed += 1,
                        }
                    }
                    (default_dir, total_files, failed)
                })
                .await;

            let _ = this.update_in(cx, |app, _window, cx| {
                let (out_dir, total_files, failed) = res;
                app.activity_text = "Idle".to_string();
                app.status_message = if failed == 0 {
                    tr!("Exported %lld version file(s) to %@", total_files, out_dir.display())
                } else {
                    tr!("Exported %lld version file(s) (%lld photo(s) failed)", total_files, failed)
                };
                app.log_activity(app.status_message.clone(), failed > 0);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn apply_crop_preset(&mut self, preset: CropPreset, window: &mut Window, cx: &mut Context<Self>) {
        let Some(working) = &self.working else {
            return;
        };
        let cur = self.current_edits();
        let (rw, rh) = if cur.rotation_quarter_turns % 2 == 1 {
            (working.linear.height, working.linear.width)
        } else {
            (working.linear.width, working.linear.height)
        };
        let rect = match preset.aspect_ratio() {
            Some(ratio) => CropRect::centered_for_aspect(rw, rh, ratio),
            None => CropRect::default(),
        };
        self.update_current_edits(|s| s.crop = rect, true, window, cx);
        self.status_message = tr!("Applied %@ crop (saved to XMP)", preset.label());
    }

    pub(super) fn copy_edits_from_selection(&mut self, cx: &mut Context<Self>) {
        let path = self.editing_path.clone().or_else(|| {
            self.primary_index
                .and_then(|i| self.photos.get(i))
                .map(|e| e.path.clone())
        });
        if let Some(p) = path {
            let ed = self.edits.get(&p).cloned().unwrap_or_default();
            self.copied_edits = Some(ed);
            self.status_message = if cfg!(target_os = "macos") {
                tr!("Copied develop settings — ⌘V to paste, ⇧⌘V with crop").to_string()
            } else {
                tr!("Copied develop settings — Ctrl+V to paste, Ctrl+Shift+V with crop").to_string()
            };
            cx.notify();
        }
    }

    pub(super) fn paste_edits_to_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(copied) = self.copied_edits.clone() else {
            self.status_message = if cfg!(target_os = "macos") {
                tr!("No copied develop settings — press ⌘C in Develop first").to_string()
            } else {
                tr!("No copied develop settings — press Ctrl+C in Develop first").to_string()
            };
            cx.notify();
            return;
        };
        let mask = self.selective_edit_mask;
        if self.mode == ViewMode::Edit && self.editing_path.is_some() {
            self.update_current_edits(
                |s| s.apply_selective(&copied, mask),
                true,
                window,
                cx,
            );
            self.validate_selected_layer_id();
            self.status_message = tr!("Pasted edit adjustments and saved to XMP").to_string();
            return;
        }
        let targets: Vec<usize> = self.selected_indices.iter().copied().collect();
        if targets.is_empty() {
            return;
        }
        let count = targets.len();
        for idx in targets {
            if let Some(entry) = self.photos.get(idx) {
                let path = entry.path.clone();
                let prev = self.edits.get(&path).cloned().unwrap_or_default();
                self.push_edit_undo(&path, prev.clone());
                let mut merged = prev;
                merged.apply_selective(&copied, mask);
                self.edits.insert(path.clone(), merged.clone());
                let meta_clone = self.metadata_map.entry(path.clone()).or_default().clone();
                self.enqueue_metadata_write(path.clone(), meta_clone, Some(merged));
                self.invalidate_preview_cache(&path, window);
            }
        }
        if matches!(self.mode, ViewMode::Loupe | ViewMode::Compare | ViewMode::Caption)
            && let Some(idx) = self.primary_index
        {
            self.ensure_loupe_and_neighbors_loaded(idx, window, cx);
        }
        self.status_message = tr!("Pasted edit adjustments onto %lld photo(s) (saved to XMP)", count);
        cx.notify();
    }

    pub(super) fn persist_current_edits_to_xmp(&mut self) {
        let Some(path) = self.editing_path.clone() else {
            return;
        };
        let settings = self.edits.get(&path).cloned().unwrap_or_default();
        let meta_clone = self.metadata_map.entry(path.clone()).or_default().clone();
        if should_skip_empty_new_sidecar(&path, &meta_clone, Some(&settings)) {
            return;
        }
        self.enqueue_metadata_write_with_origin(
            path,
            meta_clone,
            Some(settings),
            crate::conflict_recovery::ConflictOrigin::PrimaryDevelop,
            false,
        );
    }

    pub(super) fn reset_current_edits(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode == ViewMode::Edit
            && let Some(path) = self.editing_path.clone()
        {
            self.selected_layer_id = None;
            self.brush_painting = false;
            // Named versions aren't part of the edit (SwiftUI's reset keeps them too).
            self.update_current_edits(
                |s| {
                    *s = EditSettings {
                        versions: std::mem::take(&mut s.versions),
                        default_version_id: s.default_version_id,
                        ..EditSettings::default()
                    }
                },
                true,
                window,
                cx,
            );
            // Clean up any legacy .edits.json sidecar if present
            let legacy = EditSettings::sidecar_path(&path);
            if legacy.is_file() {
                let _ = std::fs::remove_file(&legacy);
            }
            self.status_message = tr!("Reset edits to default").to_string();
        }
    }

    /// Flush edits synchronously (called on Quit so the last edit is guaranteed written before exit).
    pub(super) fn flush_current_edits_sync(&self) {
        if let Some(path) = &self.editing_path {
            let settings = self.edits.get(path).cloned().unwrap_or_default();
            let meta = self.metadata_map.get(path).cloned().unwrap_or_default();
            if should_skip_empty_new_sidecar(path, &meta, Some(&settings)) {
                return;
            }
            if let Err(err) = write_metadata(path, &meta, Some(&settings)) {
                eprintln!("[apa-meta-writer] Flush on quit failed ({}): {err}", path.display());
            } else if let Ok(mut map) = self.xmp_baselines.lock() {
                map.insert(path.clone(), sidecar_xmp_revision(path));
            }
        }
    }

    pub(super) fn current_meta_write_error(&self) -> Option<String> {
        self.meta_write_error
            .lock()
            .ok()
            .and_then(|g| g.clone())
    }

    pub(super) fn clear_meta_write_error(&self) {
        if let Ok(mut g) = self.meta_write_error.lock() {
            *g = None;
        }
    }

    pub(super) fn paste_copied_metadata_to_selection(&mut self, cx: &mut Context<Self>) {
        let Some(m) = self.copied_metadata.clone() else {
            self.status_message = tr!("No copied metadata — press Cmd/Ctrl+C first").to_string();
            cx.notify();
            return;
        };
        self.form.load_from(&m);
        self.form.dirty = true;
        // Mark all non-empty copied fields as touched so multi-select paste writes every copied field cleanly
        if !m.headline.is_empty() {
            self.form.touched.insert(InputFieldId::Headline);
        }
        if !m.title.is_empty() {
            self.form.touched.insert(InputFieldId::Title);
        }
        if !m.description.is_empty() {
            self.form.touched.insert(InputFieldId::Description);
        }
        if !m.extended_description.is_empty() {
            self.form.touched.insert(InputFieldId::ExtendedDescription);
        }
        if m.date_created.as_deref().is_some_and(|s| !s.is_empty()) {
            self.form.touched.insert(InputFieldId::DateCreated);
        }
        if m.urgency.is_some() {
            self.form.touched.insert(InputFieldId::Urgency);
        }
        if !m.copyright.is_empty() {
            self.form.touched.insert(InputFieldId::Copyright);
        }
        if !m.creators.is_empty() {
            self.form.touched.insert(InputFieldId::Creator);
        }
        if !m.rights_usage_terms.is_empty() {
            self.form.touched.insert(InputFieldId::RightsUsageTerms);
        }
        if !m.web_statement.is_empty() {
            self.form.touched.insert(InputFieldId::WebStatement);
        }
        if !m.credit.is_empty() {
            self.form.touched.insert(InputFieldId::Credit);
        }
        if !m.source.is_empty() {
            self.form.touched.insert(InputFieldId::Source);
        }
        if !m.event.is_empty() {
            self.form.touched.insert(InputFieldId::Event);
        }
        if !m.instructions.is_empty() {
            self.form.touched.insert(InputFieldId::Instructions);
        }
        if !m.job_id.is_empty() {
            self.form.touched.insert(InputFieldId::JobId);
        }
        if !m.caption_writer.is_empty() {
            self.form.touched.insert(InputFieldId::CaptionWriter);
        }
        if !m.creator_job_title.is_empty() {
            self.form.touched.insert(InputFieldId::CreatorJobTitle);
        }
        if !m.organisation_in_image.is_empty() {
            self.form.touched.insert(InputFieldId::OrganisationInImage);
        }
        if !m.digital_image_guid.is_empty() {
            self.form.touched.insert(InputFieldId::DigitalImageGuid);
        }
        if !m.image_supplier_image_id.is_empty() {
            self.form.touched.insert(InputFieldId::ImageSupplierImageId);
        }
        if !m.contact.email.is_empty() {
            self.form.touched.insert(InputFieldId::ContactEmail);
        }
        if !m.contact.phone.is_empty() {
            self.form.touched.insert(InputFieldId::ContactPhone);
        }
        if !m.contact.website.is_empty() {
            self.form.touched.insert(InputFieldId::ContactWebsite);
        }
        if !m.contact.city.is_empty() {
            self.form.touched.insert(InputFieldId::ContactCity);
        }
        if !m.contact.country.is_empty() {
            self.form.touched.insert(InputFieldId::ContactCountry);
        }
        if !m.location_created.sublocation.is_empty() {
            self.form.touched.insert(InputFieldId::LocCreatedSublocation);
        }
        if !m.location_created.city.is_empty() {
            self.form.touched.insert(InputFieldId::LocCreatedCity);
        }
        if !m.location_created.state.is_empty() {
            self.form.touched.insert(InputFieldId::LocCreatedState);
        }
        if !m.location_created.country.is_empty() {
            self.form.touched.insert(InputFieldId::LocCreatedCountry);
        }
        if !m.location_created.country_code.is_empty() {
            self.form.touched.insert(InputFieldId::LocCreatedCountryCode);
        }
        if !m.location_shown.sublocation.is_empty() {
            self.form.touched.insert(InputFieldId::LocShownSublocation);
        }
        if !m.location_shown.city.is_empty() {
            self.form.touched.insert(InputFieldId::LocShownCity);
        }
        if !m.location_shown.state.is_empty() {
            self.form.touched.insert(InputFieldId::LocShownState);
        }
        if !m.location_shown.country.is_empty() {
            self.form.touched.insert(InputFieldId::LocShownCountry);
        }
        if !m.location_shown.country_code.is_empty() {
            self.form.touched.insert(InputFieldId::LocShownCountryCode);
        }
        if m.gps_latitude.is_some() && m.gps_longitude.is_some() {
            self.form.touched.insert(InputFieldId::GpsLat);
            self.form.touched.insert(InputFieldId::GpsLon);
        }
        self.form.added_keywords = m.keywords.clone();
        self.form.added_persons = m.person_shown.clone();
        self.form.touched_digital_source = m.digital_source_type != DigitalSourceType::None;
        self.apply_form_to_selection(false, cx);
    }

    pub(super) fn reprocess_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(working) = &self.working else {
            return;
        };
        let cur_raw = self.current_edits();
        let transient_original = self.show_before || self.hold_show_original_uncropped;
        let settings = if transient_original {
            cur_raw.with_only_redactions_uncropped()
        } else if self.hold_mute_edits {
            cur_raw.with_edits_muted_keeping_crop_and_redactions()
        } else if let Some(muted) = self.layer_muted_preview_settings(&cur_raw) {
            muted
        } else {
            cur_raw.with_muted_sections(&self.develop_muted_sections)
        };

        let start = Instant::now();
        let overlay_id = if transient_original || self.hold_mute_edits || self.structure.develop.layer_mute.is_some() {
            None
        } else if let Some(lid) = self.selected_layer_id {
            let needs_auto_highlight = settings
                .layers
                .iter()
                .find(|l| l.id == lid)
                .is_some_and(|l| !l.has_visible_effect());
            if self.show_mask_overlay || needs_auto_highlight {
                Some(lid)
            } else {
                None
            }
        } else {
            None
        };

        // When interactively adjusting crop or holding M ("Before"), show uncropped frame!
        let apply_crop = !self.show_crop_panel && !transient_original;
        // During active slider/curve/crop/speed-edit drags: keep full crisp working resolution
        // for fast per-pixel tone/color adjustments, and only step down to a high-res 1800px
        // interactive proxy when expensive multi-pass spatial filters or mask layers are active.
        let interactive_drag = self.active_drag.is_some()
            || self.tone_curve_drag.is_some()
            || self.crop_drag_kind.is_some()
            || self.speed_edit_drag.is_some();

        let has_heavy_spatial_filters = settings.luma_noise_reduction > 0.5
            || settings.chroma_noise_reduction > 0.5
            || settings.clarity.abs() > 0.5
            || settings.dehaze.abs() > 0.5
            || settings.halation > 0.5
            || settings.bloom > 0.5
            || settings.edge_blur > 0.5
            || settings.sharpness > 0.5
            || !settings.layers.is_empty();

        let source_lin: &LinearImage = if interactive_drag && has_heavy_spatial_filters {
            self.working_proxy_interactive
                .as_ref()
                .unwrap_or(&working.linear)
        } else {
            &working.linear
        };

        let has_linear_mask_tonal = settings
            .layers
            .iter()
            .any(|l| l.enabled && l.has_tonal_adjustments());

        let use_linear_hdr_pipeline = settings.hdr_enabled
            || self.scope_scale != ScopeScale::Sdr
            || has_linear_mask_tonal
            || !apply_crop
            || interactive_drag
            || self.show_clipping_overlay
            || self.gamut_proof_target != GamutProofTarget::Off;

        let overlay_spec = overlay_id.map(|id| (id, self.mask_overlay_style));
        let (w, h, mut bgra, edited_linear_opt) = if use_linear_hdr_pipeline {
            let (w, h, mut bgra, lin) = source_lin.render_with_linear_output_styled(
                &settings,
                overlay_spec,
                self.show_clipping_overlay && !self.show_before,
                apply_crop,
                self.hdr_visualize_headroom && !self.show_before,
            );
            if self.gamut_proof_target != GamutProofTarget::Off && !self.show_before {
                self.gamut_oob_pct =
                    apply_gamut_soft_proof_bgra(&mut bgra, &lin.pixels, self.gamut_proof_target);
            } else {
                self.gamut_oob_pct = 0.0;
            }
            (w, h, bgra, Some(lin))
        } else {
            self.gamut_oob_pct = 0.0;
            // Fast cached global base path for painting/anonymizer brush strokes at full working res
            let mut global_key = settings.clone();
            global_key.layers.clear();
            global_key.redactions.clear();

            let cache_hit = self
                .edit_base_cache
                .as_ref()
                .is_some_and(|c| c.path == self.editing_path && c.global_key == global_key);

            let (bw, bh, mut b) = if cache_hit {
                let c = self.edit_base_cache.as_ref().unwrap();
                (c.width, c.height, c.bgra.clone())
            } else {
                let (bw, bh, base_bgra) = source_lin.render_base_bgra8_rotated(&global_key);
                self.edit_base_cache = Some(EditBaseCache {
                    path: self.editing_path.clone(),
                    global_key,
                    width: bw,
                    height: bh,
                    bgra: base_bgra.clone(),
                });
                (bw, bh, base_bgra)
            };
            apply_post_layers_bgra_styled(&mut b, bw, bh, &settings, overlay_spec);
            (bw, bh, b, None)
        };

        // Split-screen Before / After wipe compositing (left side = Original with privacy redactions preserved, right side = Edited)
        if self.show_before_split && !self.show_before {
            let mut geom_only = cur_raw.with_edits_muted_keeping_crop_and_redactions();
            if !apply_crop {
                geom_only.crop = CropRect::default();
            }
            let (bw, bh, orig_bgra) = source_lin.render_bgra8_full_options(
                &geom_only,
                None,
                false,
                apply_crop,
            );
            if bw == w && bh == h && orig_bgra.len() == bgra.len() {
                let split_col = ((self.before_split_x.clamp(0.05, 0.95)) * w as f32).round() as usize;
                let stride = w as usize * 4;
                for y in 0..h as usize {
                    let row = y * stride;
                    let copy_bytes = (split_col * 4).min(stride);
                    bgra[row..row + copy_bytes].copy_from_slice(&orig_bgra[row..row + copy_bytes]);
                    // Crisp 2px white divider line
                    for dx in 0..2 {
                        let lx = (split_col + dx).min(w as usize - 1);
                        let o = row + lx * 4;
                        bgra[o] = 240;
                        bgra[o + 1] = 240;
                        bgra[o + 2] = 240;
                    }
                }
            }
        }

        // Update scopes & HDR telemetry live on every adjustment frame (including active drags).
        if let Some(ref lin) = edited_linear_opt {
            self.update_scope_image_from_linear(lin, settings.hdr_headroom_stops, window);
        } else {
            self.update_scope_image(&bgra, w, h, window);
        }
        self.rendered_hdr_linear = if settings.hdr_enabled && !self.show_before {
            edited_linear_opt.map(Arc::new)
        } else {
            None
        };
        let elapsed_ms = start.elapsed().as_secs_f32() * 1000.0;

        if let Some(render_img) = bgra8_to_render_image(w, h, bgra)
            && let Some(old) = self.rendered_preview.replace(Arc::new(render_img))
        {
            let _ = window.drop_image(old);
        }
        self.last_edit_ms = elapsed_ms;
        cx.notify();
    }

    pub(super) fn apply_wb_eyedropper_at(
        &mut self,
        vx: f32,
        vy: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(working) = &self.working else {
            return;
        };
        let cur = self.current_edits();
        let apply_crop = !self.show_crop_panel;
        let geom = working.linear.apply_geometry(&cur, apply_crop);
        let (r, g, b) = geom.sample_linear_rgb(vx, vy);
        let (temp, tint) = compute_wb_from_neutral_rgb(r, g, b);
        self.wb_eyedropper_active = false;
        self.update_current_edits(
            |s| {
                s.temperature = temp;
                s.tint = tint;
            },
            true,
            window,
            cx,
        );
        self.status_message = tr!(
            "WB Eyedropper sampled neutral: Temp %@, Tint %@",
            format!("{temp:+.0}"),
            format!("{tint:+.0}")
        );
    }

    pub(super) fn move_selected_layer(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(lid) = self.selected_layer_id else {
            return;
        };
        self.update_current_edits(
            |s| {
                if let Some(pos) = s.layers.iter().position(|l| l.id == lid) {
                    let target = (pos as isize + delta).clamp(0, s.layers.len() as isize - 1) as usize;
                    if target != pos {
                        let item = s.layers.remove(pos);
                        s.layers.insert(target, item);
                    }
                }
            },
            true,
            window,
            cx,
        );
    }

    pub(super) fn duplicate_selected_layer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.duplicate_selected_layer_impl(false, window, cx);
    }

    /// Duplicate the active mask layer with inverted mask polarity (PR #153).
    pub(super) fn duplicate_and_invert_selected_layer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.duplicate_selected_layer_impl(true, window, cx);
    }

    fn duplicate_selected_layer_impl(
        &mut self,
        invert_copy: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(lid) = self.selected_layer_id else {
            return;
        };
        if self.current_edits().layers.len() >= crate::edits::MAX_MASK_LAYERS {
            self.status_message = tr!("Maximum of %lld Develop layers per photo reached", crate::edits::MAX_MASK_LAYERS);
            cx.notify();
            return;
        }
        let mut new_id = None;
        self.update_current_edits(
            |s| {
                if let Some(pos) = s.layers.iter().position(|l| l.id == lid) {
                    let mut dup = s.layers[pos].clone();
                    let next_id = crate::layer_id::LayerId::new();
                    dup.id = next_id;
                    if invert_copy {
                        dup.inverted = !dup.inverted;
                        dup.name = format!("{} (Inv)", dup.name);
                    } else {
                        dup.name = format!("{} Copy", dup.name);
                    }
                    new_id = Some(next_id);
                    s.layers.insert(pos + 1, dup);
                    crate::swift_layers::insert_after_in_order(s, lid, next_id);
                }
            },
            true,
            window,
            cx,
        );
        if let Some(id) = new_id {
            self.selected_layer_id = Some(id);
            self.status_message = if invert_copy {
                tr!("Duplicated & inverted mask layer").to_string()
            } else {
                tr!("Duplicated mask layer").to_string()
            };
            cx.notify();
        }
    }

    /// Reset only tonal/color adjustments on the active mask layer while keeping its geometry (PR #153).
    pub(super) fn reset_selected_layer_adjustments(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(lid) = self.selected_layer_id else {
            return;
        };
        self.update_current_edits(
            |s| {
                if let Some(layer) = s.layers.iter_mut().find(|l| l.id == lid) {
                    layer.reset_adjustments();
                }
            },
            true,
            window,
            cx,
        );
        self.status_message = tr!("Reset mask tonal adjustments").to_string();
        cx.notify();
    }


}
