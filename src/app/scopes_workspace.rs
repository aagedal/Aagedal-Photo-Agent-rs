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
        self.update_scope_image_owned(bgra.to_vec(), w, h, window);
    }

    /// `update_scope_image` taking ownership of the (usually downsampled) scope source.
    pub(super) fn update_scope_image_owned(&mut self, bgra: Vec<u8>, w: u32, h: u32, window: &mut Window) {
        // Detached scope windows re-read `last_develop_scope_bgra` while refreshing, so it must
        // hold this frame before the scopes are drawn.
        self.last_develop_scope_bgra = Some((bgra.clone(), w, h));
        self.update_scope_image_inner(&bgra, w, h, window);
    }

    fn update_scope_image_inner(&mut self, bgra: &[u8], w: u32, h: u32, window: &mut Window) {
        if self.mode == ViewMode::Edit {
            let expanded: Vec<ScopeMode> = self.develop_expanded_scopes.clone();
            if self.scopes_panel_visible() {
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
            } else {
                // Sidebar closed in Develop: keep the docked right-inspector scope live!
                let scope_bgra = render_scope_bgra8(bgra, w, h, self.scope_mode, 240, 240);
                if let Some(img) = bgra8_to_render_image(240, 240, scope_bgra)
                    && let Some(old) = self.scope_image.replace(Arc::new(img))
                {
                    let _ = window.drop_image(old);
                }
            }
            self.refresh_open_detached_scopes_in(DetachedScopeContext::Develop, window);
            return;
        }
        if !self.scopes_panel_visible() {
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
        self.hdr_stats = HdrStats::from_linear(linear);
        if self.mode == ViewMode::Edit {
            if self.scopes_panel_visible() {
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
            } else {
                // Sidebar closed in Develop: keep the docked right-inspector scope live!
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
            // Also refresh any open detached Develop scope windows using full linear HDR data
            let detached_ids: Vec<DetachedScopeWindowId> = self
                .detached_scope_windows
                .keys()
                .copied()
                .filter(|id| id.context == DetachedScopeContext::Develop)
                .collect();
            for id in detached_ids {
                let (rw, rh) = id.render_pixel_size();
                let scope_bgra = render_hdr_scope_bgra8(
                    linear,
                    id.mode,
                    self.scope_scale,
                    hdr_headroom_stops,
                    rw,
                    rh,
                );
                if let Some(img) = bgra8_to_render_image(rw, rh, scope_bgra)
                    && let Some(old) = self.detached_scope_images.insert(id, Arc::new(img))
                {
                    let _ = window.drop_image(old);
                }
            }
            return;
        }
        if !self.scopes_panel_visible() {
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
        self.set_main_view_mode_with_persist(new_mode, true);
    }

    pub(super) fn set_main_view_mode_with_persist(
        &mut self,
        new_mode: ViewMode,
        persist_primary_tab: bool,
    ) {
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
        self.structure.review.active = false;
        self.toolbar_popover = ToolbarPopover::None;
        if new_mode != ViewMode::Planning {
            self.planning_confirm_delete_id = None;
        }
        if persist_primary_tab {
            self.pending_startup_workspace_tab = None;
            if new_mode.primary_workspace_tab().is_some() {
                self.save_workspace_settings();
            }
        }
    }

    pub(super) fn close_detached_scopes_if_leaving(
        &mut self,
        next_mode: ViewMode,
        cx: &mut Context<Self>,
    ) {
        if self.mode == ViewMode::Edit && next_mode != ViewMode::Edit {
            self.close_detached_scopes_in(DetachedScopeContext::Develop, cx);
        }
        if self.mode == ViewMode::Analysis && next_mode != ViewMode::Analysis {
            self.close_detached_scopes_in(DetachedScopeContext::AnalysisFullImage, cx);
            self.close_detached_scopes_in(DetachedScopeContext::AnalysisSelection, cx);
        }
    }

    pub(super) fn return_to_organize_workspace(&mut self, cx: &mut Context<Self>) {
        if self.mode == ViewMode::Edit {
            self.persist_current_edits_to_xmp();
        }
        self.close_detached_scopes_if_leaving(ViewMode::Browser, cx);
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
        self.close_detached_scopes_if_leaving(ViewMode::Planning, cx);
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
        self.close_detached_scopes_if_leaving(ViewMode::Deliver, cx);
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
        self.close_detached_scopes_if_leaving(ViewMode::Analysis, cx);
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
        self.planning_selected_contact_idx = 0;
        self.planning_collapsed_categories.clear();
        self.planning_expanded_categories.clear();
        self.planning_people_undo = None;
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
        let active_contact = if !m.contacts.is_empty() {
            let idx = self
                .planning_selected_contact_idx
                .min(m.contacts.len() - 1);
            self.planning_selected_contact_idx = idx;
            m.contacts[idx].clone()
        } else {
            self.planning_selected_contact_idx = 0;
            m.contact.clone()
        };
        self.mission_contact_name_buf.set_value(&active_contact.name);
        self.mission_contact_role_buf.set_value(&active_contact.role);
        self.mission_contact_email_buf.set_value(&active_contact.email);
        self.mission_contact_phone_buf.set_value(&active_contact.phone);
        self.mission_notes_buf.set_value(&m.shoot_notes);
    }

    pub(super) fn add_mission_contact(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.planning_selected_mission_id.clone() else {
            return;
        };
        if let Some(m) = self.mission_store.mission_mut(&id) {
            if m.contacts.is_empty() {
                if !m.contact.is_empty() {
                    m.contacts.push(m.contact.clone());
                } else {
                    m.contacts.push(MissionContact::default());
                }
            }
            m.contacts.push(MissionContact::default());
            self.planning_selected_contact_idx = m.contacts.len() - 1;
            self.mission_store.touch_and_sync_mission(&id);
            save_mission_store(&self.mission_store);
            self.sync_mission_editor_buffers();
            self.active_input = Some(InputFieldId::MissionContactName);
            cx.notify();
        }
    }

    pub(super) fn remove_mission_contact(&mut self, idx: usize, cx: &mut Context<Self>) {
        let Some(id) = self.planning_selected_mission_id.clone() else {
            return;
        };
        if let Some(m) = self.mission_store.mission_mut(&id) {
            if idx < m.contacts.len() {
                m.contacts.remove(idx);
            }
            m.normalize_contacts();
            self.planning_selected_contact_idx = self
                .planning_selected_contact_idx
                .min(m.contacts.len().saturating_sub(1));
            self.mission_store.touch_and_sync_mission(&id);
            save_mission_store(&self.mission_store);
            if let Some(cur) = self.current_dir.clone() {
                self.refresh_active_folder_mission_context(&cur);
            }
            self.sync_mission_editor_buffers();
            cx.notify();
        }
    }

    pub(super) fn select_mission_contact(&mut self, idx: usize, cx: &mut Context<Self>) {
        self.planning_selected_contact_idx = idx;
        self.sync_mission_editor_buffers();
        cx.notify();
    }

    pub(super) fn commit_mission_editor_buffers(&mut self, edited_field: InputFieldId) {
        let Some(id) = self.planning_selected_mission_id.clone() else {
            return;
        };
        if let Some(m) = self.mission_store.mission_mut(&id) {
            match edited_field {
                InputFieldId::MissionTitle => {
                    m.update_title(&self.mission_title_buf.value);
                    self.mission_headline_buf.set_value(&m.metadata.headline);
                }
                InputFieldId::MissionHeadline => {
                    m.update_headline(&self.mission_headline_buf.value);
                    self.mission_title_buf.set_value(&m.title);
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
                InputFieldId::MissionContactName
                | InputFieldId::MissionContactRole
                | InputFieldId::MissionContactEmail
                | InputFieldId::MissionContactPhone => {
                    if m.contacts.is_empty() {
                        m.contacts.push(m.contact.clone());
                    }
                    let idx = self
                        .planning_selected_contact_idx
                        .min(m.contacts.len() - 1);
                    self.planning_selected_contact_idx = idx;
                    match edited_field {
                        InputFieldId::MissionContactName => {
                            m.contacts[idx].name = self.mission_contact_name_buf.value.clone();
                        }
                        InputFieldId::MissionContactRole => {
                            m.contacts[idx].role = self.mission_contact_role_buf.value.clone();
                        }
                        InputFieldId::MissionContactEmail => {
                            m.contacts[idx].email = self.mission_contact_email_buf.value.clone();
                        }
                        InputFieldId::MissionContactPhone => {
                            m.contacts[idx].phone = self.mission_contact_phone_buf.value.clone();
                        }
                        _ => {}
                    }
                    m.normalize_contacts();
                }
                InputFieldId::MissionNotes => {
                    m.shoot_notes = self.mission_notes_buf.value.clone();
                }
                _ => {}
            }
            self.mission_store.touch_and_sync_mission(&id);
            save_mission_store(&self.mission_store);
            if let Some(cur) = self.current_dir.clone() {
                self.refresh_active_folder_mission_context(&cur);
            }
        }
    }

    pub(super) fn mutate_mission_people_with_undo(
        &mut self,
        mission_id: &str,
        action_label: &str,
        mutate: impl FnOnce(&mut PlannedMission),
    ) {
        let Some(before) = self.mission_store.mission(mission_id).cloned() else {
            return;
        };
        if let Some(m) = self.mission_store.mission_mut(mission_id) {
            mutate(m);
            if m.prioritized_people != before.prioritized_people {
                self.planning_people_undo = Some((
                    action_label.to_string(),
                    before.prioritized_people,
                ));
                self.mission_store.touch_and_sync_mission(mission_id);
                save_mission_store(&self.mission_store);
                if let Some(cur) = self.current_dir.clone() {
                    self.refresh_active_folder_mission_context(&cur);
                }
            }
        }
    }

    pub(super) fn undo_mission_people_change(&mut self, cx: &mut Context<Self>) {
        let Some(mid) = self.planning_selected_mission_id.clone() else {
            return;
        };
        let Some((label, prev_people)) = self.planning_people_undo.take() else {
            return;
        };
        if let Some(m) = self.mission_store.mission_mut(&mid) {
            m.prioritized_people = prev_people;
            self.mission_store.touch_and_sync_mission(&mid);
            save_mission_store(&self.mission_store);
            if let Some(cur) = self.current_dir.clone() {
                self.refresh_active_folder_mission_context(&cur);
            }
            self.status_message = tr!("Undid %@", label);
        }
        cx.notify();
    }

    /// Add a typed person, `Name — Role`, Structured Person Shown leaf, or entire Structured
    /// Person Shown category (`Category — Category (N)`) to `mission_id` with Undo & live folder sync.
    pub(super) fn add_person_or_category_to_mission(
        &mut self,
        mission_id: &str,
        raw_input: &str,
        cx: &mut Context<Self>,
    ) {
        let trimmed = raw_input.trim();
        if trimmed.is_empty() {
            return;
        }
        let sps = self.structured_person_shown.clone();

        if let Some(cat) = sps.category_activation_for_name_or_label(trimmed)
            && !cat.is_empty()
        {
            let cat_name = cat.category_name.clone();
            let count = cat.entries.len();
            self.mutate_mission_people_with_undo(
                mission_id,
                &tr!("Add Category %@", cat_name),
                |m| {
                    let mut merged = m.prioritized_people.clone();
                    for entry in &cat.entries {
                        let cat_label = entry
                            .parent_category_name
                            .as_deref()
                            .filter(|s| !s.trim().is_empty())
                            .unwrap_or(&cat_name);
                        merged = merge_structured_people_names(
                            std::slice::from_ref(&entry.name),
                            &merged,
                            Some(cat_label),
                        );
                    }
                    // Do not add category or related keywords to mission metadata here:
                    // prioritized people are not yet confirmed in any image. Structured keywords
                    // are applied later when a person is actually added to specific images.
                    m.prioritized_people = merged;
                },
            );
            self.status_message = tr!("Added %1$lld people from category '%2$@'", count, cat_name);
            cx.notify();
            return;
        }

        if let Some(act) = sps.activation_for_name(trimmed) {
            let cat_label = act.category_keywords.last().cloned();
            self.mutate_mission_people_with_undo(mission_id, &tr!("Add %@", trimmed), |m| {
                // Only store the people (with their category label for grouping) in prioritized_people;
                // category/related keywords are applied later when a person is tagged on specific photos.
                m.prioritized_people = merge_structured_people_names(
                    &act.values,
                    &m.prioritized_people,
                    cat_label.as_deref(),
                );
            });
            cx.notify();
            return;
        }

        self.mutate_mission_people_with_undo(mission_id, &tr!("Add %@", trimmed), |m| {
            m.prioritized_people = parse_mission_people_list(trimmed, &m.prioritized_people, None);
        });
        cx.notify();
    }

    /// Add a person or Structured Person Shown category directly from an open photo tab's quick editor.
    pub(super) fn add_person_or_category_to_active_folder(
        &mut self,
        raw_input: &str,
        cx: &mut Context<Self>,
    ) {
        let trimmed = raw_input.trim();
        let Some(owner_dir) = self
            .active_folder_mission_owner
            .clone()
            .or_else(|| self.current_dir.clone())
        else {
            return;
        };
        if trimmed.is_empty() {
            return;
        }
        let existing_people = self
            .active_folder_mission_context
            .as_ref()
            .map(|c| c.prioritized_people.clone())
            .unwrap_or_default();
        let mut updated = existing_people.clone();
        let sps = self.structured_person_shown.clone();
        if let Some(cat) = sps.category_activation_for_name_or_label(trimmed)
            && !cat.is_empty()
        {
            for entry in &cat.entries {
                let cat_label = entry
                    .parent_category_name
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&cat.category_name);
                updated = merge_structured_people_names(
                    std::slice::from_ref(&entry.name),
                    &updated,
                    Some(cat_label),
                );
            }
        } else if let Some(act) = sps.activation_for_name(trimmed) {
            let cat_label = act.category_keywords.last().map(String::as_str);
            updated = merge_structured_people_names(&act.values, &updated, cat_label);
        } else {
            updated = parse_mission_people_list(trimmed, &updated, None);
        }
        self.commit_active_folder_people(owner_dir, updated, true, cx);
    }

    pub(super) fn commit_active_folder_people(
        &mut self,
        owner_dir: PathBuf,
        new_people: Vec<MissionPerson>,
        record_undo: bool,
        cx: &mut Context<Self>,
    ) {
        let prev = self
            .active_folder_mission_context
            .as_ref()
            .map(|c| c.prioritized_people.clone())
            .unwrap_or_default();
        if prev == new_people {
            return;
        }
        if record_undo {
            self.folder_quick_people_undo = Some(prev);
        }
        let fallback_title = owner_dir
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(tr!("Folder"))
            .to_string();
        if let Some(ctx) = self.mission_store.update_folder_prioritized_people(
            &owner_dir,
            self.active_folder_mission_context.clone(),
            &fallback_title,
            new_people,
        ) {
            save_mission_store(&self.mission_store);
            self.active_folder_mission_context = Some(ctx);
            self.active_folder_mission_owner = Some(owner_dir);
        }
        cx.notify();
    }

    pub(super) fn copy_mission_by_days(&mut self, id: &str, delta_days: i64, cx: &mut Context<Self>) {
        if let Some(orig) = self.mission_store.mission(id).cloned() {
            let copy = orig.copied_by_days(delta_days);
            let cid = copy.id.clone();
            self.mission_store.upsert(copy);
            save_mission_store(&self.mission_store);
            self.select_mission(Some(cid), cx);
        }
    }

    pub(super) fn copy_selected_mission_to_day(
        &mut self,
        target_day: chrono::NaiveDate,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.planning_selected_mission_id.clone()
            && let Some(orig) = self.mission_store.mission(&id).cloned()
        {
            let copy = orig.copied_to_day(target_day);
            let cid = copy.id.clone();
            self.mission_store.upsert(copy);
            save_mission_store(&self.mission_store);
            self.select_mission(Some(cid), cx);
            self.status_message = tr!("Copied mission to %@", crate::locale_format::format_date(target_day, crate::locale_format::DateStyle::MonthDay));
        }
    }

    pub(super) fn move_selected_mission_to_day(
        &mut self,
        target_day: chrono::NaiveDate,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.planning_selected_mission_id.clone()
            && let Some(orig) = self.mission_store.mission(&id).cloned()
        {
            let moved = orig.moved_to_day(target_day);
            self.mission_store.upsert(moved);
            save_mission_store(&self.mission_store);
            self.sync_mission_editor_buffers();
            self.status_message = tr!("Moved mission to %@", crate::locale_format::format_date(target_day, crate::locale_format::DateStyle::MonthDay));
            cx.notify();
        }
    }

    pub(super) fn copy_day_missions(
        &mut self,
        day: chrono::NaiveDate,
        delta_days: i64,
        cx: &mut Context<Self>,
    ) {
        let day_missions: Vec<PlannedMission> = self
            .mission_store
            .missions_on_day(day)
            .into_iter()
            .cloned()
            .collect();
        if day_missions.is_empty() {
            return;
        }
        let mut last_id = None;
        for m in day_missions {
            let copy = m.copied_by_days(delta_days);
            last_id = Some(copy.id.clone());
            self.mission_store.upsert(copy);
        }
        save_mission_store(&self.mission_store);
        if let Some(cid) = last_id {
            self.select_mission(Some(cid), cx);
        }
    }

    pub(super) fn shift_day_missions(
        &mut self,
        day: chrono::NaiveDate,
        delta_days: i64,
        cx: &mut Context<Self>,
    ) {
        let ids: Vec<String> = self
            .mission_store
            .missions_on_day(day)
            .into_iter()
            .map(|m| m.id.clone())
            .collect();
        for id in ids {
            if let Some(m) = self.mission_store.mission_mut(&id) {
                m.shift_days(delta_days);
            }
        }
        self.mission_store.sort_missions();
        save_mission_store(&self.mission_store);
        self.sync_mission_editor_buffers();
        cx.notify();
    }

    pub(super) fn delete_day_missions(&mut self, day: chrono::NaiveDate, cx: &mut Context<Self>) {
        let day_missions: Vec<PlannedMission> = self
            .mission_store
            .missions_on_day(day)
            .into_iter()
            .cloned()
            .collect();
        if day_missions.is_empty() {
            return;
        }
        for m in &day_missions {
            self.planning_deleted_undo.push(m.clone());
            self.mission_store.delete(&m.id);
        }
        save_mission_store(&self.mission_store);
        let next = self
            .mission_store
            .missions_in_window(self.planning_window_start, self.planning_visible_days)
            .first()
            .copied()
            .or_else(|| self.mission_store.missions.first())
            .map(|m| m.id.clone());
        self.select_mission(next, cx);
        self.status_message = if day_missions.len() == 1 {
            tr!("Deleted 1 mission on %@ (⌘Z to undo)", crate::locale_format::format_date(day, crate::locale_format::DateStyle::MonthDay))
        } else {
            tr!(
                "Deleted %1$lld missions on %2$@ (⌘Z to undo)",
                day_missions.len(),
                crate::locale_format::format_date(day, crate::locale_format::DateStyle::MonthDay)
            )
        };
    }

    pub(super) fn browse_and_link_folder_to_mission(
        &mut self,
        mission_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(tr!("Link Project Folder to Mission").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await
                && let Some(dir) = paths.into_iter().next()
            {
                let _ = this.update_in(cx, |app, _window, cx| {
                    match app.mission_store.link_folder(&mission_id, &dir) {
                        Ok(()) => {
                            save_mission_store(&app.mission_store);
                            if let Some(cur) = app.current_dir.clone() {
                                app.refresh_active_folder_mission_context(&cur);
                            }
                            app.reload_match_roster_if_open(&dir);
                            app.status_message =
                                tr!("Linked folder '%@' to mission", dir.display());
                        }
                        Err(err) => {
                            app.status_message = tr!("Could not link folder: %@", err);
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(super) fn relocate_mission_linked_folder(
        &mut self,
        mission_id: String,
        old_path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(tr!("Relocate Moved/Renamed Project Folder").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await
                && let Some(new_dir) = paths.into_iter().next()
            {
                let _ = this.update_in(cx, |app, _window, cx| {
                    match app
                        .mission_store
                        .relocate_linked_folder(&mission_id, &old_path, &new_dir)
                    {
                        Ok(()) => {
                            save_mission_store(&app.mission_store);
                            if let Some(cur) = app.current_dir.clone() {
                                app.refresh_active_folder_mission_context(&cur);
                            }
                            app.reload_match_roster_if_open(&new_dir);
                            app.status_message =
                                tr!("Relocated linked folder to '%@'", new_dir.display());
                        }
                        Err(err) => {
                            app.status_message = tr!("Could not relocate folder: %@", err);
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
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
        m.start_minute = start_minute.clamp(0, 24 * 60 - 15);
        m.end_minute = end_minute.clamp(m.start_minute + 15, 24 * 60);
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
        if let Err(err) = self.mission_store.link_folder(mission_id, &dir) {
            self.status_message = tr!("Could not link folder: %@", err);
            cx.notify();
            return;
        }
        save_mission_store(&self.mission_store);
        if let Some(m) = self.mission_store.mission(mission_id).cloned() {
            // Linking saved the mission's match setup into the folder; show it.
            self.reload_match_roster_if_open(&dir);
            let title = m.display_title();
            self.refresh_active_folder_mission_context(&dir);
            self.status_message = tr!("Linked mission '%@' to active folder", title);
        }
        cx.notify();
    }

    /// Opens the Ingest drawer pre-bound to a planned mission ("Ingest This Shoot…").
    pub(super) fn ingest_planned_mission(&mut self, mission_id: &str, cx: &mut Context<Self>) {
        if self.is_ingesting {
            self.status_message = tr!("Wait for the active ingest to finish first").to_string();
            cx.notify();
            return;
        }
        self.apply_ingest_mission(Some(mission_id.to_string()), cx);
        self.active_drawer = ActiveDrawer::Ingest;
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
            self.status_message = tr!("Deleted mission (⌘Z to undo)").to_string();
            cx.notify();
        }
    }

    pub(super) fn undo_delete_mission(&mut self, cx: &mut Context<Self>) {
        if let Some(restored) = self.planning_deleted_undo.pop() {
            let rid = restored.id.clone();
            let title = restored.display_title();
            self.mission_store.upsert_preserving_timestamp(restored);
            save_mission_store(&self.mission_store);
            self.select_mission(Some(rid), cx);
            self.status_message = tr!("Restored mission '%@'", title);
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
            self.status_message = tr!("Open a folder with photos to apply mission metadata").to_string();
            cx.notify();
            return;
        }
        let eff = m.effective_metadata_for_ingest();
        for idx in &targets {
            if let Some(entry) = self.photos.get(*idx) {
                let meta = self.metadata_map.entry(entry.path.clone()).or_default();
                if !eff.headline.trim().is_empty() {
                    meta.headline = eff.headline.clone();
                }
                if !eff.description.trim().is_empty() {
                    meta.description = eff.description.clone();
                }
                if !eff.location_created.city.trim().is_empty() {
                    meta.location_created.city = eff.location_created.city.clone();
                }
                if !eff.location_created.state.trim().is_empty() {
                    meta.location_created.state = eff.location_created.state.clone();
                }
                if !eff.location_created.country.trim().is_empty() {
                    meta.location_created.country = eff.location_created.country.clone();
                }
                if !eff.location_created.country_code.trim().is_empty() {
                    meta.location_created.country_code = eff.location_created.country_code.clone();
                }
                if !eff.location_created.sublocation.trim().is_empty() {
                    meta.location_created.sublocation = eff.location_created.sublocation.clone();
                }
                if !eff.event.trim().is_empty() {
                    meta.event = eff.event.clone();
                }
                if !eff.job_id.trim().is_empty() {
                    meta.job_id = eff.job_id.clone();
                }
                if !eff.creators.is_empty() {
                    meta.creators = eff.creators.clone();
                }
                if !eff.credit.trim().is_empty() {
                    meta.credit = eff.credit.clone();
                }
                if !eff.copyright.trim().is_empty() {
                    meta.copyright = eff.copyright.clone();
                }
                if !eff.instructions.trim().is_empty() {
                    meta.instructions = eff.instructions.clone();
                }
                if let (Some(lat), Some(lon)) = (eff.gps_latitude, eff.gps_longitude) {
                    meta.gps_latitude = Some(lat);
                    meta.gps_longitude = Some(lon);
                }
                for kw in &eff.keywords {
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
        self.status_message = if targets.len() == 1 {
            tr!("Applied mission '%@' metadata to 1 photo", m.display_title())
        } else {
            tr!(
                "Applied mission '%1$@' metadata to %2$lld photos",
                m.display_title(),
                targets.len()
            )
        };
        cx.notify();
    }

    pub(super) fn toggle_analysis_scope(
        &mut self,
        mode: ScopeMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(pos) = self.analysis_expanded_scopes.iter().position(|&m| m == mode) {
            self.analysis_expanded_scopes.remove(pos);
        } else {
            self.analysis_expanded_scopes.push(mode);
        }
        self.save_workspace_settings();
        self.refresh_analysis_render(window);
        cx.notify();
    }

    pub(super) fn move_analysis_scope(
        &mut self,
        mode: ScopeMode,
        delta: isize,
        cx: &mut Context<Self>,
    ) {
        if let Some(idx) = self.analysis_scope_order.iter().position(|&m| m == mode) {
            let new_idx = (idx as isize + delta)
                .clamp(0, self.analysis_scope_order.len().saturating_sub(1) as isize)
                as usize;
            if new_idx != idx {
                let item = self.analysis_scope_order.remove(idx);
                self.analysis_scope_order.insert(new_idx, item);
                self.save_workspace_settings();
                cx.notify();
            }
        }
    }

    pub(super) fn clear_analysis_region(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.analysis_region = None;
        self.analysis_scope_selection_bgra = None;
        self.analysis_selection_pixel_dims = None;
        if let Some(old) = self.analysis_selection_waveform.take() {
            let _ = window.drop_image(old);
        }
        if let Some(old) = self.analysis_selection_vectorscope.take() {
            let _ = window.drop_image(old);
        }
        self.close_detached_scopes_in(DetachedScopeContext::AnalysisSelection, cx);
        self.refresh_analysis_render(window);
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
            self.analysis_nearest_neighbor,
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
            let (disp_w, disp_h, disp_bgra) = if self.analysis_nearest_neighbor {
                upscale_bgra8_nearest_neighbor(&analyzed, src_w, src_h, 1280)
            } else {
                (src_w, src_h, analyzed)
            };
            if let Some(img) = bgra8_to_render_image(disp_w, disp_h, disp_bgra)
                && let Some(old) = self.analysis_rendered_image.replace(Arc::new(img))
            {
                let _ = window.drop_image(old);
            }
            self.analysis_rendered_key = Some(key);
        }

        // Keep shared detached-scope full-image source updated even when user is on another tab
        self.analysis_scope_full_bgra = Some((src_bgra.clone(), src_w, src_h));

        // Render all expanded full-image stacked scope cards
        let expanded: Vec<ScopeMode> = self.analysis_expanded_scopes.clone();
        for mode in expanded {
            let (sw, sh) = match mode {
                ScopeMode::Vectorscope | ScopeMode::Chromaticity => (220, 220),
                _ => (260, 185),
            };
            let scope_bgra = render_scope_bgra8(&src_bgra, src_w, src_h, mode, sw, sh);
            if let Some(img) = bgra8_to_render_image(sw, sh, scope_bgra)
                && let Some(old) = self.analysis_multi_scope_images.insert(mode, Arc::new(img))
            {
                let _ = window.drop_image(old);
            }
        }

        // Update selection crop + compact Waveform and Vectorscope mini-scopes
        if let Some(region) = self.analysis_region {
            let (sel_bgra, sw, sh) = crop_bgra8_region(&src_bgra, src_w, src_h, region);
            self.analysis_selection_pixel_dims = Some((sw, sh));
            self.analysis_scope_selection_bgra = Some((sel_bgra.clone(), sw, sh));
            let wf_bgra = render_scope_bgra8(&sel_bgra, sw, sh, ScopeMode::Waveform, 180, 128);
            if let Some(img) = bgra8_to_render_image(180, 128, wf_bgra)
                && let Some(old) = self.analysis_selection_waveform.replace(Arc::new(img))
            {
                let _ = window.drop_image(old);
            }
            let vec_bgra = render_scope_bgra8(&sel_bgra, sw, sh, ScopeMode::Vectorscope, 128, 128);
            if let Some(img) = bgra8_to_render_image(128, 128, vec_bgra)
                && let Some(old) = self.analysis_selection_vectorscope.replace(Arc::new(img))
            {
                let _ = window.drop_image(old);
            }
        } else {
            self.analysis_selection_pixel_dims = None;
            self.analysis_scope_selection_bgra = None;
            if let Some(old) = self.analysis_selection_waveform.take() {
                let _ = window.drop_image(old);
            }
            if let Some(old) = self.analysis_selection_vectorscope.take() {
                let _ = window.drop_image(old);
            }
        }

        // Refresh any open detached Analysis scope windows live
        self.refresh_open_detached_scopes_in(DetachedScopeContext::AnalysisFullImage, window);
        self.refresh_open_detached_scopes_in(DetachedScopeContext::AnalysisSelection, window);
    }


}
