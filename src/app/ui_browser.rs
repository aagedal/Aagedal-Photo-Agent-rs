use super::*;

impl PhotoApp {

    pub(super) fn render_secondary_browser_pane(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let dir_label = self
            .secondary_pane
            .dir
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .unwrap_or("Pick Folder…")
            .to_string();
        let total = self.secondary_pane.photos.len();
        let sec_sel_count = self.secondary_pane.selected_indices.len();
        let pri_sel_count = self.selected_indices.len();
        let card_w = (self.thumb_card_width * 0.88).clamp(116.0, 260.0);
        let thumb_h = (card_w * 0.72).round();
        let thumb_fill = self.thumb_fill;
        let is_stacked = self.browser_split_mode == BrowserSplitMode::Stacked;

        div()
            .id("secondary-browser-pane")
            .flex_1()
            .min_w(px(260.0))
            .min_h(px(180.0))
            .h_full()
            .w_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(rgb(0x141417))
            .when(!is_stacked, |d| d.border_l_1().border_color(rgb(0x2e2e36)))
            .when(is_stacked, |d| d.border_t_1().border_color(rgb(0x2e2e36)))
            // Secondary Pane Header Bar: Folder name | Open | Swap | Copy/Move between panes | Close
            .child(
                div()
                    .h(px(32.0))
                    .w_full()
                    .flex_shrink_0()
                    .px_2p5()
                    .bg(rgb(0x1c1c21))
                    .border_b_1()
                    .border_color(rgb(0x2a2a32))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .text_xs()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .overflow_hidden()
                            .child(
                                div()
                                    .px_1p5()
                                    .py(px(1.0))
                                    .rounded_sm()
                                    .bg(rgb(0x253858))
                                    .text_size(px(9.5))
                                    .text_color(rgb(0x93c5fd))
                                    .child("PANE 2"),
                            )
                            .child(
                                div()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .whitespace_nowrap()
                                    .overflow_hidden()
                                    .child(format!("{dir_label} ({total})")),
                            )
                            .child(
                                div()
                                    .id("btn-sec-open-dir")
                                    .px_1p5()
                                    .py(px(1.5))
                                    .rounded_sm()
                                    .bg(rgb(BG_CARD))
                                    .border_1()
                                    .border_color(rgb(BORDER_SUBTLE))
                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                    .text_size(px(10.0))
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.pick_secondary_pane_folder(window, cx);
                                    }))
                                    .child("Open…"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .flex_shrink_0()
                            .when(pri_sel_count > 0, |row| {
                                row.child(
                                    div()
                                        .id("btn-sec-copy-from-pri")
                                        .px_1p5()
                                        .py(px(1.5))
                                        .rounded_sm()
                                        .bg(rgb(0x1f3652))
                                        .border_1()
                                        .border_color(rgb(ACCENT_BLUE))
                                        .text_size(px(10.0))
                                        .text_color(rgb(0xbfdbfe))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|app, _, window, cx| {
                                            app.transfer_between_browser_panes(
                                                true, false, window, cx,
                                            );
                                        }))
                                        .child(format!("Copy {pri_sel_count} →")),
                                )
                                .child(
                                    div()
                                        .id("btn-sec-move-from-pri")
                                        .px_1p5()
                                        .py(px(1.5))
                                        .rounded_sm()
                                        .bg(rgb(BG_CARD))
                                        .border_1()
                                        .border_color(rgb(BORDER_SUBTLE))
                                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                        .text_size(px(10.0))
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|app, _, window, cx| {
                                            app.transfer_between_browser_panes(
                                                true, true, window, cx,
                                            );
                                        }))
                                        .child("Move →"),
                                )
                            })
                            .when(sec_sel_count > 0, |row| {
                                row.child(
                                    div()
                                        .id("btn-sec-copy-to-pri")
                                        .px_1p5()
                                        .py(px(1.5))
                                        .rounded_sm()
                                        .bg(rgb(BG_CARD))
                                        .border_1()
                                        .border_color(rgb(BORDER_SUBTLE))
                                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                        .text_size(px(10.0))
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|app, _, window, cx| {
                                            app.transfer_between_browser_panes(
                                                false, false, window, cx,
                                            );
                                        }))
                                        .child(format!("← Copy {sec_sel_count}")),
                                )
                            })
                            .child(
                                div()
                                    .id("btn-sec-swap")
                                    .px_1p5()
                                    .py(px(1.5))
                                    .rounded_sm()
                                    .bg(rgb(BG_CARD))
                                    .border_1()
                                    .border_color(rgb(BORDER_SUBTLE))
                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                    .text_size(px(10.0))
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.swap_browser_panes(window, cx);
                                    }))
                                    .child("⇄ Swap"),
                            )
                            .child(
                                div()
                                    .id("btn-sec-close")
                                    .px_1p5()
                                    .py(px(1.5))
                                    .rounded_sm()
                                    .bg(rgb(BG_CARD))
                                    .hover(|s| s.bg(rgb(0x4c1d24)))
                                    .text_size(px(10.0))
                                    .text_color(rgb(TEXT_MUTED))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.set_browser_split_mode(
                                            BrowserSplitMode::Single,
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child("×"),
                            ),
                    ),
            )
            // Secondary Pane Thumbnail Grid
            .child(
                div()
                    .id("secondary-grid-scroll")
                    .track_scroll(&self.secondary_pane.scroll_handle)
                    .flex_1()
                    .w_full()
                    .overflow_y_scroll()
                    .p_3()
                    .when(self.secondary_pane.photos.is_empty(), |d| {
                        d.flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .child("No photos in Pane 2 — click Open… to pick another folder")
                    })
                    .when(!self.secondary_pane.photos.is_empty(), |d| {
                        d.child(
                            div()
                                .w_full()
                                .flex()
                                .flex_wrap()
                                .gap(px(10.0))
                                .children(self.secondary_pane.photos.iter().enumerate().map(
                                    |(idx, entry)| {
                                        let is_sel =
                                            self.secondary_pane.selected_indices.contains(&idx);
                                        let is_pri = self.secondary_pane.primary_index == Some(idx);
                                        let thumb = self.secondary_pane.thumbnails.get(&entry.path);
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "sec-card-{idx}"
                                            ))))
                                            .w(px(card_w))
                                            .flex()
                                            .flex_col()
                                            .gap(px(4.0))
                                            .p(px(4.0))
                                            .rounded_md()
                                            .bg(if is_sel {
                                                rgb(0x232d3f)
                                            } else {
                                                rgb(0x1b1b1d)
                                            })
                                            .hover(|s| {
                                                s.bg(if is_sel {
                                                    rgb(0x283449)
                                                } else {
                                                    rgb(0x232327)
                                                })
                                            })
                                            .cursor_pointer()
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                                                    let cmd = ev.modifiers.platform
                                                        || ev.modifiers.control;
                                                    let shift = ev.modifiers.shift;
                                                    if ev.click_count >= 2 && !cmd && !shift {
                                                        app.swap_browser_panes(window, cx);
                                                    } else {
                                                        app.select_secondary_photo(
                                                            idx, cmd, shift, cx,
                                                        );
                                                    }
                                                }),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .h(px(thumb_h))
                                                    .rounded_sm()
                                                    .overflow_hidden()
                                                    .bg(rgb(0x111113))
                                                    .border_2()
                                                    .border_color(if is_pri {
                                                        rgb(ACCENT_BLUE)
                                                    } else if is_sel {
                                                        rgb(0x60a5fa)
                                                    } else {
                                                        rgb(0x28282f)
                                                    })
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .child(match thumb {
                                                        Some(t) => img(t.image.clone())
                                                            .size_full()
                                                            .object_fit(if thumb_fill {
                                                                ObjectFit::Cover
                                                            } else {
                                                                ObjectFit::Contain
                                                            })
                                                            .into_any_element(),
                                                        None => div()
                                                            .text_xs()
                                                            .text_color(rgb(TEXT_MUTED))
                                                            .child("…")
                                                            .into_any_element(),
                                                    }),
                                            )
                                            .when(self.show_filename, |card| {
                                                card.child(
                                                    div()
                                                        .w_full()
                                                        .flex()
                                                        .justify_center()
                                                        .text_xs()
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .overflow_hidden()
                                                        .whitespace_nowrap()
                                                        .child(entry.file_name.clone()),
                                                )
                                            })
                                    },
                                )),
                        )
                    }),
            )
    }

    // -------------------------------------------------------------------------
    // Center: Face Recognition Strip + Browser Grid
    // -------------------------------------------------------------------------

    pub(super) fn render_face_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.show_face_bar {
            return div()
                .h(px(26.0))
                .w_full()
                .px_3()
                .flex()
                .items_center()
                .justify_between()
                .bg(rgb(0x1b1b1e))
                .border_b_1()
                .border_color(rgb(0x2d2d33))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .min_w_0()
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
                                .child(format!(
                                    "Faces: {} groups ({} named)",
                                    self.face_db.clusters.iter().filter(|c| !c.ignored).count(),
                                    self.face_db
                                        .clusters
                                        .iter()
                                        .filter(|c| !c.ignored && c.name.is_some())
                                        .count()
                                )),
                        )
                        .children(self.render_face_model_collapsed_indicator()),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .id("btn-expand-faces-collapsed")
                                .size(px(20.0))
                                .rounded_sm()
                                .hover(|s| s.bg(rgb(BG_CARD)))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .tooltip(make_tooltip("Open Face Groups Workspace (Shift+F)"))
                                .on_click(cx.listener(|app, _, window, cx| {
                                    let initial = app.filter_face_cluster;
                                    app.open_expanded_face_view(initial, window, cx);
                                }))
                                .child(icons::icon(icons::EXPAND, 12.0, 0x93c5fd)),
                        )
                        .child(
                            div()
                                .id("btn-teams-collapsed")
                                .size(px(20.0))
                                .rounded_sm()
                                .hover(|s| s.bg(rgb(BG_CARD)))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .tooltip(make_tooltip("Team Manager & Rosters (Shift+T)"))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.active_drawer = if app.active_drawer == ActiveDrawer::Teams
                                    {
                                        ActiveDrawer::None
                                    } else {
                                        ActiveDrawer::Teams
                                    };
                                    cx.notify();
                                }))
                                .child(icons::icon(icons::TEAM_USERS, 12.0, TEXT_SECONDARY)),
                        )
                        .child(
                            div()
                                .id("btn-show-faces")
                                .size(px(20.0))
                                .rounded_sm()
                                .hover(|s| s.bg(rgb(BG_CARD)))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .tooltip(make_tooltip("Show Face Strip (F)"))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.show_face_bar = true;
                                    app.save_workspace_settings();
                                    cx.notify();
                                }))
                                .child(icons::icon(icons::CHEVRON_DOWN, 12.0, TEXT_SECONDARY)),
                        ),
                )
                .into_any_element();
        }

        let visible_clusters: Vec<_> = self
            .face_db
            .clusters
            .iter()
            .filter(|c| !c.ignored)
            .cloned()
            .collect();
        let has_clusters = !visible_clusters.is_empty();

        div()
            .h(px(84.0))
            .w_full()
            .px_3()
            .py_1p5()
            .flex()
            .items_center()
            .gap_2p5()
            .bg(rgb(0x1b1b1e))
            .border_b_1()
            .border_color(rgb(0x2d2d33))
            // Single-row compact action strip for face bar (matches SwiftUI FaceBarView)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .flex_shrink_0()
                    // Live model download progress replaces the scan button (SwiftUI PR #170)
                    .children(self.render_face_model_scan_slot())
                    .child(
                        div()
                            .id("btn-scan-faces")
                            .when(self.face_model_download.is_downloading(), |b| b.hidden())
                            .size(px(28.0))
                            .rounded_md()
                            .bg(rgb(BG_CARD))
                            .border_1()
                            .border_color(if self.is_scanning_faces {
                                rgb(ACCENT_ORANGE)
                            } else {
                                rgb(BORDER_SUBTLE)
                            })
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .tooltip(make_tooltip(if self.is_scanning_faces {
                                "Scanning faces in folder…"
                            } else if has_clusters {
                                "Refine face clusters"
                            } else {
                                "Scan folder for faces"
                            }))
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.scan_faces_in_folder(window, cx);
                            }))
                            .child(icons::icon(
                                if has_clusters {
                                    icons::REFINE
                                } else {
                                    icons::FACE_SCAN
                                },
                                15.0,
                                if self.is_scanning_faces {
                                    ACCENT_ORANGE
                                } else if has_clusters {
                                    0x38bdf8
                                } else {
                                    TEXT_PRIMARY
                                },
                            )),
                    )
                    .child(
                        div()
                            .id("btn-apply-faces")
                            .size(px(28.0))
                            .rounded_md()
                            .bg(rgb(BG_CARD))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .tooltip(make_tooltip("Apply named faces left-to-right into Person Shown"))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.apply_named_faces_to_metadata(cx);
                            }))
                            .child(icons::icon(
                                icons::PERSON_PLUS,
                                15.0,
                                if has_clusters {
                                    TEXT_PRIMARY
                                } else {
                                    TEXT_MUTED
                                },
                            )),
                    )
                    .when(has_clusters, |row| {
                        let merging = self.merge_source_cluster.is_some();
                        row.child(
                            div()
                                .id("btn-faces-merge")
                                .size(px(28.0))
                                .rounded_md()
                                .bg(if merging {
                                    rgb(0x283a56)
                                } else {
                                    rgb(BG_CARD)
                                })
                                .border_1()
                                .border_color(if merging {
                                    rgb(ACCENT_BLUE)
                                } else {
                                    rgb(BORDER_SUBTLE)
                                })
                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .tooltip(make_tooltip(if merging {
                                    "Merging face groups — click source then target (click again to cancel)"
                                } else {
                                    "Merge two face groups"
                                }))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    if app.merge_source_cluster.take().is_some() {
                                        app.status_message = "Cancelled face merge".to_string();
                                    } else if let Some(cid) = app.filter_face_cluster {
                                        app.merge_source_cluster = Some(cid);
                                        app.status_message =
                                            "Click another face group to merge into it".to_string();
                                    } else {
                                        app.merge_source_cluster = Some(crate::face_id::FaceId::NIL);
                                        app.status_message =
                                            "Merge mode: click source face group, then target group"
                                                .to_string();
                                    }
                                    cx.notify();
                                }))
                                .child(icons::icon(
                                    icons::MERGE,
                                    15.0,
                                    if merging { ACCENT_BLUE } else { TEXT_PRIMARY },
                                )),
                        )
                        .child(
                            div()
                                .id("btn-faces-more")
                                .size(px(28.0))
                                .rounded_md()
                                .bg(rgb(BG_CARD))
                                .border_1()
                                .border_color(rgb(BORDER_SUBTLE))
                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .tooltip(make_tooltip("Clear face filter or restore hidden face groups"))
                                .on_click(cx.listener(|app, _, window, cx| {
                                    app.merge_source_cluster = None;
                                    if app.filter_face_cluster.take().is_some() {
                                        app.prune_selection_to_visible(window);
                                        app.status_message = "Cleared face filter".to_string();
                                    } else {
                                        for c in &mut app.face_db.clusters {
                                            c.ignored = false;
                                        }
                                        app.save_face_db_logged();
                                        app.status_message =
                                            "Restored all hidden face groups".to_string();
                                    }
                                    cx.notify();
                                }))
                                .child(icons::icon(icons::RESET_ARROW, 14.0, TEXT_PRIMARY)),
                        )
                        .child(
                            div()
                                .id("btn-faces-expand")
                                .size(px(28.0))
                                .rounded_md()
                                .bg(if self.mode == ViewMode::Faces {
                                    rgb(0x283a56)
                                } else {
                                    rgb(BG_CARD)
                                })
                                .border_1()
                                .border_color(if self.mode == ViewMode::Faces {
                                    rgb(ACCENT_BLUE)
                                } else {
                                    rgb(BORDER_SUBTLE)
                                })
                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .tooltip(make_tooltip(
                                    "Face Groups View (Shift+F) — inspect, split, move, and set key faces",
                                ))
                                .on_click(cx.listener(|app, _, window, cx| {
                                    let initial = app.filter_face_cluster;
                                    app.open_expanded_face_view(initial, window, cx);
                                }))
                                .child(icons::icon(
                                    icons::EXPAND,
                                    14.0,
                                    if self.mode == ViewMode::Faces {
                                        ACCENT_BLUE
                                    } else {
                                        TEXT_PRIMARY
                                    },
                                )),
                        )
                    })
                    .child(
                        div()
                            .id("btn-faces-known-people")
                            .size(px(28.0))
                            .rounded_md()
                            .bg(rgb(BG_CARD))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .tooltip(make_tooltip(format!(
                                "Known People Database ({} saved)",
                                self.known_people.people.len()
                            )))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.set_main_view_mode(ViewMode::KnownPeople);
                                if app.known_people_selected_ids.is_empty()
                                    && let Some(first) = app.known_people.people.first()
                                {
                                    app.known_people_selected_ids.insert(first.id);
                                    app.known_people_rename_buf.set_value(&first.name);
                                }
                                cx.notify();
                            }))
                            .child(icons::icon(icons::BOOKMARK_STAR, 14.0, 0x86efac)),
                    )
                    .child({
                        let teams_open = self.active_drawer == ActiveDrawer::Teams;
                        let active_teams = self.team_store.active_team_ids.len();
                        div()
                            .id("btn-faces-teams")
                            .relative()
                            .size(px(28.0))
                            .rounded_md()
                            .bg(if teams_open {
                                rgb(0x283a56)
                            } else {
                                rgb(BG_CARD)
                            })
                            .border_1()
                            .border_color(if teams_open || active_teams > 0 {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(BORDER_SUBTLE)
                            })
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .tooltip(make_tooltip(if active_teams > 0 {
                                format!("Team Manager & Rosters (Shift+T) — {active_teams} active")
                            } else {
                                "Team Manager & Rosters (Shift+T) — jersey/code lookup".to_string()
                            }))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.active_drawer = if app.active_drawer == ActiveDrawer::Teams {
                                    ActiveDrawer::None
                                } else {
                                    ActiveDrawer::Teams
                                };
                                cx.notify();
                            }))
                            .child(icons::icon(
                                icons::TEAM_USERS,
                                15.0,
                                if teams_open || active_teams > 0 {
                                    0x93c5fd
                                } else {
                                    TEXT_PRIMARY
                                },
                            ))
                            .when(active_teams > 0, |b| {
                                b.child(
                                    div()
                                        .absolute()
                                        .top(px(-2.0))
                                        .right(px(-2.0))
                                        .size(px(8.0))
                                        .rounded_full()
                                        .bg(rgb(ACCENT_BLUE)),
                                )
                            })
                    }),
            )
            // Middle: scrollable square-rounded portrait cards with count pill
            .child(
                div()
                    .id("face-clusters-scroll")
                    .flex_1()
                    .h_full()
                    .overflow_x_scroll()
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .when_some(self.render_face_model_bar_notice(cx), |row, notice| {
                        row.child(notice).when(has_clusters, |row| {
                            row.child(
                                div()
                                    .flex_shrink_0()
                                    .w(px(1.0))
                                    .h(px(52.0))
                                    .mx_1()
                                    .bg(rgb(0x2d2d33)),
                            )
                        })
                    })
                    .children(visible_clusters.into_iter().map(|cluster| {
                        let cid = cluster.id;
                        let is_filtered = self.filter_face_cluster == Some(cid);
                        let is_renaming =
                            self.active_input == Some(InputFieldId::RenameFaceCluster(cid));
                        let avatar = self.face_avatars.get(&cid).cloned();
                        let label = cluster.name.clone().unwrap_or_else(|| "?".to_string());
                        let count = cluster.face_ids.len();

                        div()
                            .id(ElementId::Name(SharedString::from(format!(
                                "face-card-{cid}"
                            ))))
                            .w(px(64.0))
                            .flex_shrink_0()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(3.0))
                            .child(
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "face-av-{cid}"
                                    ))))
                                    .size(px(56.0))
                                    .rounded_md()
                                    .overflow_hidden()
                                    .bg(rgb(0x26262c))
                                    .border_2()
                                    .border_color(if self.merge_source_cluster == Some(cid) {
                                        rgb(ACCENT_ORANGE)
                                    } else if is_filtered {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(0x2a2a31)
                                    })
                                    .relative()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |app, ev: &gpui::ClickEvent, window, cx| {
                                        if ev.click_count() >= 2 && app.merge_source_cluster.is_none()
                                        {
                                            app.open_expanded_face_view(Some(cid), window, cx);
                                            return;
                                        }
                                        if let Some(src) = app.merge_source_cluster {
                                            if src.is_nil() {
                                                app.merge_source_cluster = Some(cid);
                                                app.status_message =
                                                    "Now click the destination face group to merge into"
                                                        .to_string();
                                            } else if src == cid {
                                                app.merge_source_cluster = None;
                                                app.status_message =
                                                    "Cancelled face merge".to_string();
                                            } else {
                                                app.face_db.merge_clusters(src, cid);
                                                if app.filter_face_cluster == Some(src) {
                                                    app.filter_face_cluster = Some(cid);
                                                }
                                                app.merge_source_cluster = None;
                                                app.save_face_db_logged();
                                                app.status_message =
                                                    "Merged face groups".to_string();
                                            }
                                            cx.notify();
                                            return;
                                        }
                                        app.filter_face_cluster =
                                            if app.filter_face_cluster == Some(cid) {
                                                None
                                            } else {
                                                Some(cid)
                                            };
                                        app.prune_selection_to_visible(window);
                                        cx.notify();
                                    }))
                                    .on_mouse_down(
                                        MouseButton::Right,
                                        cx.listener(move |app, _, _, cx| {
                                            app.face_db.set_ignored(cid, true);
                                            if app.filter_face_cluster == Some(cid) {
                                                app.filter_face_cluster = None;
                                            }
                                            app.save_face_db_logged();
                                            app.status_message =
                                                "Hidden face group (click More to restore)"
                                                    .to_string();
                                            cx.notify();
                                        }),
                                    )
                                    .child(match avatar {
                                        Some(av) => img(av)
                                            .size_full()
                                            .object_fit(ObjectFit::Cover)
                                            .into_any_element(),
                                        None => div()
                                            .size_full()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_xs()
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(format!("{count}"))
                                            .into_any_element(),
                                    })
                                    .when(count > 1, |box_el| {
                                        box_el.child(
                                            div()
                                                .absolute()
                                                .top(px(2.0))
                                                .right(px(2.0))
                                                .px(px(4.0))
                                                .rounded_full()
                                                .bg(rgba(0x161618e0))
                                                .text_xs()
                                                .text_color(rgb(0xffffff))
                                                .child(format!("{count}")),
                                        )
                                    })
                                    .child(
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "face-open-exp-{cid}"
                                            ))))
                                            .absolute()
                                            .bottom(px(2.0))
                                            .right(px(2.0))
                                            .size(px(16.0))
                                            .rounded_sm()
                                            .bg(rgba(0x161618d8))
                                            .hover(|s| s.bg(rgb(ACCENT_BLUE)))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .tooltip(make_tooltip(
                                                "Inspect all faces in this group (or double-click)",
                                            ))
                                            .on_click(cx.listener(move |app, _, window, cx| {
                                                cx.stop_propagation();
                                                app.open_expanded_face_view(Some(cid), window, cx);
                                            }))
                                            .child(icons::icon(icons::EXPAND, 9.5, 0xffffff)),
                                    ),
                            )
                            .child(if is_renaming {
                                div()
                                    .w_full()
                                    .px_1()
                                    .rounded_sm()
                                    .bg(rgb(BG_INPUT))
                                    .border_1()
                                    .border_color(rgb(ACCENT_BLUE))
                                    .text_xs()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(self.face_rename_buf.display_with_caret(true))
                                    .into_any_element()
                            } else {
                                let name_for_edit = cluster.name.clone().unwrap_or_default();
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "face-edit-{cid}"
                                    ))))
                                    .w_full()
                                    .flex()
                                    .justify_center()
                                    .text_xs()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_color(if cluster.name.is_some() {
                                        rgb(TEXT_PRIMARY)
                                    } else {
                                        rgb(TEXT_MUTED)
                                    })
                                    .cursor_text()
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        app.face_rename_buf.set_value(name_for_edit.clone());
                                        app.active_input =
                                            Some(InputFieldId::RenameFaceCluster(cid));
                                        cx.notify();
                                    }))
                                    .child(label)
                                    .into_any_element()
                            })
                    })),
            )
            // Right: Hide button
            .child(
                div()
                    .id("btn-hide-faces")
                    .size(px(24.0))
                    .rounded_sm()
                    .hover(|s| s.bg(rgb(BG_CARD)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .tooltip(make_tooltip("Hide Face Strip (F)"))
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.show_face_bar = false;
                        app.save_workspace_settings();
                        cx.notify();
                    }))
                    .child(icons::icon(icons::CHEVRON_UP, 13.0, TEXT_MUTED)),
            )
            .into_any_element()
    }

    pub(super) fn render_browser_tab_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tabs: Vec<(usize, String, bool)> = if !self.browser_tabs.is_empty() {
            self.browser_tabs
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    let label = p
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("Folder")
                        .to_string();
                    (i, label, i == self.active_tab_index)
                })
                .collect()
        } else {
            let label = self
                .current_dir
                .as_ref()
                .and_then(|p| p.file_name().and_then(|s| s.to_str()))
                .unwrap_or("No Folder")
                .to_string();
            vec![(0, label, true)]
        };
        let can_close_tabs = !self.browser_tabs.is_empty();
        let is_split = self.browser_split_mode != BrowserSplitMode::Single;

        div()
            .id("browser-always-tab-bar")
            .h(px(28.0))
            .w_full()
            .flex_shrink_0()
            .bg(rgb(0x1d1d21))
            .border_b_1()
            .border_color(rgb(0x2d2d33))
            .flex()
            .items_center()
            .justify_between()
            .overflow_hidden()
            // Left: Folder Tabs + New Tab (+)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .children(tabs.into_iter().map(|(ti, label, active)| {
                        div()
                            .id(ElementId::Name(SharedString::from(format!(
                                "browser-tab-{ti}"
                            ))))
                            .h_full()
                            .min_w(px(76.0))
                            .max_w(px(196.0))
                            .px(px(10.0))
                            .relative()
                            .bg(if active {
                                rgb(0x222c3d)
                            } else {
                                rgb(0x1d1d21)
                            })
                            .hover(|s| {
                                s.bg(if active {
                                    rgb(0x263348)
                                } else {
                                    rgb(0x25252b)
                                })
                            })
                            .border_r_1()
                            .border_color(rgb(0x2d2d33))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .on_click(cx.listener(move |app, _, window, cx| {
                                app.tab_context_menu = None;
                                if ti < app.browser_tabs.len() {
                                    app.switch_browser_tab(ti, window, cx);
                                }
                            }))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |app, ev: &MouseDownEvent, _, cx| {
                                    app.toolbar_popover = ToolbarPopover::None;
                                    app.context_menu = None;
                                    if ti < app.browser_tabs.len() {
                                        app.tab_context_menu = Some((ti, ev.position));
                                        cx.notify();
                                    }
                                }),
                            )
                            .child(icons::icon(
                                icons::FOLDER,
                                11.5,
                                if active { ACCENT_BLUE } else { TEXT_SECONDARY },
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_xs()
                                    .font_weight(if active {
                                        gpui::FontWeight::MEDIUM
                                    } else {
                                        gpui::FontWeight::NORMAL
                                    })
                                    .text_color(if active {
                                        rgb(TEXT_PRIMARY)
                                    } else {
                                        rgb(TEXT_SECONDARY)
                                    })
                                    .child(label),
                            )
                            .when(can_close_tabs, |tab| {
                                tab.child(
                                    div()
                                        .id(ElementId::Name(SharedString::from(format!(
                                            "browser-tab-close-{ti}"
                                        ))))
                                        .flex_shrink_0()
                                        .px(px(2.0))
                                        .text_xs()
                                        .text_color(rgb(TEXT_MUTED))
                                        .hover(|s| s.text_color(rgb(0xfca5a5)))
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation()
                                        })
                                        .on_click(cx.listener(move |app, _, window, cx| {
                                            app.close_browser_tab(ti, window, cx);
                                        }))
                                        .child("×"),
                                )
                            })
                            // Active tab accent bottom indicator bar (SwiftUI BrowserPaneTab)
                            .when(active, |tab| {
                                tab.child(
                                    div()
                                        .absolute()
                                        .left_0()
                                        .right_0()
                                        .bottom_0()
                                        .h(px(2.0))
                                        .bg(rgb(ACCENT_BLUE)),
                                )
                            })
                    }))
                    .child(
                        div()
                            .id("browser-tab-new")
                            .mx(px(4.0))
                            .size(px(22.0))
                            .rounded_sm()
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .cursor_pointer()
                            .tooltip(make_tooltip("New Browser Tab"))
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.open_new_browser_tab(window, cx);
                            }))
                            .child("+"),
                    ),
            )
            // Right: Split Right / Split Down / Merge All Splits buttons (SwiftUI BrowserPaneTabBar)
            .child(
                div()
                    .flex_shrink_0()
                    .px(px(6.0))
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .child(
                        div()
                            .id("tabbar-split-right")
                            .size(px(22.0))
                            .rounded_sm()
                            .bg(if self.browser_split_mode == BrowserSplitMode::SideBySide {
                                rgb(0x253858)
                            } else {
                                rgb(0x1d1d21)
                            })
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .tooltip(make_tooltip("Split Right (Side-by-Side)"))
                            .on_click(cx.listener(|app, _, window, cx| {
                                let target = if app.browser_split_mode == BrowserSplitMode::SideBySide
                                {
                                    BrowserSplitMode::Single
                                } else {
                                    BrowserSplitMode::SideBySide
                                };
                                app.set_browser_split_mode(target, window, cx);
                            }))
                            .child(icons::icon(
                                icons::SPLIT_RIGHT,
                                12.5,
                                if self.browser_split_mode == BrowserSplitMode::SideBySide {
                                    0x93c5fd
                                } else {
                                    TEXT_SECONDARY
                                },
                            )),
                    )
                    .child(
                        div()
                            .id("tabbar-split-down")
                            .size(px(22.0))
                            .rounded_sm()
                            .bg(if self.browser_split_mode == BrowserSplitMode::Stacked {
                                rgb(0x253858)
                            } else {
                                rgb(0x1d1d21)
                            })
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .tooltip(make_tooltip("Split Down (Stacked)"))
                            .on_click(cx.listener(|app, _, window, cx| {
                                let target = if app.browser_split_mode == BrowserSplitMode::Stacked {
                                    BrowserSplitMode::Single
                                } else {
                                    BrowserSplitMode::Stacked
                                };
                                app.set_browser_split_mode(target, window, cx);
                            }))
                            .child(icons::icon(
                                icons::SPLIT_DOWN,
                                12.5,
                                if self.browser_split_mode == BrowserSplitMode::Stacked {
                                    0x93c5fd
                                } else {
                                    TEXT_SECONDARY
                                },
                            )),
                    )
                    .when(is_split, |row| {
                        row.child(
                            div()
                                .id("tabbar-merge-splits")
                                .size(px(22.0))
                                .rounded_sm()
                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .tooltip(make_tooltip("Merge Splits into Single Pane"))
                                .on_click(cx.listener(|app, _, window, cx| {
                                    app.set_browser_split_mode(BrowserSplitMode::Single, window, cx);
                                }))
                                .child(icons::icon(icons::MERGE_TABS, 12.5, TEXT_SECONDARY)),
                        )
                    }),
            )
    }

    fn render_browser_subfolders_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.subfolders.len();
        div()
            .id("browser-subfolders-bar")
            .h(px(32.0))
            .w_full()
            .flex_shrink_0()
            .px_3()
            .bg(rgb(0x1a1a1f))
            .border_b_1()
            .border_color(rgb(0x2a2a32))
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_size(px(11.0))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(icons::icon(icons::FOLDER, 11.5, TEXT_MUTED))
                    .child(format!("Sub-folders ({count})")),
            )
            .child(
                div()
                    .id("browser-subfolders-scroll")
                    .flex_1()
                    .min_w_0()
                    .overflow_x_scroll()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .children(self.subfolders.iter().enumerate().map(|(i, sub)| {
                        let name = sub
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or("Folder")
                            .to_string();
                        let sub_path = sub.clone();
                        let tip = format!("Open {name}");
                        div()
                            .id(ElementId::Name(SharedString::from(format!(
                                "browser-subbar-{i}"
                            ))))
                            .on_mouse_down(MouseButton::Right, {
                                let dir = sub.clone();
                                cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                                    app.open_subfolder_bar_menu(dir.clone(), ev.position, window, cx);
                                })
                            })
                            .flex_shrink_0()
                            .px_2()
                            .py(px(3.0))
                            .rounded_md()
                            .bg(rgb(0x24242b))
                            .border_1()
                            .border_color(rgb(0x32323c))
                            .hover(|s| {
                                s.bg(rgb(0x2c2c36))
                                    .border_color(rgb(ACCENT_BLUE))
                            })
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_size(px(11.0))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(rgb(TEXT_PRIMARY))
                            .cursor_pointer()
                            .tooltip(make_tooltip(tip))
                            .on_click(cx.listener(move |app, _, window, cx| {
                                app.load_directory(sub_path.clone(), window, cx);
                            }))
                            .child(icons::icon(icons::FOLDER, 11.0, ACCENT_BLUE))
                            .child(name)
                    })),
            )
    }

    pub(super) fn render_browser_center(&self, cx: &mut Context<Self>) -> impl IntoElement {
        if self.photos.is_empty() {
            // Keep face bar & browser tab bar mounted even on empty folders so switching between
            // empty and populated folders never shifts the grid or tab bar vertically (3.0.0-beta.9/10).
            if let Some(ref open_dir) = self.current_dir
                && !self.subfolders.is_empty()
            {
                let folder_name = open_dir
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("This Folder")
                    .to_string();
                let count = self.subfolders.len();
                let noun = if count == 1 {
                    "sub-folder"
                } else {
                    "sub-folders"
                };
                return div()
                    .flex_1()
                    .h_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .bg(rgb(BG_CANVAS))
                    .child(self.render_face_bar(cx))
                    .child(self.render_browser_tab_bar(cx))
                    .child(
                        div()
                            .id("empty-folder-subfolders-scroll")
                            .flex_1()
                            .w_full()
                            .overflow_y_scroll()
                            .p_6()
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap_4()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap_1p5()
                                    .child(icons::icon(icons::FOLDER, 32.0, TEXT_MUTED))
                                    .child(
                                        div()
                                            .text_base()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child(format!("No Images in {folder_name}")),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .child(format!(
                                                "This folder contains {count} {noun}. Choose one to open:"
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .max_w(px(720.0))
                                    .flex()
                                    .flex_wrap()
                                    .justify_center()
                                    .gap_2p5()
                                    .children(self.subfolders.iter().enumerate().map(|(i, sub)| {
                                        let name = sub
                                            .file_name()
                                            .and_then(|s| s.to_str())
                                            .unwrap_or("Folder")
                                            .to_string();
                                        let sub_path = sub.clone();
                                        let tip = format!("Open {name}");
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "empty-subcard-{i}"
                                            ))))
                                            .on_mouse_down(MouseButton::Right, {
                                                let dir = sub.clone();
                                                cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                                                    app.open_subfolder_bar_menu(dir.clone(), ev.position, window, cx);
                                                })
                                            })
                                            .w(px(190.0))
                                            .px_3()
                                            .py_2p5()
                                            .rounded_md()
                                            .bg(rgb(0x212126))
                                            .border_1()
                                            .border_color(rgb(0x32323c))
                                            .hover(|s| {
                                                s.bg(rgb(0x282c38))
                                                    .border_color(rgb(ACCENT_BLUE))
                                            })
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .cursor_pointer()
                                            .tooltip(make_tooltip(tip))
                                            .on_click(cx.listener(move |app, _, window, cx| {
                                                app.load_directory(sub_path.clone(), window, cx);
                                            }))
                                            .child(icons::icon(icons::FOLDER, 18.0, ACCENT_BLUE))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .overflow_hidden()
                                                    .whitespace_nowrap()
                                                    .text_ellipsis()
                                                    .text_xs()
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(rgb(TEXT_PRIMARY))
                                                    .child(name),
                                            )
                                            .child(icons::icon(
                                                icons::CHEVRON_RIGHT,
                                                10.0,
                                                TEXT_MUTED,
                                            ))
                                    })),
                            )
                            .child(
                                div()
                                    .id("empty-sub-open-another")
                                    .px_3()
                                    .py_1p5()
                                    .rounded_md()
                                    .bg(rgb(BG_CARD))
                                    .border_1()
                                    .border_color(rgb(BORDER_SUBTLE))
                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                    .text_xs()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.open_folder_picker(window, cx);
                                    }))
                                    .child("Open Another Folder"),
                            ),
                    )
                    .into_any_element();
            }

            return div()
                .flex_1()
                .h_full()
                .flex()
                .flex_col()
                .overflow_hidden()
                .bg(rgb(BG_CANVAS))
                .child(self.render_face_bar(cx))
                .child(self.render_browser_tab_bar(cx))
                .child(
                    div()
                        .flex_1()
                        .w_full()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap_3()
                        .child(icons::icon(icons::FOLDER, 28.0, TEXT_MUTED))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(rgb(TEXT_SECONDARY))
                                .child("No Folder Open"),
                        )
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .mt_1()
                                .child(
                                    div()
                                        .id("empty-open")
                                        .size(px(36.0))
                                        .rounded_md()
                                        .bg(rgb(ACCENT_BLUE))
                                        .hover(|s| s.bg(rgb(0x2563eb)))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .tooltip(make_tooltip("Open Photo Folder (O)"))
                                        .on_click(cx.listener(|app, _, window, cx| {
                                            app.open_folder_picker(window, cx);
                                        }))
                                        .child(icons::icon(icons::FOLDER, 17.0, 0xffffff)),
                                )
                                .child(
                                    div()
                                        .id("empty-ingest")
                                        .size(px(36.0))
                                        .rounded_md()
                                        .bg(rgb(BG_CARD))
                                        .border_1()
                                        .border_color(rgb(BORDER_SUBTLE))
                                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .tooltip(make_tooltip("Ingest from SD Card / Volume (⇧⌘I)"))
                                        .on_click(cx.listener(|app, _, _, cx| {
                                            app.active_drawer = ActiveDrawer::Ingest;
                                            cx.notify();
                                        }))
                                        .child(icons::icon(icons::INGEST, 17.0, TEXT_PRIMARY)),
                                )
                                .child(
                                    div()
                                        .id("empty-demo")
                                        .size(px(36.0))
                                        .rounded_md()
                                        .bg(rgb(BG_CARD))
                                        .border_1()
                                        .border_color(rgb(BORDER_SUBTLE))
                                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .tooltip(make_tooltip("Load Demo Assignment"))
                                        .on_click(cx.listener(|app, _, window, cx| {
                                            app.load_demo_samples(window, cx);
                                        }))
                                        .child(icons::icon(icons::PHOTO_FRAME, 17.0, TEXT_PRIMARY)),
                                ),
                        ),
                )
                .into_any_element();
        }

        let visible = self.visible_indices();
        let total_photos = self.photos.len();
        let card_w = self.thumb_card_width;
        let thumb_h = self.thumb_height();
        let thumb_fill = self.thumb_fill;

        let grid_width_cell = self.grid_width.clone();
        let grid = div()
            .id("browser-grid-scroll")
            .track_scroll(&self.browser_scroll_handle)
            .flex_1()
            .w_full()
            .overflow_y_scroll()
            .relative()
            .pt_3p5()
            .px_3p5()
            // Bottom overlay clearance (PR #160/#161) so last row stars & labels stay above bottom controls
            .pb(px(44.0))
            .bg(rgb(0x1b1b1d))
            .child(
                canvas(
                    move |bounds, _, _| {
                        let w: f32 = bounds.size.width.into();
                        if w > 100.0 {
                            grid_width_cell.set(w);
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .gap(px(14.0))
                    .children(visible.iter().copied().map(|idx| {
                        let entry = &self.photos[idx];
                        let is_selected = self.selected_indices.contains(&idx);
                        let is_primary = self.primary_index == Some(idx);
                        let meta = self.metadata_map.get(&entry.path);
                        let rating = meta.map(|m| m.rating).unwrap_or(0);
                        let is_rejected = meta.map(|m| m.rejected).unwrap_or(false);
                        let color_label = meta.map(|m| m.color_label).unwrap_or(ColorLabel::None);
                        let has_meta = meta
                            .map(|m| m.has_descriptive_content())
                            .unwrap_or(false);
                        let is_paired_raw = self.is_paired_raw_card(idx);
                        let is_edited = self
                            .edits
                            .get(&entry.path)
                            .map(|e| !e.is_identity())
                            .unwrap_or(false);
                        let is_auto_draft_unsure = self.auto_draft_unsure.contains(&entry.path);
                        let is_uploaded = self.uploaded_tracker.is_uploaded(&entry.file_name);
                        let has_c2pa = self
                            .technical_map
                            .get(&entry.path)
                            .map(|t| t.has_c2pa)
                            .unwrap_or(false);
                        let sim_badge = if self.sort_field == SortField::Similarity {
                            if self.similarity_ref.as_ref() == Some(&entry.path) {
                                Some(("REF".to_string(), true))
                            } else {
                                self.similarity_scores
                                    .get(&entry.path)
                                    .map(|&s| (format!("{:.0}%", s * 100.0), false))
                            }
                        } else {
                            None
                        };
                        let thumb = self.thumbnails.get(&entry.path);
                        let proportional_card_w = if self.browser_proportional_rows {
                            let aspect = self
                                .technical_map
                                .get(&entry.path)
                                .and_then(|t| {
                                    if t.width > 0 && t.height > 0 {
                                        Some(t.width as f32 / t.height as f32)
                                    } else {
                                        None
                                    }
                                })
                                .unwrap_or(1.42)
                                .clamp(0.62, 1.85);
                            (thumb_h * aspect + 8.0).clamp(card_w * 0.58, card_w * 1.65)
                        } else {
                            card_w
                        };
                        let label_border_hex = if self.thumb_color_border
                            && color_label != ColorLabel::None
                            && !is_primary
                            && !is_selected
                        {
                            Some(color_label.rgb_hex())
                        } else {
                            None
                        };

                        div()
                            .id(ElementId::Name(SharedString::from(format!("card-{idx}"))))
                            .w(px(proportional_card_w))
                            .flex()
                            .flex_col()
                            .gap(px(5.0))
                            .p(px(4.0))
                            .rounded_md()
                            .bg(if is_selected {
                                rgb(0x232d3f)
                            } else {
                                rgb(0x1b1b1d)
                            })
                            .hover(|s| {
                                s.bg(if is_selected {
                                    rgb(0x283449)
                                } else {
                                    rgb(0x232327)
                                })
                            })
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                                    app.active_input = None;
                                    app.context_menu = None;
                                    app.toolbar_popover = ToolbarPopover::None;
                                    let cmd = ev.modifiers.platform || ev.modifiers.control;
                                    let shift = ev.modifiers.shift;
                                    if ev.click_count >= 2 && !cmd && !shift {
                                        app.open_in_editor(idx, window, cx);
                                    } else {
                                        app.select_photo(idx, cmd, shift, window, cx);
                                    }
                                }),
                            )
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                                    app.toolbar_popover = ToolbarPopover::None;
                                    app.open_photo_context_menu(idx, ev.position, window, cx);
                                }),
                            )
                            // Thumbnail box
                            .child(
                                div()
                                    .w_full()
                                    .h(px(thumb_h))
                                    .rounded_sm()
                                    .overflow_hidden()
                                    .bg(rgb(0x111113))
                                    .border_2()
                                    .border_color(if is_primary {
                                        rgb(ACCENT_BLUE)
                                    } else if is_selected {
                                        rgb(0x60a5fa)
                                    } else if let Some(lbl_hex) = label_border_hex {
                                        rgb(lbl_hex)
                                    } else {
                                        rgb(0x1b1b1d)
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .relative()
                                    .child(match thumb {
                                        Some(t) => img(t.image.clone())
                                            .size_full()
                                            .object_fit(if thumb_fill {
                                                ObjectFit::Cover
                                            } else {
                                                ObjectFit::Contain
                                            })
                                            .into_any_element(),
                                        None => div()
                                            .text_xs()
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(
                                                if self.failed_thumbnails.contains(&entry.path) {
                                                    "No Preview"
                                                } else {
                                                    "Loading..."
                                                },
                                            )
                                            .into_any_element(),
                                    })
                                    // Optional top-left format badge (+ RAW+JPG pair / CR / REJ pill)
                                    .when(self.show_format_badge || is_paired_raw || is_rejected || has_c2pa, |box_el| {
                                        box_el.child(
                                            div()
                                                .absolute()
                                                .top(px(5.0))
                                                .left(px(5.0))
                                                .flex()
                                                .items_center()
                                                .gap(px(3.0))
                                                .when(self.show_format_badge || is_paired_raw, |row| {
                                                    row.child(
                                                        div()
                                                            .px_1p5()
                                                            .py(px(1.0))
                                                            .rounded_sm()
                                                            .bg(if entry.is_raw {
                                                                rgba(0xd98a36d8)
                                                            } else {
                                                                rgba(0x28282dc8)
                                                            })
                                                            .text_color(rgb(0xffffff))
                                                            .text_xs()
                                                            .child(if is_paired_raw {
                                                                format!("{}+JPG", entry.extension)
                                                            } else {
                                                                entry.extension.clone()
                                                            }),
                                                    )
                                                })
                                                .when(has_c2pa, |row| {
                                                    row.child(
                                                        div()
                                                            .px_1p5()
                                                            .py(px(1.0))
                                                            .rounded_sm()
                                                            .bg(rgba(0x0f766ee8))
                                                            .text_color(rgb(0xecfeff))
                                                            .text_xs()
                                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                                            .child("CR"),
                                                    )
                                                })
                                                .when(is_rejected, |row| {
                                                    row.child(
                                                        div()
                                                            .px_1p5()
                                                            .py(px(1.0))
                                                            .rounded_sm()
                                                            .bg(rgba(0xe5484de6))
                                                            .text_color(rgb(0xffffff))
                                                            .text_xs()
                                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                                            .child("REJ"),
                                                    )
                                                }),
                                        )
                                    })
                                    // Top-right status badges (Blue Uploaded Check + Orange IPTC + Purple Edited!)
                                    .child(
                                        div()
                                            .absolute()
                                            .top(px(5.0))
                                            .right(px(5.0))
                                            .flex()
                                            .flex_col()
                                            .gap(px(4.0))
                                            .when(is_uploaded, |col| {
                                                col.child(
                                                    div()
                                                        .size(px(18.0))
                                                        .rounded_full()
                                                        .bg(rgb(ACCENT_BLUE))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .child(icons::icon(
                                                            icons::CHECK,
                                                            11.0,
                                                            0xffffff,
                                                        )),
                                                )
                                            })
                                            .when(has_meta, |col| {
                                                col.child(
                                                    div()
                                                        .size(px(18.0))
                                                        .rounded_full()
                                                        .bg(rgb(ACCENT_ORANGE))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .child(icons::icon(
                                                            icons::LINES_BADGE,
                                                            11.0,
                                                            0xffffff,
                                                        )),
                                                )
                                            })
                                            .when(is_edited, |col| {
                                                col.child(
                                                    div()
                                                        .size(px(18.0))
                                                        .rounded_full()
                                                        .bg(rgb(0xd946ef))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .child(icons::icon(
                                                            icons::EDIT_SPARK,
                                                            11.0,
                                                            0xffffff,
                                                        )),
                                                )
                                            })
                                            .when(is_auto_draft_unsure, |col| {
                                                col.child(
                                                    div()
                                                        .size(px(18.0))
                                                        .rounded_full()
                                                        .bg(rgb(0xd97706))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .text_size(px(10.0))
                                                        .font_weight(gpui::FontWeight::BOLD)
                                                        .text_color(rgb(0xffffff))
                                                        .child("!"),
                                                )
                                            }),
                                    )
                                    .when_some(sim_badge, |box_el, (label, is_ref)| {
                                        box_el.child(
                                            div()
                                                .absolute()
                                                .bottom(px(5.0))
                                                .left(px(5.0))
                                                .px_1p5()
                                                .py(px(1.0))
                                                .rounded_sm()
                                                .bg(if is_ref {
                                                    rgba(0x3b82f6e0)
                                                } else {
                                                    rgba(0x141418d8)
                                                })
                                                .text_color(rgb(0xffffff))
                                                .text_xs()
                                                .child(label),
                                        )
                                    }),
                            )
                            // Centered Filename + Stars + Color Pill footer (matching Screenshot 2)
                            .child(
                                div()
                                    .px_1()
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.0))
                                    .when(self.show_filename, |col| {
                                        col.child(
                                            div()
                                                .w_full()
                                                .flex()
                                                .justify_center()
                                                .text_xs()
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .overflow_hidden()
                                                .whitespace_nowrap()
                                                .child(entry.file_name.clone()),
                                        )
                                    })
                                    .when(rating > 0 || color_label != ColorLabel::None, |col| {
                                        col.child(
                                            div()
                                                .h(px(14.0))
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .child(if self.thumb_compact_stars && rating > 0 {
                                                    div()
                                                        .px_1()
                                                        .py(px(0.5))
                                                        .rounded_sm()
                                                        .bg(rgb(0x2b2517))
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(2.0))
                                                        .text_size(px(10.0))
                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                        .text_color(rgb(ACCENT_STAR))
                                                        .child(icons::icon(
                                                            icons::STAR_FILLED,
                                                            9.5,
                                                            ACCENT_STAR,
                                                        ))
                                                        .child(format!("{rating}"))
                                                        .into_any_element()
                                                } else {
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(1.0))
                                                        .children((1u8..=rating).map(|_| {
                                                            icons::icon(
                                                                icons::STAR_FILLED,
                                                                11.0,
                                                                ACCENT_STAR,
                                                            )
                                                        }))
                                                        .into_any_element()
                                                })
                                                .when(color_label != ColorLabel::None, |row| {
                                                    let swatch_w = (self.thumb_card_width * 0.22)
                                                        .clamp(24.0, 64.0);
                                                    row.child(
                                                        div()
                                                            .w(px(swatch_w))
                                                            .h(px(9.0))
                                                            .rounded_sm()
                                                            .bg(rgb(color_label.rgb_hex())),
                                                    )
                                                }),
                                        )
                                    }),
                            )
                    })),
            );

        // Unified Bottom Footer matching Screenshot 1 & 2 ("2 of 18 images (i)" + Continuous Thumbnail Slider)
        let count_text = if visible.len() == total_photos {
            format!("{total_photos} images")
        } else {
            format!("{} of {total_photos} images", visible.len())
        };
        let total_faces = self.face_db.detections.len();
        let active_groups = self
            .face_db
            .clusters
            .iter()
            .filter(|c| !c.ignored)
            .count();
        let face_summary = if total_faces > 0 {
            Some(format!("{total_faces} faces in {active_groups} groups"))
        } else {
            None
        };
        let slider_ratio = ((self.thumb_card_width - THUMB_WIDTH_MIN)
            / (THUMB_WIDTH_MAX - THUMB_WIDTH_MIN))
            .clamp(0.0, 1.0);
        let slider_bounds_cell = self.thumb_slider_bounds.clone();

        let footer = div()
            .h(px(30.0))
            .w_full()
            .px_3()
            .bg(rgb(0x1b1b1e))
            .border_t_1()
            .border_color(rgb(0x2d2d33))
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .text_xs()
            // Left: image count + face summary + (i) + active status/clear-filters
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .overflow_hidden()
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(div().whitespace_nowrap().child(count_text))
                    .when_some(face_summary, |row, fs| {
                        row.child(
                            div()
                                .text_color(rgb(TEXT_MUTED))
                                .whitespace_nowrap()
                                .child(fs),
                        )
                    })
                    .child(
                        div()
                            .id("btn-bottom-info")
                            .cursor_pointer()
                            .tooltip(make_tooltip("Keyboard Shortcuts (?)"))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.show_shortcuts_help = !app.show_shortcuts_help;
                                cx.notify();
                            }))
                            .child(icons::icon(icons::INFO_CIRCLE, 12.5, TEXT_MUTED)),
                    )
                    .when(self.selected_indices.len() > 1, |row| {
                        row.child(
                            div()
                                .text_color(rgb(0x93c5fd))
                                .whitespace_nowrap()
                                .child(format!("{} selected", self.selected_indices.len())),
                        )
                    })
                    .when(self.has_active_filters(), |row| {
                        row.child(
                            div()
                                .id("btn-clear-filters")
                                .size(px(18.0))
                                .rounded_sm()
                                .bg(rgb(0x3a2614))
                                .border_1()
                                .border_color(rgb(ACCENT_ORANGE))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .tooltip(make_tooltip("Clear All Active Filters (⌥X)"))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.clear_all_filters(cx);
                                }))
                                .child(icons::icon(icons::CLOSE_X, 10.0, ACCENT_ORANGE)),
                        )
                    })
                    .when_some(self.current_meta_write_error(), |row, err| {
                        row.child(
                            div()
                                .id("browser-meta-err-pill")
                                .px_1p5()
                                .py(px(1.0))
                                .rounded_sm()
                                .bg(rgb(0x4a1d1f))
                                .border_1()
                                .border_color(rgb(0xe5484d))
                                .text_color(rgb(0xfecaca))
                                .cursor_pointer()
                                .whitespace_nowrap()
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.clear_meta_write_error();
                                    cx.notify();
                                }))
                                .child(format!("⚠ {err} (dismiss)")),
                        )
                    })
                    .child(
                        div()
                            .text_color(rgb(TEXT_MUTED))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(self.status_message.clone()),
                    ),
            )
            // Right: layout buttons and display options, then the continuous thumbnail size
            // slider (SwiftUI's BrowserThumbnailScaleSlider; split-pane icons live in tab bar)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_shrink_0()
                    .child(self.render_thumbnail_layout_controls(cx))
                    .child(
                        div()
                            .id("btn-grid-smaller")
                            .cursor_pointer()
                            .tooltip(make_tooltip("Smaller thumbnails (-)"))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.thumb_card_width = (app.thumb_card_width - 28.0)
                                    .clamp(THUMB_WIDTH_MIN, THUMB_WIDTH_MAX);
                                app.save_workspace_settings();
                                cx.notify();
                            }))
                            .child(icons::icon(icons::GRID_SMALL, 12.0, TEXT_MUTED)),
                    )
                    .child(
                        div()
                            .id("thumb-size-slider")
                            .w(px(116.0))
                            .h(px(18.0))
                            .relative()
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|app, ev: &MouseDownEvent, _, cx| {
                                    app.thumb_slider_dragging = true;
                                    app.apply_thumb_slider_pointer(ev.position.x, cx);
                                }),
                            )
                            .child(
                                canvas(
                                    move |bounds, _, _| {
                                        slider_bounds_cell.set(bounds);
                                    },
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            )
                            // Track background
                            .child(
                                div()
                                    .w_full()
                                    .h(px(4.0))
                                    .rounded_full()
                                    .bg(rgb(0x3a3a42))
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .h_full()
                                            .w(relative(slider_ratio))
                                            .bg(rgb(ACCENT_BLUE)),
                                    ),
                            )
                            // Circular white thumb
                            .child(
                                div()
                                    .absolute()
                                    .left(relative(slider_ratio))
                                    .ml(px(-6.0))
                                    .size(px(12.0))
                                    .rounded_full()
                                    .bg(rgb(0xf4f4f8))
                                    .border_1()
                                    .border_color(rgb(0x27272f)),
                            ),
                    )
                    .child(
                        div()
                            .id("btn-grid-larger")
                            .cursor_pointer()
                            .tooltip(make_tooltip("Larger thumbnails (+)"))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.thumb_card_width = (app.thumb_card_width + 28.0)
                                    .clamp(THUMB_WIDTH_MIN, THUMB_WIDTH_MAX);
                                app.save_workspace_settings();
                                cx.notify();
                            }))
                            .child(icons::icon(icons::GRID_LARGE, 12.0, TEXT_MUTED)),
                    ),
            );

        let split_body: gpui::AnyElement = match self.browser_split_mode {
            BrowserSplitMode::Single => grid.into_any_element(),
            BrowserSplitMode::SideBySide => div()
                .flex_1()
                .w_full()
                .min_h_0()
                .flex()
                .flex_row()
                .overflow_hidden()
                .child(grid)
                .child(self.render_secondary_browser_pane(cx))
                .into_any_element(),
            BrowserSplitMode::Stacked => div()
                .flex_1()
                .w_full()
                .min_h_0()
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(grid)
                .child(self.render_secondary_browser_pane(cx))
                .into_any_element(),
        };

        div()
            .flex_1()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(self.render_face_bar(cx))
            .child(self.render_browser_tab_bar(cx))
            .when(
                self.browser_always_show_subfolders && !self.subfolders.is_empty(),
                |col| col.child(self.render_browser_subfolders_bar(cx)),
            )
            .child(split_body)
            .child(footer)
            .into_any_element()
    }



    pub(super) fn render_shared_filmstrip(
        &self,
        visible: &[usize],
        is_edit_mode: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id("shared-filmstrip")
            .h(px(90.0))
            .w_full()
            .bg(rgb(BG_SURFACE))
            .border_t_1()
            .border_color(rgb(BORDER_SUBTLE))
            .overflow_x_scroll()
            .px_3()
            .py_1p5()
            .flex()
            .items_center()
            .gap_2()
            .children(visible.iter().copied().map(|idx| {
                let entry = &self.photos[idx];
                let selected = self.primary_index == Some(idx);
                let is_cmp_sel =
                    self.mode == ViewMode::Compare && self.compare_select_index == Some(idx);
                let thumb = self.thumbnails.get(&entry.path);
                let meta = self.metadata_map.get(&entry.path);
                let rating = meta.map(|m| m.rating).unwrap_or(0);
                let edited = self
                    .edits
                    .get(&entry.path)
                    .map(|e| !e.is_identity())
                    .unwrap_or(false);
                let review_issues: Vec<&'static str> = if self.mode == ViewMode::Caption {
                    meta.map(|m| self.missing_required_fields_for_configured(m))
                        .unwrap_or_else(|| vec!["Headline", "Description"])
                } else {
                    Vec::new()
                };
                let strip_tip = if self.mode == ViewMode::Caption {
                    if review_issues.is_empty() {
                        format!("{} · Ready", entry.file_name)
                    } else {
                        format!("{} · Missing: {}", entry.file_name, review_issues.join(", "))
                    }
                } else {
                    entry.file_name.clone()
                };

                // Fit Develop filmstrip thumbnails to each photo's aspect ratio with equal spacing (PR #151)
                let tile_w = if is_edit_mode {
                    let aspect = self
                        .technical_map
                        .get(&entry.path)
                        .and_then(|t| {
                            if t.width > 0 && t.height > 0 {
                                Some(t.width as f32 / t.height as f32)
                            } else {
                                None
                            }
                        })
                        .or_else(|| {
                            thumb.and_then(|t| {
                                if t.width > 0 && t.height > 0 {
                                    Some(t.width as f32 / t.height as f32)
                                } else {
                                    None
                                }
                            })
                        })
                        .unwrap_or(1.5)
                        .clamp(0.65, 1.85);
                    (58.0 * aspect).round().clamp(44.0, 108.0)
                } else {
                    88.0
                };

                div()
                    .id(ElementId::Name(SharedString::from(format!("strip-{idx}"))))
                    .w(px(tile_w))
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .cursor_pointer()
                    .tooltip(make_tooltip(strip_tip))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                            if is_edit_mode {
                                app.open_develop_filmstrip_menu(idx, ev.position, window, cx);
                            } else {
                                app.open_photo_context_menu(idx, ev.position, window, cx);
                            }
                        }),
                    )
                    .on_click(cx.listener(move |app, _, window, cx| {
                        app.active_input = None;
                        app.context_menu = None;
                        if is_edit_mode {
                            app.persist_current_edits_to_xmp();
                            app.open_in_editor(idx, window, cx);
                        } else if app.mode == ViewMode::Compare {
                            app.compare_candidate_index = Some(idx);
                            app.primary_index = Some(idx);
                            app.selected_indices.clear();
                            app.selected_indices.insert(idx);
                            app.sync_form_from_selection();
                            app.ensure_loupe_and_neighbors_loaded(idx, window, cx);
                            app.refresh_scope_from_selection(window);
                            cx.notify();
                        } else if app.mode == ViewMode::Caption {
                            app.maybe_auto_save_dirty_form(cx);
                            app.primary_index = Some(idx);
                            app.selected_indices.clear();
                            app.selected_indices.insert(idx);
                            app.sync_form_from_selection();
                            app.ensure_loupe_and_neighbors_loaded(idx, window, cx);
                            app.refresh_scope_from_selection(window);
                            cx.notify();
                        } else {
                            app.open_in_loupe(idx, window, cx);
                        }
                    }))
                    .child(
                        div()
                            .w_full()
                            .h(px(58.0))
                            .rounded_sm()
                            .overflow_hidden()
                            .bg(rgb(0x111114))
                            .border_2()
                            .border_color(if selected {
                                rgb(ACCENT_BLUE)
                            } else if is_cmp_sel {
                                rgb(ACCENT_GREEN)
                            } else {
                                rgb(BORDER_SUBTLE)
                            })
                            .relative()
                            .child(match thumb {
                                Some(t) => img(t.image.clone())
                                    .size_full()
                                    .object_fit(ObjectFit::Cover)
                                    .into_any_element(),
                                None => div()
                                    .size_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(entry.extension.clone())
                                    .into_any_element(),
                            })
                            .when(edited, |d| {
                                d.child(
                                    div()
                                        .absolute()
                                        .top(px(3.0))
                                        .right(px(3.0))
                                        .size(px(7.0))
                                        .rounded_full()
                                        .bg(rgb(ACCENT_GREEN)),
                                )
                            })
                            .when(self.mode == ViewMode::Caption, |d| {
                                d.child(
                                    div()
                                        .absolute()
                                        .top(px(3.0))
                                        .left(px(3.0))
                                        .size(px(7.0))
                                        .rounded_full()
                                        .bg(if review_issues.is_empty() {
                                            rgb(ACCENT_GREEN)
                                        } else {
                                            rgb(ACCENT_ORANGE)
                                        }),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_xs()
                            .child(
                                div()
                                    .flex_1()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .child(entry.file_name.clone()),
                            )
                            .when(rating > 0, |r| {
                                r.child(
                                    div()
                                        .text_color(rgb(ACCENT_STAR))
                                        .child(format!("{rating}★")),
                                )
                            }),
                    )
            }))
    }

}
