use super::*;

impl PhotoApp {

    fn scopes_panel_visible(&self) -> bool {
        self.show_sidebar && (self.show_sidebar_scopes || self.mode == ViewMode::Edit)
    }

    pub(super) fn refresh_scope_from_selection(&mut self, window: &mut Window) {
        if !self.scopes_panel_visible() {
            return;
        }
        let Some(idx) = self.primary_index else {
            return;
        };
        let Some(entry) = self.photos.get(idx) else {
            return;
        };
        let headroom = self.current_edits().hdr_headroom_stops;
        let scope_result = self.thumbnails.get(&entry.path).map(|thumb| {
            if self.scope_scale == ScopeScale::Sdr {
                (
                    render_scope_bgra8(
                        &thumb.bgra,
                        thumb.width,
                        thumb.height,
                        self.scope_mode,
                        240,
                        240,
                    ),
                    None,
                )
            } else {
                let mut rgb = Vec::with_capacity((thumb.width * thumb.height * 3) as usize);
                for px in thumb.bgra.chunks_exact(4) {
                    rgb.push(px[2]);
                    rgb.push(px[1]);
                    rgb.push(px[0]);
                }
                let lin = crate::edits::LinearImage::from_srgb_rgb8(thumb.width, thumb.height, &rgb);
                let stats = HdrStats::from_linear(&lin);
                let bgra = render_hdr_scope_bgra8(
                    &lin,
                    self.scope_mode,
                    self.scope_scale,
                    headroom,
                    240,
                    240,
                );
                (bgra, Some(stats))
            }
        });
        if let Some((bgra, stats_opt)) = scope_result {
            if let Some(stats) = stats_opt {
                self.hdr_stats = stats;
            }
            if let Some(img) = bgra8_to_render_image(240, 240, bgra)
                && let Some(old) = self.scope_image.replace(Arc::new(img))
            {
                let _ = window.drop_image(old);
            }
        }
    }

    pub(super) fn update_scope_image(&mut self, bgra: &[u8], w: u32, h: u32, window: &mut Window) {
        if !self.scopes_panel_visible() {
            return;
        }
        if self.mode == ViewMode::Edit {
            let expanded: Vec<ScopeMode> = self.develop_expanded_scopes.clone();
            for mode in expanded {
                let (sw, sh) = match mode {
                    ScopeMode::Vectorscope | ScopeMode::Chromaticity => (220, 220),
                    _ => (240, 180),
                };
                let scope_bgra = render_scope_bgra8(bgra, w, h, mode, sw, sh);
                if let Some(img) = bgra8_to_render_image(sw, sh, scope_bgra)
                    && let Some(old) = self.develop_multi_scope_images.insert(mode, Arc::new(img))
                {
                    let _ = window.drop_image(old);
                }
            }
            return;
        }
        let scope_bgra = render_scope_bgra8(bgra, w, h, self.scope_mode, 240, 240);
        if let Some(img) = bgra8_to_render_image(240, 240, scope_bgra)
            && let Some(old) = self.scope_image.replace(Arc::new(img))
        {
            let _ = window.drop_image(old);
        }
    }

    pub(super) fn update_scope_image_from_linear(
        &mut self,
        linear: &crate::edits::LinearImage,
        hdr_headroom_stops: f32,
        window: &mut Window,
    ) {
        if !self.scopes_panel_visible() {
            return;
        }
        self.hdr_stats = HdrStats::from_linear(linear);
        if self.mode == ViewMode::Edit {
            let expanded: Vec<ScopeMode> = self.develop_expanded_scopes.clone();
            for mode in expanded {
                let (sw, sh) = match mode {
                    ScopeMode::Vectorscope | ScopeMode::Chromaticity => (220, 220),
                    _ => (240, 180),
                };
                let scope_bgra = render_hdr_scope_bgra8(
                    linear,
                    mode,
                    self.scope_scale,
                    hdr_headroom_stops,
                    sw,
                    sh,
                );
                if let Some(img) = bgra8_to_render_image(sw, sh, scope_bgra)
                    && let Some(old) = self.develop_multi_scope_images.insert(mode, Arc::new(img))
                {
                    let _ = window.drop_image(old);
                }
            }
            return;
        }
        let scope_bgra = render_hdr_scope_bgra8(
            linear,
            self.scope_mode,
            self.scope_scale,
            hdr_headroom_stops,
            240,
            240,
        );
        if let Some(img) = bgra8_to_render_image(240, 240, scope_bgra)
            && let Some(old) = self.scope_image.replace(Arc::new(img))
        {
            let _ = window.drop_image(old);
        }
    }

