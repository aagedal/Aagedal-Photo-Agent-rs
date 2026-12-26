use super::*;

impl PhotoApp {
    // -------------------------------------------------------------------------
    // Primary Workspace 5: Deliver (3.0.0-beta.9/10)
    //   Left = Delivery Queue with Scope Picker, Right = Readiness + Export + FTP + Mission Notes
    // -------------------------------------------------------------------------

    pub(super) fn deliver_queue_indices(&self) -> (Vec<usize>, usize, usize, usize) {
        let all_visible = self.visible_indices();
        let selected: Vec<usize> = self.selected_indices.iter().copied().collect();
        let rated: Vec<usize> = all_visible
            .iter()
            .copied()
            .filter(|&i| {
                self.photos
                    .get(i)
                    .and_then(|p| self.metadata_map.get(&p.path))
                    .map(|m| m.rating > 0)
                    .unwrap_or(false)
            })
            .collect();
        let sel_count = selected.len();
        let rated_count = rated.len();
        let all_count = all_visible.len();
        let target = match self.deliver_scope {
            DeliverSelectionScope::Selected => selected,
            DeliverSelectionScope::Rated => rated,
            DeliverSelectionScope::AllVisible => all_visible,
        };
        (target, sel_count, rated_count, all_count)
    }

    pub(super) fn apply_deliver_scope_to_selection(&mut self) {
        let (target, _, _, _) = self.deliver_queue_indices();
        if !target.is_empty() {
            self.selected_indices = target.iter().copied().collect();
            self.primary_index = target.first().copied();
            self.sync_form_from_selection();
        }
    }

    pub(super) fn active_deadline_profile(&self) -> DeadlineProfile {
        self.deadline_profiles
            .get(self.active_deadline_profile_idx)
            .cloned()
            .unwrap_or_default()
    }

    pub(super) fn build_deadline_candidates(&self, indices: &[usize]) -> Vec<DeadlineCandidateItem> {
        indices
            .iter()
            .enumerate()
            .filter_map(|(seq, &idx)| {
                let entry = self.photos.get(idx)?;
                let meta = self
                    .metadata_map
                    .get(&entry.path)
                    .cloned()
                    .unwrap_or_default();
                let tech = self
                    .technical_map
                    .get(&entry.path)
                    .cloned()
                    .unwrap_or_default();
                let output_filename = resolve_export_filename(
                    &self.export_preset,
                    &entry.path,
                    &meta,
                    &tech,
                    &self.custom_vars,
                    seq + 1,
                );
                let has_voice_memo = entry.path.with_extension("WAV").is_file()
                    || entry.path.with_extension("wav").is_file();
                let is_edited = self
                    .edits
                    .get(&entry.path)
                    .is_some_and(|e| !e.is_identity());
                Some(DeadlineCandidateItem {
                    source_path: entry.path.clone(),
                    output_filename,
                    metadata: meta,
                    has_voice_memo,
                    is_edited,
                })
            })
            .collect()
    }

