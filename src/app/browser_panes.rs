//! Browser tabs and panes: opening, switching and closing folder tabs, and the split pane.

use super::*;

impl PhotoApp {
    /// Open a new browser tab pointing at the current folder (or Home) and activate it.
    pub(super) fn set_browser_split_mode(
        &mut self,
        mode: BrowserSplitMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.browser_split_mode = mode;
        if mode != BrowserSplitMode::Single && self.secondary_pane.dir.is_none() {
            // Prefer another open tab folder if available, else fall back to current_dir
            let initial_dir = self
                .browser_tabs
                .iter()
                .enumerate()
                .find(|(i, p)| *i != self.active_tab_index && p.is_dir())
                .map(|(_, p)| p.clone())
                .or_else(|| self.current_dir.clone());
            if let Some(dir) = initial_dir {
                self.load_secondary_pane_dir(dir, window, cx);
                return;
            }
        }
        cx.notify();
    }

    pub(super) fn pick_secondary_pane_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Select Folder for Second Browser Pane".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await
                && let Some(dir) = paths.into_iter().next()
            {
                let _ = this.update_in(cx, |app, window, cx| {
                    app.load_secondary_pane_dir(dir, window, cx);
                });
            }
        })
        .detach();
    }

    pub(super) fn load_secondary_pane_dir(
        &mut self,
        dir: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.secondary_pane.load_gen = self.secondary_pane.load_gen.wrapping_add(1);
        let load_gen = self.secondary_pane.load_gen;
        for (_, entry) in self.secondary_pane.thumbnails.drain() {
            let _ = window.drop_image(entry.image);
        }
        self.secondary_pane.selected_indices.clear();
        self.secondary_pane.primary_index = None;
        self.secondary_pane.dir = Some(dir.clone());
        self.secondary_pane.photos = scan_directory(&dir).unwrap_or_default();
        if !self.secondary_pane.photos.is_empty() {
            self.secondary_pane.selected_indices.insert(0);
            self.secondary_pane.primary_index = Some(0);
        }
        let paths: Vec<PathBuf> = self
            .secondary_pane
            .photos
            .iter()
            .map(|e| e.path.clone())
            .collect();
        let decoder = self.decoder.clone();
        cx.spawn_in(window, async move |this, cx| {
            for chunk in paths.chunks(8) {
                let batch_paths = chunk.to_vec();
                let dec = decoder.clone();
                let decoded: Vec<(PathBuf, u32, u32, Vec<u8>)> = cx
                    .background_executor()
                    .spawn(async move {
                        use rayon::prelude::*;
                        batch_paths
                            .par_iter()
                            .filter_map(|p| {
                                let t = dec.load_thumbnail(p, THUMB_MAX_EDGE).ok()?;
                                Some((p.clone(), t.width, t.height, t.bgra))
                            })
                            .collect()
                    })
                    .await;
                let keep_going = this
                    .update_in(cx, |app, _window, cx| {
                        if app.secondary_pane.load_gen != load_gen {
                            return false;
                        }
                        for (p, w, h, bgra) in decoded {
                            if let Some(img) = bgra8_to_render_image(w, h, bgra.clone()) {
                                app.secondary_pane.thumbnails.insert(
                                    p,
                                    ThumbnailEntry {
                                        width: w,
                                        height: h,
                                        bgra,
                                        image: Arc::new(img),
                                    },
                                );
                            }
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
        cx.notify();
    }

    pub(super) fn swap_browser_panes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sec_dir) = self.secondary_pane.dir.clone() else {
            return;
        };
        let pri_dir = self.current_dir.clone();
        self.load_directory(sec_dir, window, cx);
        if let Some(d) = pri_dir {
            self.load_secondary_pane_dir(d, window, cx);
        }
        self.status_message = "Swapped Primary and Secondary browser panes".to_string();
        cx.notify();
    }

    pub(super) fn transfer_between_browser_panes(
        &mut self,
        from_primary: bool,
        move_files: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pri_dir) = self.current_dir.clone() else {
            return;
        };
        let Some(sec_dir) = self.secondary_pane.dir.clone() else {
            return;
        };
        if pri_dir == sec_dir {
            self.status_message =
                "Open a different folder in Pane 2 before copying or moving photos".to_string();
            cx.notify();
            return;
        }
        let (src_paths, dst_dir): (Vec<PathBuf>, PathBuf) = if from_primary {
            let idxs: Vec<usize> = self.selected_indices.iter().copied().collect();
            let expanded = self.expand_with_paired_siblings(&idxs);
            let paths = expanded
                .into_iter()
                .filter_map(|i| self.photos.get(i).map(|e| e.path.clone()))
                .collect();
            (paths, sec_dir.clone())
        } else {
            let paths = self
                .secondary_pane
                .selected_indices
                .iter()
                .filter_map(|&i| self.secondary_pane.photos.get(i).map(|e| e.path.clone()))
                .collect();
            (paths, pri_dir.clone())
        };
        if src_paths.is_empty() {
            self.status_message = "Select photo(s) to copy or move".to_string();
            cx.notify();
            return;
        }
        let mut ok_count = 0usize;
        let mut err_count = 0usize;
        for src in &src_paths {
            match transfer_photo_with_sidecars(src, &dst_dir, move_files) {
                Ok(_) => ok_count += 1,
                Err(_) => err_count += 1,
            }
        }
        let verb = if move_files { "Moved" } else { "Copied" };
        let dir_name = dst_dir
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("folder");
        self.status_message = if err_count > 0 {
            format!("{verb} {ok_count} photo(s) to '{dir_name}' ({err_count} skipped)")
        } else {
            format!("{verb} {ok_count} photo(s) + sidecars to '{dir_name}'")
        };
        self.load_directory(pri_dir, window, cx);
        self.load_secondary_pane_dir(sec_dir, window, cx);
    }

    pub(super) fn select_secondary_photo(&mut self, idx: usize, cmd: bool, shift: bool, cx: &mut Context<Self>) {
        if idx >= self.secondary_pane.photos.len() {
            return;
        }
        if shift && let Some(anchor) = self.secondary_pane.primary_index {
            let (lo, hi) = if anchor <= idx {
                (anchor, idx)
            } else {
                (idx, anchor)
            };
            self.secondary_pane.selected_indices.clear();
            for i in lo..=hi {
                self.secondary_pane.selected_indices.insert(i);
            }
        } else if cmd {
            if self.secondary_pane.selected_indices.contains(&idx)
                && self.secondary_pane.selected_indices.len() > 1
            {
                self.secondary_pane.selected_indices.remove(&idx);
            } else {
                self.secondary_pane.selected_indices.insert(idx);
                self.secondary_pane.primary_index = Some(idx);
            }
        } else {
            self.secondary_pane.selected_indices.clear();
            self.secondary_pane.selected_indices.insert(idx);
            self.secondary_pane.primary_index = Some(idx);
        }
        cx.notify();
    }

    /// Open a folder in an existing tab if already open, or in a new tab (up to 24 tabs) and focus it.
    pub(super) fn open_folder_in_new_tab_or_focus(
        &mut self,
        dir: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        const MAX_BROWSER_TABS: usize = 24;
        let target = dir.canonicalize().unwrap_or(dir);
        if let Some(pos) = self.browser_tabs.iter().position(|t| {
            t.canonicalize().unwrap_or_else(|_| t.clone()) == target
        }) {
            self.switch_browser_tab(pos, window, cx);
        } else if self.current_dir.is_none() || self.browser_tabs.is_empty() {
            self.load_directory(target, window, cx);
        } else if self.browser_tabs.len() < MAX_BROWSER_TABS {
            self.browser_tabs.push(target.clone());
            self.active_tab_index = self.browser_tabs.len() - 1;
            self.load_directory(target, window, cx);
        } else {
            self.load_directory(target, window, cx);
        }
        if self.mode != ViewMode::Browser {
            self.close_detached_scopes_if_leaving(ViewMode::Browser, cx);
            self.set_main_view_mode(ViewMode::Browser);
        }
        cx.notify();
    }

    /// Open multiple imported shoot folders as browser tabs (up to 24 tabs), activating the first.
    pub(super) fn open_imported_folders_as_tabs(
        &mut self,
        folders: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        const MAX_BROWSER_TABS: usize = 24;
        let mut unique: Vec<PathBuf> = Vec::new();
        let mut seen = HashSet::new();
        for f in folders {
            if !f.is_dir() {
                continue;
            }
            let canon = f.canonicalize().unwrap_or(f);
            if seen.insert(canon.clone()) {
                unique.push(canon);
            }
        }
        if unique.is_empty() {
            return;
        }
        let mut first_tab_idx: Option<usize> = None;
        let mut skipped = 0usize;
        for folder in &unique {
            if let Some(pos) = self.browser_tabs.iter().position(|t| {
                t.canonicalize().unwrap_or_else(|_| t.clone()) == *folder
            }) {
                if first_tab_idx.is_none() {
                    first_tab_idx = Some(pos);
                }
            } else if self.browser_tabs.len() < MAX_BROWSER_TABS {
                let idx = self.browser_tabs.len();
                self.browser_tabs.push(folder.clone());
                if first_tab_idx.is_none() {
                    first_tab_idx = Some(idx);
                }
            } else {
                skipped += 1;
            }
        }
        if let Some(idx) = first_tab_idx {
            self.active_tab_index = idx;
            let first_dir = self.browser_tabs[idx].clone();
            self.load_directory(first_dir, window, cx);
        } else if let Some(fallback_folder) = unique.first().cloned() {
            // When all 24 tabs are already occupied by other folders, still load the first
            // imported folder into the active tab so the user isn't left stranded.
            self.load_directory(fallback_folder, window, cx);
            skipped = skipped.saturating_sub(1);
        }
        if skipped > 0 {
            let opened = unique.len().saturating_sub(skipped);
            self.status_message = format!(
                "Opened {opened} of {} imported folders in tabs (tab limit reached). Reopen remaining from Activity.",
                unique.len()
            );
        }
        if self.mode != ViewMode::Browser {
            self.close_detached_scopes_if_leaving(ViewMode::Browser, cx);
            self.set_main_view_mode(ViewMode::Browser);
        }
        cx.notify();
    }

    pub(super) fn open_new_browser_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        const MAX_BROWSER_TABS: usize = 24;
        if self.browser_tabs.len() >= MAX_BROWSER_TABS {
            self.status_message = format!("Maximum of {MAX_BROWSER_TABS} open tabs reached");
            cx.notify();
            return;
        }
        let dir = self
            .current_dir
            .clone()
            .or_else(dirs::picture_dir)
            .or_else(dirs::home_dir);
        let Some(target) = dir else {
            return;
        };
        self.browser_tabs.push(target.clone());
        self.active_tab_index = self.browser_tabs.len() - 1;
        self.save_workspace_settings();
        self.status_message = format!(
            "Opened tab {} ({})",
            self.browser_tabs.len(),
            target.display()
        );
        if self.current_dir.as_ref() != Some(&target) {
            self.load_directory(target, window, cx);
        } else {
            cx.notify();
        }
    }

    /// Switch to an existing browser tab (deferring folder scan until activated).
    pub(super) fn switch_browser_tab(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        if idx >= self.browser_tabs.len() {
            return;
        }
        self.active_tab_index = idx;
        let dir = self.browser_tabs[idx].clone();
        self.save_workspace_settings();
        if self.current_dir.as_ref() != Some(&dir) && dir.is_dir() {
            self.load_directory(dir, window, cx);
        } else {
            cx.notify();
        }
    }

    /// Close any Organize browser tab; closing the last open tab opens a fresh empty tab (PR #149).
    pub(super) fn close_browser_tab(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.tab_context_menu = None;
        if self.browser_tabs.len() <= 1 {
            if let Some(jobs) = self.active_background_jobs_summary() {
                self.status_message = format!(
                    "Background work running ({jobs}) — keep window open or wait for tasks to finish"
                );
                cx.notify();
                return;
            }
            self.browser_tabs.clear();
            self.active_tab_index = 0;
            self.current_dir = None;
            self.thumb_load_gen += 1;
            self.loupe_load_gen += 1;
            self.edit_load_gen += 1;
            self.similarity_gen += 1;
            self.compare_version_gen += 1;
            self.is_developing_raw = false;
            self.photos.clear();
            for (_, th) in self.thumbnails.drain() {
                let _ = window.drop_image(th.image);
            }
            for (_, (_, _, img)) in self.preview_cache.drain() {
                let _ = window.drop_image(img);
            }
            self.preview_order.clear();
            for (_, av) in self.face_avatars.drain() {
                let _ = window.drop_image(av);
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
            self.working = None;
            self.working_proxy_interactive = None;
            self.edit_base_cache = None;
            self.editing_path = None;
            self.selected_indices.clear();
            self.primary_index = None;
            self.subfolders.clear();
            self.active_folder_mission_context = None;
            self.save_workspace_settings();
            self.status_message = "Closed tab — opened empty workspace".to_string();
            cx.notify();
            return;
        }
        if idx < self.browser_tabs.len() {
            self.browser_tabs.remove(idx);
            let next_idx = self.active_tab_index.min(self.browser_tabs.len() - 1);
            self.active_tab_index = next_idx;
            let next_dir = self.browser_tabs[next_idx].clone();
            self.save_workspace_settings();
            if self.current_dir.as_ref() != Some(&next_dir) && next_dir.is_dir() {
                self.load_directory(next_dir, window, cx);
            } else {
                cx.notify();
            }
        }
    }

    /// Reveal an Organize tab's folder in the left sidebar, expanding and highlighting it (PR #156 & `7b76fd6d`).
    pub(super) fn show_tab_in_sidebar(
        &mut self,
        idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tab_context_menu = None;
        let Some(dir) = self.browser_tabs.get(idx).cloned() else {
            return;
        };
        let norm = Self::normalize_dir_key(&dir);
        self.show_sidebar = true;
        self.expand_sidebar_to_dir(&norm);
        self.sidebar_highlighted_dir = Some(norm.clone());
        if self.current_dir.as_ref() != Some(&dir) && dir.is_dir() {
            self.active_tab_index = idx;
            self.load_directory(dir.clone(), window, cx);
        }
        self.status_message = format!(
            "Highlighted {} in sidebar",
            norm.file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("folder")
        );
        self.save_workspace_settings();
        cx.notify();
    }
}
