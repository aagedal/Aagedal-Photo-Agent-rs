use super::*;

impl PhotoApp {
    // -------------------------------------------------------------------------
    // Face Recognition & Left-to-Right Person Shown Tagging
    // -------------------------------------------------------------------------

    pub(super) fn scan_faces_in_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dir) = self.current_dir.clone() else {
            return;
        };
        if self.photos.is_empty() || self.is_scanning_faces {
            return;
        }

        let all_entries: Vec<(PathBuf, String)> = self
            .photos
            .iter()
            .map(|p| (p.path.clone(), p.file_name.clone()))
            .collect();
        // Prefer incremental scan (unscanned + previously failed photos); if all were already
        // scanned, perform a full rescan while still preserving existing named/edited detections.
        let incremental = self.face_db.photos_needing_scan(&all_entries, false);
        let entries = if incremental.is_empty() {
            all_entries
        } else {
            incremental
        };
        let total = entries.len();
        let tiled = self.face_tiled_detection;
        let min_face_size = crate::faces::FaceDetectionSettings::current().min_face_size;
        let decode_max_dim = if tiled { 4096 } else { 2048 };
        let neural_status = NeuralFaceStatus::probe();

        self.is_scanning_faces = true;
        self.face_scan_dir = Some(dir.clone());
        self.face_scan_cancel.store(false, Ordering::Relaxed);
        self.face_scan_done = 0;
        self.face_scan_total = total;
        self.face_scan_failed = 0;
        self.activity_text = format!("Face scan: 0/{total} photos...");
        self.status_message = if neural_status.scrfd_installed && neural_status.auraface_installed {
            format!(
                "Scanning faces ({}px{}, SCRFD-10G + AuraFace-v1) across {total} photo(s)...",
                decode_max_dim,
                if tiled { " tiled" } else { "" }
            )
        } else {
            format!(
                "Scanning faces ({}px{}) across {total} photo(s)... (Tip: install SCRFD-10G + AuraFace-v1 in Settings → Faces & People)",
                decode_max_dim,
                if tiled { " tiled" } else { "" }
            )
        };
        self.log_activity(self.status_message.clone(), false);
        cx.notify();

        let decoder = self.decoder.clone();
        let sim_threshold = self.face_similarity_threshold;
        let auto_match_kp = self.auto_match_known_people;
        let cancel = Arc::clone(&self.face_scan_cancel);

        cx.spawn_in(window, async move |this, cx| {
            let mut processed = 0usize;
            let mut failed = 0usize;
            let mut total_added = 0usize;
            let mut cancelled = false;

            for chunk in entries.chunks(4) {
                if cancel.load(Ordering::Relaxed) {
                    cancelled = true;
                    break;
                }
                let chunk_entries = chunk.to_vec();
                let dec = decoder.clone();
                let batch_results = cx
                    .background_executor()
                    .spawn(async move {
                        use rayon::prelude::*;
                        chunk_entries
                            .into_par_iter()
                            .map(|(path, name)| match dec.load_preview_dynamic(&path, decode_max_dim) {
                                Ok(img) => {
                                    let mut cands = detect_faces_in_image_with_options(&img, tiled);
                                    let original_width = crate::faces::original_oriented_width(&path, &img);
                                    crate::faces::apply_min_face_size(&mut cands, original_width, min_face_size);
                                    (name, Ok((cands, crate::face_scan_signature::read_signature(&path))))
                                }
                                Err(_) => (name, Err(())),
                            })
                            .collect::<Vec<_>>()
                    })
                    .await;

                processed += batch_results.len();
                let chunk_failed = batch_results.iter().filter(|(_, r)| r.is_err()).count();
                failed += chunk_failed;

                let scan_dir_for_bg = dir.clone();

                // Check whether the user is still viewing `dir` or navigated to another folder
                let mut detached_results = None;
                let _ = this.update_in(cx, |app, window, cx| {
                    app.face_scan_done = processed;
                    app.face_scan_failed = failed;
                    app.activity_text = format!("Face scan: {processed}/{total} photos...");
                    if app.current_dir.as_ref() == Some(&dir) {
                        let mut added_now = 0usize;
                        for (name, res) in batch_results {
                            match res {
                                Ok((cands, sig)) => {
                                    added_now +=
                                        app.face_db.merge_photo_candidates(&name, cands, sim_threshold);
                                    if let Some(sig) = sig {
                                        app.face_db.record_scan_signature(&name, sig);
                                    }
                                }
                                Err(()) => app.face_db.record_scan_failure(&name),
                            }
                        }
                        total_added += added_now;
                        let _ = app.face_db.save(&dir);
                        if added_now > 0 {
                            app.spawn_face_avatar_loader(dir.clone(), window, cx);
                        }
                    } else {
                        // User switched folders: persist into scanned folder's DB without touching active UI
                        detached_results = Some(batch_results);
                    }
                    cx.notify();
                });

                if let Some(bg_results) = detached_results {
                    let added_bg = cx
                        .background_executor()
                        .spawn(async move {
                            let mut disk_db =
                                FaceDatabase::load(&scan_dir_for_bg).unwrap_or_else(FaceDatabase::new);
                            let mut added_now = 0usize;
                            for (name, res) in bg_results {
                                match res {
                                    Ok((cands, sig)) => {
                                        added_now +=
                                            disk_db.merge_photo_candidates(&name, cands, sim_threshold);
                                        if let Some(sig) = sig {
                                            disk_db.record_scan_signature(&name, sig);
                                        }
                                    }
                                    Err(()) => disk_db.record_scan_failure(&name),
                                }
                            }
                            let _ = disk_db.save(&scan_dir_for_bg);
                            added_now
                        })
                        .await;
                    total_added += added_bg;
                }
            }

            let _ = this.update_in(cx, |app, window, cx| {
                app.is_scanning_faces = false;
                app.face_scan_dir = None;
                app.activity_text = "Idle".to_string();
                // Faces were grouped as they arrived (SwiftUI's incremental pipeline). Known
                // People only names groups afterwards, as a guarded background pass.
                if app.current_dir.as_ref() == Some(&dir) {
                    app.face_db.mark_scan_complete(!cancelled);
                    let _ = app.face_db.save(&dir);
                    if !cancelled {
                        app.faces_core_after_scan(total_added, auto_match_kp, cx);
                    }
                }
                let folder_label = dir
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("folder");
                let summary = if cancelled {
                    format!(
                        "Face scan cancelled ({folder_label}): {processed}/{total} processed, {failed} failed, +{total_added} face(s)"
                    )
                } else if app.current_dir.as_ref() == Some(&dir) {
                    let face_count = app.face_db.detections.len();
                    let cluster_count = app.face_db.clusters.len();
                    if failed > 0 {
                        format!(
                            "Face scan complete: {face_count} face(s) in {cluster_count} group(s) ({processed} scanned, {failed} failed)"
                        )
                    } else {
                        format!(
                            "Face scan complete: {face_count} face(s) in {cluster_count} group(s) ({processed} scanned)"
                        )
                    }
                } else {
                    format!(
                        "Background face scan complete ({folder_label}): {processed} scanned, {failed} failed, +{total_added} face(s)"
                    )
                };
                app.status_message = summary.clone();
                app.log_activity(summary, failed > 0);
                if app.current_dir.as_ref() == Some(&dir) {
                    app.spawn_face_avatar_loader(dir, window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Manual download from Settings, the face bar or the Face Groups banner (SwiftUI
    /// `downloadConfirmed`). Clears the "user removed" opt-out so launch auto-download resumes.
    /// `None` fetches whatever is currently missing.
    pub(crate) fn download_face_models(
        &mut self,
        which: Option<FaceModelKind>,
        cx: &mut Context<Self>,
    ) {
        let specs: Vec<_> = match which {
            Some(FaceModelKind::Scrfd10gDetector) => vec![SCRFD_10G_SPEC],
            Some(FaceModelKind::AuraFaceRecognizer) => vec![AURAFACE_SPEC],
            None => {
                self.face_model_download.installed = NeuralFaceStatus::probe();
                self.face_model_download.installed.missing_specs()
            }
        };
        self.start_face_model_download(specs, true, cx);
    }

    /// After first paint, fetch missing neural face models in the background unless the user
    /// removed them in Settings (SwiftUI `startBackgroundDownloadIfNeeded`, PR #170).
    pub(super) fn schedule_face_model_auto_download(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.on_next_frame(window, |_, _, cx| {
            cx.spawn(async move |this, cx| {
                // Stay off the cold-start path: let the first folder scan and thumbnails start.
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(1500))
                    .await;
                let _ = this.update(cx, |app, cx| {
                    app.face_model_download.installed = NeuralFaceStatus::probe();
                    if app.face_model_download.should_auto_download() {
                        let specs = app.face_model_download.installed.missing_specs();
                        app.start_face_model_download(specs, false, cx);
                    } else {
                        cx.notify();
                    }
                });
            })
            .detach();
        });
    }

    fn start_face_model_download(
        &mut self,
        specs: Vec<FaceModelSpec>,
        user_initiated: bool,
        cx: &mut Context<Self>,
    ) {
        if self.face_model_download.is_downloading() || specs.is_empty() {
            return;
        }
        let was_opted_out = self.face_model_download.user_removed;
        let generation = self.face_model_download.begin(user_initiated);
        if was_opted_out != self.face_model_download.user_removed {
            self.save_workspace_settings();
        }
        self.face_model_download_cancel.store(false, Ordering::Relaxed);
        let cancel = Arc::clone(&self.face_model_download_cancel);
        let progress = Arc::new(FaceModelTransferProgress::new(&specs));
        let label = if specs.len() == 2 {
            format!(
                "Downloading SCRFD-10G + AuraFace-v1 ONNX models (~{} MB, SHA-256 verified)...",
                specs.iter().map(|s| s.approx_mb).sum::<u32>()
            )
        } else {
            format!("Downloading {} (~{} MB)...", specs[0].display_name, specs[0].approx_mb)
        };
        self.face_model_download_status = Some(label.clone());
        if self.activity_text == "Idle" {
            self.activity_text = face_model_progress_label(0.0);
        }
        if user_initiated {
            self.status_message = label.clone();
        }
        self.log_activity(label, false);
        cx.notify();

        // UI timer: poll the shared byte counters while the batch runs (stops on finish or when a
        // newer batch replaces this one).
        let poll_progress = Arc::clone(&progress);
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(250))
                    .await;
                let keep_polling = this
                    .update(cx, |app, cx| {
                        let state = &mut app.face_model_download;
                        if !state.is_downloading() || state.generation() != generation {
                            return false;
                        }
                        if state.update_progress(poll_progress.fraction()) {
                            // Share the footer with other tasks: only claim it when free or ours.
                            if let Some(p) = state.progress()
                                && (app.activity_text == "Idle"
                                    || is_face_model_activity(&app.activity_text))
                            {
                                app.activity_text = face_model_progress_label(p);
                            }
                            cx.notify();
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep_polling {
                    break;
                }
            }
        })
        .detach();

        cx.spawn(async move |this, cx| {
            let mut installed: Vec<&'static str> = Vec::new();
            let mut outcome: Result<(), FaceModelDownloadError> = Ok(());
            for spec in specs {
                if cancel.load(Ordering::Relaxed) {
                    outcome = Err(FaceModelDownloadError::cancelled());
                    break;
                }
                let _ = this.update(cx, |app, cx| {
                    app.face_model_download_status = Some(format!(
                        "Downloading & verifying {} (~{} MB)...",
                        spec.filename, spec.approx_mb
                    ));
                    cx.notify();
                });
                let cancel_bg = Arc::clone(&cancel);
                let progress_bg = Arc::clone(&progress);
                let res = cx
                    .background_executor()
                    .spawn(async move {
                        download_and_verify_model(&spec, &cancel_bg, |bytes| {
                            progress_bg.report_current(bytes)
                        })
                    })
                    .await;
                match res {
                    Ok(_) => {
                        progress.finish_model(&spec);
                        installed.push(spec.filename);
                    }
                    Err(err) => {
                        outcome = Err(err);
                        break;
                    }
                }
            }

            let _ = this.update(cx, |app, cx| {
                let was_opted_out = app.face_model_download.user_removed;
                app.face_model_download
                    .finish(NeuralFaceStatus::probe(), outcome.clone());
                if was_opted_out != app.face_model_download.user_removed {
                    app.save_workspace_settings();
                }
                if is_face_model_activity(&app.activity_text) {
                    app.activity_text = "Idle".to_string();
                }
                match outcome {
                    Ok(()) => {
                        let msg = format!(
                            "Installed & SHA-256 verified: {} (ready for neural face scans)",
                            installed.join(", ")
                        );
                        app.face_model_download_status = Some(msg.clone());
                        app.status_message = msg.clone();
                        app.log_activity(msg, false);
                    }
                    Err(err) if err.kind == FaceModelDownloadFailure::Cancelled => {
                        let msg = "Face model download cancelled. Download it any time from the face bar or Settings ▸ Faces & People.".to_string();
                        app.face_model_download_status = Some(msg.clone());
                        app.status_message = msg.clone();
                        app.log_activity(msg, false);
                    }
                    Err(err) => {
                        let offline = err.kind == FaceModelDownloadFailure::Offline;
                        let msg = if offline {
                            format!("Face model download failed (offline?): {err}")
                        } else {
                            format!("Face model download failed: {err}")
                        };
                        app.face_model_download_status = Some(format!("Failed: {err}"));
                        // A quiet background attempt while offline shouldn't shout; the face bar
                        // already shows the offline state with a Retry button.
                        let quiet = offline && !user_initiated;
                        if !quiet {
                            app.status_message = msg.clone();
                        }
                        app.log_activity(msg, !quiet);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn cancel_face_model_download(&mut self, cx: &mut Context<Self>) {
        self.face_model_download_cancel.store(true, Ordering::Relaxed);
        self.face_model_download_status = Some("Cancelling model download...".to_string());
        cx.notify();
    }

    pub(crate) fn remove_face_model(&mut self, kind: FaceModelKind, cx: &mut Context<Self>) {
        let spec = match kind {
            FaceModelKind::Scrfd10gDetector => &SCRFD_10G_SPEC,
            FaceModelKind::AuraFaceRecognizer => &AURAFACE_SPEC,
        };
        match remove_installed_model(spec) {
            Ok(()) => {
                let msg = format!("Removed {}", spec.filename);
                self.face_model_download_status = Some(msg.clone());
                self.status_message = msg;
                // Remember the explicit removal so launch won't silently re-download it.
                self.face_model_download
                    .record_user_removal(NeuralFaceStatus::probe());
                self.save_workspace_settings();
            }
            Err(err) => {
                let msg = format!("Failed to remove {}: {err}", spec.filename);
                self.face_model_download_status = Some(msg.clone());
                self.status_message = msg;
                self.face_model_download.installed = NeuralFaceStatus::probe();
            }
        }
        cx.notify();
    }

    pub(super) fn spawn_face_avatar_loader(&self, dir: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let jobs: Vec<(crate::face_id::FaceId, PathBuf, crate::faces::FaceBox)> = self
            .face_db
            .clusters
            .iter()
            .filter(|c| !c.ignored)
            .filter_map(|c| {
                let rep = self.face_db.representative_detection(c.id)?;
                Some((c.id, dir.join(&rep.photo_name), rep.bbox))
            })
            .collect();
        if jobs.is_empty() {
            return;
        }
        let decoder = self.decoder.clone();

        cx.spawn_in(window, async move |this, cx| {
            let avatars = cx
                .background_executor()
                .spawn(async move {
                    use rayon::prelude::*;
                    jobs.into_par_iter()
                        .filter_map(|(cid, path, bbox)| {
                            let img = decoder.load_preview_dynamic(&path, 512).ok()?;
                            let render = crop_face_avatar(&img, bbox)?;
                            Some((cid, render))
                        })
                        .collect::<Vec<_>>()
                })
                .await;

            let _ = this.update_in(cx, |app, window, cx| {
                if app.current_dir.as_ref() != Some(&dir) {
                    for (_, av) in avatars {
                        let _ = window.drop_image(av);
                    }
                    return;
                }
                for (cid, av) in avatars {
                    if let Some(old) = app.face_avatars.insert(cid, av) {
                        let _ = window.drop_image(old);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn apply_named_faces_to_metadata(&mut self, cx: &mut Context<Self>) {
        // Apply to current selection if 2+ photos selected, or primary photo in Caption/Loupe, or whole folder if single photo in Browser
        let indices: Vec<usize> = if self.selected_indices.len() > 1
            || matches!(self.mode, ViewMode::Caption | ViewMode::Loupe)
        {
            self.selected_indices_in_display_order()
        } else {
            (0..self.photos.len()).collect()
        };
        let mut updated_photos = 0usize;
        for idx in indices {
            let Some(entry) = self.photos.get(idx) else {
                continue;
            };
            let persons = self.face_db.named_persons_left_to_right(&entry.file_name);
            if persons.is_empty() {
                continue;
            }
            let path = entry.path.clone();
            let meta = self.metadata_map.entry(path.clone()).or_default();
            // Place recognized left-to-right faces first, while preserving any manually added people
            let mut merged = persons;
            for existing in &meta.person_shown {
                if !merged.iter().any(|p| p.eq_ignore_ascii_case(existing)) {
                    merged.push(existing.clone());
                }
            }
            meta.person_shown = merged;
            meta.has_saved_metadata = meta.has_descriptive_content();
            let meta_clone = meta.clone();
            let ed = self.edits.get(&path).cloned();
            self.enqueue_metadata_write(path, meta_clone, ed);
            updated_photos += 1;
        }
        self.sync_form_from_selection();
        self.status_message = if updated_photos == 0 {
            "No named face clusters yet — click a face cluster to name a person first.".to_string()
        } else {
            format!(
                "Applied named faces (L→R, preserving manual names) on {updated_photos} photo(s)"
            )
        };
        cx.notify();
    }

    pub(super) fn open_expanded_face_view(
        &mut self,
        cluster_id: Option<crate::face_id::GroupId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.mode == ViewMode::Edit {
            self.persist_current_edits_to_xmp();
        } else {
            self.maybe_auto_save_dirty_form(cx);
        }
        self.close_detached_scopes_if_leaving(ViewMode::Faces, cx);
        self.set_main_view_mode(ViewMode::Faces);
        self.expanded_face_cluster = cluster_id;
        self.selected_face_detections.clear();
        self.face_move_picker_open = false;
        self.toolbar_popover = ToolbarPopover::None;
        self.context_menu = None;
        self.reset_zoom_pan();
        if let Some(dir) = self.current_dir.clone() {
            if let Some(cid) = cluster_id {
                self.spawn_cluster_detection_avatars(cid, dir, window, cx);
            } else {
                // Ensure avatars are loaded for hidden/restored groups too
                self.spawn_all_cluster_avatars(dir, window, cx);
            }
        }
        cx.notify();
    }

    pub(super) fn spawn_all_cluster_avatars(
        &self,
        dir: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let jobs: Vec<(crate::face_id::FaceId, PathBuf, crate::faces::FaceBox)> = self
            .face_db
            .clusters
            .iter()
            .filter(|c| !self.face_avatars.contains_key(&c.id))
            .filter_map(|c| {
                let rep = self.face_db.representative_detection(c.id)?;
                Some((c.id, dir.join(&rep.photo_name), rep.bbox))
            })
            .collect();
        if jobs.is_empty() {
            return;
        }
        let decoder = self.decoder.clone();
        cx.spawn_in(window, async move |this, cx| {
            let avatars = cx
                .background_executor()
                .spawn(async move {
                    use rayon::prelude::*;
                    jobs.into_par_iter()
                        .filter_map(|(cid, path, bbox)| {
                            let img = decoder.load_preview_dynamic(&path, 512).ok()?;
                            let render = crop_face_avatar(&img, bbox)?;
                            Some((cid, render))
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            let _ = this.update_in(cx, |app, window, cx| {
                if app.current_dir.as_ref() != Some(&dir) {
                    for (_, av) in avatars {
                        let _ = window.drop_image(av);
                    }
                    return;
                }
                for (cid, av) in avatars {
                    if let Some(old) = app.face_avatars.insert(cid, av) {
                        let _ = window.drop_image(old);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn spawn_cluster_detection_avatars(
        &self,
        cluster_id: crate::face_id::GroupId,
        dir: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Group detections by photo so we only decode each photo once when cropping multiple faces
        let mut by_photo: HashMap<String, Vec<(crate::face_id::FaceId, crate::faces::FaceBox)>> = HashMap::new();
        for det in self.face_db.detections_for_cluster(cluster_id) {
            if !self.face_detection_avatars.contains_key(&det.id) {
                by_photo
                    .entry(det.photo_name.clone())
                    .or_default()
                    .push((det.id, det.bbox));
            }
        }
        if by_photo.is_empty() {
            return;
        }
        let jobs: Vec<(PathBuf, Vec<(crate::face_id::FaceId, crate::faces::FaceBox)>)> = by_photo
            .into_iter()
            .map(|(name, items)| (dir.join(name), items))
            .collect();
        let decoder = self.decoder.clone();

        cx.spawn_in(window, async move |this, cx| {
            let avatars = cx
                .background_executor()
                .spawn(async move {
                    use rayon::prelude::*;
                    jobs.into_par_iter()
                        .flat_map(|(path, items)| {
                            let Ok(img) = decoder.load_preview_dynamic(&path, 1280) else {
                                return Vec::new();
                            };
                            items
                                .into_iter()
                                .filter_map(|(fid, bbox)| {
                                    let render = crop_face_avatar(&img, bbox)?;
                                    Some((fid, render))
                                })
                                .collect::<Vec<_>>()
                        })
                        .collect::<Vec<_>>()
                })
                .await;

            let _ = this.update_in(cx, |app, window, cx| {
                for (fid, av) in avatars {
                    if let Some(old) = app.face_detection_avatars.insert(fid, av) {
                        let _ = window.drop_image(old);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn refresh_cluster_avatar(
        &mut self,
        cluster_id: crate::face_id::GroupId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(rep) = self.face_db.representative_detection(cluster_id)
            && let Some(cached) = self.face_detection_avatars.get(&rep.id).cloned()
        {
            self.face_avatars.insert(cluster_id, cached);
            cx.notify();
            return;
        }
        if let Some(old) = self.face_avatars.remove(&cluster_id) {
            let _ = window.drop_image(old);
        }
        if let Some(dir) = self.current_dir.clone() {
            self.spawn_all_cluster_avatars(dir, window, cx);
        }
    }

    pub(super) fn apply_single_cluster_to_metadata(&mut self, cluster_id: crate::face_id::GroupId, cx: &mut Context<Self>) {
        let Some(person_name) = self
            .face_db
            .clusters
            .iter()
            .find(|c| c.id == cluster_id && !c.ignored)
            .and_then(|c| c.name.clone())
        else {
            self.status_message = "Name this face group first before applying to photos.".to_string();
            cx.notify();
            return;
        };
        let photo_names = self.face_db.photos_for_cluster(cluster_id);
        let mut updated = 0usize;
        for entry in &self.photos {
            if !photo_names.contains(&entry.file_name) {
                continue;
            }
            let persons = self.face_db.named_persons_left_to_right(&entry.file_name);
            let path = entry.path.clone();
            let meta = self.metadata_map.entry(path.clone()).or_default();
            let mut merged = persons;
            for existing in &meta.person_shown {
                if !merged.iter().any(|p| p.eq_ignore_ascii_case(existing)) {
                    merged.push(existing.clone());
                }
            }
            meta.person_shown = merged;
            meta.has_saved_metadata = meta.has_descriptive_content();
            let meta_clone = meta.clone();
            let ed = self.edits.get(&path).cloned();
            self.enqueue_metadata_write(path, meta_clone, ed);
            updated += 1;
        }
        self.sync_form_from_selection();
        self.status_message = format!("Applied '{person_name}' (L→R) to {updated} photo(s)");
        cx.notify();
    }

    pub(super) fn open_photo_by_filename_in_loupe(
        &mut self,
        file_name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(idx) = self.photos.iter().position(|p| p.file_name == file_name) {
            self.selected_indices.clear();
            self.selected_indices.insert(idx);
            self.primary_index = Some(idx);
            self.mode = ViewMode::Loupe;
            self.show_face_boxes = true;
            self.sync_form_from_selection();
            self.ensure_loupe_and_neighbors_loaded(idx, window, cx);
            self.status_message = format!("Viewing {file_name} with face overlays");
            cx.notify();
        }
    }

    pub(super) fn rename_cluster_with_team_lookup(
        &mut self,
        cid: crate::face_id::GroupId,
        raw_input: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let resolved_name = self
            .team_store
            .lookup_code(raw_input)
            .map(|m| m.member.name)
            .unwrap_or_else(|| raw_input.trim().to_string());
        let surviving = self.face_db.rename_cluster(cid, &resolved_name);
        if surviving != cid {
            if self.filter_face_cluster == Some(cid) {
                self.filter_face_cluster = Some(surviving);
            }
            if self.expanded_face_cluster == Some(cid) {
                self.expanded_face_cluster = Some(surviving);
                if let Some(dir) = self.current_dir.clone() {
                    self.spawn_cluster_detection_avatars(surviving, dir, window, cx);
                }
            }
            if let Some(old) = self.face_avatars.remove(&cid) {
                let _ = window.drop_image(old);
            }
        }
        if let Some(dir) = &self.current_dir {
            let _ = self.face_db.save(dir);
        }
        self.active_input = None;
        self.status_message = if resolved_name.is_empty() {
            "Cleared face cluster name".to_string()
        } else if surviving != cid {
            format!("Merged into existing person '{resolved_name}'")
        } else {
            format!("Named face group '{resolved_name}' — click Apply to write Person Shown to IPTC/XMP")
        };
        cx.notify();
    }

    pub(super) fn create_team_from_form(&mut self, cx: &mut Context<Self>) {
        let name = self.team_new_name.value.trim().to_string();
        if name.is_empty() {
            self.status_message = "Enter a team or roster name first.".to_string();
            cx.notify();
            return;
        }
        let code = self.team_new_code.value.trim().to_string();
        let cat = self.team_new_category.value.trim().to_string();
        let org = self.team_new_org.value.trim().to_string();
        let tid = self.team_store.create_team(name.clone(), code, cat, org);
        self.team_store.toggle_active(&tid);
        save_team_store(&self.team_store);
        self.selected_team_id = Some(tid);
        self.team_new_name.clear();
        self.team_new_code.clear();
        self.team_new_category.clear();
        self.team_new_org.clear();
        self.team_show_new_form = false;
        self.active_input = None;
        self.status_message = format!("Created and activated team '{name}'");
        cx.notify();
    }

    pub(super) fn add_team_member_from_form(&mut self, cx: &mut Context<Self>) {
        let Some(tid) = self.selected_team_id.clone() else {
            return;
        };
        let name = self.team_member_name.value.trim().to_string();
        if name.is_empty() {
            return;
        }
        let member = TeamMember {
            number: self.team_member_num.value.trim().to_string(),
            name: name.clone(),
            role: self.team_member_role.value.trim().to_string(),
            code: String::new(),
        };
        if self.team_store.upsert_member(&tid, member) {
            save_team_store(&self.team_store);
            self.team_member_num.clear();
            self.team_member_name.clear();
            self.team_member_role.clear();
            self.active_input = Some(InputFieldId::TeamMemberNum);
            self.status_message = format!("Added '{name}' to roster");
        }
        cx.notify();
    }

    pub(super) fn apply_team_metadata_to_selection(&mut self, team_id: &str, cx: &mut Context<Self>) {
        let Some(team) = self.team_store.teams.iter().find(|t| t.id == team_id).cloned() else {
            return;
        };
        let targets = self.selected_indices_in_display_order();
        if targets.is_empty() {
            self.status_message = "Select at least one photo to apply team metadata.".to_string();
            cx.notify();
            return;
        }
        let count = targets.len();
        for idx in targets {
            let group = self.expand_with_paired_siblings(&[idx]);
            for gidx in group {
                let Some(entry) = self.photos.get(gidx) else {
                    continue;
                };
                let path = entry.path.clone();
                let meta = self.metadata_map.entry(path.clone()).or_default();
                let org_name = if !team.organization.trim().is_empty() {
                    team.organization.trim()
                } else {
                    team.name.trim()
                };
                if !org_name.is_empty()
                    && !meta
                        .organisation_in_image
                        .iter()
                        .any(|o| o.eq_ignore_ascii_case(org_name))
                {
                    meta.organisation_in_image.push(org_name.to_string());
                }
                for kw in &team.default_keywords {
                    meta.add_keyword(kw);
                }
                meta.has_saved_metadata = meta.has_descriptive_content();
                let meta_clone = meta.clone();
                let ed = self.edits.get(&path).cloned();
                self.enqueue_metadata_write(path, meta_clone, ed);
            }
        }
        self.sync_form_from_selection();
        self.status_message = format!(
            "Applied team '{}' organization & keywords to {count} photo(s)",
            team.name
        );
        cx.notify();
    }


}

/// Whether the sidebar footer currently shows the face model download label.
fn is_face_model_activity(text: &str) -> bool {
    text.starts_with("Downloading face model") || text.starts_with("Preparing face model")
}
