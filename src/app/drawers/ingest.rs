use super::super::*;

impl PhotoApp {
    pub(super) fn render_drawer_ingest(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
                let mut preview_cfg = self.ingest_config.clone();
                preview_cfg.subfolder_pattern = self.ingest_subfolder_buf.value.clone();
                preview_cfg.rename_pattern = self.ingest_rename_buf.value.clone();
                preview_cfg.start_sequence = self
                    .ingest_start_seq_buf
                    .value
                    .trim()
                    .parse::<usize>()
                    .unwrap_or(1)
                    .max(1);
                let resolved_dest = if let Some((sample_path, sample_bundle)) =
                    self.ingest_sample_meta.as_ref()
                {
                    resolve_ingest_dest_dir_for_photo(
                        &preview_cfg,
                        sample_path,
                        &sample_bundle.metadata,
                        &sample_bundle.technical,
                        &self.custom_vars,
                        preview_cfg.start_sequence.max(1),
                    )
                } else {
                    resolve_ingest_dest_dir(&preview_cfg, &self.custom_vars)
                };
                let src_display = if self.ingest_config.source_dir.as_os_str().is_empty() {
                    "No source card / folder selected".to_string()
                } else {
                    self.ingest_config.source_dir.display().to_string()
                };
                let src_count = self.ingest_sources.len();
                let current_tpl = self.ingest_config.template_name.clone();
                let mounted_cards: Vec<(String, PathBuf, bool)> = self
                    .locations
                    .iter()
                    .filter(|loc| !loc.is_home && loc.path != std::path::Path::new("/"))
                    .map(|loc| (loc.label.clone(), loc.path.clone(), loc.has_dcim))
                    .collect();
                let sample_rename_preview: Option<String> = self
                    .ingest_sample_meta
                    .as_ref()
                    .map(|(sample_path, b)| {
                        resolve_ingest_filename(
                            sample_path,
                            &preview_cfg.rename_pattern,
                            preview_cfg.start_sequence,
                            &b.metadata,
                            &b.technical,
                            &self.custom_vars,
                        )
                    });
                let backup_display = self
                    .ingest_config
                    .backup_root
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "Off (single destination)".to_string());
                let suggested_missions: Vec<(String, String, String, String, &'static str)> =
                    suggest_missions_for_capture_dates(
                        &self.mission_store,
                        &self.ingest_capture_dates,
                    )
                    .into_iter()
                    .take(4)
                    .map(|(m, reason)| {
                        (
                            m.id.clone(),
                            m.display_title(),
                            m.date.clone(),
                            m.time_range_label(),
                            reason,
                        )
                    })
                    .collect();
                let active_mission = self
                    .ingest_mission_id
                    .as_deref()
                    .and_then(|id| self.mission_store.mission(id))
                    .cloned();

                div()
                    .id("drawer-ingest")
                    .w(px(336.0))
                    .h_full()
                    .flex_shrink_0()
                    .bg(rgb(BG_SIDEBAR))
                    .border_l_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .overflow_y_scroll()
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_2p5()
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
                                    .child(icons::icon(icons::INGEST, 15.0, ACCENT_BLUE))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child("Ingest / Import Photos"),
                                    ),
                            )
                            .child(
                                div()
                                    .id("btn-close-ingest")
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.active_drawer = ActiveDrawer::None;
                                        cx.notify();
                                    }))
                                    .child("Close"),
                            ),
                    )
                    // Source picker + mounted volumes quick buttons
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .child("Source Card / Folder"),
                            )
                            .child(
                                div()
                                    .p_2()
                                    .rounded_sm()
                                    .bg(rgb(BG_INPUT))
                                    .border_1()
                                    .border_color(rgb(BORDER_SUBTLE))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex_1()
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_xs()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child(src_display),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .id("btn-ingest-pick-src")
                                                    .px_2()
                                                    .py(px(2.0))
                                                    .rounded_sm()
                                                    .bg(rgb(BG_CARD))
                                                    .border_1()
                                                    .border_color(rgb(BORDER_SUBTLE))
                                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                    .text_xs()
                                                    .text_color(rgb(TEXT_PRIMARY))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|app, _, window, cx| {
                                                        app.pick_ingest_source(window, cx);
                                                    }))
                                                    .child("Browse..."),
                                            )
                                            .child(
                                                div()
                                                    .id("btn-ingest-add-extra-src")
                                                    .px_1p5()
                                                    .py(px(2.0))
                                                    .rounded_sm()
                                                    .bg(rgb(0x1f3254))
                                                    .border_1()
                                                    .border_color(rgb(ACCENT_BLUE))
                                                    .text_xs()
                                                    .text_color(rgb(0xffffff))
                                                    .cursor_pointer()
                                                    .tooltip(make_tooltip(
                                                        "Add another memory card or folder for multi-source ingest",
                                                    ))
                                                    .on_click(cx.listener(|_app, _, window, cx| {
                                                        let rx = cx.prompt_for_paths(PathPromptOptions {
                                                            files: false,
                                                            directories: true,
                                                            multiple: false,
                                                            prompt: Some("Add Extra Ingest Source Folder".into()),
                                                        });
                                                        cx.spawn_in(window, async move |this, cx| {
                                                            if let Ok(Ok(Some(paths))) = rx.await
                                                                && let Some(dir) = paths.into_iter().next()
                                                            {
                                                                let _ = this.update(cx, |app, cx| {
                                                                    if !app.ingest_config.extra_source_dirs.contains(&dir)
                                                                        && app.ingest_config.source_dir != dir
                                                                    {
                                                                        app.ingest_config.extra_source_dirs.push(dir);
                                                                        app.ingest_sources =
                                                                            crate::ingest::scan_all_ingest_sources(&app.ingest_config);
                                                                        cx.notify();
                                                                    }
                                                                });
                                                            }
                                                        })
                                                        .detach();
                                                    }))
                                                    .child("+"),
                                            ),
                                    ),
                            )
                            .when(!self.ingest_config.extra_source_dirs.is_empty(), |col| {
                                col.child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .gap_1()
                                        .children(
                                            self.ingest_config
                                                .extra_source_dirs
                                                .iter()
                                                .enumerate()
                                                .map(|(ei, dir)| {
                                                    let label = dir
                                                        .file_name()
                                                        .and_then(|s| s.to_str())
                                                        .unwrap_or("folder")
                                                        .to_string();
                                                    div()
                                                        .id(ElementId::Name(SharedString::from(
                                                            format!("ing-extra-src-{ei}"),
                                                        )))
                                                        .px_1p5()
                                                        .py(px(1.5))
                                                        .rounded_sm()
                                                        .bg(rgb(0x1f2a38))
                                                        .border_1()
                                                        .border_color(rgb(BORDER_SUBTLE))
                                                        .text_size(px(10.0))
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(move |app, _, _, cx| {
                                                            if ei < app.ingest_config.extra_source_dirs.len() {
                                                                app.ingest_config.extra_source_dirs.remove(ei);
                                                                app.ingest_sources =
                                                                    crate::ingest::scan_all_ingest_sources(&app.ingest_config);
                                                                cx.notify();
                                                            }
                                                        }))
                                                        .child(format!("+ {label} ×"))
                                                }),
                                        ),
                                )
                            })
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(if src_count > 0 {
                                        rgb(ACCENT_GREEN)
                                    } else {
                                        rgb(TEXT_MUTED)
                                    })
                                    .child(if src_count > 0 {
                                        format!("{src_count} supported photo(s) detected")
                                    } else {
                                        "Supports DCIM camera cards & nested RAW/JPEG/JXL folders"
                                            .to_string()
                                    }),
                            )
                            .when(!mounted_cards.is_empty(), |col| {
                                col.child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .gap_1()
                                        .mt(px(2.0))
                                        .children(mounted_cards.into_iter().enumerate().map(
                                            |(ci, (label, path, has_dcim))| {
                                                let active = self.ingest_config.source_dir == path;
                                                div()
                                                    .id(ElementId::Name(SharedString::from(
                                                        format!("ing-card-{ci}"),
                                                    )))
                                                    .px_2()
                                                    .py(px(2.0))
                                                    .rounded_sm()
                                                    .text_xs()
                                                    .cursor_pointer()
                                                    .bg(if active {
                                                        rgb(0x1f3254)
                                                    } else if has_dcim {
                                                        rgb(0x1d3528)
                                                    } else {
                                                        rgb(BG_CARD)
                                                    })
                                                    .border_1()
                                                    .border_color(if active {
                                                        rgb(ACCENT_BLUE)
                                                    } else if has_dcim {
                                                        rgb(ACCENT_GREEN)
                                                    } else {
                                                        rgb(BORDER_SUBTLE)
                                                    })
                                                    .text_color(rgb(TEXT_PRIMARY))
                                                    .on_click(cx.listener(
                                                        move |app, _, window, cx| {
                                                            app.set_ingest_source(
                                                                path.clone(),
                                                                window,
                                                                cx,
                                                            );
                                                        },
                                                    ))
                                                    .child(if has_dcim {
                                                        format!("SD: {label}")
                                                    } else {
                                                        label
                                                    })
                                            },
                                        )),
                                )
                            }),
                    )
                    // Suggested Planned Mission link (metadata stamp without Person Shown + live folder sync)
                    .when(!suggested_missions.is_empty() || active_mission.is_some(), |col| {
                        col.child(
                            div()
                                .p_2()
                                .rounded_md()
                                .bg(rgb(0x161b24))
                                .border_1()
                                .border_color(if active_mission.is_some() {
                                    rgb(ACCENT_BLUE)
                                } else {
                                    rgb(0x2b3648)
                                })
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
                                                .child("Planned Mission"),
                                        )
                                        .when(active_mission.is_some(), |row| {
                                            row.child(
                                                div()
                                                    .id("btn-ingest-clear-mission")
                                                    .text_size(px(10.0))
                                                    .text_color(rgb(TEXT_MUTED))
                                                    .hover(|s| s.text_color(rgb(0xfca5a5)))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|app, _, _, cx| {
                                                        app.apply_ingest_mission(None, cx);
                                                    }))
                                                    .child("Clear"),
                                            )
                                        }),
                                )
                                .when_some(active_mission.as_ref(), |box_col, m| {
                                    let active_contacts = m.non_empty_contacts();
                                    let has_notes = !m.shoot_notes.trim().is_empty();
                                    let contacts_summary = active_contacts
                                        .iter()
                                        .map(|c| c.display_summary())
                                        .collect::<Vec<_>>()
                                        .join(" · ");
                                    let contacts_prefix = if active_contacts.len() == 1 {
                                        "Contact"
                                    } else {
                                        "Contacts"
                                    };
                                    box_col
                                        .child(
                                            div()
                                                .text_size(px(10.0))
                                                .text_color(rgb(0x86efac))
                                                .child(format!(
                                                    "Active: {} · stamps mission metadata (excluding Person Shown) & links {} prioritized people",
                                                    m.display_title(),
                                                    m.prioritized_people.len()
                                                )),
                                        )
                                        .when(!active_contacts.is_empty() || has_notes, |c| {
                                            c.child(
                                                div()
                                                    .pt_1()
                                                    .border_t_1()
                                                    .border_color(rgb(0x253042))
                                                    .flex()
                                                    .flex_col()
                                                    .gap(px(2.0))
                                                    .child(
                                                        div()
                                                            .text_size(px(9.5))
                                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                                            .text_color(rgb(TEXT_MUTED))
                                                            .child("Private Shoot Notes (not written to IPTC)"),
                                                    )
                                                    .when(!active_contacts.is_empty(), |r| {
                                                        r.child(
                                                            div()
                                                                .text_size(px(9.5))
                                                                .text_color(rgb(TEXT_SECONDARY))
                                                                .child(format!(
                                                                    "{contacts_prefix}: {contacts_summary}"
                                                                )),
                                                        )
                                                    })
                                                    .when(has_notes, |r| {
                                                        r.child(
                                                            div()
                                                                .text_size(px(9.5))
                                                                .text_color(rgb(TEXT_MUTED))
                                                                .child(m.shoot_notes.trim().to_string()),
                                                        )
                                                    }),
                                            )
                                        })
                                })
                                .children(suggested_missions.into_iter().enumerate().map(
                                    |(i, (mid, title, date, time_lbl, reason))| {
                                        let is_active =
                                            self.ingest_mission_id.as_deref() == Some(mid.as_str());
                                        let mid_click = mid.clone();
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "ing-sug-mission-{i}"
                                            ))))
                                            .px_2()
                                            .py_1()
                                            .rounded_sm()
                                            .bg(if is_active {
                                                rgb(0x1f3254)
                                            } else {
                                                rgb(BG_CARD)
                                            })
                                            .border_1()
                                            .border_color(if is_active {
                                                rgb(ACCENT_BLUE)
                                            } else {
                                                rgb(BORDER_SUBTLE)
                                            })
                                            .hover(|s| s.bg(rgb(0x253959)))
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap_1p5()
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                if app.ingest_mission_id.as_deref()
                                                    == Some(mid_click.as_str())
                                                {
                                                    app.apply_ingest_mission(None, cx);
                                                } else {
                                                    app.apply_ingest_mission(
                                                        Some(mid_click.clone()),
                                                        cx,
                                                    );
                                                }
                                            }))
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .flex_1()
                                                    .flex()
                                                    .flex_col()
                                                    .child(
                                                        div()
                                                            .overflow_hidden()
                                                            .whitespace_nowrap()
                                                            .text_ellipsis()
                                                            .text_xs()
                                                            .font_weight(gpui::FontWeight::MEDIUM)
                                                            .text_color(rgb(TEXT_PRIMARY))
                                                            .child(title),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(9.5))
                                                            .text_color(rgb(TEXT_MUTED))
                                                            .child(format!(
                                                                "{date} · {time_lbl} · {reason}"
                                                            )),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .px_1p5()
                                                    .py(px(1.5))
                                                    .rounded_sm()
                                                    .bg(if is_active {
                                                        rgb(ACCENT_BLUE)
                                                    } else {
                                                        rgb(BG_SURFACE)
                                                    })
                                                    .text_size(px(9.5))
                                                    .text_color(if is_active {
                                                        rgb(0xffffff)
                                                    } else {
                                                        rgb(0x93c5fd)
                                                    })
                                                    .child(if is_active { "Applied" } else { "Apply" }),
                                            )
                                    },
                                )),
                        )
                    })
                    // Destination root + subfolder template
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .child("Destination Root"),
                            )
                            .child(
                                div()
                                    .p_2()
                                    .rounded_sm()
                                    .bg(rgb(BG_INPUT))
                                    .border_1()
                                    .border_color(rgb(BORDER_SUBTLE))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex_1()
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_xs()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child(self.ingest_config.dest_root.display().to_string()),
                                    )
                                    .child(
                                        div()
                                            .id("btn-ingest-pick-dst")
                                            .px_2()
                                            .py(px(2.0))
                                            .rounded_sm()
                                            .bg(rgb(BG_CARD))
                                            .border_1()
                                            .border_color(rgb(BORDER_SUBTLE))
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .text_xs()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|app, _, window, cx| {
                                                app.pick_ingest_dest(window, cx);
                                            }))
                                            .child("Browse..."),
                                    ),
                            ),
                    )
                    // Secondary Backup Root (Dual-Copy SHA-256 verified)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .child("Secondary Backup (Dual-Copy)"),
                                    )
                                    .when(self.ingest_config.backup_root.is_some(), |row| {
                                        row.child(
                                            div()
                                                .id("btn-ingest-clear-backup")
                                                .text_xs()
                                                .text_color(rgb(TEXT_MUTED))
                                                .hover(|s| s.text_color(rgb(0xfca5a5)))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|app, _, _, cx| {
                                                    app.ingest_config.backup_root = None;
                                                    cx.notify();
                                                }))
                                                .child("Clear"),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .p_2()
                                    .rounded_sm()
                                    .bg(rgb(BG_INPUT))
                                    .border_1()
                                    .border_color(if self.ingest_config.backup_root.is_some() {
                                        rgb(ACCENT_GREEN)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex_1()
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_xs()
                                            .text_color(
                                                if self.ingest_config.backup_root.is_some() {
                                                    rgb(0x86efac)
                                                } else {
                                                    rgb(TEXT_MUTED)
                                                },
                                            )
                                            .child(backup_display),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .id("btn-ingest-pick-backup")
                                                    .px_2()
                                                    .py(px(2.0))
                                                    .rounded_sm()
                                                    .bg(rgb(BG_CARD))
                                                    .border_1()
                                                    .border_color(rgb(BORDER_SUBTLE))
                                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                    .text_xs()
                                                    .text_color(rgb(TEXT_PRIMARY))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|app, _, window, cx| {
                                                        app.pick_ingest_backup_root(window, cx);
                                                    }))
                                                    .child("Browse..."),
                                            )
                                            .child(
                                                div()
                                                    .id("btn-ingest-add-extra-backup")
                                                    .px_1p5()
                                                    .py(px(2.0))
                                                    .rounded_sm()
                                                    .bg(rgb(0x1d3528))
                                                    .border_1()
                                                    .border_color(rgb(ACCENT_GREEN))
                                                    .text_xs()
                                                    .text_color(rgb(0x86efac))
                                                    .cursor_pointer()
                                                    .tooltip(make_tooltip(
                                                        "Add an additional SHA-256 verified backup drive",
                                                    ))
                                                    .on_click(cx.listener(|_app, _, window, cx| {
                                                        let rx = cx.prompt_for_paths(PathPromptOptions {
                                                            files: false,
                                                            directories: true,
                                                            multiple: false,
                                                            prompt: Some("Add Extra Backup Destination Folder".into()),
                                                        });
                                                        cx.spawn_in(window, async move |this, cx| {
                                                            if let Ok(Ok(Some(paths))) = rx.await
                                                                && let Some(dir) = paths.into_iter().next()
                                                            {
                                                                let _ = this.update(cx, |app, cx| {
                                                                    if app.ingest_config.backup_root.is_none() {
                                                                        app.ingest_config.backup_root = Some(dir);
                                                                    } else if !app.ingest_config.extra_backup_roots.contains(&dir)
                                                                        && app.ingest_config.backup_root.as_ref() != Some(&dir)
                                                                    {
                                                                        app.ingest_config.extra_backup_roots.push(dir);
                                                                    }
                                                                    cx.notify();
                                                                });
                                                            }
                                                        })
                                                        .detach();
                                                    }))
                                                    .child("+"),
                                            ),
                                    ),
                            )
                            .when(!self.ingest_config.extra_backup_roots.is_empty(), |col| {
                                col.child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .gap_1()
                                        .children(
                                            self.ingest_config
                                                .extra_backup_roots
                                                .iter()
                                                .enumerate()
                                                .map(|(bi, dir)| {
                                                    let label = dir
                                                        .file_name()
                                                        .and_then(|s| s.to_str())
                                                        .unwrap_or("backup")
                                                        .to_string();
                                                    div()
                                                        .id(ElementId::Name(SharedString::from(
                                                            format!("ing-extra-bak-{bi}"),
                                                        )))
                                                        .px_1p5()
                                                        .py(px(1.5))
                                                        .rounded_sm()
                                                        .bg(rgb(0x162b21))
                                                        .border_1()
                                                        .border_color(rgb(ACCENT_GREEN))
                                                        .text_size(px(10.0))
                                                        .text_color(rgb(0x86efac))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(move |app, _, _, cx| {
                                                            if bi < app.ingest_config.extra_backup_roots.len() {
                                                                app.ingest_config.extra_backup_roots.remove(bi);
                                                                cx.notify();
                                                            }
                                                        }))
                                                        .child(format!("+ {label} ×"))
                                                }),
                                        ),
                                )
                            })
                            // Process variables on import toggle (PR #147, persisted)
                            .child(
                                div()
                                    .id("btn-ingest-process-vars")
                                    .mt_1()
                                    .px_2()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(if self.ingest_config.process_variables_on_import {
                                        rgb(0x1b2d42)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .border_1()
                                    .border_color(if self.ingest_config.process_variables_on_import {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .text_xs()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.ingest_config.process_variables_on_import =
                                            !app.ingest_config.process_variables_on_import;
                                        app.save_workspace_settings();
                                        cx.notify();
                                    }))
                                    .child(if self.ingest_config.process_variables_on_import {
                                        "✓ Process {variables} on import"
                                    } else {
                                        "☐ Process {variables} on import"
                                    }),
                            )
                            // Separate RAW/ & JPEG/ subfolders toggle
                            .child(
                                div()
                                    .id("btn-ingest-split-raw-jpeg")
                                    .px_2()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(if self.ingest_config.separate_raw_jpeg_subfolders {
                                        rgb(0x1b2d42)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .border_1()
                                    .border_color(if self.ingest_config.separate_raw_jpeg_subfolders {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .text_xs()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.ingest_config.separate_raw_jpeg_subfolders =
                                            !app.ingest_config.separate_raw_jpeg_subfolders;
                                        cx.notify();
                                    }))
                                    .child(if self.ingest_config.separate_raw_jpeg_subfolders {
                                        "✓ Separate RAW/ & JPEG/ subfolders"
                                    } else {
                                        "☐ Separate RAW/ & JPEG/ subfolders"
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .child("Subfolder Template (supports {date:...}, {event})"),
                            )
                            .child(self.render_text_box(
                                InputFieldId::IngestSubfolder,
                                &self.ingest_subfolder_buf,
                                "{date:YYYY-MM-DD}_{event}",
                                false,
                                cx,
                            ))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(format!("→ {}", resolved_dest.display())),
                            ),
                    )
                    // Rename on ingest
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .child("Rename Pattern (blank = keep original filename)"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap_1p5()
                                    .child(div().flex_1().child(self.render_text_box(
                                        InputFieldId::IngestRenamePattern,
                                        &self.ingest_rename_buf,
                                        "{dateCaptured:YYYYMMDD}_{seq:3}",
                                        false,
                                        cx,
                                    )))
                                    .child(div().w(px(58.0)).child(self.render_text_box(
                                        InputFieldId::IngestStartSeq,
                                        &self.ingest_start_seq_buf,
                                        "1",
                                        false,
                                        cx,
                                    ))),
                            )
                            .when_some(sample_rename_preview, |col, fname| {
                                col.child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(0x86efac))
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .child(format!("Sample file: {fname}")),
                                )
                            }),
                    )
                    // Options: Mode (Copy/Move), Recursive, Skip duplicates
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1p5()
                            .child(
                                div()
                                    .id("btn-ingest-mode")
                                    .px_2()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(rgb(BG_CARD))
                                    .border_1()
                                    .border_color(rgb(BORDER_SUBTLE))
                                    .text_xs()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.ingest_config.mode = match app.ingest_config.mode {
                                            IngestMode::Copy => IngestMode::Move,
                                            IngestMode::Move => IngestMode::Copy,
                                        };
                                        cx.notify();
                                    }))
                                    .child(format!("Mode: {}", self.ingest_config.mode.label())),
                            )
                            .child(
                                div()
                                    .id("btn-ingest-rec")
                                    .px_2()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(if self.ingest_config.recursive {
                                        rgb(0x1f3254)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .border_1()
                                    .border_color(if self.ingest_config.recursive {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .text_xs()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.ingest_config.recursive = !app.ingest_config.recursive;
                                        if !app.ingest_config.source_dir.as_os_str().is_empty() {
                                            let d = app.ingest_config.source_dir.clone();
                                            app.set_ingest_source(d, window, cx);
                                        } else {
                                            cx.notify();
                                        }
                                    }))
                                    .child("Recursive"),
                            )
                            .child(
                                div()
                                    .id("btn-ingest-dedup")
                                    .px_2()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(if self.ingest_config.skip_duplicates {
                                        rgb(0x1f3254)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .border_1()
                                    .border_color(if self.ingest_config.skip_duplicates {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .text_xs()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.ingest_config.skip_duplicates =
                                            !app.ingest_config.skip_duplicates;
                                        cx.notify();
                                    }))
                                    .child("Skip Duplicates"),
                            )
                            .child(
                                div()
                                    .id("btn-ingest-sha256")
                                    .px_2()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(if self.ingest_config.verify_checksum {
                                        rgb(0x1f3b2c)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .border_1()
                                    .border_color(if self.ingest_config.verify_checksum {
                                        rgb(ACCENT_GREEN)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .text_xs()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.ingest_config.verify_checksum =
                                            !app.ingest_config.verify_checksum;
                                        cx.notify();
                                    }))
                                    .child("SHA-256 Verify"),
                            )
                            .child(
                                div()
                                    .id("btn-ingest-post-faces")
                                    .px_2()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(if self.ingest_config.scan_faces_after_import {
                                        rgb(0x1f3254)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .border_1()
                                    .border_color(if self.ingest_config.scan_faces_after_import {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .text_xs()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .cursor_pointer()
                                    .tooltip(make_tooltip(self.ingest_face_scan_help_text()))
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.ingest_config.scan_faces_after_import =
                                            !app.ingest_config.scan_faces_after_import;
                                        cx.notify();
                                    }))
                                    .child("Post-Import: Scan Faces"),
                            )
                            .child(
                                div()
                                    .id("btn-ingest-post-autodraft")
                                    .px_2()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(if self.ingest_config.auto_draft_after_import {
                                        rgb(0x1f3254)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .border_1()
                                    .border_color(if self.ingest_config.auto_draft_after_import {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .text_xs()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.ingest_config.auto_draft_after_import =
                                            !app.ingest_config.auto_draft_after_import;
                                        cx.notify();
                                    }))
                                    .child("Post-Import: Auto Draft"),
                            ),
                    )
                    // Reuse existing same-date destination folders (matches today's YYYY-MM-DD prefix)
                    .when_some(
                        {
                            let today = chrono::Local::now().format("%Y-%m-%d").to_string();
                            let matches =
                                find_matching_date_folders(&self.ingest_config.dest_root, &today);
                            if matches.is_empty() {
                                None
                            } else {
                                Some(matches)
                            }
                        },
                        |panel, matches| {
                            panel.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .child("Reuse Existing Same-Date Folder"),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .gap_1()
                                            .children(matches.into_iter().take(6).enumerate().map(
                                                |(i, dir)| {
                                                    let name = dir
                                                        .file_name()
                                                        .and_then(|s| s.to_str())
                                                        .unwrap_or("")
                                                        .to_string();
                                                    let name_click = name.clone();
                                                    div()
                                                        .id(ElementId::Name(SharedString::from(
                                                            format!("ing-reuse-dir-{i}"),
                                                        )))
                                                        .px_2()
                                                        .py(px(3.0))
                                                        .rounded_sm()
                                                        .bg(rgb(BG_CARD))
                                                        .border_1()
                                                        .border_color(rgb(BORDER_SUBTLE))
                                                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                        .text_xs()
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(
                                                            move |app, _, _, cx| {
                                                                app.ingest_subfolder_buf
                                                                    .set_value(name_click.clone());
                                                                app.ingest_config
                                                                    .subfolder_pattern =
                                                                    name_click.clone();
                                                                cx.notify();
                                                            },
                                                        ))
                                                        .child(name)
                                                },
                                            )),
                                    ),
                            )
                        },
                    )
                    // These options become SwiftUI's last-used import options; say so while iCloud
                    // preference sync keeps them in this app (D6).
                    .children(
                        crate::swift_settings::shadow_note(crate::swift_transfer_prefs::REMEMBERED_IMPORT_KEYS)
                            .map(|note| {
                                div()
                                    .text_size(px(10.5))
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(format!("☁︎ {note}"))
                            }),
                    )
                    // Metadata template to stamp on ingest
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .child("Apply Metadata Template on Ingest"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_1()
                                    .child(
                                        div()
                                            .id("ing-tpl-none")
                                            .px_2()
                                            .py(px(3.0))
                                            .rounded_sm()
                                            .text_xs()
                                            .cursor_pointer()
                                            .bg(if current_tpl.is_none() {
                                                rgb(0x1f3254)
                                            } else {
                                                rgb(BG_CARD)
                                            })
                                            .border_1()
                                            .border_color(if current_tpl.is_none() {
                                                rgb(ACCENT_BLUE)
                                            } else {
                                                rgb(BORDER_SUBTLE)
                                            })
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .on_click(cx.listener(|app, _, _, cx| {
                                                app.ingest_config.template_name = None;
                                                cx.notify();
                                            }))
                                            .child("None"),
                                    )
                                    .children(self.templates.iter().enumerate().map(|(i, tpl)| {
                                        let active =
                                            current_tpl.as_deref() == Some(tpl.name.as_str());
                                        let name = tpl.name.clone();
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "ing-tpl-{i}"
                                            ))))
                                            .px_2()
                                            .py(px(3.0))
                                            .rounded_sm()
                                            .text_xs()
                                            .cursor_pointer()
                                            .bg(if active {
                                                rgb(0x1f3254)
                                            } else {
                                                rgb(BG_CARD)
                                            })
                                            .border_1()
                                            .border_color(if active {
                                                rgb(ACCENT_BLUE)
                                            } else {
                                                rgb(BORDER_SUBTLE)
                                            })
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                app.ingest_config.template_name =
                                                    Some(name.clone());
                                                cx.notify();
                                            }))
                                            .child(tpl.name.clone())
                                    })),
                            ),
                    )
                    // Execute CTA
                    .child(
                        div()
                            .id("btn-exec-ingest")
                            .mt_2()
                            .py_2()
                            .rounded_sm()
                            .bg(if src_count > 0 && !self.is_ingesting {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(BG_CARD)
                            })
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(if src_count > 0 && !self.is_ingesting {
                                rgb(0xffffff)
                            } else {
                                rgb(TEXT_MUTED)
                            })
                            .flex()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.execute_ingest(window, cx);
                            }))
                            .child(if self.is_ingesting {
                                "Ingesting...".to_string()
                            } else if src_count > 0 {
                                format!(
                                    "{} {src_count} Photo(s) & Open Folder",
                                    if self.ingest_config.mode == IngestMode::Copy {
                                        "Copy"
                                    } else {
                                        "Move"
                                    }
                                )
                            } else {
                                "Select Source Folder to Ingest".to_string()
                            }),
                    )
                    .into_any_element()
    }
}
