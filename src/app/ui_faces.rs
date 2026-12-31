use super::*;
use gpui::AnyElement;

impl PhotoApp {

    pub(super) fn render_faces_center(&self, cx: &mut Context<Self>) -> AnyElement {
        let active_count = self.face_db.clusters.iter().filter(|c| !c.ignored).count();
        if self.expanded_face_cluster.is_none() {
            return div()
                .id("faces-center-view")
                .flex_1()
                .h_full()
                .min_w_0()
                .bg(rgb(BG_CANVAS))
                .flex()
                .flex_col()
                .overflow_hidden()
                .children(self.render_face_model_expanded_banner(cx))
                .child(self.render_face_grid_workspace(cx))
                .into_any_element();
        }
        let body = if let Some(cid) = self.expanded_face_cluster {
            if let Some(cluster) = self.face_db.clusters.iter().find(|c| c.id == cid).cloned() {
                let detections: Vec<_> = self
                    .face_db
                    .detections_for_cluster(cid)
                    .into_iter()
                    .filter(|d| self.faces_core.review.is_visible(d))
                    .cloned()
                    .collect();
                let photo_count = self.face_db.photo_count_for_cluster(cid);
                let rep_id = self.face_db.representative_detection(cid).map(|d| d.id);
                let avatar = self.face_avatars.get(&cid).cloned();
                let is_renaming =
                    self.active_input == Some(InputFieldId::RenameFaceCluster(cid));
                let display_name = cluster
                    .name
                    .clone()
                    .unwrap_or_else(|| tr!("Unnamed person").to_string());
                let name_for_edit = cluster.name.clone().unwrap_or_default();
                let is_saved_known = cluster
                    .name
                    .as_deref()
                    .map(|n| self.known_people.contains_name(n))
                    .unwrap_or(false);
                let selected_in_cluster: Vec<crate::face_id::FaceId> = detections
                    .iter()
                    .filter(|d| self.selected_face_detections.contains(&d.id))
                    .map(|d| d.id)
                    .collect();
                let sel_count = selected_in_cluster.len();
                let doubtful_selected: Vec<crate::face_id::FaceId> = selected_in_cluster
                    .iter()
                    .copied()
                    .filter(|f| self.face_match_doubt(*f).is_some())
                    .collect();
                let group_name_trimmed = cluster.name.as_deref().unwrap_or("").trim().to_string();
                let reject_targets: Vec<crate::face_id::FaceId> = if group_name_trimmed.is_empty() {
                    doubtful_selected.clone()
                } else {
                    selected_in_cluster.clone()
                };

                // Live Mission + Roster + Structured Person Shown + Known People suggestions (while renaming)
                let (prio_name_suggestions, roster_code_suggestions) = if is_renaming {
                    let rename_query = self.face_rename_buf.value.as_str();
                    let prioritized_entries = self.prioritized_typeahead_entries();
                    let mut other_names: Vec<String> = self
                        .known_people
                        .people
                        .iter()
                        .map(|p| p.name.clone())
                        .collect();
                    for name in self.structured_person_shown.all_searchable_names() {
                        other_names.push(name);
                    }
                    let assigned_other: HashSet<String> = self
                        .face_db
                        .clusters
                        .iter()
                        .filter(|c| !c.ignored && c.id != cid)
                        .filter_map(|c| c.name.as_deref())
                        .map(normalize_person_key)
                        .collect();
                    let prio = prioritized_suggestions_with_codes(
                        rename_query,
                        &prioritized_entries,
                        &other_names,
                        &HashSet::new(),
                        &assigned_other,
                        10,
                    );
                    let prio_keys: HashSet<String> = prio
                        .iter()
                        .map(|s| normalize_person_key(&s.canonical))
                        .collect();
                    // Keep jersey-code matches (e.g. typing "9" or "nor9") available too
                    let roster_codes: Vec<_> = if !rename_query.trim().is_empty() {
                        self.team_store
                            .search_members(rename_query, 6)
                            .into_iter()
                            .filter(|m| !prio_keys.contains(&normalize_person_key(&m.member.name)))
                            .collect()
                    } else {
                        Vec::new()
                    };
                    (prio, roster_codes)
                } else {
                    (Vec::new(), Vec::new())
                };

                // Suggested similar clusters ranked by embedding cosine similarity
                let similar_suggestions: Vec<(crate::face_id::GroupId, String, usize, f32)> = self
                    .face_db
                    .suggest_similar_clusters(cid, 0.66, 5)
                    .into_iter()
                    .filter_map(|(scid, sim)| {
                        let c = self.face_db.clusters.iter().find(|x| x.id == scid)?;
                        Some((
                            scid,
                            c.name
                                .clone()
                                .unwrap_or_else(|| tr!("Group #%@", scid)),
                            c.face_ids.len(),
                            sim,
                        ))
                    })
                    .collect();

                // Sidebar groups for instant master-detail navigation
                let sidebar_clusters: Vec<_> = self
                    .face_db
                    .clusters
                    .iter()
                    .filter(|c| !c.ignored || c.id == cid)
                    .cloned()
                    .collect();

                // Candidate destination clusters for Move To / Merge Into
                let other_clusters: Vec<_> = self
                    .face_db
                    .clusters
                    .iter()
                    .filter(|c| c.id != cid && !c.ignored)
                    .cloned()
                    .collect();

                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .gap_4()
                    // Left Master Sidebar of Face Groups (instant group switching)
                    .child(
                        div()
                            .w(px(216.0))
                            .h_full()
                            .flex_shrink_0()
                            .rounded_lg()
                            .bg(rgb(BG_SIDEBAR))
                            .border_1()
                            .border_color(rgb(0x2d2d35))
                            .p_2()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .px_1()
                                    .pb_1()
                                    .border_b_1()
                                    .border_color(rgb(0x2a2a32))
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .child(tr!("Groups (%lld)", active_count)),
                                    )
                                    .child(
                                        div()
                                            .id("btn-exp-face-back-sb")
                                            .px_1p5()
                                            .py(px(1.5))
                                            .rounded_sm()
                                            .bg(rgb(BG_CARD))
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .text_size(px(10.0))
                                            .text_color(rgb(0x93c5fd))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|app, _, window, cx| {
                                                app.expanded_face_cluster = None;
                                                app.selected_face_detections.clear();
                                                app.face_move_picker_open = false;
                                                if let Some(d) = app.current_dir.clone() {
                                                    app.spawn_all_cluster_avatars(d, window, cx);
                                                }
                                                cx.notify();
                                            }))
                                            .child(tr!("Grid")),
                                    ),
                            )
                            .child(
                                div()
                                    .id("exp-face-sidebar-list")
                                    .flex_1()
                                    .min_h_0()
                                    .overflow_y_scroll()
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.0))
                                    .children(sidebar_clusters.into_iter().map(|sc| {
                                        let scid = sc.id;
                                        let is_cur = scid == cid;
                                        let av = self.face_avatars.get(&scid).cloned();
                                        let nm = sc
                                            .name
                                            .clone()
                                            .unwrap_or_else(|| tr!("Unnamed").to_string());
                                        let cnt = sc.face_ids.len();
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "exp-sb-grp-{scid}"
                                            ))))
                                            .px_1p5()
                                            .py_1()
                                            .rounded_md()
                                            .bg(if is_cur {
                                                rgb(0x213659)
                                            } else {
                                                rgb(BG_SIDEBAR)
                                            })
                                            .border_1()
                                            .border_color(if is_cur {
                                                rgb(ACCENT_BLUE)
                                            } else {
                                                rgb(BG_SIDEBAR)
                                            })
                                            .hover(|s| {
                                                s.bg(if is_cur {
                                                    rgb(0x213659)
                                                } else {
                                                    rgb(BG_CARD)
                                                })
                                            })
                                            .cursor_pointer()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .on_click(cx.listener(move |app, _, window, cx| {
                                                app.open_expanded_face_view(Some(scid), window, cx);
                                            }))
                                            .child(
                                                div()
                                                    .size(px(30.0))
                                                    .flex_shrink_0()
                                                    .rounded_full()
                                                    .overflow_hidden()
                                                    .bg(rgb(BG_CARD))
                                                    .child(match av {
                                                        Some(im) => img(im)
                                                            .size_full()
                                                            .object_fit(ObjectFit::Cover)
                                                            .into_any_element(),
                                                        None => div()
                                                            .size_full()
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .text_size(px(10.0))
                                                            .text_color(rgb(TEXT_MUTED))
                                                            .child(format!("{cnt}"))
                                                            .into_any_element(),
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .text_xs()
                                                    .font_weight(if is_cur {
                                                        gpui::FontWeight::SEMIBOLD
                                                    } else {
                                                        gpui::FontWeight::NORMAL
                                                    })
                                                    .text_color(if sc.name.is_some() {
                                                        rgb(TEXT_PRIMARY)
                                                    } else {
                                                        rgb(TEXT_MUTED)
                                                    })
                                                    .overflow_hidden()
                                                    .whitespace_nowrap()
                                                    .child(nm),
                                            )
                                            .child(
                                                div()
                                                    .px_1p5()
                                                    .py(px(1.0))
                                                    .rounded_full()
                                                    .bg(rgb(BG_CARD))
                                                    .text_size(px(10.0))
                                                    .text_color(rgb(TEXT_MUTED))
                                                    .child(format!("{cnt}")),
                                            )
                                    })),
                            ),
                    )
                    // Right Detail Workspace
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .gap_3()
                            // Cluster detail header row
                            .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .pb_2()
                            .border_b_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_3()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .id("btn-exp-face-back")
                                            .px_2()
                                            .py_1()
                                            .rounded_sm()
                                            .bg(rgb(BG_CARD))
                                            .border_1()
                                            .border_color(rgb(BORDER_SUBTLE))
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .text_xs()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|app, _, window, cx| {
                                                app.expanded_face_cluster = None;
                                                app.selected_face_detections.clear();
                                                app.face_move_picker_open = false;
                                                if let Some(d) = app.current_dir.clone() {
                                                    app.spawn_all_cluster_avatars(d, window, cx);
                                                }
                                                cx.notify();
                                            }))
                                            .child(tr!("← All Groups")),
                                    )
                                    .child(
                                        div()
                                            .size(px(54.0))
                                            .flex_shrink_0()
                                            .rounded_md()
                                            .overflow_hidden()
                                            .bg(rgb(0x26262c))
                                            .border_1()
                                            .border_color(rgb(ACCENT_BLUE))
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
                                                    .child(format!("{}", detections.len()))
                                                    .into_any_element(),
                                            }),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .gap_1()
                                            .child(if is_renaming {
                                                div()
                                                    .w(px(280.0))
                                                    .px_2()
                                                    .py_1()
                                                    .rounded_sm()
                                                    .bg(rgb(BG_INPUT))
                                                    .border_1()
                                                    .border_color(rgb(ACCENT_BLUE))
                                                    .text_sm()
                                                    .text_color(rgb(TEXT_PRIMARY))
                                                    .child(
                                                        self.face_rename_buf
                                                            .display_with_caret(true),
                                                    )
                                                    .into_any_element()
                                            } else {
                                                let n_edit = name_for_edit.clone();
                                                div()
                                                    .id("exp-face-title-rename")
                                                    .flex()
                                                    .items_center()
                                                    .gap_2()
                                                    .cursor_text()
                                                    .on_click(cx.listener(move |app, _, _, cx| {
                                                        app.face_rename_buf
                                                            .set_value(n_edit.clone());
                                                        app.active_input = Some(
                                                            InputFieldId::RenameFaceCluster(cid),
                                                        );
                                                        cx.notify();
                                                    }))
                                                    .child(
                                                        div()
                                                            .text_base()
                                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                                            .text_color(if cluster.name.is_some() {
                                                                rgb(TEXT_PRIMARY)
                                                            } else {
                                                                rgb(TEXT_MUTED)
                                                            })
                                                            .child(display_name),
                                                    )
                                                    .child(
                                                        div()
                                                            .px_1p5()
                                                            .py(px(1.0))
                                                            .rounded_sm()
                                                            .bg(rgb(BG_CARD))
                                                            .text_size(px(10.0))
                                                            .text_color(rgb(0x93c5fd))
                                                            .child(tr!("Rename / #code")),
                                                    )
                                                    .into_any_element()
                                            })
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(rgb(TEXT_MUTED))
                                                    .child(if cluster.ignored {
                                                        tr!(
                                                            "%lld face detection(s) across %lld photo(s) · Hidden",
                                                            detections.len(),
                                                            photo_count
                                                        )
                                                    } else {
                                                        tr!(
                                                            "%lld face detection(s) across %lld photo(s)",
                                                            detections.len(),
                                                            photo_count
                                                        )
                                                    }),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .id("btn-exp-face-filter")
                                            .px_2()
                                            .py_1()
                                            .rounded_sm()
                                            .bg(rgb(BG_CARD))
                                            .border_1()
                                            .border_color(rgb(BORDER_SUBTLE))
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .text_xs()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |app, _, window, cx| {
                                                app.filter_face_cluster = Some(cid);
                                                app.mode = ViewMode::Browser;
                                                app.prune_selection_to_visible(window);
                                                app.status_message =
                                                    tr!("Filtered Browser Grid to selected face group")
                                                        .to_string();
                                                cx.notify();
                                            }))
                                            .child(tr!("Filter Grid")),
                                    )
                                    .when(cluster.name.is_some(), |r| {
                                        r.child(
                                            div()
                                                .id("btn-exp-face-save-known")
                                                .px_2()
                                                .py_1()
                                                .rounded_sm()
                                                .bg(if is_saved_known {
                                                    rgb(0x1f3b2c)
                                                } else {
                                                    rgb(BG_CARD)
                                                })
                                                .border_1()
                                                .border_color(if is_saved_known {
                                                    rgb(ACCENT_GREEN)
                                                } else {
                                                    rgb(BORDER_SUBTLE)
                                                })
                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                .text_xs()
                                                .text_color(if is_saved_known {
                                                    rgb(0x86efac)
                                                } else {
                                                    rgb(TEXT_PRIMARY)
                                                })
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |app, _, _, cx| {
                                                    app.save_cluster_to_known_people(cid, cx);
                                                }))
                                                .child(if is_saved_known {
                                                    tr!("★ Known")
                                                } else {
                                                    tr!("+ Known People")
                                                }),
                                        )
                                    })
                                    .child(
                                        div()
                                            .id("btn-exp-face-apply")
                                            .px_2()
                                            .py_1()
                                            .rounded_sm()
                                            .bg(rgb(0x1f3254))
                                            .border_1()
                                            .border_color(rgb(ACCENT_BLUE))
                                            .hover(|s| s.bg(rgb(0x28416e)))
                                            .text_xs()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                app.apply_single_cluster_to_metadata(cid, cx);
                                            }))
                                            .child(tr!("Apply L→R")),
                                    )
                                    .child(
                                        div()
                                            .id("btn-exp-face-hide")
                                            .px_2()
                                            .py_1()
                                            .rounded_sm()
                                            .bg(rgb(BG_CARD))
                                            .border_1()
                                            .border_color(rgb(BORDER_SUBTLE))
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .text_xs()
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                let next = !cluster.ignored;
                                                app.face_db.set_ignored(cid, next);
                                                if next && app.filter_face_cluster == Some(cid) {
                                                    app.filter_face_cluster = None;
                                                }
                                                app.save_face_db_logged();
                                                app.status_message = if next {
                                                    tr!("Hidden face group").to_string()
                                                } else {
                                                    tr!("Restored face group").to_string()
                                                };
                                                cx.notify();
                                            }))
                                            .child(if cluster.ignored { tr!("Restore") } else { tr!("Hide") }),
                                    )
                                    .child(
                                        div()
                                            .id("btn-exp-face-del-group")
                                            .px_2()
                                            .py_1()
                                            .rounded_sm()
                                            .bg(rgb(0x3a1d24))
                                            .border_1()
                                            .border_color(rgb(0x7f1d1d))
                                            .hover(|s| s.bg(rgb(0x52222c)))
                                            .text_xs()
                                            .text_color(rgb(0xfca5a5))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |app, _, window, cx| {
                                                app.face_db.delete_cluster(cid);
                                                if app.filter_face_cluster == Some(cid) {
                                                    app.filter_face_cluster = None;
                                                }
                                                if let Some(old) = app.face_avatars.remove(&cid) {
                                                    let _ = window.drop_image(old);
                                                }
                                                app.expanded_face_cluster = None;
                                                app.selected_face_detections.clear();
                                                app.save_face_db_logged();
                                                app.status_message =
                                                    tr!("Deleted face group and detections").to_string();
                                                cx.notify();
                                            }))
                                            .child(tr!("Delete Group")),
                                    )
                                    .child(
                                        div()
                                            .id("btn-exp-face-del-group-trash")
                                            .px_2()
                                            .py_1()
                                            .rounded_sm()
                                            .bg(rgb(0x4c1d24))
                                            .border_1()
                                            .border_color(rgb(0xe5484d))
                                            .hover(|s| s.bg(rgb(0x69232c)))
                                            .text_xs()
                                            .text_color(rgb(0xfecaca))
                                            .cursor_pointer()
                                            .tooltip(make_tooltip(
                                                tr!("Delete this face group and move all photos containing this person to reversible Trash"),
                                            ))
                                            .on_click(cx.listener(move |app, _, window, cx| {
                                                let photo_names: HashSet<String> = app
                                                    .face_db
                                                    .detections_for_cluster(cid)
                                                    .into_iter()
                                                    .map(|d| d.photo_name.clone())
                                                    .collect();
                                                let indices: BTreeSet<usize> = app
                                                    .photos
                                                    .iter()
                                                    .enumerate()
                                                    .filter(|(_, p)| {
                                                        photo_names.contains(&p.file_name)
                                                    })
                                                    .map(|(i, _)| i)
                                                    .collect();
                                                app.face_db.delete_cluster(cid);
                                                if app.filter_face_cluster == Some(cid) {
                                                    app.filter_face_cluster = None;
                                                }
                                                if let Some(old) = app.face_avatars.remove(&cid) {
                                                    let _ = window.drop_image(old);
                                                }
                                                app.expanded_face_cluster = None;
                                                app.selected_face_detections.clear();
                                                app.save_face_db_logged();
                                                if !indices.is_empty() {
                                                    app.selected_indices = indices;
                                                    app.primary_index =
                                                        app.selected_indices.iter().copied().next();
                                                    app.trash_selection(window, cx);
                                                } else {
                                                    app.status_message =
                                                        tr!("Deleted face group").to_string();
                                                    cx.notify();
                                                }
                                            }))
                                            .child(tr!("Delete + Trash Photos")),
                                    )
                                    .child(
                                        div()
                                            .id("btn-exp-face-close-detail")
                                            .px_2()
                                            .py_1()
                                            .rounded_sm()
                                            .bg(rgb(BG_CARD))
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .text_xs()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|app, _, _, cx| {
                                                app.mode = ViewMode::Browser;
                                                cx.notify();
                                            }))
                                            .child(tr!("Browser")),
                                    ),
                            ),
                    )
                    // Suggested Similar Groups (1-click Merge based on cosine similarity)
                    .when(!similar_suggestions.is_empty(), |col| {
                        col.child(
                            div()
                                .px_2p5()
                                .py_1p5()
                                .rounded_md()
                                .bg(rgb(0x1b2434))
                                .border_1()
                                .border_color(rgb(0x2d4368))
                                .flex()
                                .items_center()
                                .flex_wrap()
                                .gap_1p5()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .text_size(px(10.5))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(rgb(0x93c5fd))
                                        .child(icons::icon(icons::MERGE, 12.0, 0x93c5fd))
                                        .child(tr!("Similar Groups — click to merge:")),
                                )
                                .children(similar_suggestions.into_iter().map(
                                    |(scid, sname, scnt, sim)| {
                                        let pct = (sim * 100.0).round() as u32;
                                        let sname_msg = sname.clone();
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "exp-sim-merge-{scid}"
                                            ))))
                                            .px_2()
                                            .py(px(2.5))
                                            .rounded_full()
                                            .bg(rgb(BG_CARD))
                                            .border_1()
                                            .border_color(rgb(0x3a527a))
                                            .hover(|s| s.bg(rgb(0x2a3b57)))
                                            .text_size(px(10.5))
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |app, _, window, cx| {
                                                app.face_db.merge_clusters(scid, cid);
                                                if app.filter_face_cluster == Some(scid) {
                                                    app.filter_face_cluster = Some(cid);
                                                }
                                                app.save_face_db_logged();
                                                if let Some(d) = app.current_dir.clone() {
                                                    app.spawn_cluster_detection_avatars(
                                                        cid, d, window, cx,
                                                    );
                                                }
                                                app.status_message =
                                                    tr!("Merged '%@' into group", sname_msg);
                                                cx.notify();
                                            }))
                                            .child(format!("{sname} ({scnt}) · {pct}%"))
                                    },
                                )),
                        )
                    })
                    // Active Mission + Roster + Known People + Structured Person Shown quick-assign bar
                    .when(
                        !prio_name_suggestions.is_empty() || !roster_code_suggestions.is_empty(),
                        |col| {
                            col.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .flex_wrap()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(rgb(TEXT_MUTED))
                                            .mr_1()
                                            .child(tr!("Quick Name:")),
                                    )
                                    .children(prio_name_suggestions.into_iter().enumerate().map(
                                        |(i, sug)| {
                                            let pick_name = sug.canonical.clone();
                                            let badge = sug.badge.clone();
                                            let is_dim = sug.is_dimmed;
                                            let is_mission = badge.as_deref() == Some(tr!("Mission"));
                                            let is_roster = badge.as_deref() == Some(tr!("Roster"));
                                            let (bg, border, fg) = if is_dim {
                                                (0x1b1c20, 0x2d2f38, TEXT_MUTED)
                                            } else if is_mission {
                                                (0x1b2940, 0x36507a, 0xbfdbfe)
                                            } else if is_roster {
                                                (0x1f3629, 0x2f6b47, 0x86efac)
                                            } else {
                                                (0x232035, 0x453b73, 0xd8b4fe)
                                            };
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "exp-prio-pick-{i}"
                                                ))))
                                                .px_2()
                                                .py(px(2.0))
                                                .rounded_full()
                                                .bg(rgb(bg))
                                                .border_1()
                                                .border_color(rgb(border))
                                                .hover(|s| s.bg(rgb(0x2a3b57)))
                                                .flex()
                                                .items_center()
                                                .gap_1()
                                                .text_size(px(10.5))
                                                .text_color(rgb(fg))
                                                .cursor_pointer()
                                                .when(is_dim, |chip| {
                                                    chip.tooltip(make_tooltip(
                                                        tr!("Already assigned to another face group in this folder"),
                                                    ))
                                                })
                                                .on_click(cx.listener(move |app, _, window, cx| {
                                                    app.rename_cluster_with_team_lookup(
                                                        cid,
                                                        &pick_name,
                                                        window,
                                                        cx,
                                                    );
                                                }))
                                                .child(sug.canonical)
                                                .when_some(badge, |chip, b| {
                                                    chip.child(
                                                        div()
                                                            .px_1()
                                                            .rounded_sm()
                                                            .bg(rgba(0x00000044))
                                                            .text_size(px(8.5))
                                                            .text_color(rgb(TEXT_MUTED))
                                                            .child(b),
                                                    )
                                                })
                                        },
                                    ))
                                    .children(roster_code_suggestions.into_iter().enumerate().map(
                                        |(i, m)| {
                                            let full_name = m.member.name.clone();
                                            let label = m.display_label();
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "exp-roster-pick-{i}"
                                                ))))
                                                .px_2()
                                                .py(px(2.0))
                                                .rounded_full()
                                                .bg(rgb(0x1f2b3f))
                                                .border_1()
                                                .border_color(rgb(0x36507a))
                                                .hover(|s| s.bg(rgb(0x2a3b57)))
                                                .text_size(px(10.5))
                                                .text_color(rgb(0xbfdbfe))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |app, _, window, cx| {
                                                    app.rename_cluster_with_team_lookup(
                                                        cid,
                                                        &full_name,
                                                        window,
                                                        cx,
                                                    );
                                                }))
                                                .child(label)
                                        },
                                    )),
                            )
                        },
                    )
                    // Batch selection & Move/Split toolbar for faces inside this group
                    .child(
                        div()
                            .px_2p5()
                            .py_1p5()
                            .rounded_sm()
                            .bg(rgb(BG_SURFACE))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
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
                                            .text_xs()
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .child(if sel_count == 0 {
                                                tr!("Click face tiles to select for batch Split / Move / Delete").to_string()
                                            } else if sel_count == 1 {
                                                tr!("1 face selected").to_string()
                                            } else {
                                                tr!("%lld faces selected", sel_count)
                                            }),
                                    )
                                    .child({
                                        let all_ids: Vec<crate::face_id::FaceId> =
                                            detections.iter().map(|d| d.id).collect();
                                        div()
                                            .id("btn-exp-sel-all")
                                            .px_1p5()
                                            .py(px(2.0))
                                            .rounded_sm()
                                            .bg(rgb(BG_CARD))
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .text_size(px(10.5))
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                if app.selected_face_detections.len()
                                                    == all_ids.len()
                                                {
                                                    app.selected_face_detections.clear();
                                                } else {
                                                    app.selected_face_detections =
                                                        all_ids.iter().copied().collect();
                                                }
                                                cx.notify();
                                            }))
                                            .child(if sel_count == detections.len() && sel_count > 0 {
                                                tr!("Clear Selection")
                                            } else {
                                                tr!("Select All")
                                            })
                                    }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    // Uncertain matches: vouch for them, or say they're someone else
                                    // (SwiftUI's face context menu items).
                                    .when(!doubtful_selected.is_empty(), |row| {
                                        let ids = doubtful_selected.clone();
                                        let n = ids.len();
                                        row.child(
                                            div()
                                                .id("btn-exp-confirm-match")
                                                .px_2()
                                                .py(px(3.0))
                                                .rounded_sm()
                                                .bg(rgb(0x1f3629))
                                                .border_1()
                                                .border_color(rgb(ACCENT_GREEN))
                                                .hover(|s| s.bg(rgb(0x284936)))
                                                .text_xs()
                                                .text_color(rgb(0x86efac))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |app, _, _, cx| {
                                                    app.confirm_face_matches(&ids, cx);
                                                    app.selected_face_detections.clear();
                                                }))
                                                .child(if n > 1 {
                                                    tr!("These %lld Matches Are Right", n)
                                                } else {
                                                    tr!("This Match Is Right").to_string()
                                                }),
                                        )
                                    })
                                    .when(!reject_targets.is_empty(), |row| {
                                        let ids = reject_targets.clone();
                                        let n = ids.len();
                                        let label = match (group_name_trimmed.as_str(), n > 1) {
                                            ("", true) => tr!("These %lld Are Someone Else", n),
                                            ("", false) => tr!("Not This Person").to_string(),
                                            (name, true) => tr!("These %lld Are Not %@", n, name),
                                            (name, false) => tr!("Not %@", name),
                                        };
                                        row.child(
                                            div()
                                                .id("btn-exp-not-person")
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
                                                .on_click(cx.listener(move |app, _, window, cx| {
                                                    app.reject_faces_from_group(&ids, cid, cx);
                                                    app.selected_face_detections.clear();
                                                    if app.face_db.cluster(cid).is_some() {
                                                        app.refresh_cluster_avatar(cid, window, cx);
                                                    }
                                                }))
                                                .child(label),
                                        )
                                    })
                                    .when(sel_count > 0, |row| {
                                        let split_ids = selected_in_cluster.clone();
                                        let del_ids = selected_in_cluster.clone();
                                        row.child(
                                            div()
                                                .id("btn-exp-batch-split")
                                                .px_2()
                                                .py(px(3.0))
                                                .rounded_sm()
                                                .bg(rgb(0x1f3254))
                                                .border_1()
                                                .border_color(rgb(ACCENT_BLUE))
                                                .hover(|s| s.bg(rgb(0x28416e)))
                                                .text_xs()
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |app, _, window, cx| {
                                                    if let Some(new_cid) = app
                                                        .face_db
                                                        .split_detections_to_new_cluster(&split_ids)
                                                    {
                                                        app.selected_face_detections.clear();
                                                        app.face_move_picker_open = false;
                                                        app.save_face_db_logged();
                                                        app.refresh_cluster_avatar(cid, window, cx);
                                                        app.open_expanded_face_view(
                                                            Some(new_cid),
                                                            window,
                                                            cx,
                                                        );
                                                        app.status_message = tr!(
                                                            "Split %lld face(s) into new unnamed group",
                                                            split_ids.len()
                                                        );
                                                    }
                                                }))
                                                .child(tr!("Split Out (%lld)", sel_count)),
                                        )
                                        .child(
                                            div()
                                                .id("btn-exp-batch-del")
                                                .px_2()
                                                .py(px(3.0))
                                                .rounded_sm()
                                                .bg(rgb(0x3a1d24))
                                                .border_1()
                                                .border_color(rgb(0x7f1d1d))
                                                .hover(|s| s.bg(rgb(0x52222c)))
                                                .text_xs()
                                                .text_color(rgb(0xfca5a5))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |app, _, window, cx| {
                                                    app.selected_face_detections =
                                                        del_ids.iter().copied().collect();
                                                    app.confirm_delete_selected_faces(window, cx);
                                                }))
                                                .child(tr!("Delete (%lld)", sel_count)),
                                        )
                                    })
                                    .when(!other_clusters.is_empty(), |row| {
                                        row.child(
                                            div()
                                                .id("btn-exp-toggle-move-picker")
                                                .px_2()
                                                .py(px(3.0))
                                                .rounded_sm()
                                                .bg(if self.face_move_picker_open {
                                                    rgb(0x283a56)
                                                } else {
                                                    rgb(BG_CARD)
                                                })
                                                .border_1()
                                                .border_color(if self.face_move_picker_open {
                                                    rgb(ACCENT_BLUE)
                                                } else {
                                                    rgb(BORDER_SUBTLE)
                                                })
                                                .text_xs()
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|app, _, _, cx| {
                                                    app.face_move_picker_open =
                                                        !app.face_move_picker_open;
                                                    cx.notify();
                                                }))
                                                .child(if sel_count > 0 {
                                                    tr!("Move %lld To…", sel_count)
                                                } else {
                                                    tr!("Merge Group Into…").to_string()
                                                }),
                                        )
                                    }),
                            ),
                    )
                    // Optional inline destination picker for moving selected detections or merging the whole cluster
                    .when(self.face_move_picker_open && !other_clusters.is_empty(), |col| {
                        let sel_for_move = selected_in_cluster.clone();
                        col.child(
                            div()
                                .p_2()
                                .rounded_sm()
                                .bg(rgb(0x19202e))
                                .border_1()
                                .border_color(rgb(ACCENT_BLUE))
                                .flex()
                                .flex_col()
                                .gap_1p5()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(0x93c5fd))
                                        .child(if sel_for_move.is_empty() {
                                            tr!("Click a target person group to merge this entire group into:")
                                        } else {
                                            tr!("Click a target person group to move selected face(s) into:")
                                        }),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .gap_1p5()
                                        .children(other_clusters.into_iter().map(|target| {
                                            let tid = target.id;
                                            let tlabel = target
                                                .name
                                                .clone()
                                                .unwrap_or_else(|| tr!("Group #%@", tid));
                                            let tlabel_click = tlabel.clone();
                                            let tcount = target.face_ids.len();
                                            let move_ids = sel_for_move.clone();
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "exp-move-dst-{tid}"
                                                ))))
                                                .px_2()
                                                .py_1()
                                                .rounded_sm()
                                                .bg(rgb(BG_CARD))
                                                .border_1()
                                                .border_color(rgb(BORDER_SUBTLE))
                                                .hover(|s| s.bg(rgb(ACCENT_BLUE)))
                                                .text_xs()
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |app, _, window, cx| {
                                                    if move_ids.is_empty() {
                                                        app.face_db.merge_clusters(cid, tid);
                                                        if app.filter_face_cluster == Some(cid) {
                                                            app.filter_face_cluster = Some(tid);
                                                        }
                                                        if let Some(old) =
                                                            app.face_avatars.remove(&cid)
                                                        {
                                                            let _ = window.drop_image(old);
                                                        }
                                                        app.face_move_picker_open = false;
                                                        app.save_face_db_logged();
                                                        app.open_expanded_face_view(
                                                            Some(tid),
                                                            window,
                                                            cx,
                                                        );
                                                        app.status_message =
                                                            tr!("Merged group into '%@'", tlabel_click);
                                                    } else {
                                                        let moved = app
                                                            .face_db
                                                            .move_detections_to_cluster(
                                                                &move_ids, tid,
                                                            );
                                                        app.selected_face_detections.clear();
                                                        app.face_move_picker_open = false;
                                                        if !app
                                                            .face_db
                                                            .clusters
                                                            .iter()
                                                            .any(|c| c.id == cid)
                                                        {
                                                            app.expanded_face_cluster = Some(tid);
                                                        } else {
                                                            app.refresh_cluster_avatar(
                                                                cid, window, cx,
                                                            );
                                                        }
                                                        app.save_face_db_logged();
                                                        app.status_message =
                                                            tr!("Moved %lld face(s) into '%@'", moved, tlabel_click);
                                                        cx.notify();
                                                    }
                                                }))
                                                .child(tr!("%@ (%lld)", tlabel, tcount))
                                        })),
                                ),
                        )
                    })
                    // Scrollable grid of every individual face detection in this cluster (fills full workspace height)
                    .child(
                        div()
                            .id("exp-face-det-grid")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .flex()
                            .flex_wrap()
                            .content_start()
                            .gap_3()
                            .p_1()
                            .children(detections.into_iter().map(|det| {
                                let fid = det.id;
                                let is_sel = self.selected_face_detections.contains(&fid);
                                let is_key = rep_id == Some(fid);
                                let det_av = self.face_detection_avatars.get(&fid).cloned();
                                let fname = det.photo_name.clone();
                                let fname_open = det.photo_name.clone();
                                let conf_pct = (det.confidence * 100.0).round() as u32;
                                let doubt_help = self.face_match_doubt(fid).map(|d| {
                                    tr!(
                                        "%@\nSelect it and choose This Match Is Right if it’s right.",
                                        d.explanation()
                                    )
                                });

                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "exp-det-card-{fid}"
                                    ))))
                                    .w(px(148.0))
                                    .p_2()
                                    .rounded_md()
                                    .bg(if is_sel {
                                        rgb(0x1f2d47)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .border_1()
                                    .border_color(if is_sel {
                                        rgb(ACCENT_BLUE)
                                    } else if is_key {
                                        rgb(0xd97706)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .flex()
                                    .flex_col()
                                    .gap_1p5()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        if app.selected_face_detections.contains(&fid) {
                                            app.selected_face_detections.remove(&fid);
                                        } else {
                                            app.selected_face_detections.insert(fid);
                                        }
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .w_full()
                                            .h(px(116.0))
                                            .rounded_sm()
                                            .overflow_hidden()
                                            .bg(rgb(0x1c1c21))
                                            .relative()
                                            .child(match det_av {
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
                                                    .child(tr!("Loading…"))
                                                    .into_any_element(),
                                            })
                                            .when(is_key, |el| {
                                                el.child(
                                                    div()
                                                        .absolute()
                                                        .top(px(4.0))
                                                        .left(px(4.0))
                                                        .px_1p5()
                                                        .py(px(1.0))
                                                        .rounded_full()
                                                        .bg(rgba(0xd97706e6))
                                                        .text_size(px(9.5))
                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                        .text_color(rgb(0xffffff))
                                                        .child(tr!("★ Key")),
                                                )
                                            })
                                            // Subtle "double-check" marker for an uncertain match.
                                            .when_some(doubt_help, |el, help| {
                                                el.child(
                                                    div()
                                                        .id(ElementId::Name(SharedString::from(format!(
                                                            "exp-det-doubt-{fid}"
                                                        ))))
                                                        .absolute()
                                                        .bottom(px(4.0))
                                                        .left(px(4.0))
                                                        .size(px(16.0))
                                                        .rounded_full()
                                                        .bg(rgba(0xf97316e6))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .text_size(px(10.0))
                                                        .font_weight(gpui::FontWeight::BOLD)
                                                        .text_color(rgb(0xffffff))
                                                        .tooltip(make_tooltip(help))
                                                        .child("?"),
                                                )
                                            })
                                            .when(is_sel, |el| {
                                                el.child(
                                                    div()
                                                        .absolute()
                                                        .top(px(4.0))
                                                        .right(px(4.0))
                                                        .size(px(18.0))
                                                        .rounded_full()
                                                        .bg(rgb(ACCENT_BLUE))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .text_size(px(10.0))
                                                        .text_color(rgb(0xffffff))
                                                        .child("✓"),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .overflow_hidden()
                                                    .whitespace_nowrap()
                                                    .text_size(px(10.5))
                                                    .text_color(rgb(TEXT_PRIMARY))
                                                    .child(fname),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(9.5))
                                                    .text_color(rgb(TEXT_MUTED))
                                                    .child(format!("{conf_pct}%")),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .id(ElementId::Name(SharedString::from(
                                                        format!("exp-det-key-{fid}"),
                                                    )))
                                                    .px_1()
                                                    .py(px(1.5))
                                                    .rounded_sm()
                                                    .bg(rgb(BG_SURFACE))
                                                    .hover(|s| s.bg(rgb(0x4a3310)))
                                                    .text_size(px(9.5))
                                                    .text_color(if is_key {
                                                        rgb(0xfbbf24)
                                                    } else {
                                                        rgb(TEXT_SECONDARY)
                                                    })
                                                    .cursor_pointer()
                                                    .tooltip(make_tooltip(
                                                        tr!("Set as Key Face avatar for this group"),
                                                    ))
                                                    .on_click(cx.listener(
                                                        move |app, _, window, cx| {
                                                            cx.stop_propagation();
                                                            if app
                                                                .face_db
                                                                .set_representative_face(cid, fid)
                                                            {
                                                                app.save_face_db_logged();
                                                                app.refresh_cluster_avatar(
                                                                    cid, window, cx,
                                                                );
                                                                app.status_message =
                                                                    tr!("Updated group key face")
                                                                        .to_string();
                                                            }
                                                        },
                                                    ))
                                                    .child("★"),
                                            )
                                            .child(
                                                div()
                                                    .id(ElementId::Name(SharedString::from(
                                                        format!("exp-det-loupe-{fid}"),
                                                    )))
                                                    .px_1p5()
                                                    .py(px(1.5))
                                                    .rounded_sm()
                                                    .bg(rgb(BG_SURFACE))
                                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                    .text_size(px(9.5))
                                                    .text_color(rgb(0x93c5fd))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(
                                                        move |app, _, window, cx| {
                                                            cx.stop_propagation();
                                                            app.open_photo_by_filename_in_loupe(
                                                                &fname_open,
                                                                window,
                                                                cx,
                                                            );
                                                        },
                                                    ))
                                                    .child(tr!("Loupe")),
                                            )
                                            .child(
                                                div()
                                                    .id(ElementId::Name(SharedString::from(
                                                        format!("exp-det-split-{fid}"),
                                                    )))
                                                    .px_1p5()
                                                    .py(px(1.5))
                                                    .rounded_sm()
                                                    .bg(rgb(BG_SURFACE))
                                                    .hover(|s| s.bg(rgb(0x283a56)))
                                                    .text_size(px(9.5))
                                                    .text_color(rgb(TEXT_SECONDARY))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(
                                                        move |app, _, window, cx| {
                                                            cx.stop_propagation();
                                                            if let Some(new_cid) = app
                                                                .face_db
                                                                .split_detection_to_new_cluster(fid)
                                                            {
                                                                app.selected_face_detections
                                                                    .remove(&fid);
                                                                app.save_face_db_logged();
                                                                app.refresh_cluster_avatar(
                                                                    cid, window, cx,
                                                                );
                                                                app.open_expanded_face_view(
                                                                    Some(new_cid),
                                                                    window,
                                                                    cx,
                                                                );
                                                                app.status_message =
                                                                    tr!("Split face into new group")
                                                                        .to_string();
                                                            }
                                                        },
                                                    ))
                                                    .child(tr!("Split")),
                                            )
                                            .child(
                                                div()
                                                    .id(ElementId::Name(SharedString::from(
                                                        format!("exp-det-del-{fid}"),
                                                    )))
                                                    .px_1()
                                                    .py(px(1.5))
                                                    .rounded_sm()
                                                    .bg(rgb(BG_SURFACE))
                                                    .hover(|s| s.bg(rgb(0x4c1d24)))
                                                    .text_size(px(10.0))
                                                    .text_color(rgb(0xfca5a5))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(
                                                        move |app, _, window, cx| {
                                                            cx.stop_propagation();
                                                            if app.face_db.delete_detection(fid) {
                                                                app.selected_face_detections
                                                                    .remove(&fid);
                                                                if !app
                                                                    .face_db
                                                                    .clusters
                                                                    .iter()
                                                                    .any(|c| c.id == cid)
                                                                {
                                                                    app.expanded_face_cluster =
                                                                        None;
                                                                } else {
                                                                    app.refresh_cluster_avatar(
                                                                        cid, window, cx,
                                                                    );
                                                                }
                                                                app.save_face_db_logged();
                                                                app.status_message =
                                                                    tr!("Removed face detection")
                                                                        .to_string();
                                                                cx.notify();
                                                            }
                                                        },
                                                    ))
                                                    .child("×"),
                                            ),
                                    )
                            })),
                    ),
                    )
                    .into_any_element()
            } else {
                div()
                    .p_6()
                    .text_sm()
                    .text_color(rgb(TEXT_MUTED))
                    .child(tr!("Face group no longer exists."))
                    .into_any_element()
            }
        } else {
            // The group grid and review queue (`ui_face_grid`) draw themselves; see above.
            div().into_any_element()
        };

        div()
            .id("faces-center-view")
            .flex_1()
            .h_full()
            .min_w_0()
            .bg(rgb(BG_CANVAS))
            .flex()
            .flex_col()
            .overflow_hidden()
            // Full-width model download / missing banner (SwiftUI PR #170)
            .children(self.render_face_model_expanded_banner(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .p_4()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(body),
            )
            .into_any_element()
    }


}
