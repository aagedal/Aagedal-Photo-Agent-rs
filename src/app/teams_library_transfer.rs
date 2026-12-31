//! What the retired Teams drawer did that the Teams Library sheet didn't, placed where SwiftUI's
//! `TeamsLibraryView` (8fce56c6) has it:
//!
//! - the list footer's **Import teams** and **Export teams** (JSON bundles; SwiftUI's format);
//! - the roster's **Import** menu (From file…, Paste…) and **Export** menu (PDF…, Roster text
//!   (.txt)…), plus Rust's "Copy as TSV";
//! - Rust's own extras: the ★ that makes a team active for jersey-number lookup, and "Apply to
//!   Selected Photos" (organisation and team keywords).

use super::*;
use gpui::{anchored, deferred};

/// The roster menu that is open in the Teams Library editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RosterMenu {
    Import(String),
    Export(String),
}

/// SwiftUI `exportText()`: one "<number> <name>" line per player, the format the roster import
/// reads back.
pub(crate) fn roster_text(team: &crate::teams::Team) -> String {
    let lines: Vec<String> = team.members.iter().map(|m| format!("{} {}", m.number, m.name)).collect();
    if lines.is_empty() {
        String::new()
    } else {
        format!("{}\n", lines.join("\n"))
    }
}

/// The save panel's suggested name: the team name, or "Roster".
fn export_base_name(team: &crate::teams::Team) -> String {
    let name = team.name.trim();
    if name.is_empty() { "Roster".to_string() } else { name.replace('/', "-") }
}

impl PhotoApp {
    /// Whether the Teams Library sheet is showing.
    pub(super) fn teams_library_open(&self) -> bool {
        self.teams_names.sheet.is_some()
    }

    /// The former Teams drawer's toggle (menu, Shift+T, toolbar and inspector buttons): shows
    /// the Teams Library sheet, or closes it.
    pub(super) fn toggle_teams_library(&mut self, cx: &mut Context<Self>) {
        if self.teams_library_open() {
            self.close_teams_library_sheet(cx);
        } else {
            self.open_teams_library_sheet(false, cx);
        }
    }

    fn teams_export_start_dir(&self) -> PathBuf {
        self.current_dir.clone().or_else(dirs::desktop_dir).unwrap_or_else(|| PathBuf::from("."))
    }