    /// Unified SwiftUI 3.0.0-beta.10 workspace transition: atomically collapses the left sidebar
    /// when entering focused workspaces (`Review`, `Deliver`, `Analysis`, `Compare`) and restores
    /// the prior sidebar visibility when returning to `Planning`, `Organize`, or `Develop`.
    pub(super) fn set_main_view_mode(&mut self, new_mode: ViewMode) {
        let old_focused = self.mode.uses_focused_workspace();
        let new_focused = new_mode.uses_focused_workspace();
        if !old_focused && new_focused {
            self.sidebar_before_focused = Some(self.show_sidebar);
            self.show_sidebar = false;
        } else if old_focused && !new_focused {
            let restored = self.sidebar_before_focused.take().unwrap_or(true);
            self.show_sidebar = restored;
        }
        self.mode = new_mode;
        self.toolbar_popover = ToolbarPopover::None;
    }

    pub(super) fn return_to_organize_workspace(&mut self, cx: &mut Context<Self>) {
        if self.mode == ViewMode::Edit {
            self.persist_current_edits_to_xmp();
        }
        if self.mode == ViewMode::Caption {
            self.maybe_auto_save_dirty_form(cx);
        }
        self.set_main_view_mode(ViewMode::Browser);
        self.reset_zoom_pan();
        cx.notify();
    }

    pub(super) fn open_planning_workspace(&mut self, cx: &mut Context<Self>) {
        if self.mode == ViewMode::Edit {
            self.persist_current_edits_to_xmp();
        }
        if self.mode == ViewMode::Caption {
            self.maybe_auto_save_dirty_form(cx);
        }
        if self.planning_selected_mission_id.is_none() {
            self.planning_selected_mission_id = self
                .mission_store
                .missions_in_window(self.planning_window_start, self.planning_visible_days)
                .first()
                .copied()
                .or_else(|| self.mission_store.missions.first())
                .map(|m| m.id.clone());
        }
        self.sync_mission_editor_buffers();
        self.set_main_view_mode(ViewMode::Planning);
        self.active_input = None;
        cx.notify();
    }

    pub(super) fn open_deliver_workspace(&mut self, cx: &mut Context<Self>) {
        if self.mode == ViewMode::Edit {
            self.persist_current_edits_to_xmp();
        }
        if self.mode == ViewMode::Caption {
            self.maybe_auto_save_dirty_form(cx);
        }
        // Smart default scope matching SwiftUI DeliverWorkspaceView.init
        if !self.selected_indices.is_empty() {
            self.deliver_scope = DeliverSelectionScope::Selected;
        } else {
            let has_rated = self.visible_indices().iter().any(|&i| {
                self.photos
                    .get(i)
                    .and_then(|p| self.metadata_map.get(&p.path))
                    .map(|m| m.rating > 0)
                    .unwrap_or(false)
            });
            self.deliver_scope = if has_rated {
                DeliverSelectionScope::Rated
            } else {
                DeliverSelectionScope::AllVisible
            };
        }
        self.set_main_view_mode(ViewMode::Deliver);
        self.active_input = None;
        cx.notify();
    }

