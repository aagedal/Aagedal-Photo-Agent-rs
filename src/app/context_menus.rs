//! The right-click menus of each surface, with SwiftUI's entries in SwiftUI's order:
//!
//! - Thumbnails, the filmstrip outside Develop and the loupe: `ThumbnailCollectionView`'s
//!   `menu(for:)`.
//! - Sidebar folders: `FolderTreeRow.contextMenuItems`; the sub-folders bar: `BrowserView`.
//! - The Develop filmstrip: `EditFilmstripItemView`.
//! - Develop mask layers: `EditWorkspaceView`'s layer strip.
//! - Planning missions, clips, presets and day tracks: `PlanningWorkspaceView` and
//!   `PlanningTimelineView`.
//!
//! Items that run a shortcut-profile command run it through [`PhotoApp::run_menu_command`] and
//! show its current key from the profile.

use super::context_menu::CtxItem;
use super::*;
use crate::keyboard::Command;
use crate::planning::MissionColorPreset;

fn cmd_item(cx: &gpui::App, label: impl Into<SharedString>, command: Command) -> CtxItem {
    CtxItem::action(label, move |app, window, cx| app.run_menu_command(command, window, cx))
        .shortcut(cx.global::<Keymap>().label_for(command))
}

/// Where a sidebar folder row sits (SwiftUI `SidebarFolderSection`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FolderRowKind {
    FavoriteRoot,
    LocationRoot,
    Child,
}

#[cfg(target_os = "macos")]
const REVEAL: &str = "Reveal in Finder";
#[cfg(not(target_os = "macos"))]
const REVEAL: &str = "Show in File Manager";

impl PhotoApp {
    // -----------------------------------------------------------------------
    // Thumbnails
    // -----------------------------------------------------------------------

