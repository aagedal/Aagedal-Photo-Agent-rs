use super::super::*;

impl PhotoApp {
    pub(super) fn render_drawer_teams(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
                let selected_id = self
                    .selected_team_id
                    .clone()
                    .filter(|id| self.team_store.teams.iter().any(|t| &t.id == id))
                    .or_else(|| self.team_store.teams.first().map(|t| t.id.clone()));
                let selected_team = selected_id
                    .as_deref()
                    .and_then(|id| self.team_store.teams.iter().find(|t| t.id == id))
                    .cloned();
                let roster_q = self.team_search_buf.value.trim().to_ascii_lowercase();
                let bulk_preview_count = parse_roster_lines(&self.team_bulk_import_buf.value).len();
                let active_face_filter = self.filter_face_cluster;

                div()
                    .id("drawer-teams")
                    .w(px(396.0))
                    .h_full()
                    .flex_shrink_0()
                    .bg(rgb(BG_SURFACE))
                    .border_l_1()
                    .border_color(rgb(ACCENT_BLUE))
                    .overflow_y_scroll()
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_2p5()
                    // Header
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(icons::icon(icons::TEAM_USERS, 15.0, 0x93c5fd))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child("Team Manager & Rosters"),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .id("btn-team-export-pdf")
                                            .px_1p5()
                                            .py(px(2.0))
                                            .rounded_sm()
                                            .bg(rgb(0x20324a))
                                            .border_1()
                                            .border_color(rgb(ACCENT_BLUE))
                                            .hover(|s| s.bg(rgb(0x284162)))
                                            .text_size(px(10.0))
                                            .text_color(rgb(0x93c5fd))
                                            .cursor_pointer()
                                            .tooltip(make_tooltip("Export selected team roster as printable A4 2-column PDF"))
                                            .on_click(cx.listener(|app, _, _, cx| {
                                                let team_opt = app
                                                    .selected_team_id
                                                    .as_deref()
                                                    .and_then(|id| app.team_store.teams.iter().find(|t| t.id == id))
                                                    .or_else(|| app.team_store.teams.first())
                                                    .cloned();
                                                if let Some(team) = team_opt {
                                                    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
                                                    let out_dir = app
                                                        .current_dir
                                                        .clone()
                                                        .or_else(dirs::desktop_dir)
                                                        .unwrap_or_else(|| PathBuf::from("."));
                                                    let safe_name: String = team
                                                        .name
                                                        .chars()
                                                        .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
                                                        .collect();
                                                    let out_path = out_dir.join(format!("{safe_name}_roster.pdf"));
                                                    let avatar_lookup = |member: &crate::teams::TeamMember| -> Option<image::RgbImage> {
                                                        let target_name = member.name.trim();
                                                        let cluster = app.face_db.clusters.iter().find(|c| {
                                                            c.name
                                                                .as_deref()
                                                                .is_some_and(|n| n.eq_ignore_ascii_case(target_name))
                                                        })?;
                                                        let rimg = app.face_avatars.get(&cluster.id)?;
                                                        let sz = rimg.size(0);
                                                        let w = sz.width.0 as u32;
                                                        let h = sz.height.0 as u32;
                                                        let bytes = rimg.as_bytes(0)?;
                                                        if w == 0 || h == 0 || bytes.len() < (w * h * 4) as usize {
                                                            return None;
                                                        }
                                                        let mut rgb = Vec::with_capacity((w * h * 3) as usize);
                                                        for px in bytes.chunks_exact(4) {
                                                            rgb.push(px[2]);
                                                            rgb.push(px[1]);
                                                            rgb.push(px[0]);
                                                        }
                                                        image::RgbImage::from_raw(w, h, rgb)
                                                    };
                                                    match crate::teams::export_team_roster_pdf(&team, &today, avatar_lookup) {
                                                        Ok(pdf_bytes) => match std::fs::write(&out_path, pdf_bytes) {
                                                            Ok(()) => {
                                                                app.status_message = format!(
                                                                    "Exported Roster PDF → {}",
                                                                    out_path.file_name().and_then(|s| s.to_str()).unwrap_or("roster.pdf")
                                                                );
                                                            }
                                                            Err(e) => {
                                                                app.status_message = format!("Failed to write Roster PDF: {e}");
                                                            }
                                                        },
                                                        Err(e) => {
                                                            app.status_message = format!("Roster PDF error: {e}");
                                                        }
                                                    }
                                                } else {
                                                    app.status_message = "Create or select a team first to export Roster PDF".to_string();
                                                }
                                                cx.notify();
                                            }))
                                            .child("PDF"),
                                    )
                                    .child(
                                        div()
                                            .id("btn-team-export-bundle")
                                            .px_1p5()
                                            .py(px(2.0))
                                            .rounded_sm()
                                            .bg(rgb(BG_CARD))
                                            .border_1()
                                            .border_color(rgb(BORDER_SUBTLE))
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .text_size(px(10.0))
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .cursor_pointer()
                                            .tooltip(make_tooltip("Export all teams as shareable JSON file (Shift+click copies to clipboard)"))
                                            .on_click(cx.listener(|app, ev: &gpui::ClickEvent, _, cx| {
                                                let Ok(json) = app.team_store.export_bundle_json(None) else {
                                                    return;
                                                };
                                                if ev.modifiers().shift {
                                                    cx.write_to_clipboard(ClipboardItem::new_string(json));
                                                    app.status_message = format!(
                                                        "Copied {} team(s) JSON bundle to clipboard",
                                                        app.team_store.teams.len()
                                                    );
                                                    cx.notify();
                                                    return;
                                                }
                                                let start_dir = app
                                                    .current_dir
                                                    .clone()
                                                    .or_else(dirs::desktop_dir)
                                                    .unwrap_or_else(|| PathBuf::from("."));
                                                let count = app.team_store.teams.len();
                                                let rx = cx.prompt_for_new_path(&start_dir, Some("teams_bundle.json"));
                                                cx.spawn(async move |this, cx| {
                                                    if let Ok(Ok(Some(path))) = rx.await {
                                                        let res = std::fs::write(&path, json);
                                                        let _ = this.update(cx, |app, cx| {
                                                            match res {
                                                                Ok(()) => {
                                                                    app.status_message = format!(
                                                                        "Exported {count} team(s) JSON bundle → {}",
                                                                        path.display()
                                                                    );
                                                                }
                                                                Err(e) => {
                                                                    app.status_message = format!("Export failed: {e}");
                                                                }
                                                            }
                                                            cx.notify();
                                                        });
                                                    }
                                                })
                                                .detach();
                                            }))
                                            .child("Export JSON"),
                                    )
                                    .child(
                                        div()
                                            .id("btn-team-import-bundle")
                                            .px_1p5()
                                            .py(px(2.0))
                                            .rounded_sm()
                                            .bg(rgb(BG_CARD))
                                            .border_1()
                                            .border_color(rgb(BORDER_SUBTLE))
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .text_size(px(10.0))
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .cursor_pointer()
                                            .tooltip(make_tooltip("Import teams JSON bundle from file (Shift+click pastes from clipboard)"))
                                            .on_click(cx.listener(|app, ev: &gpui::ClickEvent, _, cx| {
                                                if ev.modifiers().shift {
                                                    if let Some(text) =
                                                        cx.read_from_clipboard().and_then(|c| c.text())
                                                    {
                                                        match app.team_store.import_bundle_json(&text, crate::team_storage::ImportConflictStrategy::SkipExisting) {
                                                            Ok((imp, skip)) => {
                                                                save_team_store(&app.team_store);
                                                                app.status_message = format!(
                                                                    "Imported {imp} team(s) from clipboard ({skip} skipped)"
                                                                );
                                                            }
                                                            Err(e) => {
                                                                app.status_message = format!(
                                                                    "Clipboard is not a valid Team Bundle JSON: {e}"
                                                                );
                                                            }
                                                        }
                                                        cx.notify();
                                                    }
                                                    return;
                                                }
                                                let rx = cx.prompt_for_paths(PathPromptOptions {
                                                    files: true,
                                                    directories: false,
                                                    multiple: false,
                                                    prompt: Some("Choose Teams JSON Bundle to Import".into()),
                                                });
                                                cx.spawn(async move |this, cx| {
                                                    if let Ok(Ok(Some(paths))) = rx.await
                                                        && let Some(path) = paths.into_iter().next()
                                                    {
                                                        let text = std::fs::read_to_string(&path);
                                                        let _ = this.update(cx, |app, cx| {
                                                            match text {
                                                                Ok(t) => match app.team_store.import_bundle_json(&t, crate::team_storage::ImportConflictStrategy::SkipExisting) {
                                                                    Ok((imp, skip)) => {
                                                                        save_team_store(&app.team_store);
                                                                        app.status_message = format!(
                                                                            "Imported {imp} team(s) from {} ({skip} skipped)",
                                                                            path.file_name()
                                                                                .and_then(|s| s.to_str())
                                                                                .unwrap_or("bundle.json")
                                                                        );
                                                                    }
                                                                    Err(e) => {
                                                                        app.status_message = format!(
                                                                            "Invalid Team Bundle JSON: {e}"
                                                                        );
                                                                    }
                                                                },
                                                                Err(e) => {
                                                                    app.status_message = format!("Could not read file: {e}");
                                                                }
                                                            }
                                                            cx.notify();
                                                        });
                                                    }
                                                })
                                                .detach();
                                            }))
                                            .child("Import JSON"),
                                    )
                                    .child(
                                        div()
                                            .id("btn-team-new-toggle")
                                            .px_2()
                                            .py(px(2.0))
                                            .rounded_sm()
                                            .bg(if self.team_show_new_form {
                                                rgb(ACCENT_BLUE)
                                            } else {
                                                rgb(BG_CARD)
                                            })
                                            .hover(|s| s.bg(rgb(ACCENT_BLUE)))
                                            .text_xs()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|app, _, _, cx| {
                                                app.team_show_new_form = !app.team_show_new_form;
                                                if app.team_show_new_form {
                                                    app.active_input =
                                                        Some(InputFieldId::TeamNewName);
                                                }
                                                cx.notify();
                                            }))
                                            .child("+ New Team"),
                                    )
                                    .child(
                                        div()
                                            .id("btn-close-teams-drawer")
                                            .text_xs()
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|app, _, _, cx| {
                                                app.active_drawer = ActiveDrawer::None;
                                                cx.notify();
                                            }))
                                            .child("Close ✕"),
                                    ),
                            ),
                    )
                    // Usage hint + Active assignment teams summary
                    .child({
                        let teams_list = self.team_store.teams.clone();
                        let mode = self.match_setup.mode;
                        let name_for = |id: &Option<String>| {
                            id.as_deref()
                                .and_then(|tid| teams_list.iter().find(|t| t.id == tid))
                                .map(|t| t.name.clone())
                                .unwrap_or_else(|| "None".to_string())
                        };
                        div()
                            .p_2()
                            .rounded_md()
                            .bg(rgb(0x1f222a))
                            .border_1()
                            .border_color(rgb(0x2f3442))
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(0x93c5fd))
                                            .child("Match Setup (Per Folder)"),
                                    )
                                    .child(
                                        div()
                                            .id("ms-toggle-mode")
                                            .px_1p5()
                                            .py(px(1.5))
                                            .rounded_sm()
                                            .bg(rgb(0x282c38))
                                            .text_size(px(10.0))
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|app, _, _, cx| {
                                                app.match_setup.mode = match app.match_setup.mode {
                                                    crate::teams::MatchSetupMode::TeamMatch => {
                                                        crate::teams::MatchSetupMode::IndividualEvent
                                                    }
                                                    crate::teams::MatchSetupMode::IndividualEvent => {
                                                        crate::teams::MatchSetupMode::TeamMatch
                                                    }
                                                };
                                                cx.notify();
                                            }))
                                            .child(format!("{} ⇄", mode.label())),
                                    ),
                            )
                            .child(if mode == crate::teams::MatchSetupMode::TeamMatch {
                                div()
                                    .flex()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .id("ms-cycle-home")
                                            .flex_1()
                                            .px_2()
                                            .py(px(3.0))
                                            .rounded_sm()
                                            .bg(rgb(BG_CARD))
                                            .border_1()
                                            .border_color(rgb(BORDER_SUBTLE))
                                            .text_size(px(10.5))
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|app, _, _, cx| {
                                                let ids: Vec<String> = app
                                                    .team_store
                                                    .teams
                                                    .iter()
                                                    .map(|t| t.id.clone())
                                                    .collect();
                                                if ids.is_empty() {
                                                    app.match_setup.home_team_id = None;
                                                } else {
                                                    let next = match app.match_setup.home_team_id.as_deref() {
                                                        None => Some(ids[0].clone()),
                                                        Some(cur) => ids
                                                            .iter()
                                                            .position(|x| x == cur)
                                                            .and_then(|p| ids.get(p + 1).cloned()),
                                                    };
                                                    app.match_setup.home_team_id = next;
                                                }
                                                cx.notify();
                                            }))
                                            .child(format!("Home: {}", name_for(&self.match_setup.home_team_id))),
                                    )
                                    .child(
                                        div()
                                            .id("ms-cycle-away")
                                            .flex_1()
                                            .px_2()
                                            .py(px(3.0))
                                            .rounded_sm()
                                            .bg(rgb(BG_CARD))
                                            .border_1()
                                            .border_color(rgb(BORDER_SUBTLE))
                                            .text_size(px(10.5))
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|app, _, _, cx| {
                                                let ids: Vec<String> = app
                                                    .team_store
                                                    .teams
                                                    .iter()
                                                    .map(|t| t.id.clone())
                                                    .collect();
                                                if ids.is_empty() {
                                                    app.match_setup.away_team_id = None;
                                                } else {
                                                    let next = match app.match_setup.away_team_id.as_deref() {
                                                        None => Some(ids[0].clone()),
                                                        Some(cur) => ids
                                                            .iter()
                                                            .position(|x| x == cur)
                                                            .and_then(|p| ids.get(p + 1).cloned()),
                                                    };
                                                    app.match_setup.away_team_id = next;
                                                }
                                                cx.notify();
                                            }))
                                            .child(format!("Away: {}", name_for(&self.match_setup.away_team_id))),
                                    )
                                    .into_any_element()
                            } else {
                                div()
                                    .id("ms-cycle-event")
                                    .px_2()
                                    .py(px(3.0))
                                    .rounded_sm()
                                    .bg(rgb(BG_CARD))
                                    .border_1()
                                    .border_color(rgb(BORDER_SUBTLE))
                                    .text_size(px(10.5))
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        let ids: Vec<String> = app
                                            .team_store
                                            .teams
                                            .iter()
                                            .map(|t| t.id.clone())
                                            .collect();
                                        if ids.is_empty() {
                                            app.match_setup.event_team_id = None;
                                        } else {
                                            let next = match app.match_setup.event_team_id.as_deref() {
                                                None => Some(ids[0].clone()),
                                                Some(cur) => ids
                                                    .iter()
                                                    .position(|x| x == cur)
                                                    .and_then(|p| ids.get(p + 1).cloned()),
                                            };
                                            app.match_setup.event_team_id = next;
                                        }
                                        cx.notify();
                                    }))
                                    .child(format!("Startlist: {}", name_for(&self.match_setup.event_team_id)))
                                    .into_any_element()
                            })
                            .child(
                                div()
                                    .id("ms-apply-save")
                                    .py(px(3.0))
                                    .rounded_sm()
                                    .bg(rgb(0x253858))
                                    .hover(|s| s.bg(rgb(0x2f4870)))
                                    .text_xs()
                                    .text_color(rgb(0x93c5fd))
                                    .flex()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        match app.match_setup.validate(&app.team_store) {
                                            Ok(()) => {
                                                app.match_setup.apply_active_teams(&mut app.team_store);
                                                save_team_store(&app.team_store);
                                                if let Some(ref dir) = app.current_dir {
                                                    let _ = crate::teams::save_folder_match_setup(
                                                        dir,
                                                        &app.match_setup,
                                                    );
                                                }
                                                app.status_message = format!(
                                                    "Applied {} ({} active team(s))",
                                                    app.match_setup.mode.label(),
                                                    app.team_store.active_team_ids.len()
                                                );
                                            }
                                            Err(e) => {
                                                app.status_message = format!("Match Setup: {e}");
                                            }
                                        }
                                        cx.notify();
                                    }))
                                    .child("Apply Match Setup & Save to Folder"),
                            )
                    })
                    .child({
                        let active_names: Vec<String> = self
                            .team_store
                            .active_teams()
                            .into_iter()
                            .map(|t| {
                                if !t.short_code.is_empty() {
                                    format!("{} ({})", t.name, t.short_code)
                                } else {
                                    t.name.clone()
                                }
                            })
                            .collect();
                        let active_line = if active_names.is_empty() {
                            "No active teams starred — click ☆ next to a team for #number lookup."
                                .to_string()
                        } else {
                            format!("Active: {}", active_names.join(" · "))
                        };
                        div()
                            .px_2()
                            .py_1p5()
                            .rounded_sm()
                            .bg(rgb(0x1b2434))
                            .border_1()
                            .border_color(rgb(0x2d4061))
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(rgb(0xfde68a))
                                    .child(active_line),
                            )
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(rgb(0xbfdbfe))
                                    .child("Type '9', '#9', or 'nor9' in Person Shown or Face Rename, or '\\nor9\\' in Captions + Cmd/Ctrl+Shift+S."),
                            )
                    })
                    // Collapsible New Team form
                    .when(self.team_show_new_form, |col| {
                        col.child(
                            div()
                                .p_2()
                                .rounded_md()
                                .bg(rgb(BG_CARD))
                                .border_1()
                                .border_color(rgb(ACCENT_BLUE))
                                .flex()
                                .flex_col()
                                .gap_1p5()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .child("Create New Team / Roster"),
                                )
                                .child(self.render_text_box(
                                    InputFieldId::TeamNewName,
                                    &self.team_new_name,
                                    "Team Name (e.g. Rosenborg BK)",
                                    false,
                                    cx,
                                ))
                                .child(
                                    div()
                                        .flex()
                                        .gap_1p5()
                                        .child(div().w(px(92.0)).child(self.render_text_box(
                                            InputFieldId::TeamNewCode,
                                            &self.team_new_code,
                                            "Code (RBK)",
                                            false,
                                            cx,
                                        )))
                                        .child(div().flex_1().child(self.render_text_box(
                                            InputFieldId::TeamNewCategory,
                                            &self.team_new_category,
                                            "Sport / Category",
                                            false,
                                            cx,
                                        ))),
                                )
                                .child(self.render_text_box(
                                    InputFieldId::TeamNewOrg,
                                    &self.team_new_org,
                                    "IPTC Organisation (optional)",
                                    false,
                                    cx,
                                ))
                                .child(
                                    div()
                                        .flex()
                                        .justify_end()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .id("btn-team-create-cancel")
                                                .px_2()
                                                .py_1()
                                                .rounded_sm()
                                                .bg(rgb(BG_SURFACE))
                                                .text_xs()
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|app, _, _, cx| {
                                                    app.team_show_new_form = false;
                                                    cx.notify();
                                                }))
                                                .child("Cancel"),
                                        )
                                        .child(
                                            div()
                                                .id("btn-team-create-submit")
                                                .px_2p5()
                                                .py_1()
                                                .rounded_sm()
                                                .bg(rgb(ACCENT_BLUE))
                                                .text_xs()
                                                .text_color(rgb(0xffffff))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|app, _, _, cx| {
                                                    app.create_team_from_form(cx);
                                                }))
                                                .child("Create Team"),
                                        ),
                                ),
                        )
                    })
                    // Teams list
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .children(self.team_store.teams.iter().enumerate().map(|(i, team)| {
                                let tid = team.id.clone();
                                let tid_act = team.id.clone();
                                let tid_del = team.id.clone();
                                let is_sel = selected_id.as_deref() == Some(team.id.as_str());
                                let is_active = self.team_store.is_active(&team.id);
                                let sc = team.short_code.clone();
                                let count = team.members.len();

                                div()
                                    .id(ElementId::Name(SharedString::from(format!("team-row-{i}"))))
                                    .px_2()
                                    .py_1p5()
                                    .rounded_sm()
                                    .bg(if is_sel {
                                        rgb(0x233046)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .border_1()
                                    .border_color(if is_sel {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        app.selected_team_id = Some(tid.clone());
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .flex_1()
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .id(ElementId::Name(SharedString::from(
                                                        format!("team-act-{i}"),
                                                    )))
                                                    .px_1()
                                                    .rounded_sm()
                                                    .text_xs()
                                                    .text_color(if is_active {
                                                        rgb(0xfbbf24)
                                                    } else {
                                                        rgb(TEXT_MUTED)
                                                    })
                                                    .cursor_pointer()
                                                    .tooltip(make_tooltip(
                                                        "Toggle Active Assignment Team (enables #number lookup)",
                                                    ))
                                                    .on_click(cx.listener(move |app, _, _, cx| {
                                                        cx.stop_propagation();
                                                        let now_on =
                                                            app.team_store.toggle_active(&tid_act);
                                                        save_team_store(&app.team_store);
                                                        app.status_message = if now_on {
                                                            "Activated team for current assignment"
                                                                .to_string()
                                                        } else {
                                                            "Deactivated team".to_string()
                                                        };
                                                        cx.notify();
                                                    }))
                                                    .child(if is_active { "★" } else { "☆" }),
                                            )
                                            .when(!sc.is_empty(), |r| {
                                                r.child(
                                                    div()
                                                        .px_1()
                                                        .py(px(1.0))
                                                        .rounded_sm()
                                                        .bg(rgb(0x2a2a33))
                                                        .text_size(px(9.5))
                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                        .text_color(rgb(0x93c5fd))
                                                        .child(sc),
                                                )
                                            })
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .overflow_hidden()
                                                    .whitespace_nowrap()
                                                    .text_xs()
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(rgb(TEXT_PRIMARY))
                                                    .child(team.name.clone()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .child(
                                                div()
                                                    .text_size(px(10.0))
                                                    .text_color(rgb(TEXT_MUTED))
                                                    .child(format!("{count}")),
                                            )
                                            .child(
                                                div()
                                                    .id(ElementId::Name(SharedString::from(
                                                        format!("team-del-{i}"),
                                                    )))
                                                    .px_1()
                                                    .text_xs()
                                                    .text_color(rgb(TEXT_MUTED))
                                                    .hover(|s| s.text_color(rgb(0xe5484d)))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |app, _, _, cx| {
                                                        cx.stop_propagation();
                                                        if app.team_store.delete_team(&tid_del) {
                                                            save_team_store(&app.team_store);
                                                            if app.selected_team_id.as_deref()
                                                                == Some(tid_del.as_str())
                                                            {
                                                                app.selected_team_id = app
                                                                    .team_store
                                                                    .teams
                                                                    .first()
                                                                    .map(|t| t.id.clone());
                                                            }
                                                            app.status_message =
                                                                "Deleted team".to_string();
                                                            cx.notify();
                                                        }
                                                    }))
                                                    .child("×"),
                                            ),
                                    )
                            })),
                    )
                    // Selected Team Roster Editor
                    .when_some(selected_team, |col, team| {
                        let tid = team.id.clone();
                        let tid_apply = team.id.clone();
                        let tid_tsv = team.id.clone();
                        let tid_import = team.id.clone();
                        let sc = team.short_code.clone();
                        let filtered_members: Vec<(usize, TeamMember)> = team
                            .members
                            .iter()
                            .enumerate()
                            .filter(|(_, m)| {
                                if roster_q.is_empty() {
                                    true
                                } else {
                                    m.name.to_ascii_lowercase().contains(&roster_q)
                                        || m.number.to_ascii_lowercase().contains(&roster_q)
                                        || m.role.to_ascii_lowercase().contains(&roster_q)
                                        || m.effective_code(&sc).contains(&roster_q)
                                }
                            })
                            .map(|(i, m)| (i, m.clone()))
                            .collect();

                        col.child(
                            div()
                                .mt_1()
                                .pt_2()
                                .border_t_1()
                                .border_color(rgb(BORDER_SUBTLE))
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .child(format!(
                                                            "{} Roster ({})",
                                                            team.name,
                                                            team.members.len()
                                                        )),
                                                )
                                                .when(!team.organization.is_empty() || !team.category.is_empty(), |c| {
                                                    c.child(
                                                        div()
                                                            .text_size(px(10.0))
                                                            .text_color(rgb(TEXT_MUTED))
                                                            .child(format!(
                                                                "{}{}",
                                                                team.category,
                                                                if !team.organization.is_empty() {
                                                                    if team.category.is_empty() {
                                                                        team.organization.clone()
                                                                    } else {
                                                                        format!(" · {}", team.organization)
                                                                    }
                                                                } else {
                                                                    String::new()
                                                                }
                                                            )),
                                                    )
                                                }),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .id("btn-team-apply-meta")
                                                        .px_1p5()
                                                        .py(px(2.0))
                                                        .rounded_sm()
                                                        .bg(rgb(0x1f3254))
                                                        .border_1()
                                                        .border_color(rgb(ACCENT_BLUE))
                                                        .hover(|s| s.bg(rgb(0x28416e)))
                                                        .text_size(px(10.0))
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .cursor_pointer()
                                                        .tooltip(make_tooltip(
                                                            "Stamp team Organisation & Keywords onto selected photo(s)",
                                                        ))
                                                        .on_click(cx.listener(
                                                            move |app, _, _, cx| {
                                                                app.apply_team_metadata_to_selection(
                                                                    &tid_apply, cx,
                                                                );
                                                            },
                                                        ))
                                                        .child("Apply Org"),
                                                )
                                                .child(
                                                    div()
                                                        .id("btn-team-copy-tsv")
                                                        .px_1p5()
                                                        .py(px(2.0))
                                                        .rounded_sm()
                                                        .bg(rgb(BG_CARD))
                                                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                        .text_size(px(10.0))
                                                        .text_color(rgb(TEXT_SECONDARY))
                                                        .cursor_pointer()
                                                        .tooltip(make_tooltip(
                                                            "Copy roster as Photo Mechanic TSV code replacements",
                                                        ))
                                                        .on_click(cx.listener(
                                                            move |app, _, _, cx| {
                                                                if let Some(tsv) = app
                                                                    .team_store
                                                                    .export_team_tsv(&tid_tsv)
                                                                {
                                                                    cx.write_to_clipboard(
                                                                        ClipboardItem::new_string(
                                                                            tsv,
                                                                        ),
                                                                    );
                                                                    app.status_message =
                                                                        "Copied team roster TSV to clipboard"
                                                                            .to_string();
                                                                    cx.notify();
                                                                }
                                                            },
                                                        ))
                                                        .child("TSV"),
                                                )
                                                .child(
                                                    div()
                                                        .id("btn-team-bulk-toggle")
                                                        .px_1p5()
                                                        .py(px(2.0))
                                                        .rounded_sm()
                                                        .bg(if self.team_show_bulk_import {
                                                            rgb(0x283a56)
                                                        } else {
                                                            rgb(BG_CARD)
                                                        })
                                                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                        .text_size(px(10.0))
                                                        .text_color(rgb(0x93c5fd))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(|app, _, _, cx| {
                                                            app.team_show_bulk_import =
                                                                !app.team_show_bulk_import;
                                                            if app.team_show_bulk_import {
                                                                app.active_input = Some(
                                                                    InputFieldId::TeamBulkImport,
                                                                );
                                                            }
                                                            cx.notify();
                                                        }))
                                                        .child("Import"),
                                                ),
                                        ),
                                )
                                // Collapsible Bulk Import multiline box
                                .when(self.team_show_bulk_import, |c| {
                                    c.child(
                                        div()
                                            .p_2()
                                            .rounded_sm()
                                            .bg(rgb(BG_CARD))
                                            .border_1()
                                            .border_color(rgb(ACCENT_BLUE))
                                            .flex()
                                            .flex_col()
                                            .gap_1p5()
                                            .child(
                                                div()
                                                    .text_size(px(10.0))
                                                    .text_color(rgb(TEXT_MUTED))
                                                    .child("Paste one member per line: '9, Name, Role' or '9 Name' or TSV"),
                                            )
                                            .child(self.render_text_box(
                                                InputFieldId::TeamBulkImport,
                                                &self.team_bulk_import_buf,
                                                "9, Erling Braut Haaland, Forward\n10, Martin Ødegaard, Midfielder",
                                                true,
                                                cx,
                                            ))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .child(
                                                        div()
                                                            .text_size(px(10.0))
                                                            .text_color(rgb(TEXT_SECONDARY))
                                                            .child(format!(
                                                                "{bulk_preview_count} member(s) detected"
                                                            )),
                                                    )
                                                    .child(
                                                        div()
                                                            .id("btn-team-bulk-run")
                                                            .px_2p5()
                                                            .py_1()
                                                            .rounded_sm()
                                                            .bg(rgb(ACCENT_BLUE))
                                                            .text_xs()
                                                            .text_color(rgb(0xffffff))
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(
                                                                move |app, _, _, cx| {
                                                                    let raw = app
                                                                        .team_bulk_import_buf
                                                                        .value
                                                                        .clone();
                                                                    let n = app
                                                                        .team_store
                                                                        .import_roster_text(
                                                                            &tid_import, &raw,
                                                                        );
                                                                    if n > 0 {
                                                                        save_team_store(
                                                                            &app.team_store,
                                                                        );
                                                                        app.team_bulk_import_buf
                                                                            .clear();
                                                                        app.team_show_bulk_import =
                                                                            false;
                                                                        app.status_message = format!(
                                                                            "Imported {n} roster member(s)"
                                                                        );
                                                                    }
                                                                    cx.notify();
                                                                },
                                                            ))
                                                            .child("Import Roster"),
                                                    ),
                                            ),
                                    )
                                })
                                // Quick Add Member inline inputs
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .child(div().w(px(46.0)).child(self.render_text_box(
                                            InputFieldId::TeamMemberNum,
                                            &self.team_member_num,
                                            "#",
                                            false,
                                            cx,
                                        )))
                                        .child(div().flex_1().child(self.render_text_box(
                                            InputFieldId::TeamMemberName,
                                            &self.team_member_name,
                                            "Full Name (Enter)",
                                            false,
                                            cx,
                                        )))
                                        .child(div().w(px(88.0)).child(self.render_text_box(
                                            InputFieldId::TeamMemberRole,
                                            &self.team_member_role,
                                            "Role",
                                            false,
                                            cx,
                                        )))
                                        .child(
                                            div()
                                                .id("btn-team-add-member")
                                                .px_2()
                                                .py_1()
                                                .rounded_sm()
                                                .bg(rgb(ACCENT_BLUE))
                                                .text_xs()
                                                .text_color(rgb(0xffffff))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|app, _, _, cx| {
                                                    app.add_team_member_from_form(cx);
                                                }))
                                                .child(icons::icon(icons::PLUS_SMALL, 11.0, TEXT_MUTED)),
                                        ),
                                )
                                // Search filter inside roster
                                .child(self.render_text_box(
                                    InputFieldId::TeamSearch,
                                    &self.team_search_buf,
                                    "Filter roster by #, name, role, or code…",
                                    false,
                                    cx,
                                ))
                                // Roster member rows
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .children(filtered_members.into_iter().map(
                                            |(orig_idx, member)| {
                                                let tid_rm = tid.clone();
                                                let name_add = member.name.clone();
                                                let name_face = member.name.clone();
                                                let eff_code = member.effective_code(&sc);
                                                let num_str = member.number.clone();
                                                let role_str = member.role.clone();

                                                div()
                                                    .px_2()
                                                    .py_1()
                                                    .rounded_sm()
                                                    .bg(rgb(BG_CARD))
                                                    .border_1()
                                                    .border_color(rgb(BORDER_SUBTLE))
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap_1p5()
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap_1p5()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .when(!num_str.is_empty(), |r| {
                                                                r.child(
                                                                    div()
                                                                        .min_w(px(24.0))
                                                                        .px_1()
                                                                        .py(px(1.0))
                                                                        .rounded_sm()
                                                                        .bg(rgb(0x283246))
                                                                        .flex()
                                                                        .justify_center()
                                                                        .text_size(px(10.0))
                                                                        .font_weight(
                                                                            gpui::FontWeight::SEMIBOLD,
                                                                        )
                                                                        .text_color(rgb(0x93c5fd))
                                                                        .child(num_str),
                                                                )
                                                            })
                                                            .child(
                                                                div()
                                                                    .flex_1()
                                                                    .min_w_0()
                                                                    .flex()
                                                                    .flex_col()
                                                                    .child(
                                                                        div()
                                                                            .text_xs()
                                                                            .text_color(rgb(
                                                                                TEXT_PRIMARY,
                                                                            ))
                                                                            .overflow_hidden()
                                                                            .whitespace_nowrap()
                                                                            .child(
                                                                                member.name.clone(),
                                                                            ),
                                                                    )
                                                                    .when(
                                                                        !role_str.is_empty()
                                                                            || !eff_code.is_empty(),
                                                                        |c| {
                                                                            c.child(
                                                                                div()
                                                                                    .text_size(px(
                                                                                        9.5,
                                                                                    ))
                                                                                    .text_color(rgb(
                                                                                        TEXT_MUTED,
                                                                                    ))
                                                                                    .child(format!(
                                                                                        "{}{}",
                                                                                        role_str,
                                                                                        if !eff_code.is_empty() {
                                                                                            if role_str.is_empty() {
                                                                                                eff_code.clone()
                                                                                            } else {
                                                                                                format!(" · {eff_code}")
                                                                                            }
                                                                                        } else {
                                                                                            String::new()
                                                                                        }
                                                                                    )),
                                                                            )
                                                                        },
                                                                    ),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap_1()
                                                            .child(
                                                                div()
                                                                    .id(ElementId::Name(
                                                                        SharedString::from(format!(
                                                                            "team-add-per-{orig_idx}"
                                                                        )),
                                                                    ))
                                                                    .px_1p5()
                                                                    .py(px(2.0))
                                                                    .rounded_sm()
                                                                    .bg(rgb(0x28233a))
                                                                    .border_1()
                                                                    .border_color(rgb(0x5b4699))
                                                                    .hover(|s| s.bg(rgb(0x3a3257)))
                                                                    .text_size(px(9.5))
                                                                    .text_color(rgb(0xd8b4fe))
                                                                    .cursor_pointer()
                                                                    .tooltip(make_tooltip(
                                                                        "Add to Person Shown on selected photo(s)",
                                                                    ))
                                                                    .on_click(cx.listener(
                                                                        move |app, _, _, cx| {
                                                                            app.form
                                                                                .add_person_in_form(
                                                                                    &name_add,
                                                                                );
                                                                            app.status_message = format!(
                                                                                "Added '{}' to Person Shown",
                                                                                name_add
                                                                            );
                                                                            cx.notify();
                                                                        },
                                                                    ))
                                                                    .child("+ Person"),
                                                            )
                                                            .when_some(
                                                                active_face_filter,
                                                                |row, fcid| {
                                                                    row.child(
                                                                        div()
                                                                            .id(ElementId::Name(
                                                                                SharedString::from(
                                                                                    format!(
                                                                                        "team-name-face-{orig_idx}"
                                                                                    ),
                                                                                ),
                                                                            ))
                                                                            .px_1p5()
                                                                            .py(px(2.0))
                                                                            .rounded_sm()
                                                                            .bg(rgb(0x1f3254))
                                                                            .hover(|s| {
                                                                                s.bg(rgb(0x28416e))
                                                                            })
                                                                            .text_size(px(9.5))
                                                                            .text_color(rgb(
                                                                                0xbfdbfe,
                                                                            ))
                                                                            .cursor_pointer()
                                                                            .tooltip(make_tooltip(
                                                                                "Name the active face group as this person",
                                                                            ))
                                                                            .on_click(cx.listener(
                                                                                move |app, _, window, cx| {
                                                                                    app.rename_cluster_with_team_lookup(
                                                                                        fcid,
                                                                                        &name_face,
                                                                                        window,
                                                                                        cx,
                                                                                    );
                                                                                },
                                                                            ))
                                                                            .child("Face"),
                                                                    )
                                                                },
                                                            )
                                                            .child(
                                                                div()
                                                                    .id(ElementId::Name(
                                                                        SharedString::from(format!(
                                                                            "team-rm-mem-{orig_idx}"
                                                                        )),
                                                                    ))
                                                                    .px_1()
                                                                    .text_xs()
                                                                    .text_color(rgb(TEXT_MUTED))
                                                                    .hover(|s| {
                                                                        s.text_color(rgb(0xe5484d))
                                                                    })
                                                                    .cursor_pointer()
                                                                    .on_click(cx.listener(
                                                                        move |app, _, _, cx| {
                                                                            if app
                                                                                .team_store
                                                                                .remove_member(
                                                                                    &tid_rm,
                                                                                    orig_idx,
                                                                                )
                                                                            {
                                                                                save_team_store(
                                                                                    &app.team_store,
                                                                                );
                                                                                cx.notify();
                                                                            }
                                                                        },
                                                                    ))
                                                                    .child("×"),
                                                            ),
                                                    )
                                            },
                                        )),
                                ),
                        )
                    })
                    .into_any_element()
    }
}
