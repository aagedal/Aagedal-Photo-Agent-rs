//! Dedicated Known People Library Window (`ExpandedKnownPeopleView`) with search,
//! inline rename, identity merge, embedding migration summary (AuraFace-v1 vs legacy 64-d),
//! portable archive export/import, and privacy lifecycle controls.

use crate::app::PhotoApp;
use crate::faces::KnownPeopleDatabase;
use crate::ui::icons;
use crate::ui::text_input::{TextFieldBuffer, TextKeyAction};
use crate::ui::theme::{
    ACCENT_BLUE, ACCENT_GREEN, SETTINGS_ACCENT_RED as ACCENT_RED, SETTINGS_BG_CARD as BG_CARD,
    SETTINGS_BG_CARD_HOVER as BG_CARD_HOVER, SETTINGS_BG_INPUT as BG_INPUT,
    SETTINGS_BG_WINDOW as BG_WINDOW, SETTINGS_BORDER_HAIRLINE as BORDER_HAIRLINE,
    SETTINGS_TEXT_MUTED as TEXT_MUTED, SETTINGS_TEXT_PRIMARY as TEXT_PRIMARY,
};
use gpui::prelude::FluentBuilder;
use gpui::{
    Context, ElementId, Entity, FocusHandle, InteractiveElement, IntoElement, KeyDownEvent,
    MouseButton, ParentElement, PathPromptOptions, Render, SharedString, StatefulInteractiveElement,
    Styled, Subscription, Window, WindowControlArea, div, px, rgb,
};

mod galleries;
mod person_names;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KpInput {
    Search,
    Rename(crate::face_id::PersonId),
    /// The edit sidebar's Name and Role fields.
    SidebarName,
    SidebarRole,
    /// "Search Person Names" in the Choose Entry… picker.
    EntrySearch,
}

pub struct ExpandedKnownPeopleWindow {
    app: Entity<PhotoApp>,
    _app_sub: Subscription,
    focus_handle: FocusHandle,
    search_buf: TextFieldBuffer,
    rename_buf: TextFieldBuffer,
    active_input: Option<KpInput>,
    merge_source_id: Option<crate::face_id::PersonId>,
    confirm_purge_all: bool,
    /// "Sort: Samples ↓" instead of name order (carried over from the retired Known People
    /// workspace view).
    sort_by_samples: bool,
    /// The face sample whose details show under the selected person's samples.
    selected_sample: Option<crate::face_id::FaceId>,
    banner: Option<(bool, String)>,
    /// The selected person's edit sidebar (Name, Role, Person Names).
    sidebar: person_names::SidebarState,
}

impl ExpandedKnownPeopleWindow {
    pub fn new(app: Entity<PhotoApp>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        let _app_sub = cx.observe(&app, |_, _, cx| cx.notify());
        Self {
            app,
            _app_sub,
            focus_handle,
            search_buf: TextFieldBuffer::single_line(""),
            rename_buf: TextFieldBuffer::single_line(""),
            active_input: None,
            merge_source_id: None,
            confirm_purge_all: false,
            sort_by_samples: false,
            selected_sample: None,
            banner: None,
            sidebar: person_names::SidebarState::default(),
        }
    }