    pub(super) fn render_deliver_center(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (target_indices, sel_count, rated_count, all_count) = self.deliver_queue_indices();
        let target_count = target_indices.len();
        let folder_name = self
            .current_dir
            .as_ref()
            .and_then(|p| p.file_name().and_then(|s| s.to_str()))
            .unwrap_or("No folder")
            .to_string();

        let mut missing_count = 0usize;
        let mut edited_count = 0usize;
        let mut first_missing: Option<(usize, String)> = None;
        for &idx in &target_indices {
            if let Some(entry) = self.photos.get(idx) {
                if self
                    .edits
                    .get(&entry.path)
                    .is_some_and(|e| !e.is_identity())
                {
                    edited_count += 1;
                }
                let meta = self.metadata_map.get(&entry.path);
                let hl_empty = meta
                    .map(|m| m.headline.trim().is_empty())
                    .unwrap_or(true);
                let desc_empty = meta
                    .map(|m| m.description.trim().is_empty())
                    .unwrap_or(true);
                if hl_empty || desc_empty {
                    missing_count += 1;
                    if first_missing.is_none() {
                        first_missing = Some((idx, entry.file_name.clone()));
                    }
                }
            }
        }

        let linked_mission_info: Option<(String, Vec<MissionContact>, String)> = self
            .active_folder_mission_context
            .as_ref()
            .map(|ctx| {
                (
                    ctx.mission_title.clone(),
                    ctx.effective_contacts(),
                    ctx.shoot_notes.clone(),
                )
            })
            .or_else(|| {
                self.current_dir
                    .as_deref()
                    .and_then(|d| self.mission_store.mission_for_folder(d))
                    .map(|m| (m.display_title(), m.non_empty_contacts(), m.shoot_notes.clone()))
            });
        let active_upload_dest = self.active_upload_destination();
        let upload_dest_tip = format!(
            "Upload {target_count} queued photo(s) → {} ({})",
            active_upload_dest.name,
            active_upload_dest.protocol.label()
        );
        let drawer_collides = matches!(
            self.active_drawer,
            ActiveDrawer::Export | ActiveDrawer::Upload
        );

        let scope_btn = |scope: DeliverSelectionScope,
                         label: &'static str,
                         count: usize,
                         cx: &mut Context<Self>| {
            let active = self.deliver_scope == scope;
            div()
                .id(ElementId::Name(SharedString::from(format!(
                    "del-scope-{scope:?}"
                ))))
                .h(px(26.0))
                .px_2p5()
                .rounded_sm()
                .bg(if active {
                    rgb(ACCENT_BLUE)
                } else {
                    rgb(0x232328)
                })
                .hover(|s| {
                    s.bg(if active {
                        rgb(0x2563eb)
                    } else {
                        rgb(BG_CARD_HOVER)
                    })
                })
                .flex()
                .items_center()
                .gap(px(4.0))
                .text_xs()
                .font_weight(if active {
                    gpui::FontWeight::SEMIBOLD
                } else {
                    gpui::FontWeight::NORMAL
                })
                .text_color(if active {
                    rgb(0xffffff)
                } else {
                    rgb(TEXT_SECONDARY)
                })
                .cursor_pointer()
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.deliver_scope = scope;
                    cx.notify();
                }))
                .child(format!("{label} ({count})"))
        };

        // Left Queue Pane
        let queue_pane = div()
            .flex_1()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(rgb(BG_CANVAS))
            // Minimal single-row 44px header matching Analysis
            .child(
                div()
                    .h(px(44.0))
                    .px_3()
                    .flex_shrink_0()
                    .bg(rgb(0x1b1b1f))
                    .border_b_1()
                    .border_color(rgb(0x2d2d33))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .id("del-queue-chip")
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .tooltip(make_tooltip(format!(
                                "{target_count} queued from {folder_name}"
                            )))
                            .child(icons::icon(icons::PAPERPLANE, 13.0, TEXT_MUTED))
                            .child(
                                div()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child(format!("{target_count}")),
                            )
                            .child(div().text_color(rgb(TEXT_MUTED)).child(format!("· {folder_name}"))),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .p(px(2.0))
                            .rounded_md()
                            .bg(rgb(0x232328))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .gap(px(2.0))
                            .child(scope_btn(
                                DeliverSelectionScope::Selected,
                                "Selected",
                                sel_count,
                                cx,
                            ))
                            .child(scope_btn(
                                DeliverSelectionScope::Rated,
                                "Rated ★+",
                                rated_count,
                                cx,
                            ))
                            .child(scope_btn(
                                DeliverSelectionScope::AllVisible,
                                "All",
                                all_count,
                                cx,
                            )),
                    ),
            )
            // Queue rows or minimal empty state
            .child(if target_indices.is_empty() {
                let empty_tip = if self.photos.is_empty() {
                    "Open a folder with photos to export or upload"
                } else {
                    "Switch the delivery scope above or select photos in Organize"
                };
                div()
                    .id("del-empty-state")
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .tooltip(make_tooltip(empty_tip))
                    .child(icons::icon(icons::PAPERPLANE, 24.0, TEXT_MUTED))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(rgb(TEXT_SECONDARY))
                            .child("No queued photos"),
                    )
                    .into_any_element()
            } else {
                div()
                    .id("deliver-queue-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .children(target_indices.iter().copied().filter_map(|idx| {
                        let entry = self.photos.get(idx)?;
                        let meta = self.metadata_map.get(&entry.path);
                        let headline = meta
                            .map(|m| m.headline.trim().to_string())
                            .unwrap_or_default();
                        let desc = meta
                            .map(|m| m.description.trim().to_string())
                            .unwrap_or_default();
                        let rating = meta.map(|m| m.rating).unwrap_or(0);
                        let has_basics = !headline.is_empty() && !desc.is_empty();
                        let missing_tip = match (headline.is_empty(), desc.is_empty()) {
                            (false, false) => "Ready (Headline & Caption present)".to_string(),
                            (true, true) => "Missing: Headline, Caption".to_string(),
                            (true, false) => "Missing: Headline".to_string(),
                            (false, true) => "Missing: Caption".to_string(),
                        };
                        let is_edited = self
                            .edits
                            .get(&entry.path)
                            .map(|e| !e.is_identity())
                            .unwrap_or(false);
                        let is_uploaded = self.uploaded_tracker.is_uploaded(&entry.file_name);
                        let is_pending = self.primary_index == Some(idx) && self.form.dirty;
                        let thumb = self.thumbnails.get(&entry.path);

                        Some(
                            div()
                                .id(ElementId::Name(SharedString::from(format!(
                                    "del-row-{idx}"
                                ))))
                                .px_2p5()
                                .py_1p5()
                                .rounded_md()
                                .bg(rgb(0x212126))
                                .border_1()
                                .border_color(rgb(0x2e2e36))
                                .hover(|s| s.bg(rgb(0x26262d)))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        // Readiness dot/icon with exact per-field tooltip
                                        .child(
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "del-ready-{idx}"
                                                ))))
                                                .size(px(18.0))
                                                .flex_shrink_0()
                                                .rounded_full()
                                                .bg(if has_basics {
                                                    rgb(0x163826)
                                                } else {
                                                    rgb(0x3f2812)
                                                })
                                                .border_1()
                                                .border_color(if has_basics {
                                                    rgb(ACCENT_GREEN)
                                                } else {
                                                    rgb(ACCENT_ORANGE)
                                                })
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .tooltip(make_tooltip(missing_tip))
                                                .child(if has_basics {
                                                    icons::icon(icons::CHECK, 10.0, 0x86efac)
                                                } else {
                                                    icons::icon(icons::ALERT_TRIANGLE, 10.0, ACCENT_ORANGE)
                                                }),
                                        )
                                        // Mini thumb
                                        .child(
                                            div()
                                                .w(px(40.0))
                                                .h(px(30.0))
                                                .flex_shrink_0()
                                                .rounded_sm()
                                                .overflow_hidden()
                                                .bg(rgb(0x111113))
                                                .border_1()
                                                .border_color(rgb(0x303038))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .when_some(thumb, |d, t| {
                                                    d.child(
                                                        img(t.image.clone())
                                                            .size_full()
                                                            .object_fit(ObjectFit::Cover),
                                                    )
                                                }),
                                        )
                                        // Filename + stars + icon badges + headline
                                        .child(
                                            div()
                                                .min_w_0()
                                                .flex_1()
                                                .flex()
                                                .flex_col()
                                                .gap(px(1.5))
                                                .child(
                                                    div()
                                                        .min_w_0()
                                                        .flex()
                                                        .items_center()
                                                        .gap_1p5()
                                                        .child(
                                                            div()
                                                                .min_w_0()
                                                                .overflow_hidden()
                                                                .whitespace_nowrap()
                                                                .text_ellipsis()
                                                                .text_xs()
                                                                .font_weight(
                                                                    gpui::FontWeight::MEDIUM,
                                                                )
                                                                .text_color(rgb(TEXT_PRIMARY))
                                                                .child(entry.file_name.clone()),
                                                        )
                                                        .when(rating > 0, |r| {
                                                            r.child(
                                                                div()
                                                                    .flex_shrink_0()
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap(px(1.0))
                                                                    .children((0..rating.min(5)).map(|_| {
                                                                        icons::icon(
                                                                            icons::STAR_FILLED,
                                                                            9.5,
                                                                            ACCENT_STAR,
                                                                        )
                                                                    })),
                                                            )
                                                        })
                                                        .when(is_edited, |r| {
                                                            r.child(
                                                                div()
                                                                    .id(ElementId::Name(SharedString::from(format!(
                                                                        "del-ed-{idx}"
                                                                    ))))
                                                                    .flex_shrink_0()
                                                                    .size(px(15.0))
                                                                    .rounded_sm()
                                                                    .bg(rgb(0x2e2144))
                                                                    .flex()
                                                                    .items_center()
                                                                    .justify_center()
                                                                    .tooltip(make_tooltip("Non-destructive edits applied"))
                                                                    .child(icons::icon(icons::EDIT_SPARK, 9.5, 0xc4b5fd)),
                                                            )
                                                        })
                                                        .when(is_pending, |r| {
                                                            r.child(
                                                                div()
                                                                    .flex_shrink_0()
                                                                    .px_1p5()
                                                                    .py(px(0.5))
                                                                    .rounded_full()
                                                                    .bg(rgb(0x3a2512))
                                                                    .border_1()
                                                                    .border_color(rgb(ACCENT_ORANGE))
                                                                    .text_size(px(9.5))
                                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                                    .text_color(rgb(0xfdba74))
                                                                    .child("Pending"),
                                                            )
                                                        })
                                                        .when(is_uploaded, |r| {
                                                            r.child(
                                                                div()
                                                                    .id(ElementId::Name(SharedString::from(format!(
                                                                        "del-up-{idx}"
                                                                    ))))
                                                                    .flex_shrink_0()
                                                                    .size(px(15.0))
                                                                    .rounded_sm()
                                                                    .bg(rgb(0x1d3452))
                                                                    .flex()
                                                                    .items_center()
                                                                    .justify_center()
                                                                    .tooltip(make_tooltip("Previously delivered / uploaded"))
                                                                    .child(icons::icon(icons::PAPERPLANE, 9.5, 0x93c5fd)),
                                                            )
                                                        }),
                                                )
                                                .child(
                                                    div()
                                                        .min_w_0()
                                                        .overflow_hidden()
                                                        .whitespace_nowrap()
                                                        .text_ellipsis()
                                                        .text_xs()
                                                        .text_color(if headline.is_empty() {
                                                            rgb(TEXT_MUTED)
                                                        } else {
                                                            rgb(TEXT_SECONDARY)
                                                        })
                                                        .child(if headline.is_empty() {
                                                            "—".to_string()
                                                        } else {
                                                            headline
                                                        }),
                                                ),
                                        ),
                                )
                                // Clear labeled Review button matching SwiftUI
                                .child(
                                    div()
                                        .id(ElementId::Name(SharedString::from(format!(
                                            "del-review-{idx}"
                                        ))))
                                        .flex_shrink_0()
                                        .h(px(24.0))
                                        .px_2()
                                        .rounded_sm()
                                        .bg(rgb(BG_CARD))
                                        .border_1()
                                        .border_color(rgb(BORDER_SUBTLE))
                                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .text_xs()
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .cursor_pointer()
                                        .tooltip(make_tooltip("Open in Review / Caption Desk"))
                                        .on_click(cx.listener(move |app, _, window, cx| {
                                            app.open_in_caption(idx, window, cx);
                                        }))
                                        .child("Review"),
                                ),
                        )
                    }))
                    .into_any_element()
            });

        // Sleek 264px Right Delivery Inspector (auto-hidden while Export/Upload drawer is open)
        let disabled = target_count == 0;
        let ready_count = target_count.saturating_sub(missing_count);
        let readiness_tip = if target_count == 0 {
            "No photos queued".to_string()
        } else if missing_count == 0 {
            format!("All {target_count} queued photo(s) have Headline & Caption")
        } else {
            format!("{missing_count} of {target_count} photo(s) missing Headline or Caption")
        };

        let right_inspector = div()
            .id("deliver-right-inspector")
            .w(px(264.0))
            .h_full()
            .flex_shrink_0()
            .bg(rgb(BG_SIDEBAR))
            .border_l_1()
            .border_color(rgb(0x2d2d33))
            .overflow_y_scroll()
            .p_3()
            .flex()
            .flex_col()
            .gap_3()
            // 1. Compact Readiness Strip
            .child(
                div()
                    .pb_2p5()
                    .border_b_1()
                    .border_color(rgb(0x2c2c34))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .id("del-readiness-pill")
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .text_xs()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(if target_count == 0 {
                                rgb(TEXT_MUTED)
                            } else if missing_count == 0 {
                                rgb(0x86efac)
                            } else {
                                rgb(0xfdba74)
                            })
                            .tooltip(make_tooltip(readiness_tip))
                            .child(icons::icon(
                                if missing_count == 0 && target_count > 0 {
                                    icons::CHECK
                                } else {
                                    icons::ALERT_TRIANGLE
                                },
                                12.5,
                                if target_count == 0 {
                                    TEXT_MUTED
                                } else if missing_count == 0 {
                                    0x86efac
                                } else {
                                    ACCENT_ORANGE
                                },
                            ))
                            .child(if target_count == 0 {
                                "Empty".to_string()
                            } else if missing_count == 0 {
                                format!("{ready_count}/{target_count} Ready")
                            } else {
                                format!("{missing_count} Missing")
                            }),
                    )
                    .when_some(first_missing, |row, (fix_idx, fix_name)| {
                        row.child(
                            div()
                                .id("del-fix-first")
                                .size(px(24.0))
                                .rounded_sm()
                                .bg(rgb(BG_CARD))
                                .border_1()
                                .border_color(rgb(ACCENT_ORANGE))
                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .tooltip(make_tooltip(format!("Fix first incomplete in Review: {fix_name}")))
                                .on_click(cx.listener(move |app, _, window, cx| {
                                    app.open_in_caption(fix_idx, window, cx);
                                }))
                                .child(icons::icon(icons::PEN_LINE, 12.0, ACCENT_ORANGE)),
                        )
                    }),
            )
            // 2. Export & Report Icon Grid
            .child(
                div()
                    .pb_2p5()
                    .border_b_1()
                    .border_color(rgb(0x2c2c34))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .id("del-btn-export-studio")
                            .w_full()
                            .h(px(30.0))
                            .rounded_md()
                            .bg(if disabled {
                                rgb(0x2a2a32)
                            } else {
                                rgb(ACCENT_BLUE)
                            })
                            .when(!disabled, |d| d.hover(|s| s.bg(rgb(0x2563eb))).cursor_pointer())
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap_1p5()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(if disabled {
                                rgb(TEXT_MUTED)
                            } else {
                                rgb(0xffffff)
                            })
                            .tooltip(make_tooltip(
                                "Open Export Studio (presets, format, resize, rename, watermark, color space)",
                            ))
                            .when(!disabled, |d| {
                                d.on_click(cx.listener(|app, _, _, cx| {
                                    app.apply_deliver_scope_to_selection();
                                    app.active_drawer = ActiveDrawer::Export;
                                    cx.notify();
                                }))
                            })
                            .child(icons::icon(
                                icons::EXPORT_PHOTO,
                                13.5,
                                if disabled { TEXT_MUTED } else { 0xffffff },
                            ))
                            .child("Export…"),
                    )
                    .child(
                        div()
                            .id("del-btn-render-edited")
                            .w_full()
                            .h(px(28.0))
                            .rounded_sm()
                            .bg(if edited_count == 0 {
                                rgb(0x232329)
                            } else {
                                rgb(0x28213d)
                            })
                            .border_1()
                            .border_color(if edited_count == 0 {
                                rgb(BORDER_SUBTLE)
                            } else {
                                rgb(0x7c5fd4)
                            })
                            .when(edited_count > 0, |d| {
                                d.hover(|s| s.bg(rgb(0x352b52))).cursor_pointer()
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap_1p5()
                            .text_xs()
                            .text_color(if edited_count == 0 {
                                rgb(TEXT_MUTED)
                            } else {
                                rgb(0xd8b4fe)
                            })
                            .tooltip(make_tooltip(
                                "Render only edited queued photos directly into <folder>/Edited/",
                            ))
                            .when(edited_count > 0, |d| {
                                d.on_click(cx.listener(|app, _, window, cx| {
                                    app.export_edited_to_subfolder(window, cx);
                                }))
                            })
                            .child(icons::icon(
                                icons::EDIT_SPARK,
                                12.0,
                                if edited_count == 0 { TEXT_MUTED } else { 0xc4b5fd },
                            ))
                            .child(format!("Render Edited ({edited_count})")),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .id("del-btn-quick-jpg")
                                    .flex_1()
                                    .h(px(28.0))
                                    .rounded_sm()
                                    .bg(rgb(BG_CARD))
                                    .border_1()
                                    .border_color(rgb(BORDER_SUBTLE))
                                    .when(!disabled, |d| {
                                        d.hover(|s| s.bg(rgb(BG_CARD_HOVER))).cursor_pointer()
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .gap_1()
                                    .text_xs()
                                    .text_color(if disabled {
                                        rgb(TEXT_MUTED)
                                    } else {
                                        rgb(TEXT_PRIMARY)
                                    })
                                    .tooltip(make_tooltip(format!(
                                        "Quick export as JPEG ({}% quality)",
                                        self.export_preset.jpeg_quality
                                    )))
                                    .when(!disabled, |d| {
                                        d.on_click(cx.listener(|app, _, window, cx| {
                                            app.apply_deliver_scope_to_selection();
                                            app.export_preset.format = ExportFormat::Jpeg;
                                            app.export_selected_photo(window, cx);
                                        }))
                                    })
                                    .child(icons::icon(icons::PHOTO_FRAME, 11.5, TEXT_SECONDARY))
                                    .child("JPG"),
                            )
                            .child(
                                div()
                                    .id("del-btn-quick-png")
                                    .flex_1()
                                    .h(px(28.0))
                                    .rounded_sm()
                                    .bg(rgb(BG_CARD))
                                    .border_1()
                                    .border_color(rgb(BORDER_SUBTLE))
                                    .when(!disabled, |d| {
                                        d.hover(|s| s.bg(rgb(BG_CARD_HOVER))).cursor_pointer()
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .gap_1()
                                    .text_xs()
                                    .text_color(if disabled {
                                        rgb(TEXT_MUTED)
                                    } else {
                                        rgb(TEXT_PRIMARY)
                                    })
                                    .tooltip(make_tooltip("Quick export lossless PNG"))
                                    .when(!disabled, |d| {
                                        d.on_click(cx.listener(|app, _, window, cx| {
                                            app.apply_deliver_scope_to_selection();
                                            app.export_preset.format = ExportFormat::Png;
                                            app.export_selected_photo(window, cx);
                                        }))
                                    })
                                    .child(icons::icon(icons::PHOTO_FRAME, 11.5, TEXT_SECONDARY))
                                    .child("PNG"),
                            )
                            .child(
                                div()
                                    .id("del-btn-csv")
                                    .size(px(28.0))
                                    .rounded_sm()
                                    .bg(rgb(BG_CARD))
                                    .border_1()
                                    .border_color(rgb(BORDER_SUBTLE))
                                    .when(!disabled, |d| {
                                        d.hover(|s| s.bg(rgb(BG_CARD_HOVER))).cursor_pointer()
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .tooltip(make_tooltip("Export Metadata CSV report"))
                                    .when(!disabled, |d| {
                                        d.on_click(cx.listener(|app, _, window, cx| {
                                            app.apply_deliver_scope_to_selection();
                                            app.export_selection_csv(window, cx);
                                        }))
                                    })
                                    .child(icons::icon(
                                        icons::STRUCTURED_DOC,
                                        13.0,
                                        if disabled { TEXT_MUTED } else { TEXT_SECONDARY },
                                    )),
                            )
                            .child(
                                div()
                                    .id("del-btn-sheet")
                                    .size(px(28.0))
                                    .rounded_sm()
                                    .bg(rgb(BG_CARD))
                                    .border_1()
                                    .border_color(rgb(BORDER_SUBTLE))
                                    .when(!disabled, |d| {
                                        d.hover(|s| s.bg(rgb(BG_CARD_HOVER))).cursor_pointer()
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .tooltip(make_tooltip("Export HTML Contact Sheet"))
                                    .when(!disabled, |d| {
                                        d.on_click(cx.listener(|app, _, window, cx| {
                                            app.apply_deliver_scope_to_selection();
                                            app.export_selection_contact_sheet(window, cx);
                                        }))
                                    })
                                    .child(icons::icon(
                                        icons::VIEW_GRID,
                                        13.0,
                                        if disabled { TEXT_MUTED } else { TEXT_SECONDARY },
                                    )),
                            ),
                    ),
            )
            // 3. Direct Upload / Delivery CTA (accurate destination tooltip, zero help prose)
            .child(
                div()
                    .pb_2p5()
                    .border_b_1()
                    .border_color(rgb(0x2c2c34))
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(
                        div()
                            .id("del-btn-upload")
                            .w_full()
                            .h(px(30.0))
                            .rounded_md()
                            .bg(if disabled {
                                rgb(0x2a2a32)
                            } else {
                                rgb(0x0d9488)
                            })
                            .when(!disabled, |d| d.hover(|s| s.bg(rgb(0x0f766e))).cursor_pointer())
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap_1p5()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(if disabled {
                                rgb(TEXT_MUTED)
                            } else {
                                rgb(0xffffff)
                            })
                            .tooltip(make_tooltip(upload_dest_tip))
                            .when(!disabled, |d| {
                                d.on_click(cx.listener(|app, _, _, cx| {
                                    app.apply_deliver_scope_to_selection();
                                    app.active_drawer = ActiveDrawer::Upload;
                                    cx.notify();
                                }))
                            })
                            .child(icons::icon(
                                icons::UPLOAD,
                                13.0,
                                if disabled { TEXT_MUTED } else { 0xffffff },
                            ))
                            .child(format!("Upload ({target_count})")),
                    )
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(rgb(TEXT_MUTED))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(format!(
                                "{} · {}",
                                active_upload_dest.name,
                                active_upload_dest.protocol.label()
                            )),
                    ),
            )
            // 4. Compact Linked Mission Context (supports multiple contacts & RAW/JPEG folder inheritance)
            .when_some(linked_mission_info, |col, (mission_title, contacts, shoot_notes)| {
                let contact_heading = if contacts.len() == 1 {
                    "Contact Person"
                } else {
                    "Contacts"
                };
                col.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .child(
                            div()
                                .id("del-mission-hdr")
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .text_xs()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(0x93c5fd))
                                .tooltip(make_tooltip("Linked Planned Mission"))
                                .child(icons::icon(icons::CALENDAR, 12.0, 0x93c5fd))
                                .child(mission_title.clone()),
                        )
                        .when(!contacts.is_empty(), |card| {
                            card.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .text_size(px(10.0))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(contact_heading),
                                    )
                                    .children(contacts.into_iter().enumerate().map(|(ci, contact)| {
                                        let clean_email = contact.email.trim().to_string();
                                        let clean_phone: String = contact
                                            .phone
                                            .chars()
                                            .filter(|c| c.is_ascii_digit() || *c == '+')
                                            .collect();
                                        let subj = mission_title.clone();
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "del-mission-contact-{ci}"
                                            ))))
                                            .flex()
                                            .items_start()
                                            .gap_1p5()
                                            .tooltip(make_tooltip("Mission Contact"))
                                            .child(icons::icon(icons::TEAM_USERS, 11.5, TEXT_MUTED))
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .gap(px(1.0))
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(rgb(TEXT_PRIMARY))
                                                            .child(contact.display_summary()),
                                                    )
                                                    .when(!clean_email.is_empty() || !clean_phone.is_empty(), |r| {
                                                        r.child(
                                                            div()
                                                                .mt_1()
                                                                .flex()
                                                                .items_center()
                                                                .gap_1p5()
                                                                .when(!clean_email.is_empty(), |row| {
                                                                    let mail_url = format!(
                                                                        "mailto:{}?subject={}",
                                                                        clean_email,
                                                                        subj.replace(' ', "%20")
                                                                    );
                                                                    row.child(
                                                                        div()
                                                                            .id(ElementId::Name(SharedString::from(format!(
                                                                                "del-mission-mail-{ci}"
                                                                            ))))
                                                                            .h(px(22.0))
                                                                            .px_2()
                                                                            .rounded_sm()
                                                                            .bg(rgb(BG_CARD))
                                                                            .border_1()
                                                                            .border_color(rgb(BORDER_SUBTLE))
                                                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                                            .flex()
                                                                            .items_center()
                                                                            .gap_1()
                                                                            .text_xs()
                                                                            .text_color(rgb(TEXT_PRIMARY))
                                                                            .cursor_pointer()
                                                                            .tooltip(make_tooltip(format!("Email {clean_email}")))
                                                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                                                app.open_external_url(&mail_url, cx);
                                                                            }))
                                                                            .child("Mail"),
                                                                    )
                                                                })
                                                                .when(!clean_phone.is_empty(), |row| {
                                                                    let sms_url = format!("sms:{clean_phone}");
                                                                    row.child(
                                                                        div()
                                                                            .id(ElementId::Name(SharedString::from(format!(
                                                                                "del-mission-sms-{ci}"
                                                                            ))))
                                                                            .h(px(22.0))
                                                                            .px_2()
                                                                            .rounded_sm()
                                                                            .bg(rgb(BG_CARD))
                                                                            .border_1()
                                                                            .border_color(rgb(BORDER_SUBTLE))
                                                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                                            .flex()
                                                                            .items_center()
                                                                            .gap_1()
                                                                            .text_xs()
                                                                            .text_color(rgb(TEXT_PRIMARY))
                                                                            .cursor_pointer()
                                                                            .tooltip(make_tooltip(format!("Message {clean_phone}")))
                                                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                                                app.open_external_url(&sms_url, cx);
                                                                            }))
                                                                            .child("Message"),
                                                                    )
                                                                }),
                                                        )
                                                    }),
                                            )
                                    })),
                            )
                        })
                        .when(!shoot_notes.trim().is_empty(), |card| {
                            card.child(
                                div()
                                    .id("del-mission-notes")
                                    .flex()
                                    .items_start()
                                    .gap_1p5()
                                    .tooltip(make_tooltip("Private Shoot Notes (not exported)"))
                                    .child(icons::icon(icons::LINES_BADGE, 11.5, TEXT_MUTED))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .child(shoot_notes),
                                    ),
                            )
                        }),
                )
            })
            // 5. Deadline Profile, Preflight, Immutable Delivery Plan & Receipts
            .child({
                let profile = self.active_deadline_profile();
                let candidates = self.build_deadline_candidates(&target_indices);
                let preflight = evaluate_deadline_preflight(&profile, &candidates);
                let blockers = preflight.blocker_count();
                let warnings = preflight.warning_count();
                let all_warn_ids = preflight.warning_ids();
                let warnings_accepted = all_warn_ids
                    .iter()
                    .all(|id| self.deadline_accepted_warnings.contains(id));
                let dest_id = active_upload_dest.name.clone();
                let dest_path = active_upload_dest.protocol.label().to_string();
                let target_clone = target_indices.clone();

                div()
                    .pt_2()
                    .border_t_1()
                    .border_color(rgb(0x2c2c34))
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
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child("Deadline & Delivery Plan"),
                            )
                            .child(
                                div()
                                    .id("del-cycle-profile")
                                    .px_1p5()
                                    .py(px(1.5))
                                    .rounded_sm()
                                    .bg(rgb(0x253858))
                                    .hover(|s| s.bg(rgb(0x2e456e)))
                                    .text_size(px(10.0))
                                    .text_color(rgb(0x93c5fd))
                                    .cursor_pointer()
                                    .tooltip(make_tooltip("Cycle newsroom Deadline Profile"))
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        if !app.deadline_profiles.is_empty() {
                                            app.active_deadline_profile_idx =
                                                (app.active_deadline_profile_idx + 1)
                                                    % app.deadline_profiles.len();
                                            app.frozen_delivery_plan = None;
                                            app.deadline_accepted_warnings.clear();
                                        }
                                        cx.notify();
                                    }))
                                    .child(format!("{} ▸", profile.name)),
                            ),
                    )
                    .child(
                        div()
                            .p_2()
                            .rounded_sm()
                            .bg(rgb(0x1f1f25))
                            .border_1()
                            .border_color(if blockers > 0 {
                                rgb(0x7f1d1d)
                            } else if warnings > 0 && !warnings_accepted {
                                rgb(0x78350f)
                            } else {
                                rgb(0x14532d)
                            })
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .text_xs()
                                    .child(
                                        div()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(if blockers > 0 {
                                                rgb(0xfca5a5)
                                            } else if warnings > 0 {
                                                rgb(0xfdba74)
                                            } else {
                                                rgb(0x86efac)
                                            })
                                            .child(format!(
                                                "{blockers} Blocker · {warnings} Warn"
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(9.5))
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(format!(
                                                "{} · {}",
                                                profile.gps_policy.label(),
                                                profile.voice_memo_policy.label()
                                            )),
                                    ),
                            )
                            .children(preflight.issues.iter().take(4).map(|iss| {
                                div()
                                    .text_size(px(10.0))
                                    .text_color(if iss.severity == crate::deadline::PreflightSeverity::Blocker {
                                        rgb(0xfca5a5)
                                    } else {
                                        rgb(0xfdba74)
                                    })
                                    .child(iss.message.clone())
                            }))
                            .when(warnings > 0 && blockers == 0, |card| {
                                let warn_ids_btn = all_warn_ids.clone();
                                card.child(
                                    div()
                                        .id("del-accept-warnings")
                                        .mt_1()
                                        .px_2()
                                        .py(px(2.5))
                                        .rounded_sm()
                                        .bg(if warnings_accepted {
                                            rgb(0x14532d)
                                        } else {
                                            rgb(0x3a2614)
                                        })
                                        .text_size(px(10.0))
                                        .text_color(rgb(0xffffff))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |app, _, _, cx| {
                                            if warnings_accepted {
                                                app.deadline_accepted_warnings.clear();
                                            } else {
                                                app.deadline_accepted_warnings =
                                                    warn_ids_btn.iter().cloned().collect();
                                            }
                                            cx.notify();
                                        }))
                                        .child(if warnings_accepted {
                                            "✓ Warnings Accepted"
                                        } else {
                                            "Accept Warnings to Freeze Plan"
                                        }),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_1p5()
                            .child(
                                div()
                                    .id("del-freeze-plan")
                                    .flex_1()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(if blockers == 0 && warnings_accepted {
                                        rgb(0x253858)
                                    } else {
                                        rgb(0x25252c)
                                    })
                                    .border_1()
                                    .border_color(if blockers == 0 && warnings_accepted {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .text_xs()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .flex()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        let prof = app.active_deadline_profile();
                                        let cands = app.build_deadline_candidates(&target_clone);
                                        let pf = evaluate_deadline_preflight(&prof, &cands);
                                        match freeze_delivery_plan(
                                            &prof,
                                            &pf,
                                            dest_id.clone(),
                                            dest_path.clone(),
                                            &app.deadline_accepted_warnings,
                                            &cands,
                                        ) {
                                            Ok(plan) => {
                                                app.status_message = format!(
                                                    "Frozen Delivery Plan #{} ({} items)",
                                                    plan.fingerprint,
                                                    plan.items.len()
                                                );
                                                app.frozen_delivery_plan = Some(plan);
                                            }
                                            Err(e) => {
                                                app.status_message = format!("Preflight blocked: {e}");
                                            }
                                        }
                                        cx.notify();
                                    }))
                                    .child("Freeze Plan"),
                            )
                            .when_some(self.frozen_delivery_plan.clone(), |row, plan| {
                                row.child(
                                    div()
                                        .id("del-record-receipt")
                                        .flex_1()
                                        .py_1()
                                        .rounded_sm()
                                        .bg(rgb(0x166534))
                                        .hover(|s| s.bg(rgb(0x15803d)))
                                        .text_xs()
                                        .text_color(rgb(0xffffff))
                                        .flex()
                                        .justify_center()
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |app, _, _, cx| {
                                            let now = chrono::Utc::now().to_rfc3339();
                                            let receipt = DeliveryReceipt::from_plan(
                                                &plan,
                                                now.clone(),
                                                now,
                                                true,
                                            );
                                            match append_delivery_receipt(receipt) {
                                                Ok(list) => {
                                                    app.delivery_receipts = list;
                                                    app.frozen_delivery_plan = None;
                                                    app.status_message =
                                                        "Saved privacy-preserving Delivery Receipt".to_string();
                                                }
                                                Err(e) => {
                                                    app.status_message =
                                                        format!("Receipt error: {e}");
                                                }
                                            }
                                            cx.notify();
                                        }))
                                        .child("Save Receipt"),
                                )
                            }),
                    )
                    .when_some(self.frozen_delivery_plan.as_ref(), |d, plan| {
                        d.child(
                            div()
                                .text_size(px(10.0))
                                .text_color(rgb(0x93c5fd))
                                .child(format!(
                                    "Plan #{} · {} item(s) ready",
                                    plan.fingerprint,
                                    plan.items.len()
                                )),
                        )
                    })
                    .when(!self.delivery_receipts.is_empty(), |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(3.0))
                                .child(
                                    div()
                                        .text_size(px(10.0))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(TEXT_MUTED))
                                        .child(format!(
                                            "RECENT RECEIPTS ({})",
                                            self.delivery_receipts.len()
                                        )),
                                )
                                .children(self.delivery_receipts.iter().take(3).map(|r| {
                                    div()
                                        .px_1p5()
                                        .py(px(2.5))
                                        .rounded_sm()
                                        .bg(rgb(0x1b1b21))
                                        .text_size(px(9.5))
                                        .text_color(rgb(TEXT_SECONDARY))
                                        .child(format!(
                                            "{} · {} file(s) · #{}",
                                            r.profile_name,
                                            r.items.len(),
                                            r.plan_fingerprint
                                        ))
                                })),
                        )
                    })
            });

        div()
            .flex_1()
            .h_full()
            .flex()
            .overflow_hidden()
            .child(queue_pane)
            .when(!drawer_collides, |row| row.child(right_inspector))
    }


}
