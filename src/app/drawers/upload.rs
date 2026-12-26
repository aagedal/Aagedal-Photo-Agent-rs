use super::super::*;

impl PhotoApp {
    pub(super) fn render_drawer_upload(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
                let active_dest = self.active_upload_destination();
                let is_local = active_dest.protocol == UploadProtocol::LocalFolder;
                let sel_count = self
                    .selected_indices
                    .len()
                    .max(usize::from(self.primary_index.is_some()));
                let sel_metas: Vec<&PhotoMetadata> = self
                    .selected_indices
                    .iter()
                    .filter_map(|&idx| self.photos.get(idx))
                    .filter_map(|e| self.metadata_map.get(&e.path))
                    .collect();
                let req_report = check_required_fields(sel_metas);

                div()
                    .id("drawer-upload")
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
                                    .child(icons::icon(icons::UPLOAD, 15.0, ACCENT_BLUE))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child("Upload & Delivery"),
                                    ),
                            )
                            .child(
                                div()
                                    .id("btn-close-upload")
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
                    // Saved destination pills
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
                                            .child("Destinations"),
                                    )
                                    .child(
                                        div()
                                            .id("btn-add-upload-dest")
                                            .text_xs()
                                            .text_color(rgb(ACCENT_BLUE))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|app, _, _, cx| {
                                                app.sync_upload_from_inputs();
                                                let mut d = UploadDestination::default();
                                                d.name = format!(
                                                    "Destination {}",
                                                    app.upload_destinations.len() + 1
                                                );
                                                app.upload_destinations.push(d);
                                                let idx = app.upload_destinations.len() - 1;
                                                app.select_upload_destination(idx);
                                                save_upload_destinations(&app.upload_destinations);
                                                cx.notify();
                                            }))
                                            .child("+ New"),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_1()
                                    .children(self.upload_destinations.iter().enumerate().map(
                                            |(i, dest)| {
                                                let active = i == self.upload_dest_index;
                                                let can_del = self.upload_destinations.len() > 1;
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .rounded_sm()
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
                                                    .child(
                                                        div()
                                                            .id(ElementId::Name(
                                                                SharedString::from(format!(
                                                                    "up-dest-{i}"
                                                                )),
                                                            ))
                                                            .px_2()
                                                            .py(px(3.0))
                                                            .text_xs()
                                                            .cursor_pointer()
                                                            .text_color(rgb(TEXT_PRIMARY))
                                                            .on_click(cx.listener(
                                                                move |app, _, _, cx| {
                                                                    app.sync_upload_from_inputs();
                                                                    app.select_upload_destination(
                                                                        i,
                                                                    );
                                                                    cx.notify();
                                                                },
                                                            ))
                                                            .child(dest.name.clone()),
                                                    )
                                                    .when(can_del, |r| {
                                                        r.child(
                                                            div()
                                                                .id(ElementId::Name(
                                                                    SharedString::from(format!(
                                                                        "up-dest-rm-{i}"
                                                                    )),
                                                                ))
                                                                .pr_1()
                                                                .text_size(px(10.0))
                                                                .text_color(rgb(TEXT_MUTED))
                                                                .hover(|s| {
                                                                    s.text_color(rgb(0xe5484d))
                                                                })
                                                                .cursor_pointer()
                                                                .on_click(cx.listener(
                                                                    move |app, _, _, cx| {
                                                                        if i < app
                                                                            .upload_destinations
                                                                            .len()
                                                                            && app
                                                                                .upload_destinations
                                                                                .len()
                                                                                > 1
                                                                        {
                                                                            app.upload_destinations
                                                                                .remove(i);
                                                                            let next = app
                                                                                .upload_dest_index
                                                                                .min(
                                                                                    app.upload_destinations
                                                                                        .len()
                                                                                        .saturating_sub(
                                                                                            1,
                                                                                        ),
                                                                                );
                                                                            app.select_upload_destination(
                                                                                next,
                                                                            );
                                                                            save_upload_destinations(
                                                                                &app.upload_destinations,
                                                                            );
                                                                            cx.notify();
                                                                        }
                                                                    },
                                                                ))
                                                                .child("×"),
                                                        )
                                                    })
                                            },
                                        )),
                            ),
                    )
                    // Protocol selector
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .children(UploadProtocol::ALL.into_iter().map(|proto| {
                                let active = active_dest.protocol == proto;
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "up-proto-{proto:?}"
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
                                        if let Some(d) = app
                                            .upload_destinations
                                            .get_mut(app.upload_dest_index)
                                        {
                                            d.protocol = proto;
                                            save_upload_destinations(&app.upload_destinations);
                                        }
                                        cx.notify();
                                    }))
                                    .child(proto.label())
                            })),
                    )
                    // Name & Target fields
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child("Name"))
                            .child(self.render_text_box(
                                InputFieldId::UploadDestName,
                                &self.upload_dest_name_buf,
                                "Destination name",
                                false,
                                cx,
                            )),
                    )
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
                                    .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child(
                                        if is_local {
                                            "Destination Folder Path"
                                        } else {
                                            "Host / Remote Path (host/dir)"
                                        },
                                    ))
                                    .when(is_local, |row| {
                                        row.child(
                                            div()
                                                .id("btn-up-browse")
                                                .text_xs()
                                                .text_color(rgb(ACCENT_BLUE))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|app, _, window, cx| {
                                                    app.pick_upload_local_folder(window, cx);
                                                }))
                                                .child("Browse..."),
                                        )
                                    }),
                            )
                            .child(self.render_text_box(
                                InputFieldId::UploadTarget,
                                &self.upload_target_buf,
                                if is_local {
                                    "~/Pictures/Uploaded"
                                } else {
                                    "ftp.agency.com/incoming"
                                },
                                false,
                                cx,
                            )),
                    )
                    .when(!is_local, |col| {
                        col.child(
                            div()
                                .flex()
                                .gap_1p5()
                                .child(
                                    div()
                                        .flex_1()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .child("Username"),
                                        )
                                        .child(self.render_text_box(
                                            InputFieldId::UploadUsername,
                                            &self.upload_username_buf,
                                            "user",
                                            false,
                                            cx,
                                        )),
                                )
                                .child(
                                    div()
                                        .flex_1()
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
                                                        .child("Password / $ENV"),
                                                )
                                                .child(
                                                    div()
                                                        .id("btn-up-pw-vis")
                                                        .text_xs()
                                                        .text_color(rgb(ACCENT_BLUE))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(|app, _, _, cx| {
                                                            app.show_upload_password =
                                                                !app.show_upload_password;
                                                            cx.notify();
                                                        }))
                                                        .child(if self.show_upload_password {
                                                            "Hide"
                                                        } else {
                                                            "Show"
                                                        }),
                                                ),
                                        )
                                        .child(self.render_text_box(
                                            InputFieldId::UploadPassword,
                                            &self.upload_password_buf,
                                            "$FTP_PASS",
                                            false,
                                            cx,
                                        )),
                                ),
                        )
                    })
                    // Render to JPEG mode segmented selector + dynamic explanation (PR #150)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .child(format!(
                                        "Render to JPEG (Preset: {})",
                                        self.export_preset.name
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap_1()
                                    .children(UploadRenderMode::ALL.into_iter().map(|rm| {
                                        let active = active_dest.render_mode == rm;
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "up-rm-{rm:?}"
                                            ))))
                                            .flex_1()
                                            .py(px(3.0))
                                            .rounded_sm()
                                            .flex()
                                            .justify_center()
                                            .text_size(px(10.0))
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
                                                if let Some(d) = app
                                                    .upload_destinations
                                                    .get_mut(app.upload_dest_index)
                                                {
                                                    d.render_mode = rm;
                                                    d.export_before_upload =
                                                        rm != UploadRenderMode::SkipEdited;
                                                    save_upload_destinations(
                                                        &app.upload_destinations,
                                                    );
                                                }
                                                cx.notify();
                                            }))
                                            .child(rm.label())
                                    })),
                            )
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(active_dest.render_mode.description()),
                            ),
                    )
                    // Process metadata variables before upload toggle (PR #150, default ON)
                    .child(
                        div()
                            .id("btn-up-process-vars")
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .bg(if self.process_variables_before_upload {
                                rgb(0x1b2d42)
                            } else {
                                rgb(BG_CARD)
                            })
                            .border_1()
                            .border_color(if self.process_variables_before_upload {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(BORDER_SUBTLE)
                            })
                            .text_xs()
                            .text_color(rgb(TEXT_PRIMARY))
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.process_variables_before_upload =
                                    !app.process_variables_before_upload;
                                app.save_workspace_settings();
                                cx.notify();
                            }))
                            .child(if self.process_variables_before_upload {
                                "✓ Process metadata {variables} before upload"
                            } else {
                                "☐ Process metadata {variables} before upload"
                            }),
                    )
                    // Per-file 2-line queue preview with Render JPEG / Original badges & summary pills (PR #150)
                    .child({
                        let queued: Vec<(String, crate::upload::UploadFileDecision)> = self
                            .selected_indices
                            .iter()
                            .filter_map(|&idx| self.photos.get(idx))
                            .map(|entry| {
                                let ed = self
                                    .edits
                                    .get(&entry.path)
                                    .cloned()
                                    .unwrap_or_default()
                                    .resolve_export_settings();
                                let dec = evaluate_upload_render_decision(
                                    entry.is_raw,
                                    &ed,
                                    active_dest.render_mode,
                                );
                                (entry.file_name.clone(), dec)
                            })
                            .collect();
                        let render_n = queued.iter().filter(|(_, d)| d.should_render).count();
                        let orig_n = queued.len().saturating_sub(render_n);
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .when(!queued.is_empty(), |col| {
                                col.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_size(px(10.0))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .child(format!("Queue ({})", queued.len())),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(4.0))
                                                .when(render_n > 0, |r| {
                                                    r.child(
                                                        div()
                                                            .px_1p5()
                                                            .py(px(1.0))
                                                            .rounded_sm()
                                                            .bg(rgb(0x163322))
                                                            .text_size(px(9.5))
                                                            .text_color(rgb(0x86efac))
                                                            .child(format!("{render_n} to render")),
                                                    )
                                                })
                                                .when(orig_n > 0, |r| {
                                                    r.child(
                                                        div()
                                                            .px_1p5()
                                                            .py(px(1.0))
                                                            .rounded_sm()
                                                            .bg(rgb(0x282830))
                                                            .text_size(px(9.5))
                                                            .text_color(rgb(TEXT_SECONDARY))
                                                            .child(format!("{orig_n} original")),
                                                    )
                                                }),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("up-queue-scroll")
                                        .max_h(px(176.0))
                                        .overflow_y_scroll()
                                        .flex()
                                        .flex_col()
                                        .gap(px(3.0))
                                        .children(queued.into_iter().take(40).enumerate().map(
                                            |(qi, (fname, dec))| {
                                                let badge_bg = if dec.should_render {
                                                    if dec.is_redacted {
                                                        rgb(0x3b1f4e)
                                                    } else {
                                                        rgb(0x163322)
                                                    }
                                                } else if dec.skipped_edits {
                                                    rgb(0x3a2a14)
                                                } else {
                                                    rgb(0x282830)
                                                };
                                                let badge_fg = if dec.should_render {
                                                    if dec.is_redacted {
                                                        rgb(0xe9d5ff)
                                                    } else {
                                                        rgb(0x86efac)
                                                    }
                                                } else if dec.skipped_edits {
                                                    rgb(0xfcd34d)
                                                } else {
                                                    rgb(TEXT_SECONDARY)
                                                };
                                                let mut tags: Vec<&'static str> = Vec::new();
                                                if dec.is_raw {
                                                    tags.push("RAW");
                                                }
                                                if dec.is_edited {
                                                    tags.push("Edited");
                                                }
                                                if dec.is_cropped {
                                                    tags.push("Cropped");
                                                }
                                                if dec.is_rotated {
                                                    tags.push("Rotated");
                                                }
                                                if dec.is_redacted {
                                                    tags.push("Redacted");
                                                }
                                                div()
                                                    .id(ElementId::Name(SharedString::from(
                                                        format!("up-q-row-{qi}"),
                                                    )))
                                                    .px_2()
                                                    .py(px(3.0))
                                                    .rounded_sm()
                                                    .bg(rgb(BG_CARD))
                                                    .border_1()
                                                    .border_color(rgb(BORDER_SUBTLE))
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap_1p5()
                                                    .tooltip(make_tooltip(dec.tooltip()))
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .flex()
                                                            .flex_col()
                                                            .gap(px(1.5))
                                                            .child(
                                                                div()
                                                                    .text_size(px(10.5))
                                                                    .text_color(rgb(TEXT_PRIMARY))
                                                                    .overflow_hidden()
                                                                    .whitespace_nowrap()
                                                                    .child(fname),
                                                            )
                                                            .when(!tags.is_empty(), |r| {
                                                                r.child(
                                                                    div()
                                                                        .flex()
                                                                        .flex_wrap()
                                                                        .gap(px(3.0))
                                                                        .children(
                                                                            tags.into_iter().map(
                                                                                |t| {
                                                                                    div()
                                                                                        .px_1()
                                                                                        .rounded_sm()
                                                                                        .bg(rgb(
                                                                                            0x222229,
                                                                                        ))
                                                                                        .text_size(
                                                                                            px(8.5),
                                                                                        )
                                                                                        .text_color(
                                                                                            rgb(TEXT_MUTED),
                                                                                        )
                                                                                        .child(t)
                                                                                },
                                                                            ),
                                                                        ),
                                                                )
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_shrink_0()
                                                            .px_1p5()
                                                            .py(px(1.5))
                                                            .rounded_sm()
                                                            .bg(badge_bg)
                                                            .text_size(px(9.5))
                                                            .font_weight(
                                                                gpui::FontWeight::SEMIBOLD,
                                                            )
                                                            .text_color(badge_fg)
                                                            .child(dec.badge_label()),
                                                    )
                                            },
                                        )),
                                )
                            })
                    })
                    .when(req_report.has_warnings(), |col| {
                        col.child(
                            div()
                                .p_2()
                                .rounded_sm()
                                .bg(rgb(0x3a2a14))
                                .border_1()
                                .border_color(rgb(ACCENT_ORANGE))
                                .text_xs()
                                .text_color(rgb(0xfcd34d))
                                .child(format!("Editorial check: {}", req_report.summary_line())),
                        )
                    })
                    // Test Connection + Upload CTA
                    .when_some(self.upload_test_result.clone(), |col, (ok, msg)| {
                        col.child(
                            div()
                                .p_2()
                                .rounded_sm()
                                .bg(if ok { rgb(0x163322) } else { rgb(0x3f1d24) })
                                .border_1()
                                .border_color(if ok {
                                    rgb(ACCENT_GREEN)
                                } else {
                                    rgb(0xe5484d)
                                })
                                .text_xs()
                                .text_color(if ok {
                                    rgb(0x86efac)
                                } else {
                                    rgb(0xfecaca)
                                })
                                .child(msg),
                        )
                    })
                    .child(
                        div()
                            .mt_1()
                            .flex()
                            .gap_1p5()
                            .child(
                                div()
                                    .id("btn-test-upload")
                                    .px_2p5()
                                    .py_2()
                                    .rounded_sm()
                                    .bg(rgb(BG_CARD))
                                    .border_1()
                                    .border_color(rgb(BORDER_SUBTLE))
                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                    .text_xs()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.test_active_upload_connection(window, cx);
                                    }))
                                    .child(if self.is_testing_upload {
                                        "Testing..."
                                    } else {
                                        "Test"
                                    }),
                            )
                            .child(
                                div()
                                    .id("btn-exec-upload")
                                    .flex_1()
                                    .py_2()
                                    .rounded_sm()
                                    .bg(if sel_count > 0 && !self.is_uploading {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(if sel_count > 0 && !self.is_uploading {
                                        rgb(0xffffff)
                                    } else {
                                        rgb(TEXT_MUTED)
                                    })
                                    .flex()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.execute_upload_selection(window, cx);
                                    }))
                                    .child(if self.is_uploading {
                                        "Uploading...".to_string()
                                    } else if sel_count > 1 {
                                        format!("Upload {sel_count} Selected Photos")
                                    } else if sel_count == 1 {
                                        "Upload Selected Photo".to_string()
                                    } else {
                                        "Select Photos to Upload".to_string()
                                    }),
                            ),
                    )
                    // Recent Delivery History for current folder
                    .when(self.uploaded_tracker.total_delivered_photos() > 0, |col| {
                        let recent = self.uploaded_tracker.recent_records(8);
                        let delivered_count = self.uploaded_tracker.total_delivered_photos();
                        col.child(div().h(px(1.0)).w_full().my_1().bg(rgb(BORDER_SUBTLE)))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .child(format!(
                                                "Delivered in Folder ({delivered_count})"
                                            )),
                                    )
                                    .child(
                                        div()
                                            .id("btn-clear-upload-log")
                                            .text_xs()
                                            .text_color(rgb(TEXT_MUTED))
                                            .hover(|s| s.text_color(rgb(0xfca5a5)))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|app, _, _, cx| {
                                                app.uploaded_tracker.clear();
                                                if let Some(ref dir) = app.current_dir {
                                                    let _ = app.uploaded_tracker.save(dir);
                                                }
                                                app.status_message =
                                                    "Cleared upload delivery badges for folder"
                                                        .to_string();
                                                cx.notify();
                                            }))
                                            .child("Clear Badges"),
                                    ),
                            )
                            .children(recent.into_iter().map(|(photo_name, rec)| {
                                div()
                                    .px_2()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(rgb(BG_SURFACE))
                                    .border_1()
                                    .border_color(rgb(BORDER_SUBTLE))
                                    .flex()
                                    .flex_col()
                                    .gap(px(1.0))
                                    .text_xs()
                                    .child(
                                        div()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .child(photo_name),
                                    )
                                    .child(
                                        div()
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(format!(
                                                "✓ {} · {}",
                                                rec.destination, rec.uploaded_at
                                            )),
                                    )
                            }))
                    })
                    .into_any_element()
    }
}
