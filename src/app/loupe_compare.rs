use super::*;

impl PhotoApp {

    pub(super) fn exit_loupe_fullscreen_if_needed(&mut self, window: &mut Window) {
        if self.loupe_entered_simple_fullscreen {
            self.loupe_entered_simple_fullscreen = false;
            if window.is_simple_fullscreen() {
                window.toggle_simple_fullscreen();
            }
        }
    }

    pub(super) fn exit_loupe_to_browser(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.exit_loupe_fullscreen_if_needed(window);
        // PR #161: Reconcile selection so the last viewed photo stays selected and active,
        // and scroll the active photo cleanly into view when returning to Browser.
        if let Some(idx) = self.primary_index
            && idx < self.photos.len()
        {
            self.selected_indices.clear();
            self.selected_indices.insert(idx);
        }
        self.set_main_view_mode(ViewMode::Browser);
        self.reset_zoom_pan();
        self.scroll_selected_into_view();
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    pub(super) fn open_in_loupe(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.photos.len() {
            return;
        }
        if self.mode == ViewMode::Edit {
            self.persist_current_edits_to_xmp();
        }
        self.close_detached_scopes_if_leaving(ViewMode::Loupe, cx);
        // Opened on a multi-selection, the loupe keeps it and steps through it (SwiftUI).
        let keeps_selection = self.selected_indices.len() > 1 && self.selected_indices.contains(&index);
        if !keeps_selection {
            self.selected_indices.clear();
            self.selected_indices.insert(index);
        }
        self.primary_index = Some(index);
        self.set_main_view_mode(ViewMode::Loupe);
        if !window.is_fullscreen() && !window.is_simple_fullscreen() {
            window.toggle_simple_fullscreen();
            self.loupe_entered_simple_fullscreen = true;
        }
        self.focus_handle.focus(window, cx);
        self.show_before = false;
        self.active_input = None;
        self.context_menu = None;
        self.reset_zoom_pan();
        self.sync_form_from_selection();
        self.refresh_scope_from_selection(window);
        self.ensure_loupe_and_neighbors_loaded(index, window, cx);
        if keeps_selection {
            self.status_message = tr!("Stepping through %lld selected photos — ratings and labels apply to the photo on screen", self.selected_indices.len());
        }
        cx.notify();
    }

    pub(super) fn open_in_caption(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.photos.len() {
            return;
        }
        self.exit_loupe_fullscreen_if_needed(window);
        if self.mode == ViewMode::Edit {
            self.persist_current_edits_to_xmp();
        }
        self.close_detached_scopes_if_leaving(ViewMode::Caption, cx);
        self.selected_indices.clear();
        self.selected_indices.insert(index);
        self.primary_index = Some(index);
        self.set_main_view_mode(ViewMode::Caption);
        self.show_before = false;
        self.context_menu = None;
        self.reset_zoom_pan();
        self.sync_form_from_selection();
        self.refresh_scope_from_selection(window);
        self.ensure_loupe_and_neighbors_loaded(index, window, cx);
        self.active_input = Some(InputFieldId::Description);
        self.variable_target_field = InputFieldId::Description;
        self.status_message = super::commands::caption_workspace_hint(cx);
        cx.notify();
    }

    pub(super) fn save_and_next(&mut self, expand_vars: bool, window: &mut Window, cx: &mut Context<Self>) {
        let prev_focus = self.active_input;
        self.apply_form_to_selection(expand_vars, cx);
        self.select_relative(1, false, window, cx);
        if self.mode == ViewMode::Caption {
            self.active_input = prev_focus.or(Some(InputFieldId::Description));
        }
        cx.notify();
    }

    pub(super) fn copy_previous_photo_metadata(&mut self, cx: &mut Context<Self>) {
        let visible = self.visible_indices();
        let Some(primary) = self.primary_index else {
            return;
        };
        let Some(pos) = visible.iter().position(|&v| v == primary) else {
            return;
        };
        if pos == 0 {
            self.status_message = tr!("Already on the first photo — no previous photo to copy.").to_string();
            cx.notify();
            return;
        }
        let prev_idx = visible[pos - 1];
        let Some(prev_entry) = self.photos.get(prev_idx) else {
            return;
        };
        let prev_meta = self
            .metadata_map
            .get(&prev_entry.path)
            .cloned()
            .unwrap_or_default();
        if self.review_copy_prev_fill_only {
            let mut merged = self.form.to_snapshot_metadata();
            if merged.headline.trim().is_empty() {
                merged.headline = prev_meta.headline.clone();
            }
            if merged.description.trim().is_empty() {
                merged.description = prev_meta.description.clone();
            }
            if merged.creators.iter().all(|c| c.trim().is_empty()) {
                merged.creators = prev_meta.creators.clone();
            }
            if merged.credit.trim().is_empty() {
                merged.credit = prev_meta.credit.clone();
            }
            if merged.copyright.trim().is_empty() {
                merged.copyright = prev_meta.copyright.clone();
            }
            if merged.event.trim().is_empty() {
                merged.event = prev_meta.event.clone();
            }
            if merged.job_id.trim().is_empty() {
                merged.job_id = prev_meta.job_id.clone();
            }
            if merged.instructions.trim().is_empty() {
                merged.instructions = prev_meta.instructions.clone();
            }
            if merged.location_created.city.trim().is_empty() {
                merged.location_created.city = prev_meta.location_created.city.clone();
            }
            if merged.location_created.country.trim().is_empty() {
                merged.location_created.country = prev_meta.location_created.country.clone();
            }
            if merged.location_created.country_code.trim().is_empty() {
                merged.location_created.country_code =
                    prev_meta.location_created.country_code.clone();
            }
            if merged.location_created.sublocation.trim().is_empty() {
                merged.location_created.sublocation =
                    prev_meta.location_created.sublocation.clone();
            }
            if merged.keywords.is_empty() {
                merged.keywords = prev_meta.keywords.clone();
            }
            if merged.person_shown.is_empty() {
                merged.person_shown = prev_meta.person_shown.clone();
            }
            self.form.load_from(&merged);
            self.form.dirty = true;
            self.status_message = tr!("Filled empty fields from %@ — press ⌘S or ⌘↵ to save", prev_entry.file_name);
        } else {
            self.form.load_from(&prev_meta);
            self.form.dirty = true;
            self.status_message = tr!("Replaced metadata from %@ — press ⌘S or ⌘↵ to save", prev_entry.file_name);
        }
        cx.notify();
    }

    #[allow(dead_code)]
    pub(super) fn missing_required_fields_for(meta: &PhotoMetadata) -> Vec<&'static str> {
        crate::templates::evaluate_configured_required_fields(
            meta,
            &BTreeMap::new(),
            0,
            0,
        )
    }

