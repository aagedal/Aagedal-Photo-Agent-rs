//! Settings › Keyboard Shortcuts, after SwiftUI's `KeyboardShortcutEditorView`: presets (built-in
//! and saved), `.apkeys` import and export, the keyboard map, every command with a shortcut and an
//! alternate, and the Caption workspace's advance keys.

use super::*;
use gpui::BorrowAppContext;
use crate::keyboard::caption_advance::{self, AdvanceCommand};
use crate::keyboard::profile::{self as kprofile, SLOT_COUNT, WORKSPACE_GESTURES};
use crate::keyboard::{Category, Command, KeyOs, Keymap, Preset, Profile, UserPreset};

/// A choice waiting for the user's confirmation.
#[derive(Clone)]
pub(super) enum KbPending {
    Reassign { chord: KeyChord, command: Command, slot: usize, current: Command },
    Discard(PresetAction),
    Delete,
}

#[derive(Clone)]
pub(super) enum PresetAction {
    SwitchTo(String),
    Import(UserPreset),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum KbNamePrompt {
    SaveAs,
    Rename,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum KbPane {
    #[default]
    Commands,
    CaptionAndGestures,
}

fn skipped_note(rejected: usize) -> String {
    match rejected {
        0 => String::new(),
        1 => format!(" {}", tr!("1 shortcut was skipped because they are reserved or duplicated.")),
        n => format!(" {}", tr!("%lld shortcuts were skipped because they are reserved or duplicated.", n)),
    }
}

/// SwiftUI `KeyboardShortcutPreset.localizedTitle(forName:)`: built-in presets are shown
/// translated; the saved name (and user preset names) stay as they are.
fn preset_title(name: &str) -> &str {
    if name == Preset::PhotoMechanicLike.display_name() || name == Preset::BridgeLike.display_name() {
        tr(name)
    } else {
        name
    }
}

/// Search text for a chord: its symbols plus words, so "cmd s" finds ⌘S.
fn chord_search_text(chord: &KeyChord, os: KeyOs) -> String {
    let m = chord.modifiers;
    let mut words = Vec::new();
    let names: [(bool, &str, &str); 4] = [
        (m.control(), "ctrl control", "super win"),
        (m.option(), "opt option alt", "alt"),
        (m.shift(), "shift", "shift"),
        (m.command(), "cmd command", "ctrl control"),
    ];
    for (on, mac, other) in names {
        if on {
            words.push(if os == KeyOs::Mac { mac } else { other });
        }
    }
    format!("{} {} {}", chord.display_name_for(os), words.join(" "), chord.key).to_lowercase()
}

impl SettingsWindow {
    // -----------------------------------------------------------------------
    // Keymap edits
    // -----------------------------------------------------------------------

    /// Applies `f` to the shared keymap, then refreshes the main window (and through it, this
    /// window and the menu bar).
    fn kb_update<R>(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Keymap) -> R) -> R {
        let result = cx.update_global::<Keymap, R>(|keymap, _| f(keymap));
        self.app.update(cx, |_, cx| cx.notify());
        result
    }

    /// SwiftUI `assign(_:to:slot:)`: checks reserved keys and conflicts first. Without a slot,
    /// the chord fills the command's free slot, or replaces its alternate.
    pub(super) fn kb_assign(
        &mut self,
        chord: KeyChord,
        command: Command,
        slot: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        let keymap = cx.global::<Keymap>();
        let os = keymap.os();
        let profile = keymap.profile();
        let name = chord.display_name_for(os);
        let current_chords = profile.chords_for(command);
        if current_chords.contains(&chord) {
            self.set_banner(true, tr!("%@ already runs %@.", name, tr(command.title())));
            return;
        }
        let slot = slot.unwrap_or_else(|| current_chords.len().min(SLOT_COUNT - 1));
        if kprofile::validation_error(&chord, command, os).is_none()
            && let Some(current) = profile.conflict(&chord, command, slot)
            && current != command
        {
            self.kb_pending = Some(KbPending::Reassign { chord, command, slot, current });
            return;
        }
        let error = self.kb_update(cx, |k| k.registry.set(Some(chord.clone()), command, slot));
        match error {
            Some(error) => self.set_banner(false, format!("{name}: {error}")),
            None => {
                let chords: Vec<String> = cx
                    .global::<Keymap>()
                    .profile()
                    .chords_for(command)
                    .iter()
                    .map(|c| c.display_name_for(os))
                    .collect();
                let chords = match chords.as_slice() {
                    [first, second] => tr!("%@ or %@", first, second),
                    _ => chords.join(", "),
                };
                self.set_banner(true, format!("{}: {chords}.", tr(command.title())));
                self.kb_select_chord(&chord);
            }
        }
    }

    fn kb_select_chord(&mut self, chord: &KeyChord) {
        self.kb_selected_key = Some(crate::keyboard::chord::gpui_key_from_swift(&chord.key));
        self.kb_mods = ShortcutModifiers::from_mods(chord.modifiers);
    }

    fn kb_remove(&mut self, chord: KeyChord, cx: &mut Context<Self>) {
        let keymap = cx.global::<Keymap>();
        let os = keymap.os();
        let Some((command, _)) = keymap.profile().assignment(&chord) else {
            return;
        };
        self.kb_update(cx, |k| k.registry.remove(&chord));
        self.set_banner(true, tr!("Removed %@ from %@.", chord.display_name_for(os), tr(command.title())));
    }

    fn kb_confirm_pending(&mut self, cx: &mut Context<Self>) {
        let Some(pending) = self.kb_pending.take() else {
            return;
        };
        match pending {
            KbPending::Reassign { chord, command, slot, current } => {
                let os = cx.global::<Keymap>().os();
                let error = self.kb_update(cx, |k| k.registry.reassign(&chord, command, slot));
                match error {
                    Some(error) => self.set_banner(false, error),
                    None => {
                        self.set_banner(
                            true,
                            tr!(
                                "%@ now runs %@; %@ no longer has it.",
                                chord.display_name_for(os),
                                tr(command.title()),
                                tr(current.title())
                            ),
                        );
                        self.kb_select_chord(&chord);
                    }
                }
            }
            KbPending::Discard(action) => self.kb_perform(action, cx),
            KbPending::Delete => {
                let name = cx.global::<Keymap>().registry.active_preset_name().to_string();
                self.kb_update(cx, |k| k.registry.delete_preset(&name));
                self.set_banner(true, tr!("Deleted “%@”. Your current shortcuts are unchanged.", preset_title(&name)));
            }
        }
        cx.notify();
    }

    fn kb_confirming_discard(&mut self, action: PresetAction, cx: &mut Context<Self>) {
        if cx.global::<Keymap>().registry.is_modified() {
            self.kb_pending = Some(KbPending::Discard(action));
        } else {
            self.kb_perform(action, cx);
        }
        cx.notify();
    }

    fn kb_perform(&mut self, action: PresetAction, cx: &mut Context<Self>) {
        match action {
            PresetAction::SwitchTo(name) => {
                let rejected = self.kb_update(cx, |k| k.registry.apply_preset(&name));
                self.set_banner(true, format!("{}{}", tr!("Switched to “%@”.", preset_title(&name)), skipped_note(rejected)));
            }
            PresetAction::Import(preset) => {
                let (name, rejected) = self.kb_update(cx, |k| k.registry.import_preset(&preset));
                self.set_banner(true, format!("{}{}", tr!("Imported “%@”.", name), skipped_note(rejected)));
            }
        }
    }

    fn kb_open_name_prompt(&mut self, prompt: KbNamePrompt, cx: &mut Context<Self>) {
        let registry = &cx.global::<Keymap>().registry;
        let mut proposed = if prompt == KbNamePrompt::Rename || !registry.is_builtin_preset_active() {
            registry.active_preset_name().to_string()
        } else {
            tr!("My Shortcuts").to_string()
        };
        if prompt == KbNamePrompt::SaveAs && registry.preset_names().contains(&proposed) {
            proposed = tr!("%@ Copy", proposed);
        }
        self.kb_preset_name_buf.set_value(proposed);
        self.kb_name_prompt = Some(prompt);
        self.kb_pending = None;
        self.active_input = Some(SettingsInputId::ShortcutPresetName);
        cx.notify();
    }

    pub(super) fn kb_submit_name(&mut self, cx: &mut Context<Self>) {
        let Some(prompt) = self.kb_name_prompt.take() else {
            return;
        };
        self.active_input = None;
        let name = self.kb_preset_name_buf.value.trim().to_string();
        let registry = &cx.global::<Keymap>().registry;
        let active = registry.active_preset_name().to_string();
        match prompt {
            KbNamePrompt::SaveAs => {
                if name != active && registry.preset(&name).is_some() {
                    self.set_banner(
                        false,
                        tr!("A preset named “%@” already exists. Choose it and use Save, or pick another name.", name),
                    );
                } else if let Some(error) = self.kb_update(cx, |k| k.registry.save_preset(&name)) {
                    self.set_banner(false, error);
                } else {
                    self.set_banner(true, tr!("Saved “%@”.", name));
                }
            }
            KbNamePrompt::Rename => {
                if let Some(error) = self.kb_update(cx, |k| k.registry.rename_preset(&active, &name)) {
                    self.set_banner(false, error);
                } else {
                    self.set_banner(true, tr!("Renamed “%@” to “%@”.", preset_title(&active), name));
                }
            }
        }
        cx.notify();
    }

    fn kb_choose_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr!("Import Keyboard Preset").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update_in(cx, |win, _, cx| {
                    match UserPreset::read_file(&path) {
                        Ok(preset) => win.kb_confirming_discard(PresetAction::Import(preset), cx),
                        Err(e) => win.set_banner(
                            false,
                            tr!("Could not import %@: %@", path_file_name(&path), e),
                        ),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn kb_export(&mut self, cx: &mut Context<Self>) {
        let preset = cx.global::<Keymap>().registry.current_preset();
        let dir = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let receiver = cx.prompt_for_new_path(&dir, Some(&preset.file_name()));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(path))) = receiver.await {
                let res = preset.write_file(&path);
                let _ = this.update(cx, |win, cx| {
                    match res {
                        Ok(()) => win.set_banner(true, tr!("Exported %@.", path_file_name(&path))),
                        Err(e) => win.set_banner(false, tr!("Could not export the preset: %@", e)),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Records the next key press for a command's shortcut. Returns true when it used the press.
    pub(super) fn kb_record_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let Some((command, slot)) = self.kb_recording else {
            return false;
        };
        let key = event.keystroke.key.as_str();
        if matches!(key, "shift" | "control" | "alt" | "platform" | "super" | "meta" | "capslock" | "fn") {
            return true;
        }
        if event.is_held {
            return true;
        }
        self.kb_recording = None;
        // Escape cancels; it is reserved for every command anyway.
        if key != "escape" {
            self.kb_assign(KeyChord::from_keystroke(&event.keystroke), command, Some(slot), cx);
        } else {
            self.banner_message = None;
        }
        cx.notify();
        true
    }

    // -----------------------------------------------------------------------
    // Rendering
    // -----------------------------------------------------------------------

    fn kb_button(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        enabled: bool,
    ) -> gpui::Stateful<gpui::Div> {
        let label: SharedString = label.into();
        div()
            .id(ElementId::Name(id.into()))
            .px_2()
            .py_1()
            .rounded_sm()
            .bg(rgb(BG_CARD))
            .border_1()
            .border_color(rgb(BORDER_HAIRLINE))
            .text_xs()
            .text_color(if enabled { rgb(TEXT_PRIMARY) } else { rgb(TEXT_MUTED) })
            .when(enabled, |b| b.cursor_pointer().hover(|s| s.bg(rgb(BG_CARD_HOVER))))
            .child(label)
    }

    fn render_preset_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let registry = &cx.global::<Keymap>().registry;
        let active = registry.active_preset_name().to_string();
        let modified = registry.is_modified();
        let builtin_active = registry.is_builtin_preset_active();
        let user_names: Vec<String> = registry.user_presets().iter().map(|p| p.name.clone()).collect();
        let photo_agent = Preset::PhotoAgent.display_name();
        let can_reset = !(active == photo_agent && !modified);

        let chip = |name: String, is_active: bool, cx: &mut Context<Self>| {
            let target = name.clone();
            div()
                .id(ElementId::Name(SharedString::from(format!("kb-preset-{name}"))))
                .px_2p5()
                .py_1()
                .rounded_md()
                .bg(if is_active { rgb(ACCENT_BLUE_DIM) } else { rgb(BG_CARD) })
                .border_1()
                .border_color(if is_active { rgb(ACCENT_BLUE) } else { rgb(BORDER_HAIRLINE) })
                .text_xs()
                .text_color(rgb(TEXT_PRIMARY))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    if cx.global::<Keymap>().registry.active_preset_name() != target {
                        this.kb_confirming_discard(PresetAction::SwitchTo(target.clone()), cx);
                    }
                }))
                .child(preset_title(&name).to_string())
        };

        let mut chips: Vec<gpui::AnyElement> = Vec::new();
        for preset in [Preset::PhotoAgent, Preset::PhotoMechanicLike, Preset::BridgeLike] {
            let name = preset.display_name().to_string();
            let is_active = name == active;
            chips.push(chip(name, is_active, cx).into_any_element());
        }
        if !user_names.is_empty() {
            chips.push(div().w(px(1.0)).h(px(18.0)).bg(rgb(BORDER_HAIRLINE)).into_any_element());
        }
        for name in user_names {
            let is_active = name == active;
            chips.push(chip(name, is_active, cx).into_any_element());
        }

        div()
            .flex()
            .flex_col()
            .gap_2()
            .py_1()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child(tr!("Preset")))
                    .children(chips)
                    .when(modified, |row| {
                        row.child(
                            div()
                                .id("kb-modified")
                                .px(px(7.0))
                                .py(px(2.0))
                                .rounded_full()
                                .bg(rgb(0x4a3412))
                                .text_size(px(10.5))
                                .text_color(rgb(0xfbbf24))
                                .child(tr!("Modified")),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1p5()
                    .child(
                        Self::kb_button("kb-save", tr!("Save"), !builtin_active && modified)
                            .when(!builtin_active && modified, |b| {
                                b.on_click(cx.listener(|this, _, _, cx| {
                                    let name = cx.global::<Keymap>().registry.active_preset_name().to_string();
                                    match this.kb_update(cx, |k| k.registry.save_preset(&name)) {
                                        Some(error) => this.set_banner(false, error),
                                        None => this.set_banner(true, format!("Saved “{name}”.")),
                                    }
                                    cx.notify();
                                }))
                            }),
                    )
                    .child(Self::kb_button("kb-save-as", tr!("Save As…"), true).on_click(cx.listener(
                        |this, _, _, cx| this.kb_open_name_prompt(KbNamePrompt::SaveAs, cx),
                    )))
                    .child(Self::kb_button("kb-rename", tr!("Rename…"), !builtin_active).when(
                        !builtin_active,
                        |b| {
                            b.on_click(cx.listener(|this, _, _, cx| {
                                this.kb_open_name_prompt(KbNamePrompt::Rename, cx)
                            }))
                        },
                    ))
                    .child(Self::kb_button("kb-delete", tr!("Delete…"), !builtin_active).when(
                        !builtin_active,
                        |b| {
                            b.on_click(cx.listener(|this, _, _, cx| {
                                this.kb_name_prompt = None;
                                this.kb_pending = Some(KbPending::Delete);
                                cx.notify();
                            }))
                        },
                    ))
                    .child(Self::kb_button("kb-revert", tr!("Revert to Saved Preset"), modified).when(
                        modified,
                        |b| {
                            b.on_click(cx.listener(|this, _, _, cx| {
                                let name = cx.global::<Keymap>().registry.active_preset_name().to_string();
                                this.kb_confirming_discard(PresetAction::SwitchTo(name), cx);
                            }))
                        },
                    ))
                    .child(
                        Self::kb_button("kb-reset", tr!("Reset to Photo Agent Defaults"), can_reset).when(
                            can_reset,
                            |b| {
                                b.on_click(cx.listener(|this, _, _, cx| {
                                    this.kb_confirming_discard(
                                        PresetAction::SwitchTo(Preset::PhotoAgent.display_name().to_string()),
                                        cx,
                                    );
                                }))
                            },
                        ),
                    )
                    .child(div().w(px(1.0)).h(px(18.0)).bg(rgb(BORDER_HAIRLINE)))
                    .child(
                        Self::kb_button("kb-import", tr!("Import…"), true)
                            .on_click(cx.listener(|this, _, window, cx| this.kb_choose_import(window, cx))),
                    )
                    .child(
                        Self::kb_button("kb-export", tr!("Export…"), true)
                            .on_click(cx.listener(|this, _, _, cx| this.kb_export(cx))),
                    ),
            )
    }

    /// Confirmation and name prompts, shown above the command list.
    fn render_kb_prompts(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let keymap = cx.global::<Keymap>();
        let os = keymap.os();
        let active = keymap.registry.active_preset_name().to_string();
        let frame = || {
            div()
                .p_2()
                .rounded_md()
                .bg(rgb(0x1f2433))
                .border_1()
                .border_color(rgb(ACCENT_BLUE))
                .flex()
                .flex_col()
                .gap_1p5()
        };
        if let Some(prompt) = self.kb_name_prompt {
            let (title, message, action) = match prompt {
                KbNamePrompt::SaveAs => (
                    tr!("Save Preset As"),
                    tr!("Save the current shortcuts as a new preset."),
                    tr!("Save"),
                ),
                KbNamePrompt::Rename => (
                    tr!("Rename Preset"),
                    tr!("Enter a new name for this preset."),
                    tr!("Rename"),
                ),
            };
            return Some(
                frame()
                    .child(div().text_xs().font_weight(gpui::FontWeight::SEMIBOLD).child(title))
                    .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child(message))
                    .child(self.render_input(
                        SettingsInputId::ShortcutPresetName,
                        &self.kb_preset_name_buf,
                        tr!("Preset name"),
                        false,
                        cx,
                    ))
                    .child(
                        div()
                            .flex()
                            .gap_1p5()
                            .child(
                                Self::kb_button("kb-name-ok", action, true)
                                    .on_click(cx.listener(|this, _, _, cx| this.kb_submit_name(cx))),
                            )
                            .child(Self::kb_button("kb-name-cancel", tr!("Cancel"), true).on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.kb_name_prompt = None;
                                    this.active_input = None;
                                    cx.notify();
                                },
                            ))),
                    )
                    .into_any_element(),
            );
        }
        let pending = self.kb_pending.clone()?;
        let (title, message, confirm): (String, String, String) = match &pending {
            KbPending::Reassign { chord, command, current, .. } => (
                tr!("%@ is assigned to %@.", chord.display_name_for(os), tr(current.title())),
                tr!("Reassigning removes the shortcut from %@.", tr(current.title())),
                tr!("Reassign to %@", tr(command.title())),
            ),
            KbPending::Discard(_) => (
                tr!("Discard the changes to “%@”?", preset_title(&active)),
                tr!("Your current shortcuts have not been saved to a preset. Use Save As to keep them.").to_string(),
                tr!("Discard Changes").to_string(),
            ),
            KbPending::Delete => (
                tr!("Delete the preset “%@”?", preset_title(&active)),
                tr!("The current shortcuts stay as they are. Exported copies of the preset are not affected.").to_string(),
                tr!("Delete Preset").to_string(),
            ),
        };
        Some(
            frame()
                .child(div().text_xs().font_weight(gpui::FontWeight::SEMIBOLD).child(title))
                .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child(message))
                .child(
                    div()
                        .flex()
                        .gap_1p5()
                        .child(
                            Self::kb_button("kb-pending-ok", confirm, true)
                                .on_click(cx.listener(|this, _, _, cx| this.kb_confirm_pending(cx))),
                        )
                        .child(Self::kb_button("kb-pending-cancel", tr!("Cancel"), true).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.kb_pending = None;
                                cx.notify();
                            },
                        ))),
                )
                .into_any_element(),
        )
    }

    fn render_shortcut_field(
        &self,
        command: Command,
        slot: usize,
        profile: &Profile,
        os: KeyOs,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let chord = profile.chord_in_slot(command, slot);
        let recording = self.kb_recording == Some((command, slot));
        // The alternate waits for the first, since a command's shortcuts stay in order.
        let available = slot < profile.chords_for(command).len() + 1;
        let label = if recording {
            tr!("Type shortcut…").to_string()
        } else {
            chord.as_ref().map(|c| c.display_name_for(os)).unwrap_or_else(|| "—".to_string())
        };
        let remove_chord = chord.clone();
        div()
            .flex()
            .items_center()
            .gap(px(2.0))
            .child(
                div()
                    .id(ElementId::Name(SharedString::from(format!("kb-field-{}-{slot}", command.id()))))
                    .w(px(120.0))
                    .px_1p5()
                    .py(px(2.0))
                    .rounded_sm()
                    .flex()
                    .justify_center()
                    .text_size(px(11.0))
                    .bg(if recording { rgb(ACCENT_BLUE_DIM) } else { rgb(BG_CARD) })
                    .border_1()
                    .border_color(if recording { rgb(ACCENT_BLUE) } else { rgb(BORDER_HAIRLINE) })
                    .text_color(if recording {
                        rgb(0x93c5fd)
                    } else if chord.is_none() || !available {
                        rgb(TEXT_MUTED)
                    } else {
                        rgb(TEXT_PRIMARY)
                    })
                    .when(available, |f| {
                        f.cursor_pointer().on_click(cx.listener(move |this, _, window, cx| {
                            this.active_input = None;
                            this.kb_pending = None;
                            this.focus_handle.focus(window, cx);
                            if this.kb_recording == Some((command, slot)) {
                                this.kb_recording = None;
                                this.banner_message = None;
                            } else {
                                this.kb_recording = Some((command, slot));
                                this.set_banner(
                                    true,
                                    tr!(
                                        "Press the new shortcut for %@. Click the field again or press Escape to cancel.",
                                        tr(command.title())
                                    ),
                                );
                            }
                            cx.notify();
                        }))
                    })
                    .child(label),
            )
            .child(
                div()
                    .id(ElementId::Name(SharedString::from(format!("kb-clear-{}-{slot}", command.id()))))
                    .w(px(14.0))
                    .text_size(px(11.0))
                    .text_color(rgb(TEXT_MUTED))
                    .when_some(remove_chord.filter(|_| !recording), |x, chord| {
                        x.cursor_pointer()
                            .hover(|s| s.text_color(rgb(TEXT_PRIMARY)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.kb_remove(chord.clone(), cx);
                                cx.notify();
                            }))
                            .child("×")
                    }),
            )
    }

    fn render_command_list(&self, profile: &Profile, os: KeyOs, cx: &mut Context<Self>) -> impl IntoElement {
        let q = self.shortcut_search_buf.value.trim().to_lowercase();
        let category = self.kb_category;
        let commands: Vec<Command> = Command::ALL
            .iter()
            .copied()
            .filter(|c| category.is_none_or(|cat| c.category() == cat))
            .filter(|c| {
                q.is_empty()
                    || c.title().to_lowercase().contains(&q)
                    || tr(c.title()).to_lowercase().contains(&q)
                    || c.category().title().to_lowercase().contains(&q)
                    || tr(c.category().title()).to_lowercase().contains(&q)
                    || profile.chords_for(*c).iter().any(|k| chord_search_text(k, os).contains(&q))
            })
            .collect();

        let cat_chip = |id: String, label: &'static str, value: Option<Category>, active: bool, cx: &mut Context<Self>| {
            div()
                .id(ElementId::Name(id.into()))
                .px_1p5()
                .py(px(2.0))
                .rounded_sm()
                .text_size(px(10.5))
                .cursor_pointer()
                .bg(if active { rgb(ACCENT_BLUE_DIM) } else { rgb(BG_CARD) })
                .border_1()
                .border_color(if active { rgb(ACCENT_BLUE) } else { rgb(BORDER_HAIRLINE) })
                .text_color(rgb(TEXT_PRIMARY))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.kb_category = value;
                    cx.notify();
                }))
                .child(label)
        };

        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(self.render_input(
                SettingsInputId::ShortcutSearch,
                &self.shortcut_search_buf,
                tr!("Search commands or shortcuts, such as “render” or “cmd s”"),
                false,
                cx,
            ))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .child(cat_chip("kb-cat-all".into(), tr!("All Categories"), None, category.is_none(), cx))
                    .children(Category::ALL.into_iter().map(|cat| {
                        cat_chip(format!("kb-cat-{cat:?}"), tr(cat.title()), Some(cat), category == Some(cat), cx)
                    })),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .pb_1()
                    .border_b_1()
                    .border_color(rgb(BORDER_HAIRLINE))
                    .text_size(px(10.5))
                    .text_color(rgb(TEXT_MUTED))
                    .child(div().flex_1().child(tr!("Command")))
                    .child(div().w(px(136.0)).child(tr!("Shortcut")))
                    .child(div().w(px(136.0)).child(tr!("Alternate"))),
            )
            .when(commands.is_empty(), |col| {
                col.child(div().py_2().text_xs().text_color(rgb(TEXT_MUTED)).child(tr!("No matching commands")))
            })
            .children(commands.into_iter().map(|command| {
                let color = crate::shortcuts::category_for(command).border_hex();
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .py(px(3.0))
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(div().size(px(7.0)).rounded_full().bg(rgb(color)))
                            .child(div().text_xs().text_color(rgb(TEXT_PRIMARY)).child(tr(command.title()))),
                    )
                    .child(self.render_shortcut_field(command, 0, profile, os, cx))
                    .child(self.render_shortcut_field(command, 1, profile, os, cx))
            }))
    }

    fn render_caption_and_gestures(&self, os: KeyOs, cx: &mut Context<Self>) -> impl IntoElement {
        let keymap = cx.global::<Keymap>();
        let caption = keymap.caption.clone();
        let profile = keymap.profile().clone();
        let choices = caption_advance::editable_choices(os);
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(div().text_xs().font_weight(gpui::FontWeight::SEMIBOLD).child(tr!("Caption Workspace")))
            .children(AdvanceCommand::ALL.into_iter().map(|command| {
                let current = caption.chord(command).cloned();
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .child(div().w(px(120.0)).text_xs().text_color(rgb(TEXT_PRIMARY)).child(tr(command.display_name())))
                    .children(choices.iter().cloned().map(Some).chain([None]).map(|choice| {
                        let active = choice == current;
                        let label = choice
                            .as_ref()
                            .map(|c| c.display_name_for(os))
                            .unwrap_or_else(|| tr!("Unassigned").to_string());
                        let id = format!(
                            "kb-caption-{}-{}",
                            command.raw_value(),
                            choice.as_ref().map(|c| c.to_string()).unwrap_or_default()
                        );
                        div()
                            .id(ElementId::Name(id.into()))
                            .px_1p5()
                            .py(px(2.0))
                            .rounded_sm()
                            .text_size(px(10.5))
                            .cursor_pointer()
                            .bg(if active { rgb(ACCENT_BLUE_DIM) } else { rgb(BG_CARD) })
                            .border_1()
                            .border_color(if active { rgb(ACCENT_BLUE) } else { rgb(BORDER_HAIRLINE) })
                            .text_color(rgb(TEXT_PRIMARY))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let choice = choice.clone();
                                this.kb_update(cx, |k| {
                                    let defaults = crate::swift_defaults::shared();
                                    match choice {
                                        Some(chord) => k.caption.assign(chord, command, defaults),
                                        None => k.caption.unassign(command, defaults),
                                    }
                                });
                                cx.notify();
                            }))
                            .child(label)
                    }))
            }))
            .child(div().text_size(px(10.5)).text_color(rgb(TEXT_MUTED)).child(
                tr!("Assigning a chord already used here moves it to the selected command, so Save & Next and Write & Next cannot be ambiguous."),
            ))
            .child(Self::hairline())
            .child(div().text_xs().font_weight(gpui::FontWeight::SEMIBOLD).child(tr!("Workspace Gestures")))
            .child(div().text_size(px(10.5)).text_color(rgb(TEXT_MUTED)).child(
                tr!("These keys are fixed and shown as reserved on the keyboard above. Bare culling keys stay inactive while you type; dialogs keep their own controls."),
            ))
            .children(WORKSPACE_GESTURES.iter().map(|(key, title, detail)| {
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .w(px(28.0))
                            .px_1()
                            .rounded_sm()
                            .bg(rgb(BG_CARD))
                            .border_1()
                            .border_color(rgb(BORDER_HAIRLINE))
                            .flex()
                            .justify_center()
                            .text_size(px(11.0))
                            .child(key.to_uppercase()),
                    )
                    .child(div().w(px(110.0)).text_xs().text_color(rgb(TEXT_PRIMARY)).child(tr(title)))
                    .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child(tr(detail)))
            }))
            .children(kprofile::modifier_gestures(&profile, os).into_iter().map(|(keys, title, detail)| {
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .min_w(px(28.0))
                            .px_1()
                            .rounded_sm()
                            .bg(rgb(BG_CARD))
                            .border_1()
                            .border_color(rgb(BORDER_HAIRLINE))
                            .flex()
                            .justify_center()
                            .text_size(px(11.0))
                            .child(keys),
                    )
                    .child(div().w(px(110.0)).text_xs().text_color(rgb(TEXT_PRIMARY)).child(tr(title)))
                    .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child(tr(detail)))
            }))
    }

    pub(super) fn render_shortcuts_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (profile, os) = {
            let keymap = cx.global::<Keymap>();
            (keymap.profile().clone(), keymap.os())
        };

        let kb_rows = keyboard_rows(self.kb_layout);
        let kb_ctx = self.kb_context;
        let kb_mods = self.kb_mods;
        let sel_key_bindings: Vec<(String, &'static str, ShortcutCategory)> = self
            .kb_selected_key
            .as_deref()
            .map(|k| crate::shortcuts::all_bindings_for_key(k, kb_ctx, &profile))
            .unwrap_or_default();
        let mac = os == KeyOs::Mac;
        let mod_labels = if mac {
            [tr!("⌘ Command"), tr!("⇧ Shift"), tr!("⌥ Option"), tr!("⌃ Control")]
        } else {
            ["Ctrl", "Shift", "Alt", "Super"]
        };

        let mod_pill = |id: &'static str,
                        label: &'static str,
                        active: bool,
                        on_toggle: Box<dyn Fn(&mut SettingsWindow) + 'static>,
                        cx: &mut Context<Self>| {
            div()
                .id(id)
                .px_2()
                .py(px(2.0))
                .rounded_sm()
                .text_size(px(10.5))
                .cursor_pointer()
                .bg(if active { rgb(ACCENT_BLUE_DIM) } else { rgb(BG_CARD) })
                .border_1()
                .border_color(if active { rgb(ACCENT_BLUE) } else { rgb(BORDER_HAIRLINE) })
                .text_color(if active { rgb(0x93c5fd) } else { rgb(TEXT_SECONDARY) })
                .on_click(cx.listener(move |this, _, _, cx| {
                    on_toggle(this);
                    cx.notify();
                }))
                .child(label)
        };

        let pane = self.kb_pane;
        let pane_tab = |id: &'static str, label: &'static str, value: KbPane, cx: &mut Context<Self>| {
            let active = pane == value;
            div()
                .id(id)
                .px_2p5()
                .py_1()
                .rounded_md()
                .text_xs()
                .cursor_pointer()
                .bg(if active { rgb(ACCENT_BLUE_DIM) } else { rgb(BG_CARD) })
                .border_1()
                .border_color(if active { rgb(ACCENT_BLUE) } else { rgb(BORDER_HAIRLINE) })
                .text_color(rgb(TEXT_PRIMARY))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.kb_pane = value;
                    this.kb_recording = None;
                    cx.notify();
                }))
                .child(label)
        };

        div()
            .flex()
            .flex_col()
            .gap_3p5()
            .child(self.render_group_card(tr!("Preset")).child(Self::card_body().child(self.render_preset_bar(cx))))
            .children(self.render_kb_prompts(cx))
            .child(
                self.render_group_card(tr!("Keyboard"))
                    .child(
                        Self::card_body()
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .py_1()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .children(KeyboardLayoutKind::ALL.into_iter().map(|lay| {
                                                let active = self.kb_layout == lay;
                                                div()
                                                    .id(ElementId::Name(SharedString::from(format!("kb-lay-{lay:?}"))))
                                                    .px_2()
                                                    .py(px(2.0))
                                                    .rounded_sm()
                                                    .text_size(px(10.5))
                                                    .cursor_pointer()
                                                    .bg(if active { rgb(ACCENT_BLUE_DIM) } else { rgb(BG_CARD) })
                                                    .border_1()
                                                    .border_color(if active {
                                                        rgb(ACCENT_BLUE)
                                                    } else {
                                                        rgb(BORDER_HAIRLINE)
                                                    })
                                                    .text_color(rgb(TEXT_PRIMARY))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.kb_layout = lay;
                                                        cx.notify();
                                                    }))
                                                    .child(tr(lay.label()))
                                            })),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .children(
                                                [
                                                    (tr!("Organize"), ShortcutContext::Browser),
                                                    (tr!("Full Screen"), ShortcutContext::Loupe),
                                                    (tr!("Develop"), ShortcutContext::Edit),
                                                    (tr!("Comparison"), ShortcutContext::Compare),
                                                    (tr!("Caption"), ShortcutContext::Caption),
                                                    (tr!("Planning"), ShortcutContext::Planning),
                                                ]
                                                .into_iter()
                                                .map(|(lbl, ctx_kind)| {
                                                    let active = self.kb_context == ctx_kind;
                                                    div()
                                                        .id(ElementId::Name(SharedString::from(format!("kb-ctx-{lbl}"))))
                                                        .px_1p5()
                                                        .py(px(2.0))
                                                        .rounded_sm()
                                                        .text_size(px(10.0))
                                                        .cursor_pointer()
                                                        .bg(if active { rgb(0x28364e) } else { rgb(BG_CARD) })
                                                        .border_1()
                                                        .border_color(if active {
                                                            rgb(ACCENT_BLUE)
                                                        } else {
                                                            rgb(BORDER_HAIRLINE)
                                                        })
                                                        .text_color(if active {
                                                            rgb(0xbfdbfe)
                                                        } else {
                                                            rgb(TEXT_SECONDARY)
                                                        })
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.kb_context = ctx_kind;
                                                            cx.notify();
                                                        }))
                                                        .child(lbl)
                                                }),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .child(mod_pill(
                                                "kb-mod-base",
                                                tr!("Base"),
                                                !kb_mods.primary && !kb_mods.shift && !kb_mods.alt && !kb_mods.control,
                                                Box::new(|w| w.kb_mods = ShortcutModifiers::default()),
                                                cx,
                                            ))
                                            .child(mod_pill(
                                                "kb-mod-pri",
                                                mod_labels[0],
                                                kb_mods.primary,
                                                Box::new(|w| w.kb_mods.primary = !w.kb_mods.primary),
                                                cx,
                                            ))
                                            .child(mod_pill(
                                                "kb-mod-shift",
                                                mod_labels[1],
                                                kb_mods.shift,
                                                Box::new(|w| w.kb_mods.shift = !w.kb_mods.shift),
                                                cx,
                                            ))
                                            .child(mod_pill(
                                                "kb-mod-alt",
                                                mod_labels[2],
                                                kb_mods.alt,
                                                Box::new(|w| w.kb_mods.alt = !w.kb_mods.alt),
                                                cx,
                                            ))
                                            .child(mod_pill(
                                                "kb-mod-ctrl",
                                                mod_labels[3],
                                                kb_mods.control,
                                                Box::new(|w| w.kb_mods.control = !w.kb_mods.control),
                                                cx,
                                            )),
                                    ),
                            )
                            // Color legend
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_3()
                                    .pb_1()
                                    .children(ShortcutCategory::ALL.into_iter().map(|cat| {
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .child(div().size(px(8.0)).rounded_sm().bg(rgb(cat.border_hex())))
                                            .child(div().text_size(px(10.0)).text_color(rgb(TEXT_MUTED)).child(tr(cat.label())))
                                    })),
                            )
                            // Keyboard
                            .child(
                                div()
                                    .p_2()
                                    .rounded_lg()
                                    .bg(rgb(0x141417))
                                    .border_1()
                                    .border_color(rgb(0x2a2a32))
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.0))
                                    .children(kb_rows.into_iter().enumerate().map(|(ri, row)| {
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!("kb-row-{ri}"))))
                                            .w_full()
                                            .flex()
                                            .items_center()
                                            .gap(px(3.5))
                                            .children(row.into_iter().map(|kc| {
                                                let bound = crate::shortcuts::describe_key(kc.code, kb_mods, kb_ctx, &profile);
                                                let reserved = bound.is_none()
                                                    && kprofile::reserved_title(
                                                        &KeyChord::new(
                                                            &crate::keyboard::chord::swift_key_from_gpui(kc.code),
                                                            kb_mods.to_key_mods(),
                                                        ),
                                                        os,
                                                    )
                                                    .is_some();
                                                let is_sel = self
                                                    .kb_selected_key
                                                    .as_deref()
                                                    .is_some_and(|s| s.eq_ignore_ascii_case(kc.code));
                                                let (bg_hex, border_hex, hint_txt) = match bound {
                                                    Some((short_lbl, _desc, cat)) => (cat.fill_hex(), cat.border_hex(), Some(short_lbl)),
                                                    None if reserved => (0x2a2a2e, 0x45454d, Some("·")),
                                                    None => (0x222227, 0x303038, None),
                                                };
                                                let code_owned = kc.code.to_string();
                                                let key_w = (kc.width_u * 40.0).round();
                                                div()
                                                    .id(ElementId::Name(SharedString::from(format!("kb-cap-{ri}-{}", kc.code))))
                                                    .w(px(key_w))
                                                    .h(px(38.0))
                                                    .flex_grow(kc.width_u)
                                                    .px_1()
                                                    .py(px(2.0))
                                                    .rounded_md()
                                                    .bg(rgb(bg_hex))
                                                    .border_1()
                                                    .border_color(if is_sel { rgb(0xffffff) } else { rgb(border_hex) })
                                                    .hover(|s| s.border_color(rgb(0xffffff)))
                                                    .cursor_pointer()
                                                    .flex()
                                                    .flex_col()
                                                    .justify_between()
                                                    .overflow_hidden()
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.kb_selected_key = Some(code_owned.clone());
                                                        cx.notify();
                                                    }))
                                                    .child(
                                                        div()
                                                            .text_size(px(10.0))
                                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                                            .text_color(if bound.is_some() {
                                                                rgb(0xffffff)
                                                            } else {
                                                                rgb(TEXT_MUTED)
                                                            })
                                                            .whitespace_nowrap()
                                                            .child(kc.label),
                                                    )
                                                    .when_some(hint_txt, |cap, hint| {
                                                        cap.child(
                                                            div()
                                                                .text_size(px(8.5))
                                                                .text_color(rgb(0xe4e4e7))
                                                                .whitespace_nowrap()
                                                                .overflow_hidden()
                                                                .child(hint),
                                                        )
                                                    })
                                            }))
                                    })),
                            )
                            // Selected key details
                            .when_some(self.kb_selected_key.clone(), |body, sel_k| {
                                body.child(
                                    div()
                                        .mt_1()
                                        .p_2()
                                        .rounded_md()
                                        .bg(rgb(0x1b1b20))
                                        .border_1()
                                        .border_color(rgb(BORDER_HAIRLINE))
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_size(px(10.5))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .child(tr!("%@ Key", sel_k.to_uppercase())),
                                        )
                                        .when(sel_key_bindings.is_empty(), |box_el| {
                                            box_el.child(
                                                div()
                                                    .text_size(px(10.5))
                                                    .text_color(rgb(TEXT_MUTED))
                                                    .child(tr!("No shortcuts on this key here.")),
                                            )
                                        })
                                        .when(!sel_key_bindings.is_empty(), |box_el| {
                                            box_el.child(div().flex().flex_wrap().gap_1p5().children(
                                                sel_key_bindings.into_iter().map(|(chord_lbl, desc, cat)| {
                                                    div()
                                                        .px_2()
                                                        .py(px(2.0))
                                                        .rounded_sm()
                                                        .bg(rgb(cat.fill_hex()))
                                                        .border_1()
                                                        .border_color(rgb(cat.border_hex()))
                                                        .flex()
                                                        .items_center()
                                                        .gap_1p5()
                                                        .text_size(px(10.5))
                                                        .child(
                                                            div()
                                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                                .text_color(rgb(0xffffff))
                                                                .child(chord_lbl),
                                                        )
                                                        .child(div().text_color(rgb(0xe4e4e7)).child(tr(desc)))
                                                }),
                                            ))
                                        }),
                                )
                            }),
                    ),
            )
            .child(
                self.render_group_card(tr!("Shortcuts")).child(
                    Self::card_body()
                        .child(
                            div()
                                .flex()
                                .gap_1p5()
                                .py_1()
                                .child(pane_tab("kb-pane-commands", tr!("Commands"), KbPane::Commands, cx))
                                .child(pane_tab(
                                    "kb-pane-caption",
                                    tr!("Caption & Gestures"),
                                    KbPane::CaptionAndGestures,
                                    cx,
                                )),
                        )
                        .child(match pane {
                            KbPane::Commands => self.render_command_list(&profile, os, cx).into_any_element(),
                            KbPane::CaptionAndGestures => self.render_caption_and_gestures(os, cx).into_any_element(),
                        })
                        .child(
                            div().pt_2().text_size(px(10.5)).text_color(rgb(TEXT_MUTED)).child(
                                tr!("Click a shortcut field and press keys to record. Each command can have two shortcuts; menus show the first."),
                            ),
                        ),
                ),
            )
    }
}

