use super::*;

impl SettingsWindow {
    // Tab 1: General
    // -----------------------------------------------------------------------

    pub(super) fn render_general_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let app_ref = self.app.read(cx);
        let thumb_fill = app_ref.thumb_fill;
        let show_filename = app_ref.show_filename;
        let show_format_badge = app_ref.show_format_badge;
        let browser_always_show_subfolders = app_ref.browser_always_show_subfolders;
        let pair_raw_jpeg = app_ref.pair_raw_jpeg;
        let auto_advance = app_ref.auto_advance;
        let auto_save_metadata = app_ref.auto_save_metadata;
        let show_sidebar = app_ref.show_sidebar;
        let show_inspector = app_ref.show_inspector;
        let show_face_bar = app_ref.show_face_bar;
        let reopen_last = app_ref.reopen_last_folder;
        let sort_field = app_ref.sort_field;
        let sort_asc = app_ref.sort_ascending;
        let config_dir_str = app_config_dir().to_string_lossy().to_string();

        div()
            .flex()
            .flex_col()
            .gap_4()
            .when(self.active_tab == SettingsTab::General, |d| {
                d.child(self.render_language_card(cx))
            })
            // Browser & Thumbnails
            .when(self.active_tab == SettingsTab::General, |d| d.child(
                self.render_synced_group_card(
                    tr!("Browser Grid & Thumbnails"),
                    &[crate::swift_settings::keys::BROWSER_ALWAYS_SHOW_SUBFOLDERS],
                ).child(
                    Self::card_body()
                        .child(self.render_toggle_row(
                            "set-thumb-fill",
                            tr!("Crop Thumbnails to Fill Square"),
                            tr!("Fill grid cells edge-to-edge instead of preserving full aspect ratio"),
                            thumb_fill,
                            |win, cx| {
                                win.app.update(cx, |a, cx| {
                                    a.thumb_fill = !a.thumb_fill;
                                    a.save_workspace_settings();
                                    cx.notify();
                                });
                            },
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "set-show-filename",
                            tr!("Show Filenames Below Thumbnails"),
                            tr!("Display file names under each card in Browser Grid"),
                            show_filename,
                            |win, cx| {
                                win.app.update(cx, |a, cx| {
                                    a.show_filename = !a.show_filename;
                                    a.save_workspace_settings();
                                    cx.notify();
                                });
                            },
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "set-show-fmt",
                            tr!("Show Format Badge (CR3 / NEF / JPG)"),
                            tr!("Show subtle file format pill on thumbnail corners"),
                            show_format_badge,
                            |win, cx| {
                                win.app.update(cx, |a, cx| {
                                    a.show_format_badge = !a.show_format_badge;
                                    a.save_workspace_settings();
                                    cx.notify();
                                });
                            },
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "set-always-show-subfolders",
                            tr!("Always Show Sub-folders in Browser"),
                            tr!("Show a sub-folder strip above the image grid whenever the open folder contains sub-folders (when off, sub-folders are still suggested whenever a folder has no images)"),
                            browser_always_show_subfolders,
                            |win, cx| {
                                win.app.update(cx, |a, cx| {
                                    a.browser_always_show_subfolders =
                                        !a.browser_always_show_subfolders;
                                    a.save_workspace_settings();
                                    cx.notify();
                                });
                            },
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "set-pair-raw",
                            tr!("Pair RAW + JPEG Files"),
                            tr!("Stack matching RAW and JPEG captures into one grid item"),
                            pair_raw_jpeg,
                            |win, cx| {
                                win.app.update(cx, |a, cx| {
                                    a.pair_raw_jpeg = !a.pair_raw_jpeg;
                                    a.save_workspace_settings();
                                    cx.notify();
                                });
                            },
                            cx,
                        )),
                ),
            ))
            // Culling & Workflow
            .when(self.active_tab == SettingsTab::General, |d| d.child(
                self.render_synced_group_card(
                    tr!("Culling & Metadata Workflow"),
                    &[
                        crate::swift_settings::keys::THUMBNAIL_SORT_ORDER,
                        crate::swift_settings::keys::THUMBNAIL_SORT_REVERSED,
                    ],
                ).child(
                    Self::card_body()
                        .child(self.render_toggle_row(
                            "set-auto-adv",
                            tr!("Auto-Advance After Rating or Labeling"),
                            tr!("Automatically move to the next photo after pressing 0–9 (Photo Mechanic style)"),
                            auto_advance,
                            |win, cx| {
                                win.app.update(cx, |a, cx| {
                                    a.auto_advance = !a.auto_advance;
                                    a.save_workspace_settings();
                                    cx.notify();
                                });
                            },
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "set-auto-save",
                            tr!("Auto-Save Metadata When Switching Photos"),
                            tr!("Persist modified IPTC/XMP fields automatically when selecting another photo"),
                            auto_save_metadata,
                            |win, cx| {
                                win.app.update(cx, |a, cx| {
                                    a.auto_save_metadata = !a.auto_save_metadata;
                                    a.save_workspace_settings();
                                    cx.notify();
                                });
                            },
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(
                            div()
                                .py_2()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .child(tr!("Default Sort Order")),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(rgb(TEXT_MUTED))
                                                .child(tr!("Controls how newly opened folders are sorted")),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .children(
                                            [
                                                SortField::Name,
                                                SortField::Date,
                                                SortField::DateAdded,
                                                SortField::Rating,
                                                SortField::Size,
                                            ]
                                            .into_iter()
                                            .map(|sf| {
                                                let active = sort_field == sf;
                                                div()
                                                    .id(ElementId::Name(SharedString::from(
                                                        format!("set-sf-{sf:?}"),
                                                    )))
                                                    .px_2()
                                                    .py(px(3.0))
                                                    .rounded_sm()
                                                    .bg(if active {
                                                        rgb(ACCENT_BLUE)
                                                    } else {
                                                        rgb(BG_CARD)
                                                    })
                                                    .hover(|s| {
                                                        s.bg(if active {
                                                            rgb(ACCENT_BLUE)
                                                        } else {
                                                            rgb(BG_CARD_HOVER)
                                                        })
                                                    })
                                                    .text_size(px(11.0))
                                                    .text_color(if active {
                                                        rgb(0xffffff)
                                                    } else {
                                                        rgb(TEXT_SECONDARY)
                                                    })
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |win, _, _, cx| {
                                                        win.app.update(cx, |a, cx| {
                                                            a.sort_field = sf;
                                                            a.save_workspace_settings();
                                                            cx.notify();
                                                        });
                                                    }))
                                                    .child(tr(sf.label()))
                                            }),
                                        )
                                        .child(
                                            div()
                                                .id("set-sort-dir")
                                                .px_2()
                                                .py(px(3.0))
                                                .rounded_sm()
                                                .bg(rgb(BG_CARD))
                                                .border_1()
                                                .border_color(rgb(BORDER_HAIRLINE))
                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                .text_size(px(11.0))
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|win, _, _, cx| {
                                                    win.app.update(cx, |a, cx| {
                                                        a.sort_ascending = !a.sort_ascending;
                                                        a.save_workspace_settings();
                                                        cx.notify();
                                                    });
                                                }))
                                                .child(if sort_asc { tr!("↑ Asc") } else { tr!("↓ Desc") }),
                                        ),
                                ),
                        ),
                ),
            ))
            // Panels & Startup
            .when(self.active_tab == SettingsTab::General, |d| d.child(
                self.render_group_card(tr!("Panels & Storage")).child(
                    Self::card_body()
                        .child(self.render_toggle_row(
                            "set-reopen-last",
                            tr!("Reopen Last Folder on Launch"),
                            tr!("Automatically load your most recent shoot directory when launching"),
                            reopen_last,
                            |win, cx| {
                                win.app.update(cx, |a, cx| {
                                    a.reopen_last_folder = !a.reopen_last_folder;
                                    a.save_workspace_settings();
                                    cx.notify();
                                });
                            },
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "set-show-sidebar",
                            tr!("Show Left Sidebar"),
                            tr!("Favorites, mounted volumes, activity monitor, and live scopes"),
                            show_sidebar,
                            |win, cx| {
                                win.app.update(cx, |a, cx| {
                                    a.show_sidebar = !a.show_sidebar;
                                    a.save_workspace_settings();
                                    cx.notify();
                                });
                            },
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "set-show-inspector",
                            tr!("Show Right Inspector"),
                            tr!("IPTC/XMP Metadata Inspector in Browser/Loupe and Develop sliders in Edit"),
                            show_inspector,
                            |win, cx| {
                                win.app.update(cx, |a, cx| {
                                    a.show_inspector = !a.show_inspector;
                                    a.save_workspace_settings();
                                    cx.notify();
                                });
                            },
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "set-show-face-bar",
                            tr!("Show Face Strip Above Browser Grid"),
                            tr!("Quick horizontal face group bar with inline naming and filtering"),
                            show_face_bar,
                            |win, cx| {
                                win.app.update(cx, |a, cx| {
                                    a.show_face_bar = !a.show_face_bar;
                                    a.save_workspace_settings();
                                    cx.notify();
                                });
                            },
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(
                            div()
                                .py_2()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .child(tr!("Configuration & Library Folder")),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(rgb(TEXT_MUTED))
                                                .overflow_hidden()
                                                .whitespace_nowrap()
                                                .child(config_dir_str),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("set-open-cfg")
                                        .px_2p5()
                                        .py_1()
                                        .rounded_md()
                                        .bg(rgb(BG_CARD))
                                        .border_1()
                                        .border_color(rgb(BORDER_HAIRLINE))
                                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                        .text_xs()
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|win, _, _, cx| {
                                            let dir = app_config_dir();
                                            let _ = std::fs::create_dir_all(&dir);
                                            #[cfg(target_os = "macos")]
                                            let _ = std::process::Command::new("open").arg(&dir).spawn();
                                            #[cfg(target_os = "linux")]
                                            let _ = std::process::Command::new("xdg-open").arg(&dir).spawn();
                                            win.set_banner(true, tr!("Opened configuration directory"));
                                            cx.notify();
                                        }))
                                        .child(tr!("Reveal Folder")),
                                ),
                        ),
                ),
            ))
            // Develop RAW Decode Default & Voice Transcription
            .when(self.active_tab == SettingsTab::RawDecoding, |d| d.child({
                let (def_raw_prof, auto_wav) = {
                    let a = self.app.read(cx);
                    (a.default_raw_decode_profile, a.whisper_auto_associate_wav)
                };
                self.render_synced_group_card(
                    tr!("Develop RAW & Voice Memos"),
                    &[crate::swift_settings::keys::RAW_DECODE_PROFILE],
                ).child(
                    Self::card_body()
                        .child(
                            div()
                                .py_2()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .child(
                                    div()
                                        .flex_1()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .child(tr!("Default RAW Decode Profile")),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(rgb(TEXT_MUTED))
                                                .child(tr!("Applied when a photo has no per-image RAW override (aaphoto:RAWDecodeProfile)")),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .gap_1()
                                        .children(crate::edits::RawDecodeProfile::ALL.into_iter().map(|prof| {
                                            let active = def_raw_prof == prof;
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "set-raw-prof-{prof:?}"
                                                ))))
                                                .px_2()
                                                .py(px(3.0))
                                                .rounded_sm()
                                                .bg(if active { rgb(ACCENT_BLUE) } else { rgb(BG_CARD) })
                                                .text_size(px(11.0))
                                                .text_color(if active { rgb(0xffffff) } else { rgb(TEXT_SECONDARY) })
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |win, _, _, cx| {
                                                    win.app.update(cx, |a, cx| {
                                                        a.default_raw_decode_profile = prof;
                                                        a.save_workspace_settings();
                                                        cx.notify();
                                                    });
                                                }))
                                                .child(tr(prof.label()))
                                        })),
                                ),
                        )
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "set-auto-wav",
                            tr!("Auto-Discover Same-Stem WAV Voice Memos"),
                            tr!("Surface same-stem .WAV companions in the Inspector with SHA-256 verification and playback"),
                            auto_wav,
                            |win, cx| {
                                win.app.update(cx, |a, cx| {
                                    a.whisper_auto_associate_wav = !a.whisper_auto_associate_wav;
                                    a.save_workspace_settings();
                                    cx.notify();
                                });
                            },
                            cx,
                        )),
                )
            }))
            // Local MCP Automation Server, Staged Plans Review & Operation History
            .when(self.active_tab == SettingsTab::Automation, |d| d.child({
                let store = crate::mcp::load_patch_plan_store();
                let wf_store = crate::mcp::load_workflow_plans();
                let op_reg = crate::mcp::load_operation_registry();
                let pending_count = store
                    .plans
                    .iter()
                    .filter(|p| p.status == crate::mcp::PatchPlanStatus::PendingReview)
                    .count();
                let mut wf_rows: Vec<(String, &'static str, String, crate::mcp::PatchPlanStatus)> =
                    Vec::new();
                for p in &wf_store.auto_draft_plans {
                    wf_rows.push((p.id.clone(), tr!("Auto Draft"), p.title.clone(), p.status));
                }
                for p in &wf_store.ingest_plans {
                    wf_rows.push((p.id.clone(), tr!("Ingest"), p.title.clone(), p.status));
                }
                for p in &wf_store.export_plans {
                    wf_rows.push((p.id.clone(), tr!("Export"), p.title.clone(), p.status));
                }
                for p in &wf_store.voice_transcription_plans {
                    wf_rows.push((p.id.clone(), tr!("Voice"), p.title.clone(), p.status));
                }
                let pending_wf = wf_rows
                    .iter()
                    .filter(|(_, _, _, st)| *st == crate::mcp::PatchPlanStatus::PendingReview)
                    .count();

                self.render_group_card(tr!("Local MCP Automation (photo-agent-mcp)")).child(
                    Self::card_body()
                        .child(
                            div()
                                .py_2()
                                .flex()
                                .flex_col()
                                .gap_1p5()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(TEXT_SECONDARY))
                                        .child(tr!(
                                            "Stdio MCP server `photo-agent-mcp` · %lld IPTC plan(s) & %lld workflow plan(s) pending review",
                                            pending_count,
                                            pending_wf
                                        )),
                                )
                                .children(store.plans.into_iter().take(5).map(|plan| {
                                    let pid_ok = plan.id.clone();
                                    let pid_rej = plan.id.clone();
                                    let pid_exec = plan.id.clone();
                                    let is_pending =
                                        plan.status == crate::mcp::PatchPlanStatus::PendingReview;
                                    let is_approved =
                                        plan.status == crate::mcp::PatchPlanStatus::Approved;
                                    div()
                                        .p_2()
                                        .rounded_sm()
                                        .bg(rgb(BG_CARD))
                                        .border_1()
                                        .border_color(rgb(BORDER_HAIRLINE))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .child(tr!(
                                                            "IPTC: %@ (%lld item(s))",
                                                            plan.title,
                                                            plan.items.len()
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(10.0))
                                                        .text_color(rgb(TEXT_MUTED))
                                                        .child(format!(
                                                            "{}{}",
                                                            tr!("Status: %@", format!("{:?}", plan.status)),
                                                            plan.execution_summary
                                                                .as_deref()
                                                                .map(|s| format!(" · {s}"))
                                                                .unwrap_or_default()
                                                        )),
                                                ),
                                        )
                                        .when(is_pending, |r| {
                                            r.child(
                                                div()
                                                    .flex()
                                                    .gap_1()
                                                    .child(
                                                        div()
                                                            .id(ElementId::Name(SharedString::from(
                                                                format!("mcp-approve-{}", pid_ok),
                                                            )))
                                                            .px_2()
                                                            .py(px(2.0))
                                                            .rounded_sm()
                                                            .bg(rgb(ACCENT_GREEN))
                                                            .text_size(px(10.5))
                                                            .text_color(rgb(0xffffff))
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(move |win, _, _, cx| {
                                                                let _ = crate::mcp::review_patch_plan_in(
                                                                    &crate::mcp::automation_dir(),
                                                                    &pid_ok,
                                                                    true,
                                                                );
                                                                win.set_banner(true, tr!("Approved MCP IPTC patch plan"));
                                                                cx.notify();
                                                            }))
                                                            .child(tr!("Approve")),
                                                    )
                                                    .child(
                                                        div()
                                                            .id(ElementId::Name(SharedString::from(
                                                                format!("mcp-reject-{}", pid_rej),
                                                            )))
                                                            .px_2()
                                                            .py(px(2.0))
                                                            .rounded_sm()
                                                            .bg(rgb(ACCENT_RED))
                                                            .text_size(px(10.5))
                                                            .text_color(rgb(0xffffff))
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(move |win, _, _, cx| {
                                                                let _ = crate::mcp::review_patch_plan_in(
                                                                    &crate::mcp::automation_dir(),
                                                                    &pid_rej,
                                                                    false,
                                                                );
                                                                win.set_banner(true, tr!("Rejected MCP IPTC patch plan"));
                                                                cx.notify();
                                                            }))
                                                            .child(tr!("Reject")),
                                                    ),
                                            )
                                        })
                                        .when(is_approved, |r| {
                                            r.child(
                                                div()
                                                    .id(ElementId::Name(SharedString::from(
                                                        format!("mcp-exec-{}", pid_exec),
                                                    )))
                                                    .px_2()
                                                    .py(px(2.0))
                                                    .rounded_sm()
                                                    .bg(rgb(ACCENT_BLUE))
                                                    .text_size(px(10.5))
                                                    .text_color(rgb(0xffffff))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |win, _, _, cx| {
                                                        match crate::mcp_patch_apply::execute_iptc_patch_plan_in(
                                                            &crate::mcp::automation_dir(),
                                                            &pid_exec,
                                                        ) {
                                                            Ok(done) => win.set_banner(
                                                                true,
                                                                done.execution_summary.unwrap_or_else(|| {
                                                                    tr!("Executed approved IPTC patch plan")
                                                                        .to_string()
                                                                }),
                                                            ),
                                                            Err(e) => win.set_banner(
                                                                false,
                                                                tr!("Execute failed: %@", e),
                                                            ),
                                                        }
                                                        cx.notify();
                                                    }))
                                                    .child(tr!("Execute")),
                                            )
                                        })
                                }))
                                // Workflow Plans Review (Auto Draft, Ingest, Export, Voice)
                                .children(wf_rows.into_iter().take(6).map(|(wid, kind, title, status)| {
                                    let wid_ok = wid.clone();
                                    let wid_rej = wid.clone();
                                    let is_pending =
                                        status == crate::mcp::PatchPlanStatus::PendingReview;
                                    div()
                                        .p_2()
                                        .rounded_sm()
                                        .bg(rgb(BG_CARD))
                                        .border_1()
                                        .border_color(rgb(BORDER_HAIRLINE))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .child(format!("{kind}: {title}")),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(10.0))
                                                        .text_color(rgb(TEXT_MUTED))
                                                        .child(tr!("Status: %@", format!("{status:?}"))),
                                                ),
                                        )
                                        .when(is_pending, |r| {
                                            r.child(
                                                div()
                                                    .flex()
                                                    .gap_1()
                                                    .child(
                                                        div()
                                                            .id(ElementId::Name(SharedString::from(
                                                                format!("mcp-wf-ok-{}", wid_ok),
                                                            )))
                                                            .px_2()
                                                            .py(px(2.0))
                                                            .rounded_sm()
                                                            .bg(rgb(ACCENT_GREEN))
                                                            .text_size(px(10.5))
                                                            .text_color(rgb(0xffffff))
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(move |win, _, _, cx| {
                                                                let _ = crate::mcp::review_workflow_plan_in(
                                                                    &crate::mcp::automation_dir(),
                                                                    &wid_ok,
                                                                    true,
                                                                );
                                                                win.set_banner(true, tr!("Approved MCP workflow plan"));
                                                                cx.notify();
                                                            }))
                                                            .child(tr!("Approve")),
                                                    )
                                                    .child(
                                                        div()
                                                            .id(ElementId::Name(SharedString::from(
                                                                format!("mcp-wf-rej-{}", wid_rej),
                                                            )))
                                                            .px_2()
                                                            .py(px(2.0))
                                                            .rounded_sm()
                                                            .bg(rgb(ACCENT_RED))
                                                            .text_size(px(10.5))
                                                            .text_color(rgb(0xffffff))
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(move |win, _, _, cx| {
                                                                let _ = crate::mcp::review_workflow_plan_in(
                                                                    &crate::mcp::automation_dir(),
                                                                    &wid_rej,
                                                                    false,
                                                                );
                                                                win.set_banner(true, tr!("Rejected MCP workflow plan"));
                                                                cx.notify();
                                                            }))
                                                            .child(tr!("Reject")),
                                                    ),
                                            )
                                        })
                                }))
                                // Recent Automation Operations History with cooperative Cancel
                                .when(!op_reg.operations.is_empty(), |col| {
                                    col.child(
                                        div()
                                            .mt_1()
                                            .text_size(px(10.5))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(tr!("Recent Automation Operations")),
                                    )
                                    .children(op_reg.operations.into_iter().take(5).map(|op| {
                                        let oid = op.id.clone();
                                        let cancellable = !op.cancellation_requested
                                            && matches!(
                                                op.outcome.as_str(),
                                                "pending_review" | "running"
                                            );
                                        div()
                                            .px_2()
                                            .py(px(4.0))
                                            .rounded_sm()
                                            .bg(rgb(BG_CARD))
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .text_size(px(10.0))
                                                    .text_color(rgb(TEXT_SECONDARY))
                                                    .child(format!(
                                                        "{} · {} ({})",
                                                        op.tool_name, op.summary, op.outcome
                                                    )),
                                            )
                                            .when(cancellable, |row| {
                                                row.child(
                                                    div()
                                                        .id(ElementId::Name(SharedString::from(
                                                            format!("mcp-op-cancel-{}", oid),
                                                        )))
                                                        .px_1p5()
                                                        .py(px(1.5))
                                                        .rounded_sm()
                                                        .bg(rgb(0x3b1d20))
                                                        .text_size(px(9.5))
                                                        .text_color(rgb(0xfca5a5))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(
                                                            move |win, _, _, cx| {
                                                                let _ =
                                                                    crate::mcp::cancel_operation_in(
                                                                        &crate::mcp::automation_dir(),
                                                                        &oid,
                                                                    );
                                                                win.set_banner(
                                                                    true,
                                                                    tr!("Requested operation cancellation"),
                                                                );
                                                                cx.notify();
                                                            },
                                                        ))
                                                        .child(tr!("Cancel")),
                                                )
                                            })
                                    }))
                                }),
                        ),
                )
            }))
    }

    // -----------------------------------------------------------------------
    // Tab 2: Metadata Defaults & Custom Variables
    // -----------------------------------------------------------------------

    pub(super) fn render_metadata_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active_subtab = self.metadata_subtab;
        div()
            .flex()
            .flex_col()
            .gap_4()
            // Segmented subtab bar: General | Metadata Fields
            .child(
                div()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .p(px(2.0))
                            .rounded_md()
                            .bg(rgb(BG_GROUP))
                            .border_1()
                            .border_color(rgb(BORDER_HAIRLINE))
                            .gap(px(2.0))
                            .children(MetadataSettingsSubtab::ALL.into_iter().map(|st| {
                                let active = active_subtab == st;
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "meta-subtab-{st:?}"
                                    ))))
                                    .px_4()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(if active { rgb(ACCENT_BLUE) } else { rgb(BG_GROUP) })
                                    .hover(|s| {
                                        s.bg(if active {
                                            rgb(ACCENT_BLUE)
                                        } else {
                                            rgb(BG_CARD_HOVER)
                                        })
                                    })
                                    .text_xs()
                                    .font_weight(if active {
                                        gpui::FontWeight::SEMIBOLD
                                    } else {
                                        gpui::FontWeight::MEDIUM
                                    })
                                    .text_color(if active {
                                        rgb(0xffffff)
                                    } else {
                                        rgb(TEXT_SECONDARY)
                                    })
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |win, _, _, cx| {
                                        win.metadata_subtab = st;
                                        cx.notify();
                                    }))
                                    .child(st.title())
                            })),
                    ),
            )
            .child(match active_subtab {
                MetadataSettingsSubtab::General => {
                    self.render_metadata_general_subtab(cx).into_any_element()
                }
                MetadataSettingsSubtab::Fields => {
                    self.render_metadata_fields_subtab(cx).into_any_element()
                }
                MetadataSettingsSubtab::Variables => {
                    self.render_metadata_variables_subtab(cx).into_any_element()
                }
            })
    }

    fn render_metadata_fields_subtab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (
            show_ed_extra,
            show_contact,
            show_loc_created,
            show_loc_shown,
            ordered_fields,
            requirements,
            headline_min,
            desc_min,
        ) = {
            let a = self.app.read(cx);
            (
                a.show_inspector_editorial_extra,
                a.show_inspector_contact,
                a.show_inspector_loc_created,
                a.show_inspector_loc_shown,
                a.metadata_field_order.clone(),
                a.metadata_field_requirements.clone(),
                a.headline_min_len,
                a.description_min_len,
            )
        };
        let field_count = ordered_fields.len();

        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                self.render_synced_group_card(
                    tr!("Visible Metadata Inspector Groups"),
                    &[crate::swift_settings::keys::HIDDEN_STRUCTURED_EDITORIAL_SECTIONS],
                )
                    .child(
                        Self::card_body().child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap_2()
                                .py_1()
                                .children(
                                    [
                                        ("vis-ed-extra", tr!("Editorial & Wire Details"), show_ed_extra, 0u8),
                                        ("vis-contact", tr!("Creator Contact Info"), show_contact, 1u8),
                                        ("vis-loc-created", tr!("Location Created"), show_loc_created, 2u8),
                                        ("vis-loc-shown", tr!("Location Shown"), show_loc_shown, 3u8),
                                    ]
                                    .into_iter()
                                    .map(|(id, label, on, which)| {
                                        div()
                                            .id(id)
                                            .px_2p5()
                                            .py_1()
                                            .rounded_md()
                                            .bg(if on { rgb(ACCENT_BLUE_DIM) } else { rgb(BG_CARD) })
                                            .border_1()
                                            .border_color(if on {
                                                rgb(ACCENT_BLUE)
                                            } else {
                                                rgb(BORDER_HAIRLINE)
                                            })
                                            .text_xs()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.app.update(cx, |a, cx| {
                                                    match which {
                                                        0 => a.show_inspector_editorial_extra = !a.show_inspector_editorial_extra,
                                                        1 => a.show_inspector_contact = !a.show_inspector_contact,
                                                        2 => a.show_inspector_loc_created = !a.show_inspector_loc_created,
                                                        _ => a.show_inspector_loc_shown = !a.show_inspector_loc_shown,
                                                    }
                                                    a.save_workspace_settings();
                                                    cx.notify();
                                                });
                                                cx.notify();
                                            }))
                                            .child(if on {
                                                format!("✓ {}", tr(label))
                                            } else {
                                                tr(label).to_string()
                                            })
                                    }),
                                ),
                        ),
                    ),
            )
            .child(
                self.render_synced_group_card(
                    tr!("Metadata Fields — Order, Visibility & Requirements"),
                    &[
                        crate::swift_settings::keys::IPTC_METADATA_FIELD_ORDER,
                        crate::swift_settings::keys::METADATA_REQUIREMENT_LEVELS,
                        crate::swift_settings::keys::METADATA_MINIMUM_LENGTHS,
                    ],
                )
                    .child(
                        Self::card_body()
                            .gap_1()
                            .child(
                                div()
                                    .pb_1()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(tr!("Reorder IPTC fields and set Optional / Recommended / Required severity.")),
                                    )
                                    .child(
                                        div()
                                            .id("meta-fields-reset")
                                            .px_2()
                                            .py(px(3.0))
                                            .rounded_sm()
                                            .bg(rgb(BG_CARD))
                                            .border_1()
                                            .border_color(rgb(BORDER_HAIRLINE))
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .text_size(px(10.5))
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|win, _, _, cx| {
                                                win.app.update(cx, |a, cx| {
                                                    a.metadata_field_order =
                                                        MetadataFieldId::DEFAULT_ORDER.to_vec();
                                                    a.metadata_field_requirements.clear();
                                                    a.headline_min_len = 0;
                                                    a.description_min_len = 0;
                                                    a.save_workspace_settings();
                                                    cx.notify();
                                                });
                                                win.set_banner(true, tr!("Reset Metadata Fields layout to defaults"));
                                                cx.notify();
                                            }))
                                            .child(tr!("Reset Layout to Defaults")),
                                    ),
                            )
                            .children(ordered_fields.iter().copied().enumerate().map(|(idx, field)| {
                                let key = format!("{field:?}");
                                let level = requirements
                                    .get(&key)
                                    .copied()
                                    .unwrap_or(MetadataRequirementLevel::Optional);
                                let prev_target = if idx > 0 { Some(ordered_fields[idx - 1]) } else { None };
                                let next_target = ordered_fields.get(idx + 1).copied();
                                let lvl_bg = match level {
                                    MetadataRequirementLevel::Optional => BG_CARD,
                                    MetadataRequirementLevel::Recommended => 0x3b2c12,
                                    MetadataRequirementLevel::Required => 0x3d1c22,
                                };
                                let lvl_fg = match level {
                                    MetadataRequirementLevel::Optional => TEXT_SECONDARY,
                                    MetadataRequirementLevel::Recommended => 0xfcd34d,
                                    MetadataRequirementLevel::Required => 0xfca5a5,
                                };
                                div()
                                    .px_2()
                                    .py(px(4.5))
                                    .rounded_sm()
                                    .bg(rgb(BG_CARD))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child(tr(field.display_name())),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .child(
                                                div()
                                                    .id(ElementId::Name(SharedString::from(format!(
                                                        "mf-req-{field:?}"
                                                    ))))
                                                    .px_2()
                                                    .py(px(2.0))
                                                    .rounded_sm()
                                                    .bg(rgb(lvl_bg))
                                                    .border_1()
                                                    .border_color(rgb(BORDER_HAIRLINE))
                                                    .text_size(px(10.5))
                                                    .text_color(rgb(lvl_fg))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |win, _, _, cx| {
                                                        let next = level.next();
                                                        let k = format!("{field:?}");
                                                        win.app.update(cx, |a, cx| {
                                                            if next == MetadataRequirementLevel::Optional {
                                                                a.metadata_field_requirements.remove(&k);
                                                            } else {
                                                                a.metadata_field_requirements.insert(k, next);
                                                            }
                                                            a.save_workspace_settings();
                                                            cx.notify();
                                                        });
                                                    }))
                                                    .child(tr(level.label())),
                                            )
                                            .child(
                                                div()
                                                    .id(ElementId::Name(SharedString::from(format!(
                                                        "mf-up-{field:?}"
                                                    ))))
                                                    .px_1p5()
                                                    .py(px(2.0))
                                                    .rounded_sm()
                                                    .bg(rgb(BG_GROUP))
                                                    .text_size(px(10.0))
                                                    .text_color(if idx > 0 {
                                                        rgb(TEXT_PRIMARY)
                                                    } else {
                                                        rgb(TEXT_MUTED)
                                                    })
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |win, _, _, cx| {
                                                        if let Some(target) = prev_target {
                                                            win.app.update(cx, |a, cx| {
                                                                a.metadata_field_order =
                                                                    MetadataFieldId::move_before(
                                                                        &a.metadata_field_order,
                                                                        field,
                                                                        target,
                                                                    );
                                                                a.save_workspace_settings();
                                                                cx.notify();
                                                            });
                                                        }
                                                    }))
                                                    .child("↑"),
                                            )
                                            .child(
                                                div()
                                                    .id(ElementId::Name(SharedString::from(format!(
                                                        "mf-dn-{field:?}"
                                                    ))))
                                                    .px_1p5()
                                                    .py(px(2.0))
                                                    .rounded_sm()
                                                    .bg(rgb(BG_GROUP))
                                                    .text_size(px(10.0))
                                                    .text_color(if idx + 1 < field_count {
                                                        rgb(TEXT_PRIMARY)
                                                    } else {
                                                        rgb(TEXT_MUTED)
                                                    })
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |win, _, _, cx| {
                                                        if let Some(target) = next_target {
                                                            win.app.update(cx, |a, cx| {
                                                                a.metadata_field_order =
                                                                    MetadataFieldId::move_after(
                                                                        &a.metadata_field_order,
                                                                        field,
                                                                        target,
                                                                    );
                                                                a.save_workspace_settings();
                                                                cx.notify();
                                                            });
                                                        }
                                                    }))
                                                    .child("↓"),
                                            ),
                                    )
                            }))
                            .child(Self::hairline())
                            .child(
                                div()
                                    .py_1p5()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_3()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .child(tr!("Minimum Character Lengths (0 = disabled)")),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_3()
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap_1()
                                                    .child(
                                                        div()
                                                            .text_size(px(10.5))
                                                            .text_color(rgb(TEXT_MUTED))
                                                            .child(tr!("Headline: %@", headline_min)),
                                                    )
                                                    .child(
                                                        div()
                                                            .id("hl-min-dec")
                                                            .px_1p5()
                                                            .rounded_sm()
                                                            .bg(rgb(BG_CARD))
                                                            .text_xs()
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(|win, _, _, cx| {
                                                                win.app.update(cx, |a, cx| {
                                                                    a.headline_min_len =
                                                                        a.headline_min_len.saturating_sub(5);
                                                                    a.save_workspace_settings();
                                                                    cx.notify();
                                                                });
                                                            }))
                                                            .child("−"),
                                                    )
                                                    .child(
                                                        div()
                                                            .id("hl-min-inc")
                                                            .px_1p5()
                                                            .rounded_sm()
                                                            .bg(rgb(BG_CARD))
                                                            .text_xs()
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(|win, _, _, cx| {
                                                                win.app.update(cx, |a, cx| {
                                                                    a.headline_min_len =
                                                                        (a.headline_min_len + 5).min(200);
                                                                    a.save_workspace_settings();
                                                                    cx.notify();
                                                                });
                                                            }))
                                                            .child("+"),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap_1()
                                                    .child(
                                                        div()
                                                            .text_size(px(10.5))
                                                            .text_color(rgb(TEXT_MUTED))
                                                            .child(tr!("Description: %@", desc_min)),
                                                    )
                                                    .child(
                                                        div()
                                                            .id("desc-min-dec")
                                                            .px_1p5()
                                                            .rounded_sm()
                                                            .bg(rgb(BG_CARD))
                                                            .text_xs()
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(|win, _, _, cx| {
                                                                win.app.update(cx, |a, cx| {
                                                                    a.description_min_len =
                                                                        a.description_min_len.saturating_sub(10);
                                                                    a.save_workspace_settings();
                                                                    cx.notify();
                                                                });
                                                            }))
                                                            .child("−"),
                                                    )
                                                    .child(
                                                        div()
                                                            .id("desc-min-inc")
                                                            .px_1p5()
                                                            .rounded_sm()
                                                            .bg(rgb(BG_CARD))
                                                            .text_xs()
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(|win, _, _, cx| {
                                                                win.app.update(cx, |a, cx| {
                                                                    a.description_min_len =
                                                                        (a.description_min_len + 10).min(500);
                                                                    a.save_workspace_settings();
                                                                    cx.notify();
                                                                });
                                                            }))
                                                            .child("+"),
                                                    ),
                                            ),
                                    ),
                            ),
                    ),
            )
    }

    fn render_metadata_general_subtab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let app_ref = self.app.read(cx);
        let default_dst = app_ref.default_digital_source_type;
        let label_naming = app_ref.xmp_label_naming;
        let sel_count = app_ref.selected_indices.len();
        let custom_vars: Vec<(String, String)> = app_ref
            .custom_vars
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();

        let labeled_row = |label: &'static str, input: gpui::AnyElement| {
            div()
                .flex()
                .items_center()
                .gap_3()
                .py_1p5()
                .child(
                    div()
                        .w(px(148.0))
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(label),
                )
                .child(div().flex_1().child(input))
        };

        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                self.render_group_card(tr!("Default Editorial Stamp")).child(
                    Self::card_body()
                        .child(labeled_row(
                            tr!("Default Creator"),
                            self.render_input(
                                SettingsInputId::DefaultCreator,
                                &self.default_creator_buf,
                                "e.g. Truls Aagedal",
                                false,
                                cx,
                            )
                            .into_any_element(),
                        ))
                        .child(Self::hairline())
                        .child(labeled_row(
                            tr!("Default Copyright"),
                            self.render_input(
                                SettingsInputId::DefaultCopyright,
                                &self.default_copyright_buf,
                                tr!("e.g. © {year} {creator} / {agency}"),
                                false,
                                cx,
                            )
                            .into_any_element(),
                        ))
                        .child(Self::hairline())
                        .child(labeled_row(
                            tr!("Credit Line"),
                            self.render_input(
                                SettingsInputId::DefaultCredit,
                                &self.default_credit_buf,
                                tr!("e.g. Editorial Desk / Agency"),
                                false,
                                cx,
                            )
                            .into_any_element(),
                        ))
                        .child(Self::hairline())
                        .child(labeled_row(
                            tr!("Source"),
                            self.render_input(
                                SettingsInputId::DefaultSource,
                                &self.default_source_buf,
                                tr!("e.g. Staff Photographer"),
                                false,
                                cx,
                            )
                            .into_any_element(),
                        ))
                        .child(Self::hairline())
                        .child(labeled_row(
                            tr!("Rights Usage Terms"),
                            self.render_input(
                                SettingsInputId::DefaultRights,
                                &self.default_rights_buf,
                                tr!("e.g. Editorial use only"),
                                false,
                                cx,
                            )
                            .into_any_element(),
                        ))
                        .child(Self::hairline())
                        .child(labeled_row(
                            tr!("Caption Writer"),
                            self.render_input(
                                SettingsInputId::DefaultCaptionWriter,
                                &self.default_caption_writer_buf,
                                tr!("Initials or full name"),
                                false,
                                cx,
                            )
                            .into_any_element(),
                        ))
                        .child(Self::hairline())
                        .child(
                            div()
                                .py_2()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .child(
                                    div()
                                        .w(px(148.0))
                                        .flex_shrink_0()
                                        .text_xs()
                                        .text_color(rgb(TEXT_SECONDARY))
                                        .child(tr!("Digital Source Type")),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .flex()
                                        .flex_wrap()
                                        .gap_1()
                                        .children(DigitalSourceType::ALL.into_iter().map(|dst| {
                                            let active = default_dst == dst;
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "set-def-dst-{dst:?}"
                                                ))))
                                                .px_2()
                                                .py(px(3.0))
                                                .rounded_sm()
                                                .bg(if active {
                                                    rgb(ACCENT_BLUE)
                                                } else {
                                                    rgb(BG_CARD)
                                                })
                                                .hover(|s| {
                                                    s.bg(if active {
                                                        rgb(ACCENT_BLUE)
                                                    } else {
                                                        rgb(BG_CARD_HOVER)
                                                    })
                                                })
                                                .text_size(px(10.5))
                                                .text_color(if active {
                                                    rgb(0xffffff)
                                                } else {
                                                    rgb(TEXT_SECONDARY)
                                                })
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |win, _, _, cx| {
                                                    win.app.update(cx, |a, cx| {
                                                        a.default_digital_source_type = dst;
                                                        a.save_workspace_settings();
                                                        cx.notify();
                                                    });
                                                }))
                                                .child(tr(dst.label()))
                                        })),
                                ),
                        )
                        .child(Self::hairline())
                        .child(
                            div()
                                .py_2()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_3()
                                        .child(
                                            div()
                                                .w(px(148.0))
                                                .flex_shrink_0()
                                                .text_xs()
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .child(tr!("Color Label Names")),
                                        )
                                        .child(div().flex_1().flex().flex_wrap().gap_1().children(
                                            XmpLabelNaming::ALL.into_iter().map(|naming| {
                                                let active = label_naming == naming;
                                                div()
                                                    .id(ElementId::Name(SharedString::from(
                                                        format!("set-label-naming-{naming:?}"),
                                                    )))
                                                    .px_2()
                                                    .py(px(3.0))
                                                    .rounded_sm()
                                                    .bg(if active {
                                                        rgb(ACCENT_BLUE)
                                                    } else {
                                                        rgb(BG_CARD)
                                                    })
                                                    .hover(|s| {
                                                        s.bg(if active {
                                                            rgb(ACCENT_BLUE)
                                                        } else {
                                                            rgb(BG_CARD_HOVER)
                                                        })
                                                    })
                                                    .text_size(px(10.5))
                                                    .text_color(if active {
                                                        rgb(0xffffff)
                                                    } else {
                                                        rgb(TEXT_SECONDARY)
                                                    })
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |win, _, _, cx| {
                                                        win.app.update(cx, |a, cx| {
                                                            a.xmp_label_naming = naming;
                                                            a.save_workspace_settings();
                                                            cx.notify();
                                                        });
                                                    }))
                                                    .child(tr(naming.label()))
                                            }),
                                        )),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(rgb(TEXT_MUTED))
                                        .child(tr!("The text written to xmp:Label. Both sets of names are always read. Bridge colours only labels that match its own label names (Settings › Labels).")),
                                ),
                        )
                        .child(Self::hairline())
                        .child(
                            div()
                                .pt_2()
                                .pb_1()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(rgb(TEXT_MUTED))
                                        .child(tr!("Stamp fills blank creator/rights fields on selected photos without erasing captions.")),
                                )
                                .child(
                                    div()
                                        .id("btn-stamp-defaults")
                                        .px_3()
                                        .py_1p5()
                                        .rounded_md()
                                        .bg(rgb(ACCENT_BLUE))
                                        .hover(|s| s.bg(rgb(0x2563eb)))
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(rgb(0xffffff))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|win, _, _, cx| {
                                            let n = win.app.update(cx, |a, cx| {
                                                a.stamp_metadata_defaults_to_selection(cx)
                                            });
                                            win.set_banner(
                                                true,
                                                tr!("Stamped default IPTC fields onto %lld photo(s)", n),
                                            );
                                            cx.notify();
                                        }))
                                        .child(tr!("Stamp onto %lld Selected", sel_count)),
                                ),
                        ),
                ),
            )
            // Custom Variables
            .child(
                self.render_group_card(tr!("Custom {Variables}")).child(
                    Self::card_body()
                        .gap_2()
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(rgb(TEXT_MUTED))
                                .child(tr!("Use {key} or {key|fallback} in templates, captions, rename recipes, and export filenames.")),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(div().w(px(160.0)).child(self.render_input(
                                    SettingsInputId::NewVarKey,
                                    &self.new_var_key_buf,
                                    tr!("variable key (e.g. agency)"),
                                    false,
                                    cx,
                                )))
                                .child(div().flex_1().child(self.render_input(
                                    SettingsInputId::NewVarValue,
                                    &self.new_var_val_buf,
                                    tr!("replacement value (Enter to save)"),
                                    false,
                                    cx,
                                )))
                                .child(
                                    div()
                                        .id("set-add-var")
                                        .px_3()
                                        .py_1p5()
                                        .rounded_md()
                                        .bg(rgb(ACCENT_BLUE))
                                        .hover(|s| s.bg(rgb(0x2563eb)))
                                        .text_xs()
                                        .text_color(rgb(0xffffff))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|win, _, _, cx| {
                                            win.handle_submit(SettingsInputId::NewVarValue, cx);
                                            cx.notify();
                                        }))
                                        .child(tr!("+ Add")),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .children(custom_vars.into_iter().map(|(k, v)| {
                                    let k_rm = k.clone();
                                    div()
                                        .px_2p5()
                                        .py_1p5()
                                        .rounded_md()
                                        .bg(rgb(BG_CARD))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_3()
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .px_1p5()
                                                        .py(px(1.0))
                                                        .rounded_sm()
                                                        .bg(rgb(ACCENT_BLUE_DIM))
                                                        .text_xs()
                                                        .text_color(rgb(0x93c5fd))
                                                        .child(format!("{{{k}}}")),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .child(v),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "set-rm-var-{k}"
                                                ))))
                                                .px_1p5()
                                                .text_xs()
                                                .text_color(rgb(TEXT_MUTED))
                                                .hover(|s| s.text_color(rgb(ACCENT_RED)))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |win, _, _, cx| {
                                                    win.app.update(cx, |a, cx| {
                                                        a.custom_vars.remove(&k_rm);
                                                        save_custom_variables(&a.custom_vars);
                                                        cx.notify();
                                                    });
                                                }))
                                                .child("×"),
                                        )
                                })),
                        ),
                ),
            )
    }

    fn render_metadata_variables_subtab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (seps, affix_rules) = {
            let a = self.app.read(cx);
            (
                a.variable_list_separators.clone(),
                a.variable_affix_rules.clone(),
            )
        };
        let fallback_on = seps.person_title_after_fallback_to_person_separator;

        let mut sample_titles = std::collections::HashMap::new();
        sample_titles.insert(
            crate::structured_import::canonical_keyword_key("Jonas Gahr Støre"),
            "statsminister".to_string(),
        );
        sample_titles.insert(
            crate::structured_import::canonical_keyword_key("Jørgen Oksvold"),
            "innsatsleder".to_string(),
        );
        let sample_people = vec![
            "Jonas Gahr Støre".to_string(),
            "Jørgen Oksvold".to_string(),
        ];
        let sample_keywords = vec![
            "oslo".to_string(),
            "politikk".to_string(),
            "presse".to_string(),
        ];
        let ex_persons = seps.format_persons(&sample_people);
        let ex_title_first = seps.format_persons_title_first(&sample_people, &sample_titles);
        let ex_title_after = seps.format_persons_title_after(&sample_people, &sample_titles);
        let ex_keywords = seps.format_keywords(&sample_keywords);

        div()
            .flex()
            .flex_col()
            .gap_4()
            // 1. Photographer Initials (`{initials}`)
            .child(
                self.render_group_card(tr!("Photographer Initials ({initials})"))
                    .child(
                        Self::card_body()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(tr!("Used whenever {initials} is expanded in templates or captions (falls back to Creator initials when blank).")),
                            )
                            .child(
                                div().w(px(180.0)).child(self.render_input(
                                    SettingsInputId::UserInitials,
                                    &self.user_initials_buf,
                                    tr!("e.g. TA"),
                                    false,
                                    cx,
                                )),
                            ),
                    ),
            )
            // 2. List Variable Separators (PR #163 & #164)
            .child(
                self.render_group_card(tr!("List Variable Separators ({persons}, {persons:title*}, {keywords})"))
                    .child(
                        Self::card_body()
                            .gap_2p5()
                            .children(super::caption_names::sync_shadow_note(&[
                                crate::variable_provenance::LIST_SEPARATORS_KEY,
                            ]))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(tr!("Spaces are preserved literally (e.g. \", \", \"; \", \" og \", \" and \"). Comma-delimited list fields always use default separators.")),
                                    )
                                    .child(
                                        div()
                                            .id("btn-var-sep-reset")
                                            .px_2()
                                            .py(px(3.0))
                                            .rounded_sm()
                                            .bg(rgb(BG_CARD))
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .text_xs()
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|win, _, _, cx| {
                                                let def = crate::variable_provenance::VariableListSeparatorSettings::default();
                                                win.var_sep_person_buf.set_value(def.person_separator.clone());
                                                win.var_sep_person_final_buf.set_value(def.person_final_separator.clone());
                                                win.var_sep_title_after_buf.set_value(def.person_title_after_separator.clone());
                                                win.var_sep_title_after_final_buf.set_value(def.person_title_after_final_separator.clone());
                                                win.var_sep_keyword_buf.set_value(def.keyword_separator.clone());
                                                win.var_sep_keyword_final_buf.set_value(def.keyword_final_separator.clone());
                                                win.app.update(cx, |a, cx| {
                                                    a.variable_list_separators = def;
                                                    crate::variable_provenance::save_variable_list_separators(&a.variable_list_separators);
                                                    cx.notify();
                                                });
                                                win.set_banner(true, tr!("Reset list variable separators to defaults"));
                                                cx.notify();
                                            }))
                                            .child(tr!("Reset Defaults")),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex_1()
                                            .flex()
                                            .flex_col()
                                            .gap(px(3.0))
                                            .child(div().text_size(px(10.5)).text_color(rgb(TEXT_SECONDARY)).child(tr!("People separator")))
                                            .child(self.render_input(
                                                SettingsInputId::VarSepPerson,
                                                &self.var_sep_person_buf,
                                                ", ",
                                                false,
                                                cx,
                                            )),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .flex()
                                            .flex_col()
                                            .gap(px(3.0))
                                            .child(div().text_size(px(10.5)).text_color(rgb(TEXT_SECONDARY)).child(tr!("People final separator (optional)")))
                                            .child(self.render_input(
                                                SettingsInputId::VarSepPersonFinal,
                                                &self.var_sep_person_final_buf,
                                                " og  or  and ",
                                                false,
                                                cx,
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex_1()
                                            .flex()
                                            .flex_col()
                                            .gap(px(3.0))
                                            .child(div().text_size(px(10.5)).text_color(rgb(TEXT_SECONDARY)).child(tr!("{persons:titleAfter} separator")))
                                            .child(self.render_input(
                                                SettingsInputId::VarSepTitleAfter,
                                                &self.var_sep_title_after_buf,
                                                "; ",
                                                false,
                                                cx,
                                            )),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .flex()
                                            .flex_col()
                                            .gap(px(3.0))
                                            .child(div().text_size(px(10.5)).text_color(rgb(TEXT_SECONDARY)).child(tr!("{persons:titleAfter} final separator")))
                                            .child(self.render_input(
                                                SettingsInputId::VarSepTitleAfterFinal,
                                                &self.var_sep_title_after_final_buf,
                                                "optional",
                                                false,
                                                cx,
                                            )),
                                    ),
                            )
                            .child(self.render_toggle_row(
                                "set-var-sep-fallback",
                                tr!("Fallback {persons:titleAfter} to People Separator When Untitled"),
                                tr!("When no person on the photo has a Person Names @title, join using the standard people separator"),
                                fallback_on,
                                |win, cx| {
                                    win.app.update(cx, |a, cx| {
                                        a.variable_list_separators
                                            .person_title_after_fallback_to_person_separator =
                                            !a.variable_list_separators
                                                .person_title_after_fallback_to_person_separator;
                                        crate::variable_provenance::save_variable_list_separators(
                                            &a.variable_list_separators,
                                        );
                                        cx.notify();
                                    });
                                },
                                cx,
                            ))
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex_1()
                                            .flex()
                                            .flex_col()
                                            .gap(px(3.0))
                                            .child(div().text_size(px(10.5)).text_color(rgb(TEXT_SECONDARY)).child(tr!("Keywords separator")))
                                            .child(self.render_input(
                                                SettingsInputId::VarSepKeyword,
                                                &self.var_sep_keyword_buf,
                                                ", ",
                                                false,
                                                cx,
                                            )),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .flex()
                                            .flex_col()
                                            .gap(px(3.0))
                                            .child(div().text_size(px(10.5)).text_color(rgb(TEXT_SECONDARY)).child(tr!("Keywords final separator (optional)")))
                                            .child(self.render_input(
                                                SettingsInputId::VarSepKeywordFinal,
                                                &self.var_sep_keyword_final_buf,
                                                "optional",
                                                false,
                                                cx,
                                            )),
                                    ),
                            )
                            // Live Preview box
                            .child(
                                div()
                                    .p_2()
                                    .rounded_md()
                                    .bg(rgb(0x161c26))
                                    .border_1()
                                    .border_color(rgb(0x283a54))
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.0))
                                    .child(div().text_size(px(10.0)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(rgb(0x93c5fd)).child("Live Preview"))
                                    .child(div().text_size(px(10.5)).text_color(rgb(TEXT_SECONDARY)).child(format!("{{persons}}: {ex_persons}")))
                                    .child(div().text_size(px(10.5)).text_color(rgb(TEXT_SECONDARY)).child(format!("{{persons:titleFirst}}: {ex_title_first}")))
                                    .child(div().text_size(px(10.5)).text_color(rgb(TEXT_SECONDARY)).child(format!("{{persons:titleAfter}}: {ex_title_after}")))
                                    .child(div().text_size(px(10.5)).text_color(rgb(TEXT_SECONDARY)).child(format!("{{keywords}}: {ex_keywords}"))),
                            ),
                    ),
            )
            .child(self.render_caption_name_list_card(cx))
            // 3. Conditional Non-Empty Prefixes & Suffixes (PR #162 & #165)
            .child(
                self.render_group_card(tr!("Conditional Prefixes & Suffixes (Description & Extended Description)"))
                    .child(
                        Self::card_body()
                            .gap_2p5()
                            .children(super::caption_names::sync_shadow_note(&[
                                crate::variable_provenance::AFFIX_RULES_KEY,
                            ]))
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(tr!("Affixes are emitted ONLY when the variable resolves non-empty, and are tracked atomically so clearing data never leaves orphaned punctuation or labels.")),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_1()
                                    .children(
                                        crate::variable_provenance::SUGGESTED_AFFIX_TOKENS
                                            .iter()
                                            .take(12)
                                            .enumerate()
                                            .map(|(i, tok)| {
                                                let tok_s = (*tok).to_string();
                                                div()
                                                    .id(ElementId::Name(SharedString::from(format!(
                                                        "affix-sug-{i}"
                                                    ))))
                                                    .px_1p5()
                                                    .py(px(1.5))
                                                    .rounded_sm()
                                                    .bg(rgb(BG_CARD))
                                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                    .text_size(px(10.0))
                                                    .text_color(rgb(0x93c5fd))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |win, _, _, cx| {
                                                        win.var_affix_token_buf.set_value(tok_s.clone());
                                                        cx.notify();
                                                    }))
                                                    .child(*tok)
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(div().w(px(165.0)).child(self.render_input(
                                        SettingsInputId::VarAffixToken,
                                        &self.var_affix_token_buf,
                                        "{variable}",
                                        false,
                                        cx,
                                    )))
                                    .child(div().flex_1().child(self.render_input(
                                        SettingsInputId::VarAffixPrefix,
                                        &self.var_affix_prefix_buf,
                                        tr!("Prefix (e.g. \"Her sees \")"),
                                        false,
                                        cx,
                                    )))
                                    .child(div().flex_1().child(self.render_input(
                                        SettingsInputId::VarAffixSuffix,
                                        &self.var_affix_suffix_buf,
                                        tr!("Suffix (e.g. \", \")"),
                                        false,
                                        cx,
                                    )))
                                    .child(
                                        div()
                                            .id("btn-add-affix-rule")
                                            .px_2p5()
                                            .py_1()
                                            .rounded_md()
                                            .bg(rgb(ACCENT_BLUE))
                                            .text_xs()
                                            .text_color(rgb(0xffffff))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|win, _, _, cx| {
                                                win.handle_submit(SettingsInputId::VarAffixToken, cx);
                                                cx.notify();
                                            }))
                                            .child(tr!("+ Add Rule")),
                                    ),
                            )
                            .when(affix_rules.is_empty(), |col| {
                                col.child(
                                    div()
                                        .py_2()
                                        .text_xs()
                                        .text_color(rgb(TEXT_MUTED))
                                        .child(tr!("No conditional affix rules configured yet.")),
                                )
                            })
                            .children(affix_rules.into_iter().enumerate().map(|(ri, rule)| {
                                let rid_tog = rule.id.clone();
                                let rid_del = rule.id.clone();
                                div()
                                    .px_2()
                                    .py(px(4.0))
                                    .rounded_sm()
                                    .bg(rgb(BG_CARD))
                                    .border_1()
                                    .border_color(if rule.is_enabled {
                                        rgb(0x324666)
                                    } else {
                                        rgb(BORDER_HAIRLINE)
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .id(ElementId::Name(SharedString::from(format!(
                                                        "affix-tog-{ri}"
                                                    ))))
                                                    .px_1p5()
                                                    .py(px(1.0))
                                                    .rounded_sm()
                                                    .bg(if rule.is_enabled {
                                                        rgb(0x163222)
                                                    } else {
                                                        rgb(0x2a2a30)
                                                    })
                                                    .text_size(px(10.0))
                                                    .text_color(if rule.is_enabled {
                                                        rgb(0x86efac)
                                                    } else {
                                                        rgb(TEXT_MUTED)
                                                    })
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |win, _, _, cx| {
                                                        win.app.update(cx, |a, cx| {
                                                            if let Some(r) = a
                                                                .variable_affix_rules
                                                                .iter_mut()
                                                                .find(|x| x.id == rid_tog)
                                                            {
                                                                r.is_enabled = !r.is_enabled;
                                                                crate::variable_provenance::save_variable_affix_rules(&a.variable_affix_rules);
                                                                cx.notify();
                                                            }
                                                        });
                                                    }))
                                                    .child(if rule.is_enabled { tr!("ON") } else { tr!("OFF") }),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(rgb(0x93c5fd))
                                                    .child(rule.variable_token),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(rgb(TEXT_SECONDARY))
                                                    .child(tr!(
                                                        "prefix: %@ · suffix: %@",
                                                        format!("{:?}", rule.prefix),
                                                        format!("{:?}", rule.suffix)
                                                    )),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "affix-del-{ri}"
                                            ))))
                                            .px_1p5()
                                            .text_xs()
                                            .text_color(rgb(TEXT_MUTED))
                                            .hover(|s| s.text_color(rgb(ACCENT_RED)))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |win, _, _, cx| {
                                                win.app.update(cx, |a, cx| {
                                                    a.variable_affix_rules
                                                        .retain(|x| x.id != rid_del);
                                                    crate::variable_provenance::save_variable_affix_rules(&a.variable_affix_rules);
                                                    cx.notify();
                                                });
                                            }))
                                            .child("×"),
                                    )
                            })),
                    ),
            )
    }


}