    /// Evaluate missing/short required metadata fields honoring user Settings
    /// (`metadata_field_requirements`, `headline_min_len`, `description_min_len`).
    pub(super) fn missing_required_fields_for_configured(
        &self,
        meta: &PhotoMetadata,
    ) -> Vec<&'static str> {
        crate::templates::evaluate_configured_required_fields(
            meta,
            &self.metadata_field_requirements,
            self.headline_min_len,
            self.description_min_len,
        )
    }

    pub(crate) fn resolve_preview_for_primary(&self, input: &str) -> String {
        if !input.contains('{') {
            return input.to_string();
        }
        let Some(idx) = self.primary_index else {
            return input.to_string();
        };
        let Some(entry) = self.photos.get(idx) else {
            return input.to_string();
        };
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
        let ctx = VariableContext {
            photo_path: &entry.path,
            metadata: &meta,
            technical: &tech,
            custom_vars: &self.custom_vars,
            sequence_index: idx + 1,
        };
        let person_titles = self.person_titles_map();
        let vm = crate::templates::load_voice_memo_transcript_for_photo(&entry.path)
            .ok()
            .map(|c| c.reviewed_text);
        let opts = crate::templates::VariableResolutionOptions {
            voice_memo_transcript: vm.as_deref(),
            replace_missing_voice_memo_with_empty: false,
            person_titles: Some(&person_titles),
            list_separators: Some(&self.variable_list_separators),
            user_initials: (!self.user_initials.trim().is_empty())
                .then_some(self.user_initials.trim()),
        };
        crate::templates::resolve_variables_with_options(input, &ctx, &opts)
    }

    pub(super) fn first_missing_input_for(meta: &PhotoMetadata) -> Option<(InputFieldId, &'static str)> {
        if meta.headline.trim().is_empty() {
            return Some((InputFieldId::Headline, tr!("Headline")));
        }
        if meta.description.trim().is_empty() {
            return Some((InputFieldId::Description, tr!("Description")));
        }
        if meta.creators.iter().all(|c| c.trim().is_empty()) {
            return Some((InputFieldId::Creator, tr!("Creator")));
        }
        if meta.copyright.trim().is_empty() {
            return Some((InputFieldId::Copyright, tr!("Copyright")));
        }
        None
    }

    pub(super) fn jump_to_next_metadata_issue(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Smart field-first navigation in Review: if the current photo has a missing field
        // we are not already focused on, focus it first before advancing to the next photo.
        if self.mode == ViewMode::Caption {
            let live_meta = self.form.to_snapshot_metadata();
            if let Some((field_id, field_name)) = Self::first_missing_input_for(&live_meta)
                && self.active_input != Some(field_id)
            {
                self.active_input = Some(field_id);
                if field_id.supports_variables() {
                    self.variable_target_field = field_id;
                }
                self.status_message = tr!("Focused missing field: %@", field_name);
                cx.notify();
                return;
            }
        }
        let visible = self.visible_indices();
        if visible.is_empty() {
            return;
        }
        let cur_pos = self
            .primary_index
            .and_then(|p| visible.iter().position(|&v| v == p))
            .unwrap_or(0);
        let n = visible.len();
        for offset in 1..=n {
            let cand_idx = visible[(cur_pos + offset) % n];
            let Some((path, fname)) = self
                .photos
                .get(cand_idx)
                .map(|e| (e.path.clone(), e.file_name.clone()))
            else {
                continue;
            };
            let meta = self.metadata_map.get(&path).cloned().unwrap_or_default();
            let issues = self.missing_required_fields_for_configured(&meta);
            if !issues.is_empty() {
                self.maybe_auto_save_dirty_form(cx);
                self.selected_indices.clear();
                self.selected_indices.insert(cand_idx);
                self.primary_index = Some(cand_idx);
                self.sync_form_from_selection();
                self.scroll_selected_into_view();
                if matches!(self.mode, ViewMode::Loupe | ViewMode::Caption) {
                    self.ensure_loupe_and_neighbors_loaded(cand_idx, window, cx);
                }
                if self.mode == ViewMode::Caption
                    && let Some((field_id, _)) = Self::first_missing_input_for(&meta)
                {
                    self.active_input = Some(field_id);
                    if field_id.supports_variables() {
                        self.variable_target_field = field_id;
                    }
                }
                self.refresh_scope_from_selection(window);
                self.status_message = tr!(
                    "%1$@: missing %2$@",
                    fname,
                    issues.iter().map(|f| crate::l10n::tr(f)).collect::<Vec<_>>().join(", ")
                );
                cx.notify();
                return;
            }
        }
        self.status_message = tr!("All visible photos pass required editorial metadata checks!").to_string();
        cx.notify();
    }

    /// Collect frequent keywords and persons already used in the current folder for 1-click autocomplete.
    pub(super) fn folder_autocomplete_lists(&self) -> (Vec<String>, Vec<String>) {
        let mut kw_counts: HashMap<&str, usize> = HashMap::new();
        let mut person_counts: HashMap<&str, usize> = HashMap::new();
        for meta in self.metadata_map.values() {
            for kw in &meta.keywords {
                if !kw.trim().is_empty() {
                    *kw_counts.entry(kw.as_str()).or_insert(0) += 1;
                }
            }
            for p in &meta.person_shown {
                if !p.trim().is_empty() {
                    *person_counts.entry(p.as_str()).or_insert(0) += 1;
                }
            }
        }
        for c in &self.face_db.clusters {
            if !c.ignored
                && let Some(name) = &c.name
                && !name.trim().is_empty()
            {
                *person_counts.entry(name.as_str()).or_insert(0) += 2;
            }
        }
        let mut kws: Vec<(&str, usize)> = kw_counts.into_iter().collect();
        kws.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
        let mut persons: Vec<(&str, usize)> = person_counts.into_iter().collect();
        persons.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
        (
            kws.into_iter().take(18).map(|(k, _)| k.to_string()).collect(),
            persons
                .into_iter()
                .take(14)
                .map(|(p, _)| p.to_string())
                .collect(),
        )
    }

    pub(super) fn open_in_compare(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let visible = self.visible_indices();
        if visible.is_empty() {
            self.status_message = tr!("No visible photos for Compare mode.").to_string();
            cx.notify();
            return;
        }
        self.exit_loupe_fullscreen_if_needed(window);
        if self.mode == ViewMode::Edit {
            self.persist_current_edits_to_xmp();
        }
        self.close_detached_scopes_if_leaving(ViewMode::Compare, cx);
        let selected_vec: Vec<usize> = visible
            .iter()
            .copied()
            .filter(|i| self.selected_indices.contains(i))
            .collect();

        // If only 1 visible photo exists, allow comparing its Edit Versions directly
        if visible.len() < 2 {
            self.primary_index = Some(visible[0]);
            self.selected_indices.clear();
            self.selected_indices.insert(visible[0]);
            self.open_compare_versions(window, cx);
            return;
        }

        let (sel_idx, cand_idx) = if selected_vec.len() >= 2 {
            (selected_vec[0], selected_vec[1])
        } else {
            let p = self.primary_index.unwrap_or(visible[0]);
            let pos = visible.iter().position(|&v| v == p).unwrap_or(0);
            let next_pos = if pos + 1 < visible.len() {
                pos + 1
            } else {
                pos.saturating_sub(1)
            };
            (visible[pos], visible[next_pos])
        };

        // Populate burst elimination list: either all selected frames (up to 12) or up to 6 adjacent frames
        self.compare_eliminated_stack.clear();
        if selected_vec.len() >= 3 {
            self.compare_burst_indices = selected_vec.iter().copied().take(12).collect();
            self.compare_sub_mode = CompareSubMode::MultiFrame;
        } else {
            let start_pos = visible.iter().position(|&v| v == sel_idx).unwrap_or(0);
            self.compare_burst_indices = visible
                .iter()
                .skip(start_pos)
                .take(6)
                .copied()
                .collect();
            self.compare_sub_mode = CompareSubMode::SelectCandidate;
        }

        self.compare_select_index = Some(sel_idx);
        self.compare_candidate_index = Some(cand_idx);
        self.selected_indices.clear();
        self.selected_indices.insert(cand_idx);
        self.primary_index = Some(cand_idx);
        self.set_main_view_mode(ViewMode::Compare);
        self.active_input = None;
        self.context_menu = None;
        self.reset_zoom_pan();
        self.sync_form_from_selection();
        // Bump generation FIRST in ensure_loupe_and_neighbors_loaded, then load other frames!
        self.ensure_loupe_and_neighbors_loaded(cand_idx, window, cx);
        self.ensure_preview_loaded(sel_idx, false, window, cx);
        if self.compare_sub_mode == CompareSubMode::MultiFrame {
            let burst_copy = self.compare_burst_indices.clone();
            for idx in burst_copy {
                self.ensure_preview_loaded(idx, false, window, cx);
            }
            self.status_message = tr!("Burst Elimination Compare (%lld frames): click a frame and press X / Eliminate to narrow to winner", self.compare_burst_indices.len());
        } else {
            self.status_message =
                tr!("Compare mode: ←/→ browse Candidate, Tab promotes Candidate to Select").to_string();
        }
        cx.notify();
    }

    pub(super) fn set_compare_sub_mode(
        &mut self,
        sub: CompareSubMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.compare_sub_mode = sub;
        self.reset_zoom_pan();
        match sub {
            CompareSubMode::SelectCandidate => {
                self.status_message =
                    tr!("2-Up Compare: ←/→ browse Candidate, Tab swaps Select ↔ Candidate").to_string();
                cx.notify();
            }
            CompareSubMode::MultiFrame => {
                let visible = self.visible_indices();
                if self.compare_burst_indices.is_empty() && !visible.is_empty() {
                    let anchor = self
                        .primary_index
                        .or(self.compare_select_index)
                        .unwrap_or(visible[0]);
                    let start = visible.iter().position(|&v| v == anchor).unwrap_or(0);
                    self.compare_burst_indices =
                        visible.iter().skip(start).take(6).copied().collect();
                }
                let frames = self.compare_burst_indices.clone();
                for idx in frames {
                    self.ensure_preview_loaded(idx, false, window, cx);
                }
                self.status_message = tr!("Burst Elimination (%lld frames): press X or × to eliminate weakest frame", self.compare_burst_indices.len());
                cx.notify();
            }
            CompareSubMode::Versions => {
                self.open_compare_versions(window, cx);
            }
        }
    }

    pub(super) fn eliminate_burst_frame(
        &mut self,
        idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(next_idx) = eliminate_compare_frame(
            &mut self.compare_burst_indices,
            &mut self.compare_eliminated_stack,
            idx,
        ) {
            self.primary_index = Some(next_idx);
            self.selected_indices.clear();
            self.selected_indices.insert(next_idx);
            self.sync_form_from_selection();
            self.refresh_scope_from_selection(window);
            let rem = self.compare_burst_indices.len();
            self.status_message = if rem == 1 {
                let name = self
                    .photos
                    .get(next_idx)
                    .map(|p| p.file_name.as_str())
                    .unwrap_or("photo");
                tr!("Winner selected: %@ (Cmd/Ctrl+Z to undo elimination)", name)
            } else {
                tr!("Eliminated frame — %lld remaining in burst (Cmd/Ctrl+Z to undo)", rem)
            };
            cx.notify();
        }
    }

    pub(super) fn undo_eliminate_burst_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(restored) = undo_eliminate_compare_frame(
            &mut self.compare_burst_indices,
            &mut self.compare_eliminated_stack,
        ) && restored < self.photos.len()
        {
            self.ensure_preview_loaded(restored, false, window, cx);
            self.primary_index = Some(restored);
            self.selected_indices.clear();
            self.selected_indices.insert(restored);
            self.sync_form_from_selection();
            self.status_message = tr!("Restored frame %@ (%lld in burst)", self.photos[restored].file_name, self.compare_burst_indices.len());
            cx.notify();
        }
    }

    pub(super) fn add_next_burst_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.compare_burst_indices.len() >= 12 {
            self.status_message = tr!("Burst Compare supports up to 12 frames at once").to_string();
            cx.notify();
            return;
        }
        let visible = self.visible_indices();
        let after = self
            .compare_burst_indices
            .last()
            .and_then(|last| visible.iter().position(|v| v == last))
            .map(|p| p + 1)
            .unwrap_or(0);
        let next = visible
            .iter()
            .skip(after)
            .chain(visible.iter())
            .copied()
            .find(|idx| !self.compare_burst_indices.contains(idx));
        if let Some(idx) = next {
            self.compare_burst_indices.push(idx);
            self.ensure_preview_loaded(idx, false, window, cx);
            self.status_message = tr!("Added %@ (%lld frames in burst)", self.photos[idx].file_name, self.compare_burst_indices.len());
            cx.notify();
        }
    }

    /// Open Compare mode in Multi-Edit Version Comparison for the currently selected photo.
    pub(super) fn open_compare_versions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode == ViewMode::Edit {
            self.persist_current_edits_to_xmp();
        }
        self.close_detached_scopes_if_leaving(ViewMode::Compare, cx);
        let idx = self
            .primary_index
            .or(self.compare_select_index)
            .or_else(|| self.visible_indices().first().copied());
        let Some(idx) = idx.filter(|&i| i < self.photos.len()) else {
            return;
        };
        let path = self.photos[idx].path.clone();
        let cur_edits = self.edits.get(&path).cloned().unwrap_or_default();

        self.set_main_view_mode(ViewMode::Compare);
        self.compare_sub_mode = CompareSubMode::Versions;
        self.primary_index = Some(idx);
        self.selected_indices.clear();
        self.selected_indices.insert(idx);
        self.compare_version_photo = Some(path.clone());
        for (_, old_img) in self.compare_version_previews.drain() {
            let _ = window.drop_image(old_img);
        }
        self.compare_version_gen += 1;
        let version_gen = self.compare_version_gen;
        self.reset_zoom_pan();

        // Build list of (key, EditSettings) to render: Original + Current + each named EditVersion
        let mut jobs: Vec<(String, EditSettings)> = Vec::new();
        jobs.push(("original".to_string(), EditSettings::default()));
        jobs.push(("current".to_string(), cur_edits.clone()));
        for ver in &cur_edits.versions {
            if let Ok(parsed) = serde_json::from_str::<EditSettings>(&ver.settings_json) {
                jobs.push((format!("ver:{}", ver.id), parsed));
            }
        }

        let decoder = self.decoder.clone();
        let cached_linear = if self.editing_path.as_ref() == Some(&path) {
            self.working.as_ref().map(|w| w.linear.clone())
        } else {
            None
        };

        self.status_message = if jobs.len() == 1 {
            tr!("Comparing 1 edit version of %@…", self.photos[idx].file_name)
        } else {
            tr!("Comparing %lld edit versions of %@…", jobs.len(), self.photos[idx].file_name)
        };
        cx.notify();

        let raw_profile = self.effective_raw_decode_profile(&path);
        let _ = window;
        cx.spawn(async move |this, cx| {
            let rendered = cx
                .background_executor()
                .spawn(async move {
                    let linear = match cached_linear {
                        Some(l) => l,
                        None => match decoder.load_linear_working_with_profile(&path, 1400, raw_profile) {
                            Ok(w) => w.linear,
                            Err(_) => return Vec::new(),
                        },
                    };
                    jobs.into_iter()
                        .map(|(key, ed)| {
                            let (w, h, bgra) = linear.render_bgra8_rotated(&ed);
                            (key, w, h, bgra)
                        })
                        .collect::<Vec<_>>()
                })
                .await;

            let _ = this.update(cx, |app, cx| {
                if app.compare_version_gen != version_gen {
                    return;
                }
                for (key, w, h, bgra) in rendered {
                    if let Some(img) = bgra8_to_render_image(w, h, bgra) {
                        app.compare_version_previews.insert(key, Arc::new(img));
                    }
                }
                let ready = app.compare_version_previews.len();
                app.status_message = if ready == 1 {
                    tr!("Compare Versions: 1 variant ready • click Make Active to adopt a version").to_string()
                } else {
                    tr!("Compare Versions: %lld variants ready • click Make Active to adopt a version", ready)
                };
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn promote_compare_version(
        &mut self,
        ver_id: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = self.compare_version_photo.clone() else {
            return;
        };
        let mut settings = self.edits.get(&path).cloned().unwrap_or_default();
        let label = match ver_id {
            None => {
                let saved_versions = std::mem::take(&mut settings.versions);
                settings = EditSettings::default();
                settings.versions = saved_versions;
                tr!("Original (Unedited)").to_string()
            }
            Some(id) => {
                let name = settings
                    .versions
                    .iter()
                    .find(|v| v.id == id)
                    .map(|v| v.name.clone())
                    .unwrap_or_else(|| tr!("Version #%lld", id));
                if !settings.apply_named_version(id) {
                    return;
                }
                name
            }
        };
        self.edits.insert(path.clone(), settings.clone());
        let meta = self.metadata_map.get(&path).cloned().unwrap_or_default();
        self.enqueue_metadata_write(path.clone(), meta, Some(settings));
        self.invalidate_preview_cache(&path, window);
        self.open_compare_versions(window, cx);
        self.status_message = tr!("Activated '%@' and saved to XMP", label);
        cx.notify();
    }

    pub(super) fn swap_compare_candidate(&mut self, cx: &mut Context<Self>) {
        if let (Some(sel), Some(cand)) = (self.compare_select_index, self.compare_candidate_index) {
            self.compare_select_index = Some(cand);
            self.compare_candidate_index = Some(sel);
            self.selected_indices.clear();
            self.selected_indices.insert(sel);
            self.primary_index = Some(sel);
            self.sync_form_from_selection();
            self.status_message = tr!("Swapped Select and Candidate photos").to_string();
            cx.notify();
        }
    }

    pub(super) fn invalidate_preview_cache(&mut self, path: &PathBuf, window: &mut Window) {
        if let Some((_, _, old)) = self.preview_cache.remove(path) {
            let _ = window.drop_image(old);
        }
        self.hdr_preview_cache.remove(path);
        self.preview_order.retain(|p| p != path);
    }

    pub(super) fn ensure_loupe_and_neighbors_loaded(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.loupe_load_gen += 1;
        let visible = self.visible_indices();
        self.ensure_preview_loaded(index, true, window, cx);
        // Prefetch ±2 neighbors so rapid arrow flipping feels instant
        if let Some(pos) = visible.iter().position(|&v| v == index) {
            for delta in [1isize, -1, 2, -2] {
                let np = pos as isize + delta;
                if np >= 0 && (np as usize) < visible.len() {
                    self.ensure_preview_loaded(visible[np as usize], false, window, cx);
                }
            }
        }
    }

    pub(super) fn ensure_preview_loaded(
        &mut self,
        index: usize,
        update_scope: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = self.photos.get(index) else {
            return;
        };
        let path = entry.path.clone();
        let transient_mode = self.show_before
            || self.hold_mute_edits
            || self.hold_show_original_uncropped;
        if !transient_mode {
            if self.preview_cache.contains_key(&path) || !self.preview_inflight.insert(path.clone()) {
                return;
            }
        }
        let decoder = self.decoder.clone();
        let raw_edits = self.edits.get(&path).cloned().unwrap_or_default();
        let settings = if transient_mode && self.primary_index == Some(index) {
            if self.show_before || self.hold_show_original_uncropped {
                raw_edits.with_only_redactions_uncropped()
            } else {
                raw_edits.with_edits_muted_keeping_crop_and_redactions()
            }
        } else {
            raw_edits
        };
        let generation = self.loupe_load_gen;
        let is_before = transient_mode;
        let path_for_cleanup = path.clone();

        cx.spawn_in(window, async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let decoded = decoder.load_fast_preview(&path, 1920)?;
                    let want_hdr = decoded.meta.is_hdr || settings.hdr_enabled;
                    if want_hdr {
                        let mut eff = settings.clone();
                        if decoded.meta.is_hdr {
                            eff.hdr_enabled = true;
                        }
                        let (w, h, bgra, linear_out) =
                            decoded.linear.render_with_linear_output(&eff, None, false, true, false);
                        Ok::<(PathBuf, u32, u32, Vec<u8>, Option<(LinearImage, f32)>), anyhow::Error>(
                            (path, w, h, bgra, Some((linear_out, eff.hdr_headroom_stops))),
                        )
                    } else {
                        let (w, h, bgra) = decoded.linear.render_bgra8_rotated(&settings);
                        Ok((path, w, h, bgra, None))
                    }
                })
                .await;

            let _ = this.update_in(cx, |app, window, cx| {
                if !is_before {
                    app.preview_inflight.remove(&path_for_cleanup);
                }
                if app.loupe_load_gen != generation {
                    return;
                }
                let Ok((p, w, h, bgra, hdr_linear_opt)) = res else {
                    return;
                };
                let hdr_arc = hdr_linear_opt.map(|(lin, headroom)| {
                    if update_scope {
                        app.update_scope_image_from_linear(&lin, headroom, window);
                    }
                    Arc::new(lin)
                });
                if hdr_arc.is_none() && update_scope {
                    app.update_scope_image(&bgra, w, h, window);
                }
                if let Some(render_img) = bgra8_to_render_image(w, h, bgra) {
                    let arc = Arc::new(render_img);
                    if !is_before {
                        if let Some((_, _, old)) = app.preview_cache.insert(p.clone(), (w, h, arc))
                        {
                            let _ = window.drop_image(old);
                        }
                        if let Some(lin_arc) = hdr_arc {
                            app.hdr_preview_cache.insert(p.clone(), lin_arc);
                        } else {
                            app.hdr_preview_cache.remove(&p);
                        }
                        app.preview_order.retain(|x| x != &p);
                        app.preview_order.push(p);
                        while app.preview_order.len() > 16 {
                            let evict = app.preview_order.remove(0);
                            if let Some((_, _, old)) = app.preview_cache.remove(&evict) {
                                let _ = window.drop_image(old);
                            }
                            app.hdr_preview_cache.remove(&evict);
                        }
                    } else if let Some(old) = app.rendered_preview.replace(arc) {
                        let _ = window.drop_image(old);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

}