    /// The thumbnail menu (SwiftUI `ThumbnailCollectionView.menu(for:)`), then Rust's extra
    /// photo actions under "More".
    pub(super) fn photo_context_menu_items(&self, idx: usize, cx: &Context<Self>) -> Vec<CtxItem> {
        let selected: Vec<usize> = if self.selected_indices.is_empty() {
            vec![idx]
        } else {
            self.selected_indices.iter().copied().collect()
        };
        let count = selected.len();
        let paths: Vec<&Path> = selected.iter().filter_map(|&i| self.photos.get(i)).map(|p| p.path.as_path()).collect();
        let is_video = self
            .photos
            .get(idx)
            .is_some_and(|p| crate::video_tools::is_video_path(&p.path));
        let all_images = paths.iter().all(|p| crate::decoder::is_supported_photo(p));
        let raw_count = paths.iter().filter(|p| crate::decoder::is_raw_path(p)).count();
        let auto_draft_title = if self.is_running_auto_draft {
            if count > 1 { tr!("Add %lld Photos to Auto Draft Queue", count) } else { tr!("Add to Auto Draft Queue").to_string() }
        } else if count > 1 {
            tr!("Auto Draft — %lld Photos", count)
        } else {
            tr!("Auto Draft").to_string()
        };
        let external_editor = crate::swift_defaults::shared()
            .string("defaultExternalEditor")
            .filter(|p| !p.trim().is_empty());

        let mut items = vec![
            CtxItem::action(tr!("Open in Default App"), |app, _, cx| app.open_selected_in_default_app(cx)),
            CtxItem::action(crate::l10n::tr(REVEAL), |app, _, cx| app.reveal_selected_in_file_manager(cx)),
        ];
        if is_video {
            let path = self.photos.get(idx).map(|p| p.path.clone());
            items.push(CtxItem::action(tr!("Extract still(s) from video…"), move |app, _, cx| {
                if let Some(path) = path.clone() {
                    app.open_video_in_player(path, cx);
                }
            }));
        }
        if let Some(editor) = external_editor {
            items.push(CtxItem::action(tr!("Open in External Editor"), move |app, _, cx| {
                app.open_selection_in_external_editor(&editor, cx);
            }));
        }
        items.extend([
            CtxItem::action(tr!("Transcribe Voice Memos…"), |app, _, cx| app.open_voice_transcription_modal(cx))
                .enabled(all_images),
        ]);
        if crate::ai_assist::DESCRIPTION_ASSISTANT_AVAILABLE {
            items.push(
                CtxItem::action(tr!("Improve Descriptions with AI…"), |app, _, cx| app.open_description_assistant(cx))
                    .enabled(all_images),
            );
        }
        items.extend([
            cmd_item(cx, auto_draft_title, Command::AutoDraft).enabled(self.mode != ViewMode::Edit),
            CtxItem::action(tr!("Copy File Path(s)"), |app, _, cx| app.copy_selected_image_paths(false, cx))
                .shortcut(cx.global::<Keymap>().label_for(Command::CopyImagePaths)),
            CtxItem::Separator,
        ]);
        if self.current_dir.is_some() {
            items.extend([
                CtxItem::action(tr!("Add to Subfolder..."), |app, _, cx| app.prompt_add_selection_to_subfolder(cx)),
                CtxItem::action(tr!("Move to Folder..."), |app, window, cx| app.prompt_move_selection_to_folder(window, cx)),
                CtxItem::Separator,
            ]);
        }
        let current_rating = self.photos.get(idx).and_then(|p| self.metadata_map.get(&p.path)).map(|m| m.rating);
        let current_label = self.photos.get(idx).and_then(|p| self.metadata_map.get(&p.path)).map(|m| m.color_label);
        let ratings = Command::RATINGS
            .iter()
            .enumerate()
            .map(|(n, &command)| {
                let title = if n == 0 { tr!("No Rating").to_string() } else { "★".repeat(n) };
                cmd_item(cx, title, command).checked(count == 1 && current_rating == Some(n as u8))
            })
            .collect();
        let labels = crate::metadata::ColorLabel::ALL
            .iter()
            .zip(Command::LABELS.iter())
            .map(|(&label, &command)| {
                let title = if label == crate::metadata::ColorLabel::None { tr!("None") } else { crate::l10n::tr(label.display_name()) };
                cmd_item(cx, title, command).checked(count == 1 && current_label == Some(label))
            })
            .collect();
        items.extend([
            CtxItem::submenu(tr!("Rating"), ratings),
            CtxItem::submenu(tr!("Label"), labels),
            CtxItem::Separator,
            cmd_item(cx, tr!("Save as JPEG"), Command::SaveAsJpeg),
            cmd_item(cx, tr!("Save as PNG"), Command::SaveAsPng),
        ]);
        if raw_count > 0 {
            let title = if raw_count == 1 { tr!("Archive RAW as…").to_string() } else { tr!("Archive %lld RAW Files as…", raw_count) };
            items.push(CtxItem::submenu(
                title,
                vec![CtxItem::action(tr!("DNG (Adobe DNG Converter)…"), |app, _, cx| {
                    app.active_drawer = ActiveDrawer::Export;
                    app.status_message = tr!("Archive RAW as DNG from the Export drawer's DNG section").to_string();
                    cx.notify();
                })],
            ));
        }
        items.extend([
            CtxItem::Separator,
            cmd_item(cx, tr!("Rename..."), Command::RenameSelected),
            cmd_item(cx, tr!("Duplicate"), Command::DuplicateSelected),
            CtxItem::Separator,
            cmd_item(cx, tr!("Reset All Edits"), Command::ResetAllEdits),
            cmd_item(cx, tr!("Remove All IPTC Metadata"), Command::RemoveAllIptc),
            CtxItem::Separator,
            cmd_item(cx, tr!("Move to Trash"), Command::DeleteSelected).destructive(),
            CtxItem::Separator,
        ]);
        // Rust's extra photo actions.
        let mut more = vec![
            CtxItem::action(tr!("Open in Loupe"), move |app, window, cx| app.open_in_loupe(idx, window, cx)),
            cmd_item(cx, tr!("Open in Editor"), Command::OpenInEditor),
            cmd_item(cx, tr!("Compare Two Images"), Command::CompareTwoImages),
            cmd_item(cx, tr!("Sort by Visual Similarity"), Command::SortBySimilarity),
            CtxItem::Separator,
            CtxItem::action(if count > 1 { tr!("Copy Filenames") } else { tr!("Copy Filename") }, |app, _, cx| {
                app.copy_selected_image_paths(true, cx)
            }),
            cmd_item(cx, tr!("Copy IPTC Metadata"), Command::CopyIptcMetadata),
            cmd_item(cx, tr!("Paste IPTC Metadata"), Command::PasteIptcMetadata).enabled(self.copied_metadata.is_some()),
            cmd_item(cx, tr!("Copy Develop Settings"), Command::CopyDevelopSettings),
            cmd_item(cx, tr!("Paste Develop Settings"), Command::PasteDevelopSettings).enabled(self.copied_edits.is_some()),
            CtxItem::Separator,
            cmd_item(cx, tr!("Rotate Right"), Command::RotateClockwise),
            cmd_item(cx, tr!("Rotate Left"), Command::RotateCounterclockwise),
        ];
        if self.mode == ViewMode::Browser {
            more.extend([
                CtxItem::Separator,
                cmd_item(cx, tr!("Export…"), Command::ExportDrawer),
                cmd_item(cx, tr!("Upload Selected"), Command::UploadSelected),
            ]);
        }
        items.push(CtxItem::submenu(tr!("More"), more));
        if self.selected_indices.is_empty() && self.photos.get(idx).is_none() {
            items = items.into_iter().map(|i| i.enabled(false)).collect();
        }
        items
    }