#[cfg(test)]
mod l10n_tests {
    use super::*;
    use crate::metadata::model::{DigitalSourceType, XmpLabelNaming};
    use crate::templates::{MetadataFieldId, MetadataRequirementLevel};

    /// Option labels shown through `tr()` in General and Metadata settings.
    #[test]
    fn option_labels_are_translated() {
        let mut keys: Vec<&str> = [
            SortField::Name,
            SortField::Date,
            SortField::DateAdded,
            SortField::Rating,
            SortField::Size,
        ]
        .into_iter()
        .map(|sf| sf.label())
        .collect();
        keys.extend(crate::edits::RawDecodeProfile::ALL.into_iter().map(|p| p.label()));
        keys.extend(MetadataFieldId::USER_SELECTABLE.into_iter().map(|f| f.display_name()));
        keys.extend(
            [
                MetadataRequirementLevel::Optional,
                MetadataRequirementLevel::Recommended,
                MetadataRequirementLevel::Required,
            ]
            .into_iter()
            .map(|l| l.label()),
        );
        keys.extend(DigitalSourceType::ALL.into_iter().map(|d| d.label()));
        keys.extend(XmpLabelNaming::ALL.into_iter().map(|n| n.label()));
        let missing = super::super::untranslated_keys(keys);
        assert!(missing.is_empty(), "untranslated: {missing:#?}");
    }
}
