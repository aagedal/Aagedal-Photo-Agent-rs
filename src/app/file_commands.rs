//! File and Edit menu commands that operate on photo files (SwiftUI `ContentView` command
//! routing): Save as JPEG / PNG, Duplicate, Move Rejected to Folder and Remove All IPTC
//! Metadata. The file work itself lives in [`crate::file_ops`] and [`crate::metadata_strip`].

use super::*;
use crate::file_ops::{self, REJECTED_FOLDER_NAME};
use crate::metadata_strip::{self, FileStrip, SidecarStrip};

/// SwiftUI `EditedImageRenderer.SaveAsFormat`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SaveAsFormat {
    Jpeg,
    Png,
}

impl SaveAsFormat {
    fn export_format(self) -> ExportFormat {
        match self {
            SaveAsFormat::Jpeg => ExportFormat::Jpeg,
            SaveAsFormat::Png => ExportFormat::Png,
        }
    }

    fn extension(self) -> &'static str {
        match self {
            SaveAsFormat::Jpeg => "jpg",
            SaveAsFormat::Png => "png",
        }
    }

    fn label(self) -> &'static str {
        match self {
            SaveAsFormat::Jpeg => "JPEG",
            SaveAsFormat::Png => "PNG",
        }
    }
}

/// Where Remove All IPTC Metadata removes from (SwiftUI's sidecar choice dialog).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IptcTarget {
    ImageFiles,
    Sidecars,
    Both,
}

/// The preset Save As renders with: the Export settings' quality and colour space, full size,
/// SDR, metadata copied from the source, no watermark or signing.
fn save_as_preset(base: &ExportPreset, format: SaveAsFormat) -> ExportPreset {
    ExportPreset {
        format: format.export_format(),
        bit_depth: crate::export::ExportBitDepth::Bit8,
        max_long_edge: None,
        metadata_policy: ExportMetadataPolicy::FullIptcXmp,
        edit_versions_mode: ExportEditVersionsMode::MainOnly,
        watermark_enabled: false,
        watermark_image_path: None,
        check_required_fields: false,
        hdr_mode: crate::export::ExportHdrMode::Sdr,
        sign_c2pa: false,
        ..base.clone()
    }
}

impl PhotoApp {
    /// The photos a file command acts on: the selection in grid order, or the photo in Develop.
    fn file_command_targets(&self) -> Vec<PathBuf> {
        if self.mode == ViewMode::Edit
            && let Some(path) = self.editing_path.clone()
        {
            return vec![path];
        }
        let mut paths: Vec<PathBuf> = self
            .selected_indices_in_display_order()
            .into_iter()
            .filter_map(|i| self.photos.get(i).map(|p| p.path.clone()))
            .collect();
        if paths.is_empty()
            && let Some(p) = self.primary_index.and_then(|i| self.photos.get(i))
        {
            paths.push(p.path.clone());
        }
        paths
    }