    /// Open in External Editor: SwiftUI's `defaultExternalEditor` app.
    fn open_selection_in_external_editor(&mut self, editor: &str, cx: &mut Context<Self>) {
        let paths: Vec<PathBuf> = self
            .selected_indices_in_display_order()
            .into_iter()
            .filter_map(|i| self.photos.get(i).map(|p| p.path.clone()))
            .collect();
        if paths.is_empty() {
            return;
        }
        #[cfg(target_os = "macos")]
        let result = std::process::Command::new("open").arg("-a").arg(editor).args(&paths).spawn();
        #[cfg(not(target_os = "macos"))]
        let result = std::process::Command::new(editor).args(&paths).spawn();
        self.status_message = match result {
            Ok(_) => tr!("Opened %lld photo(s) in the external editor", paths.len()),
            Err(e) => tr!("Couldn't open the external editor: %@", e),
        };
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // Sidebar folders and the sub-folders bar
    // -----------------------------------------------------------------------

    pub(crate) fn open_folder_context_menu(
        &mut self,
        dir: PathBuf,
        kind: FolderRowKind,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = self.folder_context_menu_items(dir, kind);
        self.open_context_menu(position, items, window, cx);
    }

    pub(crate) fn folder_context_menu_items(&self, dir: PathBuf, kind: FolderRowKind) -> Vec<CtxItem> {
        let (open, reveal, new_sub, refresh) = (dir.clone(), dir.clone(), dir.clone(), dir.clone());
        let mut items = vec![
            CtxItem::action(tr!("Open"), move |app, window, cx| app.load_directory(open.clone(), window, cx)),
            CtxItem::action(crate::l10n::tr(REVEAL), move |app, _, cx| app.reveal_folder_in_finder(&reveal, cx)),
            CtxItem::action(tr!("New Subfolder..."), move |app, _, cx| app.prompt_new_subfolder(new_sub.clone(), cx)),
            CtxItem::action(tr!("Refresh"), move |app, _, cx| {
                app.refresh_sidebar_folder(&refresh);
                cx.notify();
            }),
            CtxItem::Separator,
        ];
        let is_favorite = self.favorites.iter().any(|f| Self::sidebar_dir_matches(f, &dir));
        let add_favorite = {
            let fav = dir.clone();
            CtxItem::action(tr!("Add to Favorites"), move |app, _, cx| {
                if !app.favorites.contains(&fav) {
                    app.favorites.push(fav.clone());
                    save_favorites(&app.favorites);
                    app.status_message = tr!("Added '%@' to Favorites", crate::rename::path_file_name(&fav));
                }
                cx.notify();
            })
            .enabled(!is_favorite)
        };
        let backup = {
            let folder = dir.clone();
            CtxItem::action(tr!("Back Up Edited Files..."), move |app, window, cx| {
                if app.current_dir.as_ref() != Some(&folder) {
                    app.load_directory(folder.clone(), window, cx);
                }
                app.run_menu_command(Command::BackupEditedFiles, window, cx);
            })
        };
        match kind {
            FolderRowKind::FavoriteRoot => {
                let fav = dir.clone();
                items.extend([
                    backup,
                    CtxItem::Separator,
                    CtxItem::action(tr!("Remove from Favorites"), move |app, _, cx| {
                        app.favorites.retain(|f| f != &fav);
                        save_favorites(&app.favorites);
                        cx.notify();
                    })
                    .destructive(),
                ]);
            }
            FolderRowKind::LocationRoot => {
                items.extend([backup, add_favorite]);
                if let Some(loc) = self.locations.iter().find(|l| l.path == dir && l.is_removable) {
                    let (path, label) = (loc.path.clone(), loc.label.clone());
                    items.extend([
                        CtxItem::Separator,
                        CtxItem::action(tr!("Eject %@", label), move |app, window, cx| {
                            app.eject_location_volume(path.clone(), label.clone(), window, cx)
                        }),
                    ]);
                }
            }
            FolderRowKind::Child => {
                let (rename, trash) = (dir.clone(), dir.clone());
                items.extend([
                    add_favorite,
                    CtxItem::Separator,
                    CtxItem::action(tr!("Rename..."), move |app, _, cx| app.prompt_rename_folder(rename.clone(), cx)),
                    CtxItem::action(tr!("Move to Trash"), move |app, window, cx| {
                        app.confirm_trash_folder(trash.clone(), window, cx)
                    })
                    .destructive(),
                ]);
            }
        }
        items
    }

    /// The sub-folders bar's menu: Open, Reveal in Finder.
    pub(crate) fn open_subfolder_bar_menu(
        &mut self,
        dir: PathBuf,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let reveal = dir.clone();
        let items = vec![
            CtxItem::action(tr!("Open"), move |app, window, cx| app.load_directory(dir.clone(), window, cx)),
            CtxItem::action(crate::l10n::tr(REVEAL), move |app, _, cx| app.reveal_folder_in_finder(&reveal, cx)),
        ];
        self.open_context_menu(position, items, window, cx);
    }

    // -----------------------------------------------------------------------
    // Develop
    // -----------------------------------------------------------------------

    /// The Develop filmstrip menu (SwiftUI `EditFilmstripItemView`).
    pub(crate) fn open_develop_filmstrip_menu(
        &mut self,
        idx: usize,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = self.photos.get(idx).map(|p| p.path.clone()) else {
            return;
        };
        let is_current = self.editing_path.as_ref() == Some(&path);
        let (copy_from, paste_to, apply_from) = (path.clone(), path.clone(), path.clone());
        let mut items = vec![
            CtxItem::action(tr!("Copy Settings"), move |app, _, cx| {
                app.copied_edits = Some(app.edits.get(&copy_from).cloned().unwrap_or_default());
                app.status_message = tr!("Copied develop settings").to_string();
                cx.notify();
            }),
            CtxItem::action(tr!("Paste Settings"), move |app, window, cx| {
                app.paste_edits_onto(&[paste_to.clone()], window, cx)
            })
            .enabled(self.copied_edits.is_some()),
        ];
        if !is_current {
            let current = self.editing_path.clone();
            items.extend([
                CtxItem::Separator,
                CtxItem::action(tr!("Compare with Current Image"), move |app, window, cx| {
                    let cur = current.as_ref().and_then(|c| app.photos.iter().position(|p| &p.path == c));
                    app.selected_indices.clear();
                    if let Some(c) = cur {
                        app.selected_indices.insert(c);
                    }
                    app.selected_indices.insert(idx);
                    app.primary_index = Some(idx);
                    app.open_in_compare(window, cx);
                }),
                CtxItem::action(tr!("Copy Settings to Current Selection"), move |app, window, cx| {
                    let settings = app.edits.get(&apply_from).cloned().unwrap_or_default();
                    app.copied_edits = Some(settings);
                    app.paste_edits_to_selection(window, cx);
                })
                .enabled(!self.selected_indices.is_empty() || self.editing_path.is_some()),
            ]);
        }
        self.open_context_menu(position, items, window, cx);
    }

    /// Pastes the copied develop settings onto specific photos (the Develop filmstrip's Paste
    /// Settings acts on the photo clicked, not the selection).
    fn paste_edits_onto(&mut self, paths: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        let Some(copied) = self.copied_edits.clone() else {
            return;
        };
        let mask = self.selective_edit_mask;
        for path in paths {
            if self.editing_path.as_ref() == Some(path) {
                self.update_current_edits(|s| s.apply_selective(&copied, mask), true, window, cx);
                continue;
            }
            let prev = self.edits.get(path).cloned().unwrap_or_default();
            self.push_edit_undo(path, prev.clone());
            let mut merged = prev;
            merged.apply_selective(&copied, mask);
            self.edits.insert(path.clone(), merged.clone());
            let meta = self.metadata_map.entry(path.clone()).or_default().clone();
            self.enqueue_metadata_write(path.clone(), meta, Some(merged));
            self.invalidate_preview_cache(path, window);
        }
        self.status_message = tr!("Pasted develop settings onto %lld photo(s)", paths.len());
        cx.notify();
    }

    /// A Develop mask layer's menu (SwiftUI `EditWorkspaceView` layer strip).
    pub(crate) fn open_mask_layer_menu(
        &mut self,
        layer_id: crate::layer_id::LayerId,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let layers = self.current_edits().layers.clone();
        let Some(layer) = layers.iter().find(|l| l.id == layer_id).cloned() else {
            return;
        };
        let full_frame = matches!(layer.kind, MaskKind::Global | MaskKind::Lut);
        let can_add = layers.len() < crate::edits::MAX_MASK_LAYERS;
        let select = move |app: &mut PhotoApp| app.selected_layer_id = Some(layer_id);
        let mut items = vec![
            CtxItem::action(tr!("Rename…"), move |app, _, cx| {
                let current = app
                    .current_edits()
                    .layers
                    .iter()
                    .find(|l| l.id == layer_id)
                    .map(|l| l.name.clone())
                    .unwrap_or_default();
                app.open_name_prompt(tr!("Rename Layer"), "", &current, tr!("Rename"), move |app, name, window, cx| {
                    app.update_current_edits(
                        |s| {
                            if let Some(l) = s.layers.iter_mut().find(|l| l.id == layer_id) {
                                l.name = name.clone();
                            }
                        },
                        true,
                        window,
                        cx,
                    );
                }, cx);
            }),
            CtxItem::action(if layer.enabled { tr!("Mute") } else { tr!("Enable") }, move |app, window, cx| {
                app.update_current_edits(
                    |s| {
                        if let Some(l) = s.layers.iter_mut().find(|l| l.id == layer_id) {
                            l.enabled = !l.enabled;
                        }
                    },
                    true,
                    window,
                    cx,
                );
            }),
        ];
        if !full_frame {
            items.push(CtxItem::action(
                if layer.inverted { tr!("Normal (inside mask)") } else { tr!("Invert (outside mask)") },
                move |app, window, cx| {
                    app.update_current_edits(
                        |s| {
                            if let Some(l) = s.layers.iter_mut().find(|l| l.id == layer_id) {
                                l.inverted = !l.inverted;
                            }
                        },
                        true,
                        window,
                        cx,
                    );
                },
            ));
        }
        items.push(CtxItem::Separator);
        items.push(
            CtxItem::action(tr!("Duplicate"), move |app, window, cx| {
                select(app);
                app.duplicate_selected_layer(window, cx);
            })
            .enabled(can_add),
        );
        if !full_frame {
            items.push(
                CtxItem::action(tr!("Duplicate & Invert"), move |app, window, cx| {
                    select(app);
                    app.duplicate_and_invert_selected_layer(window, cx);
                })
                .enabled(can_add),
            );
            for (title, invert) in [(tr!("Link to New Layer"), false), (tr!("Link & Invert to New Layer"), true)] {
                items.push(
                    CtxItem::action(title, move |app, window, cx| app.link_mask_to_new_layer(layer_id, invert, window, cx))
                        .enabled(can_add),
                );
            }
            let candidates: Vec<CtxItem> = layers
                .iter()
                .filter(|c| {
                    c.id != layer_id
                        && !matches!(c.kind, MaskKind::Global | MaskKind::Lut)
                        && c.linked_mask_id != Some(layer_id)
                })
                .map(|c| {
                    let target = c.id;
                    CtxItem::action(c.name.clone(), move |app, window, cx| {
                        app.update_current_edits(
                            |s| {
                                if let Some(l) = s.layers.iter_mut().find(|l| l.id == layer_id) {
                                    l.linked_mask_id = Some(target);
                                }
                            },
                            true,
                            window,
                            cx,
                        );
                    })
                    .checked(layer.linked_mask_id == Some(target))
                })
                .collect();
            if !candidates.is_empty() {
                items.push(CtxItem::submenu(tr!("Link to Existing Mask"), candidates));
            }
            if layer.linked_mask_id.is_some() {
                items.push(CtxItem::action(tr!("Unlink Mask"), move |app, window, cx| {
                    app.update_current_edits(
                        |s| {
                            let snapshot = s.layers.clone();
                            if let Some(l) = s.layers.iter_mut().find(|l| l.id == layer_id) {
                                l.materialize_from_source(&snapshot);
                            }
                        },
                        true,
                        window,
                        cx,
                    );
                }));
            }
        }
        if layer.has_tonal_adjustments() {
            items.extend([
                CtxItem::Separator,
                CtxItem::action(tr!("Reset Adjustments"), move |app, window, cx| {
                    select(app);
                    app.reset_selected_layer_adjustments(window, cx);
                }),
            ]);
        }
        items.extend([
            CtxItem::Separator,
            CtxItem::action(tr!("Delete"), move |app, window, cx| {
                select(app);
                app.delete_selected_layer(window, cx);
            })
            .destructive(),
        ]);
        self.open_context_menu(position, items, window, cx);
    }

    /// Link (and optionally invert) to New Layer: a new empty layer that borrows this layer's
    /// mask geometry.
    fn link_mask_to_new_layer(&mut self, source_id: crate::layer_id::LayerId, invert: bool, window: &mut Window, cx: &mut Context<Self>) {
        let mut new_id = None;
        self.update_current_edits(
            |s| {
                if s.layers.len() >= crate::edits::MAX_MASK_LAYERS {
                    return;
                }
                let Some(pos) = s.layers.iter().position(|l| l.id == source_id) else {
                    return;
                };
                let source = s.layers[pos].clone();
                let id = crate::layer_id::LayerId::new();
                let mut layer = source.clone();
                layer.reset_adjustments();
                layer.id = id;
                layer.linked_mask_id = Some(source_id);
                layer.inverted = if invert { !source.inverted } else { source.inverted };
                layer.name = format!("{} {}", source.name, if invert { "(Linked, Inv)" } else { "(Linked)" });
                s.layers.insert(pos + 1, layer);
                crate::swift_layers::insert_after_in_order(s, source_id, id);
                new_id = Some(id);
            },
            true,
            window,
            cx,
        );
        if let Some(id) = new_id {
            self.selected_layer_id = Some(id);
            cx.notify();
        }
    }

    // -----------------------------------------------------------------------
    // Planning
    // -----------------------------------------------------------------------

    /// A mission's menu, in the mission list and on timeline clips.
    pub(crate) fn open_mission_context_menu(
        &mut self,
        mission_id: String,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mission) = self.mission_store.mission(&mission_id).cloned() else {
            return;
        };
        let id = mission_id;
        let with_id = |f: fn(&mut PhotoApp, &str, &mut Window, &mut Context<PhotoApp>)| {
            let id = id.clone();
            move |app: &mut PhotoApp, window: &mut Window, cx: &mut Context<PhotoApp>| f(app, &id, window, cx)
        };
        let mut items = vec![
            CtxItem::action(tr!("Ingest This Shoot…"), with_id(|app, id, _, cx| app.ingest_planned_mission(id, cx))),
            CtxItem::Separator,
            CtxItem::action(tr!("Duplicate"), with_id(|app, id, _, cx| {
                if let Some(orig) = app.mission_store.mission(id).cloned() {
                    let copy = orig.duplicated();
                    let cid = copy.id.clone();
                    app.mission_store.upsert(copy);
                    save_mission_store(&app.mission_store);
                    app.select_mission(Some(cid), cx);
                }
            })),
            CtxItem::action(tr!("Copy to Next Day"), with_id(|app, id, _, cx| app.copy_mission_by_days(id, 1, cx))),
            CtxItem::action(tr!("Copy to Previous Day"), with_id(|app, id, _, cx| app.copy_mission_by_days(id, -1, cx))),
            CtxItem::Separator,
            CtxItem::action(tr!("Move to Previous Day"), with_id(|app, id, _, cx| app.shift_mission_by_days(id, -1, cx))),
            CtxItem::action(tr!("Move to Next Day"), with_id(|app, id, _, cx| app.shift_mission_by_days(id, 1, cx))),
            CtxItem::submenu(
                tr!("Color"),
                MissionColorPreset::ALL
                    .iter()
                    .map(|&preset| {
                        let id = id.clone();
                        CtxItem::action(crate::l10n::tr(preset.label()), move |app, _, cx| {
                            if let Some(m) = app.mission_store.mission_mut(&id) {
                                m.color_hex = preset.hex().to_string();
                            }
                            app.mission_store.touch_and_sync_mission(&id);
                            save_mission_store(&app.mission_store);
                            cx.notify();
                        })
                        .checked(mission.color_hex.eq_ignore_ascii_case(preset.hex()))
                    })
                    .collect(),
            ),
        ];
        if self.current_dir.is_some() {
            items.push(CtxItem::action(
                tr!("Link to Open Folder"),
                with_id(|app, id, _, cx| app.apply_mission_to_current_folder(id, cx)),
            ));
        }
        if let Some(folder) = mission.linked_folder_paths.last().map(PathBuf::from) {
            items.push(CtxItem::action(tr!("Open Linked Folder"), move |app, window, cx| {
                if folder.is_dir() {
                    app.load_directory(folder.clone(), window, cx);
                } else {
                    app.status_message = tr!("“%@” is no longer available", folder.display());
                    cx.notify();
                }
            }));
        }
        items.extend([
            CtxItem::Separator,
            CtxItem::action(tr!("Delete Mission"), with_id(|app, id, _, cx| app.delete_mission_with_undo(id, cx)))
                .destructive(),
        ]);
        self.open_context_menu(position, items, window, cx);
    }

