use super::*;

impl PhotoApp {
    // -------------------------------------------------------------------------
    // Face Recognition & Left-to-Right Person Shown Tagging
    // -------------------------------------------------------------------------

    pub(super) fn scan_faces_in_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.scan_faces_in_folder_with(false, window, cx);
    }

    /// Scans the open folder for faces. With `new_only` it scans only photos not scanned yet
    /// (SwiftUI's non-forced `scanFolder`) and starts nothing when there are none; otherwise a
    /// folder with nothing new is rescanned in full, keeping named and edited detections.
    /// Returns whether a scan started.
    pub(super) fn scan_faces_in_folder_with(
        &mut self,
        new_only: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(dir) = self.current_dir.clone() else {
            return false;
        };
        if self.photos.is_empty() || self.is_scanning_faces {
            return false;
        }

        let all_entries: Vec<(PathBuf, String)> = self
            .photos
            .iter()
            .map(|p| (p.path.clone(), p.file_name.clone()))
            .collect();
        // Prefer incremental scan (unscanned + previously failed photos); if all were already
        // scanned, perform a full rescan while still preserving existing named/edited detections.
        let incremental = self.face_db.photos_needing_scan(&all_entries, false);
        if new_only && incremental.is_empty() {
            return false;
        }
        let entries = if incremental.is_empty() {
            all_entries
        } else {
            incremental
        };
        self.start_face_scan(dir, entries, window, cx);
        true
    }

    /// Scans exactly `entries` (path, file name) of the open folder `dir`.
    pub(super) fn start_face_scan(
        &mut self,
        dir: PathBuf,
        entries: Vec<(PathBuf, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.face_scan_tally = Default::default();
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
        self.activity_text = tr!("Face scan: 0/%lld photos...", total);
        let neural = neural_status.all_installed();
        self.status_message = if crate::face_models::SCRFD_SUPPORTED {
            match (neural, tiled) {
                (true, true) => tr!(
                    "Scanning faces (%lldpx tiled, SCRFD-10G + AuraFace-v1) across %lld photo(s)...",
                    decode_max_dim,
                    total
                ),
                (true, false) => tr!(
                    "Scanning faces (%lldpx, SCRFD-10G + AuraFace-v1) across %lld photo(s)...",
                    decode_max_dim,
                    total
                ),
                (false, true) => tr!(
                    "Scanning faces (%lldpx tiled) across %lld photo(s)... (Tip: install SCRFD-10G + AuraFace-v1 in Settings → Face Recognition)",
                    decode_max_dim,
                    total
                ),
                (false, false) => tr!(
                    "Scanning faces (%lldpx) across %lld photo(s)... (Tip: install SCRFD-10G + AuraFace-v1 in Settings → Face Recognition)",
                    decode_max_dim,
                    total
                ),
            }
        } else {
            match (neural, tiled) {
                (true, true) => tr!(
                    "Scanning faces (%lldpx tiled, Apple Vision + AuraFace-v1) across %lld photo(s)...",
                    decode_max_dim,
                    total
                ),
                (true, false) => tr!(
                    "Scanning faces (%lldpx, Apple Vision + AuraFace-v1) across %lld photo(s)...",
                    decode_max_dim,
                    total
                ),
                (false, true) => tr!(
                    "Scanning faces (%lldpx tiled) across %lld photo(s)... (Tip: install AuraFace-v1 in Settings → Face Recognition)",
                    decode_max_dim,
                    total
                ),
                (false, false) => tr!(
                    "Scanning faces (%lldpx) across %lld photo(s)... (Tip: install AuraFace-v1 in Settings → Face Recognition)",
                    decode_max_dim,
                    total
                ),
            }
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
                    app.activity_text = tr!("Face scan: %lld/%lld photos...", processed, total);
                    if app.current_dir.as_ref() == Some(&dir) {
                        let added_now = app.store_scan_results(&dir, batch_results, sim_threshold);
                        total_added += added_now;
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
                    // One reservation around load → merge → save (SwiftUI's folder lease).
                    let persisted = cx
                        .background_executor()
                        .spawn(async move {
                            crate::faces::persist_scan_results_on_disk(&scan_dir_for_bg, bg_results, sim_threshold)
                        })
                        .await;
                    match persisted {
                        Ok((_, added_bg)) => {
                            total_added += added_bg;
                            let _ = this.update(cx, |app, _| app.face_scan_tally.saved_documents += 1);
                        }
                        Err(e) => {
                            let _ = this.update(cx, |app, _| {
                                app.face_scan_tally.save_failed = true;
                                app.status_message = tr!("Failed to save face data: %@", e);
                                app.log_activity(app.status_message.clone(), true);
                            });
                        }
                    }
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
                    if app.save_face_db_logged() {
                        app.face_scan_tally.saved_documents += 1;
                    } else {
                        app.face_scan_tally.save_failed = true;
                    }
                    if !cancelled {
                        app.faces_core_after_scan(total_added, auto_match_kp, cx);
                    }
                }
                let folder_label = dir
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(tr!("folder"));
                let summary = if cancelled {
                    tr!(
                        "Face scan cancelled (%@): %lld/%lld processed, %lld failed, +%lld face(s)",
                        folder_label,
                        processed,
                        total,
                        failed,
                        total_added
                    )
                } else if app.current_dir.as_ref() == Some(&dir) {
                    let face_count = app.face_db.detections.len();
                    let cluster_count = app.face_db.clusters.len();
                    if failed > 0 {
                        tr!(
                            "Face scan complete: %lld face(s) in %lld group(s) (%lld scanned, %lld failed)",
                            face_count,
                            cluster_count,
                            processed,
                            failed
                        )
                    } else {
                        tr!(
                            "Face scan complete: %lld face(s) in %lld group(s) (%lld scanned)",
                            face_count,
                            cluster_count,
                            processed
                        )
                    }
                } else {
                    tr!(
                        "Background face scan complete (%@): %lld scanned, %lld failed, +%lld face(s)",
                        folder_label,
                        processed,
                        failed,
                        total_added
                    )
                };
                app.status_message = summary.clone();
                app.log_activity(summary, failed > 0);
                if app.current_dir.as_ref() == Some(&dir) {
                    app.spawn_face_avatar_loader(dir.clone(), window, cx);
                }
                // "Scan Jerseys Only" / "Scan Faces + Jerseys" waited for this.
                app.face_scan_finished_for_jerseys(&dir, cancelled, window, cx);
                // A reviewed scan records its receipt (after any jersey pass it started).
                app.face_scan_finished_for_review(&dir, cancelled, processed, failed, cx);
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
                // Partial model downloads from a killed session go first, download or not.
                cx.background_executor()
                    .spawn(async {
                        crate::face_models::remove_stale_partial_downloads(
                            &crate::face_models::models_dir(),
                        )
                    })
                    .await;
                let _ = this.update(cx, |app, cx| {
                    app.face_model_download.installed = NeuralFaceStatus::probe();
                    if app.face_model_download.should_auto_download() {
                        let specs = app.face_model_download.installed.auto_download_specs();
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
            tr!(
                "Downloading SCRFD-10G + AuraFace-v1 ONNX models (~%lld MB, SHA-256 verified)...",
                specs.iter().map(|s| s.approx_mb).sum::<u32>()
            )
        } else {
            tr!("Downloading %@ (~%lld MB)...", specs[0].display_name, specs[0].approx_mb)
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
                    app.face_model_download_status = Some(tr!(
                        "Downloading & verifying %@ (~%lld MB)...",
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
                        let msg = tr!(
                            "Installed & SHA-256 verified: %@ (ready for neural face scans)",
                            installed.join(", ")
                        );
                        app.face_model_download_status = Some(msg.clone());
                        app.status_message = msg.clone();
                        app.log_activity(msg, false);
                    }
                    Err(err) if err.kind == FaceModelDownloadFailure::Cancelled => {
                        let msg = tr!("Face model download cancelled. Download it any time from the face bar or Settings → Face Recognition.").to_string();
                        app.face_model_download_status = Some(msg.clone());
                        app.status_message = msg.clone();
                        app.log_activity(msg, false);
                    }
                    Err(err) => {
                        let offline = err.kind == FaceModelDownloadFailure::Offline;
                        let msg = if offline {
                            tr!("Face model download failed (offline?): %@", err)
                        } else {
                            tr!("Face model download failed: %@", err)
                        };
                        app.face_model_download_status = Some(tr!("Failed: %@", err));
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
        self.face_model_download_status = Some(tr!("Cancelling model download...").to_string());
        cx.notify();
    }

    pub(crate) fn remove_face_model(&mut self, kind: FaceModelKind, cx: &mut Context<Self>) {
        let spec = match kind {
            FaceModelKind::Scrfd10gDetector => &SCRFD_10G_SPEC,
            FaceModelKind::AuraFaceRecognizer => &AURAFACE_SPEC,
        };
        match remove_installed_model(spec) {
            Ok(()) => {
                let msg = tr!("Removed %@", spec.filename);
                self.face_model_download_status = Some(msg.clone());
                self.status_message = msg;
                // Remember the explicit removal so launch won't silently re-download it.
                self.face_model_download
                    .record_user_removal(NeuralFaceStatus::probe());
                self.save_workspace_settings();
            }
            Err(err) => {
                let msg = tr!("Failed to remove %@: %@", spec.filename, err);
                self.face_model_download_status = Some(msg.clone());
                self.status_message = msg;
                self.face_model_download.installed = NeuralFaceStatus::probe();
            }
        }
        cx.notify();
    }

    pub(super) fn spawn_face_avatar_loader(&self, dir: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let jobs: Vec<(crate::face_id::FaceId, crate::face_id::FaceId, PathBuf, crate::faces::FaceBox)> = self
            .face_db
            .clusters
            .iter()
            .filter(|c| !c.ignored)
            .filter_map(|c| {
                let rep = self.face_db.representative_detection(c.id)?;
                Some((c.id, rep.id, dir.join(&rep.photo_name), rep.bbox))
            })
            .collect();
        if jobs.is_empty() {
            return;
        }
        let decoder = self.decoder.clone();

        cx.spawn_in(window, async move |this, cx| {
            // SwiftUI's stored face thumbnails first: one small JPEG per group, where cropping
            // from the source decodes a whole photo and, for a folder with hundreds of groups,
            // kept the thread pool from the folder's own thumbnails.
            let folder = dir.clone();
            let (stored, missing) = cx
                .background_executor()
                .spawn(async move {
                    let mut stored = Vec::new();
                    let mut missing = Vec::new();
                    for (cid, face_id, path, bbox) in jobs {
                        match crate::face_data_store::load_thumbnail(&folder, face_id)
                            .and_then(|jpeg| stored_face_avatar(&jpeg))
                        {
                            Some(avatar) => stored.push((cid, avatar)),
                            None => missing.push((cid, path, bbox)),
                        }
                    }
                    (stored, missing)
                })
                .await;
            let still_here = this
                .update(cx, |app, cx| {
                    if app.current_dir.as_ref() != Some(&dir) {
                        return false;
                    }
                    if !stored.is_empty() {
                        app.face_avatars.extend(stored);
                        cx.notify();
                    }
                    true
                })
                .unwrap_or(false);
            if !still_here || missing.is_empty() {
                return;
            }
            // Groups without a stored thumbnail are cropped from their photos on two threads
            // of their own, so the thumbnail loader keeps the shared pool.
            let cropped = cx
                .background_executor()
                .spawn(async move {
                    use rayon::prelude::*;
                    let crop = move || {
                        missing
                            .into_par_iter()
                            .filter_map(|(cid, path, bbox)| {
                                let img = decoder.load_preview_dynamic(&path, 512).ok()?;
                                let render = crop_face_avatar(&img, bbox)?;
                                Some((cid, render))
                            })
                            .collect::<Vec<_>>()
                    };
                    match rayon::ThreadPoolBuilder::new().num_threads(2).build() {
                        Ok(pool) => pool.install(crop),
                        Err(_) => crop(),
                    }
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.current_dir.as_ref() != Some(&dir) {
                    return;
                }
                app.face_avatars.extend(cropped);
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
        self.apply_named_faces_to_photos(indices, cx);
    }

    /// Write Names for the photos at `indices`: the named faces left to right, then (Sports
    /// lens) confirmed jersey players, keeping names already in Person Shown. Records the face
    /// names as applied, for the write status (SwiftUI PR #187).
    pub(super) fn apply_named_faces_to_photos(&mut self, indices: Vec<usize>, cx: &mut Context<Self>) {
        // Sports lens: confirmed jersey claims write too, after the face names (S16).
        let claim_names = if self.sports_lens_active() {
            if self.sync_jersey_session_with_face_db() {
                self.sports.ui.db_dirty = true;
                self.request_jersey_save(cx);
            }
            self.jersey_review_session()
                .map(|s| crate::jersey_faces::confirmed_claim_names_by_photo(&s.data))
                .unwrap_or_default()
        } else {
            Default::default()
        };
        let mut updated_photos = 0usize;
        let mut written: Vec<String> = Vec::new();
        for idx in indices {
            let Some(entry) = self.photos.get(idx) else {
                continue;
            };
            let mut persons = self.face_db.named_persons_left_to_right(&entry.file_name);
            let key = crate::swift_url::normalize(&entry.file_name, crate::swift_url::Form::Nfc);
            if let Some(extra) = claim_names.get(&key) {
                crate::jersey_faces::merge_names(&mut persons, extra.iter().map(String::as_str));
            }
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
            written.push(entry.file_name.clone());
            updated_photos += 1;
        }
        self.record_written_person_shown_names(&written);
        self.sync_form_from_selection();
        self.status_message = if updated_photos == 0 {
            tr!("No named face clusters yet — click a face cluster to name a person first.").to_string()
        } else {
            tr!("Applied named faces (L→R, preserving manual names) on %lld photo(s)", updated_photos)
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
            self.status_message = tr!("Name this face group first before applying to photos.").to_string();
            cx.notify();
            return;
        };
        let photo_names = self.face_db.photos_for_cluster(cluster_id);
        let mut updated = 0usize;
        let mut written: Vec<String> = Vec::new();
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
            written.push(entry.file_name.clone());
            updated += 1;
        }
        self.record_written_person_shown_names(&written);
        self.sync_form_from_selection();
        self.status_message = tr!("Applied “%@” (L→R) to %lld photo(s)", person_name, updated);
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
            self.status_message = tr!("Viewing %@ with face overlays", file_name);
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
        self.save_face_db_logged();
        self.active_input = None;
        self.status_message = if resolved_name.is_empty() {
            tr!("Cleared face cluster name").to_string()
        } else if surviving != cid {
            tr!("Merged into existing person “%@”", resolved_name)
        } else {
            tr!("Named face group “%@” — click Apply to write Person Shown to IPTC/XMP", resolved_name)
        };
        cx.notify();
    }

    pub(super) fn apply_team_metadata_to_selection(&mut self, team_id: &str, cx: &mut Context<Self>) {
        let Some(team) = self.team_store.teams.iter().find(|t| t.id == team_id).cloned() else {
            return;
        };
        let targets = self.selected_indices_in_display_order();
        if targets.is_empty() {
            self.status_message = tr!("Select at least one photo to apply team metadata.").to_string();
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
        self.status_message = tr!(
            "Applied team “%@” organization & keywords to %lld photo(s)",
            team.name,
            count
        );
        cx.notify();
    }


}

/// Whether the sidebar footer currently shows the face model download label, in English or
/// in the UI language (`face_model_progress_label`'s keys).
fn is_face_model_activity(text: &str) -> bool {
    let downloading = crate::l10n::tr("Downloading face model (%lld%%)");
    let downloading_prefix = downloading.split('%').next().unwrap_or_default().trim_end();
    text.starts_with("Downloading face model")
        || text.starts_with("Preparing face model")
        || text == crate::l10n::tr("Preparing face model…")
        || (!downloading_prefix.is_empty() && text.starts_with(downloading_prefix))
}

/// A face group avatar from SwiftUI's stored face thumbnail (`.face_data/thumbnails`), at the
/// size `crop_face_avatar` makes.
fn stored_face_avatar(jpeg: &[u8]) -> Option<std::sync::Arc<gpui::RenderImage>> {
    let img = image::load_from_memory(jpeg).ok()?;
    let img = img.resize_to_fill(88, 88, image::imageops::FilterType::Triangle);
    let (w, h, bgra) = crate::decoder::dynamic_to_bgra8(&img);
    crate::decoder::bgra8_to_render_image(w, h, bgra).map(std::sync::Arc::new)
}