    /// Commit Develop and queued metadata writes before files are copied or moved (SwiftUI's
    /// `performAfterMetadataFileOperation`).
    fn flush_before_file_operation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.flush_active_develop_drag(window, cx);
        if self.mode == ViewMode::Edit {
            self.persist_current_edits_to_xmp();
        }
        self.drain_metadata_writer();
    }

    // -----------------------------------------------------------------------
    // Save as JPEG / PNG
    // -----------------------------------------------------------------------

    /// File › Save as JPEG / Save as PNG: renders each selected photo with its edits, full size
    /// and SDR, to the Export location (a format sub-folder is `Edited_JPEG` / `Edited_PNG`),
    /// numbering names that are taken.
    pub(crate) fn save_selected_as(&mut self, format: SaveAsFormat, window: &mut Window, cx: &mut Context<Self>) {
        let targets = self.file_command_targets();
        if targets.is_empty() {
            return;
        }
        self.flush_before_file_operation(window, cx);
        self.sync_export_preset_from_inputs();
        let preset = save_as_preset(&self.export_preset, format);
        let default_raw = self.default_raw_decode_profile;
        let jobs: Vec<(usize, PathBuf, EditSettings, PhotoMetadata, TechnicalMeta)> = targets
            .into_iter()
            .enumerate()
            .map(|(seq, path)| {
                let mut settings = self.edits.get(&path).cloned().unwrap_or_default().resolve_export_settings();
                if settings.raw_decode_profile.is_none() {
                    settings.raw_decode_profile = Some(default_raw);
                }
                let meta = self.metadata_map.get(&path).cloned().unwrap_or_default();
                let tech = self.technical_map.get(&path).cloned().unwrap_or_default();
                (seq + 1, path, settings, meta, tech)
            })
            .collect();

        if resolve_export_output_dir(&jobs[0].1, &preset).is_some() {
            self.run_save_as(jobs, preset, format, None, window, cx);
            return;
        }
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(tr!("Save as %@", format.label()).into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let Some(folder) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update_in(cx, |app, window, cx| {
                app.run_save_as(jobs, preset, format, Some(folder), window, cx);
            });
        })
        .detach();
    }

    fn run_save_as(
        &mut self,
        jobs: Vec<(usize, PathBuf, EditSettings, PhotoMetadata, TechnicalMeta)>,
        preset: ExportPreset,
        format: SaveAsFormat,
        asked_folder: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let total = jobs.len();
        let decoder = self.decoder.clone();
        let custom_vars = self.custom_vars.clone();
        self.activity_text = if total == 1 {
            tr!("Saving 1 photo as %@…", format.label())
        } else {
            tr!("Saving %1$lld photos as %2$@…", total, format.label())
        };
        self.status_message = self.activity_text.clone();
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let results = cx
                .background_executor()
                .spawn(async move {
                    use rayon::prelude::*;
                    jobs.into_par_iter()
                        .map(|(seq, src, settings, meta, tech)| {
                            let folder = asked_folder
                                .clone()
                                .or_else(|| resolve_export_output_dir(&src, &preset))
                                .unwrap_or_else(|| src.parent().map(PathBuf::from).unwrap_or_default());
                            let out = file_ops::reserve_save_as_output(&src, &folder, format.extension())
                                .map_err(|e| (src.clone(), e.to_string()))?;
                            match export_single_photo(
                                decoder.as_ref(),
                                &src,
                                &out,
                                &settings,
                                &meta,
                                &tech,
                                &custom_vars,
                                seq,
                                &preset,
                            ) {
                                Ok(_) => Ok(out),
                                Err(e) => {
                                    let _ = std::fs::remove_file(&out);
                                    Err((src, e.to_string()))
                                }
                            }
                        })
                        .collect::<Vec<Result<PathBuf, (PathBuf, String)>>>()
                })
                .await;
            let _ = this.update_in(cx, |app, window, cx| {
                app.activity_text = "Idle".to_string();
                let mut saved = Vec::new();
                let mut failures = Vec::new();
                for r in results {
                    match r {
                        Ok(p) => saved.push(p),
                        Err(f) => failures.push(f),
                    }
                }
                let mut dirs: Vec<PathBuf> = Vec::new();
                for p in &saved {
                    if let Some(d) = p.parent().map(PathBuf::from)
                        && !dirs.contains(&d)
                    {
                        dirs.push(d);
                    }
                }
                app.status_message = match (saved.len(), failures.first()) {
                    (n, None) => {
                        let dir = dirs.first().map(|d| d.display().to_string()).unwrap_or_default();
                        if n == 1 {
                            tr!("Saved 1 photo as %1$@ in %2$@", format.label(), dir)
                        } else {
                            tr!("Saved %1$lld photos as %2$@ in %3$@", n, format.label(), dir)
                        }
                    }
                    (n, Some((src, err))) => tr!(
                        "Saved %1$lld photo(s) as %2$@; %3$lld failed (%4$@: %5$@)",
                        n,
                        format.label(),
                        failures.len(),
                        crate::rename::path_file_name(src),
                        err
                    ),
                };
                app.log_activity(app.status_message.clone(), !failures.is_empty());
                app.notify_exported_output_dirs(&dirs, window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    // -----------------------------------------------------------------------
    // Duplicate
    // -----------------------------------------------------------------------

    /// File › Duplicate (⌘D): copies each selected photo beside itself as `<name> copy`, with
    /// its sidecars, then selects the copies.
    pub(crate) fn duplicate_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let targets = self.file_command_targets();
        let Some(folder) = self.current_dir.clone() else {
            return;
        };
        if targets.is_empty() {
            return;
        }
        self.flush_before_file_operation(window, cx);
        self.status_message = if targets.len() == 1 {
            tr!("Duplicating 1 photo…").to_string()
        } else {
            tr!("Duplicating %lld photos…", targets.len())
        };
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move { file_ops::duplicate_photos(&targets) })
                .await;
            let _ = this.update_in(cx, |app, window, cx| {
                let copies: Vec<PathBuf> = outcome.completed.iter().map(|(_, d)| d.clone()).collect();
                if app.current_dir.as_deref() == Some(folder.as_path()) && !copies.is_empty() {
                    app.load_directory(folder.clone(), window, cx);
                    app.select_paths(&copies, window, cx);
                }
                app.status_message = match outcome.failures.first() {
                    None if copies.len() == 1 => tr!("Duplicated 1 photo").to_string(),
                    None => tr!("Duplicated %lld photos", copies.len()),
                    Some((src, err)) => {
                        let name = crate::rename::path_file_name(src);
                        match outcome.failures.len() - 1 {
                            0 => tr!("Couldn’t fully duplicate %@: %@", name, err),
                            1 => tr!("Couldn’t fully duplicate %@ and 1 other operation: %@", name, err),
                            others => tr!("Couldn’t fully duplicate %@ and %lld other operations: %@", name, others, err),
                        }
                    }
                };
                app.log_activity(app.status_message.clone(), !outcome.failures.is_empty());
                cx.notify();
            });
        })
        .detach();
    }

    /// Selects the photos at `paths` (those still listed), the first becoming primary.
    fn select_paths(&mut self, paths: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        let indices: Vec<usize> = paths
            .iter()
            .filter_map(|p| self.photos.iter().position(|e| &e.path == p))
            .collect();
        let Some(&first) = indices.first() else {
            return;
        };
        self.selected_indices = indices.into_iter().collect();
        self.primary_index = Some(first);
        self.sync_form_from_selection();
        self.refresh_scope_from_selection(window);
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // Move Rejected to Folder
    // -----------------------------------------------------------------------

    /// Edit › Move Rejected to Folder: every visible photo labelled Trash moves, with its
    /// sidecars, into the folder's hidden `.Rejected/` sub-folder.
    pub(crate) fn move_rejected_to_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(folder) = self.current_dir.clone() else {
            return;
        };
        let labelled: Vec<usize> = self
            .visible_indices()
            .into_iter()
            .filter(|&i| {
                self.photos
                    .get(i)
                    .and_then(|p| self.metadata_map.get(&p.path))
                    .is_some_and(|m| m.color_label == crate::metadata::ColorLabel::Trash)
            })
            .collect();
        if labelled.is_empty() {
            self.status_message = tr!("No visible photos are labeled Rejected.").to_string();
            cx.notify();
            return;
        }
        self.flush_before_file_operation(window, cx);
        // A hidden RAW+JPEG partner moves with its visible half.
        let mut indices = self.expand_with_paired_siblings(&labelled);
        indices.dedup();
        let sources: Vec<PathBuf> =
            indices.iter().filter_map(|&i| self.photos.get(i).map(|p| p.path.clone())).collect();
        self.status_message = if sources.len() == 1 {
            tr!("Moving 1 rejected photo to %@…", REJECTED_FOLDER_NAME)
        } else {
            tr!("Moving %lld rejected photos to %@…", sources.len(), REJECTED_FOLDER_NAME)
        };
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let move_folder = folder.clone();
            let (rejected, outcome, cleanup_failure) = cx
                .background_executor()
                .spawn(async move {
                    let (rejected, outcome) = file_ops::move_rejected(&sources, &move_folder);
                    // The ledger follows the photos and the folder forgets their faces
                    // (SwiftUI finishRejectedMove, onImagesDeleted).
                    let cleanup_failure = crate::removed_photo_cleanup::after_photos_moved(&outcome.completed);
                    (rejected, outcome, cleanup_failure)
                })
                .await;
            let _ = this.update_in(cx, |app, window, cx| {
                if let Some(failure) = cleanup_failure {
                    app.log_activity(failure, true);
                }
                let moved = outcome.completed.len();
                let mut message = String::new();
                if moved > 0 {
                    message = if moved == 1 {
                        tr!("Moved 1 rejected photo to %@", REJECTED_FOLDER_NAME)
                    } else {
                        tr!("Moved %lld rejected photos to %@", moved, REJECTED_FOLDER_NAME)
                    };
                }
                if let Some((src, err)) = outcome.failures.first() {
                    let name = crate::rename::path_file_name(src);
                    let failed = if outcome.failures.len() == 1 {
                        tr!("Failed to move 1 rejected file to %1$@/ (%2$@: %3$@)", REJECTED_FOLDER_NAME, name, err)
                    } else {
                        tr!(
                            "Failed to move %1$lld rejected files to %2$@/ (%3$@: %4$@)",
                            outcome.failures.len(),
                            REJECTED_FOLDER_NAME,
                            name,
                            err
                        )
                    };
                    message = if message.is_empty() { failed } else { format!("{message}. {failed}") };
                }
                if app.current_dir.as_deref() == Some(folder.as_path())
                    && (moved > 0 || !outcome.failures.is_empty())
                {
                    app.load_directory(folder.clone(), window, cx);
                }
                let _ = rejected;
                app.status_message = message;
                app.log_activity(app.status_message.clone(), !outcome.failures.is_empty());
                cx.notify();
            });
        })
        .detach();
    }

    // -----------------------------------------------------------------------
    // Remove All IPTC Metadata
    // -----------------------------------------------------------------------

    /// Edit › Remove All IPTC Metadata: confirms, offering SwiftUI's choice of image files,
    /// XMP sidecars or both when any selected photo has a sidecar.
    pub(crate) fn confirm_remove_all_iptc(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let targets = self.file_command_targets();
        if targets.is_empty() {
            return;
        }
        self.flush_before_file_operation(window, cx);
        let count = targets.len();
        let any_sidecar = targets.iter().any(|p| metadata_strip::has_xmp_sidecar(p));
        let (detail, answers, choices): (String, Vec<&str>, Vec<Option<IptcTarget>>) = if any_sidecar {
            (
                if count == 1 {
                    tr!("Some of the 1 selected image has an XMP sidecar file. Where do you want to remove metadata from?").to_string()
                } else {
                    tr!("Some of the %lld selected images have an XMP sidecar file. Where do you want to remove metadata from?", count)
                },
                vec![tr!("Cancel"), tr!("Remove from Image Files Only"), tr!("Delete XMP Sidecars Only"), tr!("Remove from Both")],
                vec![None, Some(IptcTarget::ImageFiles), Some(IptcTarget::Sidecars), Some(IptcTarget::Both)],
            )
        } else {
            (
                if count == 1 {
                    tr!("Remove all IPTC and XMP metadata from 1 image? This writes directly to the files and cannot be undone.").to_string()
                } else {
                    tr!("Remove all IPTC and XMP metadata from %lld images? This writes directly to the files and cannot be undone.", count)
                },
                vec![tr!("Cancel"), tr!("Remove")],
                vec![None, Some(IptcTarget::ImageFiles)],
            )
        };
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            tr!("Remove All IPTC Metadata"),
            Some(&detail),
            &answers,
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let Ok(choice) = answer.await else {
                return;
            };
            let Some(Some(target)) = choices.get(choice).copied() else {
                return;
            };
            let _ = this.update_in(cx, |app, window, cx| app.remove_all_iptc(targets, target, window, cx));
        })
        .detach();
    }

    fn remove_all_iptc(
        &mut self,
        targets: Vec<PathBuf>,
        target: IptcTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.status_message = tr!("Removing IPTC metadata…").to_string();
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let paths = targets.clone();
            let report = cx
                .background_executor()
                .spawn(async move {
                    let mut stripped = 0usize;
                    let mut signed = Vec::new();
                    let mut errors: Vec<(PathBuf, String)> = Vec::new();
                    // SwiftUI strips sidecars first, then the image files.
                    if matches!(target, IptcTarget::Sidecars | IptcTarget::Both) {
                        for path in &paths {
                            match metadata_strip::strip_sidecar(path) {
                                Ok(SidecarStrip::Missing) => {}
                                Ok(_) => stripped += 1,
                                Err(e) => {
                                    errors.push((path.clone(), e.to_string()));
                                    return (stripped, signed, errors);
                                }
                            }
                        }
                    }
                    if matches!(target, IptcTarget::ImageFiles | IptcTarget::Both) {
                        for path in &paths {
                            match metadata_strip::strip_image_file(path) {
                                Ok(FileStrip::Stripped) => stripped += 1,
                                Ok(FileStrip::SkippedSigned) => signed.push(path.clone()),
                                Ok(_) => {}
                                Err(e) => errors.push((path.clone(), e.to_string())),
                            }
                            if let Err(e) = metadata_strip::discard_metadata_records(path) {
                                errors.push((path.clone(), format!("unsaved edits were kept: {e}")));
                            }
                        }
                    }
                    (stripped, signed, errors)
                })
                .await;
            let _ = this.update_in(cx, |app, _window, cx| {
                let (stripped, signed, errors) = report;
                app.reload_metadata_after_file_rewrite(&targets);
                let mut message = if signed.is_empty() {
                    tr!("Removed IPTC metadata (%lld file(s) updated)", stripped)
                } else {
                    tr!(
                        "Removed IPTC metadata (%1$lld file(s) updated); skipped %2$lld file(s) with Content Credentials",
                        stripped,
                        signed.len()
                    )
                };
                if let Some((path, err)) = errors.first() {
                    message = tr!(
                        "Failed to remove IPTC metadata from %@: %@",
                        crate::rename::path_file_name(path),
                        err
                    );
                }
                app.status_message = message;
                app.log_activity(app.status_message.clone(), !errors.is_empty());
                cx.notify();
            });
        })
        .detach();
    }

    /// Re-reads metadata for photos whose files or sidecars were rewritten outside the writer.
    fn reload_metadata_after_file_rewrite(&mut self, paths: &[PathBuf]) {
        for path in paths {
            let bundle = read_metadata(path);
            self.metadata_map.insert(path.clone(), bundle.metadata);
            match bundle.edits {
                Some(ed) => {
                    self.edits.insert(path.clone(), ed);
                }
                None => {
                    self.edits.remove(path);
                }
            }
            let rev = sidecar_xmp_revision(path);
            if let Ok(mut map) = self.xmp_baselines.lock() {
                map.insert(path.clone(), rev);
            }
        }
        self.sync_form_from_selection();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_as_renders_full_size_sdr_with_metadata_and_no_watermark() {
        let base = ExportPreset {
            jpeg_quality: 77,
            max_long_edge: Some(2048),
            watermark_enabled: true,
            sign_c2pa: true,
            metadata_policy: ExportMetadataPolicy::StripAll,
            location_mode: ExportLocationMode::FormatSubfolder,
            ..ExportPreset::default()
        };
        let png = save_as_preset(&base, SaveAsFormat::Png);
        assert_eq!(png.format, ExportFormat::Png);
        assert_eq!(png.jpeg_quality, 77);
        assert_eq!(png.max_long_edge, None);
        assert!(!png.watermark_enabled && !png.sign_c2pa);
        assert_eq!(png.metadata_policy, ExportMetadataPolicy::FullIptcXmp);
        let dir = resolve_export_output_dir(Path::new("/shoot/a.NEF"), &png).unwrap();
        assert_eq!(dir, Path::new("/shoot/Edited_PNG"));
        let jpg = save_as_preset(&base, SaveAsFormat::Jpeg);
        let dir = resolve_export_output_dir(Path::new("/shoot/a.NEF"), &jpg).unwrap();
        assert_eq!(dir, Path::new("/shoot/Edited_JPEG"));
    }
}