    /// "Import teams from JSON file(s)…".
    pub(super) fn import_team_bundles(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(tr!("Import Teams").into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else { return };
            let _ = this.update(cx, |app, cx| {
                let (mut imported, mut skipped, mut errors) = (0usize, 0usize, Vec::new());
                for path in paths {
                    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    match std::fs::read_to_string(&path) {
                        Ok(text) => match app
                            .team_store
                            .import_bundle_json(&text, crate::team_storage::ImportConflictStrategy::SkipExisting)
                        {
                            Ok((i, s)) => {
                                imported += i;
                                skipped += s;
                            }
                            Err(e) => errors.push(format!("{name}: {e}")),
                        },
                        Err(e) => errors.push(format!("{name}: {e}")),
                    }
                }
                if imported > 0 {
                    app.save_team_library_now();
                }
                app.status_message = if errors.is_empty() {
                    tr!("Imported %lld team(s) (%lld already in the library)", imported, skipped)
                } else {
                    tr!("Imported %lld team(s). Not imported: %@", imported, errors.join("; "))
                };
                cx.notify();
            });
        })
        .detach();
    }

    /// "Export teams to share with a colleague…" (every team, SwiftUI's bundle format).
    pub(super) fn export_team_bundles(&mut self, cx: &mut Context<Self>) {
        let Ok(json) = self.team_store.export_bundle_json(None) else { return };
        let count = self.team_store.teams.len();
        let rx = cx.prompt_for_new_path(&self.teams_export_start_dir(), Some("Teams.json"));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = rx.await else { return };
            let result = std::fs::write(&path, json);
            let _ = this.update(cx, |app, cx| {
                app.status_message = match result {
                    Ok(()) => tr!("Exported %lld team(s) → %@", count, path.display()),
                    Err(e) => tr!("Couldn’t export the teams: %@", e),
                };
                cx.notify();
            });
        })
        .detach();
    }

    /// Roster Import › From file… (SwiftUI `importTextFile`).
    fn import_roster_file(&mut self, team_id: String, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr!("Import Roster Text").into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let text = std::fs::read_to_string(&path);
            let _ = this.update(cx, |app, cx| {
                match text {
                    Ok(text) => app.merge_roster_into_team(&team_id, &text),
                    Err(e) => app.status_message = tr!("Import Not Completed: %@", e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// SwiftUI `importRoster(from:)`: merge by number, keeping ids and face links.
    fn merge_roster_into_team(&mut self, team_id: &str, text: &str) {
        self.commit_library_cell();
        let applied = self.team_store.import_roster_text(team_id, text);
        self.save_team_library_now();
        self.status_message = tr!("Imported %lld roster line(s)", applied);
    }

    /// Roster Export › PDF… (SwiftUI `exportPDF`), with Known People faces where linked.
    fn export_roster_pdf(&mut self, team_id: &str, cx: &mut Context<Self>) {
        let Some(team) = self.team_store.team(team_id).cloned() else { return };
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();
        let thumbs: HashMap<String, image::RgbImage> = team
            .members
            .iter()
            .filter_map(|m| {
                let pid: crate::face_id::PersonId = m.known_person_id.as_deref()?.parse().ok()?;
                let path = self.known_people.person_thumbnail_path(pid)?;
                let img = image::open(path).ok()?.to_rgb8();
                Some((m.id.clone(), img))
            })
            .collect();
        let pdf = crate::teams::export_team_roster_pdf(&team, &today, |m| thumbs.get(&m.id).cloned());
        let pdf = match pdf {
            Ok(bytes) => bytes,
            Err(e) => {
                self.status_message = tr!("Couldn’t make the roster PDF: %@", e);
                cx.notify();
                return;
            }
        };
        let name = format!("{}.pdf", export_base_name(&team));
        let rx = cx.prompt_for_new_path(&self.teams_export_start_dir(), Some(&name));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = rx.await else { return };
            let result = std::fs::write(&path, pdf);
            let _ = this.update(cx, |app, cx| {
                app.status_message = match result {
                    Ok(()) => tr!("Exported roster PDF → %@", path.display()),
                    Err(e) => tr!("Couldn’t export the roster PDF: %@", e),
                };
                cx.notify();
            });
        })
        .detach();
    }

    /// Roster Export › Roster text (.txt)… (SwiftUI `exportText`).
    fn export_roster_text(&mut self, team_id: &str, cx: &mut Context<Self>) {
        let Some(team) = self.team_store.team(team_id).cloned() else { return };
        let text = roster_text(&team);
        let name = format!("{}.txt", export_base_name(&team));
        let rx = cx.prompt_for_new_path(&self.teams_export_start_dir(), Some(&name));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = rx.await else { return };
            let result = crate::metadata::jpeg::atomic_write(&path, text.as_bytes());
            let _ = this.update(cx, |app, cx| {
                app.status_message = match result {
                    Ok(()) => tr!("Exported roster text → %@", path.display()),
                    Err(e) => tr!("Couldn’t export the roster text: %@", e),
                };
                cx.notify();
            });
        })
        .detach();
    }

    /// The list footer's import and export buttons.
    pub(super) fn render_team_bundle_buttons(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let has_teams = !self.team_store.teams.is_empty();
        div()
            .flex()
            .items_center()
            .gap_1()
            .child(
                super::ui_match_setup::small_button("tl-import-teams", "⤓", true)
                    .tooltip(make_tooltip(tr!("Import teams from JSON file(s)…")))
                    .on_click(cx.listener(|app, _, _, cx| app.import_team_bundles(cx))),
            )
            .child(
                super::ui_match_setup::small_button("tl-export-teams", "⤒", has_teams)
                    .tooltip(make_tooltip(tr!("Export teams to share with a colleague…")))
                    .when(has_teams, |b| b.on_click(cx.listener(|app, _, _, cx| app.export_team_bundles(cx)))),
            )
            .into_any_element()
    }

    /// The ★ in a team row: active teams answer jersey-number lookups (Rust only).
    pub(super) fn render_team_active_star(&self, team_id: &str, cx: &mut Context<Self>) -> gpui::AnyElement {
        let active = self.team_store.is_active(team_id);
        let id = team_id.to_string();
        div()
            .id(ElementId::Name(format!("tl-active-{team_id}").into()))
            .w(px(16.0))
            .flex_none()
            .text_size(px(12.0))
            .text_color(rgb(if active { 0xfacc15 } else { TEXT_MUTED }))
            .cursor_pointer()
            .tooltip(make_tooltip(if active {
                tr!("Active: jersey numbers typed in Person Shown, face names and captions look up this team. Click to turn off.")
            } else {
                tr!("Make active: jersey numbers typed in Person Shown, face names and captions look up this team")
            }))
            .on_click(cx.listener(move |app, _, _, cx| {
                cx.stop_propagation();
                app.team_store.toggle_active(&id);
                app.save_team_library_now();
                cx.notify();
            }))
            .child(if active { "★" } else { "☆" })
            .into_any_element()
    }

    /// The roster footer: Import ▾, Export ▾ and "Apply to Selected Photos", with the paste box.
    pub(super) fn render_roster_transfer(&self, team: &crate::teams::Team, cx: &mut Context<Self>) -> gpui::AnyElement {
        let tid = team.id.clone();
        let has_names = team.members.iter().any(|m| !m.name.trim().is_empty());
        let open = self.teams_names.roster_menu.clone();
        let menu_item = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .px_2()
                .py(px(3.0))
                .rounded(px(4.0))
                .text_size(px(12.0))
                .cursor_pointer()
                .hover(|s| s.bg(rgba(0x3b82f633)))
                .child(label)
        };
        let menu = |items: Vec<gpui::AnyElement>| {
            deferred(
                anchored().snap_to_window_with_margin(px(8.0)).child(
                    div()
                        .id("tl-roster-menu")
                        .occlude()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .min_w(px(170.0))
                        .p(px(4.0))
                        .rounded(px(6.0))
                        .bg(rgb(0x2a2a31))
                        .border_1()
                        .border_color(rgb(0x44444c))
                        .shadow_lg()
                        .children(items),
                ),
            )
            .with_priority(2)
        };

        let import_open = open == Some(RosterMenu::Import(tid.clone()));
        let export_open = open == Some(RosterMenu::Export(tid.clone()));
        let import_menu = import_open.then(|| {
            let (t1, t2) = (tid.clone(), tid.clone());
            menu(vec![
                menu_item("tl-roster-import-file", tr!("From file…"))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.teams_names.roster_menu = None;
                        app.import_roster_file(t1.clone(), cx);
                        cx.notify();
                    }))
                    .into_any_element(),
                menu_item("tl-roster-import-paste", tr!("Paste…"))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.teams_names.roster_menu = None;
                        app.team_show_bulk_import = true;
                        app.selected_team_id = Some(t2.clone());
                        app.active_input = Some(InputFieldId::TeamBulkImport);
                        cx.notify();
                    }))
                    .into_any_element(),
            ])
        });
        let export_menu = export_open.then(|| {
            let (t1, t2, t3) = (tid.clone(), tid.clone(), tid.clone());
            menu(vec![
                menu_item("tl-roster-export-pdf", tr!("PDF…"))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.teams_names.roster_menu = None;
                        app.export_roster_pdf(&t1, cx);
                        cx.notify();
                    }))
                    .into_any_element(),
                menu_item("tl-roster-export-text", tr!("Roster text (.txt)…"))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.teams_names.roster_menu = None;
                        app.export_roster_text(&t2, cx);
                        cx.notify();
                    }))
                    .into_any_element(),
                div().h(px(1.0)).my_1().bg(rgb(0x44444c)).into_any_element(),
                menu_item("tl-roster-copy-tsv", tr!("Copy as TSV"))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.teams_names.roster_menu = None;
                        if let Some(tsv) = app.team_store.export_team_tsv(&t3) {
                            cx.write_to_clipboard(ClipboardItem::new_string(tsv));
                            app.status_message = tr!("Copied the roster as TSV").to_string();
                        }
                        cx.notify();
                    }))
                    .into_any_element(),
            ])
        });

        let toggle = |which: RosterMenu| {
            move |app: &mut PhotoApp, _: &gpui::ClickEvent, _: &mut Window, cx: &mut Context<PhotoApp>| {
                app.teams_names.roster_menu =
                    if app.teams_names.roster_menu.as_ref() == Some(&which) { None } else { Some(which.clone()) };
                cx.notify();
            }
        };
        let apply_id = tid.clone();
        let paste_open = self.team_show_bulk_import && self.selected_team_id.as_deref() == Some(tid.as_str());
        let paste_tid = tid.clone();

        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .child(
                                super::ui_match_setup::small_button("tl-roster-import", format!("⤓ {} ▾", tr!("Import")), true)
                                    .on_click(cx.listener(toggle(RosterMenu::Import(tid.clone())))),
                            )
                            .children(import_menu),
                    )
                    .child(
                        div()
                            .child(
                                super::ui_match_setup::small_button("tl-roster-export", format!("⤒ {} ▾", tr!("Export")), has_names)
                                    .when(has_names, |b| b.on_click(cx.listener(toggle(RosterMenu::Export(tid.clone()))))),
                            )
                            .children(export_menu),
                    )
                    .child(div().flex_1())
                    .child(
                        super::ui_match_setup::small_button("tl-apply-team", tr!("Apply to Selected Photos"), true)
                            .tooltip(make_tooltip(tr!(
                                "Add the team’s organisation and keywords to the selected photos"
                            )))
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.apply_team_metadata_to_selection(&apply_id, cx);
                            })),
                    ),
            )
            .when(paste_open, |col| {
                col.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(rgb(TEXT_SECONDARY))
                                .child(tr!("Paste one player per line, e.g. “9 Berg” or “9, Berg”.")),
                        )
                        .child(self.render_text_box(
                            InputFieldId::TeamBulkImport,
                            &self.team_bulk_import_buf,
                            "9 Berg",
                            true,
                            cx,
                        ))
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .gap_1p5()
                                .child(super::ui_match_setup::small_button("tl-paste-cancel", tr!("Cancel"), true).on_click(
                                    cx.listener(|app, _, _, cx| {
                                        app.team_show_bulk_import = false;
                                        app.team_bulk_import_buf.clear();
                                        if app.active_input == Some(InputFieldId::TeamBulkImport) {
                                            app.active_input = None;
                                        }
                                        cx.notify();
                                    }),
                                ))
                                .child(super::ui_match_setup::small_button("tl-paste-import", tr!("Import"), true).on_click(
                                    cx.listener(move |app, _, _, cx| {
                                        let text = app.team_bulk_import_buf.value.clone();
                                        app.merge_roster_into_team(&paste_tid, &text);
                                        app.team_show_bulk_import = false;
                                        app.team_bulk_import_buf.clear();
                                        if app.active_input == Some(InputFieldId::TeamBulkImport) {
                                            app.active_input = None;
                                        }
                                        cx.notify();
                                    }),
                                )),
                        ),
                )
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roster_text_round_trips_through_the_roster_import() {
        let mut team = crate::teams::Team::new_blank("Vålerenga");
        team.members.push(crate::teams::TeamMember::player("9", "Berg"));
        team.members.push(crate::teams::TeamMember::player("10", "Ødegaard"));
        let text = roster_text(&team);
        assert_eq!(text, "9 Berg\n10 Ødegaard\n");

        let mut copy = crate::teams::Team::new_blank("Copy");
        assert_eq!(copy.merge_roster_text(&text), 2);
        let names: Vec<_> = copy.members.iter().map(|m| (m.number.clone(), m.name.clone())).collect();
        assert_eq!(names, [("9".to_string(), "Berg".to_string()), ("10".to_string(), "Ødegaard".to_string())]);
        assert_eq!(roster_text(&crate::teams::Team::new_blank("Empty")), "");
    }
}