    pub(super) fn open_analysis_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode == ViewMode::Edit {
            self.persist_current_edits_to_xmp();
        }
        if self.mode == ViewMode::Caption {
            self.maybe_auto_save_dirty_form(cx);
        }
        if self.primary_index.is_none() {
            if let Some(first) = self.visible_indices().first().copied() {
                self.primary_index = Some(first);
                self.selected_indices.clear();
                self.selected_indices.insert(first);
                self.sync_form_from_selection();
            }
        }
        self.set_main_view_mode(ViewMode::Analysis);
        self.reset_zoom_pan();
        self.active_input = None;
        self.refresh_analysis_render(window);
        self.sync_analysis_geo_for_primary(cx);
        cx.notify();
    }

    pub(super) fn toggle_develop_scope(&mut self, mode: ScopeMode, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pos) = self.develop_expanded_scopes.iter().position(|&m| m == mode) {
            self.develop_expanded_scopes.remove(pos);
        } else {
            self.develop_expanded_scopes.push(mode);
        }
        self.save_workspace_settings();
        if self.mode == ViewMode::Edit && self.working.is_some() {
            self.reprocess_preview(window, cx);
        } else {
            cx.notify();
        }
    }

    pub(super) fn move_develop_scope(&mut self, mode: ScopeMode, delta: isize, cx: &mut Context<Self>) {
        if let Some(idx) = self.develop_scope_order.iter().position(|&m| m == mode) {
            let new_idx = (idx as isize + delta)
                .clamp(0, self.develop_scope_order.len().saturating_sub(1) as isize)
                as usize;
            if new_idx != idx {
                let item = self.develop_scope_order.remove(idx);
                self.develop_scope_order.insert(new_idx, item);
                self.save_workspace_settings();
                cx.notify();
            }
        }
    }

    pub(super) fn select_mission(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        self.planning_selected_mission_id = id;
        self.sync_mission_editor_buffers();
        self.active_input = None;
        cx.notify();
    }

    pub(super) fn sync_mission_editor_buffers(&mut self) {
        let Some(id) = self.planning_selected_mission_id.as_deref() else {
            return;
        };
        let Some(m) = self.mission_store.mission(id).cloned() else {
            return;
        };
        self.mission_title_buf.set_value(&m.title);
        self.mission_headline_buf.set_value(&m.metadata.headline);
        self.mission_desc_buf.set_value(&m.metadata.description);
        self.mission_city_buf
            .set_value(&m.metadata.location_created.city);
        self.mission_state_buf
            .set_value(&m.metadata.location_created.state);
        self.mission_country_buf
            .set_value(&m.metadata.location_created.country);
        self.mission_country_code_buf
            .set_value(&m.metadata.location_created.country_code);
        self.mission_venue_buf
            .set_value(&m.metadata.location_created.sublocation);
        self.mission_event_buf.set_value(&m.metadata.event);
        self.mission_job_id_buf.set_value(&m.metadata.job_id);
        self.mission_creator_buf.set_value(&m.metadata.creators_semicolon());
        self.mission_credit_buf.set_value(&m.metadata.credit);
        self.mission_copyright_buf.set_value(&m.metadata.copyright);
        self.mission_instructions_buf.set_value(&m.metadata.instructions);
        if let (Some(lat), Some(lon)) = (m.metadata.gps_latitude, m.metadata.gps_longitude) {
            self.mission_gps_buf.set_value(&format!("{lat:.5}, {lon:.5}"));
            self.planning_map_center = (clamp_lat(lat), lon);
        } else {
            self.mission_gps_buf.clear();
        }
        self.mission_contact_name_buf.set_value(&m.contact.name);
        self.mission_contact_email_buf.set_value(&m.contact.email);
        self.mission_contact_phone_buf.set_value(&m.contact.phone);
        self.mission_notes_buf.set_value(&m.shoot_notes);
    }

    pub(super) fn commit_mission_editor_buffers(&mut self, edited_field: InputFieldId) {
        let Some(id) = self.planning_selected_mission_id.clone() else {
            return;
        };
        if let Some(m) = self.mission_store.mission_mut(&id) {
            match edited_field {
                InputFieldId::MissionTitle => {
                    let prev_title = m.title.clone();
                    m.title = self.mission_title_buf.value.clone();
                    if m.metadata.headline.trim().is_empty() || m.metadata.headline == prev_title {
                        m.metadata.headline = m.title.clone();
                        self.mission_headline_buf.set_value(&m.metadata.headline);
                    }
                }
                InputFieldId::MissionHeadline => {
                    let prev_hl = m.metadata.headline.clone();
                    m.metadata.headline = self.mission_headline_buf.value.clone();
                    // Sync clip title live when editing Headline (3.0.0-beta.9)
                    if m.title.trim().is_empty()
                        || m.title == "New Mission"
                        || m.title == prev_hl
                    {
                        m.title = m.metadata.headline.clone();
                        self.mission_title_buf.set_value(&m.title);
                    }
                }
                InputFieldId::MissionDescription => {
                    m.metadata.description = self.mission_desc_buf.value.clone();
                }
                InputFieldId::MissionCity => {
                    m.metadata.location_created.city = self.mission_city_buf.value.clone();
                }
                InputFieldId::MissionState => {
                    m.metadata.location_created.state = self.mission_state_buf.value.clone();
                }
                InputFieldId::MissionCountry => {
                    m.metadata.location_created.country = self.mission_country_buf.value.clone();
                }
                InputFieldId::MissionCountryCode => {
                    m.metadata.location_created.country_code = self
                        .mission_country_code_buf
                        .value
                        .trim()
                        .to_ascii_uppercase();
                }
                InputFieldId::MissionVenue => {
                    m.metadata.location_created.sublocation = self.mission_venue_buf.value.clone();
                }
                InputFieldId::MissionEvent => {
                    m.metadata.event = self.mission_event_buf.value.clone();
                }
                InputFieldId::MissionJobId => {
                    m.metadata.job_id = self.mission_job_id_buf.value.clone();
                }
                InputFieldId::MissionCreator => {
                    m.metadata.creators = self
                        .mission_creator_buf
                        .value
                        .split(';')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect();
                }
                InputFieldId::MissionCredit => {
                    m.metadata.credit = self.mission_credit_buf.value.clone();
                }
                InputFieldId::MissionCopyright => {
                    m.metadata.copyright = self.mission_copyright_buf.value.clone();
                }
                InputFieldId::MissionInstructions => {
                    m.metadata.instructions = self.mission_instructions_buf.value.clone();
                }
                InputFieldId::MissionGpsCoords => {
                    let raw = self.mission_gps_buf.value.trim().to_string();
                    if raw.is_empty() {
                        m.metadata.gps_latitude = None;
                        m.metadata.gps_longitude = None;
                    } else if let Some((lat, lon)) = parse_lat_lon_pair(&raw) {
                        m.metadata.gps_latitude = Some(lat);
                        m.metadata.gps_longitude = Some(lon);
                        self.planning_map_center = (clamp_lat(lat), lon);
                    }
                }
                InputFieldId::MissionContactName => {
                    m.contact.name = self.mission_contact_name_buf.value.clone();
                }
                InputFieldId::MissionContactEmail => {
                    m.contact.email = self.mission_contact_email_buf.value.clone();
                }
                InputFieldId::MissionContactPhone => {
                    m.contact.phone = self.mission_contact_phone_buf.value.clone();
                }
                InputFieldId::MissionNotes => {
                    m.shoot_notes = self.mission_notes_buf.value.clone();
                }
                _ => {}
            }
            save_mission_store(&self.mission_store);
        }
    }

    pub(super) fn create_mission_on_day(
        &mut self,
        day: chrono::NaiveDate,
        start_minute: i32,
        end_minute: i32,
        title: &str,
        color: MissionColorPreset,
        keywords: &[&str],
        cx: &mut Context<Self>,
    ) {
        let mut m = PlannedMission::default();
        m.title = title.to_string();
        m.metadata.headline = title.to_string();
        m.date = day.format("%Y-%m-%d").to_string();
        m.start_minute = start_minute.clamp(0, 23 * 60 + 30);
        m.end_minute = end_minute.clamp(m.start_minute + 30, 24 * 60);
        m.color_hex = color.hex().to_string();
        m.metadata.keywords = keywords.iter().map(|s| s.to_string()).collect();
        let id = m.id.clone();
        self.mission_store.upsert(m);
        save_mission_store(&self.mission_store);
        self.select_mission(Some(id), cx);
    }

    pub(super) fn apply_mission_to_current_folder(&mut self, mission_id: &str, cx: &mut Context<Self>) {
        let Some(dir) = self.current_dir.clone() else {
            return;
        };
        self.mission_store.link_folder(mission_id, &dir);
        save_mission_store(&self.mission_store);
        if let Some(m) = self.mission_store.mission(mission_id).cloned() {
            // Activate any attached match teams in TeamStore so jersey codes resolve immediately
            if !m.match_team_ids.is_empty() {
                for tid in &m.match_team_ids {
                    if !self.team_store.active_team_ids.contains(tid) {
                        self.team_store.active_team_ids.push(tid.clone());
                    }
                }
                save_team_store(&self.team_store);
            }
            let title = m.display_title();
            self.status_message = format!("Linked mission '{title}' to active folder");
        }
        cx.notify();
    }

    pub(super) fn delete_mission_with_undo(&mut self, mission_id: &str, cx: &mut Context<Self>) {
        if let Some(deleted) = self.mission_store.mission(mission_id).cloned() {
            self.planning_deleted_undo.push(deleted);
            if self.planning_deleted_undo.len() > 20 {
                self.planning_deleted_undo.remove(0);
            }
            self.mission_store.delete(mission_id);
            save_mission_store(&self.mission_store);
            let next = self
                .mission_store
                .missions_in_window(self.planning_window_start, self.planning_visible_days)
                .first()
                .copied()
                .or_else(|| self.mission_store.missions.first())
                .map(|m| m.id.clone());
            self.select_mission(next, cx);
            self.status_message = "Deleted mission (⌘Z to undo)".to_string();
            cx.notify();
        }
    }

    pub(super) fn undo_delete_mission(&mut self, cx: &mut Context<Self>) {
        if let Some(restored) = self.planning_deleted_undo.pop() {
            let rid = restored.id.clone();
            let title = restored.display_title();
            self.mission_store.upsert(restored);
            save_mission_store(&self.mission_store);
            self.select_mission(Some(rid), cx);
            self.status_message = format!("Restored mission '{title}'");
            cx.notify();
        }
    }

    pub(super) fn stamp_mission_metadata_to_selection(&mut self, mission_id: &str, cx: &mut Context<Self>) {
        let Some(m) = self.mission_store.mission(mission_id).cloned() else {
            return;
        };
        let targets: Vec<usize> = if !self.selected_indices.is_empty() {
            self.selected_indices.iter().copied().collect()
        } else {
            self.visible_indices()
        };
        if targets.is_empty() {
            self.status_message = "Open a folder with photos to apply mission metadata".to_string();
            cx.notify();
            return;
        }
        for idx in &targets {
            if let Some(entry) = self.photos.get(*idx) {
                let meta = self.metadata_map.entry(entry.path.clone()).or_default();
                if !m.metadata.headline.trim().is_empty() {
                    meta.headline = m.metadata.headline.clone();
                }
                if !m.metadata.description.trim().is_empty() {
                    meta.description = m.metadata.description.clone();
                }
                if !m.metadata.location_created.city.trim().is_empty() {
                    meta.location_created.city = m.metadata.location_created.city.clone();
                }
                if !m.metadata.location_created.state.trim().is_empty() {
                    meta.location_created.state = m.metadata.location_created.state.clone();
                }
                if !m.metadata.location_created.country.trim().is_empty() {
                    meta.location_created.country = m.metadata.location_created.country.clone();
                }
                if !m.metadata.location_created.country_code.trim().is_empty() {
                    meta.location_created.country_code =
                        m.metadata.location_created.country_code.clone();
                }
                if !m.metadata.location_created.sublocation.trim().is_empty() {
                    meta.location_created.sublocation =
                        m.metadata.location_created.sublocation.clone();
                }
                if !m.metadata.event.trim().is_empty() {
                    meta.event = m.metadata.event.clone();
                }
                if !m.metadata.job_id.trim().is_empty() {
                    meta.job_id = m.metadata.job_id.clone();
                }
                if !m.metadata.creators.is_empty() {
                    meta.creators = m.metadata.creators.clone();
                }
                if !m.metadata.credit.trim().is_empty() {
                    meta.credit = m.metadata.credit.clone();
                }
                if !m.metadata.copyright.trim().is_empty() {
                    meta.copyright = m.metadata.copyright.clone();
                }
                if !m.metadata.instructions.trim().is_empty() {
                    meta.instructions = m.metadata.instructions.clone();
                }
                if m.include_gps
                    && let (Some(lat), Some(lon)) =
                        (m.metadata.gps_latitude, m.metadata.gps_longitude)
                {
                    meta.gps_latitude = Some(lat);
                    meta.gps_longitude = Some(lon);
                }
                for kw in &m.metadata.keywords {
                    if !meta.keywords.iter().any(|k| k.eq_ignore_ascii_case(kw)) {
                        meta.keywords.push(kw.clone());
                    }
                }
                let updated = meta.clone();
                let edits_opt = self.edits.get(&entry.path).cloned();
                self.enqueue_metadata_write(entry.path.clone(), updated, edits_opt);
            }
        }
        self.sync_form_from_selection();
        self.status_message = format!(
            "Applied mission '{}' metadata to {} photo(s)",
            m.display_title(),
            targets.len()
        );
        cx.notify();
    }

    pub(super) fn refresh_analysis_render(&mut self, window: &mut Window) {
        let Some(idx) = self.primary_index else {
            return;
        };
        let Some(entry) = self.photos.get(idx) else {
            return;
        };
        let path = entry.path.clone();
        let Some(thumb) = self.thumbnails.get(&path) else {
            return;
        };
        let show_dev = self.analysis_show_developed;
        let (src_bgra, src_w, src_h) = if show_dev
            && let Some(ed) = self.edits.get(&path)
            && !ed.is_identity()
        {
            let mut rgb8 = Vec::with_capacity((thumb.width * thumb.height * 3) as usize);
            for px in thumb.bgra.chunks_exact(4) {
                rgb8.push(px[2]);
                rgb8.push(px[1]);
                rgb8.push(px[0]);
            }
            let lin = LinearImage::from_srgb_rgb8(thumb.width, thumb.height, &rgb8);
            let (rw, rh, bgra) = lin.render_bgra8_rotated(ed);
            (bgra, rw, rh)
        } else {
            (thumb.bgra.clone(), thumb.width, thumb.height)
        };
        let key = (
            path.clone(),
            self.analysis_view_mode,
            self.analysis_channel,
            self.analysis_sweep_center,
        );
        if self.analysis_rendered_key.as_ref() != Some(&key) || show_dev {
            let analyzed = render_analysis_bgra8(
                &src_bgra,
                src_w,
                src_h,
                self.analysis_view_mode,
                self.analysis_channel,
                self.analysis_sweep_center,
            );
            if let Some(img) = bgra8_to_render_image(src_w, src_h, analyzed)
                && let Some(old) = self.analysis_rendered_image.replace(Arc::new(img))
            {
                let _ = window.drop_image(old);
            }
            self.analysis_rendered_key = Some(key);
        }

        // Update Analysis Scope (full image or selected region)
        let (scope_src, sw, sh) = if let Some(region) = self.analysis_region {
            crop_bgra8_region(&src_bgra, src_w, src_h, region)
        } else {
            (src_bgra, src_w, src_h)
        };
        let scope_bgra =
            render_scope_bgra8(&scope_src, sw, sh, self.analysis_scope_mode, 240, 180);
        if let Some(img) = bgra8_to_render_image(240, 180, scope_bgra)
            && let Some(old) = self.analysis_scope_image.replace(Arc::new(img))
        {
            let _ = window.drop_image(old);
        }
    }


}