#[cfg(test)]
mod l10n_tests {
    use super::*;
    use crate::shortcuts::{KeyboardLayoutKind, ShortcutContext, describe_key, keyboard_rows};

    /// Command, category, gesture and key-inspector labels are shown through `tr()`.
    #[test]
    fn shortcut_labels_are_translated() {
        let mut keys: Vec<&str> = Command::ALL.iter().map(|c| c.title()).collect();
        keys.extend(Category::ALL.iter().map(|c| c.title()));
        keys.extend(AdvanceCommand::ALL.iter().map(|c| c.display_name()));
        keys.extend(ShortcutCategory::ALL.iter().map(|c| c.label()));
        keys.extend(KeyboardLayoutKind::ALL.iter().map(|l| l.label()));
        keys.extend([Preset::PhotoMechanicLike.display_name(), Preset::BridgeLike.display_name()]);
        keys.extend(WORKSPACE_GESTURES.iter().flat_map(|(_, title, detail)| [*title, *detail]));
        for os in [KeyOs::Mac, KeyOs::Other] {
            let profile = Preset::PhotoAgent.profile(os);
            keys.extend(kprofile::modifier_gestures(&profile, os).into_iter().flat_map(|(_, t, d)| [t, d]));
        }
        let profile = Preset::PhotoAgent.profile(KeyOs::current());
        let contexts = [
            ShortcutContext::Planning,
            ShortcutContext::Browser,
            ShortcutContext::Loupe,
            ShortcutContext::Compare,
            ShortcutContext::Caption,
            ShortcutContext::Deliver,
            ShortcutContext::Analysis,
            ShortcutContext::Faces,
            ShortcutContext::Edit,
        ];
        let mut descriptions = std::collections::BTreeSet::new();
        for layout in KeyboardLayoutKind::ALL {
            for cap in keyboard_rows(layout).into_iter().flatten() {
                for ctx in contexts {
                    for primary in [false, true] {
                        for shift in [false, true] {
                            for alt in [false, true] {
                                for control in [false, true] {
                                    let mods = ShortcutModifiers { primary, shift, alt, control };
                                    if let Some((_, desc, _)) = describe_key(cap.code, mods, ctx, &profile) {
                                        descriptions.insert(desc);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        keys.extend(descriptions);
        let missing = super::super::untranslated_keys(keys);
        assert!(missing.is_empty(), "untranslated: {missing:#?}");
    }
}