    fn shift_mission_by_days(&mut self, id: &str, delta: i64, cx: &mut Context<Self>) {
        if let Some(m) = self.mission_store.mission_mut(id) {
            m.shift_days(delta);
            self.mission_store.touch_and_sync_mission(id);
            save_mission_store(&self.mission_store);
            cx.notify();
        }
    }

    /// A quick mission preset's menu.
    pub(crate) fn open_mission_preset_menu(
        &mut self,
        preset_id: String,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (schedule, edit, dup, delete) = (preset_id.clone(), preset_id.clone(), preset_id.clone(), preset_id);
        let items = vec![
            CtxItem::action(tr!("Schedule on First Visible Day"), move |app, _, cx| {
                let Some(preset) = app.mission_store.quick_presets.iter().find(|p| p.id == schedule).cloned() else {
                    return;
                };
                let created = app.mission_store.create_from_preset(&preset, app.planning_window_start, 12 * 60);
                app.planning_selected_mission_id = Some(created.id.clone());
                app.sync_mission_editor_buffers();
                save_mission_store(&app.mission_store);
                app.status_message = tr!("Created '%@' from preset", created.title);
                cx.notify();
            }),
            CtxItem::action(tr!("Edit Preset…"), move |app, _, cx| {
                let Some(title) = app.mission_store.quick_presets.iter().find(|p| p.id == edit).map(|p| p.title.clone())
                else {
                    return;
                };
                let id = edit.clone();
                app.open_name_prompt(tr!("Edit Preset"), tr!("Preset title"), &title, tr!("Save"), move |app, name, _, cx| {
                    if let Some(p) = app.mission_store.quick_presets.iter_mut().find(|p| p.id == id) {
                        p.title = name;
                    }
                    save_mission_store(&app.mission_store);
                    cx.notify();
                }, cx);
            }),
            CtxItem::action(tr!("Duplicate Preset"), move |app, _, cx| {
                let Some(mut copy) = app.mission_store.quick_presets.iter().find(|p| p.id == dup).cloned() else {
                    return;
                };
                copy.id = format!("qmp-{}", crate::planning::now_unix_ms());
                copy.title = format!("{} Copy", copy.title);
                app.mission_store.quick_presets.push(copy);
                save_mission_store(&app.mission_store);
                cx.notify();
            }),
            CtxItem::Separator,
            CtxItem::action(tr!("Delete Preset"), move |app, _, cx| {
                app.mission_store.quick_presets.retain(|p| p.id != delete);
                save_mission_store(&app.mission_store);
                cx.notify();
            })
            .destructive(),
        ];
        self.open_context_menu(position, items, window, cx);
    }