    fn set_banner(&mut self, ok: bool, msg: impl Into<String>) {
        self.banner = Some((ok, msg.into()));
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        if crate::keyboard::is_command_chord(&event.keystroke, "w") {
            cx.stop_propagation();
            window.remove_window();
            return;
        }
        if let Some(active) = self.active_input {
            let clip = cx.read_from_clipboard().and_then(|c| c.text());
            let mut pending = None;
            let buf = match active {
                KpInput::Search => &mut self.search_buf,
                KpInput::Rename(_) => &mut self.rename_buf,
                KpInput::SidebarName => &mut self.sidebar.name,
                KpInput::SidebarRole => &mut self.sidebar.role,
                KpInput::EntrySearch => &mut self.sidebar.picker_search,
            };
            let act = buf.handle_key(event, clip, |item| pending = Some(item));
            if let Some(item) = pending {
                cx.write_to_clipboard(item);
            }
            if !matches!(act, TextKeyAction::Ignored) {
                cx.stop_propagation();
            }
            match act {
                TextKeyAction::Changed | TextKeyAction::CursorMoved => cx.notify(),
                TextKeyAction::Submit | TextKeyAction::SubmitAndNext { .. }
                    if matches!(active, KpInput::SidebarName | KpInput::SidebarRole) =>
                {
                    self.save_sidebar(cx);
                }
                TextKeyAction::Submit | TextKeyAction::SubmitAndNext { .. } if active == KpInput::EntrySearch => {
                    self.pick_first_entry(cx);
                }
                TextKeyAction::Cancel if active == KpInput::EntrySearch => {
                    self.sidebar.picker_open = false;
                    self.active_input = None;
                    cx.notify();
                }
                TextKeyAction::Submit | TextKeyAction::SubmitAndNext { .. } => {
                    if let KpInput::Rename(pid) = active {
                        let next_name = self.rename_buf.value.trim().to_string();
                        if !next_name.is_empty() {
                            self.app.update(cx, |app, cx| {
                                if app.known_people.rename_person(pid, &next_name) {
                                    app.save_known_people_logged();
                                    cx.notify();
                                }
                            });
                            self.set_banner(true, format!("Renamed identity to '{next_name}'"));
                        }
                    }
                    self.active_input = None;
                    cx.notify();
                }
                TextKeyAction::Cancel | TextKeyAction::Tab(_) => {
                    self.active_input = None;
                    cx.notify();
                }
                TextKeyAction::Ignored => {}
            }
            return;
        }
        if key == "escape" {
            cx.stop_propagation();
            if std::mem::take(&mut self.sidebar.picker_open) {
                cx.notify();
            } else if self.merge_source_id.take().is_some() || self.confirm_purge_all {
                self.confirm_purge_all = false;
                cx.notify();
            } else {
                window.remove_window();
            }
        }
    }
}

/// Name order (case-insensitive), or most samples first with names breaking ties.
fn sort_people(people: &mut [crate::known_people::KnownPerson], by_samples: bool) {
    people.sort_by(|a, b| {
        let by_name = a.name.to_lowercase().cmp(&b.name.to_lowercase());
        if by_samples {
            b.sample_count().cmp(&a.sample_count()).then(by_name)
        } else {
            by_name
        }
    });
}

impl Render for ExpandedKnownPeopleWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Person Names notes that changed on their own are saved while this window is shown
        // (`rememberQuietUpdates`); a cheap no-op once done for this list and set of people.
        let app_entity = self.app.clone();
        cx.defer(move |cx| app_entity.update(cx, |app, _| app.remember_person_names_quiet_updates()));
        let db: KnownPeopleDatabase = self.app.read(cx).known_people.clone();
        let summary = db.migration_summary();
        let query = self.search_buf.value.trim().to_ascii_lowercase();
        let mut filtered: Vec<_> = db
            .people
            .iter()
            .filter(|p| {
                query.is_empty()
                    || p.name.to_ascii_lowercase().contains(&query)
                    || p.aliases
                        .iter()
                        .any(|a| a.to_ascii_lowercase().contains(&query))
            })
            .cloned()
            .collect();
        sort_people(&mut filtered, self.sort_by_samples);

        let search_focused = self.active_input == Some(KpInput::Search);
        let merge_src = self.merge_source_id;
        // Person Names status lines and the selected person's sidebar data.
        let (mut pn_status, sidebar) = {
            let app = self.app.read(cx);
            let status: std::collections::HashMap<crate::face_id::PersonId, gpui::AnyElement> = filtered
                .iter()
                .filter_map(|p| self.render_person_names_status(p, app).map(|e| (p.id, e)))
                .collect();
            let sidebar = self
                .sidebar
                .selected
                .and_then(|id| db.person(id))
                .map(|p| (p.clone(), self.sidebar_data(p, app)));
            (status, sidebar)
        };
        let selected_id = sidebar.as_ref().map(|(p, _)| p.id);
        let sidebar_el = sidebar.map(|(p, data)| self.render_person_sidebar(&p, &data, cx));

        div()
            .id("expanded-known-people-win")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .size_full()
            .bg(rgb(BG_WINDOW))
            .text_color(rgb(TEXT_PRIMARY))
            .flex()
            .flex_col()
            .overflow_hidden()
            // Draggable Window Header
            .child(
                div()
                    .h(px(54.0))
                    .w_full()
                    .px_5()
                    .bg(rgb(0x1b1b1f))
                    .border_b_1()
                    .border_color(rgb(BORDER_HAIRLINE))
                    .flex()
                    .items_center()
                    .justify_between()
                    .window_control_area(WindowControlArea::Drag)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .child(icons::icon(icons::TEAM_USERS, 16.0, ACCENT_BLUE))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .child(format!(
                                                "Known People Library ({})",
                                                summary.total_people
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(format!(
                                                "AuraFace-v1 512-d: {} · Legacy 64-d: {} · Total Samples: {}",
                                                summary.auraface_v1_people,
                                                summary.legacy_64d_people,
                                                summary.total_samples
                                            )),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .id("btn-kp-win-close")
                            .px_2p5()
                            .py_1()
                            .rounded_md()
                            .bg(rgb(BG_CARD))
                            .border_1()
                            .border_color(rgb(BORDER_HAIRLINE))
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .text_xs()
                            .cursor_pointer()
                            .on_click(cx.listener(|_, _, window, _| window.remove_window()))
                            .child("Done"),
                    ),
            )
            // Feedback banner
            .when_some(self.banner.clone(), |col, (ok, msg)| {
                col.child(
                    div()
                        .mx_5()
                        .mt_3()
                        .px_3()
                        .py_1p5()
                        .rounded_md()
                        .bg(if ok { rgb(0x183024) } else { rgb(0x3a1c22) })
                        .border_1()
                        .border_color(if ok { rgb(ACCENT_GREEN) } else { rgb(ACCENT_RED) })
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_xs()
                        .child(msg)
                        .child(
                            div()
                                .id("btn-kp-banner-x")
                                .cursor_pointer()
                                .on_click(cx.listener(|w, _, _, cx| {
                                    w.banner = None;
                                    cx.notify();
                                }))
                                .child("✕"),
                        ),
                )
            })
            // Search + Archive & Privacy Lifecycle Toolbar
            .child(
                div()
                    .px_5()
                    .py_3()
                    .border_b_1()
                    .border_color(rgb(BORDER_HAIRLINE))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .id("kp-search-box")
                            .w(px(260.0))
                            .h(px(28.0))
                            .px_2p5()
                            .rounded_md()
                            .bg(rgb(BG_INPUT))
                            .border_1()
                            .border_color(if search_focused {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(BORDER_HAIRLINE)
                            })
                            .flex()
                            .items_center()
                            .text_xs()
                            .cursor_text()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|w, _, _, cx| {
                                    w.active_input = Some(KpInput::Search);
                                    cx.notify();
                                }),
                            )
                            .child(if self.search_buf.value.is_empty() && !search_focused {
                                div()
                                    .text_color(rgb(TEXT_MUTED))
                                    .child("Search people or aliases…")
                                    .into_any_element()
                            } else {
                                div()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child(if search_focused {
                                        format!("{}|", self.search_buf.value)
                                    } else {
                                        self.search_buf.value.clone()
                                    })
                                    .into_any_element()
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .id("btn-kp-sort")
                                    .px_2p5()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(rgb(BG_CARD))
                                    .border_1()
                                    .border_color(rgb(BORDER_HAIRLINE))
                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                    .text_xs()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|w, _, _, cx| {
                                        w.sort_by_samples = !w.sort_by_samples;
                                        cx.notify();
                                    }))
                                    .child(if self.sort_by_samples {
                                        "Sort: Samples ↓"
                                    } else {
                                        "Sort: Name A–Z"
                                    }),
                            )
                            .child(
                                div()
                                    .id("btn-kp-automatch")
                                    .px_2p5()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(rgb(0x1f3629))
                                    .border_1()
                                    .border_color(rgb(ACCENT_GREEN))
                                    .hover(|s| s.bg(rgb(0x284936)))
                                    .text_xs()
                                    .text_color(rgb(0x86efac))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|w, _, _, cx| {
                                        let n = w.app.update(cx, |app, cx| {
                                            app.match_folder_against_known_people(cx)
                                        });
                                        if n == 0 {
                                            w.set_banner(true, "No new folder matches found in Known People");
                                        } else {
                                            w.set_banner(true, format!("Auto-matched {n} face group(s) in the current folder"));
                                        }
                                        cx.notify();
                                    }))
                                    .child("Auto-Match Folder"),
                            )
                            .child(
                                div()
                                    .id("btn-kp-export-archive")
                                    .px_2p5()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(rgb(BG_CARD))
                                    .border_1()
                                    .border_color(rgb(BORDER_HAIRLINE))
                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                    .text_xs()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|w, _, _, cx| {
                                        let dest = crate::templates::app_config_dir()
                                            .join("known_people_archive.apa-people.json");
                                        let res = w.app.read(cx).known_people.export_archive_to(&dest);
                                        match res {
                                            Ok(()) => w.set_banner(
                                                true,
                                                format!("Exported Known People archive → {}", dest.display()),
                                            ),
                                            Err(e) => w.set_banner(false, format!("Export failed: {e}")),
                                        }
                                        cx.notify();
                                    }))
                                    .child("Export Archive"),
                            )
                            .child(
                                div()
                                    .id("btn-kp-import-archive")
                                    .px_2p5()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(rgb(BG_CARD))
                                    .border_1()
                                    .border_color(rgb(BORDER_HAIRLINE))
                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                    .text_xs()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|_w, _, _, cx| {
                                        let rx = cx.prompt_for_paths(PathPromptOptions {
                                            files: true,
                                            directories: false,
                                            multiple: false,
                                            prompt: Some("Select .apa-people.json Archive".into()),
                                        });
                                        cx.spawn(async move |this, cx| {
                                            if let Ok(Ok(Some(paths))) = rx.await
                                                && let Some(path) = paths.into_iter().next()
                                            {
                                                let _ = this.update(cx, |win, cx| {
                                                    let res = win.app.update(cx, |app, cx| {
                                                        let r = app.known_people.import_archive_from(&path, true);
                                                        if r.is_ok() {
                                                            app.save_known_people_logged();
                                                            cx.notify();
                                                        }
                                                        r
                                                    });
                                                    match res {
                                                        Ok(n) => win.set_banner(
                                                            true,
                                                            format!("Merged {n} identities from archive"),
                                                        ),
                                                        Err(e) => win.set_banner(false, format!("Import failed: {e}")),
                                                    }
                                                    cx.notify();
                                                });
                                            }
                                        })
                                        .detach();
                                    }))
                                    .child("Import / Merge Archive…"),
                            )
                            .when(summary.legacy_64d_people > 0, |row| {
                                row.child(
                                    div()
                                        .id("btn-kp-prune-legacy")
                                        .px_2p5()
                                        .py_1()
                                        .rounded_sm()
                                        .bg(rgb(0x3a2a14))
                                        .border_1()
                                        .border_color(rgb(0xd97706))
                                        .text_xs()
                                        .text_color(rgb(0xfde68a))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|w, _, _, cx| {
                                            let n = w.app.update(cx, |app, cx| {
                                                let pruned = app.known_people.prune_legacy_embeddings();
                                                app.save_known_people_logged();
                                                cx.notify();
                                                pruned
                                            });
                                            w.set_banner(
                                                true,
                                                format!("Cleared {n} legacy 64-d embedding(s) for AuraFace-v1 re-enrollment"),
                                            );
                                            cx.notify();
                                        }))
                                        .child(format!("Migrate Legacy ({})", summary.legacy_64d_people)),
                                )
                            })
                            .child(
                                div()
                                    .id("btn-kp-purge-biometrics")
                                    .px_2p5()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(if self.confirm_purge_all {
                                        rgb(ACCENT_RED)
                                    } else {
                                        rgb(0x351b20)
                                    })
                                    .border_1()
                                    .border_color(rgb(ACCENT_RED))
                                    .text_xs()
                                    .text_color(rgb(0xffffff))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|w, _, _, cx| {
                                        if w.confirm_purge_all {
                                            let n = w.app.update(cx, |app, cx| {
                                                let c = app.known_people.purge_biometric_data(false);
                                                app.save_known_people_logged();
                                                cx.notify();
                                                c
                                            });
                                            w.confirm_purge_all = false;
                                            w.set_banner(
                                                true,
                                                format!("Purged biometric face embeddings for {n} people (names retained)"),
                                            );
                                        } else {
                                            w.confirm_purge_all = true;
                                        }
                                        cx.notify();
                                    }))
                                    .child(if self.confirm_purge_all {
                                        "Click Again to Confirm Biometric Purge"
                                    } else {
                                        "Purge Biometrics"
                                    }),
                            ),
                    ),
            )
            // Merge banner when choosing target
            .when_some(merge_src, |col, src_id| {
                let src_name = db
                    .people
                    .iter()
                    .find(|p| p.id == src_id)
                    .map(|p| p.name.clone())
                    .unwrap_or_else(|| format!("#{src_id}"));
                col.child(
                    div()
                        .mx_5()
                        .mt_2()
                        .px_3()
                        .py_1p5()
                        .rounded_md()
                        .bg(rgb(0x1f2d45))
                        .border_1()
                        .border_color(rgb(ACCENT_BLUE))
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_xs()
                        .child(format!(
                            "Merging '{src_name}' — click 'Merge Here' on the destination identity"
                        ))
                        .child(
                            div()
                                .id("btn-kp-cancel-merge")
                                .cursor_pointer()
                                .text_color(rgb(0x93c5fd))
                                .on_click(cx.listener(|w, _, _, cx| {
                                    w.merge_source_id = None;
                                    cx.notify();
                                }))
                                .child("Cancel"),
                        ),
                )
            })
            // People List, with the selected person's sidebar beside it
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(
                div()
                    .id("kp-scroll-list")
                    .flex_1()
                    .min_w_0()
                    .overflow_y_scroll()
                    .p_5()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .when(filtered.is_empty(), |col| {
                        col.child(
                            div()
                                .p_6()
                                .rounded_md()
                                .bg(rgb(BG_CARD))
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
                                .child("No Known People found. Name face clusters in the Faces workspace to enroll identities here."),
                        )
                    })
                    .children(filtered.into_iter().map(|p| {
                        let pid = p.id;
                        let is_renaming = self.active_input == Some(KpInput::Rename(pid));
                        let is_aura = p
                            .embeddings
                            .iter()
                            .any(|e| e.is_comparable() && e.feature_print_data.len() >= 8 + 256 * 4);
                        let has_emb = !p.embeddings.is_empty();
                        let badge = if is_aura {
                            ("AuraFace-v1 512-d", 0x166534u32, 0x86efacu32)
                        } else if has_emb {
                            ("Older Model", 0x78350fu32, 0xfde68au32)
                        } else {
                            ("No Embedding", 0x2a2a32u32, TEXT_MUTED)
                        };
                        let name_for_rename = p.name.clone();
                        let status_line = pn_status.remove(&pid);
                        let person_for_select = p.clone();
                        div()
                            .id(ElementId::Name(SharedString::from(format!("kp-row-{pid}"))))
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .bg(rgb(BG_CARD))
                            .border_1()
                            .border_color(if merge_src == Some(pid) || selected_id == Some(pid) {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(BORDER_HAIRLINE)
                            })
                            .cursor_pointer()
                            .on_click(cx.listener(move |w, _, _, cx| {
                                w.select_person(&person_for_select);
                                cx.notify();
                            }))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(if is_renaming {
                                        div()
                                            .px_2()
                                            .py(px(2.0))
                                            .rounded_sm()
                                            .bg(rgb(BG_INPUT))
                                            .border_1()
                                            .border_color(rgb(ACCENT_BLUE))
                                            .text_xs()
                                            .child(format!("{}|", self.rename_buf.value))
                                            .into_any_element()
                                    } else {
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .child(p.name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .px_1p5()
                                                    .py(px(1.0))
                                                    .rounded_sm()
                                                    .bg(rgb(badge.1))
                                                    .text_size(px(9.5))
                                                    .text_color(rgb(badge.2))
                                                    .child(badge.0),
                                            )
                                            .into_any_element()
                                    })
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(format!(
                                                "{} sample(s){}",
                                                p.sample_count(),
                                                if p.aliases.is_empty() {
                                                    String::new()
                                                } else {
                                                    format!(" · Aliases: {}", p.aliases.join(", "))
                                                }
                                            )),
                                    )
                                    .children(status_line),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .when_some(merge_src.filter(|&s| s != pid), |row, src_id| {
                                        row.child(
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "kp-merge-into-{pid}"
                                                ))))
                                                .px_2()
                                                .py_1()
                                                .rounded_sm()
                                                .bg(rgb(ACCENT_BLUE))
                                                .text_xs()
                                                .text_color(rgb(0xffffff))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |w, _, _, cx| {
                                                    let ok = w.app.update(cx, |app, cx| {
                                                        let r = app.known_people.merge_people(src_id, pid);
                                                        if r {
                                                            app.save_known_people_logged();
                                                            cx.notify();
                                                        }
                                                        r
                                                    });
                                                    w.merge_source_id = None;
                                                    if ok {
                                                        w.set_banner(true, "Merged identities cleanly");
                                                    }
                                                    cx.notify();
                                                }))
                                                .child("Merge Here"),
                                        )
                                    })
                                    .when(merge_src.is_none(), |row| {
                                        row.child(
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "kp-rename-{pid}"
                                                ))))
                                                .px_2()
                                                .py_1()
                                                .rounded_sm()
                                                .bg(rgb(0x282830))
                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                .text_xs()
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |w, _, _, cx| {
                                                    w.rename_buf.set_value(&name_for_rename);
                                                    w.active_input = Some(KpInput::Rename(pid));
                                                    cx.notify();
                                                }))
                                                .child("Rename"),
                                        )
                                        .child(
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "kp-merge-src-{pid}"
                                                ))))
                                                .px_2()
                                                .py_1()
                                                .rounded_sm()
                                                .bg(rgb(0x282830))
                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                .text_xs()
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |w, _, _, cx| {
                                                    w.merge_source_id = Some(pid);
                                                    cx.notify();
                                                }))
                                                .child("Merge…"),
                                        )
                                        .child(
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "kp-del-{pid}"
                                                ))))
                                                .px_2()
                                                .py_1()
                                                .rounded_sm()
                                                .bg(rgb(0x3a1c22))
                                                .hover(|s| s.bg(rgb(ACCENT_RED)))
                                                .text_xs()
                                                .text_color(rgb(0xfca5a5))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |w, _, _, cx| {
                                                    w.app.update(cx, |app, cx| {
                                                        if app.known_people.delete_person(pid) {
                                                            app.save_known_people_logged();
                                                            cx.notify();
                                                        }
                                                    });
                                                    w.set_banner(true, "Removed person from Known People");
                                                    cx.notify();
                                                }))
                                                .child("Delete"),
                                        )
                                    }),
                            )
                    })),
                    )
                    .children(sidebar_el),
            )
    }
}
