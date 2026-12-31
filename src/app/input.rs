use super::*;

impl PhotoApp {
    // -------------------------------------------------------------------------
    // Input routing & Keyboard shortcuts
    // -------------------------------------------------------------------------

    pub(super) fn input_buffer_mut(&mut self, id: InputFieldId) -> Option<&mut TextFieldBuffer> {
        Some(match id {
            InputFieldId::Search => &mut self.search_input,
            InputFieldId::Headline => &mut self.form.headline,
            InputFieldId::Title => &mut self.form.title,
            InputFieldId::Description => &mut self.form.description,
            InputFieldId::ExtendedDescription => &mut self.form.extended_description,
            InputFieldId::DateCreated => &mut self.form.date_created,
            InputFieldId::Urgency => &mut self.form.urgency,
            InputFieldId::AddKeyword => &mut self.form.add_keyword,
            InputFieldId::AddPerson => &mut self.form.add_person,
            InputFieldId::Copyright => &mut self.form.copyright,
            InputFieldId::Creator => &mut self.form.creator,
            InputFieldId::RightsUsageTerms => &mut self.form.rights_usage_terms,
            InputFieldId::WebStatement => &mut self.form.web_statement,
            InputFieldId::Credit => &mut self.form.credit,
            InputFieldId::Source => &mut self.form.source,
            InputFieldId::Event => &mut self.form.event,
            InputFieldId::Instructions => &mut self.form.instructions,
            InputFieldId::JobId => &mut self.form.job_id,
            InputFieldId::CaptionWriter => &mut self.form.caption_writer,
            InputFieldId::CreatorJobTitle => &mut self.form.creator_job_title,
            InputFieldId::OrganisationInImage => &mut self.form.organisation_in_image,
            InputFieldId::DigitalImageGuid => &mut self.form.digital_image_guid,
            InputFieldId::ImageSupplierName => &mut self.form.image_supplier_name,
            InputFieldId::ImageSupplierId => &mut self.form.image_supplier_id,
            InputFieldId::ImageSupplierImageId => &mut self.form.image_supplier_image_id,
            InputFieldId::ContactEmail => &mut self.form.contact_email,
            InputFieldId::ContactPhone => &mut self.form.contact_phone,
            InputFieldId::ContactWebsite => &mut self.form.contact_website,
            InputFieldId::ContactCity => &mut self.form.contact_city,
            InputFieldId::ContactCountry => &mut self.form.contact_country,
            InputFieldId::LocCreatedSublocation => &mut self.form.loc_created_sublocation,
            InputFieldId::LocCreatedCity => &mut self.form.loc_created_city,
            InputFieldId::LocCreatedState => &mut self.form.loc_created_state,
            InputFieldId::LocCreatedCountry => &mut self.form.loc_created_country,
            InputFieldId::LocCreatedCountryCode => &mut self.form.loc_created_country_code,
            InputFieldId::LocShownSublocation => &mut self.form.loc_shown_sublocation,
            InputFieldId::LocShownCity => &mut self.form.loc_shown_city,
            InputFieldId::LocShownState => &mut self.form.loc_shown_state,
            InputFieldId::LocShownCountry => &mut self.form.loc_shown_country,
            InputFieldId::LocShownCountryCode => &mut self.form.loc_shown_country_code,
            InputFieldId::GpsLat => &mut self.form.gps_lat,
            InputFieldId::GpsLon => &mut self.form.gps_lon,
            InputFieldId::NewVarKey => &mut self.new_var_key,
            InputFieldId::NewVarValue => &mut self.new_var_value,
            InputFieldId::NewTemplateName => &mut self.new_template_name,
            InputFieldId::QuickTemplateFilter => &mut self.quick_template_query,
            InputFieldId::RenameFaceCluster(_) => &mut self.face_rename_buf,
            InputFieldId::FaceReviewName => &mut self.face_ws.queue_name_buf,
            InputFieldId::ExpandedFaceSearch => &mut self.expanded_face_search,
            InputFieldId::TeamSearch => &mut self.team_search_buf,
            InputFieldId::TeamNewName => &mut self.team_new_name,
            InputFieldId::TeamNewCode => &mut self.team_new_code,
            InputFieldId::TeamNewCategory => &mut self.team_new_category,
            InputFieldId::TeamNewOrg => &mut self.team_new_org,
            InputFieldId::TeamMemberNum => &mut self.team_member_num,
            InputFieldId::TeamMemberName => &mut self.team_member_name,
            InputFieldId::TeamMemberRole => &mut self.team_member_role,
            InputFieldId::TeamBulkImport => &mut self.team_bulk_import_buf,
            InputFieldId::RenamePattern => &mut self.rename_pattern_buf,
            InputFieldId::RenameFind => &mut self.rename_find_buf,
            InputFieldId::RenameReplace => &mut self.rename_replace_buf,
            InputFieldId::RenameStartSeq => &mut self.rename_start_seq_buf,
            InputFieldId::RenameRecipeName => &mut self.rename_recipe_name_buf,
            InputFieldId::ExportFilenamePattern => &mut self.export_filename_buf,
            InputFieldId::ExportCustomSubfolder => &mut self.export_custom_subfolder_buf,
            InputFieldId::ExportWatermarkText => &mut self.export_watermark_buf,
            InputFieldId::ExportPresetName => &mut self.export_preset_name_buf,
            InputFieldId::KeywordFilter => &mut self.keyword_filter_buf,
            InputFieldId::NewKeywordCategory => &mut self.new_kw_cat,
            InputFieldId::NewKeywordTag => &mut self.new_kw_tag,
            InputFieldId::IngestSubfolder => &mut self.ingest_subfolder_buf,
            InputFieldId::IngestRenamePattern => &mut self.ingest_rename_buf,
            InputFieldId::IngestStartSeq => &mut self.ingest_start_seq_buf,
            InputFieldId::UploadDestName => &mut self.upload_dest_name_buf,
            InputFieldId::UploadTarget => &mut self.upload_target_buf,
            InputFieldId::UploadUsername => &mut self.upload_username_buf,
            InputFieldId::UploadPassword => &mut self.upload_password_buf,
            InputFieldId::MetaFindText => &mut self.meta_find_buf,
            InputFieldId::MetaReplaceText => &mut self.meta_replace_buf,
            InputFieldId::ShiftDays => &mut self.shift_days_buf,
            InputFieldId::ShiftHours => &mut self.shift_hours_buf,
            InputFieldId::ShiftMinutes => &mut self.shift_minutes_buf,
            InputFieldId::ShiftSeconds => &mut self.shift_seconds_buf,
            InputFieldId::NewVersionName => &mut self.new_version_name_buf,
            InputFieldId::NewDevelopTemplateName => &mut self.new_develop_template_name_buf,
            InputFieldId::WatermarkLayerText => &mut self.wm_layer_text_buf,
            InputFieldId::SliderNumeric(_) => &mut self.slider_numeric_buf,
            InputFieldId::MissionTitle => &mut self.mission_title_buf,
            InputFieldId::MissionHeadline => &mut self.mission_headline_buf,
            InputFieldId::MissionDescription => &mut self.mission_desc_buf,
            InputFieldId::MissionCity => &mut self.mission_city_buf,
            InputFieldId::MissionState => &mut self.mission_state_buf,
            InputFieldId::MissionCountry => &mut self.mission_country_buf,
            InputFieldId::MissionCountryCode => &mut self.mission_country_code_buf,
            InputFieldId::MissionVenue => &mut self.mission_venue_buf,
            InputFieldId::MissionEvent => &mut self.mission_event_buf,
            InputFieldId::MissionJobId => &mut self.mission_job_id_buf,
            InputFieldId::MissionCreator => &mut self.mission_creator_buf,
            InputFieldId::MissionCredit => &mut self.mission_credit_buf,
            InputFieldId::MissionCopyright => &mut self.mission_copyright_buf,
            InputFieldId::MissionInstructions => &mut self.mission_instructions_buf,
            InputFieldId::MissionGpsCoords => &mut self.mission_gps_buf,
            InputFieldId::MissionMapSearch => &mut self.mission_map_search_buf,
            InputFieldId::MissionAddKeyword => &mut self.mission_add_kw_buf,
            InputFieldId::MissionAddPerson => &mut self.mission_add_person_buf,
            InputFieldId::MissionImportPeople => &mut self.planning_import_people_buf,
            InputFieldId::MissionImportPeopleCat => &mut self.planning_import_people_cat_buf,
            InputFieldId::FolderQuickAddPerson => &mut self.folder_quick_add_person_buf,
            InputFieldId::MissionContactName => &mut self.mission_contact_name_buf,
            InputFieldId::MissionContactRole => &mut self.mission_contact_role_buf,
            InputFieldId::MissionContactEmail => &mut self.mission_contact_email_buf,
            InputFieldId::MissionContactPhone => &mut self.mission_contact_phone_buf,
            InputFieldId::MissionNotes => &mut self.mission_notes_buf,
            InputFieldId::GpsMapSearch => &mut self.gps_map_search_buf,
            InputFieldId::AnalysisNewNote => &mut self.analysis_note_buf,
            InputFieldId::KnownPeopleSearch => &mut self.known_people_search_buf,
            InputFieldId::KnownPeopleRename => &mut self.known_people_rename_buf,
            InputFieldId::DescAssistPrompt => &mut self.desc_assist_prompt_buf,
            InputFieldId::WebImportUrl => &mut self.web_import_url_buf,
            InputFieldId::NamePrompt => &mut self.structure.name_prompt_buf,
            InputFieldId::TeamsNames(field) => return self.teams_names.buffer_mut(field),
        })
    }

    pub(super) fn is_metadata_form_field(id: InputFieldId) -> bool {
        !matches!(
            id,
            InputFieldId::Search
                | InputFieldId::NewVarKey
                | InputFieldId::NewVarValue
                | InputFieldId::NewTemplateName
                | InputFieldId::QuickTemplateFilter
                | InputFieldId::RenameFaceCluster(_)
                | InputFieldId::FaceReviewName
                | InputFieldId::ExpandedFaceSearch
                | InputFieldId::TeamSearch
                | InputFieldId::TeamNewName
                | InputFieldId::TeamNewCode
                | InputFieldId::TeamNewCategory
                | InputFieldId::TeamNewOrg
                | InputFieldId::TeamMemberNum
                | InputFieldId::TeamMemberName
                | InputFieldId::TeamMemberRole
                | InputFieldId::TeamBulkImport
                | InputFieldId::RenamePattern
                | InputFieldId::RenameFind
                | InputFieldId::RenameReplace
                | InputFieldId::RenameStartSeq
                | InputFieldId::RenameRecipeName
                | InputFieldId::ExportFilenamePattern
                | InputFieldId::ExportCustomSubfolder
                | InputFieldId::ExportWatermarkText
                | InputFieldId::ExportPresetName
                | InputFieldId::KeywordFilter
                | InputFieldId::NewKeywordCategory
                | InputFieldId::NewKeywordTag
                | InputFieldId::IngestSubfolder
                | InputFieldId::IngestRenamePattern
                | InputFieldId::IngestStartSeq
                | InputFieldId::UploadDestName
                | InputFieldId::UploadTarget
                | InputFieldId::UploadUsername
                | InputFieldId::UploadPassword
                | InputFieldId::MetaFindText
                | InputFieldId::MetaReplaceText
                | InputFieldId::ShiftDays
                | InputFieldId::ShiftHours
                | InputFieldId::ShiftMinutes
                | InputFieldId::ShiftSeconds
                | InputFieldId::NewVersionName
                | InputFieldId::NewDevelopTemplateName
                | InputFieldId::WatermarkLayerText
                | InputFieldId::SliderNumeric(_)
                | InputFieldId::MissionTitle
                | InputFieldId::MissionHeadline
                | InputFieldId::MissionDescription
                | InputFieldId::MissionCity
                | InputFieldId::MissionState
                | InputFieldId::MissionCountry
                | InputFieldId::MissionCountryCode
                | InputFieldId::MissionVenue
                | InputFieldId::MissionEvent
                | InputFieldId::MissionJobId
                | InputFieldId::MissionCreator
                | InputFieldId::MissionCredit
                | InputFieldId::MissionCopyright
                | InputFieldId::MissionInstructions
                | InputFieldId::MissionGpsCoords
                | InputFieldId::MissionMapSearch
                | InputFieldId::MissionAddKeyword
                | InputFieldId::MissionAddPerson
                | InputFieldId::MissionImportPeople
                | InputFieldId::MissionImportPeopleCat
                | InputFieldId::FolderQuickAddPerson
                | InputFieldId::MissionContactName
                | InputFieldId::MissionContactRole
                | InputFieldId::MissionContactEmail
                | InputFieldId::MissionContactPhone
                | InputFieldId::MissionNotes
                | InputFieldId::GpsMapSearch
                | InputFieldId::AnalysisNewNote
                | InputFieldId::KnownPeopleSearch
                | InputFieldId::KnownPeopleRename
                | InputFieldId::DescAssistPrompt
                | InputFieldId::WebImportUrl
                | InputFieldId::NamePrompt
                | InputFieldId::TeamsNames(_)
        )
    }

