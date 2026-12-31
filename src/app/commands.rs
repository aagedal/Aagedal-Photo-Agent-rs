//! Running keyboard-profile commands, shared by key presses and menu items so a chord and its
//! menu item can never diverge, plus the API other features use to add context-specific keys.
//!
//! # Adding keys for a feature
//!
//! Register a [`ContextKeyLayer`] with [`PhotoApp::register_context_key_layer`]. While the layer
//! is active it sees key presses after modal dialogs and text fields, and before workspace
//! gestures and the shortcut profile. Return [`KeyOutcome::Handled`] to consume the press.
//!
//! ```ignore
//! app.register_context_key_layer(ContextKeyLayer {
//!     name: "face-review",
//!     is_active: |app| app.mode == ViewMode::Faces,
//!     handle: |app, press, window, cx| match (press.chord.key.as_str(), press.chord.modifiers) {
//!         ("g", m) if m == KeyMods::COMMAND => { app.group_selected_faces(window, cx); KeyOutcome::Handled }
//!         _ => KeyOutcome::Ignored,
//!     },
//! });
//! ```
//!
//! Keys that should be user-configurable and appear in menus belong in
//! [`crate::keyboard::Command`] instead: add a variant (Rust-only ids start with `rust.`), give
//! it defaults in `Command::default_chords`, map it in `crate::shortcuts::command_action` (or
//! handle it in [`PhotoApp::run_app_command`]) and list it in `crate::menus`.

// The layer API is for feature streams (face review, Match Setup) that register their own keys.
#![allow(dead_code)]

use super::*;
use crate::keyboard::caption_advance::AdvanceCommand;
use crate::keyboard::{Command, KeyChord, KeyOs};
use crate::template_apply_mode::TemplateApplyMode;

/// What a context key layer did with a press.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyOutcome {
    Handled,
    Ignored,
}

/// A key press, in canonical form.
#[derive(Debug, Clone)]
pub struct KeyPress {
    pub chord: KeyChord,
    /// The character the key types, if any (`?` for ⇧/ on U.S. layouts).
    pub key_char: Option<String>,
    pub is_repeat: bool,
}

/// Context-specific keys for a feature (face review, Match Setup, Analysis tools…).
#[derive(Clone, Copy)]
pub struct ContextKeyLayer {
    pub name: &'static str,
    pub is_active: fn(&PhotoApp) -> bool,
    pub handle: fn(&mut PhotoApp, &KeyPress, &mut Window, &mut Context<PhotoApp>) -> KeyOutcome,
}

impl PhotoApp {
    /// Adds (or replaces, by name) a context key layer.
    pub(crate) fn register_context_key_layer(&mut self, layer: ContextKeyLayer) {
        self.context_key_layers.retain(|l| l.name != layer.name);
        self.context_key_layers.push(layer);
    }

    pub(crate) fn unregister_context_key_layer(&mut self, name: &str) {
        self.context_key_layers.retain(|l| l.name != name);
    }

    /// Offers a press to the active context layers, most recently registered first.
    pub(super) fn dispatch_context_key_layers(
        &mut self,
        press: &KeyPress,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let layers: Vec<ContextKeyLayer> = self.context_key_layers.iter().rev().copied().collect();
        for layer in layers {
            if (layer.is_active)(self) && (layer.handle)(self, press, window, cx) == KeyOutcome::Handled {
                return true;
            }
        }
        false
    }

    /// Runs a profile command from a menu item. Menu items follow the same rules as keys,
    /// including SwiftUI's hidden-selection rule.
    pub(crate) fn run_menu_command(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        let ctx = self.mode.shortcut_context();
        if crate::shortcuts::suppressed_on_hidden_selection(command, ctx) {
            return;
        }
        let action = crate::shortcuts::command_action(command, ctx);
        self.perform_shortcut_action(action, window, cx);
    }

