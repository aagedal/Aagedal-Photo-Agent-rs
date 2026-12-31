use super::*;

impl PhotoApp {
    // -------------------------------------------------------------------------
    // Directory scanning, progressive thumbnails + metadata loading
    // -------------------------------------------------------------------------

    pub(super) fn open_folder_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Select Photo Folder".into()),
        });

        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await
                && let Some(dir) = paths.into_iter().next()
            {
                let _ = this.update_in(cx, |app, window, cx| {
                    app.load_directory(dir, window, cx);
                });
            }
        })
        .detach();
    }

    pub(super) fn load_demo_samples(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.activity_text = "Generating demo assignment photos...".to_string();
        self.status_message = self.activity_text.clone();
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { ensure_demo_folder() })
                .await;
            let _ = this.update_in(cx, |app, window, cx| match res {
                Ok(dir) => app.load_directory(dir, window, cx),
                Err(err) => {
                    app.activity_text = "Idle".to_string();
                    app.status_message = format!("Failed to generate demo photos: {err}");
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn load_directory(&mut self, dir: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let perf_started = Instant::now();
        self.flush_background_face_saves();
        // Focusing a pane shows its folder without counting as opening it (SwiftUI only
        // tracks folders the user opens).
        if self.current_dir.as_deref() != Some(dir.as_path()) && !self.panes.activating {
            crate::recent_folders::track(crate::swift_defaults::shared(), &dir);
            crate::menus::refresh(cx);
        }
        // Thumbnails are shared by every pane: keep the ones other on-screen panes show.
        // Dropping the images is enough: GPUI frees the atlas tiles of dropped images after
        // the update, while `drop_image` per thumbnail is quadratic in the atlas size and
        // froze the window for seconds on 2,000-photo folders.
        let keep = self.pane_thumbnail_keep_set();
        self.thumbnails.retain(|path, _| keep.contains(path));
        for (_, (_, _, prev)) in self.preview_cache.drain() {
            let _ = window.drop_image(prev);
        }
        self.preview_order.clear();
        self.preview_inflight.clear();
        self.hdr_preview_cache.clear();
        self.rendered_hdr_linear = None;
        if let Some(ref host) = self.edr_host {
            host.set_hidden(true);
        }
        self.face_avatars.clear();
        self.face_detection_avatars.clear();
        self.expanded_face_cluster = None;
        self.selected_face_detections.clear();
        self.face_move_picker_open = false;
        if let Some(prev) = self.rendered_preview.take() {
            let _ = window.drop_image(prev);
        }
        if let Some(prev) = self.scope_image.take() {
            let _ = window.drop_image(prev);
        }
        for (_, img) in self.develop_multi_scope_images.drain() {
            let _ = window.drop_image(img);
        }
        for (_, img) in self.compare_version_previews.drain() {
            let _ = window.drop_image(img);
        }
        if let Some(img) = self.analysis_rendered_image.take() {
            let _ = window.drop_image(img);
        }
        self.analysis_rendered_key = None;
        if let Some(img) = self.analysis_scope_image.take() {
            let _ = window.drop_image(img);
        }
        for (_, img) in self.analysis_multi_scope_images.drain() {
            let _ = window.drop_image(img);
        }
        if let Some(img) = self.analysis_selection_waveform.take() {
            let _ = window.drop_image(img);
        }
        if let Some(img) = self.analysis_selection_vectorscope.take() {
            let _ = window.drop_image(img);
        }
        self.analysis_selection_pixel_dims = None;
        self.analysis_scope_full_bgra = None;
        self.analysis_scope_selection_bgra = None;
        self.last_develop_scope_bgra = None;
        self.analysis_sha256_cache.clear();
        self.analysis_sha256_inflight.clear();
        self.meta_tools_preview_key = None;

        self.thumb_load_gen += 1;
        let generation = self.thumb_load_gen;
        crate::perf_log::folder_load_begin(generation, &dir);
        self.loupe_load_gen += 1;
        self.edit_load_gen += 1;
        self.compare_version_gen += 1;
        self.is_developing_raw = false;
        self.thumb_loaded_count = 0;
        self.failed_thumbnails.clear();
        self.auto_draft_unsure.clear();
        if let Ok(mut baselines) = self.xmp_baselines.lock() {
            baselines.clear();
        }
        for (_, old_img) in self.compare_version_previews.drain() {
            let _ = window.drop_image(old_img);
        }
        if let Some(old) = self.export_preview_ref_img.take() {
            let _ = window.drop_image(old);
        }
        if let Some(old) = self.export_preview_enc_img.take() {
            let _ = window.drop_image(old);
        }
        self.metadata_map.clear();
        self.technical_map.clear();
        self.edits.clear();
        self.edit_undo_stack.clear();
        self.edit_redo_stack.clear();
        self.browser_undo_stack.clear();
        self.browser_redo_stack.clear();
        self.fingerprints.retain(|path, _| keep.contains(path));
        self.similarity_ref = None;
        self.similarity_scores.clear();
        self.is_analyzing_similarity = false;
        self.similarity_done = 0;
        self.similarity_total = 0;
        self.similarity_gen += 1;
        self.selected_indices.clear();
        self.primary_index = None;
        self.compare_select_index = None;
        self.compare_candidate_index = None;
        self.compare_burst_indices.clear();
        self.compare_eliminated_stack.clear();
        self.compare_version_photo = None;
        self.filter_colors.clear();
        self.filter_min_rating = 0;
        self.star_filter_mode = StarFilterMode::AtLeast;
        self.filter_face_cluster = None;
        self.quick_filter = QuickFilter::All;
        self.search_input.clear();
        self.working = None;
        self.working_proxy_interactive = None;
        self.edit_base_cache = None;
        self.editing_path = None;
        self.close_detached_scopes_if_leaving(ViewMode::Browser, cx);
        self.mode = ViewMode::Browser;
        self.active_input = None;
        self.context_menu = None;
        self.rename_plan_dirty = true;
        self.reset_zoom_pan();

        self.subfolders = list_subdirectories(&dir);
        self.locations = list_system_locations();
        self.face_db = match FaceDatabase::load_detailed(&dir) {
            crate::faces::FaceDataLoad::Loaded(db) => db,
            crate::faces::FaceDataLoad::Missing => FaceDatabase::new_for_absent_file(),
            crate::faces::FaceDataLoad::Corrupt(moved) => {
                // SwiftUI moves an unreadable face_data.json aside and starts fresh.
                let msg = match moved {
                    Some(p) => format!("Face data was unreadable and was moved to {}", p.display()),
                    None => "Face data was unreadable; faces will be rescanned".to_string(),
                };
                self.log_activity(msg, true);
                FaceDatabase::new_for_absent_file()
            }
        };
        self.uploaded_tracker = UploadedTracker::load(&dir);
        self.folder_trash_items = list_folder_trash(&dir);
        self.confirm_empty_trash = false;
        self.toolbar_popover = ToolbarPopover::None;
        self.show_folder_people_editor = false;
        self.folder_quick_people_undo = None;
        self.deliver_scope = DeliverSelectionScope::Selected;
        self.panes.context_menu = None;
        self.refresh_active_folder_mission_context(&dir);
        self.load_folder_match_roster(&dir);
        self.load_folder_jersey_state(dir.clone(), window, cx);

        match scan_directory(&dir) {
            Ok(entries) => {
                let raw_count = entries.iter().filter(|e| e.is_raw).count();
                if !entries.is_empty() {
                    // Safely pre-select last edited/reviewed photo if it belongs to this folder (PR #155)
                    let restored_idx = self
                        .last_selected_photo_path
                        .as_ref()
                        .and_then(|p| entries.iter().position(|e| &e.path == p))
                        .unwrap_or(0);
                    self.selected_indices.insert(restored_idx);
                    self.primary_index = Some(restored_idx);
                }
                self.activity_text = format!("Loading {} photos...", entries.len());
                self.log_activity(
                    format!(
                        "Opened {} ({} photos, {} RAW)",
                        dir.file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or("folder"),
                        entries.len(),
                        raw_count
                    ),
                    false,
                );
                self.status_message = format!(
                    "Loaded {} photos ({} RAW) in {}",
                    entries.len(),
                    raw_count,
                    dir.display()
                );
                if crate::trash::uses_system_trash() && !self.folder_trash_items.is_empty() {
                    // Photos trashed by an older version still sit in `.apa_trash/`; offer them back.
                    self.status_message.push_str(&format!(
                        " — {} photo(s) from an older version are in this folder's .apa_trash. \
                         Open Legacy Trash in the sidebar to restore or empty them.",
                        self.folder_trash_items.len()
                    ));
                }
                self.current_dir = Some(dir.clone());
                self.note_active_pane_folder(&dir);
                self.save_workspace_settings();
                // SwiftUI's Open Recent list (`recentFolders`) is already updated at the
                // start of `load_directory` via `recent_folders::track`.
                self.photos = entries;
                self.rebuild_paired_raw_index();
                let restored = self.restore_pane_folder_cache(&dir);
                self.prune_selection_to_visible(window);
                self.focus_handle.focus(window, cx);
                if let Some(pending_tab) = self.pending_startup_workspace_tab.take()
                    && let Some(first_idx) = self.primary_index
                {
                    match pending_tab {
                        PrimaryWorkspaceTab::Develop => {
                            self.open_in_editor(first_idx, window, cx);
                        }
                        PrimaryWorkspaceTab::Review => {
                            self.open_in_caption(first_idx, window, cx);
                        }
                        _ => {}
                    }
                }
                cx.notify();

                self.spawn_thumbnail_and_metadata_loader(generation, restored, window, cx);
                if !self.face_db.clusters.is_empty() {
                    self.spawn_face_avatar_loader(dir, window, cx);
                }
                crate::perf_log::mark(
                    "load_directory_sync",
                    format_args!("ms={:.1} photos={}", crate::perf_log::ms(perf_started.elapsed()), self.photos.len()),
                );
            }
            Err(err) => {
                self.activity_text = "Idle".to_string();
                self.status_message = format!("Error scanning folder: {err}");
                cx.notify();
            }
        }
    }


    pub(super) fn refresh_active_folder_mission_context(&mut self, dir: &Path) {
        if let Some((loaded, owner)) = load_folder_mission_context_with_owner(dir) {
            let reconciled = self.mission_store.reconcile_opened_folder(&owner, loaded);
            save_mission_store(&self.mission_store);
            // Mission teams reach the folder through its match setup (see
            // `load_folder_match_roster`), not by activating teams library-wide.
            self.active_folder_mission_context = Some(reconciled);
            self.active_folder_mission_owner = Some(owner);
        } else if let Some(m) = self.mission_store.mission_for_folder(dir).cloned() {
            let ctx = m.make_folder_context(now_unix_ms());
            let _ = save_folder_mission_context(&ctx, dir);
            self.active_folder_mission_context = Some(ctx);
            self.active_folder_mission_owner = Some(dir.to_path_buf());
        } else {
            self.active_folder_mission_context = None;
            self.active_folder_mission_owner = Some(dir.to_path_buf());
        }
    }

    /// The active folder's Mission people (SwiftUI `activeFolderMissionContext.prioritizedPeople`).
    pub(super) fn folder_mission_people(&self) -> Vec<MissionPerson> {
        self.active_folder_mission_context
            .as_ref()
            .map(|c| c.prioritized_people.clone())
            .or_else(|| {
                self.current_dir
                    .as_deref()
                    .and_then(|d| self.mission_store.mission_for_folder(d))
                    .map(|m| m.prioritized_people.clone())
            })
            .unwrap_or_default()
    }

    /// The folder's numbered priority slots (SwiftUI `FolderPrioritizedPeopleMerger.slots`):
    /// Mission people, then the folder's Match/Event Roster players, then staff. Without a saved
    /// roster, the Mission's match setup (`makeMatchRoster`) or, Rust-only, the library's first
    /// two active teams stand in for one.
    pub(super) fn folder_slot_entries(&self) -> Vec<crate::folder_slots::FolderSlot> {
        use crate::match_roster::{MatchMode, MatchRoster, TeamSide};
        let mission_people = self.folder_mission_people();
        if let Some(roster) = self.sports.match_roster.as_ref().filter(|r| r.is_ready()) {
            return crate::folder_slots::folder_prioritized_slots(&mission_people, Some(roster));
        }
        let folder = self.current_dir.clone().unwrap_or_default();
        let from_mission = self
            .active_folder_mission_context
            .as_ref()
            .and_then(|c| self.mission_store.mission(&c.mission_id))
            .and_then(|m| m.match_configuration.as_ref())
            .and_then(|config| {
                let config = crate::mission_match_seed::with_library_snapshots(config, &self.team_store);
                crate::mission_match_seed::make_match_roster(&config, &folder)
            });
        let seeded = from_mission.or_else(|| {
            let mut active = self
                .team_store
                .active_team_ids
                .iter()
                .filter_map(|id| self.team_store.team(id));
            let mut roster = MatchRoster::new(&folder);
            roster.mode = Some(MatchMode::Team);
            roster.set_team(TeamSide::Home, Some(active.next()?));
            roster.set_team(TeamSide::Away, active.next());
            Some(roster)
        });
        crate::folder_slots::folder_prioritized_slots(&mission_people, seeded.as_ref())
    }

    /// The slots as SwiftUI's `prioritizedWithCodes` typeahead entries: name, slot badge
    /// (`"3 · vg7"`) and shortcut codes.
    pub(super) fn prioritized_typeahead_entries(&self) -> Vec<(String, Option<String>, Vec<String>)> {
        self.folder_slot_entries()
            .into_iter()
            .map(|entry| (entry.person.name, Some(entry.slot.slot_badge()), entry.slot.shortcut_codes))
            .collect()
    }

    /// Normalize a directory path key to avoid trailing-slash mismatches in sidebar caches (`7b76fd6d`).
    pub(super) fn normalize_dir_key(path: &Path) -> PathBuf {
        let s = path.to_string_lossy();
        let trimmed = s.trim_end_matches('/');
        if trimmed.is_empty() {
            PathBuf::from("/")
        } else {
            PathBuf::from(trimmed)
        }
    }

    pub(super) fn sidebar_dir_matches(a: &Path, b: &Path) -> bool {
        Self::normalize_dir_key(a) == Self::normalize_dir_key(b)
    }

    pub(super) fn is_sidebar_dir_expanded(&self, dir: &Path) -> bool {
        let key = Self::normalize_dir_key(dir);
        self.sidebar_expanded_dirs.contains(&key)
    }

    pub(super) fn toggle_sidebar_dir_expanded(&mut self, dir: &Path, cx: &mut Context<Self>) {
        let key = Self::normalize_dir_key(dir);
        if self.sidebar_expanded_dirs.contains(&key) {
            self.sidebar_expanded_dirs.remove(&key);
        } else {
            let children = list_subdirectories(&key);
            self.sidebar_children_cache.insert(key.clone(), children);
            self.sidebar_expanded_dirs.insert(key);
        }
        cx.notify();
    }

    /// Expand all ancestor directories from any matching Favorite or Location down to `target`
    /// (re-listing each parent on cache miss so newly created subfolders appear immediately).
    pub(super) fn expand_sidebar_to_dir(&mut self, target: &Path) {
        let norm_target = Self::normalize_dir_key(target);
        let mut roots: Vec<PathBuf> = self
            .favorites
            .iter()
            .map(|p| Self::normalize_dir_key(p))
            .collect();
        for loc in &self.locations {
            roots.push(Self::normalize_dir_key(&loc.path));
        }
        for root in roots {
            if norm_target == root || norm_target.starts_with(&root) {
                let mut cursor = root.clone();
                self.sidebar_expanded_dirs.insert(cursor.clone());
                self.sidebar_children_cache
                    .insert(cursor.clone(), list_subdirectories(&cursor));
                if let Ok(rel) = norm_target.strip_prefix(&root) {
                    for comp in rel.components() {
                        cursor = cursor.join(comp);
                        if cursor != norm_target {
                            self.sidebar_expanded_dirs.insert(cursor.clone());
                            self.sidebar_children_cache
                                .insert(cursor.clone(), list_subdirectories(&cursor));
                        }
                    }
                }
            }
        }
        if let Some(parent) = norm_target.parent() {
            let pkey = Self::normalize_dir_key(parent);
            self.sidebar_children_cache
                .insert(pkey, list_subdirectories(parent));
        }
    }

    pub(super) fn refresh_sidebar_tree(&mut self, cx: &mut Context<Self>) {
        self.locations = list_system_locations();
        if let Some(cur) = self.current_dir.clone() {
            self.subfolders = list_subdirectories(&cur);
            self.sidebar_children_cache
                .insert(Self::normalize_dir_key(&cur), self.subfolders.clone());
        }
        let expanded: Vec<PathBuf> = self.sidebar_expanded_dirs.iter().cloned().collect();
        for dir in expanded {
            if dir.is_dir() {
                self.sidebar_children_cache
                    .insert(dir.clone(), list_subdirectories(&dir));
            } else {
                self.sidebar_expanded_dirs.remove(&dir);
                self.sidebar_children_cache.remove(&dir);
            }
        }
        self.status_message = "Refreshed sidebar folders & mounted volumes".to_string();
        cx.notify();
    }

    /// Reveal a folder in macOS Finder / Linux file manager (PR #156).
    pub(super) fn reveal_folder_in_finder(&mut self, dir: &Path, cx: &mut Context<Self>) {
        self.panes.context_menu = None;
        #[cfg(target_os = "macos")]
        let _ = std::process::Command::new("open").arg(dir).spawn();
        #[cfg(not(target_os = "macos"))]
        let _ = std::process::Command::new("xdg-open").arg(dir).spawn();
        self.status_message = format!("Revealed {} in Finder", dir.display());
        cx.notify();
    }

    /// Two-tier thumbnail + metadata loader: prioritizes currently visible/selected viewport photos
    /// first ahead of off-screen prefetch, and isolates view-only PSD/PSB files from XMP edits.
    pub(super) fn spawn_thumbnail_and_metadata_loader(
        &self,
        generation: u64,
        restored: super::pane_cache::RestoredBaselines,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.photos.is_empty() {
            return;
        }
        let anchor = self.primary_index.unwrap_or(0).min(self.photos.len() - 1);
        let visible_start = anchor.saturating_sub(8);
        let visible_end = (anchor + 24).min(self.photos.len());

        // Tier 1: visible viewport window around active photo; Tier 2: remaining off-screen prefetch
        let mut paths: Vec<PathBuf> = Vec::with_capacity(self.photos.len());
        for i in visible_start..visible_end {
            paths.push(self.photos[i].path.clone());
        }
        for i in 0..visible_start {
            paths.push(self.photos[i].path.clone());
        }
        for i in visible_end..self.photos.len() {
            paths.push(self.photos[i].path.clone());
        }
        let decoder = self.decoder.clone();
        // Thumbnails another pane already loaded are reused, not decoded again; for photos
        // restored from a pane's cache, only while the file's size and time are unchanged.
        let cached: Arc<HashMap<PathBuf, Option<(u64, Option<String>)>>> = Arc::new(
            paths
                .iter()
                .filter(|p| self.thumbnails.contains_key(*p))
                .map(|p| {
                    let stamp = restored
                        .contains_key(p)
                        .then(|| self.technical_map.get(p).map(|t| (t.file_size_bytes, t.modified.clone())))
                        .flatten();
                    (p.clone(), stamp)
                })
                .collect(),
        );

        cx.spawn_in(window, async move |this, cx| {
            // Tier 1 (first 24 visible thumbnails): flush in small batches of 4 for instant feedback;
            // Tier 2 (remaining off-screen photos): flush in batches of 24 to minimize UI re-renders.
            let mut offset = 0usize;
            while offset < paths.len() {
                let chunk_size = if offset < 24 { 4 } else { 24 };
                let end = (offset + chunk_size).min(paths.len());
                let chunk_paths = paths[offset..end].to_vec();
                offset = end;
                let dec = decoder.clone();
                let cached = cached.clone();
                let restored = restored.clone();
                let batch = cx
                    .background_executor()
                    .spawn(async move {
                        use rayon::prelude::*;
                        chunk_paths
                            .into_par_iter()
                            .map(|path| {
                                let (mut bundle, xmp_rev) =
                                    crate::perf_log::timed(&crate::perf_log::FOLDER_META_NS, || {
                                        (read_metadata(&path), sidecar_xmp_revision(&path))
                                    });
                                // View-only PSD/PSB files never inherit same-stem XMP Develop edits
                                if is_view_only_path(&path) {
                                    bundle.edits = None;
                                }
                                let reuse_thumb = match cached.get(&path) {
                                    None => false,
                                    Some(None) => true,
                                    Some(Some((len, modified))) => {
                                        *len == bundle.technical.file_size_bytes
                                            && *modified == bundle.technical.modified
                                    }
                                };
                                let thumb_ready = (!reuse_thumb)
                                    .then(|| {
                                        crate::perf_log::timed(&crate::perf_log::FOLDER_THUMB_NS, || {
                                            dec.load_thumbnail(&path, THUMB_MAX_EDGE).ok()
                                        })
                                    })
                                    .flatten()
                                    .and_then(|thumb| {
                                        let fp = VisualFingerprint::from_bgra8(
                                            &thumb.bgra,
                                            thumb.width,
                                            thumb.height,
                                        );
                                        let render_img = bgra8_to_render_image(
                                            thumb.width,
                                            thumb.height,
                                            thumb.bgra.clone(),
                                        )?;
                                        Some((
                                            fp,
                                            ThumbnailEntry {
                                                image: Arc::new(render_img),
                                                bgra: thumb.bgra,
                                                width: thumb.width,
                                                height: thumb.height,
                                            },
                                        ))
                                    });
                                (path, bundle, xmp_rev, thumb_ready)
                            })
                            .collect::<Vec<_>>()
                    })
                    .await;

                let keep_going = this
                    .update_in(cx, |app, window, cx| {
                        if app.thumb_load_gen != generation {
                            return false;
                        }
                        let primary_path = app
                            .primary_index
                            .and_then(|i| app.photos.get(i))
                            .map(|e| e.path.clone());
                        let mut primary_updated = false;

                        for (path, bundle, xmp_rev, thumb_ready) in batch {
                            if primary_path.as_ref() == Some(&path) {
                                primary_updated = true;
                            }
                            let restored_baseline = restored.get(&path);
                            if let Ok(mut map) = app.xmp_baselines.lock() {
                                match restored_baseline {
                                    // Re-read after a pane came back: the fresh revision
                                    // replaces the cached one unless a write moved it since.
                                    Some(Some(old)) => {
                                        if map.get(&path) == Some(old) {
                                            map.insert(path.clone(), xmp_rev);
                                        }
                                    }
                                    _ => {
                                        map.entry(path.clone()).or_insert(xmp_rev);
                                    }
                                }
                            }
                            app.metadata_map.insert(path.clone(), bundle.metadata);
                            app.technical_map.insert(path.clone(), bundle.technical);
                            if let Some(ed) = bundle.edits {
                                app.edits.insert(path.clone(), ed);
                            } else if restored_baseline.is_some() {
                                // Edits restored from the cache that are gone from disk.
                                app.edits.remove(&path);
                            }
                            app.thumb_loaded_count += 1;
                            if let Some((fp, entry)) = thumb_ready {
                                app.fingerprints.insert(path.clone(), fp);
                                app.thumbnails.insert(path, entry);
                            } else if !app.thumbnails.contains_key(&path) {
                                app.failed_thumbnails.insert(path);
                            }
                        }

                        if primary_updated && !app.form.dirty {
                            app.sync_form_from_selection();
                            app.refresh_scope_from_selection(window);
                        }

                        crate::perf_log::folder_load_progress(
                            generation,
                            app.thumb_loaded_count,
                            app.photos.len(),
                        );
                        if app.thumb_loaded_count >= app.photos.len() {
                            app.activity_text = "Idle".to_string();
                        } else {
                            app.activity_text = format!(
                                "Indexing {}/{}...",
                                app.thumb_loaded_count,
                                app.photos.len()
                            );
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);

                if !keep_going {
                    break;
                }
            }
        })
        .detach();
    }

    // -------------------------------------------------------------------------
    // Filtering, sorting & selection
    // -------------------------------------------------------------------------

    /// Return all paired JPEG/RAW sibling indices sharing the same `(parent, stem)` when `pair_raw_jpeg` is active.
    pub(super) fn expand_with_paired_siblings(&self, indices: &[usize]) -> Vec<usize> {
        if !self.pair_raw_jpeg {
            return indices.to_vec();
        }
        let mut stems: HashSet<(PathBuf, String)> = HashSet::new();
        for &i in indices {
            if let Some(e) = self.photos.get(i)
                && let (Some(parent), Some(stem)) = (
                    e.path.parent(),
                    e.path.file_stem().and_then(|s| s.to_str()),
                )
            {
                stems.insert((parent.to_path_buf(), stem.to_ascii_lowercase()));
            }
        }
        let mut out = Vec::with_capacity(indices.len() * 2);
        let mut seen = HashSet::new();
        for &i in indices {
            if seen.insert(i) {
                out.push(i);
            }
        }
        for (i, e) in self.photos.iter().enumerate() {
            if seen.contains(&i) {
                continue;
            }
            if let (Some(parent), Some(stem)) = (
                e.path.parent(),
                e.path.file_stem().and_then(|s| s.to_str()),
            ) && stems.contains(&(parent.to_path_buf(), stem.to_ascii_lowercase()))
            {
                seen.insert(i);
                out.push(i);
            }
        }
        out
    }

    /// Precompute O(1) lookup sets for RAW+JPEG stem pairs in the current folder.
    pub(super) fn rebuild_paired_raw_index(&mut self) {
        self.paired_raw_indices.clear();
        self.paired_jpeg_indices.clear();
        let mut raw_by_stem: HashMap<(PathBuf, String), Vec<usize>> = HashMap::new();
        for (i, e) in self.photos.iter().enumerate() {
            if e.is_raw
                && let (Some(parent), Some(stem)) = (
                    e.path.parent(),
                    e.path.file_stem().and_then(|s| s.to_str()),
                )
            {
                raw_by_stem
                    .entry((parent.to_path_buf(), stem.to_ascii_lowercase()))
                    .or_default()
                    .push(i);
            }
        }
        if raw_by_stem.is_empty() {
            return;
        }
        for (i, e) in self.photos.iter().enumerate() {
            if !e.is_raw
                && let (Some(parent), Some(stem)) = (
                    e.path.parent(),
                    e.path.file_stem().and_then(|s| s.to_str()),
                )
                && let Some(raw_idxs) =
                    raw_by_stem.get(&(parent.to_path_buf(), stem.to_ascii_lowercase()))
            {
                self.paired_jpeg_indices.insert(i);
                for &ri in raw_idxs {
                    self.paired_raw_indices.insert(ri);
                }
            }
        }
    }

    /// True if `idx` is a RAW photo that has a paired JPEG with the same stem in this folder (O(1)).
    pub(super) fn is_paired_raw_card(&self, idx: usize) -> bool {
        self.pair_raw_jpeg && self.paired_raw_indices.contains(&idx)
    }

    pub(super) fn visible_indices(&self) -> Vec<usize> {
        static EMPTY_META: std::sync::OnceLock<PhotoMetadata> = std::sync::OnceLock::new();
        let face_filter_photos: Option<HashSet<String>> = self
            .filter_face_cluster
            .map(|cid| self.face_db.photos_for_cluster(cid));
        let query_lower = self.search_input.value.trim().to_ascii_lowercase();
        let has_faces_set: Option<HashSet<&str>> = (self.quick_filter == QuickFilter::HasFaces)
            .then(|| {
                self.face_db
                    .detections
                    .iter()
                    .map(|f| f.photo_name.as_str())
                    .collect()
            });

        let mut list: Vec<usize> = self
            .photos
            .iter()
            .enumerate()
            .filter(|(idx, entry)| {
                if self.pair_raw_jpeg && self.paired_jpeg_indices.contains(idx) {
                    return false;
                }
                let meta = self.metadata_map.get(&entry.path);
                if !self.filter_colors.is_empty() {
                    let item_color = meta.map(|m| m.color_label).unwrap_or(ColorLabel::None);
                    if !self.filter_colors.contains(&item_color) {
                        return false;
                    }
                }
                let rating = meta.map(|m| m.rating).unwrap_or(0);
                match self.star_filter_mode {
                    StarFilterMode::AtLeast => {
                        if self.filter_min_rating > 0 && rating < self.filter_min_rating {
                            return false;
                        }
                    }
                    StarFilterMode::Exact => {
                        if self.filter_min_rating > 0 && rating != self.filter_min_rating {
                            return false;
                        }
                    }
                    StarFilterMode::Unrated => {
                        if rating != 0 {
                            return false;
                        }
                    }
                }
                if let Some(ref allowed) = face_filter_photos
                    && !allowed.contains(&entry.file_name)
                {
                    return false;
                }
                // Structured filters (SwiftUI BrowserFilterMenu parity)
                match self.filter_person_shown {
                    PersonShownFilter::Any => {}
                    PersonShownFilter::HasPerson => {
                        if meta.map(|m| m.person_shown.is_empty()).unwrap_or(true) {
                            return false;
                        }
                    }
                    PersonShownFilter::NoPerson => {
                        if meta.map(|m| !m.person_shown.is_empty()).unwrap_or(false) {
                            return false;
                        }
                    }
                }
                match self.filter_required_meta {
                    RequiredMetadataFilter::Any => {}
                    RequiredMetadataFilter::Complete => {
                        let empty = EMPTY_META.get_or_init(PhotoMetadata::default);
                        let m = meta.unwrap_or(empty);
                        if !self.missing_required_fields_for_configured(m).is_empty() {
                            return false;
                        }
                    }
                    RequiredMetadataFilter::Incomplete => {
                        let empty = EMPTY_META.get_or_init(PhotoMetadata::default);
                        let m = meta.unwrap_or(empty);
                        if self.missing_required_fields_for_configured(m).is_empty() {
                            return false;
                        }
                    }
                }
                if !self.filter_missing_fields.is_empty() {
                    let empty = EMPTY_META.get_or_init(PhotoMetadata::default);
                    let m = meta.unwrap_or(empty);
                    if !self
                        .filter_missing_fields
                        .iter()
                        .all(|field| field.is_missing_in(m))
                    {
                        return false;
                    }
                }
                match self.quick_filter {
                    QuickFilter::All => {}
                    QuickFilter::RawOnly => {
                        if !entry.is_raw {
                            return false;
                        }
                    }
                    QuickFilter::EditedOnly => {
                        let edited = self
                            .edits
                            .get(&entry.path)
                            .map(|e| !e.is_identity())
                            .unwrap_or(false);
                        if !edited {
                            return false;
                        }
                    }
                    QuickFilter::HasMetadata => {
                        let has_meta = meta
                            .map(|m| m.has_descriptive_content())
                            .unwrap_or(false);
                        if !has_meta {
                            return false;
                        }
                    }
                    QuickFilter::MissingCaption => {
                        let has_caption = meta
                            .map(|m| {
                                !m.headline.trim().is_empty() || !m.description.trim().is_empty()
                            })
                            .unwrap_or(false);
                        if has_caption {
                            return false;
                        }
                    }
                    QuickFilter::HasFaces => {
                        let has_face = has_faces_set
                            .as_ref()
                            .is_some_and(|set| set.contains(entry.file_name.as_str()));
                        if !has_face {
                            return false;
                        }
                    }
                    QuickFilter::HasC2pa => {
                        let has_c2pa = self
                            .technical_map
                            .get(&entry.path)
                            .map(|t| t.has_c2pa)
                            .unwrap_or(false);
                        if !has_c2pa {
                            return false;
                        }
                    }
                    QuickFilter::UploadedOnly => {
                        if !self.uploaded_tracker.is_uploaded(&entry.file_name) {
                            return false;
                        }
                    }
                    QuickFilter::RejectedOnly => {
                        let rej = meta.map(|m| m.rejected).unwrap_or(false);
                        if !rej {
                            return false;
                        }
                    }
                }
                if !query_lower.is_empty() {
                    let m = meta.unwrap_or_else(|| EMPTY_META.get_or_init(PhotoMetadata::default));
                    if !m.matches_search_prepared(&entry.file_name, &query_lower) {
                        return false;
                    }
                }
                true
            })
            .map(|(idx, _)| idx)
            .collect();

        let ascending = self.sort_ascending;
        match self.sort_field {
            SortField::Name => {
                // Zero-allocation ASCII-fast case-insensitive sort (falls back to Unicode lowercase)
                list.sort_by(|&a, &b| {
                    let na = &self.photos[a].file_name;
                    let nb = &self.photos[b].file_name;
                    let ord = if na.is_ascii() && nb.is_ascii() {
                        na.bytes()
                            .map(|c| c.to_ascii_lowercase())
                            .cmp(nb.bytes().map(|c| c.to_ascii_lowercase()))
                    } else {
                        na.to_lowercase().cmp(&nb.to_lowercase())
                    };
                    if self.sort_ascending {
                        ord
                    } else {
                        ord.reverse()
                    }
                });
            }
            // The rest look up one key per photo instead of two per comparison (about 22,000
            // comparisons for 2,000 photos: a few ms per call, several calls per selection).
            SortField::DateAdded => {
                sort_keyed(&mut list, ascending, |i| self.photos[i].date_added_secs, Ord::cmp)
            }
            SortField::Size => {
                sort_keyed(&mut list, ascending, |i| self.photos[i].file_size_bytes, Ord::cmp)
            }
            SortField::Rating => sort_keyed(
                &mut list,
                ascending,
                |i| self.metadata_map.get(&self.photos[i].path).map(|m| m.rating).unwrap_or(0),
                Ord::cmp,
            ),
            SortField::Date => sort_keyed(
                &mut list,
                ascending,
                |i| {
                    self.technical_map
                        .get(&self.photos[i].path)
                        .and_then(|t| t.captured.as_deref().or(t.modified.as_deref()))
                        .unwrap_or("")
                },
                Ord::cmp,
            ),
            SortField::Similarity => sort_keyed(
                &mut list,
                ascending,
                |i| self.similarity_scores.get(&self.photos[i].path).copied().unwrap_or(-1.0),
                |a: &f32, b: &f32| b.total_cmp(a),
            ),
        }

        list
    }

    /// Ensure `selected_indices` and `primary_index` only contain currently visible photos
    /// so filtered-out photos can never be accidentally modified or trashed!
    pub(super) fn prune_selection_to_visible(&mut self, window: &mut Window) {
        let visible = self.visible_indices();
        let vis_set: HashSet<usize> = visible.iter().copied().collect();
        self.selected_indices.retain(|i| vis_set.contains(i));
        if self
            .primary_index
            .map(|p| !vis_set.contains(&p))
            .unwrap_or(true)
        {
            self.primary_index = self
                .selected_indices
                .iter()
                .next()
                .copied()
                .or_else(|| visible.first().copied());
        }
        if self.selected_indices.is_empty()
            && let Some(p) = self.primary_index
        {
            self.selected_indices.insert(p);
        }
        self.rename_plan_dirty = true;
        self.sync_form_from_selection();
        self.refresh_scope_from_selection(window);
    }

    /// Scroll the Browser grid container to keep `primary_index` comfortably in view on keyboard navigation.
    pub(super) fn scroll_selected_into_view(&self) {
        if self.mode != ViewMode::Browser {
            return;
        }
        let Some(primary) = self.primary_index else {
            return;
        };
        let visible = self.visible_indices();
        let Some(pos) = visible.iter().position(|&v| v == primary) else {
            return;
        };
        self.scroll_browser_grid_to(&visible, pos);
    }

    /// Auto-save dirty metadata before navigating away if `auto_save_metadata` is enabled.
    pub(super) fn maybe_auto_save_dirty_form(&mut self, cx: &mut Context<Self>) {
        if self.auto_save_metadata && self.form.dirty && !self.selected_indices.is_empty() {
            self.apply_form_to_selection(false, cx);
        }
    }

    /// Resolve the active selected photo index (preferring `primary_index` when valid and
    /// consistent with `selected_indices`, then any selected photo, then the first visible photo).
    pub(super) fn active_selected_photo_index(&self) -> Option<usize> {
        if let Some(p) = self.primary_index
            && p < self.photos.len()
            && (self.selected_indices.is_empty() || self.selected_indices.contains(&p))
        {
            return Some(p);
        }
        if let Some(sel) = self
            .selected_indices
            .iter()
            .copied()
            .find(|&i| i < self.photos.len())
        {
            return Some(sel);
        }
        self.visible_indices().first().copied()
    }

    pub(super) fn select_photo(
        &mut self,
        idx: usize,
        cmd_toggle: bool,
        shift_range: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_handle.focus(window, cx);
        if !cmd_toggle && !shift_range && self.primary_index != Some(idx) {
            self.maybe_auto_save_dirty_form(cx);
        }
        if shift_range
            && let Some(anchor) = self.primary_index
        {
            let visible = self.visible_indices();
            if let (Some(p0), Some(p1)) = (
                visible.iter().position(|&v| v == anchor),
                visible.iter().position(|&v| v == idx),
            ) {
                let (lo, hi) = if p0 <= p1 { (p0, p1) } else { (p1, p0) };
                for &v in &visible[lo..=hi] {
                    self.selected_indices.insert(v);
                }
                self.primary_index = Some(idx);
            }
        } else if cmd_toggle {
            if self.selected_indices.contains(&idx) && self.selected_indices.len() > 1 {
                self.selected_indices.remove(&idx);
                if self.primary_index == Some(idx) {
                    self.primary_index = self.selected_indices.iter().next().copied();
                }
            } else {
                self.selected_indices.insert(idx);
                self.primary_index = Some(idx);
            }
        } else {
            self.selected_indices.clear();
            self.selected_indices.insert(idx);
            self.primary_index = Some(idx);
        }

        self.rename_plan_dirty = true;
        self.sync_form_from_selection();
        self.refresh_scope_from_selection(window);
        cx.notify();
    }

    pub(super) fn select_all_visible(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let visible = self.visible_indices();
        self.selected_indices = visible.iter().copied().collect();
        if self.primary_index.is_none() {
            self.primary_index = visible.first().copied();
        }
        self.sync_form_from_selection();
        self.refresh_scope_from_selection(window);
        cx.notify();
    }

    pub(super) fn grid_columns(&self) -> usize {
        let card_w = self.thumb_card_width;
        let available = (self.grid_width.get() - 28.0).max(card_w);
        let step = card_w + 14.0;
        ((available + 14.0) / step).floor().max(1.0) as usize
    }

    pub(super) fn thumb_height(&self) -> f32 {
        (self.thumb_card_width * 0.68).round()
    }

    pub(super) fn has_active_filters(&self) -> bool {
        !self.filter_colors.is_empty()
            || self.filter_min_rating > 0
            || self.star_filter_mode == StarFilterMode::Unrated
            || self.filter_face_cluster.is_some()
            || self.filter_person_shown != PersonShownFilter::Any
            || self.filter_required_meta != RequiredMetadataFilter::Any
            || !self.filter_missing_fields.is_empty()
            || self.quick_filter != QuickFilter::All
            || !self.search_input.value.trim().is_empty()
    }

    pub(super) fn clear_all_filters(&mut self, cx: &mut Context<Self>) {
        self.filter_colors.clear();
        self.filter_min_rating = 0;
        self.star_filter_mode = StarFilterMode::AtLeast;
        self.filter_face_cluster = None;
        self.filter_person_shown = PersonShownFilter::Any;
        self.filter_required_meta = RequiredMetadataFilter::Any;
        self.filter_missing_fields.clear();
        self.quick_filter = QuickFilter::All;
        self.search_input.clear();
        self.rename_plan_dirty = true;
        self.status_message = "Cleared all filters".to_string();
        cx.notify();
    }

    pub(super) fn apply_thumb_slider_pointer(&mut self, mouse_x: Pixels, cx: &mut Context<Self>) {
        let bounds = self.thumb_slider_bounds.get();
        let w: f32 = bounds.size.width.into();
        if w <= 1.0 {
            return;
        }
        let x: f32 = mouse_x.into();
        let left: f32 = bounds.origin.x.into();
        let t = ((x - left) / w).clamp(0.0, 1.0);
        self.thumb_card_width =
            (THUMB_WIDTH_MIN + t * (THUMB_WIDTH_MAX - THUMB_WIDTH_MIN)).round();
        cx.notify();
    }

    pub(super) fn apply_color_filter_range(&mut self, from_idx: usize, to_idx: usize, paint_on: bool) -> bool {
        let lo = from_idx.min(to_idx);
        let hi = from_idx.max(to_idx).min(ColorLabel::ALL.len() - 1);
        let mut changed = false;
        for &color in &ColorLabel::ALL[lo..=hi] {
            if paint_on {
                changed |= self.filter_colors.insert(color);
            } else {
                changed |= self.filter_colors.remove(&color);
            }
        }
        changed
    }

    pub(super) fn handle_color_filter_drag_move(&mut self, mouse_x: Pixels, cx: &mut Context<Self>) {
        let Some((paint_on, last_idx)) = self.color_filter_drag else {
            return;
        };
        let Some(idx) =
            color_slot_from_x(self.color_filter_bounds.get(), mouse_x, ColorLabel::ALL.len())
        else {
            return;
        };
        let changed = self.apply_color_filter_range(last_idx, idx, paint_on);
        self.color_filter_drag = Some((paint_on, idx));
        if changed {
            cx.notify();
        }
    }

    pub(super) fn handle_star_filter_drag_move(&mut self, mouse_x: Pixels, cx: &mut Context<Self>) {
        let Some(mut drag) = self.star_filter_drag else {
            return;
        };
        let target = star_from_x(self.star_filter_bounds.get(), mouse_x);
        if drag.dragged || target != drag.start_star {
            drag.dragged = true;
            self.star_filter_drag = Some(drag);
            if self.filter_min_rating != target {
                self.filter_min_rating = target;
                cx.notify();
            }
        }
    }

    pub(super) fn deselect_others(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.primary_index {
            self.selected_indices.clear();
            self.selected_indices.insert(p);
            self.sync_form_from_selection();
            self.refresh_scope_from_selection(window);
            self.status_message = "Selection narrowed to primary photo".to_string();
            cx.notify();
        }
    }

    pub(super) fn select_relative(
        &mut self,
        delta: isize,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let visible = self.visible_indices();
        if visible.is_empty() {
            return;
        }
        if !extend {
            self.maybe_auto_save_dirty_form(cx);
        }

        // In Compare mode, Left/Right cycles the right-hand Candidate photo while keeping Select pinned
        if self.mode == ViewMode::Compare {
            let cur_cand = self
                .compare_candidate_index
                .and_then(|sel| visible.iter().position(|&idx| idx == sel))
                .unwrap_or(0);
            let next_pos =
                (cur_cand as isize + delta).clamp(0, (visible.len() - 1) as isize) as usize;
            let next_idx = visible[next_pos];
            self.compare_candidate_index = Some(next_idx);
            self.primary_index = Some(next_idx);
            self.selected_indices.clear();
            self.selected_indices.insert(next_idx);
            self.sync_form_from_selection();
            self.ensure_loupe_and_neighbors_loaded(next_idx, window, cx);
            if let Some(sel_idx) = self.compare_select_index {
                self.ensure_preview_loaded(sel_idx, false, window, cx);
            }
            self.refresh_scope_from_selection(window);
            cx.notify();
            return;
        }

        // A loupe opened on a multi-selection steps through the selected photos only.
        if self.loupe_step_within_selection(delta, extend, &visible, window, cx) {
            return;
        }

        let current_pos = self
            .primary_index
            .and_then(|sel| visible.iter().position(|&idx| idx == sel))
            .unwrap_or(0);
        let next_pos =
            (current_pos as isize + delta).clamp(0, (visible.len() - 1) as isize) as usize;
        let next_idx = visible[next_pos];

        if extend && self.mode == ViewMode::Browser {
            self.selected_indices.insert(next_idx);
        } else {
            self.selected_indices.clear();
            self.selected_indices.insert(next_idx);
        }
        self.primary_index = Some(next_idx);
        self.rename_plan_dirty = true;
        self.sync_form_from_selection();
        self.scroll_selected_into_view();

        match self.mode {
            ViewMode::Edit => {
                self.persist_current_edits_to_xmp();
                self.open_in_editor(next_idx, window, cx);
            }
            ViewMode::Loupe | ViewMode::Caption => {
                self.show_before = false;
                self.reset_zoom_pan();
                self.ensure_loupe_and_neighbors_loaded(next_idx, window, cx);
                self.refresh_scope_from_selection(window);
                cx.notify();
            }
            ViewMode::Browser
            | ViewMode::Compare
            | ViewMode::Faces
            | ViewMode::Planning
            | ViewMode::Deliver
            | ViewMode::Analysis => {
                self.refresh_scope_from_selection(window);
                if self.mode == ViewMode::Analysis {
                    self.refresh_analysis_render(window);
                    self.sync_analysis_geo_for_primary(cx);
                }
                cx.notify();
            }
        }
    }

    pub(super) fn select_edge(&mut self, to_end: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.maybe_auto_save_dirty_form(cx);
        let visible = self.visible_indices();
        let target = if to_end {
            visible.last().copied()
        } else {
            visible.first().copied()
        };
        let Some(idx) = target else {
            return;
        };
        self.selected_indices.clear();
        self.selected_indices.insert(idx);
        self.primary_index = Some(idx);
        self.rename_plan_dirty = true;
        self.sync_form_from_selection();
        self.scroll_selected_into_view();
        match self.mode {
            ViewMode::Edit => {
                self.persist_current_edits_to_xmp();
                self.open_in_editor(idx, window, cx);
            }
            ViewMode::Loupe | ViewMode::Caption => {
                self.reset_zoom_pan();
                self.ensure_loupe_and_neighbors_loaded(idx, window, cx);
                self.refresh_scope_from_selection(window);
                cx.notify();
            }
            ViewMode::Compare => {
                self.compare_candidate_index = Some(idx);
                self.ensure_loupe_and_neighbors_loaded(idx, window, cx);
                if let Some(sel_idx) = self.compare_select_index {
                    self.ensure_preview_loaded(sel_idx, false, window, cx);
                }
                self.refresh_scope_from_selection(window);
                cx.notify();
            }
            ViewMode::Browser
            | ViewMode::Faces
            | ViewMode::Planning
            | ViewMode::Deliver
            | ViewMode::Analysis => {
                self.refresh_scope_from_selection(window);
                if self.mode == ViewMode::Analysis {
                    self.refresh_analysis_render(window);
                    self.sync_analysis_geo_for_primary(cx);
                }
                cx.notify();
            }
        }
    }

    // -------------------------------------------------------------------------
    // Loupe, Compare, Zoom/Pan & High-Res Preview Prefetching
    // -------------------------------------------------------------------------

    pub(super) fn reset_zoom_pan(&mut self) {
        self.zoom_level = 1.0;
        self.pan_x = 0.0;
        self.pan_y = 0.0;
        self.compare_cand_pan_x = 0.0;
        self.compare_cand_pan_y = 0.0;
        self.pan_drag_start = None;
        self.pan_drag_is_candidate = false;
    }

    pub(super) fn toggle_zoom(&mut self, cx: &mut Context<Self>) {
        if self.zoom_level > 1.05 {
            self.reset_zoom_pan();
            self.status_message = "Zoom: Fit".to_string();
        } else {
            self.zoom_level = 2.0;
            self.pan_x = 0.0;
            self.pan_y = 0.0;
            self.status_message = "Zoom: 100% (drag to pan, Z or Esc to fit)".to_string();
        }
        cx.notify();
    }

    pub(super) fn adjust_zoom(&mut self, delta: f32, cx: &mut Context<Self>) {
        let next = (self.zoom_level + delta).clamp(1.0, 4.0);
        if (next - 1.0).abs() < 0.05 {
            self.reset_zoom_pan();
            self.status_message = "Zoom: Fit".to_string();
        } else {
            self.zoom_level = next;
            self.status_message = format!("Zoom: {:.0}%", self.zoom_level * 100.0);
        }
        cx.notify();
    }

    pub(super) fn handle_viewport_scroll(&mut self, ev: &ScrollEvent, cx: &mut Context<Self>) {
        let (dx, dy) = match ev.delta {
            ScrollDelta::Lines(pt) => (pt.x * 28.0, pt.y * 28.0),
            ScrollDelta::Pixels(pt) => (f32::from(pt.x), f32::from(pt.y)),
        };
        if ev.modifiers.shift && self.zoom_level > 1.05 {
            self.pan_x = (self.pan_x + dx).clamp(-1600.0, 1600.0);
            self.pan_y = (self.pan_y + dy).clamp(-1200.0, 1200.0);
            cx.notify();
        } else if dy.abs() > 0.01 {
            let zoom_delta = (dy / 160.0).clamp(-0.35, 0.35);
            self.adjust_zoom(zoom_delta, cx);
        }
    }

}

/// Stable sort of `list` by `key` (computed once per item), reversed when not `ascending`;
/// ties keep their order either way.
fn sort_keyed<K>(
    list: &mut Vec<usize>,
    ascending: bool,
    key: impl Fn(usize) -> K,
    cmp: impl Fn(&K, &K) -> std::cmp::Ordering,
) {
    let mut keyed: Vec<(K, usize)> = list.iter().map(|&i| (key(i), i)).collect();
    keyed.sort_by(|a, b| {
        let ord = cmp(&a.0, &b.0);
        if ascending { ord } else { ord.reverse() }
    });
    list.clear();
    list.extend(keyed.into_iter().map(|(_, i)| i));
}

#[cfg(test)]
mod tests {
    #[test]
    fn keyed_sort_is_stable_both_ways() {
        let keys = [3, 1, 3, 2];
        let mut list = vec![0, 1, 2, 3];
        super::sort_keyed(&mut list, true, |i| keys[i], Ord::cmp);
        assert_eq!(list, vec![1, 3, 0, 2]);
        let mut list = vec![0, 1, 2, 3];
        super::sort_keyed(&mut list, false, |i| keys[i], Ord::cmp);
        assert_eq!(list, vec![0, 2, 3, 1], "ties keep folder order when descending too");
    }
}
