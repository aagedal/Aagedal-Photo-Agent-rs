//! SwiftUI's Deadline Profiles sheet (DeadlineProfileManagementView), opened by "Manage
//! Profiles…" in the Deliver pane's deadline section. Lists the shared library, selects a
//! profile (written back as `selectedProfileID`), edits the voice memo policy, and creates,
//! duplicates, renames, deletes, imports and exports profiles.

use super::*;
use crate::deadline_profile_store::{
    DeadlineProfileStore, ProfileLibrary, VoiceMemoDeliveryPolicy, suggested_export_filename,
};

#[derive(Default)]
pub(crate) struct DeadlineProfilesSheet {
    pub(crate) open: bool,
    library: ProfileLibrary,
    error: Option<String>,
    confirm_delete: bool,
}

impl PhotoApp {
    pub(super) fn open_deadline_profiles_sheet(&mut self, cx: &mut Context<Self>) {
        self.deadline_profiles_sheet.open = true;
        self.deadline_profiles_sheet.confirm_delete = false;
        self.reload_deadline_profiles(None);
        cx.notify();
    }

    fn close_deadline_profiles_sheet(&mut self, cx: &mut Context<Self>) {
        self.deadline_profiles_sheet.open = false;
        cx.notify();
    }

    /// Re-reads the shared library into the sheet and the Deliver pane's profile list.
    fn reload_deadline_profiles(&mut self, error: Option<String>) {
        let sheet = &mut self.deadline_profiles_sheet;
        match DeadlineProfileStore::shared().snapshot() {
            Ok(library) => {
                sheet.library = library;
                sheet.error = error;
            }
            Err(err) => sheet.error = Some(err.to_string()),
        }
        // A changed profile or selection makes the live preflight stale; the Deliver pane's
        // watcher re-runs it, which clears any warning acceptance.
        let (profiles, selected) = crate::deadline::load_deadline_profiles();
        self.deadline_profiles = profiles;
        self.active_deadline_profile_idx = selected;
    }

    /// Runs one repository change, then reloads (showing its error, as SwiftUI's alert does).
    fn deadline_profiles_mutate(
        &mut self,
        change: impl FnOnce(&DeadlineProfileStore) -> anyhow::Result<()>,
        cx: &mut Context<Self>,
    ) {
        let error = change(&DeadlineProfileStore::shared())
            .err()
            .map(|e| e.to_string());
        self.reload_deadline_profiles(error);
        cx.notify();
    }

    /// `selectedProfileID` write-back, also used by the Deliver pane's profile pill.
    pub(super) fn select_deadline_profile(&mut self, id: &str, cx: &mut Context<Self>) {
        let id = id.to_string();
        self.deadline_profiles_mutate(|store| store.select(&id), cx);
        if self.deadline_profiles_sheet.error.is_some() && !self.deadline_profiles_sheet.open {
            self.status_message = self
                .deadline_profiles_sheet
                .error
                .clone()
                .unwrap_or_default();
        }
    }

    fn selected_deadline_profile_id(&self) -> Option<String> {
        self.deadline_profiles_sheet
            .library
            .selected()
            .map(|p| p.id().to_string())
    }

    fn deadline_profile_prompt(&mut self, kind: &'static str, cx: &mut Context<Self>) {
        let selected = self.deadline_profiles_sheet.library.selected().cloned();
        let (title, initial, confirm) = match kind {
            "create" => (tr!("Create Deadline Profile"), String::new(), tr!("Save")),
            "duplicate" => (
                tr!("Duplicate Deadline Profile"),
                selected
                    .as_ref()
                    .map(|p| tr!("%@ Copy", p.name()))
                    .unwrap_or_default(),
                tr!("Save"),
            ),
            _ => (
                tr!("Rename Deadline Profile"),
                selected
                    .as_ref()
                    .map(|p| p.name().to_string())
                    .unwrap_or_default(),
                tr!("Rename"),
            ),
        };
        let id = selected.map(|p| p.id().to_string()).unwrap_or_default();
        self.open_name_prompt(
            title,
            "",
            &initial,
            confirm,
            move |app, name, _, cx| {
                let id = id.clone();
                app.deadline_profiles_mutate(
                    |store| match kind {
                        "create" => store.create(&name).map(|_| ()),
                        "duplicate" => store.duplicate(&id, Some(&name)).map(|_| ()),
                        _ => store.rename(&id, &name).map(|_| ()),
                    },
                    cx,
                );
            },
            cx,
        );
    }

