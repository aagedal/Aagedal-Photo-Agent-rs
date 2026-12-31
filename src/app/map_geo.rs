use super::*;

impl PhotoApp {

    pub(super) fn sync_form_from_selection(&mut self) {
        let primary = self.primary_photo_path();
        self.dictation.note_form_loaded(primary, self.selected_indices.len());
        self.active_chip_popover = None;
        self.show_c2pa_force_embed_popover = false;
        self.inline_mention_cursor = 0;
        self.inline_mention_dismissed_key = None;
        if self.selected_indices.is_empty() {
            let Some(idx) = self.primary_index else {
                self.form = MetadataForm::default();
                return;
            };
            if let Some(entry) = self.photos.get(idx) {
                let meta = self
                    .metadata_map
                    .get(&entry.path)
                    .cloned()
                    .unwrap_or_default();
                self.form.load_from(&meta);
            }
            self.ensure_primary_provenance_loaded();
            return;
        }
        if self.selected_indices.len() == 1 {
            let idx = *self.selected_indices.iter().next().unwrap();
            if let Some(entry) = self.photos.get(idx) {
                let meta = self
                    .metadata_map
                    .get(&entry.path)
                    .cloned()
                    .unwrap_or_default();
                self.form.load_from(&meta);
            }
            self.ensure_primary_provenance_loaded();
        } else {
            let metas: Vec<PhotoMetadata> = self
                .selected_indices
                .iter()
                .filter_map(|&idx| self.photos.get(idx))
                .map(|e| self.metadata_map.get(&e.path).cloned().unwrap_or_default())
                .collect();
            self.form.load_from_selection(&metas);
        }
        self.sync_inspector_map_from_form();
    }

    pub(super) fn sync_inspector_map_from_form(&mut self) {
        if let (Ok(lat), Ok(lon)) = (
            self.form.gps_lat.value.trim().parse::<f64>(),
            self.form.gps_lon.value.trim().parse::<f64>(),
        ) && lat.is_finite()
            && lon.is_finite()
            && (-90.0..=90.0).contains(&lat)
            && (-180.0..=180.0).contains(&lon)
        {
            self.inspector_map_center = (clamp_lat(lat), lon);
        }
    }

    pub(super) fn form_gps_coords(&self) -> Option<(f64, f64)> {
        let lat = self.form.gps_lat.value.trim().parse::<f64>().ok()?;
        let lon = self.form.gps_lon.value.trim().parse::<f64>().ok()?;
        if lat.is_finite()
            && lon.is_finite()
            && (-90.0..=90.0).contains(&lat)
            && (-180.0..=180.0).contains(&lon)
        {
            Some((lat, lon))
        } else {
            None
        }
    }

    pub(super) fn primary_photo_gps(&self) -> Option<(f64, f64, Option<f64>)> {
        let idx = self.primary_index?;
        let entry = self.photos.get(idx)?;
        let meta = self.metadata_map.get(&entry.path);
        let tech = self.technical_map.get(&entry.path);
        let lat = meta.and_then(|m| m.gps_latitude).or_else(|| tech.and_then(|t| t.gps_latitude))?;
        let lon = meta.and_then(|m| m.gps_longitude).or_else(|| tech.and_then(|t| t.gps_longitude))?;
        let alt = meta.and_then(|m| m.gps_altitude).or_else(|| tech.and_then(|t| t.gps_altitude));
        Some((lat, lon, alt))
    }

    pub(super) fn map_center_zoom(&self, panel: MapPanelId) -> ((f64, f64), u8) {
        match panel {
            MapPanelId::Inspector => (self.inspector_map_center, self.inspector_map_zoom),
            MapPanelId::Planning => (self.planning_map_center, self.planning_map_zoom),
            MapPanelId::Analysis => (self.analysis_map_center, self.analysis_map_zoom),
        }
    }