    /// ⇧⌘W Write All Pending Metadata, and Rust's former "Save Metadata": persists Develop
    /// edits, applies the metadata form to the selection and writes everything queued, then
    /// writes the open folder's pending `.photo_metadata` records.
    pub(crate) fn write_all_pending(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode == ViewMode::Edit {
            self.flush_active_develop_drag(window, cx);
            self.persist_current_edits_to_xmp();
            self.status_message = tr!("Wrote pending edits to the photo's XMP").to_string();
        } else {
            self.apply_form_to_selection(false, cx);
        }
        self.drain_metadata_writer();
        self.write_pending_metadata_records(window, cx);
        cx.notify();
    }

    /// SwiftUI's Write All Pending (`requestWriteAllPendingMetadata`, ContentView:2071): photos
    /// in the open folder whose `.photo_metadata` record holds edits not yet in the file (Save
    /// History Only, or a draft from Photo Agent for Mac) are written as the write preset says,
    /// and their pending flag is cleared. When any of them carries C2PA Content Credentials,
    /// SwiftUI's "C2PA Protected Images" alert asks first: Skip C2PA, Write Anyway or Cancel.
    fn write_pending_metadata_records(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(folder) = self.current_dir.clone() else {
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            let scan_folder = folder.clone();
            let c2pa_count = cx
                .background_executor()
                .spawn(async move {
                    let photos = crate::pending_metadata::photos_with_pending(&scan_folder);
                    (!photos.is_empty())
                        .then(|| photos.iter().filter(|p| crate::metadata::file_has_embedded_c2pa(p)).count())
                })
                .await;
            let Some(c2pa_count) = c2pa_count else { return };
            let _ = this.update_in(cx, |app, window, cx| {
                if app.current_dir.as_ref() != Some(&folder) {
                    return;
                }
                if c2pa_count == 0 {
                    app.spawn_write_pending(folder, true, window, cx);
                } else {
                    app.prompt_write_all_c2pa(folder, c2pa_count, window, cx);
                }
            });
        })
        .detach();
    }

    /// SwiftUI's "C2PA Protected Images" alert (ContentView:1148).
    fn prompt_write_all_c2pa(&mut self, folder: PathBuf, count: usize, window: &mut Window, cx: &mut Context<Self>) {
        let detail = if count == 1 {
            tr!("1 pending image has C2PA content credentials in this folder. Writing metadata will invalidate the authenticity chain.").to_string()
        } else {
            tr!("%lld pending images have C2PA content credentials in this folder. Writing metadata will invalidate the authenticity chain.", count)
        };
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            tr!("C2PA Protected Images"),
            Some(&detail),
            &[
                gpui::PromptButton::cancel(tr!("Cancel")),
                gpui::PromptButton::new(tr!("Skip C2PA")),
                gpui::PromptButton::new(tr!("Write Anyway")),
            ],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let skip_c2pa = match answer.await.ok() {
                Some(1) => true,
                Some(2) => false,
                _ => return,
            };
            let _ = this.update_in(cx, |app, window, cx| {
                if app.current_dir.as_ref() == Some(&folder) {
                    app.spawn_write_pending(folder, skip_c2pa, window, cx);
                }
            });
        })
        .detach();
    }

    /// Writes the folder's pending metadata in the background. With `skip_c2pa`, C2PA-signed
    /// photos the preset would embed into are left pending.
    fn spawn_write_pending(&mut self, folder: PathBuf, skip_c2pa: bool, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let summary = cx
                .background_executor()
                .spawn(async move {
                    let photos = crate::pending_metadata::photos_with_pending(&folder);
                    (!photos.is_empty()).then(|| crate::pending_metadata::write_all_pending(&photos, skip_c2pa))
                })
                .await;
            let Some(summary) = summary else { return };
            let _ = this.update_in(cx, |app, _window, cx| {
                for path in &summary.written {
                    app.metadata_map.insert(path.clone(), read_metadata(path).metadata);
                    if let Ok(mut map) = app.xmp_baselines.lock() {
                        map.insert(path.clone(), sidecar_xmp_revision(path));
                    }
                }
                app.status_message = summary.status_line();
                app.log_activity(app.status_message.clone(), !summary.failed.is_empty());
                app.sync_form_from_selection();
                cx.notify();
            });
        })
        .detach();
    }

    /// Commands with no dedicated [`ShortcutAction`].
    pub(super) fn run_app_command(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        match command {
            Command::ShowWebImport => self.open_web_import_modal(cx),
            Command::MetadataReview => self.open_metadata_review(window, cx),
            Command::BackupEditedFiles => {
                self.active_drawer = ActiveDrawer::Export;
                self.status_message = tr!("Back up edited files from the Export drawer").to_string();
                cx.notify();
            }
            Command::RenderAll => {
                let saved = self.selected_indices.clone();
                let visible = self.visible_indices();
                if visible.is_empty() {
                    return;
                }
                self.selected_indices = visible.into_iter().collect();
                self.export_selected_photo(window, cx);
                self.selected_indices = saved;
                cx.notify();
            }
            Command::ProcessVariablesAll => {
                let saved = self.selected_indices.clone();
                self.selected_indices = self.visible_indices().into_iter().collect();
                self.apply_form_to_selection(true, cx);
                self.selected_indices = saved;
                cx.notify();
            }
            Command::ShowRawMetadata => {
                self.show_raw_metadata_modal = !self.show_raw_metadata_modal;
                cx.notify();
            }
            Command::RenderAndSignSelected => {
                self.active_drawer = ActiveDrawer::Export;
                self.status_message =
                    tr!("Render and Sign: enable Content Credentials in the Export drawer, then export").to_string();
                cx.notify();
            }
            // SwiftUI's Add New Mask is a circular radial (ellipse) mask.
            Command::AddNewMask => {
                if self.mode == ViewMode::Edit {
                    self.add_mask_layer(MaskKind::Radial, false, window, cx);
                }
            }
            Command::RemoveOrResetSelectedEditLayer => {
                if self.mode == ViewMode::Edit {
                    self.delete_selected_layer(window, cx);
                }
            }
            // SwiftUI delivers Toggle HDR to the Develop workspace only.
            Command::ToggleHdr => {
                if self.mode == ViewMode::Edit {
                    self.toggle_hdr_editing(window, cx);
                }
            }
            Command::ScopeWaveform | Command::ScopeParade | Command::ScopeVectorscope | Command::ScopeGamut => {
                self.scope_mode = match command {
                    Command::ScopeWaveform => ScopeMode::Waveform,
                    Command::ScopeParade => ScopeMode::Parade,
                    Command::ScopeVectorscope => ScopeMode::Vectorscope,
                    _ => ScopeMode::Chromaticity,
                };
                if self.mode == ViewMode::Edit && self.working.is_some() {
                    self.reprocess_preview(window, cx);
                } else {
                    self.refresh_scope_from_selection(window);
                    cx.notify();
                }
            }
            Command::ToggleGamutClipping => {
                self.gamut_proof_target = if self.gamut_proof_target == GamutProofTarget::Off {
                    GamutProofTarget::Srgb
                } else {
                    GamutProofTarget::Off
                };
                if self.mode == ViewMode::Edit && self.working.is_some() {
                    self.reprocess_preview(window, cx);
                } else {
                    cx.notify();
                }
            }
            Command::ToggleCleanFeed => self.toggle_clean_feed_output(cx),
            Command::UploadAll => {
                self.selected_indices = self.visible_indices().into_iter().collect();
                self.active_drawer = ActiveDrawer::Upload;
                cx.notify();
            }
            // SwiftUI `performBrowserTabCommand`: Browser workspace only.
            Command::ShowNextBrowserTab | Command::ShowPreviousBrowserTab => {
                if self.mode == ViewMode::Browser {
                    let offset = if command == Command::ShowNextBrowserTab { 1 } else { -1 };
                    self.activate_adjacent_pane(offset, window, cx);
                }
            }
            Command::SaveAsJpeg => self.save_selected_as(super::file_commands::SaveAsFormat::Jpeg, window, cx),
            Command::SaveAsPng => self.save_selected_as(super::file_commands::SaveAsFormat::Png, window, cx),
            Command::DuplicateSelected => self.duplicate_selected(window, cx),
            Command::MoveRejectedToFolder => self.move_rejected_to_folder(window, cx),
            Command::RemoveAllIptc => self.confirm_remove_all_iptc(window, cx),
            other => {
                // Every other command maps to a ShortcutAction (crate::shortcuts::command_action).
                let action = crate::shortcuts::command_action(other, self.mode.shortcut_context());
                if action != ShortcutAction::Run(other) {
                    self.perform_shortcut_action(action, window, cx);
                }
            }
        }
    }

    pub(super) fn run_develop_gesture(&mut self, gesture: DevelopGesture, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode != ViewMode::Edit {
            return;
        }
        match gesture {
            DevelopGesture::AddBrushMask => self.add_mask_layer(MaskKind::Brush, false, window, cx),
            DevelopGesture::AddRadialMask => self.add_mask_layer(MaskKind::Radial, false, window, cx),
            DevelopGesture::AddGradientMask => self.add_mask_layer(MaskKind::Linear, false, window, cx),
            DevelopGesture::BrushSmaller => {
                self.brush_size = (self.brush_size / 1.15).max(1.0);
                cx.notify();
            }
            DevelopGesture::BrushLarger => {
                self.brush_size = (self.brush_size * 1.15).min(1000.0);
                cx.notify();
            }
            DevelopGesture::BrushSofter => {
                self.brush_hardness = (self.brush_hardness - 10.0).max(0.0);
                cx.notify();
            }
            DevelopGesture::BrushHarder => {
                self.brush_hardness = (self.brush_hardness + 10.0).min(100.0);
                cx.notify();
            }
            DevelopGesture::RemoveSelectedLayer => self.delete_selected_layer(window, cx),
            DevelopGesture::PasteWithCrop => {
                let mask = self.selective_edit_mask;
                self.selective_edit_mask.geometry = true;
                self.paste_edits_to_selection(window, cx);
                self.selective_edit_mask = mask;
            }
        }
    }

    /// Whether a Develop brush (or AI brush) layer is selected: `[`/`]` size it and X erases.
    pub(super) fn brush_context_active(&self) -> bool {
        if self.mode != ViewMode::Edit {
            return false;
        }
        let Some(id) = self.selected_layer_id else {
            return false;
        };
        self.current_edits()
            .layers
            .iter()
            .any(|l| l.id == id && matches!(l.kind, MaskKind::Brush | MaskKind::AiMask))
    }

    /// Return in the grid: open the selected photos in their default app (SwiftUI does the
    /// same on double-click).
    pub(super) fn open_selection_in_default_app(&mut self, cx: &mut Context<Self>) {
        let paths: Vec<PathBuf> = self
            .selected_indices_in_display_order()
            .into_iter()
            .filter_map(|i| self.photos.get(i).map(|p| p.path.clone()))
            .collect();
        for path in &paths {
            open_with_default_app(path);
        }
        if !paths.is_empty() {
            self.status_message = if paths.len() == 1 {
                tr!("Opened 1 photo in the default app").to_string()
            } else {
                tr!("Opened %lld photos in the default app", paths.len())
            };
            cx.notify();
        }
    }

    /// ⌘W: close the tab when the Browser has more than one, otherwise the window (which quits,
    /// confirming first while background work runs).
    pub(super) fn close_tab_or_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode == ViewMode::Browser && self.panes.has_multiple() {
            self.close_active_pane(window, cx);
        } else {
            self.quit_with_warning(true, window, cx);
        }
    }

    /// Quit (or close the main window, which quits), asking first while background work runs, as
    /// SwiftUI's "Background Work Still Running" alert does.
    pub(super) fn quit_with_warning(&mut self, closing_window: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.quit_prompt_open {
            return;
        }
        let Some(jobs) = self.active_background_jobs_summary().filter(|_| !self.confirm_quit_while_busy) else {
            self.request_quit(cx);
            return;
        };
        let several = jobs.contains(',');
        let (detail, confirm) = match (closing_window, several) {
            (true, true) => (tr!("%@ are still running. Close the main window anyway?", jobs), tr!("Close Anyway")),
            (true, false) => (tr!("%@ is still running. Close the main window anyway?", jobs), tr!("Close Anyway")),
            (false, true) => (
                tr!("%@ are still running. Quit anyway? Quitting first waits for metadata writes; other work stops.", jobs),
                tr!("Quit Anyway"),
            ),
            (false, false) => (
                tr!("%@ is still running. Quit anyway? Quitting first waits for metadata writes; other work stops.", jobs),
                tr!("Quit Anyway"),
            ),
        };
        self.quit_prompt_open = true;
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            tr!("Background Work Still Running"),
            Some(&detail),
            &[tr!("Keep Running"), confirm],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let choice = answer.await;
            let _ = this.update(cx, |app, cx| {
                app.quit_prompt_open = false;
                if let Ok(1) = choice {
                    app.confirm_quit_while_busy = true;
                    app.request_quit(cx);
                }
            });
        })
        .detach();
    }

    // -----------------------------------------------------------------------
    // Entry points for the menu bar (crate::menus)
    // -----------------------------------------------------------------------

    /// A fixed menu item (Undo, Copy…) does exactly what its key does.
    pub(crate) fn menu_press_chord(&mut self, chord: &KeyChord, window: &mut Window, cx: &mut Context<Self>) {
        let m = chord.modifiers;
        let (platform, control) = match KeyOs::current() {
            KeyOs::Mac => (m.command(), m.control()),
            KeyOs::Other => (m.control(), m.command()),
        };
        let event = KeyDownEvent {
            keystroke: gpui::Keystroke {
                modifiers: gpui::Modifiers { control, alt: m.option(), shift: m.shift(), platform, function: false },
                key: crate::keyboard::chord::gpui_key_from_swift(&chord.key),
                key_char: None,
            },
            is_held: false,
            prefer_character_input: false,
        };
        self.handle_key_down(&event, window, cx);
    }

    pub(crate) fn perform_menu_action(&mut self, action: ShortcutAction, window: &mut Window, cx: &mut Context<Self>) {
        self.perform_shortcut_action(action, window, cx);
    }

    pub(crate) fn menu_request_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.quit_with_warning(false, window, cx);
    }

    pub(crate) fn menu_close_tab_or_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_tab_or_window(window, cx);
    }

    /// View › Close Tab: closes the active Browser pane, never the window; closing the last
    /// pane leaves an empty tab (SwiftUI `performBrowserTabCommand(.closeTab)`).
    pub(crate) fn menu_close_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode == ViewMode::Browser {
            self.close_active_pane(window, cx);
        }
    }

    pub(crate) fn menu_open_settings(&mut self, shortcuts: bool, cx: &mut Context<Self>) {
        let tab = if shortcuts { SettingsTab::Shortcuts } else { SettingsTab::General };
        self.open_settings_window(tab, cx);
    }

    pub(crate) fn menu_toggle_cheatsheet(&mut self, cx: &mut Context<Self>) {
        self.show_shortcuts_help = !self.show_shortcuts_help;
        cx.notify();
    }

    pub(crate) fn menu_show_status(&mut self, message: String, cx: &mut Context<Self>) {
        self.status_message = message;
        cx.notify();
    }

    /// File › Open Recent.
    pub(crate) fn menu_open_recent(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if path.is_dir() {
            self.load_directory(path, window, cx);
        } else {
            self.status_message = tr!("“%@” is no longer available", path.display());
            cx.notify();
        }
    }
}