    pub(super) fn slider_current_value(&self, param: SliderParam) -> f32 {
        match param {
            SliderParam::BrushSize => self.brush_size,
            SliderParam::BrushHardness => self.brush_hardness,
            SliderParam::BrushFlow => self.brush_flow,
            _ if param.is_watermark() => self
                .selected_library_watermark()
                .map(|w| param.get_watermark(&w))
                .unwrap_or_else(|| param.default_value()),
            _ => {
                let s = self.current_edits();
                if let Some(lid) = self.selected_layer_id
                    && let Some(layer) = s.layers.iter().find(|l| l.id == lid)
                {
                    return param.get_layer(layer);
                }
                param.get(&s)
            }
        }
    }

    pub(super) fn set_slider_value(
        &mut self,
        param: SliderParam,
        val: f32,
        persist_xmp: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (min, max) = param.range();
        let clamped = val.clamp(min, max);
        match param {
            SliderParam::BrushSize => {
                self.brush_size = clamped.round();
                cx.notify();
                return;
            }
            SliderParam::BrushHardness => {
                self.brush_hardness = clamped.round();
                cx.notify();
                return;
            }
            SliderParam::BrushFlow => {
                self.brush_flow = clamped.round();
                cx.notify();
                return;
            }
            _ if param.is_watermark() => {
                if let Some(w) = self.selected_library_watermark() {
                    self.edit_library_watermark(w.id, |w| param.set_watermark(w, clamped), persist_xmp, window, cx);
                }
                return;
            }
            _ => {}
        }

        let has_valid_layer = self
            .selected_layer_id
            .is_some_and(|lid| self.current_edits().layers.iter().any(|l| l.id == lid));
        if has_valid_layer
            && let Some(lid) = self.selected_layer_id
        {
            self.update_current_edits(
                |s| {
                    if let Some(layer) = s.layers.iter_mut().find(|l| l.id == lid) {
                        param.set_layer(layer, clamped);
                    }
                },
                persist_xmp,
                window,
                cx,
            );
        } else {
            self.selected_layer_id = None;
            self.update_current_edits(|s| param.set(s, clamped), persist_xmp, window, cx);
        }
    }

    pub(super) fn is_speed_edit_active(&self) -> bool {
        self.mode == ViewMode::Edit
            && (self.speed_edit_pinned || self.speed_edit_held_key.is_some())
    }