    fn import_deadline_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr!("Choose a versioned deadline-profile JSON file.").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update(cx, |app, cx| {
                    app.deadline_profiles_mutate(
                        |store| store.import_profile(&path).map(|_| ()),
                        cx,
                    );
                });
            }
        })
        .detach();
    }

    fn export_deadline_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(profile) = self.deadline_profiles_sheet.library.selected().cloned() else {
            return;
        };
        let dir = dirs::document_dir().unwrap_or_else(|| PathBuf::from("."));
        let receiver =
            cx.prompt_for_new_path(&dir, Some(&suggested_export_filename(profile.name())));
        let id = profile.id().to_string();
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(path))) = receiver.await {
                let _ = this.update(cx, |app, cx| {
                    let error = DeadlineProfileStore::shared()
                        .export_profile(&id, &path)
                        .err()
                        .map(|e| e.to_string());
                    app.deadline_profiles_sheet.error = error;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(super) fn render_deadline_profiles_sheet(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let sheet = &self.deadline_profiles_sheet;
        if !sheet.open {
            return None;
        }
        let selected = sheet.library.selected().cloned();
        let has_selection = selected.is_some();
        let button = |id: &'static str, label: &'static str, enabled: bool, destructive: bool| {
            div()
                .id(id)
                .px_2p5()
                .py_1()
                .rounded_md()
                .text_xs()
                .bg(rgb(0x34343c))
                .text_color(if !enabled {
                    rgb(TEXT_MUTED)
                } else if destructive {
                    rgb(0xfca5a5)
                } else {
                    rgb(TEXT_PRIMARY)
                })
                .when(enabled, |b| {
                    b.cursor_pointer().hover(|s| s.bg(rgb(0x404049)))
                })
                .child(label)
        };

        let list = div()
            .id("deadline-profiles-list")
            .flex_1()
            .min_h(px(160.0))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .when(sheet.library.profiles.is_empty(), |list| {
                list.items_center()
                    .justify_center()
                    .gap_1()
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(TEXT_PRIMARY))
                            .child(tr!("No Deadline Profiles")),
                    )
                    .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child(
                        tr!("Create a profile or import a versioned deadline-profile JSON file."),
                    ))
            })
            .children(
                sheet
                    .library
                    .profiles
                    .iter()
                    .enumerate()
                    .map(|(i, profile)| {
                        let is_selected = selected.as_ref().is_some_and(|s| s.id() == profile.id());
                        let id = profile.id().to_string();
                        div()
                            .id(("deadline-profile-row", i))
                            .px_4()
                            .py_1p5()
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(0x2a2a31)))
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.select_deadline_profile(&id, cx)
                            }))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(if is_selected {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(TEXT_MUTED)
                                    })
                                    .child(if is_selected { "●" } else { "○" }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child(profile.name().to_string()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.0))
                                            .font_family("Menlo")
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .child(profile.id().to_ascii_lowercase()),
                                    ),
                            )
                    }),
            );

        let voice_memo = selected.as_ref().map(|profile| {
            let current = profile.voice_memo_policy();
            div()
                .px_4()
                .py_3()
                .border_t_1()
                .border_color(rgb(0x3a3a44))
                .flex()
                .flex_col()
                .gap_1p5()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(TEXT_PRIMARY))
                                .child(tr!("Voice memo delivery")),
                        )
                        .children(VoiceMemoDeliveryPolicy::ALL.into_iter().enumerate().map(
                            |(i, policy)| {
                                let mut edited = profile.clone();
                                edited.set_voice_memo_policy(policy);
                                div()
                                    .id(("deadline-voice-memo", i))
                                    .px_2()
                                    .py(px(2.0))
                                    .rounded_sm()
                                    .text_xs()
                                    .cursor_pointer()
                                    .bg(if policy == current {
                                        rgb(0x253858)
                                    } else {
                                        rgb(0x2a2a31)
                                    })
                                    .text_color(if policy == current {
                                        rgb(0x93c5fd)
                                    } else {
                                        rgb(TEXT_SECONDARY)
                                    })
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        let edited = edited.clone();
                                        app.deadline_profiles_mutate(
                                            |store| store.update(&edited),
                                            cx,
                                        );
                                    }))
                                    .child(policy.title())
                            },
                        )),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(current.detail()),
                )
        });

        let delete_confirm = (sheet.confirm_delete && has_selection).then(|| {
            let name = selected.as_ref().map(|p| p.name().to_string()).unwrap_or_default();
            div()
                .px_4()
                .py_2()
                .border_t_1()
                .border_color(rgb(0x3a3a44))
                .flex()
                .flex_col()
                .gap_1p5()
                .child(div().text_xs().font_weight(gpui::FontWeight::SEMIBOLD).text_color(rgb(TEXT_PRIMARY)).child(tr!("Delete %@?", name)))
                .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child(
                    tr!("This removes the local saved profile. Referenced templates, lists, and connections are not deleted."),
                ))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(button("deadline-delete-confirm", tr!("Delete Profile"), true, true).on_click(cx.listener(
                            |app, _, _, cx| {
                                app.deadline_profiles_sheet.confirm_delete = false;
                                if let Some(id) = app.selected_deadline_profile_id() {
                                    app.deadline_profiles_mutate(|store| store.delete(&id), cx);
                                }
                            },
                        )))
                        .child(button("deadline-delete-cancel", tr!("Cancel"), true, false).on_click(cx.listener(
                            |app, _, _, cx| {
                                app.deadline_profiles_sheet.confirm_delete = false;
                                cx.notify();
                            },
                        ))),
                )
        });

        Some(
            div()
                .id("deadline-profiles-backdrop")
                .absolute()
                .inset_0()
                .bg(rgba(0x09090b99))
                .flex()
                .items_center()
                .justify_center()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .id("deadline-profiles-sheet")
                        .w(px(620.0))
                        .h(px(460.0))
                        .rounded_lg()
                        .bg(rgb(0x232329))
                        .border_1()
                        .border_color(rgb(0x3a3a44))
                        .shadow_lg()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .p_4()
                                .flex()
                                .items_center()
                                .justify_between()
                                .border_b_1()
                                .border_color(rgb(0x3a3a44))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.0))
                                        .child(div().text_lg().font_weight(gpui::FontWeight::SEMIBOLD).text_color(rgb(TEXT_PRIMARY)).child(tr!("Deadline Profiles")))
                                        .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child(
                                            tr!("Profiles contain stable references, never connection passwords or keys."),
                                        )),
                                )
                                .child(
                                    div()
                                        .id("deadline-profiles-done")
                                        .px_3()
                                        .py_1()
                                        .rounded_md()
                                        .text_xs()
                                        .cursor_pointer()
                                        .bg(rgb(ACCENT_BLUE))
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .on_click(cx.listener(|app, _, _, cx| app.close_deadline_profiles_sheet(cx)))
                                        .child(tr!("Done")),
                                ),
                        )
                        .child(list)
                        .children(voice_memo)
                        .children(delete_confirm)
                        .when_some(sheet.error.clone(), |s, error| {
                            s.child(div().px_4().py_1().text_xs().text_color(rgb(0xfca5a5)).child(error))
                        })
                        .child(
                            div()
                                .p_4()
                                .border_t_1()
                                .border_color(rgb(0x3a3a44))
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(button("deadline-new", tr!("+ New"), true, false).on_click(
                                    cx.listener(|app, _, _, cx| app.deadline_profile_prompt("create", cx)),
                                ))
                                .child(button("deadline-duplicate", tr!("Duplicate"), has_selection, false).when(has_selection, |b| {
                                    b.on_click(cx.listener(|app, _, _, cx| app.deadline_profile_prompt("duplicate", cx)))
                                }))
                                .child(button("deadline-rename", tr!("Rename"), has_selection, false).when(has_selection, |b| {
                                    b.on_click(cx.listener(|app, _, _, cx| app.deadline_profile_prompt("rename", cx)))
                                }))
                                .child(button("deadline-delete", tr!("Delete"), has_selection, true).when(has_selection, |b| {
                                    b.on_click(cx.listener(|app, _, _, cx| {
                                        app.deadline_profiles_sheet.confirm_delete = true;
                                        cx.notify();
                                    }))
                                }))
                                .child(div().flex_1())
                                .child(button("deadline-import", tr!("Import…"), true, false).on_click(
                                    cx.listener(|app, _, window, cx| app.import_deadline_profile(window, cx)),
                                ))
                                .child(button("deadline-export", tr!("Export…"), has_selection, false).when(has_selection, |b| {
                                    b.on_click(cx.listener(|app, _, window, cx| app.export_deadline_profile(window, cx)))
                                })),
                        ),
                ),
        )
    }
}