impl PhotoApp {
    /// Caption Workspace advance keys (SwiftUI `CaptionAdvanceShortcutRouter`): Save & Next
    /// (⌃↩) and Write & Next (⌃⌥↩) by default, editable in Settings. They work while a text
    /// field owns input, so this runs before typing is routed.
    pub(super) fn caption_advance_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.mode != ViewMode::Caption || self.show_quick_template_modal {
            return false;
        }
        let chord = KeyChord::from_keystroke(&event.keystroke);
        let Some(command) = cx.global::<Keymap>().caption.resolve(&chord, event.is_held) else {
            return false;
        };
        if self.primary_index.is_some() {
            match command {
                AdvanceCommand::SaveAndNext => self.save_and_next(false, window, cx),
                AdvanceCommand::WriteAndNext => self.write_and_next(window, cx),
            }
        }
        true
    }

    /// Write & Next: write the photo's metadata to disk, then advance (just write on the last).
    pub(super) fn write_and_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prev_focus = self.active_input;
        let visible = self.visible_indices();
        let has_next = self
            .primary_index
            .and_then(|p| visible.iter().position(|&v| v == p))
            .is_some_and(|pos| pos + 1 < visible.len());
        self.apply_form_to_selection(false, cx);
        self.drain_metadata_writer();
        if has_next {
            self.select_relative(1, false, window, cx);
            self.active_input = prev_focus.or(Some(InputFieldId::Description));
        } else {
            self.status_message = tr!("Wrote the last photo").to_string();
        }
        cx.notify();
    }

    /// Template palette keys SwiftUI adds to Return: ⌥↩ fills empty fields, ⇧↩ appends, and
    /// ⌘, opens template management. (Plain Return and the arrows are handled by the palette's
    /// filter field; a bare M types into that field, so it does not manage templates here.)
    pub(super) fn template_palette_key(
        &mut self,
        key: &str,
        mods: ShortcutModifiers,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.show_quick_template_modal || self.quick_template_creating {
            return false;
        }
        let plain_mods = !mods.primary && !mods.control;
        if key == "enter" && plain_mods && (mods.shift || mods.alt) && self.mode != ViewMode::Edit {
            let mode = TemplateApplyMode::from_modifiers(mods.shift, mods.alt);
            let matches = self.filtered_quick_template_indices();
            let picked = matches.get(self.quick_template_cursor).or_else(|| matches.first()).copied();
            self.close_quick_template_modal(cx);
            if let Some(idx) = picked {
                self.apply_template_to_selection_with_mode(idx, mode, cx);
            }
            return true;
        }
        if key == "," && mods.primary && !mods.shift && !mods.alt && !mods.control {
            self.close_quick_template_modal(cx);
            let tab = if self.mode == ViewMode::Edit { SettingsTab::Develop } else { SettingsTab::Templates };
            self.open_settings_window(tab, cx);
            return true;
        }
        false
    }

    fn loupe_keeps_selection(&self) -> bool {
        self.mode == ViewMode::Loupe
            && self.selected_indices.len() > 1
            && self.primary_index.is_some_and(|p| self.selected_indices.contains(&p))
    }

    /// Arrows in a loupe opened on a multi-selection step through the selected photos in grid
    /// order, keep the set, and stop at either end (SwiftUI `stepFullScreen`).
    pub(super) fn loupe_step_within_selection(
        &mut self,
        delta: isize,
        extend: bool,
        visible: &[usize],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if extend || !self.loupe_keeps_selection() {
            return false;
        }
        let ordered: Vec<usize> =
            visible.iter().copied().filter(|i| self.selected_indices.contains(i)).collect();
        let Some(pos) = self.primary_index.and_then(|p| ordered.iter().position(|&i| i == p)) else {
            return false;
        };
        let target = pos as isize + delta;
        if target < 0 || target as usize >= ordered.len() {
            return true; // At the first or last selected photo.
        }
        let next = ordered[target as usize];
        self.primary_index = Some(next);
        self.show_before = false;
        self.reset_zoom_pan();
        self.sync_form_from_selection();
        self.ensure_loupe_and_neighbors_loaded(next, window, cx);
        self.refresh_scope_from_selection(window);
        cx.notify();
        true
    }

    /// In a loupe opened on a multi-selection, ratings, labels and the reject flag apply to the
    /// photo on screen and keep the selection; other selection commands first narrow it to that
    /// photo (SwiftUI `setRatingOnFullScreenImage` / `collapseSelectionToFullScreenImage`).
    /// Returns true when the action has been performed here.
    pub(super) fn loupe_scoped_action(
        &mut self,
        action: ShortcutAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.loupe_keeps_selection() {
            return false;
        }
        let Some(on_screen) = self.primary_index else {
            return false;
        };
        match loupe_scope(action) {
            LoupeScope::KeepSelection => false,
            LoupeScope::Collapse => {
                self.selected_indices.clear();
                self.selected_indices.insert(on_screen);
                self.sync_form_from_selection();
                false
            }
            LoupeScope::OnScreenOnly => {
                let kept = std::mem::take(&mut self.selected_indices);
                self.selected_indices.insert(on_screen);
                self.perform_shortcut_action(action, window, cx);
                // Auto-advance moved on through every photo; move on through the selection instead.
                let advanced = self.primary_index != Some(on_screen);
                let len = self.photos.len();
                self.selected_indices = kept.into_iter().filter(|&i| i < len).collect();
                if self.selected_indices.contains(&on_screen) {
                    self.primary_index = Some(on_screen);
                    if advanced {
                        let visible = self.visible_indices();
                        self.loupe_step_within_selection(1, false, &visible, window, cx);
                    } else {
                        self.sync_form_from_selection();
                    }
                }
                cx.notify();
                true
            }
        }
    }

    /// Turns float32 HDR editing on or off for the photo in Develop (the inspector's HDR button
    /// and the Toggle HDR command).
    pub(super) fn toggle_hdr_editing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = !self.current_edits().hdr_enabled;
        if next && self.scope_scale == ScopeScale::Sdr {
            self.scope_scale = ScopeScale::HdrStops;
        } else if !next {
            self.hdr_visualize_headroom = false;
        }
        self.update_current_edits(|s| s.hdr_enabled = next, true, window, cx);
        self.status_message = if next {
            tr!("HDR Editing ON — float32 headroom & HDR scopes active").to_string()
        } else {
            tr!("HDR Editing OFF (SDR 0–100%)").to_string()
        };
    }
}

