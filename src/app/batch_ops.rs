use super::*;
use crate::template_apply_mode::TemplateApplyMode;

impl PhotoApp {
    // -------------------------------------------------------------------------
    // Batch Metadata, Ratings, Labels, Variables & Templates
    // -------------------------------------------------------------------------

    pub(super) fn set_rating_for_selection(
        &mut self,
        rating: u8,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let base_targets: Vec<usize> = self.selected_indices.iter().copied().collect();
        if base_targets.is_empty() {
            return;
        }
        let single_target = base_targets.len() == 1;
        let targets = self.expand_with_paired_siblings(&base_targets);
        let mut applied_rating = rating;
        let mut before_snaps = Vec::with_capacity(targets.len());
        let mut after_snaps = Vec::with_capacity(targets.len());
        for idx in &targets {
            if let Some(entry) = self.photos.get(*idx) {
                let path = entry.path.clone();
                let meta = self.metadata_map.entry(path.clone()).or_default();
                let before_meta = meta.clone();
                let new_r = if rating == 0 || meta.rating == rating {
                    0
                } else {
                    rating.min(5)
                };
                meta.rating = new_r;
                if new_r > 0 {
                    meta.rejected = false;
                }
                applied_rating = new_r;
                let meta_clone = meta.clone();
                if meta_clone != before_meta {
                    before_snaps.push((path.clone(), before_meta));
                    after_snaps.push((path.clone(), meta_clone.clone()));
                }
                let ed = self.edits.get(&path).cloned();
                self.enqueue_metadata_write(path, meta_clone, ed);
            }
        }
        if !before_snaps.is_empty() {
            let label = if applied_rating == 0 {
                format!("Clear rating ({} photo(s))", base_targets.len())
            } else {
                format!("Set {applied_rating}★ ({} photo(s))", base_targets.len())
            };
            self.push_browser_undo(BrowserUndoAction::MetadataBatch {
                label,
                before: before_snaps,
                after: after_snaps,
            });
        }
        self.status_message = if applied_rating == 0 {
            format!("Cleared star rating on {} photo(s)", base_targets.len())
        } else {
            format!(
                "Set {}★ rating on {} photo(s)",
                applied_rating,
                base_targets.len()
            )
        };
        if self.auto_advance && single_target {
            self.select_relative(1, false, window, cx);
        } else {
            cx.notify();
        }
    }

    pub(super) fn set_color_for_selection(
        &mut self,
        color: ColorLabel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let base_targets: Vec<usize> = self.selected_indices.iter().copied().collect();
        if base_targets.is_empty() {
            return;
        }
        let single_target = base_targets.len() == 1;
        let targets = self.expand_with_paired_siblings(&base_targets);
        let mut applied_color = color;
        let mut before_snaps = Vec::with_capacity(targets.len());
        let mut after_snaps = Vec::with_capacity(targets.len());
        for idx in &targets {
            if let Some(entry) = self.photos.get(*idx) {
                let path = entry.path.clone();
                let meta = self.metadata_map.entry(path.clone()).or_default();
                let before_meta = meta.clone();
                let new_c = if color == ColorLabel::None || meta.color_label == color {
                    ColorLabel::None
                } else {
                    color
                };
                meta.color_label = new_c;
                applied_color = new_c;
                let meta_clone = meta.clone();
                if meta_clone != before_meta {
                    before_snaps.push((path.clone(), before_meta));
                    after_snaps.push((path.clone(), meta_clone.clone()));
                }
                let ed = self.edits.get(&path).cloned();
                self.enqueue_metadata_write(path, meta_clone, ed);
            }
        }
        if !before_snaps.is_empty() {
            let label = if applied_color == ColorLabel::None {
                format!("Clear color label ({} photo(s))", base_targets.len())
            } else {
                format!(
                    "Set '{}' label ({} photo(s))",
                    applied_color.display_name(),
                    base_targets.len()
                )
            };
            self.push_browser_undo(BrowserUndoAction::MetadataBatch {
                label,
                before: before_snaps,
                after: after_snaps,
            });
        }
        self.status_message = if applied_color == ColorLabel::None {
            format!("Cleared color label on {} photo(s)", base_targets.len())
        } else {
            format!(
                "Set color label '{}' on {} photo(s)",
                applied_color.display_name(),
                base_targets.len()
            )
        };
        if self.auto_advance && single_target {
            self.select_relative(1, false, window, cx);
        } else {
            cx.notify();
        }
    }