// ---------------------------------------------------------------------------
// Add to Subfolder, Move to Folder, and folder commands from the sidebar menu
// ---------------------------------------------------------------------------

impl PhotoApp {
    /// Add to Subfolder…: asks for a name, then moves the selection into that sub-folder of the
    /// open folder (SwiftUI `promptAddSelectedImagesToSubfolder`).
    pub(crate) fn prompt_add_selection_to_subfolder(&mut self, cx: &mut Context<Self>) {
        let Some(folder) = self.current_dir.clone() else {
            return;
        };
        if self.file_command_targets().is_empty() {
            return;
        }
        self.open_name_prompt(
            tr!("Add to Subfolder"),
            tr!("Enter a name for the subfolder."),
            "",
            tr!("Add"),
            move |app, name, window, cx| {
                let Some(valid) = crate::export::sanitize_export_subfolder_name(&name) else {
                    app.status_message = tr!("“%@” can't be used as a folder name.", name);
                    return;
                };
                app.move_selection_into(folder.join(valid), window, cx);
            },
            cx,
        );
    }

    /// Move to Folder…: picks a destination folder, then moves the selection there.
    pub(crate) fn prompt_move_selection_to_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(folder) = self.current_dir.clone() else {
            return;
        };
        let count = self.file_command_targets().len();
        if count == 0 {
            return;
        }
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(tr!("Move Here").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let Some(dest) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update_in(cx, |app, window, cx| {
                if file_ops_same_dir(&dest, &folder) {
                    app.status_message = tr!("Destination is the same as the current folder.").to_string();
                    cx.notify();
                    return;
                }
                app.move_selection_into(dest, window, cx);
            });
        })
        .detach();
    }

    pub(super) fn move_selection_into(&mut self, destination: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(folder) = self.current_dir.clone() else {
            return;
        };
        let targets = self.file_command_targets();
        if targets.is_empty() {
            return;
        }
        self.flush_before_file_operation(window, cx);
        let dest_name = crate::rename::path_file_name(&destination);
        self.status_message = if targets.len() == 1 {
            tr!("Moving 1 photo to %@…", dest_name)
        } else {
            tr!("Moving %lld photos to %@…", targets.len(), dest_name)
        };
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let move_dest = destination.clone();
            let (outcome, cleanup_failure) = cx
                .background_executor()
                .spawn(async move {
                    let outcome = file_ops::move_bundles(&targets, &move_dest);
                    let cleanup_failure = crate::removed_photo_cleanup::after_photos_moved(&outcome.completed);
                    (outcome, cleanup_failure)
                })
                .await;
            let _ = this.update_in(cx, |app, window, cx| {
                if let Some(failure) = cleanup_failure {
                    app.log_activity(failure, true);
                }
                let moved = outcome.completed.len();
                let mut message = if moved == 1 {
                    tr!("Moved 1 photo to %@", dest_name)
                } else {
                    tr!("Moved %lld photos to %@", moved, dest_name)
                };
                if let Some((src, err)) = outcome.failures.first() {
                    message = tr!(
                        "%1$@; %2$lld failed (%3$@: %4$@)",
                        message,
                        outcome.failures.len(),
                        crate::rename::path_file_name(src),
                        err
                    );
                }
                if app.current_dir.as_deref() == Some(folder.as_path()) {
                    app.load_directory(folder.clone(), window, cx);
                }
                app.relist_panes_showing(&destination, window, cx);
                app.status_message = message;
                app.log_activity(app.status_message.clone(), !outcome.failures.is_empty());
                cx.notify();
            });
        })
        .detach();
    }

    /// Sidebar › New Subfolder…
    pub(crate) fn prompt_new_subfolder(&mut self, parent: PathBuf, cx: &mut Context<Self>) {
        self.open_name_prompt(tr!("New Subfolder"), "", "", tr!("Create"), move |app, name, _window, cx| {
            let Some(valid) = crate::export::sanitize_export_subfolder_name(&name) else {
                app.status_message = tr!("“%@” can't be used as a folder name.", name);
                return;
            };
            let path = parent.join(&valid);
            if path.exists() {
                app.status_message = tr!("A folder named \"%@\" already exists.", valid);
                return;
            }
            match std::fs::create_dir(&path) {
                Ok(()) => {
                    app.refresh_sidebar_folder(&parent);
                    app.status_message = tr!("Created “%@”", valid);
                }
                Err(e) => app.status_message = tr!("Couldn't create “%@”: %@", valid, e),
            }
            cx.notify();
        }, cx);
    }

    /// Sidebar › Rename… on a sub-folder.
    pub(crate) fn prompt_rename_folder(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        let current = crate::rename::path_file_name(&dir);
        self.open_name_prompt(tr!("Rename Folder"), "", &current, tr!("Rename"), move |app, name, window, cx| {
            let Some(valid) = crate::export::sanitize_export_subfolder_name(&name) else {
                app.status_message = tr!("“%@” can't be used as a folder name.", name);
                return;
            };
            let Some(parent) = dir.parent().map(PathBuf::from) else {
                return;
            };
            let target = parent.join(&valid);
            if target == dir {
                return;
            }
            if target.exists() {
                app.status_message = tr!("A folder named \"%@\" already exists.", valid);
                return;
            }
            let lease = crate::reservation_lock::acquire_folder(&dir);
            if let Err(e) = lease {
                app.status_message = tr!("Couldn't rename the folder: %@", e);
                return;
            }
            match std::fs::rename(&dir, &target) {
                Ok(()) => {
                    app.retarget_folder_references(&dir, &target);
                    app.refresh_sidebar_folder(&parent);
                    if app.current_dir.as_ref().is_some_and(|c| c.starts_with(&dir)) {
                        let reopened = app
                            .current_dir
                            .as_ref()
                            .and_then(|c| c.strip_prefix(&dir).ok())
                            .map(|rest| target.join(rest))
                            .unwrap_or_else(|| target.clone());
                        app.load_directory(reopened, window, cx);
                    }
                    app.status_message = tr!("Renamed the folder to “%@”", valid);
                }
                Err(e) => app.status_message = tr!("Couldn't rename the folder: %@", e),
            }
            cx.notify();
        }, cx);
    }

    /// Sidebar › Move to Trash on a sub-folder, after a confirmation.
    pub(crate) fn confirm_trash_folder(&mut self, dir: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let name = crate::rename::path_file_name(&dir);
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            &tr!("Move “%@” to the Trash?", name),
            Some(tr!("The folder and everything in it will be moved to the Trash.")),
            &[tr!("Cancel"), tr!("Move to Trash")],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(1) {
                return;
            }
            let _ = this.update_in(cx, |app, window, cx| {
                let result = crate::reservation_lock::acquire_folder(&dir)
                    .map_err(|e| anyhow::anyhow!("{e}"))
                    .and_then(|_lease| crate::trash::trash_path(&dir));
                match result {
                    Ok(_) => {
                        if let Some(parent) = dir.parent() {
                            app.refresh_sidebar_folder(parent);
                        }
                        app.favorites.retain(|f| !f.starts_with(&dir));
                        save_favorites(&app.favorites);
                        if app.current_dir.as_ref().is_some_and(|c| c.starts_with(&dir))
                            && let Some(parent) = dir.parent().map(PathBuf::from)
                        {
                            app.load_directory(parent, window, cx);
                        }
                        app.status_message = tr!("Moved “%@” to the Trash", name);
                    }
                    Err(e) => app.status_message = tr!("Couldn't move “%@” to the Trash: %@", name, e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Re-lists a folder's children in the sidebar after a folder was created, renamed or
    /// removed inside it.
    pub(crate) fn refresh_sidebar_folder(&mut self, dir: &Path) {
        let key = Self::normalize_dir_key(dir);
        self.sidebar_children_cache.insert(key, list_subdirectories(dir));
        if let Some(cur) = self.current_dir.clone()
            && cur.as_path() == dir
        {
            self.subfolders = list_subdirectories(&cur);
        }
    }

    /// Favourites and tabs pointing into a renamed folder follow it.
    fn retarget_folder_references(&mut self, old: &Path, new: &Path) {
        let remap = |p: &PathBuf| p.strip_prefix(old).ok().map(|rest| new.join(rest));
        let mut changed = false;
        for fav in &mut self.favorites {
            if let Some(n) = remap(fav) {
                *fav = n;
                changed = true;
            }
        }
        if changed {
            save_favorites(&self.favorites);
        }
        self.remap_pane_folders(&|dir: &Path| remap(&dir.to_path_buf()));
    }
}

fn file_ops_same_dir(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}