/// `"Move to Trash (⌘⌫)"`: a tooltip or hint naming `command`'s current shortcut, if it has one.
pub(crate) fn with_shortcut(cx: &gpui::App, text: &str, command: Command) -> String {
    match cx.global::<Keymap>().label_for(command) {
        Some(label) => format!("{text} ({label})"),
        None => text.to_string(),
    }
}

/// `"Save & Next (⌃↩)"`, naming a Caption Workspace advance key if one is assigned.
pub(crate) fn with_caption_shortcut(cx: &gpui::App, text: &str, command: AdvanceCommand) -> String {
    let keymap = cx.global::<Keymap>();
    match keymap.caption.chord(command) {
        Some(chord) => format!("{text} ({})", chord.display_name_for(keymap.os())),
        None => text.to_string(),
    }
}

/// The Caption Workspace's status hint, from the current keys.
pub(crate) fn caption_workspace_hint(cx: &gpui::App) -> String {
    let keymap = cx.global::<Keymap>();
    let os = keymap.os();
    let mut parts = Vec::new();
    for command in AdvanceCommand::ALL {
        if let Some(chord) = keymap.caption.chord(command) {
            parts.push(format!("{} {}", chord.display_name_for(os), command.display_name()));
        }
    }
    for (command, what) in [
        (Command::CopyPreviousMetadata, tr!("Copy Prev")),
        (Command::NextMissingMetadata, tr!("Fix Next Issue")),
    ] {
        if let Some(label) = keymap.label_for(command) {
            parts.push(format!("{label} {what}"));
        }
    }
    tr!("Caption Workspace: %@", parts.join(" • "))
}