    pub(super) fn commit_speed_edit_gesture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(prev) = self.drag_start_edits.take()
            && let Some(path) = self.editing_path.clone()
        {
            if prev != self.current_edits() {
                self.push_edit_undo(&path, prev);
                self.invalidate_preview_cache(&path, window);
                self.persist_current_edits_to_xmp();
                self.reprocess_preview(window, cx);
                return;
            }
        }
        cx.notify();
    }

    pub(super) fn apply_speed_edit_scroll(
        &mut self,
        ev: &ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.is_speed_edit_active() {
            return false;
        }
        let (dx, dy) = match ev.delta {
            ScrollDelta::Lines(pt) => (pt.x * 28.0, pt.y * 28.0),
            ScrollDelta::Pixels(pt) => (f32::from(pt.x), f32::from(pt.y)),
        };
        let delta = if dy.abs() >= dx.abs() { dy } else { dx };
        if delta.abs() < 0.01 {
            return true;
        }
        let param = self.speed_edit_param;
        let cur = self.slider_current_value(param);
        let next = compute_speed_edit_scroll_value(param, cur, delta, ev.modifiers.shift);
        if self.speed_edit_held_key.is_some() {
            self.speed_edit_hold_adjusted = true;
            if self.drag_start_edits.is_none() {
                self.drag_start_edits = Some(self.current_edits());
            }
            self.set_slider_value(param, next, false, window, cx);
        } else {
            let prev = self.current_edits();
            self.set_slider_value(param, next, true, window, cx);
            if let Some(path) = self.editing_path.clone()
                && prev != self.current_edits()
            {
                self.push_edit_undo(&path, prev);
                self.invalidate_preview_cache(&path, window);
            }
        }
        true
    }

    pub(super) fn handle_key_up(
        &mut self,
        event: &KeyUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.to_ascii_lowercase();
        if key == "space" {
            self.release_develop_space();
        }
        // Release Spacebar clip repositioning during Planning drag-creation (PR #160):
        // re-anchor start_x to the stationary edge so duration adjustment resumes smoothly.
        if key == "space"
            && let Some(ref mut create) = self.planning_create_drag
            && create.space_held
        {
            create.space_held = false;
            let min_m = self.planning_hours_mode.start_minute();
            let max_m = self.planning_hours_mode.end_minute();
            let total_m = (max_m - min_m).max(60) as f32;
            let anchor_min = if create.drag_from_left {
                create.start_minute
            } else {
                create.end_minute
            };
            let anchor_frac = ((anchor_min - min_m) as f32 / total_m).clamp(0.0, 1.0);
            create.start_x = create.origin_x + anchor_frac * create.track_width;
            cx.notify();
            return;
        }
        // Release transient D (mute develop, keep crop/redactions) and M (uncropped before) holds (PR #147/#148)
        if key == "d" && self.hold_mute_edits {
            self.hold_mute_edits = false;
            if self.mode == ViewMode::Edit {
                self.reprocess_preview(window, cx);
            } else if self.mode == ViewMode::Loupe {
                if let Some(old) = self.rendered_preview.take() {
                    let _ = window.drop_image(old);
                }
                cx.notify();
            }
            return;
        }
        if key == "m" && self.hold_show_original_uncropped {
            self.hold_show_original_uncropped = false;
            if self.mode == ViewMode::Edit {
                self.reprocess_preview(window, cx);
            } else if self.mode == ViewMode::Loupe {
                if let Some(old) = self.rendered_preview.take() {
                    let _ = window.drop_image(old);
                }
                cx.notify();
            }
            return;
        }
        let Some(held) = self.speed_edit_held_key.as_deref() else {
            return;
        };
        if held != key && key != "alt" {
            return;
        }
        let was_q = held == "q";
        let adjusted = self.speed_edit_hold_adjusted;
        self.speed_edit_held_key = None;
        self.speed_edit_drag = None;
        self.speed_edit_hold_adjusted = false;
        if adjusted {
            self.commit_speed_edit_gesture(window, cx);
        } else {
            self.drag_start_edits = None;
            if was_q && self.mode == ViewMode::Edit {
                self.speed_edit_pinned = !self.speed_edit_pinned;
                self.status_message = if self.speed_edit_pinned {
                    "Speed Edit HUD pinned — drag canvas, scroll, or tap E/C/H/S/W/B/T/Y/V/U/L/N (Shift = fine, Esc = done)".to_string()
                } else {
                    "Speed Edit HUD closed".to_string()
                };
            }
            cx.notify();
        }
    }

    pub(super) fn apply_slider_pointer(
        &mut self,
        param: SliderParam,
        bounds: Bounds<Pixels>,
        mouse_x: Pixels,
        persist_xmp: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let width: f32 = bounds.size.width.into();
        if width <= 1.0 {
            return;
        }
        let origin_x: f32 = bounds.origin.x.into();
        let x: f32 = mouse_x.into();
        let t = ((x - origin_x) / width).clamp(0.0, 1.0);
        let (min, max) = param.range();
        let val = min + t * (max - min);
        self.set_slider_value(param, val, persist_xmp, window, cx);
    }

    pub(super) fn add_mask_layer(
        &mut self,
        kind: MaskKind,
        enable_anonymizer: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cur = self.current_edits();
        if cur.layers.len() >= crate::edits::MAX_MASK_LAYERS {
            self.status_message = format!(
                "Maximum of {} Develop layers per photo reached",
                crate::edits::MAX_MASK_LAYERS
            );
            cx.notify();
            return;
        }
        let next_id = crate::layer_id::LayerId::new();
        let same_kind_count = cur.layers.iter().filter(|l| l.kind == kind).count() + 1;
        let name = format!("{} {same_kind_count}", kind.default_prefix());
        let mut layer = MaskLayer::new(next_id, kind, name.clone());
        if enable_anonymizer {
            layer.set_anonymizer(Some(crate::anonymizer::AnonymizerSettings::redact_defaults(
                crate::anonymizer::AnonymizerSettings::random_seed(),
            )));
        }
        self.update_current_edits(
            |s| {
                s.layers.push(layer);
            },
            true,
            window,
            cx,
        );
        self.selected_layer_id = Some(next_id);
        self.brush_painting = kind == MaskKind::Brush;
        self.status_message = match kind {
            MaskKind::Brush => format!(
                "{name} created — drag on photo to paint (works zoomed in, [/] size, X erase)"
            ),
            MaskKind::Global => {
                format!("{name} extra global layer created — adjust sliders or reorder in layer stack")
            }
            MaskKind::Lut => {
                format!("{name} created — pick an Adobe .cube 3D/1D LUT file")
            }
            _ => format!("{name} created — drag on photo to position mask"),
        };
        if kind == MaskKind::Lut {
            self.pick_lut_file_for_layer(next_id, window, cx);
        }
        cx.notify();
    }

    pub(super) fn pick_lut_file_for_layer(&mut self, layer_id: crate::layer_id::LayerId, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Select Adobe .cube 3D/1D LUT File".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await
                && let Some(path) = paths.into_iter().next()
            {
                let parsed_title = load_cube_lut_cached(&path).map(|lut| {
                    if !lut.title.is_empty() {
                        lut.title.clone()
                    } else {
                        path.file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("LUT")
                            .to_string()
                    }
                });
                let _ = this.update_in(cx, |app, window, cx| {
                    if let Some(title) = parsed_title {
                        let path_str = path.to_string_lossy().to_string();
                        app.update_current_edits(
                            |s| {
                                if let Some(l) = s.layers.iter_mut().find(|l| l.id == layer_id) {
                                    l.lut_path = Some(path_str.clone());
                                    l.name = title.clone();
                                    l.enabled = true;
                                }
                            },
                            true,
                            window,
                            cx,
                        );
                        app.status_message = format!("Loaded .cube LUT: {title}");
                    } else {
                        app.status_message = format!(
                            "Could not parse .cube LUT file: {}",
                            path.file_name().and_then(|s| s.to_str()).unwrap_or("file")
                        );
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(super) fn add_watermark_layer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cur = self.current_edits();
        if cur.watermarks.len() >= 4 {
            self.status_message = "Maximum of 4 Watermark layers per photo reached".to_string();
            cx.notify();
            return;
        }
        let next_id = crate::layer_id::LayerId::new();
        let default_text = if !self.default_creator.trim().is_empty() {
            format!("© {}", self.default_creator.trim())
        } else {
            "© PHOTO AGENT".to_string()
        };
        let wm = WatermarkLayer {
            id: next_id,
            name: format!("Watermark {}", cur.watermarks.len() + 1),
            enabled: true,
            text: default_text.clone(),
            image_path: None,
            position: WatermarkLayerPos::BottomRight,
            opacity: 0.72,
            scale: 0.18,
            library: None,
        };
        self.update_current_edits(
            |s| {
                s.watermarks.push(wm);
            },
            true,
            window,
            cx,
        );
        self.show_watermarks_panel = true;
        self.selected_wm_layer_id = Some(next_id);
        self.wm_layer_text_buf.set_value(default_text);
        self.status_message = format!("Added Watermark layer {next_id} (placed relative to crop)");
        cx.notify();
    }

    pub(super) fn pick_watermark_layer_logo(&mut self, wm_id: crate::layer_id::LayerId, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Select PNG Logo for Watermark Layer".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update_in(cx, |app, window, cx| {
                    let p_str = path.to_string_lossy().to_string();
                    app.update_current_edits(
                        |s| {
                            if let Some(w) = s.watermarks.iter_mut().find(|w| w.id == wm_id) {
                                w.image_path = Some(p_str.clone());
                                w.enabled = true;
                            }
                        },
                        true,
                        window,
                        cx,
                    );
                    app.status_message = format!(
                        "Loaded watermark layer logo: {}",
                        path.file_name().and_then(|s| s.to_str()).unwrap_or("logo.png")
                    );
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(super) fn sync_active_watermark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(wm_id) = self.selected_wm_layer_id else {
            return;
        };
        let txt = self.wm_layer_text_buf.value.clone();
        self.update_current_edits(
            |s| {
                if let Some(w) = s.watermarks.iter_mut().find(|w| w.id == wm_id) {
                    w.text = txt.clone();
                }
            },
            false,
            window,
            cx,
        );
    }

    pub(super) fn add_face_anonymizer_layer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.editing_path.clone() else {
            return;
        };
        let file_name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        let detections: Vec<_> = self
            .face_db
            .detections
            .iter()
            .filter(|d| d.photo_name == file_name)
            .cloned()
            .collect();
        if detections.is_empty() {
            self.add_mask_layer(MaskKind::Brush, true, window, cx);
            self.status_message =
                "No scanned faces on this photo — created Anonymizer Brush layer (drag to paint)"
                    .to_string();
            cx.notify();
            return;
        }
        let next_id = crate::layer_id::LayerId::new();
        let mut layer = MaskLayer::new(next_id, MaskKind::Brush, "Faces".to_string());
        layer.set_anonymizer(Some(crate::anonymizer::AnonymizerSettings::redact_defaults(
            crate::anonymizer::AnonymizerSettings::random_seed(),
        )));
        for det in &detections {
            // Stored boxes are tight (SwiftUI `faceRect`); cover hair and chin too.
            let b = det.bbox.portrait_padded();
            let cx_f = (b.x + b.w * 0.5).clamp(0.0, 1.0);
            let cy_f = (b.y + b.h * 0.5).clamp(0.0, 1.0);
            let r = (b.w.max(b.h) * 0.62).clamp(0.04, 0.35);
            layer.dabs.push(BrushDab {
                x: cx_f,
                y: cy_f,
                radius: r,
                hardness: 0.55,
                flow: 1.0,
                erase: false,
                stroke: 0,
                density: 1.0,
            });
        }
        self.update_current_edits(
            |s| {
                s.layers.push(layer);
            },
            true,
            window,
            cx,
        );
        self.selected_layer_id = Some(next_id);
        self.brush_painting = true;
        self.status_message = format!(
            "Created Faces anonymizer layer covering {} detected face(s)",
            detections.len()
        );
        cx.notify();
    }

    pub(super) fn delete_selected_layer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(lid) = self.selected_layer_id else {
            return;
        };
        self.delete_layer(lid, window, cx);
    }

    /// Delete layer `lid` (layer-card hover `×`, context actions, or Delete Layer). Deleting the
    /// selected layer advances selection to the adjacent remaining layer (or Global); deleting an
    /// unselected layer keeps the current selection (SwiftUI `deleteLayer(_:in:)`, PR #167).
    pub(super) fn delete_layer(&mut self, lid: crate::layer_id::LayerId, window: &mut Window, cx: &mut Context<Self>) {
        let edits = self.current_edits();
        let Some(index) = edits.layers.iter().position(|l| l.id == lid) else {
            if self.selected_layer_id == Some(lid) {
                self.selected_layer_id = None;
            }
            return;
        };
        let was_selected = self.selected_layer_id == Some(lid);
        if self.hovered_layer_card == Some(lid) {
            self.hovered_layer_card = None;
        }
        if was_selected {
            let remaining: Vec<crate::layer_id::LayerId> = edits
                .layers
                .iter()
                .filter(|l| l.id != lid)
                .map(|l| l.id)
                .collect();
            self.selected_layer_id =
                (!remaining.is_empty()).then(|| remaining[index.min(remaining.len() - 1)]);
            self.brush_painting = false;
            self.layer_canvas_dragging = false;
            self.layer_drag_start = None;
            self.edit_cursor_local = None;
        }
        self.update_current_edits(
            |s| {
                s.remove_layer_preserving_links(lid);
            },
            true,
            window,
            cx,
        );
        self.status_message = "Deleted adjustment layer".to_string();
        cx.notify();
    }

    pub(super) fn paint_brush_stroke_to(
        &mut self,
        pt: (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(lid) = self.selected_layer_id else {
            return;
        };
        let radius = (self.brush_size / 420.0).clamp(0.008, 0.28);
        let hardness = (self.brush_hardness / 100.0).clamp(0.0, 0.98);
        let flow = (self.brush_flow / 100.0).clamp(0.05, 1.0);
        let erase = self.brush_erase;

        // Convert viewport crop-relative point into full rotated image space
        let cur = self.current_edits();
        let c = cur.crop.sanitized();
        let to_full = |(vx, vy): (f32, f32)| -> (f32, f32) {
            ((c.x + vx * c.w).clamp(0.0, 1.0), (c.y + vy * c.h).clamp(0.0, 1.0))
        };
        let end = to_full(pt);
        let is_first_dab = self.layer_drag_start.is_none();
        let start = self.layer_drag_start.map(to_full).unwrap_or(end);

        let dx = end.0 - start.0;
        let dy = end.1 - start.1;
        let dist = (dx * dx + dy * dy).sqrt();
        let min_spacing = (radius * 0.25).max(0.004);
        if !is_first_dab && dist < min_spacing {
            return;
        }
        self.layer_drag_start = Some(pt);

        let step = (radius * 0.35).max(0.006);
        let steps = ((dist / step).ceil() as usize).clamp(1, 24);

        let mut new_dabs = Vec::with_capacity(steps);
        for i in 1..=steps {
            let t = i as f32 / steps as f32;
            new_dabs.push(BrushDab {
                x: start.0 + dx * t,
                y: start.1 + dy * t,
                radius,
                hardness,
                flow,
                erase,
                stroke: 0,
                density: 1.0,
            });
        }
        if dist < 1e-4 {
            new_dabs.clear();
            new_dabs.push(BrushDab {
                x: end.0,
                y: end.1,
                radius,
                hardness,
                flow,
                erase,
                stroke: 0,
                density: 1.0,
            });
        }

        self.update_current_edits(
            |s| {
                if let Some(layer) = s.layers.iter_mut().find(|l| l.id == lid) {
                    // One stroke per mouse-down (SwiftUI `BrushStroke`): its dabs share an id.
                    let last = layer.dabs.iter().map(|d| d.stroke).max().unwrap_or(0);
                    let stroke = if is_first_dab || last == 0 { last + 1 } else { last };
                    layer.dabs.extend(new_dabs.into_iter().map(|mut d| {
                        d.stroke = stroke;
                        d
                    }));
                }
            },
            false,
            window,
            cx,
        );
    }

    pub(super) fn update_shape_layer_drag(
        &mut self,
        start_vp: (f32, f32),
        cur_vp: (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(lid) = self.selected_layer_id else {
            return;
        };
        let cur = self.current_edits();
        let c = cur.crop.sanitized();
        let s_pt = (
            (c.x + start_vp.0 * c.w).clamp(0.0, 1.0),
            (c.y + start_vp.1 * c.h).clamp(0.0, 1.0),
        );
        let e_pt = (
            (c.x + cur_vp.0 * c.w).clamp(0.0, 1.0),
            (c.y + cur_vp.1 * c.h).clamp(0.0, 1.0),
        );

        self.update_current_edits(
            |s| {
                if let Some(layer) = s.layers.iter_mut().find(|l| l.id == lid) {
                    match layer.kind {
                        MaskKind::Radial => {
                            layer.cx = s_pt.0;
                            layer.cy = s_pt.1;
                            layer.rx = (e_pt.0 - s_pt.0).abs().max(0.03);
                            layer.ry = (e_pt.1 - s_pt.1).abs().max(0.03);
                        }
                        MaskKind::Box => {
                            layer.cx = (s_pt.0 + e_pt.0) * 0.5;
                            layer.cy = (s_pt.1 + e_pt.1) * 0.5;
                            layer.rx = ((e_pt.0 - s_pt.0).abs() * 0.5).max(0.02);
                            layer.ry = ((e_pt.1 - s_pt.1).abs() * 0.5).max(0.02);
                        }
                        MaskKind::Linear => {
                            layer.x0 = s_pt.0;
                            layer.y0 = s_pt.1;
                            layer.x1 = e_pt.0;
                            layer.y1 = e_pt.1;
                        }
                        MaskKind::Brush | MaskKind::AiMask | MaskKind::Global | MaskKind::Lut => {}
                    }
                }
            },
            false,
            window,
            cx,
        );
    }

    pub(super) fn metadata_tab_order(&self) -> Vec<InputFieldId> {
        let mut fields = vec![
            InputFieldId::Headline,
            InputFieldId::Description,
            InputFieldId::AddKeyword,
            InputFieldId::AddPerson,
            InputFieldId::Event,
            InputFieldId::Copyright,
            InputFieldId::Creator,
            InputFieldId::RightsUsageTerms,
        ];
        if self.expand_editorial_extra || self.mode == ViewMode::Caption {
            fields.extend([
                InputFieldId::Title,
                InputFieldId::ExtendedDescription,
                InputFieldId::DateCreated,
                InputFieldId::Urgency,
                InputFieldId::Instructions,
                InputFieldId::JobId,
                InputFieldId::CaptionWriter,
                InputFieldId::CreatorJobTitle,
                InputFieldId::OrganisationInImage,
                InputFieldId::WebStatement,
                InputFieldId::DigitalImageGuid,
                InputFieldId::ImageSupplierImageId,
            ]);
        }
        if self.expand_contact || self.mode == ViewMode::Caption {
            fields.extend([
                InputFieldId::Credit,
                InputFieldId::Source,
                InputFieldId::ContactEmail,
                InputFieldId::ContactPhone,
                InputFieldId::ContactWebsite,
                InputFieldId::ContactCity,
                InputFieldId::ContactCountry,
            ]);
        }
        if self.expand_loc_created || self.mode == ViewMode::Caption {
            fields.extend([
                InputFieldId::LocCreatedSublocation,
                InputFieldId::LocCreatedCity,
                InputFieldId::LocCreatedState,
                InputFieldId::LocCreatedCountry,
                InputFieldId::LocCreatedCountryCode,
            ]);
        }
        if self.expand_loc_shown {
            fields.extend([
                InputFieldId::LocShownSublocation,
                InputFieldId::LocShownCity,
                InputFieldId::LocShownState,
                InputFieldId::LocShownCountry,
                InputFieldId::LocShownCountryCode,
            ]);
        }
        fields.extend([InputFieldId::GpsLat, InputFieldId::GpsLon]);
        fields
    }

    pub(super) fn advance_input_tab(&mut self, current: InputFieldId, backwards: bool) {
        let groups: &[&[InputFieldId]] = &[
            &[InputFieldId::NewVarKey, InputFieldId::NewVarValue],
            &[InputFieldId::NewKeywordCategory, InputFieldId::NewKeywordTag],
            &[
                InputFieldId::TeamNewName,
                InputFieldId::TeamNewCode,
                InputFieldId::TeamNewCategory,
                InputFieldId::TeamNewOrg,
            ],
            &[
                InputFieldId::TeamMemberNum,
                InputFieldId::TeamMemberName,
                InputFieldId::TeamMemberRole,
            ],
            &[
                InputFieldId::RenamePattern,
                InputFieldId::RenameFind,
                InputFieldId::RenameReplace,
                InputFieldId::RenameStartSeq,
                InputFieldId::RenameRecipeName,
            ],
            &[
                InputFieldId::ExportFilenamePattern,
                InputFieldId::ExportCustomSubfolder,
                InputFieldId::ExportWatermarkText,
                InputFieldId::ExportPresetName,
            ],
            &[
                InputFieldId::IngestSubfolder,
                InputFieldId::IngestRenamePattern,
                InputFieldId::IngestStartSeq,
            ],
            &[
                InputFieldId::UploadDestName,
                InputFieldId::UploadTarget,
                InputFieldId::UploadUsername,
                InputFieldId::UploadPassword,
            ],
        ];
        for group in groups {
            if let Some(pos) = group.iter().position(|&id| id == current) {
                let next = if backwards {
                    if pos == 0 { group.len() - 1 } else { pos - 1 }
                } else {
                    (pos + 1) % group.len()
                };
                let next_id = group[next];
                self.active_input = Some(next_id);
                if next_id.supports_variables() {
                    self.variable_target_field = next_id;
                }
                return;
            }
        }
        let order = self.metadata_tab_order();
        if let Some(pos) = order.iter().position(|&id| id == current) {
            let next_pos = if backwards {
                if pos == 0 { order.len() - 1 } else { pos - 1 }
            } else {
                (pos + 1) % order.len()
            };
            let next_id = order[next_pos];
            self.active_input = Some(next_id);
            if next_id.supports_variables() {
                self.variable_target_field = next_id;
            }
        } else {
            self.active_input = None;
        }
    }

    pub(super) fn focus_metadata_field(&mut self, id: InputFieldId, cx: &mut Context<Self>) {
        if self.mode == ViewMode::Edit {
            self.persist_current_edits_to_xmp();
            self.mode = ViewMode::Browser;
        }
        self.show_inspector = true;
        self.active_input = Some(id);
        if id.supports_variables() {
            self.variable_target_field = id;
        }
        cx.notify();
    }

    pub(super) fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Canonical modifiers: ⌘ (Ctrl elsewhere) is `primary`; ⌃ (Super elsewhere) is `control`.
        let mods = ShortcutModifiers::from_gpui(&event.keystroke.modifiers);
        let key = event.keystroke.key.as_str();
        let key_char = event.keystroke.key_char.as_deref();

        let resolve_ctx = ResolveContext {
            ctx: self.mode.shortcut_context(),
            os: KeyOs::current(),
            is_repeat: event.is_held,
            brush_active: self.brush_context_active(),
        };

        // The dictation popover's Return (record / stop) and Esc (cancel / close).
        if self.dictation_handles_key(key, &event.keystroke.modifiers, cx) {
            return;
        }

        // Teams library / Person Names import sheets and their fields (above Match Setup,
        // which they can open over).
        if self.handle_teams_names_key(event, window, cx) {
            return;
        }

        // The Match Setup sheet takes typing and Return / Esc; ⌘ and ⌃ chords pass through.
        if self.handle_match_setup_key(key, key_char, mods.primary || mods.control, cx) {
            return;
        }

        // Caption Workspace Save & Next / Write & Next, even while a field owns input.
        if self.caption_advance_key(event, window, cx) {
            return;
        }

        // Template palette: ⌥↩ fill empty, ⇧↩ append, ⌘, manage templates.
        if self.template_palette_key(key, mods, cx) {
            return;
        }

        // Quick-Apply Template modal keyboard navigation (Up/Down/Enter/Esc while filter input is focused)
        if self.show_quick_template_modal {
            if key == "escape" {
                if self.quick_template_creating {
                    self.quick_template_creating = false;
                    self.active_input = Some(InputFieldId::QuickTemplateFilter);
                    cx.notify();
                } else {
                    self.close_quick_template_modal(cx);
                }
                return;
            }
            if !self.quick_template_creating && key == "down" {
                let len = self.filtered_quick_template_indices().len();
                if len > 0 {
                    self.quick_template_cursor = (self.quick_template_cursor + 1) % len;
                    cx.notify();
                }
                return;
            }
            if !self.quick_template_creating && key == "up" {
                let len = self.filtered_quick_template_indices().len();
                if len > 0 {
                    self.quick_template_cursor = if self.quick_template_cursor == 0 {
                        len - 1
                    } else {
                        self.quick_template_cursor - 1
                    };
                    cx.notify();
                }
                return;
            }
        }

        // Planning Spacebar repositioning during clip drag-creation (PR #160) & 350ms post-drag grace window (PR #161).
        // Only bare Space (no Cmd/Ctrl/Alt modifiers) when no text input is focused.
        if key == "space"
            && self.active_input.is_none()
            && !mods.primary
            && !mods.alt
            && !mods.control
        {
            if let Some(ref mut create) = self.planning_create_drag {
                if !create.space_held {
                    create.space_held = true;
                    create.move_origin_x = create.last_x;
                    create.move_origin_start_minute = create.start_minute;
                    create.move_duration_minutes =
                        (create.end_minute - create.start_minute).max(15);
                    create.active = true;
                    cx.notify();
                }
                return;
            }
            if let Some(until) = self.planning_post_drag_space_suppress_until {
                if Instant::now() <= until {
                    return;
                }
                self.planning_post_drag_space_suppress_until = None;
            }
        }

        // Route typing to the active text input if one is focused
        if let Some(field_id) = self.active_input {
            // Face name fields: suggestion arrows, Return and Escape (`face_grid_keys`).
            if self.face_name_field_key(field_id, key, mods, window, cx) {
                return;
            }
            // Esc dismisses the missing-list mention hint early without unfocusing (PR #169).
            if key == "escape"
                && !mods.primary
                && !mods.alt
                && !event.keystroke.modifiers.control
                && self.dismiss_visible_inline_mention_hint(field_id, cx)
            {
                return;
            }
            // Inline `@person` / `#keyword` suggestion keyboard navigation (PR #163–#165)
            if !mods.primary
                && !mods.alt
                && !event.keystroke.modifiers.control
                && let Some((mention_field, mention_query, mention_matches)) =
                    self.active_inline_mention_state()
                && mention_field == field_id
            {
                let count = mention_matches.len();
                let clamped_idx = self.inline_mention_cursor.min(count.saturating_sub(1));
                match key {
                    "down" => {
                        self.inline_mention_cursor = (clamped_idx + 1) % count;
                        cx.notify();
                        return;
                    }
                    "up" => {
                        self.inline_mention_cursor = if clamped_idx == 0 {
                            count - 1
                        } else {
                            clamped_idx - 1
                        };
                        cx.notify();
                        return;
                    }
                    "right" | "escape" => {
                        self.inline_mention_dismissed_key =
                            Some((field_id, mention_query.start_byte, mention_query.query));
                        self.inline_mention_cursor = 0;
                        cx.notify();
                        return;
                    }
                    "space" => {
                        // Space immediately inserts the highlighted row, even on a bare `@` / `#`
                        // (SwiftUI f4486458); → keeps the literal trigger instead.
                        let picked = mention_matches[clamped_idx].clone();
                        self.apply_inline_mention(
                            field_id,
                            &mention_query,
                            &picked,
                            InlineMentionConfirmAction::Space,
                            cx,
                        );
                        return;
                    }
                    // Single-line Headline: Shift-Return inserts nothing while suggesting.
                    "enter" if mods.shift && field_id == InputFieldId::Headline => return,
                    "enter" if !mods.shift => {
                        let picked = mention_matches[clamped_idx].clone();
                        self.apply_inline_mention(
                            field_id,
                            &mention_query,
                            &picked,
                            InlineMentionConfirmAction::Enter,
                            cx,
                        );
                        return;
                    }
                    "tab" if !mods.shift => {
                        let picked = mention_matches[clamped_idx].clone();
                        self.apply_inline_mention(
                            field_id,
                            &mention_query,
                            &picked,
                            InlineMentionConfirmAction::Tab,
                            cx,
                        );
                        return;
                    }
                    _ => {}
                }
            }

            let old_text = self
                .input_buffer_mut(field_id)
                .map(|b| b.value.clone())
                .unwrap_or_default();
            let clip = cx.read_from_clipboard().and_then(|c| c.text());
            let mut to_write_clip = None;
            let action = if let Some(buf) = self.input_buffer_mut(field_id) {
                buf.handle_key(event, clip, |item| {
                    to_write_clip = Some(item);
                })
            } else {
                TextKeyAction::Ignored
            };
            if let Some(item) = to_write_clip {
                cx.write_to_clipboard(item);
            }

            match action {
                TextKeyAction::Changed => {
                    if Self::is_metadata_form_field(field_id) {
                        self.form.mark_touched(field_id);
                        let new_text = self
                            .input_buffer_mut(field_id)
                            .map(|b| b.value.clone())
                            .unwrap_or_default();
                        self.track_provenance_for_form_edit(field_id, &old_text, &new_text);
                        if Self::is_inline_mention_field(field_id) {
                            self.inline_mention_cursor = 0;
                            self.inline_mention_dismissed_key = None;
                        }
                        // Live Photo Mechanic `\code\` expansion when typing closing `\` delimiter
                        if matches!(
                            field_id,
                            InputFieldId::Headline
                                | InputFieldId::Title
                                | InputFieldId::Description
                                | InputFieldId::ExtendedDescription
                                | InputFieldId::Instructions
                                | InputFieldId::AddKeyword
                                | InputFieldId::AddPerson
                        ) && key_char == Some("\\")
                            && (!self.code_replacements.is_empty()
                                || !self.team_store.teams.is_empty())
                        {
                            let codes = self.code_replacements.clone();
                            let teams = self.team_store.clone();
                            if let Some(buf) = self.input_buffer_mut(field_id) {
                                let step1 = crate::templates::expand_code_replacements(
                                    &buf.value, &codes, "\\",
                                );
                                let expanded = teams.expand_inline_codes(&step1);
                                if expanded != buf.value {
                                    buf.set_value(expanded);
                                }
                            }
                        }
                    } else if field_id == InputFieldId::QuickTemplateFilter {
                        self.quick_template_cursor = 0;
                    } else if field_id == InputFieldId::Search {
                        self.prune_selection_to_visible(window);
                    } else if matches!(
                        field_id,
                        InputFieldId::RenamePattern
                            | InputFieldId::RenameFind
                            | InputFieldId::RenameReplace
                            | InputFieldId::RenameStartSeq
                    ) {
                        self.sync_rename_recipe_from_inputs();
                        self.rename_plan_dirty = true;
                    } else if matches!(
                        field_id,
                        InputFieldId::ExportFilenamePattern
                            | InputFieldId::ExportCustomSubfolder
                            | InputFieldId::ExportWatermarkText
                    ) {
                        self.sync_export_preset_from_inputs();
                    } else if matches!(
                        field_id,
                        InputFieldId::IngestSubfolder
                            | InputFieldId::IngestRenamePattern
                            | InputFieldId::IngestStartSeq
                    ) {
                        self.sync_ingest_from_inputs();
                    } else if field_id == InputFieldId::WatermarkLayerText {
                        self.sync_active_watermark_text(window, cx);
                    } else if matches!(
                        field_id,
                        InputFieldId::MissionTitle
                            | InputFieldId::MissionHeadline
                            | InputFieldId::MissionDescription
                            | InputFieldId::MissionCity
                            | InputFieldId::MissionState
                            | InputFieldId::MissionCountry
                            | InputFieldId::MissionCountryCode
                            | InputFieldId::MissionVenue
                            | InputFieldId::MissionEvent
                            | InputFieldId::MissionJobId
                            | InputFieldId::MissionCreator
                            | InputFieldId::MissionCredit
                            | InputFieldId::MissionCopyright
                            | InputFieldId::MissionInstructions
                            | InputFieldId::MissionGpsCoords
                            | InputFieldId::MissionContactName
                            | InputFieldId::MissionContactRole
                            | InputFieldId::MissionContactEmail
                            | InputFieldId::MissionContactPhone
                            | InputFieldId::MissionNotes
                    ) {
                        self.commit_mission_editor_buffers(field_id);
                    }
                    cx.notify();
                }
                TextKeyAction::CursorMoved => {
                    cx.notify();
                }
                TextKeyAction::Cancel => {
                    self.active_input = None;
                    self.slider_numeric_param = None;
                    cx.notify();
                }
                TextKeyAction::Submit => {
                    self.handle_input_submit(field_id, window, cx);
                }
                TextKeyAction::SubmitAndNext { expand_vars } => {
                    if Self::is_metadata_form_field(field_id) {
                        self.save_and_next(expand_vars, window, cx);
                    } else {
                        self.handle_input_submit(field_id, window, cx);
                    }
                }
                TextKeyAction::Tab(backwards) => {
                    self.advance_input_tab(field_id, backwards);
                    cx.notify();
                }
                TextKeyAction::Ignored => {
                    // ⌘ and ⌃ chords the field doesn't use still run their command, as a
                    // native menu key equivalent would (culling and bare keys never do).
                    let typing_action = crate::shortcuts::resolve_key_while_typing(
                        key,
                        key_char,
                        mods,
                        resolve_ctx,
                        cx.global::<Keymap>().profile(),
                    );
                    match typing_action {
                        Some(action) => self.perform_shortcut_action(action, window, cx),
                        None => {
                            self.key_unhandled = !crate::shortcuts::profile_knows(
                                key,
                                mods,
                                cx.global::<Keymap>().profile(),
                            )
                        }
                    }
                }
            }
            if Self::is_inline_mention_field(field_id) && self.active_input == Some(field_id) {
                self.sync_inline_mention_hint(cx);
            }
            return;
        }

        // Planning clip delete confirmation dialog (Enter confirms, Esc cancels)
        if self.planning_confirm_delete_id.is_some() {
            if key == "escape" {
                self.planning_confirm_delete_id = None;
                cx.notify();
            } else if key == "enter" || key == "return" {
                if let Some(mid) = self.planning_confirm_delete_id.take() {
                    self.delete_mission_with_undo(&mid, cx);
                }
            }
            return;
        }

        // If shortcuts cheatsheet modal is open, Esc / ? / H closes it
        if self.show_raw_metadata_modal {
            if key == "escape" {
                self.show_raw_metadata_modal = false;
                cx.notify();
            }
            return;
        }
        if self.show_shortcuts_help {
            if key == "escape"
                || key_char == Some("?")
                || key.eq_ignore_ascii_case("h")
                || (mods.primary && key == "/")
            {
                self.show_shortcuts_help = false;
                cx.notify();
            }
            return;
        }

        // Feature key layers (face review, Match Setup…), before workspace keys and the profile.
        if !self.context_key_layers.is_empty() {
            let press = super::commands::KeyPress {
                chord: crate::keyboard::KeyChord::new(
                    &crate::keyboard::chord::swift_key_from_gpui(key),
                    mods.to_key_mods(),
                ),
                key_char: key_char.map(str::to_string),
                is_repeat: event.is_held,
            };
            if self.dispatch_context_key_layers(&press, window, cx) {
                return;
            }
        }

        // Speed Edit in Edit mode: zero-conflict hold-keys (Q/Y/L/N or Alt+letter) and pinned HUD
        if self.mode == ViewMode::Edit
            && self.active_drawer == ActiveDrawer::None
            && !self.show_crop_panel
            && !self.wb_eyedropper_active
            && self.context_menu.is_none()
        {
            let k_low = key.to_ascii_lowercase();
            if self.speed_edit_pinned && !mods.primary && !mods.alt && !mods.control {
                if k_low == "q" {
                    self.speed_edit_pinned = false;
                    self.speed_edit_drag = None;
                    self.status_message = "Speed Edit HUD closed".to_string();
                    cx.notify();
                    return;
                }
                if k_low == "0" {
                    let param = self.speed_edit_param;
                    let def = param.default_value();
                    let prev = self.current_edits();
                    self.set_slider_value(param, def, true, window, cx);
                    if let Some(path) = self.editing_path.clone()
                        && prev != self.current_edits()
                    {
                        self.push_edit_undo(&path, prev);
                        self.invalidate_preview_cache(&path, window);
                    }
                    self.status_message = format!("Speed Edit: reset {}", param.label());
                    cx.notify();
                    return;
                }
                if k_low == "left" || k_low == "right" {
                    let param = self.speed_edit_param;
                    let (min, max) = param.range();
                    let frac = if mods.shift { 0.0025 } else { 0.01 };
                    let step = (max - min) * frac * if k_low == "right" { 1.0 } else { -1.0 };
                    let cur = self.slider_current_value(param);
                    let prev = self.current_edits();
                    self.set_slider_value(param, cur + step, true, window, cx);
                    if let Some(path) = self.editing_path.clone()
                        && prev != self.current_edits()
                    {
                        self.push_edit_undo(&path, prev);
                        self.invalidate_preview_cache(&path, window);
                    }
                    return;
                }
                if !mods.shift
                    && let Some(param) = speed_edit_pinned_param(&k_low)
                {
                    self.speed_edit_param = param;
                    self.speed_edit_drag = None;
                    self.status_message = format!(
                        "Speed Edit: {} ({}) — drag canvas or scroll (Shift = fine)",
                        param.label(),
                        param.format_value(self.slider_current_value(param))
                    );
                    cx.notify();
                    return;
                }
            } else if let Some(param) = speed_edit_hold_param(&k_low, mods) {
                if self.speed_edit_held_key.as_deref() != Some(k_low.as_str()) {
                    self.speed_edit_held_key = Some(k_low);
                    self.speed_edit_param = param;
                    self.speed_edit_hold_adjusted = false;
                    self.speed_edit_drag = None;
                    self.drag_start_edits = Some(self.current_edits());
                    cx.notify();
                }
                return;
            }
        }

        // Transient hold-`D` (mute develop adjustments, keep crop/redactions) and hold-`M`
        // (full unedited, uncropped original) previews in Loupe & Develop (PR #147 & #148).
        if matches!(self.mode, ViewMode::Loupe | ViewMode::Edit)
            && !mods.primary
            && !mods.control
            && !mods.alt
            && !mods.shift
            && !self.is_speed_edit_active()
        {
            let k_low = key.to_ascii_lowercase();
            if k_low == "d" {
                if !self.hold_mute_edits {
                    self.hold_mute_edits = true;
                    self.hold_show_original_uncropped = false;
                    if self.mode == ViewMode::Edit {
                        self.reprocess_preview(window, cx);
                    } else if let Some(idx) = self.primary_index {
                        self.ensure_loupe_and_neighbors_loaded(idx, window, cx);
                        cx.notify();
                    }
                }
                return;
            }
            if k_low == "m" {
                if !self.hold_show_original_uncropped {
                    self.hold_show_original_uncropped = true;
                    self.hold_mute_edits = false;
                    if self.mode == ViewMode::Edit {
                        self.reprocess_preview(window, cx);
                    } else if let Some(idx) = self.primary_index {
                        self.ensure_loupe_and_neighbors_loaded(idx, window, cx);
                        cx.notify();
                    }
                }
                return;
            }
        }

        let Some(action) =
            resolve_key(key, key_char, mods, resolve_ctx, cx.global::<Keymap>().profile())
        else {
            // A profile chord suppressed here (hidden selection, Develop override) is still
            // consumed, so its menu item can't run it; only unknown chords reach the menu bar.
            self.key_unhandled =
                !crate::shortcuts::profile_knows(key, mods, cx.global::<Keymap>().profile());
            return;
        };

        if action != ShortcutAction::Escape && self.context_menu.is_some() {
            self.context_menu = None;
        }
        self.perform_shortcut_action(action, window, cx);
    }

    /// Runs a resolved shortcut. Key presses and menu items both end here.
    pub(super) fn perform_shortcut_action(
        &mut self,
        action: ShortcutAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A loupe opened on a multi-selection acts on the photo on screen (SwiftUI full screen).
        if self.loupe_scoped_action(action, window, cx) {
            return;
        }
        // Block image navigation while actively dragging a Develop slider, curve, crop, speed-edit, or mask handle (PR #154)
        let is_actively_dragging_edit_control = self.active_drag.is_some()
            || self.tone_curve_drag.is_some()
            || self.crop_drag_kind.is_some()
            || self.speed_edit_drag.is_some()
            || self.layer_canvas_dragging;

        match action {
            ShortcutAction::NavLeft { extend } => {
                if !is_actively_dragging_edit_control {
                    self.select_relative(-1, extend, window, cx);
                }
            }
            ShortcutAction::NavRight { extend } => {
                if !is_actively_dragging_edit_control {
                    self.select_relative(1, extend, window, cx);
                }
            }
            ShortcutAction::NavUp { extend } => {
                if !is_actively_dragging_edit_control {
                    let step = if self.mode == ViewMode::Browser {
                        -(self.grid_columns() as isize)
                    } else {
                        -1
                    };
                    self.select_relative(step, extend, window, cx);
                }
            }
            ShortcutAction::NavDown { extend } => {
                if !is_actively_dragging_edit_control {
                    let step = if self.mode == ViewMode::Browser {
                        self.grid_columns() as isize
                    } else {
                        1
                    };
                    self.select_relative(step, extend, window, cx);
                }
            }
            ShortcutAction::NavFirst => {
                if !is_actively_dragging_edit_control {
                    self.select_edge(false, window, cx);
                }
            }
            ShortcutAction::NavLast => {
                if !is_actively_dragging_edit_control {
                    self.select_edge(true, window, cx);
                }
            }
            ShortcutAction::SelectAll => {
                if self.mode == ViewMode::Browser {
                    self.select_all_visible(window, cx);
                }
            }
            ShortcutAction::DeselectOthers => self.deselect_others(window, cx),

            ShortcutAction::ToggleLoupe => match self.mode {
                ViewMode::Browser
                | ViewMode::Compare
                | ViewMode::Caption
                | ViewMode::Faces
                | ViewMode::KnownPeople
                | ViewMode::Edit
                | ViewMode::Planning
                | ViewMode::Deliver
                | ViewMode::Analysis => {
                    if let Some(idx) = self.active_selected_photo_index() {
                        self.open_in_loupe(idx, window, cx);
                    }
                }
                ViewMode::Loupe => {
                    self.exit_loupe_to_browser(window, cx);
                }
            },
            ShortcutAction::OpenCaption => {
                if self.mode == ViewMode::Caption {
                    self.maybe_auto_save_dirty_form(cx);
                    self.set_main_view_mode(ViewMode::Browser);
                    self.reset_zoom_pan();
                    cx.notify();
                } else if let Some(idx) = self.active_selected_photo_index() {
                    self.open_in_caption(idx, window, cx);
                }
            }
            ShortcutAction::OpenEdit => {
                if let Some(idx) = self.active_selected_photo_index() {
                    self.reset_zoom_pan();
                    self.open_in_editor(idx, window, cx);
                }
            }
            ShortcutAction::OpenBrowser => {
                self.exit_loupe_fullscreen_if_needed(window);
                if self.mode == ViewMode::Edit {
                    self.persist_current_edits_to_xmp();
                } else {
                    self.maybe_auto_save_dirty_form(cx);
                }
                self.close_detached_scopes_if_leaving(ViewMode::Browser, cx);
                self.set_main_view_mode(ViewMode::Browser);
                self.reset_zoom_pan();
                cx.notify();
            }
            ShortcutAction::ToggleCompare => {
                if self.mode == ViewMode::Compare {
                    self.set_main_view_mode(ViewMode::Browser);
                    self.reset_zoom_pan();
                    cx.notify();
                } else {
                    self.open_in_compare(window, cx);
                }
            }
            ShortcutAction::SwapCompareCandidate => self.swap_compare_candidate(cx),
            ShortcutAction::Escape => {
                if self.conflict_review_snapshot.is_some() {
                    self.close_conflict_review(cx);
                } else if self.confirm_quit_while_busy {
                    self.confirm_quit_while_busy = false;
                    self.status_message = "Quit cancelled — background work continues".to_string();
                    cx.notify();
                } else if self.toolbar_popover != ToolbarPopover::None {
                    self.toolbar_popover = ToolbarPopover::None;
                    cx.notify();
                } else if self.context_menu.take().is_some() {
                    cx.notify();
                } else if self.active_drawer != ActiveDrawer::None {
                    self.active_drawer = ActiveDrawer::None;
                    cx.notify();
                } else if self.wb_eyedropper_active {
                    self.wb_eyedropper_active = false;
                    self.status_message = "Cancelled WB Eyedropper".to_string();
                    cx.notify();
                } else if self.speed_edit_pinned && self.mode == ViewMode::Edit {
                    self.speed_edit_pinned = false;
                    self.speed_edit_drag = None;
                    self.status_message = "Speed Edit HUD closed".to_string();
                    cx.notify();
                } else if self.manual_face_draw_mode {
                    self.manual_face_draw_mode = false;
                    self.manual_face_drag_start = None;
                    self.manual_face_drag_curr = None;
                    cx.notify();
                } else if self.show_crop_panel && self.mode == ViewMode::Edit {
                    self.show_crop_panel = false;
                    self.crop_drag_kind = None;
                    self.reprocess_preview(window, cx);
                } else if self.ai_box_drag_start.is_some() {
                    self.ai_box_drag_start = None;
                    self.ai_box_drag_start_px = None;
                    self.ai_box_drag_curr = None;
                    cx.notify();
                } else if self.brush_painting {
                    self.brush_painting = false;
                    self.layer_canvas_dragging = false;
                    self.layer_drag_start = None;
                    self.status_message = "Exited Brush Painting mode".to_string();
                    cx.notify();
                } else if self.selected_layer_id.is_some() && self.mode == ViewMode::Edit {
                    self.selected_layer_id = None;
                    self.show_mask_overlay = false;
                    self.reprocess_preview(window, cx);
                } else if self.mode == ViewMode::Faces && self.face_move_picker_open {
                    self.face_move_picker_open = false;
                    cx.notify();
                } else if self.mode == ViewMode::Faces && self.expanded_face_cluster.is_some() {
                    self.expanded_face_cluster = None;
                    self.selected_face_detections.clear();
                    cx.notify();
                } else if self.mode == ViewMode::Analysis && self.analysis_region.is_some() {
                    self.clear_analysis_region(window, cx);
                } else if self.zoom_level > 1.05 {
                    self.reset_zoom_pan();
                    self.status_message = "Zoom: Fit".to_string();
                    cx.notify();
                } else if self.mode == ViewMode::Loupe {
                    self.exit_loupe_to_browser(window, cx);
                } else if !matches!(
                    self.mode,
                    ViewMode::Browser | ViewMode::Planning | ViewMode::Deliver
                ) {
                    // Planning and Deliver are workspaces of their own: Esc stays there.
                    if self.mode == ViewMode::Edit {
                        self.persist_current_edits_to_xmp();
                    } else {
                        self.maybe_auto_save_dirty_form(cx);
                    }
                    self.close_detached_scopes_if_leaving(ViewMode::Browser, cx);
                    self.set_main_view_mode(ViewMode::Browser);
                    cx.notify();
                }
            }

            ShortcutAction::SetRating(r) => self.set_rating_for_selection(r, window, cx),
            ShortcutAction::SetColor(c) => self.set_color_for_selection(c, window, cx),
            ShortcutAction::ToggleRejectFlag => self.toggle_reject_for_selection(window, cx),
            ShortcutAction::FilterMinRating(r) => {
                self.star_filter_mode = StarFilterMode::AtLeast;
                self.filter_min_rating = if r == 0 || self.filter_min_rating == r {
                    0
                } else {
                    r
                };
                self.prune_selection_to_visible(window);
                self.status_message = if self.filter_min_rating == 0 {
                    "Cleared star rating filter".to_string()
                } else {
                    format!("Filtering: {}+ stars", self.filter_min_rating)
                };
                cx.notify();
            }
            ShortcutAction::FilterColor(c) => {
                if !self.filter_colors.remove(&c) {
                    self.filter_colors.insert(c);
                }
                self.prune_selection_to_visible(window);
                self.status_message = if self.filter_colors.is_empty() {
                    "Cleared color label filter".to_string()
                } else {
                    let names: Vec<&str> = self
                        .filter_colors
                        .iter()
                        .map(|col| col.display_name())
                        .collect();
                    format!("Filtering by color: {}", names.join(", "))
                };
                cx.notify();
            }
            ShortcutAction::ClearFilters => {
                self.clear_all_filters(cx);
            }
            ShortcutAction::ToggleAutoAdvance => {
                self.auto_advance = !self.auto_advance;
                self.save_workspace_settings();
                self.status_message = if self.auto_advance {
                    "Auto-Advance ON: rating/labeling jumps to next photo".to_string()
                } else {
                    "Auto-Advance OFF".to_string()
                };
                cx.notify();
            }
            ShortcutAction::TrashSelection => {
                if self.mode == ViewMode::Planning {
                    if let Some(mid) = self.planning_selected_mission_id.clone() {
                        self.delete_mission_with_undo(&mid, cx);
                    }
                } else if self.mode == ViewMode::Faces && !self.selected_face_detections.is_empty() {
                    // Selected faces: confirm, then delete them from the face data (not photos).
                    self.confirm_delete_selected_faces(window, cx);
                } else if self.mode == ViewMode::Compare
                    && self.compare_sub_mode == CompareSubMode::MultiFrame
                    && let Some(idx) = self.primary_index
                {
                    self.eliminate_burst_frame(idx, window, cx);
                } else {
                    self.trash_selection(window, cx);
                }
            }
            ShortcutAction::Undo => {
                if self.mode == ViewMode::Edit {
                    self.undo_edit(window, cx);
                } else if self.mode == ViewMode::Planning && !self.planning_deleted_undo.is_empty() {
                    self.undo_delete_mission(cx);
                } else if self.mode == ViewMode::Compare
                    && self.compare_sub_mode == CompareSubMode::MultiFrame
                    && !self.compare_eliminated_stack.is_empty()
                {
                    self.undo_eliminate_burst_frame(window, cx);
                } else {
                    self.undo_browser_action(window, cx);
                }
            }
            ShortcutAction::Redo => {
                if self.mode == ViewMode::Edit {
                    self.redo_edit(window, cx);
                } else {
                    self.redo_browser_action(cx);
                }
            }

            ShortcutAction::Save => self.write_all_pending(window, cx),
            ShortcutAction::SaveAndExpandVariables => {
                self.apply_form_to_selection(true, cx);
            }
            ShortcutAction::CopyMetadata => {
                self.copied_metadata = Some(self.form.to_snapshot_metadata());
                self.status_message = "Copied IPTC metadata (Cmd/Ctrl+V to paste)".to_string();
                cx.notify();
            }
            ShortcutAction::CopyPreviousMetadata => self.copy_previous_photo_metadata(cx),
            ShortcutAction::CopyPreviousPeopleOnly => self.copy_previous_people_only(cx),
            ShortcutAction::FixNextMetadataIssue => self.jump_to_next_metadata_issue(window, cx),
            ShortcutAction::CopyImagePaths => self.copy_selected_image_paths(false, cx),
            ShortcutAction::PasteMetadata => {
                self.paste_copied_metadata_to_selection(cx);
            }
            ShortcutAction::CopyEdits => self.copy_edits_from_selection(cx),
            ShortcutAction::PasteEdits => self.paste_edits_to_selection(window, cx),
            ShortcutAction::FocusSearch => {
                self.active_input = Some(InputFieldId::Search);
                cx.notify();
            }
            ShortcutAction::FocusHeadline => self.focus_metadata_field(InputFieldId::Headline, cx),
            ShortcutAction::FocusAddKeyword => {
                self.focus_metadata_field(InputFieldId::AddKeyword, cx);
            }
            ShortcutAction::FocusAddPerson => {
                self.focus_metadata_field(InputFieldId::AddPerson, cx);
            }
            ShortcutAction::ToggleTemplatesDrawer => {
                self.active_drawer = if self.active_drawer == ActiveDrawer::Templates {
                    ActiveDrawer::None
                } else {
                    ActiveDrawer::Templates
                };
                cx.notify();
            }
            ShortcutAction::ToggleVariablesDrawer => {
                self.active_drawer = if self.active_drawer == ActiveDrawer::Variables {
                    ActiveDrawer::None
                } else {
                    ActiveDrawer::Variables
                };
                cx.notify();
            }
            ShortcutAction::ToggleKeywordsDrawer => {
                self.active_drawer = if self.active_drawer == ActiveDrawer::Keywords {
                    ActiveDrawer::None
                } else {
                    ActiveDrawer::Keywords
                };
                cx.notify();
            }
            ShortcutAction::ToggleTeamsDrawer => {
                self.active_drawer = if self.active_drawer == ActiveDrawer::Teams {
                    ActiveDrawer::None
                } else {
                    ActiveDrawer::Teams
                };
                cx.notify();
            }
            ShortcutAction::ToggleMetadataToolsDrawer => {
                self.active_drawer = if self.active_drawer == ActiveDrawer::MetadataTools {
                    ActiveDrawer::None
                } else {
                    ActiveDrawer::MetadataTools
                };
                cx.notify();
            }
            ShortcutAction::ToggleRenameDrawer => {
                self.active_drawer = if self.active_drawer == ActiveDrawer::Rename {
                    ActiveDrawer::None
                } else {
                    self.rename_plan_dirty = true;
                    ActiveDrawer::Rename
                };
                cx.notify();
            }
            ShortcutAction::ToggleExportDrawer => {
                self.active_drawer = if self.active_drawer == ActiveDrawer::Export {
                    ActiveDrawer::None
                } else {
                    ActiveDrawer::Export
                };
                cx.notify();
            }
            ShortcutAction::ToggleIngestDrawer => {
                self.active_drawer = if self.active_drawer == ActiveDrawer::Ingest {
                    ActiveDrawer::None
                } else {
                    ActiveDrawer::Ingest
                };
                cx.notify();
            }
            ShortcutAction::ToggleUploadDrawer => {
                self.active_drawer = if self.active_drawer == ActiveDrawer::Upload {
                    ActiveDrawer::None
                } else {
                    ActiveDrawer::Upload
                };
                cx.notify();
            }
            ShortcutAction::OpenQuickTemplateModal => {
                if self.show_quick_template_modal {
                    self.close_quick_template_modal(cx);
                } else {
                    self.open_quick_template_modal(cx);
                }
            }
            ShortcutAction::ApplyTemplateShortcut(slot) => {
                self.apply_template_by_shortcut_slot(slot, false, cx);
            }

            ShortcutAction::RotateCcw => {
                if self.is_brush_cursor_active() {
                    self.brush_size = (self.brush_size - 4.0).clamp(2.0, 100.0);
                    self.status_message = format!("Brush size: {:.0}%", self.brush_size);
                    cx.notify();
                } else {
                    self.rotate_selection(3, window, cx);
                }
            }
            ShortcutAction::RotateCw => {
                if self.is_brush_cursor_active() {
                    self.brush_size = (self.brush_size + 4.0).clamp(2.0, 100.0);
                    self.status_message = format!("Brush size: {:.0}%", self.brush_size);
                    cx.notify();
                } else {
                    self.rotate_selection(1, window, cx);
                }
            }
            ShortcutAction::ToggleBeforeAfter => match self.mode {
                ViewMode::Edit if self.working.is_some() => {
                    self.show_before = !self.show_before;
                    self.reprocess_preview(window, cx);
                }
                ViewMode::Loupe | ViewMode::Caption => {
                    self.show_before = !self.show_before;
                    // Clear stale Edit preview before async decode completes!
                    if let Some(old) = self.rendered_preview.take() {
                        let _ = window.drop_image(old);
                    }
                    if let Some(idx) = self.primary_index {
                        self.ensure_preview_loaded(idx, true, window, cx);
                    }
                    cx.notify();
                }
                _ => {}
            },
            ShortcutAction::ToggleBeforeAfterSplit => {
                if self.mode == ViewMode::Edit && self.working.is_some() {
                    self.show_before_split = !self.show_before_split;
                    self.show_before = false;
                    self.status_message = if self.show_before_split {
                        "Split Before/After ON (left: Original, right: Edited)".to_string()
                    } else {
                        "Split Before/After OFF".to_string()
                    };
                    self.reprocess_preview(window, cx);
                }
            }
            ShortcutAction::ToggleClippingOverlay => {
                if self.mode == ViewMode::Edit && self.working.is_some() {
                    self.show_clipping_overlay = !self.show_clipping_overlay;
                    self.status_message = if self.show_clipping_overlay {
                        "Clipping Warnings ON (Red = blown highlights, Blue = crushed blacks)".to_string()
                    } else {
                        "Clipping Warnings OFF".to_string()
                    };
                    self.reprocess_preview(window, cx);
                }
            }
            ShortcutAction::ToggleHdrVisualize => {
                if self.mode == ViewMode::Edit && self.working.is_some() {
                    self.hdr_visualize_headroom = !self.hdr_visualize_headroom;
                    if self.hdr_visualize_headroom && !self.current_edits().hdr_enabled {
                        self.update_current_edits(|s| s.hdr_enabled = true, true, window, cx);
                        if self.scope_scale == ScopeScale::Sdr {
                            self.scope_scale = ScopeScale::HdrStops;
                        }
                    }
                    self.status_message = if self.hdr_visualize_headroom {
                        "HDR Headroom Map ON (Cyan +1, Green +2, Gold +3, Orange +4, Magenta >+4 EV)"
                            .to_string()
                    } else {
                        "HDR Headroom Map OFF".to_string()
                    };
                    self.reprocess_preview(window, cx);
                }
            }
            ShortcutAction::ToggleWbEyedropper => {
                if self.mode == ViewMode::Edit && self.working.is_some() {
                    self.wb_eyedropper_active = !self.wb_eyedropper_active;
                    self.status_message = if self.wb_eyedropper_active {
                        "WB Eyedropper active — click a neutral gray/white area on the photo".to_string()
                    } else {
                        "WB Eyedropper OFF".to_string()
                    };
                    cx.notify();
                }
            }
            ShortcutAction::ToggleCropTool => {
                if self.mode == ViewMode::Edit && self.working.is_some() {
                    self.show_crop_panel = !self.show_crop_panel;
                    self.crop_drag_kind = None;
                    self.reprocess_preview(window, cx);
                }
            }
            ShortcutAction::AutoTone => {
                if self.mode == ViewMode::Edit {
                    self.apply_auto_tone(window, cx);
                }
            }
            ShortcutAction::AutoDraftBatch => {
                if self.mode == ViewMode::Edit {
                    self.apply_auto_tone(window, cx);
                } else {
                    let paths: Vec<PathBuf> = if self.selected_indices.is_empty() {
                        self.primary_index
                            .and_then(|i| self.photos.get(i))
                            .map(|e| vec![e.path.clone()])
                            .unwrap_or_default()
                    } else {
                        self.selected_indices
                            .iter()
                            .filter_map(|&i| self.photos.get(i))
                            .map(|e| e.path.clone())
                            .collect()
                    };
                    self.enqueue_auto_draft_paths(paths, false, window, cx);
                }
            }
            ShortcutAction::ResetEdits => {
                self.reset_current_edits(window, cx);
            }
            ShortcutAction::ToggleBrushErase => {
                self.brush_erase = !self.brush_erase;
                self.status_message = if self.brush_erase {
                    "Brush mode: Erase (press X to switch to Add)".to_string()
                } else {
                    "Brush mode: Add (press X to switch to Erase)".to_string()
                };
                cx.notify();
            }
            ShortcutAction::ToggleMaskOverlay => {
                if self.mode == ViewMode::Edit && self.selected_layer_id.is_some() {
                    self.show_mask_overlay = !self.show_mask_overlay;
                    self.status_message = if self.show_mask_overlay {
                        format!(
                            "Mask Overlay ON ({}) — Shift+O to cycle style",
                            self.mask_overlay_style.label()
                        )
                    } else {
                        "Mask Overlay OFF".to_string()
                    };
                    self.reprocess_preview(window, cx);
                }
            }
            ShortcutAction::CycleMaskOverlayStyle => {
                if self.mode == ViewMode::Edit && self.selected_layer_id.is_some() {
                    self.mask_overlay_style = self.mask_overlay_style.cycle();
                    self.show_mask_overlay = true;
                    self.status_message =
                        format!("Mask Overlay Style: {}", self.mask_overlay_style.label());
                    self.reprocess_preview(window, cx);
                }
            }
            ShortcutAction::ToggleZoom => {
                if self.mode != ViewMode::Browser {
                    self.toggle_zoom(cx);
                }
            }
            ShortcutAction::ZoomInOrGridLarger => {
                if self.mode == ViewMode::Browser {
                    self.thumb_card_width =
                        (self.thumb_card_width + 24.0).clamp(THUMB_WIDTH_MIN, THUMB_WIDTH_MAX);
                    self.save_workspace_settings();
                    cx.notify();
                } else {
                    self.adjust_zoom(0.5, cx);
                }
            }
            ShortcutAction::ZoomOutOrGridSmaller => {
                if self.mode == ViewMode::Browser {
                    self.thumb_card_width =
                        (self.thumb_card_width - 24.0).clamp(THUMB_WIDTH_MIN, THUMB_WIDTH_MAX);
                    self.save_workspace_settings();
                    cx.notify();
                } else {
                    self.adjust_zoom(-0.5, cx);
                }
            }
            ShortcutAction::ExportSelection => self.export_selected_photo(window, cx),

            ShortcutAction::ToggleSidebar => {
                self.show_sidebar = !self.show_sidebar;
                self.save_workspace_settings();
                cx.notify();
            }
            ShortcutAction::ToggleInspector => {
                self.show_inspector = !self.show_inspector;
                self.save_workspace_settings();
                cx.notify();
            }
            ShortcutAction::ToggleInfoHud => {
                self.show_loupe_hud = !self.show_loupe_hud;
                cx.notify();
            }
            ShortcutAction::ToggleFaceUi => {
                if matches!(self.mode, ViewMode::Loupe | ViewMode::Caption) {
                    self.show_face_boxes = !self.show_face_boxes;
                    self.status_message = if self.show_face_boxes {
                        "Face bounding boxes ON (click a box to name)".to_string()
                    } else {
                        "Face bounding boxes OFF".to_string()
                    };
                } else {
                    self.show_face_bar = !self.show_face_bar;
                    self.save_workspace_settings();
                }
                cx.notify();
            }
            ShortcutAction::ToggleExpandedFaceView => {
                if self.mode == ViewMode::Faces {
                    self.mode = ViewMode::Browser;
                    cx.notify();
                } else {
                    let initial_cluster = self.filter_face_cluster;
                    self.open_expanded_face_view(initial_cluster, window, cx);
                }
            }
            ShortcutAction::CycleScopeMode => {
                self.scope_mode = match self.scope_mode {
                    ScopeMode::Waveform => ScopeMode::Parade,
                    ScopeMode::Parade => ScopeMode::Vectorscope,
                    ScopeMode::Vectorscope => ScopeMode::Chromaticity,
                    ScopeMode::Chromaticity => ScopeMode::Histogram,
                    ScopeMode::Histogram => ScopeMode::Waveform,
                };
                if self.mode == ViewMode::Edit && self.working.is_some() {
                    self.reprocess_preview(window, cx);
                } else {
                    self.refresh_scope_from_selection(window);
                    cx.notify();
                }
            }
            ShortcutAction::CycleSortField => {
                let next = self.sort_field.next();
                if next == SortField::Similarity {
                    self.activate_similarity_sort(window, cx);
                } else {
                    self.sort_field = next;
                    self.save_workspace_settings();
                    self.status_message = format!("Sorted by {}", self.sort_field.label());
                    cx.notify();
                }
            }
            ShortcutAction::SortBySimilarity => {
                self.activate_similarity_sort(window, cx);
            }
            ShortcutAction::NewTab => {
                self.open_new_browser_tab(window, cx);
            }
            ShortcutAction::CloseTab => self.close_tab_or_window(window, cx),
            ShortcutAction::ToggleSortDirection => {
                self.sort_ascending = !self.sort_ascending;
                self.save_workspace_settings();
                self.status_message = format!(
                    "Sort order: {} {}",
                    self.sort_field.label(),
                    if self.sort_ascending {
                        "Ascending"
                    } else {
                        "Descending"
                    }
                );
                cx.notify();
            }
            ShortcutAction::OpenFolder => self.open_folder_picker(window, cx),
            ShortcutAction::RefreshFolder => {
                if let Some(dir) = self.current_dir.clone() {
                    self.load_directory(dir, window, cx);
                }
            }
            ShortcutAction::OpenSettings => {
                self.open_settings_window(SettingsTab::General, cx);
            }
            ShortcutAction::OpenTemplateEditor => {
                self.open_settings_window(SettingsTab::Templates, cx);
            }
            ShortcutAction::ToggleShortcutsHelp => {
                self.show_shortcuts_help = !self.show_shortcuts_help;
                cx.notify();
            }
            ShortcutAction::Quit => self.quit_with_warning(false, window, cx),
            ShortcutAction::Run(command) => self.run_app_command(command, window, cx),
            ShortcutAction::OpenKeyboardShortcuts => {
                self.open_settings_window(SettingsTab::Shortcuts, cx);
            }
            ShortcutAction::OpenInDefaultApp => self.open_selection_in_default_app(cx),
            ShortcutAction::Develop(gesture) => self.run_develop_gesture(gesture, window, cx),
            ShortcutAction::ToggleLoupeEdits => {
                if self.mode == ViewMode::Loupe {
                    self.hold_mute_edits = !self.hold_mute_edits;
                    self.hold_show_original_uncropped = false;
                    self.status_message = if self.hold_mute_edits {
                        "Showing the photo without edits (E to show them)".to_string()
                    } else {
                        "Showing edits".to_string()
                    };
                    if let Some(idx) = self.primary_index {
                        self.ensure_loupe_and_neighbors_loaded(idx, window, cx);
                    }
                    cx.notify();
                }
            }
        }
    }

    pub(super) fn handle_input_submit(
        &mut self,
        field_id: InputFieldId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match field_id {
            InputFieldId::AddKeyword => {
                let raw = self.form.add_keyword.value.clone();
                for part in raw.split(',') {
                    self.form.add_keyword_in_form(part);
                }
                self.form.add_keyword.clear();
                cx.notify();
            }
            InputFieldId::AddPerson => {
                let raw = self.form.add_person.value.clone();
                let mut resolved_notes = Vec::new();
                for part in raw.split(',') {
                    let trimmed = part.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    if let Some(matched) = self.team_store.lookup_code(trimmed) {
                        self.form.add_person_in_form(&matched.member.name);
                        resolved_notes.push(format!("{trimmed} → {}", matched.member.name));
                    } else {
                        self.form.add_person_in_form(trimmed);
                    }
                }
                self.form.add_person.clear();
                if !resolved_notes.is_empty() {
                    self.status_message = format!("Team roster lookup: {}", resolved_notes.join(", "));
                }
                cx.notify();
            }
            InputFieldId::RenameFaceCluster(cid) => {
                let name = self.face_rename_buf.value.clone();
                self.rename_cluster_with_team_lookup(cid, &name, window, cx);
            }
            InputFieldId::TeamNewName
            | InputFieldId::TeamNewCode
            | InputFieldId::TeamNewCategory
            | InputFieldId::TeamNewOrg => {
                self.create_team_from_form(cx);
            }
            InputFieldId::TeamMemberNum
            | InputFieldId::TeamMemberName
            | InputFieldId::TeamMemberRole => {
                self.add_team_member_from_form(cx);
            }
            InputFieldId::ExpandedFaceSearch | InputFieldId::TeamSearch => {
                self.active_input = None;
                cx.notify();
            }
            InputFieldId::NewVarValue => {
                let k = self.new_var_key.value.trim().to_string();
                let v = self.new_var_value.value.trim().to_string();
                if !k.is_empty() {
                    self.custom_vars.insert(k.clone(), v);
                    save_custom_variables(&self.custom_vars);
                    self.new_var_key.clear();
                    self.new_var_value.clear();
                    self.status_message = format!("Saved custom variable {{{k}}}");
                }
                cx.notify();
            }
            InputFieldId::QuickTemplateFilter => {
                if self.mode == ViewMode::Edit {
                    let q = self.quick_template_query.value.trim().to_ascii_lowercase();
                    let matches: Vec<usize> = self
                        .develop_templates
                        .iter()
                        .enumerate()
                        .filter(|(_, t)| q.is_empty() || t.name.to_ascii_lowercase().contains(&q))
                        .map(|(i, _)| i)
                        .collect();
                    if let Some(&idx) = matches
                        .get(self.quick_template_cursor)
                        .or_else(|| matches.first())
                    {
                        self.close_quick_template_modal(cx);
                        self.apply_develop_template_by_index(idx, window, cx);
                    } else {
                        self.close_quick_template_modal(cx);
                    }
                } else {
                    let matches = self.filtered_quick_template_indices();
                    if let Some(&idx) = matches
                        .get(self.quick_template_cursor)
                        .or_else(|| matches.first())
                    {
                        self.close_quick_template_modal(cx);
                        self.apply_template_to_selection(idx, cx);
                    } else {
                        self.close_quick_template_modal(cx);
                    }
                }
            }
            InputFieldId::NewDevelopTemplateName => {
                let name = self.new_develop_template_name_buf.value.clone();
                self.save_current_as_develop_template(name, cx);
                if self.show_quick_template_modal {
                    self.quick_template_creating = false;
                    self.quick_template_query.clear();
                    self.quick_template_cursor = 0;
                    self.active_input = Some(InputFieldId::QuickTemplateFilter);
                    cx.notify();
                } else {
                    self.active_input = None;
                }
            }
            InputFieldId::KnownPeopleRename => {
                if self.known_people_selected_ids.len() == 1
                    && let Some(&pid) = self.known_people_selected_ids.iter().next()
                {
                    let new_name = self.known_people_rename_buf.value.trim().to_string();
                    if !new_name.is_empty() && self.known_people.rename_person(pid, &new_name) {
                        self.save_known_people_logged();
                        self.status_message = format!("Renamed known person to '{new_name}'");
                    }
                }
                self.active_input = None;
                cx.notify();
            }
            InputFieldId::NewTemplateName => {
                if self.show_quick_template_modal && self.editing_template_index.is_none() {
                    let name = self.new_template_name.value.clone();
                    if self.save_metadata_template_from_selected(name, cx) {
                        self.quick_template_creating = false;
                        self.quick_template_query.clear();
                        self.quick_template_cursor = 0;
                        self.active_input = Some(InputFieldId::QuickTemplateFilter);
                        cx.notify();
                    }
                    return;
                }
                let name = self.new_template_name.value.trim().to_string();
                if !name.is_empty() {
                    let snap = self.form.to_snapshot_metadata();
                    if let Some(edit_idx) = self.editing_template_index.take()
                        && let Some(existing) = self.templates.get_mut(edit_idx)
                    {
                        let prev_hl_mode = existing.headline_mode;
                        let prev_desc_mode = existing.description_mode;
                        let prev_kw_append = existing.append_keywords;
                        let prev_p_append = existing.append_persons;
                        let prev_shortcut = existing.shortcut_slot;
                        *existing = MetadataTemplate::from_metadata(name.clone(), &snap);
                        existing.headline_mode = prev_hl_mode;
                        existing.description_mode = prev_desc_mode;
                        existing.append_keywords = prev_kw_append;
                        existing.append_persons = prev_p_append;
                        existing.shortcut_slot = prev_shortcut;
                        self.status_message = format!("Updated metadata template '{name}'");
                    } else {
                        let tpl = MetadataTemplate::from_metadata(name.clone(), &snap);
                        self.templates.push(tpl);
                        self.status_message = format!("Saved metadata template '{name}'");
                    }
                    save_templates(&self.templates);
                    self.new_template_name.clear();
                }
                cx.notify();
            }
            InputFieldId::NewVersionName => {
                let name = self.new_version_name_buf.value.trim().to_string();
                let label = if name.is_empty() {
                    format!("Version {}", self.current_edits().versions.len() + 1)
                } else {
                    name
                };
                self.update_current_edits(
                    |s| {
                        s.save_named_version(label.clone());
                    },
                    true,
                    window,
                    cx,
                );
                self.new_version_name_buf.clear();
                self.active_input = None;
                self.status_message = format!("Saved Develop snapshot '{label}'");
                cx.notify();
            }
            InputFieldId::SliderNumeric(param) => {
                let cleaned = self
                    .slider_numeric_buf
                    .value
                    .trim()
                    .trim_end_matches(['%', '°']);
                if let Ok(val) = cleaned.parse::<f32>() {
                    self.set_slider_value(param, val, true, window, cx);
                    self.status_message = format!("Set {} to {}", param.label(), param.format_value(val));
                }
                self.slider_numeric_param = None;
                self.active_input = None;
                cx.notify();
            }
            InputFieldId::RenamePattern
            | InputFieldId::RenameFind
            | InputFieldId::RenameReplace
            | InputFieldId::RenameStartSeq => {
                self.sync_rename_recipe_from_inputs();
                self.rename_plan_dirty = true;
                self.active_input = None;
                cx.notify();
            }
            InputFieldId::RenameRecipeName => {
                let name = self.rename_recipe_name_buf.value.trim().to_string();
                if !name.is_empty() {
                    self.sync_rename_recipe_from_inputs();
                    let mut recipe = self.rename_recipe.clone();
                    recipe.name = name.clone();
                    self.rename_recipes.push(recipe);
                    save_rename_recipes(&self.rename_recipes);
                    self.rename_recipe_name_buf.clear();
                    self.status_message = format!("Saved rename recipe '{name}'");
                }
                cx.notify();
            }
            InputFieldId::WatermarkLayerText => {
                self.sync_active_watermark_text(window, cx);
                self.persist_current_edits_to_xmp();
                self.active_input = None;
                cx.notify();
            }
            InputFieldId::MissionAddKeyword => {
                let raw = self.mission_add_kw_buf.value.trim().to_string();
                if !raw.is_empty()
                    && let Some(id) = self.planning_selected_mission_id.clone()
                    && let Some(m) = self.mission_store.mission_mut(&id)
                {
                    let mut changed = false;
                    for kw in raw.split([',', ';']).map(str::trim).filter(|s| !s.is_empty()) {
                        if !m.metadata.keywords.iter().any(|k| k.eq_ignore_ascii_case(kw)) {
                            m.metadata.keywords.push(kw.to_string());
                            changed = true;
                        }
                    }
                    if changed {
                        save_mission_store(&self.mission_store);
                    }
                    self.mission_add_kw_buf.clear();
                }
                cx.notify();
            }
            InputFieldId::MissionAddPerson => {
                let person = self.mission_add_person_buf.value.trim().to_string();
                if !person.is_empty()
                    && let Some(id) = self.planning_selected_mission_id.clone()
                {
                    self.add_person_or_category_to_mission(&id, &person, cx);
                    self.mission_add_person_buf.clear();
                }
                cx.notify();
            }
            InputFieldId::FolderQuickAddPerson => {
                let raw = self.folder_quick_add_person_buf.value.trim().to_string();
                if !raw.is_empty() {
                    self.add_person_or_category_to_active_folder(&raw, cx);
                    self.folder_quick_add_person_buf.clear();
                }
                cx.notify();
            }
            InputFieldId::AnalysisNewNote => {
                let note = self.analysis_note_buf.value.trim().to_string();
                if !note.is_empty()
                    && let Some(idx) = self.primary_index
                    && let Some(entry) = self.photos.get(idx)
                {
                    let key = entry.path.to_string_lossy().to_string();
                    self.analysis_notes
                        .notes_by_path
                        .entry(key)
                        .or_default()
                        .push(note);
                    save_analysis_notes(&self.analysis_notes);
                    self.analysis_note_buf.clear();
                }
                cx.notify();
            }
            InputFieldId::MissionMapSearch => {
                let query = self.mission_map_search_buf.value.trim().to_string();
                if !query.is_empty() {
                    self.request_forward_geocode(MapPanelId::Planning, query, window, cx);
                }
                self.active_input = None;
                cx.notify();
            }
            InputFieldId::GpsMapSearch => {
                let query = self.gps_map_search_buf.value.trim().to_string();
                if !query.is_empty() {
                    self.request_forward_geocode(MapPanelId::Inspector, query, window, cx);
                }
                self.active_input = None;
                cx.notify();
            }
            InputFieldId::MissionTitle
            | InputFieldId::MissionHeadline
            | InputFieldId::MissionDescription
            | InputFieldId::MissionCity
            | InputFieldId::MissionState
            | InputFieldId::MissionCountry
            | InputFieldId::MissionCountryCode
            | InputFieldId::MissionVenue
            | InputFieldId::MissionEvent
            | InputFieldId::MissionJobId
            | InputFieldId::MissionCreator
            | InputFieldId::MissionCredit
            | InputFieldId::MissionCopyright
            | InputFieldId::MissionInstructions
            | InputFieldId::MissionGpsCoords
            | InputFieldId::MissionContactName
            | InputFieldId::MissionContactRole
            | InputFieldId::MissionContactEmail
            | InputFieldId::MissionContactPhone
            | InputFieldId::MissionNotes => {
                self.commit_mission_editor_buffers(field_id);
                self.active_input = None;
                cx.notify();
            }
            InputFieldId::ExportFilenamePattern
            | InputFieldId::ExportCustomSubfolder
            | InputFieldId::ExportWatermarkText => {
                self.sync_export_preset_from_inputs();
                self.active_input = None;
                cx.notify();
            }
            InputFieldId::ExportPresetName => {
                let name = self.export_preset_name_buf.value.trim().to_string();
                if !name.is_empty() {
                    self.sync_export_preset_from_inputs();
                    let mut preset = self.export_preset.clone();
                    preset.name = name.clone();
                    self.export_presets.push(preset);
                    save_export_presets(&self.export_presets);
                    self.export_preset_name_buf.clear();
                    self.status_message = format!("Saved export preset '{name}'");
                }
                cx.notify();
            }
            InputFieldId::KeywordFilter => {
                self.active_input = None;
                cx.notify();
            }
            InputFieldId::NewKeywordCategory | InputFieldId::NewKeywordTag => {
                let cat = self.new_kw_cat.value.trim().to_string();
                let tag = self.new_kw_tag.value.trim().to_string();
                if !cat.is_empty() && !tag.is_empty() {
                    if let Some(existing) = self
                        .keyword_tree
                        .iter_mut()
                        .find(|c| c.name.eq_ignore_ascii_case(&cat))
                    {
                        if !existing.tags.iter().any(|t| t.eq_ignore_ascii_case(&tag)) {
                            existing.tags.push(tag.clone());
                        }
                    } else {
                        self.keyword_tree.push(KeywordCategory {
                            name: cat.clone(),
                            tags: vec![tag.clone()],
                        });
                    }
                    save_keyword_tree(&self.keyword_tree);
                    self.new_kw_tag.clear();
                    self.status_message = format!("Added structured keyword '{cat} > {tag}'");
                }
                cx.notify();
            }
            InputFieldId::IngestSubfolder
            | InputFieldId::IngestRenamePattern
            | InputFieldId::IngestStartSeq => {
                self.sync_ingest_from_inputs();
                self.active_input = None;
                cx.notify();
            }
            InputFieldId::UploadDestName
            | InputFieldId::UploadTarget
            | InputFieldId::UploadUsername
            | InputFieldId::UploadPassword => {
                self.sync_upload_from_inputs();
                save_upload_destinations(&self.upload_destinations);
                self.active_input = None;
                self.status_message = "Saved upload destination settings".to_string();
                cx.notify();
            }
            InputFieldId::MetaFindText | InputFieldId::MetaReplaceText => {
                self.execute_batch_find_replace(cx);
            }
            InputFieldId::ShiftDays
            | InputFieldId::ShiftHours
            | InputFieldId::ShiftMinutes
            | InputFieldId::ShiftSeconds => {
                self.execute_batch_date_shift(cx);
            }
            InputFieldId::Search => {
                self.active_input = None;
                cx.notify();
            }
            InputFieldId::NamePrompt => self.submit_name_prompt(window, cx),
            _ => {
                if Self::is_metadata_form_field(field_id) {
                    self.apply_form_to_selection(false, cx);
                }
                self.active_input = None;
                cx.notify();
            }
        }
    }


}