    pub(super) fn set_map_center_zoom(&mut self, panel: MapPanelId, center: (f64, f64), zoom: u8) {
        let z = zoom.clamp(MIN_MAP_ZOOM, MAX_MAP_ZOOM);
        let c = (clamp_lat(center.0), center.1);
        match panel {
            MapPanelId::Inspector => {
                self.inspector_map_center = c;
                self.inspector_map_zoom = z;
            }
            MapPanelId::Planning => {
                self.planning_map_center = c;
                self.planning_map_zoom = z;
            }
            MapPanelId::Analysis => {
                self.analysis_map_center = c;
                self.analysis_map_zoom = z;
            }
        }
    }

    pub(super) fn map_bounds_cell(&self, panel: MapPanelId) -> Rc<Cell<Bounds<Pixels>>> {
        match panel {
            MapPanelId::Inspector => self.inspector_map_bounds.clone(),
            MapPanelId::Planning => self.planning_map_bounds.clone(),
            MapPanelId::Analysis => self.analysis_map_bounds.clone(),
        }
    }

    pub(super) fn open_url_in_browser(url: &str) {
        #[cfg(target_os = "macos")]
        let _ = std::process::Command::new("open").arg(url).spawn();
        #[cfg(not(target_os = "macos"))]
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    }

    pub(super) fn enqueue_missing_tiles(&self, tiles: Vec<(MapTileStyle, u8, u32, u32)>, cx: &mut Context<Self>) {
        let missing: Vec<(MapTileStyle, u8, u32, u32)> = tiles
            .into_iter()
            .filter(|k| !self.map_tiles.contains_key(k) && !self.map_tiles_inflight.contains(k))
            .collect();
        if missing.is_empty() {
            return;
        }
        cx.spawn(async move |this, cx| {
            let mut to_fetch = Vec::new();
            let _ = this.update(cx, |app, _cx| {
                for key in missing {
                    if !app.map_tiles.contains_key(&key) && app.map_tiles_inflight.insert(key) {
                        to_fetch.push(key);
                    }
                }
            });
            if to_fetch.is_empty() {
                return;
            }
            let fetched: Vec<((MapTileStyle, u8, u32, u32), Option<Arc<RenderImage>>)> = cx
                .background_executor()
                .spawn(async move {
                    use rayon::prelude::*;
                    to_fetch
                        .into_par_iter()
                        .map(|k| (k, fetch_map_tile(k.0, k.1, k.2, k.3).ok()))
                        .collect()
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                let mut loaded_any = false;
                for (key, img_opt) in fetched {
                    app.map_tiles_inflight.remove(&key);
                    if let Some(im) = img_opt {
                        app.map_tiles.insert(key, im);
                        app.map_tile_order.push_back(key);
                        while app.map_tile_order.len() > 256 {
                            if let Some(old_key) = app.map_tile_order.pop_front() {
                                app.map_tiles.remove(&old_key);
                            }
                        }
                        loaded_any = true;
                    }
                }
                if loaded_any {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn request_reverse_geocode(
        &mut self,
        lat: f64,
        lon: f64,
        auto_fill_planning_mission: Option<String>,
        auto_fill_inspector_loc_shown: Option<bool>,
        force: bool,
        cx: &mut Context<Self>,
    ) {
        let key = geocode_cache_key(lat, lon);
        if !force
            && let Some(cached) = self.geocode_cache.get(&key).cloned()
        {
            self.apply_geocode_callback(
                &cached,
                auto_fill_planning_mission,
                auto_fill_inspector_loc_shown,
                cx,
            );
            return;
        }
        if !self.geocode_inflight.insert(key.clone()) {
            return;
        }
        self.geocode_last_error = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { reverse_geocode(lat, lon) })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.geocode_inflight.remove(&key);
                match res {
                    Ok(geo) => {
                        app.geocode_cache.insert(key.clone(), geo.clone());
                        save_geocode_cache(&app.geocode_cache);
                        app.geocode_last_error = None;
                        app.apply_geocode_callback(
                            &geo,
                            auto_fill_planning_mission,
                            auto_fill_inspector_loc_shown,
                            cx,
                        );
                    }
                    Err(err) => {
                        app.geocode_last_error = Some(err.to_string());
                        app.status_message = tr!("Reverse geocode failed: %@", err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn apply_geocode_callback(
        &mut self,
        geo: &ReverseGeocodeResult,
        auto_fill_planning_mission: Option<String>,
        auto_fill_inspector_loc_shown: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        if let Some(mid) = auto_fill_planning_mission
            && let Some(m) = self.mission_store.mission_mut(&mid)
        {
            geo.apply_to_location(&mut m.metadata.location_created, true);
            save_mission_store(&self.mission_store);
            if self.planning_selected_mission_id.as_deref() == Some(mid.as_str()) {
                self.sync_mission_editor_buffers();
            }
            self.status_message = tr!("Geocoded mission location: %@", geo.short_label());
            cx.notify();
        }
        if let Some(to_shown) = auto_fill_inspector_loc_shown {
            self.apply_geocode_to_form(geo, to_shown, cx);
        }
    }

    pub(super) fn apply_geocode_to_form(
        &mut self,
        geo: &ReverseGeocodeResult,
        to_location_shown: bool,
        cx: &mut Context<Self>,
    ) {
        if to_location_shown {
            if !geo.sublocation.is_empty() {
                self.form.loc_shown_sublocation.set_value(&geo.sublocation);
                self.form.mark_touched(InputFieldId::LocShownSublocation);
            }
            if !geo.city.is_empty() {
                self.form.loc_shown_city.set_value(&geo.city);
                self.form.mark_touched(InputFieldId::LocShownCity);
            }
            if !geo.state.is_empty() {
                self.form.loc_shown_state.set_value(&geo.state);
                self.form.mark_touched(InputFieldId::LocShownState);
            }
            if !geo.country.is_empty() {
                self.form.loc_shown_country.set_value(&geo.country);
                self.form.mark_touched(InputFieldId::LocShownCountry);
            }
            if !geo.country_code.is_empty() {
                self.form.loc_shown_country_code.set_value(&geo.country_code);
                self.form.mark_touched(InputFieldId::LocShownCountryCode);
            }
            self.expand_loc_shown = true;
            self.status_message = tr!("Filled Location Shown: %@", geo.short_label());
        } else {
            if !geo.sublocation.is_empty() {
                self.form.loc_created_sublocation.set_value(&geo.sublocation);
                self.form.mark_touched(InputFieldId::LocCreatedSublocation);
            }
            if !geo.city.is_empty() {
                self.form.loc_created_city.set_value(&geo.city);
                self.form.mark_touched(InputFieldId::LocCreatedCity);
            }
            if !geo.state.is_empty() {
                self.form.loc_created_state.set_value(&geo.state);
                self.form.mark_touched(InputFieldId::LocCreatedState);
            }
            if !geo.country.is_empty() {
                self.form.loc_created_country.set_value(&geo.country);
                self.form.mark_touched(InputFieldId::LocCreatedCountry);
            }
            if !geo.country_code.is_empty() {
                self.form.loc_created_country_code.set_value(&geo.country_code);
                self.form.mark_touched(InputFieldId::LocCreatedCountryCode);
            }
            self.expand_loc_created = true;
            self.status_message = tr!("Filled Location Created: %@", geo.short_label());
        }
        cx.notify();
    }

    pub(super) fn apply_geocode_to_primary_photo(
        &mut self,
        geo: &ReverseGeocodeResult,
        to_location_shown: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(idx) = self.primary_index else {
            return;
        };
        let Some(entry) = self.photos.get(idx) else {
            return;
        };
        let path = entry.path.clone();
        let meta = self.metadata_map.entry(path.clone()).or_default();
        if to_location_shown {
            geo.apply_to_location(&mut meta.location_shown, true);
        } else {
            geo.apply_to_location(&mut meta.location_created, true);
        }
        let updated = meta.clone();
        let edits_opt = self.edits.get(&path).cloned();
        self.enqueue_metadata_write(path, updated, edits_opt);
        self.sync_form_from_selection();
        self.status_message = if to_location_shown {
            tr!("Saved Location Shown from reverse geocode: %@", geo.short_label())
        } else {
            tr!("Saved Location Created from reverse geocode: %@", geo.short_label())
        };
        cx.notify();
    }

    pub(super) fn request_forward_geocode(
        &mut self,
        panel: MapPanelId,
        query: String,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let q = query.trim().to_string();
        if q.is_empty() {
            return;
        }
        self.status_message = tr!("Searching map: %@…", q);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { forward_geocode(&q) })
                .await;
            let _ = this.update(cx, |app, cx| match res {
                Ok(Some(geo)) => {
                    let key = geocode_cache_key(geo.lat, geo.lon);
                    app.geocode_cache.insert(key, geo.clone());
                    save_geocode_cache(&app.geocode_cache);
                    app.set_map_center_zoom(panel, (geo.lat, geo.lon), 14);
                    match panel {
                        MapPanelId::Planning => {
                            if let Some(mid) = app.planning_selected_mission_id.clone()
                                && let Some(m) = app.mission_store.mission_mut(&mid)
                            {
                                m.metadata.gps_latitude = Some(geo.lat);
                                m.metadata.gps_longitude = Some(geo.lon);
                                geo.apply_to_location(&mut m.metadata.location_created, true);
                                save_mission_store(&app.mission_store);
                                app.sync_mission_editor_buffers();
                            }
                        }
                        MapPanelId::Inspector => {
                            app.form.gps_lat.set_value(&format!("{:.6}", geo.lat));
                            app.form.gps_lon.set_value(&format!("{:.6}", geo.lon));
                            app.form.mark_touched(InputFieldId::GpsLat);
                            app.form.mark_touched(InputFieldId::GpsLon);
                            app.apply_geocode_to_form(&geo, false, cx);
                        }
                        MapPanelId::Analysis => {
                            app.analysis_probed_coord = Some((geo.lat, geo.lon));
                        }
                    }
                    app.status_message = tr!("Located: %@", geo.short_label());
                    cx.notify();
                }
                Ok(None) => {
                    app.status_message = tr!("No matching location found").to_string();
                    cx.notify();
                }
                Err(err) => {
                    app.status_message = tr!("Map search failed: %@", err);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn handle_map_click_coord(
        &mut self,
        panel: MapPanelId,
        lat: f64,
        lon: f64,
        cx: &mut Context<Self>,
    ) {
        match panel {
            MapPanelId::Inspector => {
                self.form.gps_lat.set_value(&format!("{lat:.6}"));
                self.form.gps_lon.set_value(&format!("{lon:.6}"));
                self.form.mark_touched(InputFieldId::GpsLat);
                self.form.mark_touched(InputFieldId::GpsLon);
                self.inspector_map_center = (lat, lon);
                self.request_reverse_geocode(lat, lon, None, None, false, cx);
                cx.notify();
            }
            MapPanelId::Planning => {
                if let Some(mid) = self.planning_selected_mission_id.clone() {
                    if let Some(m) = self.mission_store.mission_mut(&mid) {
                        m.metadata.gps_latitude = Some(lat);
                        m.metadata.gps_longitude = Some(lon);
                        save_mission_store(&self.mission_store);
                    }
                    self.mission_gps_buf.set_value(&format!("{lat:.5}, {lon:.5}"));
                    self.planning_map_center = (lat, lon);
                    self.request_reverse_geocode(lat, lon, Some(mid), None, false, cx);
                    cx.notify();
                }
            }
            MapPanelId::Analysis => {
                self.analysis_probed_coord = Some((lat, lon));
                self.request_reverse_geocode(lat, lon, None, None, false, cx);
                cx.notify();
            }
        }
    }

    pub(super) fn sync_analysis_geo_for_primary(&mut self, cx: &mut Context<Self>) {
        self.analysis_hover_sample = None;
        if let Some((lat, lon, _)) = self.primary_photo_gps() {
            self.analysis_map_center = (lat, lon);
            self.analysis_probed_coord = None;
            if self.analysis_mode == AnalysisWorkspaceMode::OsintEvidence {
                self.request_reverse_geocode(lat, lon, None, None, false, cx);
            }
        }
        // Lazy SHA-256 hash for chain-of-custody verification
        if let Some(idx) = self.primary_index
            && let Some(entry) = self.photos.get(idx)
        {
            let path = entry.path.clone();
            if !self.analysis_sha256_cache.contains_key(&path)
                && self.analysis_sha256_inflight.insert(path.clone())
            {
                let p_bg = path.clone();
                cx.spawn(async move |this, cx| {
                    let hash = cx
                        .background_executor()
                        .spawn(async move {
                            sha256_file(&p_bg).ok().map(|digest| {
                                digest.iter().map(|b| format!("{b:02x}")).collect::<String>()
                            })
                        })
                        .await;
                    let _ = this.update(cx, |app, cx| {
                        app.analysis_sha256_inflight.remove(&path);
                        if let Some(h) = hash {
                            app.analysis_sha256_cache.insert(path, h);
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
        }
    }

    pub(super) fn render_interactive_map(
        &self,
        panel: MapPanelId,
        fixed_height: Option<f32>,
        pin: Option<(f64, f64)>,
        secondary_pins: &[(usize, f64, f64, String)],
        probed_pin: Option<(f64, f64)>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let ((center_lat, center_lon), zoom) = self.map_center_zoom(panel);
        let bounds_cell = self.map_bounds_cell(panel);
        let bounds = bounds_cell.get();
        let bw: f64 = f32::from(bounds.size.width).max(260.0) as f64;
        let bh: f64 = f32::from(bounds.size.height).max(fixed_height.unwrap_or(240.0)) as f64;
        let style = self.map_style;

        let tiles = visible_tiles(center_lat, center_lon, zoom, bw, bh);
        let missing_keys: Vec<(MapTileStyle, u8, u32, u32)> = tiles
            .iter()
            .map(|t| (style, t.z, t.x, t.y))
            .filter(|k| !self.map_tiles.contains_key(k) && !self.map_tiles_inflight.contains(k))
            .collect();
        if !missing_keys.is_empty() {
            self.enqueue_missing_tiles(missing_keys, cx);
        }

        let panel_tag = match panel {
            MapPanelId::Inspector => "insp",
            MapPanelId::Planning => "plan",
            MapPanelId::Analysis => "osint",
        };
        let bounds_for_canvas = bounds_cell.clone();

        let mut container = div()
            .id(SharedString::from(format!("interactive-map-{panel_tag}")))
            .relative()
            .w_full()
            .overflow_hidden()
            .rounded_md()
            .bg(rgb(0x13161c))
            .border_1()
            .border_color(rgb(BORDER_SUBTLE))
            .cursor_grab()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |app, ev: &MouseDownEvent, _window, _cx| {
                    let ((clat, clon), _) = app.map_center_zoom(panel);
                    app.map_drag = Some(MapDragState {
                        panel,
                        start_x: ev.position.x.into(),
                        start_y: ev.position.y.into(),
                        start_lat: clat,
                        start_lon: clon,
                        moved: false,
                    });
                }),
            )
            .on_scroll(cx.listener(move |app, ev: &ScrollEvent, _window, cx| {
                let dy: f32 = match ev.delta {
                    ScrollDelta::Lines(pt) => pt.y,
                    ScrollDelta::Pixels(pt) => {
                        let py: f32 = pt.y.into();
                        py / 24.0
                    }
                };
                if dy.abs() > 0.05 {
                    let ((clat, clon), cur_z) = app.map_center_zoom(panel);
                    let next_z = if dy > 0.0 {
                        (cur_z + 1).min(MAX_MAP_ZOOM)
                    } else {
                        cur_z.saturating_sub(1).max(MIN_MAP_ZOOM)
                    };
                    if next_z != cur_z {
                        app.set_map_center_zoom(panel, (clat, clon), next_z);
                        cx.notify();
                    }
                }
            }));

        if let Some(h) = fixed_height {
            container = container.h(px(h)).flex_shrink_0();
        } else {
            container = container.flex_1().h_full().min_h(px(160.0));
        }

        // Subtle offline graticule lines behind tiles
        container = container
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(div().w_full().h(px(1.0)).bg(rgba(0xffffff0c))),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(div().h_full().w(px(1.0)).bg(rgba(0xffffff0c))),
            )
            // Tile layer
            .children(tiles.into_iter().filter_map(|t| {
                let im = self.map_tiles.get(&(style, t.z, t.x, t.y))?.clone();
                Some(
                    img(im)
                        .absolute()
                        .left(px(t.left_px))
                        .top(px(t.top_px))
                        .w(px(TILE_SIZE as f32))
                        .h(px(TILE_SIZE as f32)),
                )
            }))
            // Bounds capture canvas
            .child(
                canvas(
                    move |b, _, _| {
                        bounds_for_canvas.set(b);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            );

        // Secondary pins (other geotagged photos in OSINT Analysis)
        for &(photo_idx, plat, plon, ref tip) in secondary_pins {
            let (px_x, px_y) = lat_lon_to_viewport_px(center_lat, center_lon, zoom, bw, bh, plat, plon);
            if px_x >= -12.0 && px_x <= bw + 12.0 && px_y >= -12.0 && px_y <= bh + 12.0 {
                let tip_s = tip.clone();
                container = container.child(
                    div()
                        .id(SharedString::from(format!("map-sec-pin-{panel_tag}-{photo_idx}")))
                        .absolute()
                        .left(px(px_x as f32 - 5.0))
                        .top(px(px_y as f32 - 5.0))
                        .w(px(10.0))
                        .h(px(10.0))
                        .rounded_full()
                        .bg(rgb(0x22d3ee))
                        .border_1()
                        .border_color(rgb(0x0b1016))
                        .shadow_sm()
                        .cursor_pointer()
                        .tooltip(make_tooltip(tip_s))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |app, _, window, cx| {
                            app.primary_index = Some(photo_idx);
                            app.selected_indices.clear();
                            app.selected_indices.insert(photo_idx);
                            app.sync_form_from_selection();
                            app.refresh_analysis_render(window);
                            app.sync_analysis_geo_for_primary(cx);
                            cx.notify();
                        })),
                );
            }
        }

        // Probed coordinate pin (OSINT click)
        if let Some((plat, plon)) = probed_pin {
            let (px_x, px_y) = lat_lon_to_viewport_px(center_lat, center_lon, zoom, bw, bh, plat, plon);
            if px_x >= -16.0 && px_x <= bw + 16.0 && px_y >= -16.0 && px_y <= bh + 16.0 {
                let key = geocode_cache_key(plat, plon);
                let place = self
                    .geocode_cache
                    .get(&key)
                    .map(|g| format!(" · {}", g.short_label()))
                    .unwrap_or_default();
                let tip = tr!("Probed: %1$@ (%2$@)%3$@", format!("{plat:.5}, {plon:.5}"), format_dms(plat, plon), place);
                container = container.child(
                    div()
                        .id(SharedString::from(format!("map-probe-pin-{panel_tag}")))
                        .absolute()
                        .left(px(px_x as f32 - 11.0))
                        .top(px(px_y as f32 - 21.0))
                        .w(px(22.0))
                        .h(px(22.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .tooltip(make_tooltip(tip))
                        .child(icons::icon(icons::MAP_PIN, 20.0, ACCENT_ORANGE)),
                );
            }
        }

        // Graphical Solar & Shadow Azimuth Ray Overlay on OSINT Map Canvas
        if panel == MapPanelId::Analysis
            && self.analysis_map_show_solar_rays
            && let Some((anchor_lat, anchor_lon)) = probed_pin.or(pin)
            && let Some(solar) = self.compute_active_analysis_solar_day()
        {
            let (ox, oy) =
                lat_lon_to_viewport_px(center_lat, center_lon, zoom, bw, bh, anchor_lat, anchor_lon);
            let ox_f = ox as f32;
            let oy_f = oy as f32;
            if ox_f >= -140.0
                && ox_f <= bw as f32 + 140.0
                && oy_f >= -140.0
                && oy_f <= bh as f32 + 140.0
            {
                let sun_az = solar.position.azimuth_deg;
                let shadow_az = solar.position.expected_shadow_azimuth_deg();
                let elev = solar.position.apparent_elevation_deg;
                let ray_radius = 96.0_f32;
                let sun_pts =
                    crate::analysis::compute_azimuth_ray_points((ox_f, oy_f), sun_az, ray_radius, 22);
                let shadow_pts = crate::analysis::compute_azimuth_ray_points(
                    (ox_f, oy_f),
                    shadow_az,
                    ray_radius,
                    22,
                );
                let sun_tip = sun_pts.last().copied().unwrap_or((ox_f, oy_f - ray_radius));
                let shadow_tip = shadow_pts
                    .last()
                    .copied()
                    .unwrap_or((ox_f, oy_f + ray_radius));

                // Compass ring + N/E/S/W cardinal ticks around anchor pin
                container = container
                    .child(
                        div()
                            .absolute()
                            .left(px(ox_f - ray_radius))
                            .top(px(oy_f - ray_radius))
                            .w(px(ray_radius * 2.0))
                            .h(px(ray_radius * 2.0))
                            .rounded_full()
                            .border_1()
                            .border_color(rgba(0xfbbf2438)),
                    )
                    // Sun azimuth ray (golden amber)
                    .children(sun_pts.into_iter().skip(1).enumerate().map(|(i, (rx, ry))| {
                        let sz = if i == 21 { 9.0 } else { 4.0 };
                        div()
                            .absolute()
                            .left(px(rx - sz * 0.5))
                            .top(px(ry - sz * 0.5))
                            .size(px(sz))
                            .rounded_full()
                            .bg(rgb(if elev >= 0.0 { 0xfbbf24 } else { 0xf97316 }))
                            .border_1()
                            .border_color(rgb(0x18181b))
                    }))
                    // Shadow azimuth ray (cool cyan dashed/dotted)
                    .children(
                        shadow_pts
                            .into_iter()
                            .skip(1)
                            .enumerate()
                            .filter(|(i, _)| i % 2 == 0 || *i == 21)
                            .map(|(i, (rx, ry))| {
                                let sz = if i == 21 { 8.0 } else { 3.5 };
                                div()
                                    .absolute()
                                    .left(px(rx - sz * 0.5))
                                    .top(px(ry - sz * 0.5))
                                    .size(px(sz))
                                    .rounded_full()
                                    .bg(rgb(0x38bdf8))
                                    .border_1()
                                    .border_color(rgb(0x0b1016))
                            }),
                    )
                    // Sun direction badge
                    .child(
                        div()
                            .absolute()
                            .left(px(sun_tip.0 + 6.0))
                            .top(px(sun_tip.1 - 10.0))
                            .px_1p5()
                            .py(px(1.5))
                            .rounded_sm()
                            .bg(rgba(0x18181be8))
                            .border_1()
                            .border_color(rgb(0xfbbf24))
                            .text_size(px(9.5))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(0xfde68a))
                            .whitespace_nowrap()
                            .child(tr!("Sun %1$.0f° (%2$.0f°)", sun_az, elev))
                    )
                    // Shadow direction badge
                    .child(
                        div()
                            .absolute()
                            .left(px(shadow_tip.0 + 6.0))
                            .top(px(shadow_tip.1 - 10.0))
                            .px_1p5()
                            .py(px(1.5))
                            .rounded_sm()
                            .bg(rgba(0x18181be8))
                            .border_1()
                            .border_color(rgb(0x38bdf8))
                            .text_size(px(9.5))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(0xbae6fd))
                            .whitespace_nowrap()
                            .child(tr!("Shadow %.0f°", shadow_az)),
                    );
            }
        }

        // Primary pin
        if let Some((plat, plon)) = pin {
            let (px_x, px_y) = lat_lon_to_viewport_px(center_lat, center_lon, zoom, bw, bh, plat, plon);
            if px_x >= -16.0 && px_x <= bw + 16.0 && px_y >= -16.0 && px_y <= bh + 16.0 {
                let key = geocode_cache_key(plat, plon);
                let place = self
                    .geocode_cache
                    .get(&key)
                    .map(|g| format!(" · {}", g.short_label()))
                    .unwrap_or_default();
                let tip = format!("{plat:.5}, {plon:.5} ({}){place}", format_dms(plat, plon));
                container = container.child(
                    div()
                        .id(SharedString::from(format!("map-main-pin-{panel_tag}")))
                        .absolute()
                        .left(px(px_x as f32 - 12.0))
                        .top(px(px_y as f32 - 22.0))
                        .w(px(24.0))
                        .h(px(24.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .tooltip(make_tooltip(tip))
                        .child(icons::icon(icons::MAP_PIN, 22.0, ACCENT_BLUE)),
                );
            }
        }

        // Top-right minimal icon controls stack
        let map_ctrl_btn = |id: String, icon_svg: &'static [u8], tip: String| {
            div()
                .id(SharedString::from(id))
                .w(px(22.0))
                .h(px(22.0))
                .rounded_sm()
                .bg(rgba(0x16161ad8))
                .border_1()
                .border_color(rgba(0xffffff22))
                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .tooltip(make_tooltip(tip))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(icons::icon(icon_svg, 12.0, TEXT_PRIMARY))
        };

        let open_coords = pin.or(probed_pin).unwrap_or((center_lat, center_lon));
        let zoom_in_btn = map_ctrl_btn(
            format!("map-zi-{panel_tag}"),
            icons::PLUS_SMALL,
            tr!("Zoom in").to_string(),
        )
        .on_click(cx.listener(move |app, _, _, cx| {
            let (c, z) = app.map_center_zoom(panel);
            app.set_map_center_zoom(panel, c, z.saturating_add(1));
            cx.notify();
        }));
        let zoom_out_btn = map_ctrl_btn(
            format!("map-zo-{panel_tag}"),
            icons::MINUS_SMALL,
            tr!("Zoom out").to_string(),
        )
        .on_click(cx.listener(move |app, _, _, cx| {
            let (c, z) = app.map_center_zoom(panel);
            app.set_map_center_zoom(panel, c, z.saturating_sub(1));
            cx.notify();
        }));
        let recenter_btn = map_ctrl_btn(
            format!("map-ctr-{panel_tag}"),
            icons::CROSSHAIR,
            tr!("Center on pin").to_string(),
        )
        .on_click(cx.listener(move |app, _, _, cx| {
            if let Some((plat, plon)) = pin.or(probed_pin) {
                let (_, z) = app.map_center_zoom(panel);
                app.set_map_center_zoom(panel, (plat, plon), z.max(13));
                cx.notify();
            }
        }));
        let layer_btn = map_ctrl_btn(
            format!("map-lyr-{panel_tag}"),
            icons::LAYERS,
            tr!("Map layer: %@ (click to switch Dark / Street / Satellite)", style.label()),
        )
        .on_click(cx.listener(|app, _, _, cx| {
            app.map_style = app.map_style.next();
            cx.notify();
        }));
        let ext_btn = map_ctrl_btn(
            format!("map-ext-{panel_tag}"),
            icons::EXTERNAL_LINK,
            tr!("Open coordinates in OpenStreetMap").to_string(),
        )
        .on_click(cx.listener(move |_app, _, _, _cx| {
            let url = osm_external_url(open_coords.0, open_coords.1, zoom);
            Self::open_url_in_browser(&url);
        }));

        container = container
            .child(
                div()
                    .absolute()
                    .top(px(6.0))
                    .right(px(6.0))
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .child(zoom_in_btn)
                    .child(zoom_out_btn)
                    .when(pin.is_some() || probed_pin.is_some(), |c| c.child(recenter_btn))
                    .child(layer_btn)
                    .child(ext_btn),
            )
            // Bottom-right micro attribution
            .child(
                div()
                    .id(SharedString::from(format!("map-attr-{panel_tag}")))
                    .absolute()
                    .bottom(px(4.0))
                    .right(px(6.0))
                    .px(px(4.0))
                    .py(px(1.0))
                    .rounded_sm()
                    .bg(rgba(0x14161cc8))
                    .text_size(px(8.5))
                    .text_color(rgb(TEXT_MUTED))
                    .tooltip(make_tooltip(style.attribution()))
                    .child(format!("z{zoom} · © OSM")),
            );

        container
    }

}