/// The current shortcut for `command`, or an empty string.
pub(crate) fn shortcut_label(cx: &gpui::App, command: Command) -> String {
    cx.global::<Keymap>().label_for(command).unwrap_or_default()
}

fn open_with_default_app(path: &Path) {
    #[cfg(target_os = "macos")]
    let mut cmd = std::process::Command::new("open");
    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", "start", ""]);
        c
    };
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let mut cmd = std::process::Command::new("xdg-open");
    let _ = cmd.arg(path).spawn();
}

/// How an action in a loupe opened on a multi-selection treats that selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LoupeScope {
    /// Navigation, view and panel commands: the selection stays as it is.
    KeepSelection,
    /// Ratings, labels and the reject flag: only the photo on screen, selection kept.
    OnScreenOnly,
    /// Other commands that act on the selection: narrow it to the photo on screen first.
    Collapse,
}

fn loupe_scope(action: ShortcutAction) -> LoupeScope {
    use ShortcutAction as A;
    match action {
        A::SetRating(_) | A::SetColor(_) | A::ToggleRejectFlag => LoupeScope::OnScreenOnly,
        A::Save
        | A::SaveAndExpandVariables
        | A::CopyMetadata
        | A::PasteMetadata
        | A::CopyPreviousMetadata
        | A::CopyPreviousPeopleOnly
        | A::CopyImagePaths
        | A::CopyEdits
        | A::PasteEdits
        | A::ApplyTemplateShortcut(_)
        | A::OpenQuickTemplateModal
        | A::RotateCcw
        | A::RotateCw
        | A::AutoTone
        | A::AutoDraftBatch
        | A::ResetEdits
        | A::TrashSelection
        | A::ExportSelection
        | A::OpenInDefaultApp => LoupeScope::Collapse,
        A::Run(command) => match command {
            Command::ToggleHdr
            | Command::ScopeWaveform
            | Command::ScopeParade
            | Command::ScopeVectorscope
            | Command::ScopeGamut
            | Command::ToggleGamutClipping
            | Command::ToggleCleanFeed
            | Command::ShowNextBrowserTab
            | Command::ShowPreviousBrowserTab
            | Command::NewBrowserTab
            | Command::ShowImport
            | Command::ShowWebImport
            | Command::OpenFolder
            | Command::ShowVariableReference
            | Command::ShowStructuredKeywords
            | Command::ShowRawMetadata
            | Command::SelectNextImage
            | Command::SelectPreviousImage
            | Command::RenderAll
            | Command::UploadAll
            | Command::ProcessVariablesAll
            | Command::BackupEditedFiles => LoupeScope::KeepSelection,
            _ => LoupeScope::Collapse,
        },
        _ => LoupeScope::KeepSelection,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loupe_culling_hits_the_photo_on_screen_and_selection_commands_collapse() {
        assert_eq!(loupe_scope(ShortcutAction::SetRating(3)), LoupeScope::OnScreenOnly);
        assert_eq!(loupe_scope(ShortcutAction::ToggleRejectFlag), LoupeScope::OnScreenOnly);
        assert_eq!(loupe_scope(ShortcutAction::TrashSelection), LoupeScope::Collapse);
        assert_eq!(loupe_scope(ShortcutAction::Run(Command::RenderSelected)), LoupeScope::Collapse);
        assert_eq!(loupe_scope(ShortcutAction::NavRight { extend: false }), LoupeScope::KeepSelection);
        assert_eq!(loupe_scope(ShortcutAction::Escape), LoupeScope::KeepSelection);
        assert_eq!(loupe_scope(ShortcutAction::Run(Command::RenderAll)), LoupeScope::KeepSelection);
    }
}