    /// A timeline day's menu (gutter and empty lane).
    pub(crate) fn open_planning_day_menu(
        &mut self,
        day: chrono::NaiveDate,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let label = crate::locale_format::format_date(day, crate::locale_format::DateStyle::WeekdayMonthDay);
        let count = self.mission_store.missions_on_day(day).len();
        let mut items = vec![CtxItem::action(tr!("Add Mission on %@", label), move |app, _, cx| {
            let color = MissionColorPreset::ALL[app.mission_store.missions.len() % MissionColorPreset::ALL.len()];
            app.create_mission_on_day(day, 12 * 60, 14 * 60, "New Mission", color, &[], cx);
        })];
        if count > 0 {
            let one = count == 1;
            let title = |single: &str, plural: String| if one { single.to_string() } else { plural };
            items.extend([
                CtxItem::Separator,
                CtxItem::action(
                    title(tr!("Copy Mission to Next Day"), tr!("Copy %lld Missions to Next Day", count)),
                    move |app, _, cx| app.copy_day_missions(day, 1, cx),
                ),
                CtxItem::action(
                    title(tr!("Copy Mission to Previous Day"), tr!("Copy %lld Missions to Previous Day", count)),
                    move |app, _, cx| app.copy_day_missions(day, -1, cx),
                ),
                CtxItem::action(
                    title(tr!("Move Mission to Next Day"), tr!("Move %lld Missions to Next Day", count)),
                    move |app, _, cx| app.shift_day_missions(day, 1, cx),
                ),
                CtxItem::action(
                    title(tr!("Move Mission to Previous Day"), tr!("Move %lld Missions to Previous Day", count)),
                    move |app, _, cx| {
                    app.shift_day_missions(day, -1, cx)
                }),
            ]);
        }
        self.open_context_menu(position, items, window, cx);
    }
}

impl PhotoApp {
    /// SwiftUI `DetachedScopeWindowButton.contextMenu`: Bring Window to Front and Close Window
    /// while the scope's window is open, otherwise Open in Separate Window.
    pub(super) fn open_detached_scope_menu(
        &mut self,
        id: DetachedScopeWindowId,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = if self.is_detached_scope_open(id) {
            vec![
                CtxItem::action(tr!("Bring Window to Front"), move |app, _, cx| {
                    if let Some(handle) = app.detached_scope_windows.get(&id).copied() {
                        let _ = handle.update(cx, |_, win, _| win.activate_window());
                    }
                }),
                CtxItem::action(tr!("Close Window"), move |app, window, cx| {
                    if app.is_detached_scope_open(id) {
                        app.toggle_detached_scope_window(id, window, cx);
                    }
                }),
            ]
        } else {
            vec![CtxItem::action(tr!("Open in Separate Window"), move |app, window, cx| {
                if !app.is_detached_scope_open(id) {
                    app.toggle_detached_scope_window(id, window, cx);
                }
            })]
        };
        self.open_context_menu(position, items, window, cx);
    }
}