    pub(super) fn toggle_reject_for_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let base_targets: Vec<usize> = self.selected_indices.iter().copied().collect();
        if base_targets.is_empty() {
            return;
        }
        let single_target = base_targets.len() == 1;
        let targets = self.expand_with_paired_siblings(&base_targets);
        let mut now_rejected = true;
        let mut before_snaps = Vec::with_capacity(targets.len());
        let mut after_snaps = Vec::with_capacity(targets.len());
        for idx in &targets {
            if let Some(entry) = self.photos.get(*idx) {
                let path = entry.path.clone();
                let meta = self.metadata_map.entry(path.clone()).or_default();
                let before_meta = meta.clone();
                meta.rejected = !meta.rejected;
                if meta.rejected {
                    meta.rating = 0;
                }
                now_rejected = meta.rejected;
                let meta_clone = meta.clone();
                if meta_clone != before_meta {
                    before_snaps.push((path.clone(), before_meta));
                    after_snaps.push((path.clone(), meta_clone.clone()));
                }
                let ed = self.edits.get(&path).cloned();
                self.enqueue_metadata_write(path, meta_clone, ed);
            }
        }
        if !before_snaps.is_empty() {
            let label = if now_rejected {
                format!("Reject flag ({} photo(s))", base_targets.len())
            } else {
                format!("Unreject flag ({} photo(s))", base_targets.len())
            };
            self.push_browser_undo(BrowserUndoAction::MetadataBatch {
                label,
                before: before_snaps,
                after: after_snaps,
            });
        }
        self.status_message = if now_rejected {
            format!("Flagged {} photo(s) as Rejected (xmp:Rating=-1)", base_targets.len())
        } else {
            format!("Unflagged Rejected on {} photo(s)", base_targets.len())
        };
        if self.auto_advance && single_target {
            self.select_relative(1, false, window, cx);
        } else {
            cx.notify();
        }
    }

    // -------------------------------------------------------------------------
    // Safe Reversible Trash (X / Backspace) & Undo (Cmd/Ctrl + Z)
    // -------------------------------------------------------------------------

    pub(super) fn trash_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut targets: Vec<usize> = self.selected_indices.iter().copied().collect();
        if targets.is_empty() {
            if let Some(p) = self.primary_index {
                targets.push(p);
            } else {
                return;
            }
        }
        targets = self.expand_with_paired_siblings(&targets);
        targets.sort_unstable();
        targets.dedup();

        // Remember where in the visible order we were so culling advances seamlessly
        let visible_before = self.visible_indices();
        let next_pos_hint = self
            .primary_index
            .and_then(|p| visible_before.iter().position(|&v| v == p))
            .unwrap_or(0);

        let mut trashed_items = Vec::new();
        let mut removed_paths = HashSet::new();

        for &idx in &targets {
            if let Some(entry) = self.photos.get(idx) {
                let meta = self.metadata_map.get(&entry.path).cloned();
                let tech = self.technical_map.get(&entry.path).cloned();
                let ed = self.edits.get(&entry.path).cloned();
                match move_photo_to_trash(entry, meta, tech, ed) {
                    Ok(item) => {
                        removed_paths.insert(entry.path.clone());
                        trashed_items.push(item);
                    }
                    Err(err) => {
                        self.status_message = format!("Trash error on {}: {err}", entry.file_name);
                    }
                }
            }
        }

        if trashed_items.is_empty() {
            cx.notify();
            return;
        }

        for p in &removed_paths {
            if let Some(t) = self.thumbnails.remove(p) {
                let _ = window.drop_image(t.image);
            }
            self.invalidate_preview_cache(p, window);
            self.metadata_map.remove(p);
            self.technical_map.remove(p);
            self.edits.remove(p);
            if self.editing_path.as_ref() == Some(p) {
                self.editing_path = None;
                self.working = None;
                self.working_proxy_interactive = None;
                self.edit_base_cache = None;
            }
        }

        self.photos.retain(|e| !removed_paths.contains(&e.path));
        self.rebuild_paired_raw_index();
        // Clear index-based Compare Burst / Analysis references invalidated by `photos.retain`
        self.compare_burst_indices.clear();
        self.compare_eliminated_stack.clear();
        self.analysis_compare_index = None;
        let count = trashed_items.len();
        self.push_browser_undo(BrowserUndoAction::Trash(TrashBatch {
            items: trashed_items,
        }));

        self.selected_indices.clear();
        let visible_after = self.visible_indices();
        if visible_after.is_empty() {
            self.primary_index = None;
            self.compare_select_index = None;
            self.compare_candidate_index = None;
            if self.mode != ViewMode::Browser {
                self.mode = ViewMode::Browser;
            }
        } else {
            let next_idx = visible_after[next_pos_hint.min(visible_after.len() - 1)];
            self.selected_indices.insert(next_idx);
            self.primary_index = Some(next_idx);
            match self.mode {
                ViewMode::Loupe | ViewMode::Caption => {
                    self.reset_zoom_pan();
                    self.ensure_loupe_and_neighbors_loaded(next_idx, window, cx);
                }
                ViewMode::Edit => {
                    self.open_in_editor(next_idx, window, cx);
                }
                ViewMode::Compare => {
                    if visible_after.len() < 2 {
                        self.mode = ViewMode::Loupe;
                        self.ensure_loupe_and_neighbors_loaded(next_idx, window, cx);
                    } else {
                        let s0 = visible_after[0];
                        let s1 = visible_after[1.min(visible_after.len() - 1)];
                        self.compare_select_index = Some(s0);
                        self.compare_candidate_index = Some(s1);
                        self.selected_indices.clear();
                        self.selected_indices.insert(s1);
                        self.primary_index = Some(s1);
                        self.ensure_loupe_and_neighbors_loaded(s1, window, cx);
                        self.ensure_preview_loaded(s0, false, window, cx);
                    }
                }
                ViewMode::Browser
                | ViewMode::Faces
                | ViewMode::KnownPeople
                | ViewMode::Planning
                | ViewMode::Deliver
                | ViewMode::Analysis => {}
            }
        }

        self.sync_form_from_selection();
        self.refresh_scope_from_selection(window);
        self.refresh_folder_trash();
        let undo = if cfg!(target_os = "macos") { "⌘Z" } else { "Ctrl+Z" };
        let place = if crate::trash::uses_system_trash() { "the Trash" } else { ".apa_trash" };
        self.status_message = format!("Moved {count} photo(s) to {place} — {undo} to undo");
        cx.notify();
    }

    pub(super) fn push_browser_undo(&mut self, action: BrowserUndoAction) {
        self.browser_undo_stack.push(action);
        if self.browser_undo_stack.len() > 80 {
            self.browser_undo_stack.remove(0);
        }
        self.browser_redo_stack.clear();
    }

    pub(super) fn undo_browser_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(action) = self.browser_undo_stack.pop() else {
            self.status_message = "Nothing to undo".to_string();
            cx.notify();
            return;
        };
        match action {
            BrowserUndoAction::MetadataBatch {
                label,
                before,
                after,
            } => {
                for (path, prev_meta) in &before {
                    self.metadata_map.insert(path.clone(), prev_meta.clone());
                    let ed = self.edits.get(path).cloned();
                    self.enqueue_metadata_write(path.clone(), prev_meta.clone(), ed);
                }
                self.browser_redo_stack.push(BrowserUndoAction::MetadataBatch {
                    label: label.clone(),
                    before,
                    after,
                });
                self.sync_form_from_selection();
                self.status_message = format!("Undid: {label}");
                cx.notify();
            }
            BrowserUndoAction::Trash(batch) => {
                self.restore_trash_batch(batch, window, cx);
            }
        }
    }

    pub(super) fn redo_browser_action(&mut self, cx: &mut Context<Self>) {
        let Some(action) = self.browser_redo_stack.pop() else {
            self.status_message = "Nothing to redo".to_string();
            cx.notify();
            return;
        };
        match action {
            BrowserUndoAction::MetadataBatch {
                label,
                before,
                after,
            } => {
                for (path, next_meta) in &after {
                    self.metadata_map.insert(path.clone(), next_meta.clone());
                    let ed = self.edits.get(path).cloned();
                    self.enqueue_metadata_write(path.clone(), next_meta.clone(), ed);
                }
                self.browser_undo_stack.push(BrowserUndoAction::MetadataBatch {
                    label: label.clone(),
                    before,
                    after,
                });
                self.sync_form_from_selection();
                self.status_message = format!("Redid: {label}");
                cx.notify();
            }
            BrowserUndoAction::Trash(_) => {
                self.status_message = "Redo not available for trash restore".to_string();
                cx.notify();
            }
        }
    }

    pub(super) fn restore_trash_batch(&mut self, batch: TrashBatch, window: &mut Window, cx: &mut Context<Self>) {

        let mut restored_paths = Vec::new();
        for item in batch.items {
            if restore_trashed_photo(&item).is_ok() {
                let p = item.entry.path.clone();
                if let Some(m) = item.metadata {
                    self.metadata_map.insert(p.clone(), m);
                }
                if let Some(t) = item.technical {
                    self.technical_map.insert(p.clone(), t);
                }
                if let Some(e) = item.edits {
                    self.edits.insert(p.clone(), e);
                }
                self.photos.push(item.entry);
                restored_paths.push(p);
            }
        }

        if restored_paths.is_empty() {
            self.status_message = "Failed to restore trashed photo(s)".to_string();
            cx.notify();
            return;
        }

        self.photos
            .sort_by_cached_key(|e| e.file_name.to_lowercase());
        self.rebuild_paired_raw_index();
        self.selected_indices.clear();
        let mut first_restored = None;
        for (i, e) in self.photos.iter().enumerate() {
            if restored_paths.contains(&e.path) {
                self.selected_indices.insert(i);
                if first_restored.is_none() {
                    first_restored = Some(i);
                }
            }
        }
        self.primary_index = first_restored;
        self.sync_form_from_selection();
        self.refresh_folder_trash();

        // Reload thumbnails for restored photos in background
        let decoder = self.decoder.clone();
        let reload_paths = restored_paths.clone();
        cx.spawn_in(window, async move |this, cx| {
            let loaded = cx
                .background_executor()
                .spawn(async move {
                    reload_paths
                        .into_iter()
                        .filter_map(|p| {
                            let thumb = decoder.load_thumbnail(&p, THUMB_MAX_EDGE).ok()?;
                            Some((p, thumb))
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            let _ = this.update_in(cx, |app, window, cx| {
                for (p, thumb) in loaded {
                    if let Some(img) =
                        bgra8_to_render_image(thumb.width, thumb.height, thumb.bgra.clone())
                    {
                        app.thumbnails.insert(
                            p,
                            ThumbnailEntry {
                                image: Arc::new(img),
                                bgra: thumb.bgra,
                                width: thumb.width,
                                height: thumb.height,
                            },
                        );
                    }
                }
                app.refresh_scope_from_selection(window);
                cx.notify();
            });
        })
        .detach();

        if self.mode == ViewMode::Loupe
            && let Some(idx) = self.primary_index
        {
            self.ensure_loupe_and_neighbors_loaded(idx, window, cx);
        }

        self.status_message = format!("Restored {} photo(s) from Trash", restored_paths.len());
        cx.notify();
    }

    pub(super) fn apply_form_to_selection(&mut self, expand_vars: bool, cx: &mut Context<Self>) {
        // Auto-commit any text left in AddKeyword / AddPerson so Cmd+S never drops it!
        self.form.commit_pending_chip_inputs();

        let base_targets = self.selected_indices_in_display_order();
        if base_targets.is_empty() {
            return;
        }
        let batch_mode = base_targets.len() > 1;
        let count = base_targets.len();

        // Atomic preflight for {voiceMemoTranscript} before mutating or writing any photo
        let mut preflight_targets: Vec<(usize, PathBuf, PhotoMetadata)> = Vec::new();
        for idx in &base_targets {
            let group = self.expand_with_paired_siblings(&[*idx]);
            for gidx in group {
                let Some(entry) = self.photos.get(gidx) else {
                    continue;
                };
                let path = entry.path.clone();
                let mut preview = self.metadata_map.get(&path).cloned().unwrap_or_default();
                self.form.write_into(&mut preview, batch_mode);
                preflight_targets.push((gidx, path, preview));
            }
        }
        let voice_memo_contexts = if expand_vars {
            let refs: Vec<(&Path, &PhotoMetadata)> = preflight_targets
                .iter()
                .map(|(_, p, m)| (p.as_path(), m))
                .collect();
            match crate::templates::preflight_voice_memo_batch(
                &refs,
                crate::templates::load_voice_memo_transcript_for_photo,
            ) {
                Ok(ctxs) => ctxs,
                Err(err) => {
                    self.status_message = err.to_string();
                    cx.notify();
                    return;
                }
            }
        } else {
            vec![None; preflight_targets.len()]
        };

        let person_titles = self.person_titles_map();
        let all_raw = base_targets
            .iter()
            .filter_map(|&idx| self.photos.get(idx))
            .all(|e| crate::decoder::is_raw_path(&e.path));

        let mut target_cursor = 0usize;
        for (seq, idx) in base_targets.iter().enumerate() {
            let group = self.expand_with_paired_siblings(&[*idx]);
            for gidx in group {
                let Some(entry) = self.photos.get(gidx) else {
                    continue;
                };
                let vm_text = voice_memo_contexts
                    .get(target_cursor)
                    .and_then(|c| c.as_ref())
                    .map(|c| c.reviewed_text.as_str());
                target_cursor += 1;

                let path = entry.path.clone();
                let photo_vars = self.photo_custom_vars(&entry.file_name);
                let custom_vars = photo_vars.as_ref().unwrap_or(&self.custom_vars);
                let tech = self.technical_map.get(&path).cloned().unwrap_or_default();
                let existing_prov = self
                    .variable_provenance_map
                    .get(&path)
                    .cloned()
                    .or_else(|| load_photo_provenance(&path));
                let meta = self.metadata_map.entry(path.clone()).or_default();
                let prev_meta = meta.clone();
                self.form.write_into(meta, batch_mode);
                if expand_vars {
                    let mut prov = existing_prov.unwrap_or_default();
                    VariableSpanResolver::reprocess_metadata_with_provenance(
                        meta,
                        &mut prov,
                        &path,
                        &tech,
                        custom_vars,
                        seq + 1,
                        &self.user_initials,
                        vm_text,
                        &person_titles,
                        &self.variable_list_separators,
                        &self.variable_affix_rules,
                        None,
                    );
                    let _ = crate::templates::resolve_metadata_in_place_with_voice_memo(
                        meta,
                        &path,
                        &tech,
                        custom_vars,
                        seq + 1,
                        vm_text,
                    );
                    meta.headline = crate::templates::expand_code_replacements(
                        &meta.headline,
                        &self.code_replacements,
                        "\\",
                    );
                    meta.description = crate::templates::expand_code_replacements(
                        &meta.description,
                        &self.code_replacements,
                        "\\",
                    );
                    meta.extended_description = crate::templates::expand_code_replacements(
                        &meta.extended_description,
                        &self.code_replacements,
                        "\\",
                    );
                    meta.instructions = crate::templates::expand_code_replacements(
                        &meta.instructions,
                        &self.code_replacements,
                        "\\",
                    );
                    meta.headline = self.team_store.expand_inline_codes(&meta.headline);
                    meta.description = self.team_store.expand_inline_codes(&meta.description);
                    let norm = prov.normalized_for_persistence();
                    save_photo_provenance(&path, norm.as_ref());
                    if let Some(p) = norm {
                        self.variable_provenance_map.insert(path.clone(), p);
                    } else {
                        self.variable_provenance_map.remove(&path);
                    }
                } else if let Some(prev_prov) = existing_prov {
                    // Reconcile tracked provenance spans against any modified fields (PR #165:
                    // preserve untouched spans, clear detached/edited fields).
                    let mut modified_keys = HashSet::new();
                    for &k in MetadataVariableProvenance::TRACKED_FIELD_KEYS {
                        if MetadataVariableProvenance::field_text(k, &prev_meta)
                            != MetadataVariableProvenance::field_text(k, meta)
                        {
                            modified_keys.insert(k.to_string());
                        }
                    }
                    let incoming_opt = self.variable_provenance_map.get(&path).cloned();
                    let merged = MetadataVariableProvenance::merged(
                        Some(&prev_prov),
                        incoming_opt.as_ref(),
                        &modified_keys,
                        Some(meta),
                    );
                    save_photo_provenance(&path, merged.as_ref());
                    if let Some(p) = merged {
                        self.variable_provenance_map.insert(path.clone(), p);
                    } else {
                        self.variable_provenance_map.remove(&path);
                    }
                }
                meta.has_saved_metadata = meta.has_descriptive_content();
                let meta_clone = meta.clone();
                let ed = self.edits.get(&path).cloned();
                let origin = if expand_vars {
                    crate::conflict_recovery::ConflictOrigin::VariableProcessing
                } else {
                    crate::conflict_recovery::ConflictOrigin::CaptionMetadata
                };
                self.enqueue_metadata_write_with_origin(path, meta_clone, ed, origin, false);
            }
        }

        self.form.dirty = false;
        self.sync_form_from_selection();
        let dest_label = if all_raw {
            "Saved to XMP sidecar"
        } else {
            "Saved to image"
        };
        self.record_metadata_save_confirmation(dest_label, cx);
        self.status_message = if count == 1 {
            format!(
                "Saved IPTC/XMP metadata{}",
                if expand_vars { " (variables expanded)" } else { "" }
            )
        } else {
            format!(
                "Batch-saved modified fields to {count} photo(s){}",
                if expand_vars { " (variables expanded)" } else { "" }
            )
        };
        cx.notify();
    }

    pub(crate) fn apply_template_to_selection(&mut self, tpl_idx: usize, cx: &mut Context<Self>) {
        self.apply_template_to_selection_with_mode(tpl_idx, TemplateApplyMode::Replace, cx);
    }

    /// Applies a metadata template; `mode` is the template palette's Return / ⌥↩ / ⇧↩ choice.
    pub(crate) fn apply_template_to_selection_with_mode(
        &mut self,
        tpl_idx: usize,
        mode: TemplateApplyMode,
        cx: &mut Context<Self>,
    ) {
        let Some(tpl) = self.templates.get(tpl_idx).cloned() else {
            return;
        };
        let base_targets = self.selected_indices_in_display_order();
        if base_targets.is_empty() {
            self.status_message = "Select at least one photo to apply a template.".to_string();
            cx.notify();
            return;
        }
        let count = base_targets.len();
        let mut preflight_items: Vec<(usize, PathBuf, PhotoMetadata)> = Vec::new();
        for (seq, idx) in base_targets.iter().enumerate() {
            let group = self.expand_with_paired_siblings(&[*idx]);
            for gidx in group {
                let Some(entry) = self.photos.get(gidx) else {
                    continue;
                };
                let path = entry.path.clone();
                let photo_vars = self.photo_custom_vars(&entry.file_name);
                let tech = self.technical_map.get(&path).cloned().unwrap_or_default();
                let mut preview = self.metadata_map.get(&path).cloned().unwrap_or_default();
                mode.template_for(&tpl, &preview).apply_to(
                    &mut preview,
                    &path,
                    &tech,
                    photo_vars.as_ref().unwrap_or(&self.custom_vars),
                    seq + 1,
                );
                preflight_items.push((gidx, path, preview));
            }
        }
        let preflight_refs: Vec<(&Path, &PhotoMetadata)> = preflight_items
            .iter()
            .map(|(_, p, m)| (p.as_path(), m))
            .collect();
        let vm_contexts = match crate::templates::preflight_voice_memo_batch(
            &preflight_refs,
            crate::templates::load_voice_memo_transcript_for_photo,
        ) {
            Ok(ctxs) => ctxs,
            Err(err) => {
                self.status_message = err.to_string();
                cx.notify();
                return;
            }
        };

        let person_titles = self.person_titles_map();
        let mut cursor = 0usize;
        for (seq, idx) in base_targets.iter().enumerate() {
            let group = self.expand_with_paired_siblings(&[*idx]);
            for gidx in group {
                let Some(entry) = self.photos.get(gidx) else {
                    continue;
                };
                let vm_text = vm_contexts
                    .get(cursor)
                    .and_then(|c| c.as_ref())
                    .map(|c| c.reviewed_text.as_str());
                cursor += 1;

                let path = entry.path.clone();
                let photo_vars = self.photo_custom_vars(&entry.file_name);
                let tech = self.technical_map.get(&path).cloned().unwrap_or_default();
                let existing_prov = self
                    .variable_provenance_map
                    .get(&path)
                    .cloned()
                    .or_else(|| load_photo_provenance(&path));
                let meta = self.metadata_map.entry(path.clone()).or_default();
                let photo_tpl = mode.template_for(&tpl, meta);
                let updated_prov = photo_tpl.apply_to_with_provenance(
                    meta,
                    &path,
                    &tech,
                    photo_vars.as_ref().unwrap_or(&self.custom_vars),
                    seq + 1,
                    &self.user_initials,
                    vm_text,
                    &person_titles,
                    &self.variable_list_separators,
                    &self.variable_affix_rules,
                    existing_prov.as_ref(),
                );
                let norm_prov = updated_prov.normalized_for_persistence();
                save_photo_provenance(&path, norm_prov.as_ref());
                if let Some(p) = norm_prov {
                    self.variable_provenance_map.insert(path.clone(), p);
                } else {
                    self.variable_provenance_map.remove(&path);
                }
                let meta_clone = meta.clone();
                let ed = self.edits.get(&path).cloned();
                self.enqueue_metadata_write_with_origin(
                    path,
                    meta_clone,
                    ed,
                    crate::conflict_recovery::ConflictOrigin::VariableProcessing,
                    false,
                );
            }
        }
        self.sync_form_from_selection();
        self.record_metadata_save_confirmation(format!("Applied template '{}'", tpl.name), cx);
        let hk_suffix = tpl
            .shortcut_slot
            .and_then(|s| template_slot_label(cx, s))
            .map(|label| format!(" ({label})"))
            .unwrap_or_default();
        let mode_suffix = match mode {
            TemplateApplyMode::Replace => String::new(),
            other => format!(" — {}", other.display_name()),
        };
        self.status_message = format!(
            "Applied template '{}'{hk_suffix}{mode_suffix} to {count} photo(s) with variables resolved",
            tpl.name
        );
        cx.notify();
    }

    pub(super) fn apply_template_by_shortcut_slot(
        &mut self,
        slot: u8,
        fallback_positional: bool,
        cx: &mut Context<Self>,
    ) {
        let target_idx = find_template_for_shortcut(&self.templates, slot).or_else(|| {
            if fallback_positional {
                let pos = slot.saturating_sub(1) as usize;
                (pos < self.templates.len()).then_some(pos)
            } else {
                None
            }
        });
        if let Some(idx) = target_idx {
            if self.show_quick_template_modal {
                self.show_quick_template_modal = false;
                if self.active_input == Some(InputFieldId::QuickTemplateFilter) {
                    self.active_input = None;
                }
            }
            self.apply_template_to_selection(idx, cx);
        } else {
            let key = template_slot_label(cx, slot).unwrap_or_else(|| format!("template slot {slot}"));
            self.status_message = format!(
                "No template assigned to {key} — open Templates to assign a shortcut"
            );
            cx.notify();
        }
    }

    pub(super) fn open_quick_template_modal(&mut self, cx: &mut Context<Self>) {
        self.show_quick_template_modal = true;
        self.quick_template_query.clear();
        self.quick_template_cursor = 0;
        self.quick_template_creating = false;
        self.assigning_template_shortcut = None;
        self.toolbar_popover = ToolbarPopover::None;
        self.context_menu = None;
        self.active_input = Some(InputFieldId::QuickTemplateFilter);
        cx.notify();
    }

    pub(super) fn close_quick_template_modal(&mut self, cx: &mut Context<Self>) {
        self.show_quick_template_modal = false;
        self.quick_template_creating = false;
        self.assigning_template_shortcut = None;
        if matches!(
            self.active_input,
            Some(
                InputFieldId::QuickTemplateFilter
                    | InputFieldId::NewTemplateName
                    | InputFieldId::NewDevelopTemplateName
            )
        ) {
            self.active_input = None;
        }
        cx.notify();
    }

    pub(super) fn begin_quick_template_create(
        &mut self,
        seed_name: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.primary_index.is_none() {
            self.status_message = "Select an image first to create a template from it".to_string();
            cx.notify();
            return;
        }
        let seed = seed_name
            .unwrap_or_else(|| self.quick_template_query.value.trim().to_string());
        self.quick_template_creating = true;
        if self.mode == ViewMode::Edit {
            self.new_develop_template_name_buf.set_value(seed);
            self.active_input = Some(InputFieldId::NewDevelopTemplateName);
        } else {
            self.editing_template_index = None;
            self.new_template_name.set_value(seed);
            self.active_input = Some(InputFieldId::NewTemplateName);
        }
        cx.notify();
    }

    pub(super) fn selected_image_metadata_for_template(&self) -> Option<(String, PhotoMetadata)> {
        let idx = self.primary_index?;
        let entry = self.photos.get(idx)?;
        let meta = if !self.form.is_multi {
            let mut snap = self.form.to_snapshot_metadata();
            if let Some(stored) = self.metadata_map.get(&entry.path) {
                if snap.rating == 0 {
                    snap.rating = stored.rating;
                }
                if snap.color_label == ColorLabel::None {
                    snap.color_label = stored.color_label;
                }
                if snap.gps_latitude.is_none() {
                    snap.gps_latitude = stored.gps_latitude;
                    snap.gps_longitude = stored.gps_longitude;
                }
            }
            snap
        } else {
            self.metadata_map
                .get(&entry.path)
                .cloned()
                .unwrap_or_default()
        };
        Some((entry.file_name.clone(), meta))
    }

    pub(super) fn save_metadata_template_from_selected(
        &mut self,
        name: String,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((file_name, snap)) = self.selected_image_metadata_for_template() else {
            self.status_message = "Select an image first to create a template from it".to_string();
            cx.notify();
            return false;
        };
        let trimmed = name.trim().to_string();
        let label = if trimmed.is_empty() {
            format!("Template {}", self.templates.len() + 1)
        } else {
            trimmed
        };
        let tpl = MetadataTemplate::from_metadata(label.clone(), &snap);
        self.templates.push(tpl);
        save_templates(&self.templates);
        self.new_template_name.clear();
        self.status_message = format!("Saved metadata template '{label}' from {file_name}");
        cx.notify();
        true
    }

    pub(super) fn filtered_quick_template_indices(&self) -> Vec<usize> {
        let raw_q = self.quick_template_query.value.trim().to_ascii_lowercase();
        let q_digit = raw_q
            .trim_start_matches('^')
            .trim_start_matches('⌃')
            .parse::<u8>()
            .ok()
            .filter(|&d| (1..=9).contains(&d));
        if self.mode == ViewMode::Edit {
            return self
                .develop_templates
                .iter()
                .enumerate()
                .filter(|(_, dt)| {
                    if raw_q.is_empty() {
                        return true;
                    }
                    if let Some(d) = q_digit
                        && dt.shortcut_slot == Some(d)
                    {
                        return true;
                    }
                    dt.name.to_ascii_lowercase().contains(&raw_q)
                })
                .map(|(i, _)| i)
                .collect();
        }
        self.templates
            .iter()
            .enumerate()
            .filter(|(_, t)| {
                if raw_q.is_empty() {
                    return true;
                }
                if let Some(d) = q_digit
                    && t.shortcut_slot == Some(d)
                {
                    return true;
                }
                t.name.to_ascii_lowercase().contains(&raw_q)
                    || t.headline.to_ascii_lowercase().contains(&raw_q)
                    || t.description.to_ascii_lowercase().contains(&raw_q)
                    || t.event.to_ascii_lowercase().contains(&raw_q)
                    || t.keywords
                        .iter()
                        .any(|k| k.to_ascii_lowercase().contains(&raw_q))
            })
            .map(|(i, _)| i)
            .collect()
    }

    pub(super) fn insert_variable_token(&mut self, token: &str, cx: &mut Context<Self>) {
        let target = self.variable_target_field;
        if let Some(buf) = self.input_buffer_mut(target) {
            if !buf.replace_active_brace_token(token) {
                buf.insert_str(token);
            }
            if Self::is_metadata_form_field(target) {
                self.form.mark_touched(target);
            } else if target == InputFieldId::RenamePattern {
                self.sync_rename_recipe_from_inputs();
            } else if matches!(
                target,
                InputFieldId::ExportFilenamePattern | InputFieldId::ExportWatermarkText
            ) {
                self.sync_export_preset_from_inputs();
            } else if matches!(
                target,
                InputFieldId::IngestSubfolder | InputFieldId::IngestRenamePattern
            ) {
                self.sync_ingest_from_inputs();
            }
            self.active_input = Some(target);
            self.status_message = format!("Inserted {token}");
            cx.notify();
        }
    }


    // -------------------------------------------------------------------------
    // Right-Click Context Menu, Clipboard Paths & OS Reveal
    // -------------------------------------------------------------------------

    pub(super) fn open_photo_context_menu(
        &mut self,
        idx: usize,
        pos: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if idx >= self.photos.len() {
            return;
        }
        self.active_input = None;
        if !self.selected_indices.contains(&idx) {
            self.selected_indices.clear();
            self.selected_indices.insert(idx);
            self.primary_index = Some(idx);
            self.sync_form_from_selection();
            self.refresh_scope_from_selection(window);
        } else {
            self.primary_index = Some(idx);
        }

        let vp = window.viewport_size();
        let vp_w: f32 = vp.width.into();
        let vp_h: f32 = vp.height.into();
        let menu_w = 248.0f32;
        let menu_h = 468.0f32;
        let raw_x: f32 = pos.x.into();
        let raw_y: f32 = pos.y.into();
        let x = raw_x.clamp(8.0, (vp_w - menu_w - 8.0).max(8.0));
        let y = raw_y.clamp(8.0, (vp_h - menu_h - 8.0).max(8.0));

        self.context_menu = Some(PhotoContextMenu {
            x,
            y,
            photo_index: idx,
        });
        cx.notify();
    }

    pub(super) fn copy_selected_image_paths(&mut self, filenames_only: bool, cx: &mut Context<Self>) {
        let mut paths: Vec<PathBuf> = self
            .selected_indices_in_display_order()
            .into_iter()
            .filter_map(|idx| self.photos.get(idx).map(|e| e.path.clone()))
            .collect();
        if paths.is_empty()
            && let Some(p) = self.editing_path.clone()
        {
            paths.push(p);
        }
        if paths.is_empty() {
            return;
        }

        let text = if filenames_only {
            paths
                .iter()
                .map(|p| path_file_name(p))
                .collect::<Vec<_>>()
                .join("\n")
        } else {
            paths
                .iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join("\n")
        };

        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
        self.status_message = if paths.len() == 1 {
            if filenames_only {
                format!("Copied filename: {text}")
            } else {
                format!("Copied path: {text}")
            }
        } else if filenames_only {
            format!("Copied {} filenames to clipboard", paths.len())
        } else {
            format!("Copied {} image paths to clipboard", paths.len())
        };
        cx.notify();
    }

    pub(super) fn reveal_selected_in_file_manager(&mut self, cx: &mut Context<Self>) {
        let path = self
            .primary_index
            .and_then(|i| self.photos.get(i))
            .map(|e| e.path.clone())
            .or_else(|| self.editing_path.clone());
        let Some(path) = path else {
            return;
        };

        #[cfg(target_os = "macos")]
        let spawn_res = std::process::Command::new("open")
            .arg("-R")
            .arg(&path)
            .spawn();

        #[cfg(not(target_os = "macos"))]
        let spawn_res = {
            let dir = path.parent().unwrap_or(&path);
            std::process::Command::new("xdg-open").arg(dir).spawn()
        };

        match spawn_res {
            Ok(_) => {
                #[cfg(target_os = "macos")]
                let mgr = "Finder";
                #[cfg(not(target_os = "macos"))]
                let mgr = "File Manager";
                self.status_message = format!("Revealed {} in {mgr}", path_file_name(&path));
            }
            Err(err) => {
                self.status_message = format!("Could not reveal file: {err}");
            }
        }
        cx.notify();
    }

    pub(super) fn open_selected_in_default_app(&mut self, cx: &mut Context<Self>) {
        let path = self
            .primary_index
            .and_then(|i| self.photos.get(i))
            .map(|e| e.path.clone())
            .or_else(|| self.editing_path.clone());
        let Some(path) = path else {
            return;
        };

        #[cfg(target_os = "macos")]
        let spawn_res = std::process::Command::new("open").arg(&path).spawn();

        #[cfg(not(target_os = "macos"))]
        let spawn_res = std::process::Command::new("xdg-open").arg(&path).spawn();

        match spawn_res {
            Ok(_) => {
                self.status_message =
                    format!("Opened {} in default external app", path_file_name(&path));
            }
            Err(err) => {
                self.status_message = format!("Could not open file in external app: {err}");
            }
        }
        cx.notify();
    }

    // -------------------------------------------------------------------------
    // Visual Similarity Sorting, Batch Rename, Structured Keywords & Redact
    // -------------------------------------------------------------------------

    pub(super) fn recompute_similarity_scores(&mut self) {
        self.similarity_scores.clear();
        let Some(ref_path) = self.similarity_ref.clone() else {
            return;
        };
        let Some(ref_fp) = self.fingerprints.get(&ref_path) else {
            return;
        };
        for (path, fp) in &self.fingerprints {
            let score = if path == &ref_path {
                1.0
            } else {
                ref_fp.similarity(fp)
            };
            self.similarity_scores.insert(path.clone(), score);
        }
    }

    pub(super) fn activate_similarity_sort(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.photos.is_empty() {
            return;
        }
        let ref_idx = self
            .primary_index
            .or_else(|| self.visible_indices().first().copied())
            .unwrap_or(0);
        let Some(ref_entry) = self.photos.get(ref_idx) else {
            return;
        };
        let ref_path = ref_entry.path.clone();
        let ref_name = ref_entry.file_name.clone();
        self.similarity_ref = Some(ref_path.clone());
        self.sort_field = SortField::Similarity;
        self.sort_ascending = true;

        let missing: Vec<PathBuf> = self
            .photos
            .iter()
            .map(|e| e.path.clone())
            .filter(|p| !self.fingerprints.contains_key(p))
            .collect();

        if missing.is_empty() {
            self.recompute_similarity_scores();
            self.is_analyzing_similarity = false;
            self.status_message = format!("Sorted by visual similarity to {ref_name}");
            cx.notify();
            return;
        }

        self.similarity_gen += 1;
        let generation = self.similarity_gen;
        self.is_analyzing_similarity = true;
        self.similarity_total = self.photos.len();
        self.similarity_done = self.photos.len().saturating_sub(missing.len());
        self.activity_text = format!(
            "Similarity {}/{}...",
            self.similarity_done, self.similarity_total
        );
        self.status_message = format!("Analyzing visual similarity to {ref_name}...");
        self.recompute_similarity_scores();
        cx.notify();

        let decoder = self.decoder.clone();
        cx.spawn_in(window, async move |this, cx| {
            for chunk in missing.chunks(8) {
                let paths = chunk.to_vec();
                let dec = decoder.clone();
                let results = cx
                    .background_executor()
                    .spawn(async move {
                        use rayon::prelude::*;
                        paths
                            .into_par_iter()
                            .filter_map(|p| {
                                let thumb = dec.load_thumbnail(&p, THUMB_MAX_EDGE).ok()?;
                                let fp = VisualFingerprint::from_bgra8(
                                    &thumb.bgra,
                                    thumb.width,
                                    thumb.height,
                                );
                                Some((p, fp))
                            })
                            .collect::<Vec<_>>()
                    })
                    .await;

                let keep_going = this
                    .update(cx, |app, cx| {
                        if app.similarity_gen != generation {
                            return false;
                        }
                        for (p, fp) in results {
                            app.fingerprints.insert(p, fp);
                        }
                        app.similarity_done = app.fingerprints.len().min(app.similarity_total);
                        app.recompute_similarity_scores();
                        app.activity_text = format!(
                            "Similarity {}/{}...",
                            app.similarity_done, app.similarity_total
                        );
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);

                if !keep_going {
                    return;
                }
            }

            let _ = this.update(cx, |app, cx| {
                if app.similarity_gen == generation {
                    app.is_analyzing_similarity = false;
                    app.recompute_similarity_scores();
                    app.activity_text = "Idle".to_string();
                    app.status_message = format!("Sorted by visual similarity to {ref_name}");
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn sync_rename_recipe_from_inputs(&mut self) {
        self.rename_recipe.pattern = self.rename_pattern_buf.value.clone();
        self.rename_recipe.find = self.rename_find_buf.value.clone();
        self.rename_recipe.replace = self.rename_replace_buf.value.clone();
        self.rename_recipe.start_seq = self
            .rename_start_seq_buf
            .value
            .trim()
            .parse::<usize>()
            .unwrap_or(1)
            .max(1);
    }

    pub(super) fn load_rename_recipe_into_inputs(&mut self, recipe: RenameRecipe) {
        self.rename_pattern_buf.set_value(recipe.pattern.clone());
        self.rename_find_buf.set_value(recipe.find.clone());
        self.rename_replace_buf.set_value(recipe.replace.clone());
        self.rename_start_seq_buf
            .set_value(recipe.start_seq.to_string());
        self.rename_recipe = recipe;
    }

    pub(super) fn selected_indices_in_display_order(&self) -> Vec<usize> {
        let visible = self.visible_indices();
        let mut ordered: Vec<usize> = visible
            .into_iter()
            .filter(|i| self.selected_indices.contains(i))
            .collect();
        if ordered.is_empty()
            && let Some(p) = self.primary_index
        {
            ordered.push(p);
        }
        ordered
    }

    pub(super) fn execute_batch_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_rename_recipe_from_inputs();
        let indices = self.selected_indices_in_display_order();
        if indices.is_empty() {
            return;
        }
        let plan = build_rename_plan(
            &self.photos,
            &indices,
            &self.metadata_map,
            &self.technical_map,
            &self.custom_vars,
            &self.rename_recipe,
        );
        let changing = plan.iter().filter(|p| p.changed).count();
        if changing == 0 {
            self.status_message = "Batch Rename: no filenames would change".to_string();
            cx.notify();
            return;
        }

        // Collect all paired photo moves before executing so we remap sibling PhotoEntrys too
        let mut path_remaps: Vec<(PathBuf, PathBuf)> = Vec::new();
        for item in &plan {
            if item.changed {
                path_remaps.push((item.original.clone(), item.target.clone()));
                for l in &item.linked {
                    if l.kind == crate::rename::LinkedFileKind::PairedPhoto {
                        path_remaps.push((l.original.clone(), l.target.clone()));
                    }
                }
            }
        }

        match execute_rename_plan(&plan) {
            Ok(executed) => {
                let linked_total: usize = executed.iter().map(|e| e.linked_count).sum();

                let mut face_changed = false;
                let mut upload_changed = false;
                for (old_path, new_path) in &path_remaps {
                    let old_name = path_file_name(old_path);
                    let new_name = path_file_name(new_path);

                    if let Some(entry) = self.photos.iter_mut().find(|e| &e.path == old_path) {
                        entry.path = new_path.clone();
                        entry.file_name = new_name.clone();
                    }
                    if let Some(m) = self.metadata_map.remove(old_path) {
                        self.metadata_map.insert(new_path.clone(), m);
                    }
                    if let Some(t) = self.technical_map.remove(old_path) {
                        self.technical_map.insert(new_path.clone(), t);
                    }
                    if let Some(e) = self.edits.remove(old_path) {
                        self.edits.insert(new_path.clone(), e);
                    }
                    if let Some(u) = self.edit_undo_stack.remove(old_path) {
                        self.edit_undo_stack.insert(new_path.clone(), u);
                    }
                    if let Some(r) = self.edit_redo_stack.remove(old_path) {
                        self.edit_redo_stack.insert(new_path.clone(), r);
                    }
                    if let Some(th) = self.thumbnails.remove(old_path) {
                        self.thumbnails.insert(new_path.clone(), th);
                    }
                    if let Some(prev) = self.preview_cache.remove(old_path) {
                        self.preview_cache.insert(new_path.clone(), prev);
                    }
                    for slot in &mut self.preview_order {
                        if slot == old_path {
                            *slot = new_path.clone();
                        }
                    }
                    if let Some(fp) = self.fingerprints.remove(old_path) {
                        self.fingerprints.insert(new_path.clone(), fp);
                    }
                    if let Some(sc) = self.similarity_scores.remove(old_path) {
                        self.similarity_scores.insert(new_path.clone(), sc);
                    }
                    if self.similarity_ref.as_ref() == Some(old_path) {
                        self.similarity_ref = Some(new_path.clone());
                    }
                    if self.editing_path.as_ref() == Some(old_path) {
                        self.editing_path = Some(new_path.clone());
                    }
                    if let Some(hdr) = self.hdr_preview_cache.remove(old_path) {
                        self.hdr_preview_cache.insert(new_path.clone(), hdr);
                    }
                    if self.auto_draft_unsure.remove(old_path) {
                        self.auto_draft_unsure.insert(new_path.clone());
                    }
                    if let Some(sha) = self.analysis_sha256_cache.remove(old_path) {
                        self.analysis_sha256_cache.insert(new_path.clone(), sha);
                    }
                    if self.failed_thumbnails.remove(old_path) {
                        self.failed_thumbnails.insert(new_path.clone());
                    }
                    if let Ok(mut baselines) = self.xmp_baselines.lock()
                        && let Some(rev) = baselines.remove(old_path)
                    {
                        baselines.insert(new_path.clone(), rev);
                    }
                    if self.face_db.rename_photo_references(&old_name, &new_name) {
                        face_changed = true;
                    }
                    if self.uploaded_tracker.rename_photo_references(&old_name, &new_name) {
                        upload_changed = true;
                    }
                }
                self.rebuild_paired_raw_index();
                if face_changed {
                    self.save_face_db_logged();
                }
                if upload_changed
                    && let Some(dir) = &self.current_dir
                {
                    let _ = self.uploaded_tracker.save(dir);
                }
                self.rename_plan_dirty = true;

                let _ = window;
                self.status_message = if linked_total > 0 {
                    format!(
                        "Renamed {} photo(s) (+{} linked sidecars/pairs)",
                        executed.len(),
                        linked_total
                    )
                } else {
                    format!("Renamed {} photo(s)", executed.len())
                };
                cx.notify();
            }
            Err(err) => {
                self.status_message = format!("Batch Rename failed (rolled back): {err}");
                cx.notify();
            }
        }
    }

    pub(super) fn sync_export_preset_from_inputs(&mut self) {
        self.export_preset.filename_pattern = self.export_filename_buf.value.clone();
        self.export_preset.custom_subfolder_name =
            sanitize_export_subfolder_name(&self.export_custom_subfolder_buf.value)
                .unwrap_or_else(|| "Edited".to_string());
        self.export_preset.watermark_text = self.export_watermark_buf.value.clone();
    }

    pub(super) fn load_export_preset_into_inputs(&mut self, preset: ExportPreset) {
        self.export_filename_buf
            .set_value(preset.filename_pattern.clone());
        self.export_custom_subfolder_buf
            .set_value(preset.custom_subfolder_name.clone());
        self.export_watermark_buf
            .set_value(preset.watermark_text.clone());
        self.export_preset = preset;
    }

    /// Surface exported subfolders in the sidebar tree (and reload current folder when exporting
    /// beside originals) — matches SwiftUI PR #156 & commit `7b76fd6d`.
    pub(super) fn notify_exported_output_dirs(
        &mut self,
        output_dirs: &[PathBuf],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(cur_dir) = self.current_dir.clone() else {
            return;
        };
        let mut beside_originals = false;
        let mut created_subfolder: Option<PathBuf> = None;
        for out in output_dirs {
            if out == &cur_dir {
                beside_originals = true;
            } else if out.parent() == Some(cur_dir.as_path()) || out.starts_with(&cur_dir) {
                created_subfolder = Some(out.clone());
            }
        }
        if beside_originals {
            self.load_directory(cur_dir.clone(), window, cx);
        }
        if let Some(sub) = created_subfolder {
            self.subfolders = list_subdirectories(&cur_dir);
            self.expand_sidebar_to_dir(&sub);
            self.sidebar_highlighted_dir = Some(Self::normalize_dir_key(&sub));
            cx.notify();
        }
    }

    #[allow(dead_code)]
    pub(super) fn apply_structured_keyword_to_selection(
        &mut self,
        category: &str,
        tag: &str,
        cx: &mut Context<Self>,
    ) {
        let base_targets = self.selected_indices_in_display_order();
        if base_targets.is_empty() {
            return;
        }
        let targets = self.expand_with_paired_siblings(&base_targets);
        let include_parent = self.include_parent_keyword;
        // Decide add vs remove based on primary photo so clicking a tagged chip toggles it cleanly
        let removing = self
            .primary_index
            .and_then(|i| self.photos.get(i))
            .and_then(|e| self.metadata_map.get(&e.path))
            .is_some_and(|m| m.keywords.iter().any(|k| k.eq_ignore_ascii_case(tag)));
        for idx in targets {
            if let Some(entry) = self.photos.get(idx) {
                let path = entry.path.clone();
                let meta = self.metadata_map.entry(path.clone()).or_default();
                if removing {
                    meta.keywords.retain(|k| !k.eq_ignore_ascii_case(tag));
                    meta.has_saved_metadata = meta.has_descriptive_content();
                } else {
                    let _ = toggle_structured_keyword(meta, category, tag, include_parent);
                }
                let meta_clone = meta.clone();
                let ed = self.edits.get(&path).cloned();
                self.enqueue_metadata_write(path, meta_clone, ed);
            }
        }
        self.sync_form_from_selection();
        let count = base_targets.len();
        self.status_message = if removing {
            format!("Removed '{tag}' from {count} photo(s)")
        } else if include_parent {
            format!("Tagged {count} photo(s) with '{category} > {tag}'")
        } else {
            format!("Tagged {count} photo(s) with '{tag}'")
        };
        cx.notify();
    }

    pub(super) fn toggle_media_topic_for_selection(
        &mut self,
        code: &str,
        label: &str,
        cx: &mut Context<Self>,
    ) {
        let base_targets = self.selected_indices_in_display_order();
        if base_targets.is_empty() {
            return;
        }
        let targets = self.expand_with_paired_siblings(&base_targets);
        let mut added = true;
        for (i, idx) in targets.iter().enumerate() {
            if let Some(entry) = self.photos.get(*idx) {
                let path = entry.path.clone();
                let meta = self.metadata_map.entry(path.clone()).or_default();
                let res = toggle_media_topic(meta, code, label);
                if i == 0 {
                    added = res;
                }
                let meta_clone = meta.clone();
                let ed = self.edits.get(&path).cloned();
                self.enqueue_metadata_write(path, meta_clone, ed);
            }
        }
        self.sync_form_from_selection();
        let count = base_targets.len();
        self.status_message = if added {
            format!("Added IPTC Media Topic '{label}' ({code}) to {count} photo(s)")
        } else {
            format!("Removed IPTC Media Topic '{label}' from {count} photo(s)")
        };
        cx.notify();
    }

    /// Returns `(ox_local, oy_local, disp_w, disp_h)` of the rendered image in `edit-viewport`
    /// coordinates (matching `map_edit_viewport_point` and `inset_4()` padding).
    pub(super) fn edit_viewport_image_rect(&self) -> Option<(f32, f32, f32, f32)> {
        let bounds = self.edit_viewport_bounds.get();
        let bw: f32 = bounds.size.width.into();
        let bh: f32 = bounds.size.height.into();
        if bw < 20.0 || bh < 20.0 {
            return None;
        }
        let working = self.working.as_ref()?;
        let cur = self.current_edits();
        let (rw, rh) = if cur.rotation_quarter_turns % 2 == 1 {
            (working.linear.height as f32, working.linear.width as f32)
        } else {
            (working.linear.width as f32, working.linear.height as f32)
        };
        let crop = if self.show_crop_panel {
            CropRect::default()
        } else {
            cur.crop.sanitized()
        };
        let img_w = (rw * crop.w).max(1.0);
        let img_h = (rh * crop.h).max(1.0);
        let img_aspect = img_w / img_h;
        let box_aspect = bw / bh;

        let (base_w, base_h) = if box_aspect > img_aspect {
            (bh * img_aspect, bh)
        } else {
            (bw, bw / img_aspect)
        };
        let z = self.zoom_level.max(1.0);
        let disp_w = base_w * z;
        let disp_h = base_h * z;
        let ox = 16.0 + (bw - disp_w) * 0.5 + self.pan_x;
        let oy = 16.0 + (bh - disp_h) * 0.5 + self.pan_y;
        Some((ox, oy, disp_w, disp_h))
    }

    /// Map a window mouse point into normalized `(0..1, 0..1)` coordinates of the currently
    /// rendered Edit viewport image (accounting for `ObjectFit::Contain` letterboxing, zoom, pan, and crop).
    pub(super) fn map_edit_viewport_point(&self, mx: f32, my: f32) -> Option<(f32, f32)> {
        let bounds = self.edit_viewport_bounds.get();
        let bx: f32 = bounds.origin.x.into();
        let by: f32 = bounds.origin.y.into();
        let bw: f32 = bounds.size.width.into();
        let bh: f32 = bounds.size.height.into();
        if bw < 20.0 || bh < 20.0 {
            return None;
        }
        let working = self.working.as_ref()?;
        let cur = self.current_edits();
        let (rw, rh) = if cur.rotation_quarter_turns % 2 == 1 {
            (working.linear.height as f32, working.linear.width as f32)
        } else {
            (working.linear.width as f32, working.linear.height as f32)
        };
        let crop = if self.show_crop_panel {
            CropRect::default()
        } else {
            cur.crop.sanitized()
        };
        let img_w = (rw * crop.w).max(1.0);
        let img_h = (rh * crop.h).max(1.0);
        let img_aspect = img_w / img_h;
        let box_aspect = bw / bh;

        let (base_w, base_h) = if box_aspect > img_aspect {
            (bh * img_aspect, bh)
        } else {
            (bw, bw / img_aspect)
        };
        let z = self.zoom_level.max(1.0);
        let disp_w = base_w * z;
        let disp_h = base_h * z;
        let ox = bx + (bw - disp_w) * 0.5 + self.pan_x;
        let oy = by + (bh - disp_h) * 0.5 + self.pan_y;

        let vx = ((mx - ox) / disp_w).clamp(0.0, 1.0);
        let vy = ((my - oy) / disp_h).clamp(0.0, 1.0);
        Some((vx, vy))
    }

    pub(super) fn is_brush_cursor_active(&self) -> bool {
        if self.mode != ViewMode::Edit || !self.brush_painting || self.show_crop_panel || self.wb_eyedropper_active {
            return false;
        }
        let Some(lid) = self.selected_layer_id else {
            return false;
        };
        self.current_edits()
            .layers
            .iter()
            .any(|l| l.id == lid && matches!(l.kind, MaskKind::Brush | MaskKind::AiMask))
    }

    pub(super) fn update_edit_cursor_local(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        if self.mode != ViewMode::Edit {
            if self.edit_cursor_local.take().is_some() {
                cx.notify();
            }
            return;
        }
        let bounds = self.edit_viewport_bounds.get();
        let bx: f32 = bounds.origin.x.into();
        let by: f32 = bounds.origin.y.into();
        let bw: f32 = bounds.size.width.into();
        let bh: f32 = bounds.size.height.into();
        let mx: f32 = pos.x.into();
        let my: f32 = pos.y.into();

        if bw > 20.0
            && bh > 20.0
            && mx >= bx
            && mx <= bx + bw
            && my >= by
            && my <= by + bh
        {
            self.edit_cursor_local = Some((mx - bx + 16.0, my - by + 16.0));
            if self.is_brush_cursor_active() {
                cx.notify();
            }
        } else if !self.layer_canvas_dragging && self.edit_cursor_local.take().is_some() {
            cx.notify();
        }
    }

    /// Returns `(center_x, center_y, outer_radius_px, inner_feather_radius_px)` in `edit-viewport`
    /// coordinates when hovering/painting with a Brush layer (including when zoomed in!) OR dragging brush sliders.
    pub(super) fn compute_brush_preview_rings(&self) -> Option<(f32, f32, f32, f32)> {
        if self.mode != ViewMode::Edit {
            return None;
        }
        let dragging_brush_slider = self
            .active_drag
            .as_ref()
            .is_some_and(|d| d.param.is_tool_slider());
        if !self.is_brush_cursor_active() && !dragging_brush_slider {
            return None;
        }

        let bounds = self.edit_viewport_bounds.get();
        let bw: f32 = bounds.size.width.into();
        let bh: f32 = bounds.size.height.into();
        if bw < 20.0 || bh < 20.0 {
            return None;
        }
        let working = self.working.as_ref()?;
        let cur = self.current_edits();
        let (rw, rh) = if cur.rotation_quarter_turns % 2 == 1 {
            (working.linear.height as f32, working.linear.width as f32)
        } else {
            (working.linear.width as f32, working.linear.height as f32)
        };
        let crop = cur.crop.sanitized();
        let img_aspect = (rw * crop.w).max(1.0) / (rh * crop.h).max(1.0);
        let box_aspect = bw / bh;
        let (base_w, base_h) = if box_aspect > img_aspect {
            (bh * img_aspect, bh)
        } else {
            (bw, bw / img_aspect)
        };
        let z = self.zoom_level.max(1.0);
        let disp_w = base_w * z;
        let disp_h = base_h * z;

        let (cx_px, cy_px) = if dragging_brush_slider {
            (bw * 0.5 + 16.0, bh * 0.5 + 16.0)
        } else {
            self.edit_cursor_local?
        };

        let radius_norm = (self.brush_size / 420.0).clamp(0.008, 0.28);
        let crop_scale = if cur.crop.is_full() {
            1.0
        } else {
            1.0 / crop.w.min(crop.h).max(0.05)
        };
        let outer_r = (radius_norm * crop_scale * disp_w.min(disp_h)).max(3.0);
        let inner_r = outer_r * (self.brush_hardness / 100.0).clamp(0.0, 0.98);
        Some((cx_px, cy_px, outer_r, inner_r))
    }

    pub(super) fn begin_interactive_crop_drag(&mut self, vx: f32, vy: f32) {
        let c = self.current_edits().crop.sanitized();
        let hit = 0.06;
        let kind = if (vx - c.x).abs() < hit && (vy - c.y).abs() < hit {
            CropDragKind::TopLeft
        } else if (vx - (c.x + c.w)).abs() < hit && (vy - c.y).abs() < hit {
            CropDragKind::TopRight
        } else if (vx - c.x).abs() < hit && (vy - (c.y + c.h)).abs() < hit {
            CropDragKind::BottomLeft
        } else if (vx - (c.x + c.w)).abs() < hit && (vy - (c.y + c.h)).abs() < hit {
            CropDragKind::BottomRight
        } else {
            CropDragKind::Move
        };
        self.drag_start_edits = Some(self.current_edits());
        self.crop_drag_kind = Some(kind);
        self.crop_drag_start = Some((vx, vy, c));
    }

    pub(super) fn update_interactive_crop_drag(&mut self, vx: f32, vy: f32, cx: &mut Context<Self>) {
        let (Some(kind), Some((sx, sy, orig))) = (self.crop_drag_kind, self.crop_drag_start) else {
            return;
        };
        let dx = vx - sx;
        let dy = vy - sy;
        let mut next = orig;
        match kind {
            CropDragKind::Move => {
                next.x = (orig.x + dx).clamp(0.0, 1.0 - orig.w);
                next.y = (orig.y + dy).clamp(0.0, 1.0 - orig.h);
            }
            CropDragKind::TopLeft => {
                let nx = (orig.x + dx).clamp(0.0, orig.x + orig.w - 0.08);
                let ny = (orig.y + dy).clamp(0.0, orig.y + orig.h - 0.08);
                next.w = (orig.x + orig.w) - nx;
                next.h = (orig.y + orig.h) - ny;
                next.x = nx;
                next.y = ny;
            }
            CropDragKind::TopRight => {
                let ny = (orig.y + dy).clamp(0.0, orig.y + orig.h - 0.08);
                next.w = (orig.w + dx).clamp(0.08, 1.0 - orig.x);
                next.h = (orig.y + orig.h) - ny;
                next.y = ny;
            }
            CropDragKind::BottomLeft => {
                let nx = (orig.x + dx).clamp(0.0, orig.x + orig.w - 0.08);
                next.w = (orig.x + orig.w) - nx;
                next.x = nx;
                next.h = (orig.h + dy).clamp(0.08, 1.0 - orig.y);
            }
            CropDragKind::BottomRight => {
                next.w = (orig.w + dx).clamp(0.08, 1.0 - orig.x);
                next.h = (orig.h + dy).clamp(0.08, 1.0 - orig.y);
            }
        }
        if let Some(path) = self.editing_path.clone() {
            self.edits.entry(path).or_default().crop = next.sanitized();
        }
        cx.notify();
    }

    /// Render only photos in the delivery queue that have non-destructive Develop edits
    /// directly into the configured output folder (default `<current_folder>/Edited/`),
    /// honoring `edit_versions_mode`, `default_version_id`, and `default_raw_decode_profile`.
    pub(super) fn export_edited_to_subfolder(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.flush_active_develop_drag(window, cx);
        if self.mode == ViewMode::Edit {
            self.persist_current_edits_to_xmp();
        }
        self.sync_export_preset_from_inputs();
        let Some(base_dir) = self.current_dir.clone() else {
            self.status_message = "Open a folder first to render edited photos".to_string();
            cx.notify();
            return;
        };
        let default_raw_profile = self.default_raw_decode_profile;
        let (queue, _, _, _) = self.deliver_queue_indices();
        let jobs: Vec<(usize, PathBuf, EditSettings, PhotoMetadata, TechnicalMeta)> = queue
            .into_iter()
            .filter_map(|idx| {
                let entry = self.photos.get(idx)?;
                let mut settings = self.edits.get(&entry.path)?.clone();
                if settings.is_identity() && settings.versions.is_empty() {
                    return None;
                }
                if settings.raw_decode_profile.is_none() {
                    settings.raw_decode_profile = Some(default_raw_profile);
                }
                let meta = self.metadata_map.get(&entry.path).cloned().unwrap_or_default();
                let tech = self.technical_map.get(&entry.path).cloned().unwrap_or_default();
                Some((entry.path.clone(), settings, meta, tech))
            })
            .enumerate()
            .map(|(seq, (p, s, m, t))| (seq + 1, p, s, m, t))
            .collect();

        if jobs.is_empty() {
            self.status_message =
                "No edited photos in the current delivery queue to render".to_string();
            cx.notify();
            return;
        }
        let preset = self.export_preset.clone();
        let out_dir = resolve_export_output_dir(&base_dir.join("placeholder.jpg"), &preset)
            .unwrap_or_else(|| base_dir.join("Edited"));
        if let Err(e) = std::fs::create_dir_all(&out_dir) {
            self.status_message = format!("Could not create export folder: {e}");
            cx.notify();
            return;
        }
        let total = jobs.len();
        let custom_vars = self.custom_vars.clone();
        let decoder = self.decoder.clone();
        self.activity_text = format!("Rendering {total} edited photo(s) → {}…", out_dir.display());
        self.status_message = format!("Rendering {total} edited photo(s) to {}…", out_dir.display());
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    use rayon::prelude::*;
                    let start = Instant::now();
                    let results: Vec<anyhow::Result<usize>> = jobs
                        .into_par_iter()
                        .map(|(seq, src_path, settings, meta, tech)| {
                            let files = export_photo_with_versions_mode(
                                decoder.as_ref(),
                                &src_path,
                                &out_dir,
                                &settings,
                                &meta,
                                &tech,
                                &custom_vars,
                                seq,
                                &preset,
                            )?;
                            Ok(files.len())
                        })
                        .collect();
                    let ok: usize = results.iter().filter_map(|r| r.as_ref().ok()).sum();
                    let err = results.iter().filter(|r| r.is_err()).count();
                    (out_dir, ok, err, start.elapsed().as_secs_f32() * 1000.0)
                })
                .await;

            let _ = this.update_in(cx, |app, window, cx| {
                app.activity_text = "Idle".to_string();
                let (dir, ok, err, ms) = res;
                app.status_message = if err == 0 {
                    format!("Rendered {ok} edited file(s) to {} ({ms:.0} ms)", dir.display())
                } else {
                    format!(
                        "Rendered {ok} edited file(s) to {} ({err} failed, {ms:.0} ms)",
                        dir.display()
                    )
                };
                app.log_activity(app.status_message.clone(), err > 0);
                app.notify_exported_output_dirs(&[dir], window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn export_selected_photo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.flush_active_develop_drag(window, cx);
        if self.mode == ViewMode::Edit {
            self.persist_current_edits_to_xmp();
        }
        self.sync_export_preset_from_inputs();
        let preset = self.export_preset.clone();
        let custom_vars = self.custom_vars.clone();
        let default_raw_profile = self.default_raw_decode_profile;

        // Gather target jobs (supports multi-select AND single-photo with AllVersions or automatic ExportLocationMode)
        let mut jobs: Vec<(usize, PathBuf, EditSettings, PhotoMetadata, TechnicalMeta)> =
            if self.selected_indices.len() > 1 {
                self.selected_indices_in_display_order()
                    .into_iter()
                    .enumerate()
                    .filter_map(|(seq, idx)| {
                        let entry = self.photos.get(idx)?;
                        let path = entry.path.clone();
                        let mut settings = self.edits.get(&path).cloned().unwrap_or_default();
                        if settings.raw_decode_profile.is_none() {
                            settings.raw_decode_profile = Some(default_raw_profile);
                        }
                        let meta = self.metadata_map.get(&path).cloned().unwrap_or_default();
                        let tech = self.technical_map.get(&path).cloned().unwrap_or_default();
                        Some((seq + 1, path, settings, meta, tech))
                    })
                    .collect()
            } else {
                let photo_path = if self.mode == ViewMode::Edit {
                    self.editing_path.clone()
                } else {
                    None
                }
                .or_else(|| {
                    self.primary_index
                        .and_then(|i| self.photos.get(i))
                        .map(|e| e.path.clone())
                });
                let Some(photo_path) = photo_path else {
                    return;
                };
                let mut settings = self.edits.get(&photo_path).cloned().unwrap_or_default();
                if settings.raw_decode_profile.is_none() {
                    settings.raw_decode_profile = Some(default_raw_profile);
                }
                let meta = self
                    .metadata_map
                    .get(&photo_path)
                    .cloned()
                    .unwrap_or_default();
                let tech = self
                    .technical_map
                    .get(&photo_path)
                    .cloned()
                    .unwrap_or_default();
                vec![(1, photo_path, settings, meta, tech)]
            };

        if jobs.is_empty() {
            return;
        }

        let fmt_label = preset.format.label();
        let auto_out_dir = resolve_export_output_dir(&jobs[0].1, &preset);
        let single_has_multi_versions = jobs.len() == 1
            && preset.edit_versions_mode == ExportEditVersionsMode::AllVersions
            && !jobs[0].2.versions.is_empty();

        // Automatic output directory mode (Beside Originals, Format Subfolder, Custom Subfolder, Specific Folder)
        if let Some(first_auto_dir) = auto_out_dir {
            let total = jobs.len();
            let decoder = self.decoder.clone();
            self.activity_text = format!("Exporting {total} {fmt_label} → {}…", first_auto_dir.display());
            self.status_message = format!("Exporting {total} photo(s) to {}…", first_auto_dir.display());
            cx.notify();

            cx.spawn_in(window, async move |this, cx| {
                let res = cx
                    .background_executor()
                    .spawn(async move {
                        use rayon::prelude::*;
                        let start = Instant::now();
                        let results: Vec<anyhow::Result<(PathBuf, usize)>> = jobs
                            .into_par_iter()
                            .map(|(seq, src_path, settings, meta, tech)| {
                                let out_dir = resolve_export_output_dir(&src_path, &preset)
                                    .unwrap_or_else(|| first_auto_dir.clone());
                                let files = export_photo_with_versions_mode(
                                    decoder.as_ref(),
                                    &src_path,
                                    &out_dir,
                                    &settings,
                                    &meta,
                                    &tech,
                                    &custom_vars,
                                    seq,
                                    &preset,
                                )?;
                                Ok((out_dir, files.len()))
                            })
                            .collect();
                        let mut dirs_out = Vec::new();
                        let mut ok = 0usize;
                        let mut err = 0usize;
                        for r in results {
                            match r {
                                Ok((d, n)) => {
                                    ok += n;
                                    if !dirs_out.contains(&d) {
                                        dirs_out.push(d);
                                    }
                                }
                                Err(_) => err += 1,
                            }
                        }
                        (dirs_out, ok, err, start.elapsed().as_secs_f32() * 1000.0)
                    })
                    .await;

                let _ = this.update_in(cx, |app, window, cx| {
                    app.activity_text = "Idle".to_string();
                    let (dirs_out, ok, err, ms) = res;
                    let target_disp = dirs_out
                        .first()
                        .map(|d| d.display().to_string())
                        .unwrap_or_default();
                    app.status_message = if err == 0 {
                        format!(
                            "Exported {ok} {fmt_label} file(s) ({}) to {target_disp} ({ms:.0} ms)",
                            app.export_preset.metadata_policy.label()
                        )
                    } else {
                        format!(
                            "Exported {ok} file(s), {err} failed in {target_disp} ({ms:.0} ms)"
                        )
                    };
                    app.log_activity(app.status_message.clone(), err > 0);
                    app.notify_exported_output_dirs(&dirs_out, window, cx);
                    cx.notify();
                });
            })
            .detach();
            return;
        }

        // Folder picker when exporting multiple photos OR single photo with AllVersions & named versions
        if jobs.len() > 1 || single_has_multi_versions {
            let total = jobs.len();
            let prompt_title = if single_has_multi_versions {
                format!(
                    "Choose Export Folder for Main + {} Named Version(s)",
                    jobs[0].2.versions.len()
                )
            } else {
                format!("Choose Export Folder for {total} {fmt_label} Photos")
            };
            let receiver = cx.prompt_for_paths(PathPromptOptions {
                files: false,
                directories: true,
                multiple: false,
                prompt: Some(prompt_title.into()),
            });
            let decoder = self.decoder.clone();

            cx.spawn_in(window, async move |this, cx| {
                let Ok(Ok(Some(paths))) = receiver.await else {
                    return;
                };
                let Some(out_dir) = paths.into_iter().next() else {
                    return;
                };
                let _ = this.update(cx, |app, cx| {
                    app.activity_text = format!("Exporting {total} {fmt_label}...");
                    app.status_message =
                        format!("Exporting {total} photo(s) to {}...", out_dir.display());
                    cx.notify();
                });

                let res = cx
                    .background_executor()
                    .spawn(async move {
                        use rayon::prelude::*;
                        let start = Instant::now();
                        let results: Vec<anyhow::Result<usize>> = jobs
                            .into_par_iter()
                            .map(|(seq, src_path, settings, meta, tech)| {
                                let files = export_photo_with_versions_mode(
                                    decoder.as_ref(),
                                    &src_path,
                                    &out_dir,
                                    &settings,
                                    &meta,
                                    &tech,
                                    &custom_vars,
                                    seq,
                                    &preset,
                                )?;
                                Ok(files.len())
                            })
                            .collect();
                        let ok: usize = results.iter().filter_map(|r| r.as_ref().ok()).sum();
                        let err = results.iter().filter(|r| r.is_err()).count();
                        (out_dir, ok, err, start.elapsed().as_secs_f32() * 1000.0)
                    })
                    .await;

                let _ = this.update_in(cx, |app, window, cx| {
                    app.activity_text = "Idle".to_string();
                    let (dir, ok, err, ms) = res;
                    app.status_message = if err == 0 {
                        format!(
                            "Exported {ok} {fmt_label} file(s) ({}) to {} ({:.0} ms)",
                            app.export_preset.metadata_policy.label(),
                            dir.display(),
                            ms
                        )
                    } else {
                        format!(
                            "Exported {ok} file(s), {err} failed in {} ({:.0} ms)",
                            dir.display(),
                            ms
                        )
                    };
                    app.log_activity(app.status_message.clone(), err > 0);
                    app.notify_exported_output_dirs(&[dir], window, cx);
                    cx.notify();
                });
            })
            .detach();
            return;
        }

        // Single-photo Save-As prompt
        let (_, photo_path, raw_settings, export_meta, tech) = jobs.remove(0);
        let parent = photo_path
            .parent()
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let settings = raw_settings.resolve_export_settings();
        let suggested =
            resolve_export_filename(&preset, &photo_path, &export_meta, &tech, &custom_vars, 1);

        let receiver = cx.prompt_for_new_path(&parent, Some(&suggested));
        let decoder = self.decoder.clone();

        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(out_path))) = receiver.await else {
                return;
            };
            let _ = this.update(cx, |app, cx| {
                app.activity_text = format!("Exporting {fmt_label}...");
                app.status_message = format!("Exporting to {}...", out_path.display());
                cx.notify();
            });

            let res = cx
                .background_executor()
                .spawn(async move {
                    let start = Instant::now();
                    let (w, h) = export_single_photo(
                        decoder.as_ref(),
                        &photo_path,
                        &out_path,
                        &settings,
                        &export_meta,
                        &tech,
                        &custom_vars,
                        1,
                        &preset,
                    )?;
                    Ok::<(PathBuf, u32, u32, f32), anyhow::Error>((
                        out_path,
                        w,
                        h,
                        start.elapsed().as_secs_f32() * 1000.0,
                    ))
                })
                .await;

            let _ = this.update_in(cx, |app, window, cx| {
                app.activity_text = "Idle".to_string();
                match res {
                    Ok((p, w, h, ms)) => {
                        app.status_message = format!(
                            "Exported {w}×{h} {fmt_label} ({}) to {} ({:.0} ms)",
                            app.export_preset.metadata_policy.label(),
                            p.display(),
                            ms
                        );
                        if let Some(out_dir) = p.parent().map(PathBuf::from) {
                            app.notify_exported_output_dirs(&[out_dir], window, cx);
                        }
                    }
                    Err(err) => {
                        app.status_message = format!("Export failed: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    // -------------------------------------------------------------------------
    // Photo Ingest (Memory Card / Folder Import)
    // -------------------------------------------------------------------------

    pub(super) fn sync_ingest_from_inputs(&mut self) {
        self.ingest_config.subfolder_pattern = self.ingest_subfolder_buf.value.clone();
        self.ingest_config.rename_pattern = self.ingest_rename_buf.value.clone();
        self.ingest_config.start_sequence = self
            .ingest_start_seq_buf
            .value
            .trim()
            .parse::<usize>()
            .unwrap_or(1)
            .max(1);
    }

    pub(super) fn pick_ingest_source(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Select Source Folder or Memory Card".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await
                && let Some(dir) = paths.into_iter().next()
            {
                let _ = this.update_in(cx, |app, window, cx| {
                    app.set_ingest_source(dir, window, cx);
                });
            }
        })
        .detach();
    }

    pub(super) fn set_ingest_source(&mut self, dir: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.ingest_config.source_dir = dir.clone();
        let recursive = self.ingest_config.recursive;
        self.activity_text = format!("Scanning {}...", dir.display());
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let (found, sample_meta, capture_dates) = cx
                .background_executor()
                .spawn(async move {
                    let found = scan_ingest_sources(&dir, recursive);
                    let sample_meta = found.first().map(|p| (p.clone(), read_metadata(p)));
                    let mut capture_dates: Vec<chrono::NaiveDateTime> = Vec::new();
                    if !found.is_empty() {
                        let max_samples = 24usize;
                        let step = (found.len() / max_samples).max(1);
                        for p in found.iter().step_by(step).take(max_samples) {
                            let bundle = if sample_meta.as_ref().is_some_and(|(sp, _)| sp == p) {
                                sample_meta.as_ref().map(|(_, b)| b.clone())
                            } else {
                                Some(read_metadata(p))
                            };
                            if let Some(dt) = bundle
                                .as_ref()
                                .and_then(|b| parse_ingest_capture_datetime(b, p))
                            {
                                capture_dates.push(dt);
                            }
                        }
                    }
                    (found, sample_meta, capture_dates)
                })
                .await;
            let _ = this.update_in(cx, |app, _window, cx| {
                app.ingest_sources = found;
                app.ingest_sample_meta = sample_meta;
                app.ingest_capture_dates = capture_dates;
                app.activity_text = "Idle".to_string();
                app.status_message = format!(
                    "Found {} photo(s) ready to ingest from {}",
                    app.ingest_sources.len(),
                    app.ingest_config.source_dir.display()
                );
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn pick_ingest_dest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Select Ingest Destination Root".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await
                && let Some(dir) = paths.into_iter().next()
            {
                let _ = this.update_in(cx, |app, _window, cx| {
                    app.ingest_config.dest_root = dir;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(super) fn pick_ingest_backup_root(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Select Secondary Backup Root (Dual-Copy)".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await
                && let Some(dir) = paths.into_iter().next()
            {
                let _ = this.update_in(cx, |app, _window, cx| {
                    app.ingest_config.backup_root = Some(dir);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(super) fn execute_ingest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_ingesting {
            return;
        }
        self.sync_ingest_from_inputs();
        if self.ingest_sources.is_empty() {
            self.status_message = "Select a source folder with photos to ingest first".to_string();
            cx.notify();
            return;
        }
        crate::swift_transfer_prefs::remember_import_options(&self.ingest_config);
        let cfg = self.ingest_config.clone();
        let sources = self.ingest_sources.clone();
        let template = cfg
            .template_name
            .as_ref()
            .and_then(|name| self.templates.iter().find(|t| &t.name == name))
            .cloned();
        let selected_mission = self
            .ingest_mission_id
            .as_deref()
            .and_then(|id| self.mission_store.mission(id))
            .cloned();
        let mission_meta = selected_mission
            .as_ref()
            .map(|m| m.effective_metadata_for_ingest());
        let custom_vars = self.custom_vars.clone();

        self.is_ingesting = true;
        self.ingest_cancel.store(false, Ordering::Relaxed);
        let cancel = Arc::clone(&self.ingest_cancel);
        let scan_faces_after = cfg.scan_faces_after_import;
        let auto_draft_after = cfg.auto_draft_after_import;
        self.activity_text = format!("Ingesting {} photo(s)...", sources.len());
        self.status_message = self.activity_text.clone();
        self.log_activity(self.activity_text.clone(), false);
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    run_ingest_batch_with_mission(
                        &cfg,
                        &sources,
                        template.as_ref(),
                        mission_meta.as_ref(),
                        &custom_vars,
                        &cancel,
                    )
                })
                .await;
            let _ = this.update_in(cx, |app, window, cx| {
                app.is_ingesting = false;
                app.activity_text = "Idle".to_string();
                match res {
                    Ok(summary) => {
                        let dest_dir = summary.dest_dir.clone();
                        let mut imported_folders = summary.imported_folders.clone();
                        if imported_folders.is_empty() && dest_dir.is_dir() {
                            imported_folders.push(dest_dir.clone());
                        }
                        // Only attach/link Planned Mission context to folders that actually
                        // received at least one copied file, re-fetching the latest PlannedMission
                        // and preserving any pre-existing folder sidecars.
                        if let Some(ref mission_snapshot) = selected_mission
                            && !summary.copied_folders.is_empty()
                        {
                            let latest_mission = app
                                .mission_store
                                .mission(&mission_snapshot.id)
                                .cloned()
                                .unwrap_or_else(|| mission_snapshot.clone());
                            for folder in &summary.copied_folders {
                                let _ = app
                                    .mission_store
                                    .record_ingested_folder(&latest_mission.id, folder);
                            }
                            save_mission_store(&app.mission_store);
                            // SwiftUI saves the mission's match setup into each ingested folder.
                            if !latest_mission.match_team_ids.is_empty() {
                                for folder in &summary.copied_folders {
                                    app.seed_match_roster_from_mission(
                                        folder,
                                        &latest_mission.match_team_ids,
                                    );
                                }
                            }
                        }
                        app.status_message = if summary.cancelled {
                            format!(
                                "Ingest cancelled after {} photo(s) ({} skipped, {} failed)",
                                summary.ingested, summary.skipped, summary.failed
                            )
                        } else if imported_folders.len() > 1 {
                            format!(
                                "Ingested {} photo(s) ({} skipped, {} failed) into {} folders",
                                summary.ingested,
                                summary.skipped,
                                summary.failed,
                                imported_folders.len()
                            )
                        } else {
                            format!(
                                "Ingested {} photo(s) ({} skipped, {} failed) into {}",
                                summary.ingested,
                                summary.skipped,
                                summary.failed,
                                dest_dir.display()
                            )
                        };
                        app.log_activity_with_folders(
                            app.status_message.clone(),
                            summary.failed > 0,
                            imported_folders.clone(),
                        );
                        app.active_drawer = ActiveDrawer::None;
                        if !imported_folders.is_empty()
                            && (summary.ingested > 0 || summary.skipped > 0)
                        {
                            let ingested_paths = summary.ingested_paths.clone();
                            app.open_imported_folders_as_tabs(imported_folders, window, cx);
                            if !summary.cancelled && summary.ingested > 0 {
                                if auto_draft_after {
                                    // Chain Face Scan after Auto Draft finishes if both are enabled
                                    app.enqueue_auto_draft_paths(
                                        ingested_paths,
                                        scan_faces_after,
                                        window,
                                        cx,
                                    );
                                } else if scan_faces_after {
                                    app.scan_faces_in_folder(window, cx);
                                }
                            }
                        } else {
                            cx.notify();
                        }
                    }
                    Err(err) => {
                        app.status_message = format!("Ingest failed: {err}");
                        app.log_activity(app.status_message.clone(), true);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub(super) fn apply_ingest_mission(&mut self, mission_id: Option<String>, cx: &mut Context<Self>) {
        match mission_id {
            Some(id) => {
                if let Some(m) = self.mission_store.mission(&id).cloned() {
                    if self.ingest_pre_mission_subfolder.is_none() {
                        self.ingest_pre_mission_subfolder =
                            Some(self.ingest_subfolder_buf.value.clone());
                    }
                    self.ingest_mission_id = Some(id);
                    let slug = crate::rename::sanitize_filename_stem(&m.display_title());
                    if !slug.is_empty() {
                        let pat = format!("{{date:YYYY-MM-DD}}_{slug}");
                        self.ingest_subfolder_buf.set_value(&pat);
                        self.ingest_config.subfolder_pattern = pat;
                    }
                    self.status_message =
                        format!("Selected Planned Mission '{}' for ingest", m.display_title());
                }
            }
            None => {
                self.ingest_mission_id = None;
                if let Some(prev) = self.ingest_pre_mission_subfolder.take() {
                    self.ingest_subfolder_buf.set_value(&prev);
                    self.ingest_config.subfolder_pattern = prev;
                }
            }
        }
        cx.notify();
    }

    pub(super) fn eject_location_volume(&mut self, path: PathBuf, label: String, window: &mut Window, cx: &mut Context<Self>) {
        self.status_message = format!("Ejecting {label}...");
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { eject_volume(&path) })
                .await;
            let _ = this.update_in(cx, |app, _window, cx| {
                match res {
                    Ok(msg) => {
                        app.status_message = msg;
                        app.log_activity(app.status_message.clone(), false);
                        app.locations = list_system_locations();
                    }
                    Err(err) => {
                        app.status_message = format!("{err}");
                        app.log_activity(app.status_message.clone(), true);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    // -------------------------------------------------------------------------
    // Upload / Delivery Queue (Local / NAS / FTP / FTPS / SFTP)
    // -------------------------------------------------------------------------

    pub(super) fn active_upload_destination(&self) -> UploadDestination {
        self.upload_destinations
            .get(self.upload_dest_index)
            .cloned()
            .unwrap_or_default()
    }

    pub(super) fn select_upload_destination(&mut self, idx: usize) {
        if let Some(d) = self.upload_destinations.get(idx).cloned() {
            self.upload_dest_index = idx;
            self.upload_dest_name_buf.set_value(d.name);
            self.upload_target_buf.set_value(d.target);
            self.upload_username_buf.set_value(d.username);
            self.upload_password_buf.set_value(d.password);
            self.upload_test_result = None;
        }
    }

    pub(super) fn sync_upload_from_inputs(&mut self) {
        if let Some(d) = self.upload_destinations.get_mut(self.upload_dest_index) {
            let name = self.upload_dest_name_buf.value.trim();
            if !name.is_empty() {
                d.name = name.to_string();
            }
            d.target = self.upload_target_buf.value.trim().to_string();
            d.username = self.upload_username_buf.value.trim().to_string();
            d.password = self.upload_password_buf.value.clone();
        }
    }

    pub(super) fn pick_watermark_image_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Select PNG Watermark Logo".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update_in(cx, |app, _window, cx| {
                    app.export_preset.watermark_image_path = Some(path.clone());
                    app.export_preset.watermark_enabled = true;
                    app.status_message = format!(
                        "Selected watermark logo: {}",
                        path.file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or("logo.png")
                    );
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(super) fn pick_upload_local_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Select Upload Destination Folder".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await
                && let Some(dir) = paths.into_iter().next()
            {
                let _ = this.update_in(cx, |app, _window, cx| {
                    app.upload_target_buf
                        .set_value(dir.to_string_lossy().to_string());
                    app.sync_upload_from_inputs();
                    save_upload_destinations(&app.upload_destinations);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(super) fn execute_upload_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_uploading {
            return;
        }
        self.sync_upload_from_inputs();
        self.sync_export_preset_from_inputs();
        save_upload_destinations(&self.upload_destinations);

        let dest = self.active_upload_destination();
        let indices: Vec<usize> = if !self.selected_indices.is_empty() {
            self.selected_indices.iter().copied().collect()
        } else if let Some(p) = self.primary_index {
            vec![p]
        } else {
            Vec::new()
        };
        if indices.is_empty() {
            self.status_message = "Select at least one photo to upload".to_string();
            cx.notify();
            return;
        }

        let jobs: Vec<(PathBuf, String, bool, EditSettings, PhotoMetadata, TechnicalMeta)> = indices
            .into_iter()
            .filter_map(|idx| self.photos.get(idx))
            .map(|entry| {
                let edits = self
                    .edits
                    .get(&entry.path)
                    .cloned()
                    .unwrap_or_default()
                    .resolve_export_settings();
                let meta = self
                    .metadata_map
                    .get(&entry.path)
                    .cloned()
                    .unwrap_or_default();
                let tech = self
                    .technical_map
                    .get(&entry.path)
                    .cloned()
                    .unwrap_or_default();
                (
                    entry.path.clone(),
                    entry.file_name.clone(),
                    entry.is_raw,
                    edits,
                    meta,
                    tech,
                )
            })
            .collect();

        let total = jobs.len();
        let decoder = self.decoder.clone();
        let export_preset = self.export_preset.clone();
        let custom_vars = self.custom_vars.clone();
        let process_vars = self.process_variables_before_upload;
        let current_dir = self.current_dir.clone();

        self.is_uploading = true;
        self.upload_cancel.store(false, Ordering::Relaxed);
        let cancel = Arc::clone(&self.upload_cancel);
        self.activity_text = format!("Uploading {total} photo(s) to {}...", dest.name);
        self.status_message = self.activity_text.clone();
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    let staging_dir = std::env::temp_dir().join(format!(
                        "apa_upload_stage_{}",
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_nanos())
                            .unwrap_or(0)
                    ));
                    let mut created_staging = false;

                    let mut uploaded_records: Vec<(String, String)> = Vec::new();
                    let mut failed = 0usize;
                    let mut cancelled = false;
                    let mut first_err: Option<String> = None;

                    for (idx, (src_path, orig_name, is_raw, edits, mut meta, tech)) in
                        jobs.into_iter().enumerate()
                    {
                        if cancel.load(Ordering::Relaxed) {
                            cancelled = true;
                            break;
                        }
                        if process_vars {
                            crate::templates::resolve_metadata_in_place(
                                &mut meta,
                                &src_path,
                                &tech,
                                &custom_vars,
                                idx + 1,
                            );
                        }
                        let decision =
                            evaluate_upload_render_decision(is_raw, &edits, dest.render_mode);
                        let file_to_send = if decision.should_render {
                            if !created_staging {
                                let _ = std::fs::create_dir_all(&staging_dir);
                                created_staging = true;
                            }
                            let out_name = resolve_export_filename(
                                &export_preset,
                                &src_path,
                                &meta,
                                &tech,
                                &custom_vars,
                                idx + 1,
                            );
                            let staged = staging_dir.join(&out_name);
                            match export_single_photo(
                                &*decoder,
                                &src_path,
                                &staged,
                                &edits,
                                &meta,
                                &tech,
                                &custom_vars,
                                idx + 1,
                                &export_preset,
                            ) {
                                Ok(_) => staged,
                                Err(e) => {
                                    failed += 1;
                                    if first_err.is_none() {
                                        first_err = Some(format!("{orig_name}: {e}"));
                                    }
                                    continue;
                                }
                            }
                        } else {
                            src_path.clone()
                        };

                        let sent_name = file_to_send
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or(&orig_name)
                            .to_string();

                        match upload_file_to_destination_cancellable(&file_to_send, &dest, &cancel)
                        {
                            Ok(_) => uploaded_records.push((orig_name, sent_name)),
                            Err(e) => {
                                if cancel.load(Ordering::Relaxed) {
                                    cancelled = true;
                                    break;
                                }
                                failed += 1;
                                if first_err.is_none() {
                                    first_err = Some(format!("{orig_name}: {e}"));
                                }
                                // Stop batch cleanly on remote transfer failure instead of silently
                                // continuing with a broken connection/auth session.
                                if dest.protocol != UploadProtocol::LocalFolder {
                                    break;
                                }
                            }
                        }
                    }

                    if created_staging {
                        let _ = std::fs::remove_dir_all(&staging_dir);
                    }

                    (dest.name, uploaded_records, failed, cancelled, first_err)
                })
                .await;

            let _ = this.update_in(cx, |app, _window, cx| {
                let (dest_name, uploaded_records, failed, cancelled, first_err) = outcome;
                app.is_uploading = false;
                app.activity_text = "Idle".to_string();
                let ok_count = uploaded_records.len();
                let same_folder = current_dir.is_some() && app.current_dir == current_dir;
                if same_folder {
                    for (orig_name, sent_name) in uploaded_records {
                        app.uploaded_tracker
                            .mark_uploaded(&orig_name, &dest_name, &sent_name);
                    }
                    if let Some(ref dir) = current_dir {
                        let _ = app.uploaded_tracker.save(dir);
                    }
                } else if let Some(ref dir) = current_dir
                    && !uploaded_records.is_empty()
                {
                    // Folder changed while upload was running — update the original folder's tracker
                    // on disk without polluting the newly opened folder's in-memory tracker.
                    let mut orig_tracker = UploadedTracker::load(dir);
                    for (orig_name, sent_name) in uploaded_records {
                        orig_tracker.mark_uploaded(&orig_name, &dest_name, &sent_name);
                    }
                    let _ = orig_tracker.save(dir);
                }
                if cancelled {
                    app.status_message =
                        format!("Upload cancelled after {ok_count} photo(s) to '{dest_name}'");
                    app.log_activity(app.status_message.clone(), false);
                } else if failed == 0 {
                    app.status_message =
                        format!("Uploaded {ok_count} photo(s) to '{dest_name}'");
                    app.log_activity(app.status_message.clone(), false);
                } else {
                    app.status_message = format!(
                        "Uploaded {ok_count}, {failed} failed ({})",
                        first_err.unwrap_or_else(|| "error".to_string())
                    );
                    app.log_activity(app.status_message.clone(), true);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn test_active_upload_connection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_testing_upload {
            return;
        }
        self.sync_upload_from_inputs();
        save_upload_destinations(&self.upload_destinations);
        let dest = self.active_upload_destination();
        self.is_testing_upload = true;
        self.upload_test_result = None;
        self.status_message = format!("Testing connection to '{}'...", dest.name);
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { test_upload_destination(&dest) })
                .await;
            let _ = this.update_in(cx, |app, _window, cx| {
                app.is_testing_upload = false;
                match res {
                    Ok(msg) => {
                        app.status_message = msg.clone();
                        app.upload_test_result = Some((true, msg));
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        app.status_message = msg.clone();
                        app.upload_test_result = Some((false, msg));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    // -------------------------------------------------------------------------
    // Persistent Folder Trash Manager, Metadata CSV / Contact Sheet & Batch Metadata Tools
    // -------------------------------------------------------------------------

    pub(super) fn refresh_folder_trash(&mut self) {
        self.folder_trash_items = self
            .current_dir
            .as_deref()
            .map(list_folder_trash)
            .unwrap_or_default();
        self.confirm_empty_trash = false;
    }

    pub(super) fn restore_folder_trash_item(
        &mut self,
        idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dir) = self.current_dir.clone() else {
            return;
        };
        let Some(item) = self.folder_trash_items.get(idx).cloned() else {
            return;
        };
        match restore_disk_trashed_item(&dir, &item) {
            Ok(_) => {
                self.status_message = format!("Restored '{}' from folder trash", item.original_name);
                self.load_directory(dir, window, cx);
            }
            Err(err) => {
                self.status_message = format!("Restore failed: {err}");
                cx.notify();
            }
        }
    }

    pub(super) fn restore_all_folder_trash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dir) = self.current_dir.clone() else {
            return;
        };
        let items = self.folder_trash_items.clone();
        if items.is_empty() {
            return;
        }
        let mut ok = 0usize;
        let mut failed = 0usize;
        for item in &items {
            if restore_disk_trashed_item(&dir, item).is_ok() {
                ok += 1;
            } else {
                failed += 1;
            }
        }
        self.load_directory(dir, window, cx);
        self.status_message = if failed == 0 {
            format!("Restored all {ok} photo(s) from folder trash")
        } else {
            format!("Restored {ok} photo(s), {failed} skipped (name conflict)")
        };
        cx.notify();
    }

    pub(super) fn delete_folder_trash_item(&mut self, idx: usize, cx: &mut Context<Self>) {
        let Some(dir) = self.current_dir.clone() else {
            return;
        };
        let Some(item) = self.folder_trash_items.get(idx).cloned() else {
            return;
        };
        match delete_disk_trashed_item_permanently(&dir, &item) {
            Ok(()) => {
                self.refresh_folder_trash();
                self.status_message = format!("Permanently deleted '{}'", item.original_name);
            }
            Err(err) => {
                self.status_message = format!("Delete failed: {err}");
            }
        }
        cx.notify();
    }

    pub(super) fn empty_current_folder_trash(&mut self, cx: &mut Context<Self>) {
        let Some(dir) = self.current_dir.clone() else {
            return;
        };
        match empty_folder_trash(&dir) {
            Ok(n) => {
                self.browser_undo_stack
                    .retain(|a| !matches!(a, BrowserUndoAction::Trash(_)));
                self.refresh_folder_trash();
                self.status_message = format!("Permanently emptied {n} photo(s) from .apa_trash");
            }
            Err(err) => {
                self.status_message = format!("Empty trash failed: {err}");
            }
        }
        cx.notify();
    }

    pub(super) fn collect_report_items(&self) -> Vec<ReportPhotoItem> {
        let indices: Vec<usize> = if self.selected_indices.len() > 1 {
            self.selected_indices_in_display_order()
        } else {
            self.visible_indices()
        };
        indices
            .into_iter()
            .filter_map(|idx| self.photos.get(idx))
            .map(|entry| ReportPhotoItem {
                path: entry.path.clone(),
                file_name: entry.file_name.clone(),
                metadata: self
                    .metadata_map
                    .get(&entry.path)
                    .cloned()
                    .unwrap_or_default(),
                technical: self
                    .technical_map
                    .get(&entry.path)
                    .cloned()
                    .unwrap_or_default(),
                edits: self.edits.get(&entry.path).cloned().unwrap_or_default(),
                uploaded_to: self
                    .uploaded_tracker
                    .last_destination(&entry.file_name)
                    .map(str::to_string),
            })
            .collect()
    }

    pub(super) fn export_selection_csv(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let items = self.collect_report_items();
        if items.is_empty() {
            self.status_message = "No photos available to export CSV report".to_string();
            cx.notify();
            return;
        }
        let parent = self
            .current_dir
            .clone()
            .unwrap_or_else(|| PathBuf::from("."));
        let folder_slug = parent
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("photos");
        let suggested = format!("{folder_slug}_metadata.csv");
        let receiver = cx.prompt_for_new_path(&parent, Some(&suggested));

        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(out_path))) = receiver.await else {
                return;
            };
            let res = cx
                .background_executor()
                .spawn(async move { export_metadata_csv(&out_path, &items).map(|n| (n, out_path)) })
                .await;
            let _ = this.update_in(cx, |app, _window, cx| {
                match res {
                    Ok((n, p)) => {
                        app.status_message =
                            format!("Exported {n} photo metadata rows to {}", p.display());
                    }
                    Err(err) => {
                        app.status_message = format!("CSV export failed: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn export_selection_contact_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let items = self.collect_report_items();
        if items.is_empty() {
            self.status_message = "No photos available for Contact Sheet".to_string();
            cx.notify();
            return;
        }
        let parent = self
            .current_dir
            .clone()
            .unwrap_or_else(|| PathBuf::from("."));
        let title = parent
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Contact Sheet")
            .to_string();
        let suggested = format!("{title}_contact_sheet.html");
        let receiver = cx.prompt_for_new_path(&parent, Some(&suggested));
        let decoder = self.decoder.clone();

        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(out_path))) = receiver.await else {
                return;
            };
            let _ = this.update(cx, |app, cx| {
                app.activity_text = format!("Building Contact Sheet ({} photos)...", items.len());
                app.status_message = app.activity_text.clone();
                cx.notify();
            });
            let res = cx
                .background_executor()
                .spawn(async move {
                    export_html_contact_sheet(&*decoder, &out_path, &title, &items)
                        .map(|n| (n, out_path))
                })
                .await;
            let _ = this.update_in(cx, |app, _window, cx| {
                app.activity_text = "Idle".to_string();
                match res {
                    Ok((n, p)) => {
                        app.status_message =
                            format!("Exported HTML Contact Sheet ({n} photos) to {}", p.display());
                    }
                    Err(err) => {
                        app.status_message = format!("Contact Sheet export failed: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn metadata_tools_target_indices(&self) -> Vec<usize> {
        if self.meta_find_all_visible {
            self.visible_indices()
        } else if !self.selected_indices.is_empty() {
            self.selected_indices_in_display_order()
        } else if let Some(p) = self.primary_index {
            vec![p]
        } else {
            self.visible_indices()
        }
    }

    pub(super) fn build_find_replace_options(&self) -> FindReplaceOptions {
        FindReplaceOptions {
            find: self.meta_find_buf.value.clone(),
            replace: self.meta_replace_buf.value.clone(),
            case_sensitive: self.meta_find_case_sensitive,
            whole_word: self.meta_find_whole_word,
            use_regex: self.meta_find_use_regex,
            fields: self.meta_find_fields,
        }
    }

    pub(super) fn current_date_shift_offset(&self) -> DateTimeOffset {
        DateTimeOffset {
            days: self.shift_days_buf.value.trim().parse::<i64>().unwrap_or(0),
            hours: self.shift_hours_buf.value.trim().parse::<i64>().unwrap_or(0),
            minutes: self
                .shift_minutes_buf
                .value
                .trim()
                .parse::<i64>()
                .unwrap_or(0),
            seconds: self
                .shift_seconds_buf
                .value
                .trim()
                .parse::<i64>()
                .unwrap_or(0),
        }
    }

    pub(super) fn execute_batch_find_replace(&mut self, cx: &mut Context<Self>) {
        let opts = self.build_find_replace_options();
        if opts.find.is_empty() {
            self.status_message = "Enter text to find first".to_string();
            cx.notify();
            return;
        }
        if !opts.fields.any_selected() {
            self.status_message = "Select at least one metadata field to search".to_string();
            cx.notify();
            return;
        }
        let pat = match CompiledFindPattern::compile(&opts) {
            Ok(p) => p,
            Err(err) => {
                self.status_message = err.to_string();
                cx.notify();
                return;
            }
        };

        let raw_targets = self.metadata_tools_target_indices();
        let targets = self.expand_with_paired_siblings(&raw_targets);
        let mut photos_updated = 0usize;
        let mut total_hits = 0usize;

        for idx in targets {
            let Some(entry) = self.photos.get(idx) else {
                continue;
            };
            let path = entry.path.clone();
            let mut meta = self.metadata_map.get(&path).cloned().unwrap_or_default();
            let hits = apply_find_replace_with_pattern(&mut meta, &pat, opts.fields);
            if hits > 0 {
                total_hits += hits;
                photos_updated += 1;
                self.metadata_map.insert(path.clone(), meta.clone());
                let edits_opt = self.edits.get(&path).cloned();
                self.enqueue_metadata_write(path, meta, edits_opt);
            }
        }

        if photos_updated > 0 {
            self.sync_form_from_selection();
            self.status_message = format!(
                "Replaced {total_hits} occurrence(s) across {photos_updated} photo(s)"
            );
        } else {
            self.status_message = format!("No matches found for '{}'", opts.find);
        }
        cx.notify();
    }

    pub(super) fn execute_batch_date_shift(&mut self, cx: &mut Context<Self>) {
        let offset = self.current_date_shift_offset();
        if offset.is_zero() {
            self.status_message = "Enter a non-zero time offset (days, hours, min, or sec)".to_string();
            cx.notify();
            return;
        }
        let raw_targets = self.metadata_tools_target_indices();
        let targets = self.expand_with_paired_siblings(&raw_targets);
        let mut updated = 0usize;

        for idx in targets {
            let Some(entry) = self.photos.get(idx) else {
                continue;
            };
            let path = entry.path.clone();
            let mut meta = self.metadata_map.get(&path).cloned().unwrap_or_default();
            let tech = self.technical_map.get(&path).cloned().unwrap_or_default();
            if apply_date_shift_to_metadata(&mut meta, &tech, offset).is_some() {
                updated += 1;
                self.metadata_map.insert(path.clone(), meta.clone());
                let edits_opt = self.edits.get(&path).cloned();
                self.enqueue_metadata_write(path, meta, edits_opt);
            }
        }

        if updated > 0 {
            self.sync_form_from_selection();
            self.status_message = format!(
                "Shifted Date Created by {} across {updated} photo(s)",
                offset.summary()
            );
        } else {
            self.status_message =
                "No photos had a parseable Date Created / EXIF Captured timestamp".to_string();
        }
        cx.notify();
    }
}

fn parse_ingest_capture_datetime(
    bundle: &MetadataBundle,
    path: &Path,
) -> Option<chrono::NaiveDateTime> {
    let candidates = [
        bundle.metadata.date_created.as_deref(),
        bundle.technical.captured.as_deref(),
    ];
    for raw in candidates.into_iter().flatten() {
        let s = raw.trim();
        if s.is_empty() {
            continue;
        }
        for fmt in [
            "%Y-%m-%d %H:%M:%S",
            "%Y:%m:%d %H:%M:%S",
            "%Y-%m-%dT%H:%M:%S",
            "%Y-%m-%d %H:%M",
            "%Y:%m:%d %H:%M",
        ] {
            if let Ok(dt) = chrono::NaiveDateTime::parse_from_str(s, fmt) {
                return Some(dt);
            }
        }
        if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(s) {
            return Some(dt.naive_local());
        }
        if s.len() >= 19 && s.is_char_boundary(19) {
            let prefix = &s[..19];
            for fmt in ["%Y-%m-%dT%H:%M:%S", "%Y-%m-%d %H:%M:%S", "%Y:%m:%d %H:%M:%S"] {
                if let Ok(dt) = chrono::NaiveDateTime::parse_from_str(prefix, fmt) {
                    return Some(dt);
                }
            }
        }
        if s.len() >= 10 && s.is_char_boundary(10) {
            let date_part = &s[..10];
            for fmt in ["%Y-%m-%d", "%Y:%m:%d"] {
                if let Ok(d) = chrono::NaiveDate::parse_from_str(date_part, fmt) {
                    return d.and_hms_opt(12, 0, 0);
                }
            }
        }
    }
    let mtime = std::fs::metadata(path).ok()?.modified().ok()?;
    let dt: chrono::DateTime<chrono::Local> = mtime.into();
    Some(dt.naive_local())
}

/// The profile's shortcut for template slot `slot` (1–9), e.g. "⌃3".
fn template_slot_label(cx: &gpui::App, slot: u8) -> Option<String> {
    let command = *crate::keyboard::Command::TEMPLATES.get(usize::from(slot).checked_sub(1)?)?;
    cx.global::<crate::keyboard::Keymap>().label_for(command)
}
