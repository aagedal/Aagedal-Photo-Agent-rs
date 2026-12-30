use super::*;

impl PhotoApp {
    // -------------------------------------------------------------------------
    // Loupe View (Full-Screen Fast Culling) & Side-by-Side Compare View
    // -------------------------------------------------------------------------

    pub(super) fn commit_manual_face_drag(&mut self, cx: &mut Context<Self>) {
        let Some((x0, y0)) = self.manual_face_drag_start.take() else {
            return;
        };
        let Some((x1, y1)) = self.manual_face_drag_curr.take() else {
            return;
        };
        let x = x0.min(x1).clamp(0.0, 0.98);
        let y = y0.min(y1).clamp(0.0, 0.98);
        let w = (x1 - x0).abs().clamp(0.0, 1.0 - x);
        let h = (y1 - y0).abs().clamp(0.0, 1.0 - y);
        if w < 0.02 || h < 0.02 {
            cx.notify();
            return;
        }
        let Some(entry) = self.primary_index.and_then(|i| self.photos.get(i)) else {
            return;
        };
        let fname = entry.file_name.clone();
        let bbox = crate::faces::FaceBox { x, y, w, h };
        let cid = self.face_db.add_manual_face(fname, bbox, None);
        self.save_face_db_logged();
        self.manual_face_draw_mode = false;
        self.show_face_boxes = true;
        self.face_rename_buf.set_value("");
        self.active_input = Some(InputFieldId::RenameFaceCluster(cid));
        self.status_message = "Added manual face box — type person's name and press Enter".to_string();
        cx.notify();
    }

    pub(super) fn render_loupe_center(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let visible = self.visible_indices();
        let primary = self
            .primary_index
            .or_else(|| visible.first().copied());
        let Some(idx) = primary else {
            return div()
                .flex_1()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgb(BG_CANVAS))
                .text_sm()
                .text_color(rgb(TEXT_MUTED))
                .child("No photo selected")
                .into_any_element();
        };

        let entry = &self.photos[idx];
        let meta = self.metadata_map.get(&entry.path);
        let tech = self.technical_map.get(&entry.path);
        let rating = meta.map(|m| m.rating).unwrap_or(0);
        let is_rejected = meta.map(|m| m.rejected).unwrap_or(false);
        let color_label = meta.map(|m| m.color_label).unwrap_or(ColorLabel::None);
        let headline = meta
            .map(|m| m.headline.trim())
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let pos_in_visible = visible.iter().position(|&v| v == idx).unwrap_or(0) + 1;

        let transient_loupe =
            self.show_before || self.hold_mute_edits || self.hold_show_original_uncropped;
        let cached_preview = if transient_loupe {
            self.rendered_preview
                .clone()
                .map(|arc| (0u32, 0u32, arc))
        } else {
            self.preview_cache.get(&entry.path).cloned()
        };
        let fallback_thumb = self
            .thumbnails
            .get(&entry.path)
            .map(|t| (t.width, t.height, t.image.clone()));
        let active_img = cached_preview.or(fallback_thumb);

        let vp_size_cell = self.loupe_viewport_size.clone();
        let face_bounds_cell = self.edit_viewport_bounds.clone();
        let edr_host_loupe = self.edr_host.clone();
        let loupe_hdr_linear = self.active_loupe_edr_linear(&entry.path);
        let loupe_edr_active = loupe_hdr_linear.is_some() && edr_host_loupe.is_some();
        let loupe_edr_headroom = edr_host_loupe
            .as_ref()
            .map(|h| h.screen_edr_headroom().0)
            .unwrap_or(1.0);
        let (vp_w, vp_h) = self.loupe_viewport_size.get();
        let zoomed = self.zoom_level > 1.05;

        // Compute exact fitted dimensions for pixel-accurate face bounding boxes
        let (img_w, img_h) = active_img
            .as_ref()
            .filter(|(w, h, _)| *w > 0 && *h > 0)
            .map(|(w, h, _)| (*w as f32, *h as f32))
            .or_else(|| {
                tech.filter(|t| t.width > 0 && t.height > 0)
                    .map(|t| (t.width as f32, t.height as f32))
            })
            .unwrap_or((3.0, 2.0));
        let avail_w = vp_w.max(120.0);
        let avail_h = vp_h.max(120.0);
        let fit_scale = (avail_w / img_w).min(avail_h / img_h);
        let fit_w = (img_w * fit_scale).max(64.0);
        let fit_h = (img_h * fit_scale).max(64.0);

        let cluster_info: HashMap<crate::face_id::GroupId, (Option<String>, usize)> = self
            .face_db
            .clusters
            .iter()
            .filter(|c| !c.ignored)
            .map(|c| (c.id, (c.name.clone(), c.face_ids.len())))
            .collect();
        let face_overlays: Vec<(crate::face_id::FaceId, crate::face_id::GroupId, crate::faces::FaceBox, Option<String>, usize)> =
            if ((self.show_face_boxes && self.show_loupe_hud) || self.manual_face_draw_mode) && !zoomed {
                self.face_db
                    .detections
                    .iter()
                    .filter(|d| d.photo_name == entry.file_name)
                    .filter_map(|d| {
                        let (name_opt, cluster_sz) = cluster_info.get(&d.cluster_id)?;
                        Some((d.id, d.cluster_id, d.bbox, name_opt.clone(), *cluster_sz))
                    })
                    .collect()
            } else {
                Vec::new()
            };
        let manual_preview_rect = if let (Some((x0, y0)), Some((x1, y1))) =
            (self.manual_face_drag_start, self.manual_face_drag_curr)
        {
            Some((
                x0.min(x1).clamp(0.0, 1.0),
                y0.min(y1).clamp(0.0, 1.0),
                (x1 - x0).abs().clamp(0.0, 1.0),
                (y1 - y0).abs().clamp(0.0, 1.0),
            ))
        } else {
            None
        };

        let exif_summary = tech.map(|t| t.exif_line()).unwrap_or_default();
        let camera_str = tech.and_then(|t| t.camera.clone()).unwrap_or_default();

        let viewport = div()
            .id("loupe-viewport")
            .flex_1()
            .w_full()
            .bg(rgb(0x000000))
            .relative()
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .cursor(if self.manual_face_draw_mode && !zoomed {
                gpui::CursorStyle::Crosshair
            } else if zoomed {
                gpui::CursorStyle::OpenHand
            } else {
                gpui::CursorStyle::PointingHand
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|app, ev: &MouseDownEvent, _, cx| {
                    app.context_menu = None;
                    if app.manual_face_draw_mode && app.zoom_level <= 1.05 {
                        let b = app.edit_viewport_bounds.get();
                        let bw: f32 = b.size.width.into();
                        let bh: f32 = b.size.height.into();
                        if bw > 4.0 && bh > 4.0 {
                            let mx: f32 = ev.position.x.into();
                            let my: f32 = ev.position.y.into();
                            let ox: f32 = b.origin.x.into();
                            let oy: f32 = b.origin.y.into();
                            let nx = ((mx - ox) / bw).clamp(0.0, 1.0);
                            let ny = ((my - oy) / bh).clamp(0.0, 1.0);
                            app.manual_face_drag_start = Some((nx, ny));
                            app.manual_face_drag_curr = Some((nx, ny));
                            cx.notify();
                            return;
                        }
                    }
                    if ev.click_count >= 2 {
                        app.toggle_zoom(cx);
                    } else if app.zoom_level > 1.05 {
                        let mx: f32 = ev.position.x.into();
                        let my: f32 = ev.position.y.into();
                        app.pan_drag_start = Some((mx, my, app.pan_x, app.pan_y));
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                    app.open_photo_context_menu(idx, ev.position, window, cx);
                }),
            )
            .on_scroll(cx.listener(|app, ev: &ScrollEvent, _, cx| {
                app.handle_viewport_scroll(ev, cx);
            }))
            .child(
                canvas(
                    move |bounds, _, _| {
                        let w: f32 = bounds.size.width.into();
                        let h: f32 = bounds.size.height.into();
                        if w > 64.0 && h > 64.0 {
                            vp_size_cell.set((w, h));
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .child(match active_img {
                Some((_, _, img_arc)) => {
                    if zoomed {
                        div()
                            .w(px(fit_w * self.zoom_level))
                            .h(px(fit_h * self.zoom_level))
                            .flex_shrink_0()
                            .ml(px(self.pan_x))
                            .mt(px(self.pan_y))
                            .child(img(img_arc).size_full().object_fit(ObjectFit::Contain))
                            .when(
                                self.hold_mute_edits || self.hold_show_original_uncropped,
                                |box_el| {
                                    let is_muted = self.hold_mute_edits;
                                    box_el.child(
                                        div()
                                            .absolute()
                                            .top(px(14.0))
                                            .left(px(14.0))
                                            .px_2p5()
                                            .py_1()
                                            .rounded_md()
                                            .bg(rgba(0x111116dd))
                                            .border_1()
                                            .border_color(if is_muted {
                                                rgb(ACCENT_ORANGE)
                                            } else {
                                                rgb(ACCENT_BLUE)
                                            })
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(if is_muted {
                                                rgb(0xfdba74)
                                            } else {
                                                rgb(0x93c5fd)
                                            })
                                            .child(if is_muted {
                                                "EDITS MUTED (D)"
                                            } else {
                                                "BEFORE — ORIGINAL (M)"
                                            }),
                                    )
                                },
                            )
                            .into_any_element()
                    } else {
                        div()
                            .w(px(fit_w))
                            .h(px(fit_h))
                            .relative()
                            .child(
                                canvas(
                                    move |bounds, _, _| {
                                        face_bounds_cell.set(bounds);
                                    },
                                    move |bounds, _, window, _| {
                                        if let Some(ref host) = edr_host_loupe {
                                            if let Some(ref lin) = loupe_hdr_linear {
                                                host.present_linear(
                                                    lin,
                                                    bounds,
                                                    window.scale_factor(),
                                                );
                                            } else {
                                                host.set_hidden(true);
                                            }
                                        }
                                    },
                                )
                                .absolute()
                                .inset_0(),
                            )
                            .child(img(img_arc).size_full().object_fit(ObjectFit::Contain))
                            .when(
                                self.hold_mute_edits || self.hold_show_original_uncropped,
                                |box_el| {
                                    let is_muted = self.hold_mute_edits;
                                    box_el.child(
                                        div()
                                            .absolute()
                                            .top(px(14.0))
                                            .left(px(14.0))
                                            .px_2p5()
                                            .py_1()
                                            .rounded_md()
                                            .bg(rgba(0x111116dd))
                                            .border_1()
                                            .border_color(if is_muted {
                                                rgb(ACCENT_ORANGE)
                                            } else {
                                                rgb(ACCENT_BLUE)
                                            })
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(if is_muted {
                                                rgb(0xfdba74)
                                            } else {
                                                rgb(0x93c5fd)
                                            })
                                            .child(if is_muted {
                                                "EDITS MUTED (D)"
                                            } else {
                                                "BEFORE — ORIGINAL (M)"
                                            }),
                                    )
                                },
                            )
                            .when_some(manual_preview_rect, |box_el, (rx, ry, rw, rh)| {
                                box_el.child(
                                    div()
                                        .absolute()
                                        .left(relative(rx))
                                        .top(relative(ry))
                                        .w(relative(rw))
                                        .h(relative(rh))
                                        .border_2()
                                        .border_color(rgb(ACCENT_BLUE))
                                        .bg(rgba(0x3b82f628))
                                        .rounded_sm(),
                                )
                            })
                            .children((!zoomed).then(|| {
                                self.loupe_number_overlays(&entry.file_name, self.show_face_boxes && self.show_loupe_hud)
                            }).unwrap_or_default())
                            .children(face_overlays.into_iter().map(
                                |(face_id, cid, bbox, name_opt, cluster_sz)| {
                                    let is_renaming = self.active_input
                                        == Some(InputFieldId::RenameFaceCluster(cid));
                                    let naming_other = !is_renaming
                                        && matches!(self.active_input, Some(InputFieldId::RenameFaceCluster(_)));
                                    let display_name = self.loupe_face_label(
                                        cid,
                                        &name_opt.clone().unwrap_or_else(|| format!("Person #{cid}")),
                                    );
                                    let edit_seed = name_opt.unwrap_or_default();
                                    div()
                                        .absolute()
                                        .left(relative(bbox.x))
                                        .top(relative(bbox.y))
                                        .w(relative(bbox.w))
                                        .h(relative(bbox.h))
                                        .border_2()
                                        .border_color(if is_renaming {
                                            rgb(ACCENT_BLUE)
                                        } else {
                                            rgb(ACCENT_ORANGE)
                                        })
                                        .rounded_sm()
                                        .when(naming_other, |d| d.opacity(0.35))
                                        .child(
                                            div()
                                                .absolute()
                                                .bottom(px(-22.0))
                                                .left_0()
                                                .flex()
                                                .items_center()
                                                .gap(px(2.0))
                                                .px_1p5()
                                                .py(px(1.0))
                                                .rounded_sm()
                                                .bg(rgba(0x161618ee))
                                                .border_1()
                                                .border_color(if is_renaming {
                                                    rgb(ACCENT_BLUE)
                                                } else {
                                                    rgb(0x3a3a42)
                                                })
                                                .child(if is_renaming {
                                                    div()
                                                        .text_xs()
                                                        .whitespace_nowrap()
                                                        .text_color(rgb(0xffffff))
                                                        .child(
                                                            self.face_rename_buf
                                                                .display_with_caret(true),
                                                        )
                                                        .into_any_element()
                                                } else {
                                                    div()
                                                        .id(ElementId::Name(SharedString::from(
                                                            format!("loupe-face-lbl-{face_id}"),
                                                        )))
                                                        .text_xs()
                                                        .whitespace_nowrap()
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .cursor_text()
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(move |app, _, _, cx| {
                                                                cx.stop_propagation();
                                                                app.face_rename_buf
                                                                    .set_value(edit_seed.clone());
                                                                app.active_input = Some(
                                                                    InputFieldId::RenameFaceCluster(
                                                                        cid,
                                                                    ),
                                                                );
                                                                cx.notify();
                                                            }),
                                                        )
                                                        .child(display_name)
                                                        .into_any_element()
                                                })
                                                .when(cluster_sz > 1 && !is_renaming, |r| {
                                                    r.child(
                                                        div()
                                                            .id(ElementId::Name(
                                                                SharedString::from(format!(
                                                                    "loupe-face-split-{face_id}"
                                                                )),
                                                            ))
                                                            .px_1()
                                                            .rounded_sm()
                                                            .text_size(px(9.5))
                                                            .text_color(rgb(0x93c5fd))
                                                            .hover(|s| s.bg(rgb(0x283a56)))
                                                            .cursor_pointer()
                                                            .on_mouse_down(
                                                                MouseButton::Left,
                                                                cx.listener(move |app, _, _, cx| {
                                                                    cx.stop_propagation();
                                                                    if let Some(new_cid) = app
                                                                        .face_db
                                                                        .split_detection_to_new_cluster(
                                                                            face_id,
                                                                        )
                                                                    {
                                                                        app.settle_background_face_save();
                                                                        if let Some(d) =
                                                                            &app.current_dir
                                                                        {
                                                                            let _ = app
                                                                                .face_db
                                                                                .save(d);
                                                                        }
                                                                        app.face_rename_buf
                                                                            .set_value("");
                                                                        app.active_input = Some(
                                                                            InputFieldId::RenameFaceCluster(
                                                                                new_cid,
                                                                            ),
                                                                        );
                                                                        app.status_message =
                                                                            "Split face to new person group"
                                                                                .to_string();
                                                                        cx.notify();
                                                                    }
                                                                }),
                                                            )
                                                            .child("Split"),
                                                    )
                                                })
                                                .when(!is_renaming, |r| {
                                                    r.child(
                                                        div()
                                                            .id(ElementId::Name(
                                                                SharedString::from(format!(
                                                                    "loupe-face-del-{face_id}"
                                                                )),
                                                            ))
                                                            .px(px(2.0))
                                                            .text_xs()
                                                            .text_color(rgb(TEXT_MUTED))
                                                            .hover(|s| s.text_color(rgb(0xe5484d)))
                                                            .cursor_pointer()
                                                            .on_mouse_down(
                                                                MouseButton::Left,
                                                                cx.listener(move |app, _, _, cx| {
                                                                    cx.stop_propagation();
                                                                    if app
                                                                        .face_db
                                                                        .delete_detection(face_id)
                                                                    {
                                                                        app.settle_background_face_save();
                                                                        if let Some(d) =
                                                                            &app.current_dir
                                                                        {
                                                                            let _ = app
                                                                                .face_db
                                                                                .save(d);
                                                                        }
                                                                        app.status_message =
                                                                            "Deleted face box"
                                                                                .to_string();
                                                                        cx.notify();
                                                                    }
                                                                }),
                                                            )
                                                            .child("×"),
                                                    )
                                                }),
                                        )
                                },
                            ))
                            .into_any_element()
                    }
                }
                None => div()
                    .text_sm()
                    .text_color(rgb(TEXT_MUTED))
                    .child("Loading preview...")
                    .into_any_element(),
            })
            // Top-left status badges & top-right minimal actions (hidden together with HUD via `H`)
            .when(self.show_loupe_hud, |vp| {
                vp.child(
                    div()
                        .absolute()
                        .top(px(12.0))
                        .left(px(12.0))
                        .flex()
                        .items_center()
                        .gap_2()
                        .when(loupe_edr_active, |row| {
                            row.child(
                                div()
                                    .px_2()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(rgba(0x133248e8))
                                    .border_1()
                                    .border_color(rgb(0x38bdf8))
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(0x7dd3fc))
                                    .child(if loupe_edr_headroom > 1.05 {
                                        format!("HDR · EDR {:.1}×", loupe_edr_headroom)
                                    } else {
                                        "HDR · EDR".to_string()
                                    }),
                            )
                        })
                        .when(self.manual_face_draw_mode, |row| {
                            row.child(
                                div()
                                    .id("loupe-badge-draw")
                                    .px_2()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(rgba(0x1b2d4ae8))
                                    .border_1()
                                    .border_color(rgb(ACCENT_BLUE))
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .text_xs()
                                    .text_color(rgb(0xbfdbfe))
                                    .tooltip(make_tooltip("Drag on image to draw a manual face box"))
                                    .child(icons::icon(icons::FACE_SCAN, 11.5, 0xbfdbfe))
                                    .child("Draw"),
                            )
                        })
                        .when(self.show_before, |row| {
                            row.child(
                                div()
                                    .id("loupe-badge-before")
                                    .px_2()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(rgba(0x141416d8))
                                    .border_1()
                                    .border_color(rgb(ACCENT_ORANGE))
                                    .text_xs()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .tooltip(make_tooltip("Showing original unedited image (\\)"))
                                    .child("Before"),
                            )
                        })
                        .when(zoomed, |row| {
                            row.child(
                                div()
                                    .id("loupe-badge-zoom")
                                    .px_2()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(rgba(0x141416d8))
                                    .border_1()
                                    .border_color(rgb(ACCENT_BLUE))
                                    .text_xs()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .tooltip(make_tooltip("Drag to pan • Double-click or Z to fit"))
                                    .child(format!("{:.0}%", self.zoom_level * 100.0)),
                            )
                        })
                        .when(self.auto_advance, |row| {
                            row.child(
                                div()
                                    .id("loupe-badge-auto")
                                    .px_2()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(rgba(0x1b2e1ee0))
                                    .border_1()
                                    .border_color(rgb(ACCENT_GREEN))
                                    .text_xs()
                                    .text_color(rgb(0x86efac))
                                    .tooltip(make_tooltip(
                                        "Auto-advance after rating or labeling (Shift+A)",
                                    ))
                                    .child("Auto"),
                            )
                        }),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(12.0))
                        .right(px(12.0))
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .id("loupe-btn-faces")
                                .size(px(26.0))
                                .rounded_sm()
                                .bg(rgba(0x18181cd8))
                                .border_1()
                                .border_color(if self.show_face_boxes {
                                    rgb(ACCENT_ORANGE)
                                } else {
                                    rgb(BORDER_SUBTLE)
                                })
                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .tooltip(make_tooltip("Toggle face bounding boxes (F)"))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.show_face_boxes = !app.show_face_boxes;
                                    cx.notify();
                                }))
                                .child(icons::icon(
                                    icons::FACE_SCAN,
                                    13.5,
                                    if self.show_face_boxes {
                                        ACCENT_ORANGE
                                    } else {
                                        TEXT_PRIMARY
                                    },
                                )),
                        )
                        .child(
                            div()
                                .id("loupe-btn-draw-face")
                                .size(px(26.0))
                                .rounded_sm()
                                .bg(if self.manual_face_draw_mode {
                                    rgba(0x1b2d4ae8)
                                } else {
                                    rgba(0x18181cd8)
                                })
                                .border_1()
                                .border_color(if self.manual_face_draw_mode {
                                    rgb(ACCENT_BLUE)
                                } else {
                                    rgb(BORDER_SUBTLE)
                                })
                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .tooltip(make_tooltip("Draw manual face box on image"))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.manual_face_draw_mode = !app.manual_face_draw_mode;
                                    if app.manual_face_draw_mode {
                                        app.show_face_boxes = true;
                                        app.zoom_level = 1.0;
                                        app.pan_x = 0.0;
                                        app.pan_y = 0.0;
                                    }
                                    cx.notify();
                                }))
                                .child(icons::icon(
                                    icons::PERSON_PLUS,
                                    13.5,
                                    if self.manual_face_draw_mode {
                                        0x93c5fd
                                    } else {
                                        TEXT_PRIMARY
                                    },
                                )),
                        )
                        .child(
                            div()
                                .id("loupe-btn-zoom")
                                .size(px(26.0))
                                .rounded_sm()
                                .bg(rgba(0x18181cd8))
                                .border_1()
                                .border_color(if zoomed {
                                    rgb(ACCENT_BLUE)
                                } else {
                                    rgb(BORDER_SUBTLE)
                                })
                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .tooltip(make_tooltip(if zoomed {
                                    "Fit to view (Z)"
                                } else {
                                    "Zoom 100% (Z)"
                                }))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.toggle_zoom(cx);
                                }))
                                .child(icons::icon(
                                    if zoomed { icons::EXPAND } else { icons::SEARCH },
                                    13.0,
                                    if zoomed { 0x93c5fd } else { TEXT_PRIMARY },
                                )),
                        )
                        .child(
                            div()
                                .id("loupe-btn-trash")
                                .size(px(26.0))
                                .rounded_sm()
                                .bg(rgba(0x2a1618d8))
                                .border_1()
                                .border_color(rgb(0x7f1d1d))
                                .hover(|s| s.bg(rgb(0x451c20)))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .tooltip(make_tooltip(commands::with_shortcut(
                                    cx,
                                    "Move to Trash",
                                    crate::keyboard::Command::DeleteSelected,
                                )))
                                .on_click(cx.listener(|app, _, window, cx| {
                                    // Through the action so a kept loupe selection trashes
                                    // only the photo on screen.
                                    app.perform_shortcut_action(
                                        ShortcutAction::TrashSelection,
                                        window,
                                        cx,
                                    );
                                }))
                                .child(icons::icon(icons::TRASH, 13.0, 0xfca5a5)),
                        )
                        .child(
                            div()
                                .id("loupe-btn-exit-fs")
                                .size(px(26.0))
                                .rounded_sm()
                                .bg(rgba(0x18181cd8))
                                .border_1()
                                .border_color(rgb(BORDER_SUBTLE))
                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .tooltip(make_tooltip("Exit Full Screen (Space / Esc)"))
                                .on_click(cx.listener(|app, _, window, cx| {
                                    app.exit_loupe_to_browser(window, cx);
                                }))
                                .child(icons::icon(icons::CLOSE_X, 13.0, TEXT_PRIMARY)),
                        ),
                )
            })
            // Bottom Info HUD overlay (toggled with `I`; omits duplicate rating/headline in Review mode)
            .when(self.show_loupe_hud, |vp| {
                let in_review = self.mode == ViewMode::Caption;
                vp.child(
                    div()
                        .absolute()
                        .bottom(px(14.0))
                        .left(px(16.0))
                        .right(px(16.0))
                        .px_3()
                        .py_1p5()
                        .rounded_md()
                        .bg(rgba(0x141418dc))
                        .border_1()
                        .border_color(rgb(BORDER_SUBTLE))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_4()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .child(format!(
                                                    "{pos_in_visible}/{}  •  {}",
                                                    visible.len(),
                                                    entry.file_name
                                                )),
                                        )
                                        .when(!camera_str.is_empty(), |r| {
                                            r.child(
                                                div()
                                                    .text_xs()
                                                    .text_color(rgb(TEXT_SECONDARY))
                                                    .child(camera_str),
                                            )
                                        })
                                        .when(!exif_summary.is_empty(), |r| {
                                            r.child(
                                                div()
                                                    .text_xs()
                                                    .text_color(rgb(TEXT_MUTED))
                                                    .child(exif_summary),
                                            )
                                        }),
                                )
                                .when(!in_review, |col| {
                                    col.when_some(headline, |c, hl| {
                                        c.child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(0x93c5fd))
                                                .child(hl),
                                        )
                                    })
                                }),
                        )
                        .when(!in_review, |hud| {
                            hud.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2p5()
                                    .when(is_rejected, |r| {
                                        r.child(
                                            div()
                                                .id("hud-rej-badge")
                                                .size(px(18.0))
                                                .rounded_sm()
                                                .bg(rgb(0xe5484d))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .tooltip(make_tooltip("Rejected"))
                                                .child(icons::icon(icons::CLOSE_X, 10.0, 0xffffff)),
                                        )
                                    })
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(2.0))
                                            .children((1u8..=5).map(|star| {
                                                let lit = rating >= star;
                                                div()
                                                    .id(ElementId::Name(SharedString::from(format!(
                                                        "hud-star-{star}"
                                                    ))))
                                                    .size(px(15.0))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .cursor_pointer()
                                                    .tooltip(make_tooltip(commands::with_shortcut(
                                                        cx,
                                                        &format!("Rate {star} stars"),
                                                        crate::keyboard::Command::RATINGS[usize::from(star)],
                                                    )))
                                                    .on_click(cx.listener(
                                                        move |app, _, window, cx| {
                                                            // Through the action so a kept loupe
                                                            // selection rates the photo on screen.
                                                            app.perform_shortcut_action(
                                                                ShortcutAction::SetRating(star),
                                                                window,
                                                                cx,
                                                            );
                                                        },
                                                    ))
                                                    .child(icons::icon(
                                                        if lit { icons::STAR_FILLED } else { icons::STAR_OUTLINE },
                                                        12.0,
                                                        if lit { ACCENT_STAR } else { 0x52525c },
                                                    ))
                                            })),
                                    )
                                    .when(color_label != ColorLabel::None, |r| {
                                        r.child(
                                            div()
                                                .id("hud-col-dot")
                                                .size(px(11.0))
                                                .rounded_full()
                                                .bg(rgb(color_label.rgb_hex()))
                                                .tooltip(make_tooltip(color_label.display_name())),
                                        )
                                    }),
                            )
                        }),
                )
            });

        div()
            .size_full()
            .bg(rgb(0x000000))
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(viewport)
            .into_any_element()
    }

    /// Dedicated high-speed photojournalism Review / Caption Workspace (matching SwiftUI CaptionWorkspaceView):
    /// Top Status Bar + Left Preview (toolbar with Fit/100%/Faces/L→R readout + Loupe + Filmstrip)
    /// + Right Unified Metadata Inspector + Bottom Action Bar.
    pub(super) fn render_caption_center(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let visible = self.visible_indices();
        let primary = self.primary_index.or_else(|| visible.first().copied());
        let Some(idx) = primary else {
            return div()
                .flex_1()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgb(BG_CANVAS))
                .text_sm()
                .text_color(rgb(TEXT_MUTED))
                .child("No photo selected")
                .into_any_element();
        };

        let entry = &self.photos[idx];
        let pos_in_visible = visible.iter().position(|&v| v == idx).unwrap_or(0) + 1;
        let can_prev = pos_in_visible > 1;
        let can_next = pos_in_visible < visible.len();
        let meta = self
            .metadata_map
            .get(&entry.path)
            .cloned()
            .unwrap_or_default();
        let issues = self.missing_required_fields_for_configured(&meta);
        let cur_rating = meta.rating;
        let cur_rejected = meta.rejected;
        let cur_color = meta.color_label;
        let zoomed = self.zoom_level > 1.05;

        // Confirmed named faces ordered left-to-right for the active photo
        let mut confirmed_lr: Vec<(f32, String)> = self
            .face_db
            .detections
            .iter()
            .filter(|d| d.photo_name == entry.file_name)
            .filter_map(|d| {
                let cluster = self.face_db.clusters.iter().find(|c| c.id == d.cluster_id)?;
                if cluster.ignored {
                    return None;
                }
                let name = cluster.name.as_ref()?.trim();
                if name.is_empty() {
                    return None;
                }
                Some((d.bbox.x, name.to_string()))
            })
            .collect();
        confirmed_lr.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut confirmed_names: Vec<String> = Vec::new();
        for (_, name) in confirmed_lr {
            if !confirmed_names
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(&name))
            {
                confirmed_names.push(name);
            }
        }

        let issues_tip = if issues.is_empty() {
            "Required editorial fields complete".to_string()
        } else {
            format!("Missing: {}", issues.join(", "))
        };

        // 1. Top Status Bar (filename, position, rating, color label, Pending, Ready/Warnings)
        let status_bar = div()
            .h(px(40.0))
            .w_full()
            .flex_shrink_0()
            .px_3()
            .bg(rgb(0x1b1b1f))
            .border_b_1()
            .border_color(rgb(0x2d2d33))
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(icons::icon(icons::PEN_LINE, 13.0, TEXT_MUTED))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_PRIMARY))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(entry.file_name.clone()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .child(format!("{pos_in_visible} of {}", visible.len())),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_2p5()
                    // Interactive Star Rating
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(2.0))
                            .children((1u8..=5).map(|star| {
                                let lit = cur_rating >= star;
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "cap-star-{star}"
                                    ))))
                                    .size(px(16.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .tooltip(make_tooltip(format!("Rate {star} stars ({star})")))
                                    .on_click(cx.listener(move |app, _, window, cx| {
                                        app.set_rating_for_selection(star, window, cx);
                                    }))
                                    .child(icons::icon(
                                        if lit {
                                            icons::STAR_FILLED
                                        } else {
                                            icons::STAR_OUTLINE
                                        },
                                        12.0,
                                        if lit { ACCENT_STAR } else { TEXT_MUTED },
                                    ))
                            })),
                    )
                    // Reject + Color label dots
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .id("cap-btn-rej")
                                    .size(px(17.0))
                                    .rounded_sm()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .bg(if cur_rejected {
                                        rgb(0x991b1b)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .border_1()
                                    .border_color(if cur_rejected {
                                        rgb(0xe5484d)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .tooltip(make_tooltip(commands::with_shortcut(
                                        cx,
                                        if cur_rejected { "Clear reject flag" } else { "Reject photo" },
                                        crate::keyboard::Command::ToggleRejectFlag,
                                    )))
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.toggle_reject_for_selection(window, cx);
                                    }))
                                    .child(icons::icon(
                                        icons::CLOSE_X,
                                        9.5,
                                        if cur_rejected { 0xffffff } else { TEXT_MUTED },
                                    )),
                            )
                            .children(ColorLabel::ALL.iter().skip(1).copied().map(|col| {
                                let active = cur_color == col;
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "cap-col-{col:?}"
                                    ))))
                                    .size(px(11.0))
                                    .rounded_full()
                                    .bg(rgb(col.rgb_hex()))
                                    .border_2()
                                    .border_color(if active {
                                        rgb(0xffffff)
                                    } else {
                                        rgb(0x1b1b1f)
                                    })
                                    .cursor_pointer()
                                    .tooltip(make_tooltip(format!("Label: {}", col.display_name())))
                                    .on_click(cx.listener(move |app, _, window, cx| {
                                        app.set_color_for_selection(col, window, cx);
                                    }))
                            })),
                    )
                    // Pending unsaved indicator
                    .when(self.form.dirty, |row| {
                        row.child(
                            div()
                                .px_1p5()
                                .py(px(1.5))
                                .rounded_full()
                                .bg(rgb(0x3a2512))
                                .border_1()
                                .border_color(rgb(ACCENT_ORANGE))
                                .text_size(px(10.0))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(rgb(0xfdba74))
                                .child("Pending"),
                        )
                    })
                    // Readiness badge
                    .child(
                        div()
                            .id("cap-status-badge")
                            .h(px(22.0))
                            .px_2()
                            .rounded_full()
                            .bg(if issues.is_empty() {
                                rgb(0x16291d)
                            } else {
                                rgb(0x312314)
                            })
                            .border_1()
                            .border_color(if issues.is_empty() {
                                rgb(ACCENT_GREEN)
                            } else {
                                rgb(ACCENT_ORANGE)
                            })
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(if issues.is_empty() {
                                rgb(0x86efac)
                            } else {
                                rgb(0xfdba74)
                            })
                            .tooltip(make_tooltip(issues_tip))
                            .child(icons::icon(
                                if issues.is_empty() {
                                    icons::CHECK
                                } else {
                                    icons::ALERT_TRIANGLE
                                },
                                11.0,
                                if issues.is_empty() {
                                    0x86efac
                                } else {
                                    ACCENT_ORANGE
                                },
                            ))
                            .child(if issues.is_empty() {
                                "Ready".to_string()
                            } else {
                                format!("{} Missing", issues.len())
                            }),
                    )
                    .child(
                        div()
                            .id("cap-metadata-settings")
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
                            .text_size(px(10.5))
                            .text_color(rgb(TEXT_SECONDARY))
                            .cursor_pointer()
                            .tooltip(make_tooltip("Open Metadata Fields Settings…"))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.open_settings_metadata_fields(cx);
                            }))
                            .child(icons::icon(icons::SETTINGS, 10.5, TEXT_MUTED))
                            .child("Fields…"),
                    ),
            );

        // 2. Preview Top Strip (Fit / 100% | Faces toggle | Confirmed L→R People Readout)
        let preview_toolbar = div()
            .h(px(34.0))
            .w_full()
            .flex_shrink_0()
            .px_2p5()
            .bg(rgb(0x16161a))
            .border_b_1()
            .border_color(rgb(0x282830))
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    // Fit / 100% segmented control
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .p(px(2.0))
                            .rounded_sm()
                            .bg(rgb(0x222227))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .child(
                                div()
                                    .id("cap-zoom-fit")
                                    .px_2()
                                    .py(px(1.5))
                                    .rounded_sm()
                                    .bg(if !zoomed {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(0x222227)
                                    })
                                    .text_xs()
                                    .text_color(if !zoomed {
                                        rgb(0xffffff)
                                    } else {
                                        rgb(TEXT_SECONDARY)
                                    })
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.reset_zoom_pan();
                                        cx.notify();
                                    }))
                                    .child("Fit"),
                            )
                            .child(
                                div()
                                    .id("cap-zoom-100")
                                    .px_2()
                                    .py(px(1.5))
                                    .rounded_sm()
                                    .bg(if zoomed {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(0x222227)
                                    })
                                    .text_xs()
                                    .text_color(if zoomed {
                                        rgb(0xffffff)
                                    } else {
                                        rgb(TEXT_SECONDARY)
                                    })
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.zoom_level = 2.0;
                                        app.pan_x = 0.0;
                                        app.pan_y = 0.0;
                                        cx.notify();
                                    }))
                                    .child("100%"),
                            ),
                    )
                    // Faces overlay toggle
                    .child(
                        div()
                            .id("cap-toggle-faces")
                            .h(px(24.0))
                            .px_2()
                            .rounded_sm()
                            .bg(if self.show_face_boxes {
                                rgb(0x253858)
                            } else {
                                rgb(BG_CARD)
                            })
                            .border_1()
                            .border_color(if self.show_face_boxes {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(BORDER_SUBTLE)
                            })
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_xs()
                            .text_color(rgb(TEXT_PRIMARY))
                            .cursor_pointer()
                            .tooltip(make_tooltip("Show confirmed face overlays (F)"))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.show_face_boxes = !app.show_face_boxes;
                                cx.notify();
                            }))
                            .child(icons::icon(
                                icons::FACE_SCAN,
                                12.0,
                                if self.show_face_boxes {
                                    0x93c5fd
                                } else {
                                    TEXT_SECONDARY
                                },
                            ))
                            .child("Faces"),
                    ),
            )
            // Confirmed L→R People Readout
            .when(!confirmed_names.is_empty(), |row| {
                let joined = confirmed_names.join(" · ");
                row.child(
                    div()
                        .id("cap-confirmed-lr")
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_xs()
                        .text_color(rgb(TEXT_SECONDARY))
                        .tooltip(make_tooltip(format!(
                            "Confirmed people left to right: {joined}"
                        )))
                        .child(joined),
                )
            });

        // 3. Bottom Action Bar (matching SwiftUI CaptionWorkspaceView actionBar)
        let action_bar = div()
            .h(px(44.0))
            .w_full()
            .flex_shrink_0()
            .px_3()
            .bg(rgb(0x1b1b1f))
            .border_t_1()
            .border_color(rgb(0x2d2d33))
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
                            .id("cap-btn-prev")
                            .h(px(28.0))
                            .px_2p5()
                            .rounded_sm()
                            .bg(rgb(BG_CARD))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .when(can_prev, |d| {
                                d.hover(|s| s.bg(rgb(BG_CARD_HOVER))).cursor_pointer()
                            })
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_xs()
                            .text_color(if can_prev {
                                rgb(TEXT_PRIMARY)
                            } else {
                                rgb(TEXT_MUTED)
                            })
                            .when(can_prev, |d| {
                                d.on_click(cx.listener(|app, _, window, cx| {
                                    app.maybe_auto_save_dirty_form(cx);
                                    app.select_relative(-1, false, window, cx);
                                }))
                            })
                            .child(icons::icon(
                                icons::CHEVRON_LEFT,
                                11.0,
                                if can_prev { TEXT_PRIMARY } else { TEXT_MUTED },
                            ))
                            .child("Previous"),
                    )
                    .child(
                        div()
                            .id("cap-save-next")
                            .h(px(28.0))
                            .px_3()
                            .rounded_sm()
                            .bg(rgb(ACCENT_BLUE))
                            .hover(|s| s.bg(rgb(0x2563eb)))
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(0xffffff))
                            .cursor_pointer()
                            .tooltip(make_tooltip(commands::with_caption_shortcut(
                                cx,
                                "Save metadata and advance to next photo",
                                crate::keyboard::caption_advance::AdvanceCommand::SaveAndNext,
                            )))
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.save_and_next(false, window, cx);
                            }))
                            .child(if can_next {
                                if self.form.dirty {
                                    "Save & Next *"
                                } else {
                                    "Save & Next"
                                }
                            } else {
                                "Save"
                            })
                            .when(can_next, |d| {
                                d.child(icons::icon(icons::CHEVRON_RIGHT, 11.0, 0xffffff))
                            }),
                    )
                    .child(
                        div()
                            .id("cap-write-next")
                            .h(px(28.0))
                            .px_2p5()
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
                            .tooltip(make_tooltip(commands::with_caption_shortcut(
                                cx,
                                if can_next {
                                    "Write the photo's metadata to disk, then advance"
                                } else {
                                    "Write the last photo"
                                },
                                crate::keyboard::caption_advance::AdvanceCommand::WriteAndNext,
                            )))
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.write_and_next(window, cx);
                            }))
                            .child(icons::icon(icons::ARROW_DOWN, 12.0, TEXT_PRIMARY))
                            .child(if can_next { "Write & Next" } else { "Write" }),
                    )
                    .child(
                        div()
                            .id("cap-expand-next")
                            .h(px(28.0))
                            .px_2p5()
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
                            .tooltip(make_tooltip("Expand {variables}, save & advance"))
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.save_and_next(true, window, cx);
                            }))
                            .child(icons::icon(icons::VARIABLES, 12.0, TEXT_PRIMARY))
                            .child("Expand & Next"),
                    )
                    .child(div().w(px(1.0)).h(px(18.0)).bg(rgb(0x32323c)))
                    .child(
                        div()
                            .id("cap-btn-tpl-palette")
                            .h(px(28.0))
                            .px_2p5()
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
                            .tooltip(make_tooltip("Open Quick-Apply Metadata Template palette (⌘T)"))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.open_quick_template_modal(cx);
                            }))
                            .child(icons::icon(icons::TEMPLATES, 12.0, TEXT_SECONDARY))
                            .child("Apply Template…"),
                    )
                    .child(
                        div()
                            .id("cap-copy-prev")
                            .h(px(28.0))
                            .px_2p5()
                            .rounded_sm()
                            .bg(rgb(BG_CARD))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .when(can_prev, |d| {
                                d.hover(|s| s.bg(rgb(BG_CARD_HOVER))).cursor_pointer()
                            })
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_xs()
                            .text_color(if can_prev {
                                rgb(TEXT_PRIMARY)
                            } else {
                                rgb(TEXT_MUTED)
                            })
                            .tooltip(make_tooltip(if self.review_copy_prev_fill_only {
                                "Copy only empty fields from previous photo (⇧⌘P)"
                            } else {
                                "Replace all metadata from previous photo (⇧⌘P)"
                            }))
                            .when(can_prev, |d| {
                                d.on_click(cx.listener(|app, _, _, cx| {
                                    app.copy_previous_photo_metadata(cx);
                                }))
                            })
                            .child(icons::icon(
                                icons::COPY,
                                12.0,
                                if can_prev { TEXT_SECONDARY } else { TEXT_MUTED },
                            ))
                            .child("Copy Prev"),
                    )
                    .child(
                        div()
                            .id("cap-copy-prev-mode")
                            .h(px(28.0))
                            .px_1p5()
                            .rounded_sm()
                            .bg(if self.review_copy_prev_fill_only {
                                rgb(0x1f3254)
                            } else {
                                rgb(BG_CARD)
                            })
                            .border_1()
                            .border_color(if self.review_copy_prev_fill_only {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(BORDER_SUBTLE)
                            })
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .flex()
                            .items_center()
                            .text_size(px(10.0))
                            .text_color(if self.review_copy_prev_fill_only {
                                rgb(0x93c5fd)
                            } else {
                                rgb(TEXT_SECONDARY)
                            })
                            .cursor_pointer()
                            .tooltip(make_tooltip(
                                "Toggle Copy Previous behavior: Fill Empty Only vs Replace All",
                            ))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.review_copy_prev_fill_only = !app.review_copy_prev_fill_only;
                                cx.notify();
                            }))
                            .child(if self.review_copy_prev_fill_only {
                                "Fill Empty"
                            } else {
                                "Replace"
                            }),
                    )
                    // SwiftUI's Copy Previous menu item "Copy People Only (⌃⇧P)", disabled when
                    // the previous photo has no people.
                    .child({
                        let can_copy_people = self
                            .previous_photo_people()
                            .is_some_and(|people| !people.is_empty());
                        div()
                            .id("cap-copy-prev-people")
                            .h(px(28.0))
                            .px_2()
                            .rounded_sm()
                            .bg(rgb(BG_CARD))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_xs()
                            .text_color(if can_copy_people {
                                rgb(TEXT_PRIMARY)
                            } else {
                                rgb(TEXT_MUTED)
                            })
                            .tooltip(make_tooltip(format!(
                                "Copy People Only ({})",
                                previous_people::SHORTCUT_LABEL
                            )))
                            .when(can_copy_people, |d| {
                                d.hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.copy_previous_people_only(cx);
                                    }))
                            })
                            .child(icons::icon(
                                icons::PERSON_PLUS,
                                12.0,
                                if can_copy_people { TEXT_SECONDARY } else { TEXT_MUTED },
                            ))
                            .child("People Only")
                    })
                    .child(
                        div()
                            .id("cap-fix-next")
                            .h(px(28.0))
                            .px_2p5()
                            .rounded_sm()
                            .bg(rgb(BG_CARD))
                            .border_1()
                            .border_color(if issues.is_empty() {
                                rgb(BORDER_SUBTLE)
                            } else {
                                rgb(ACCENT_ORANGE)
                            })
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_xs()
                            .text_color(if issues.is_empty() {
                                rgb(TEXT_PRIMARY)
                            } else {
                                rgb(0xfdba74)
                            })
                            .cursor_pointer()
                            .tooltip(make_tooltip(
                                "Focus first missing field on current photo, or jump to next incomplete photo (Alt+N)",
                            ))
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.jump_to_next_metadata_issue(window, cx);
                            }))
                            .child("Fix Next"),
                    ),
            )
            .child(
                div()
                    .id("cap-btn-close")
                    .h(px(28.0))
                    .px_2p5()
                    .rounded_sm()
                    .bg(rgb(BG_CARD))
                    .border_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                    .flex()
                    .items_center()
                    .text_xs()
                    .text_color(rgb(TEXT_SECONDARY))
                    .cursor_pointer()
                    .tooltip(make_tooltip("Return to Organize workspace (Esc)"))
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.return_to_organize_workspace(cx);
                    }))
                    .child("Close"),
            );

        div()
            .flex_1()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(status_bar)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .flex_row()
                    .overflow_hidden()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .flex_col()
                            .overflow_hidden()
                            .child(preview_toolbar)
                            .child(self.render_loupe_center(cx)),
                    )
                    .child({
                        let live_meta = self.form.to_snapshot_metadata();
                        let nav_fields: [(&'static str, InputFieldId, bool); 8] = [
                            ("Headline", InputFieldId::Headline, !live_meta.headline.trim().is_empty()),
                            ("Caption", InputFieldId::Description, !live_meta.description.trim().is_empty()),
                            ("Creator", InputFieldId::Creator, live_meta.creators.iter().any(|c| !c.trim().is_empty())),
                            ("Copyright", InputFieldId::Copyright, !live_meta.copyright.trim().is_empty()),
                            ("Keywords", InputFieldId::AddKeyword, !live_meta.keywords.is_empty()),
                            ("People", InputFieldId::AddPerson, !live_meta.person_shown.is_empty()),
                            ("City", InputFieldId::LocCreatedCity, !live_meta.location_created.city.trim().is_empty()),
                            ("Country", InputFieldId::LocCreatedCountry, !live_meta.location_created.country.trim().is_empty()),
                        ];
                        div()
                            .w(px(420.0))
                            .h_full()
                            .flex_shrink_0()
                            .flex()
                            .flex_col()
                            .overflow_hidden()
                            .child(
                                div()
                                    .w_full()
                                    .px_2p5()
                                    .py_1p5()
                                    .bg(rgb(0x18181c))
                                    .border_l_1()
                                    .border_b_1()
                                    .border_color(rgb(BORDER_SUBTLE))
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(4.0))
                                    .children(nav_fields.into_iter().map(|(lbl, fid, filled)| {
                                        let active = self.active_input == Some(fid);
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "rev-nav-{fid:?}"
                                            ))))
                                            .px_1p5()
                                            .py(px(1.5))
                                            .rounded_sm()
                                            .bg(if active {
                                                rgb(0x253858)
                                            } else {
                                                rgb(BG_CARD)
                                            })
                                            .border_1()
                                            .border_color(if active {
                                                rgb(ACCENT_BLUE)
                                            } else if filled {
                                                rgb(0x284534)
                                            } else {
                                                rgb(0x4a341e)
                                            })
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .flex()
                                            .items_center()
                                            .gap(px(4.0))
                                            .text_size(px(10.0))
                                            .text_color(if active {
                                                rgb(0xffffff)
                                            } else if filled {
                                                rgb(TEXT_SECONDARY)
                                            } else {
                                                rgb(0xfdba74)
                                            })
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                app.active_input = Some(fid);
                                                if fid.supports_variables() {
                                                    app.variable_target_field = fid;
                                                }
                                                cx.notify();
                                            }))
                                            .child(
                                                div()
                                                    .size(px(5.5))
                                                    .rounded_full()
                                                    .bg(if filled {
                                                        rgb(ACCENT_GREEN)
                                                    } else {
                                                        rgb(ACCENT_ORANGE)
                                                    }),
                                            )
                                            .child(lbl)
                                    })),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_h_0()
                                    .overflow_hidden()
                                    .child(self.render_metadata_inspector_inner(true, cx)),
                            )
                    }),
            )
            .child(action_bar)
            .into_any_element()
    }

    pub(super) fn render_compare_center(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let visible = self.visible_indices();
        let sel_idx = self.compare_select_index.or_else(|| visible.first().copied());
        let cand_idx = self
            .compare_candidate_index
            .or_else(|| visible.get(1).copied())
            .or(sel_idx);

        let render_pane = |pane_id: &'static str,
                           badge: &'static str,
                           badge_color: u32,
                           idx_opt: Option<usize>,
                           is_candidate_pane: bool,
                           cx: &mut Context<Self>| {
            let Some(idx) = idx_opt.filter(|&i| i < self.photos.len()) else {
                return div()
                    .flex_1()
                    .h_full()
                    .bg(rgb(0x0f0f11))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .text_color(rgb(TEXT_MUTED))
                    .child("No photo")
                    .into_any_element();
            };
            let entry = &self.photos[idx];
            let meta = self.metadata_map.get(&entry.path);
            let tech = self.technical_map.get(&entry.path);
            let rating = meta.map(|m| m.rating).unwrap_or(0);
            let color = meta.map(|m| m.color_label).unwrap_or(ColorLabel::None);
            let img_arc = self
                .preview_cache
                .get(&entry.path)
                .map(|(_, _, a)| a.clone())
                .or_else(|| self.thumbnails.get(&entry.path).map(|t| t.image.clone()));
            let exif = tech.map(|t| t.exif_line()).unwrap_or_default();
            let zoomed = self.zoom_level > 1.05;
            let (pane_pan_x, pane_pan_y) = if is_candidate_pane && !self.compare_sync_pan {
                (self.compare_cand_pan_x, self.compare_cand_pan_y)
            } else if is_candidate_pane {
                (
                    self.pan_x + self.compare_align_offset.0,
                    self.pan_y + self.compare_align_offset.1,
                )
            } else {
                (self.pan_x, self.pan_y)
            };

            div()
                .id(pane_id)
                .flex_1()
                .h_full()
                .w_full()
                .bg(rgb(0x0f0f11))
                .border_1()
                .border_color(if self.primary_index == Some(idx) {
                    rgb(ACCENT_BLUE)
                } else {
                    rgb(BORDER_SUBTLE)
                })
                .relative()
                .overflow_hidden()
                .flex()
                .items_center()
                .justify_center()
                .p_3()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                        app.active_input = None;
                        if ev.click_count >= 2 {
                            app.toggle_zoom(cx);
                        } else {
                            app.primary_index = Some(idx);
                            app.selected_indices.clear();
                            app.selected_indices.insert(idx);
                            app.sync_form_from_selection();
                            app.refresh_scope_from_selection(window);
                            if app.zoom_level > 1.05 {
                                let mx: f32 = ev.position.x.into();
                                let my: f32 = ev.position.y.into();
                                let use_cand = is_candidate_pane && !app.compare_sync_pan;
                                app.pan_drag_is_candidate = use_cand;
                                let (px0, py0) = if use_cand {
                                    (app.compare_cand_pan_x, app.compare_cand_pan_y)
                                } else {
                                    (app.pan_x, app.pan_y)
                                };
                                app.pan_drag_start = Some((mx, my, px0, py0));
                            }
                            cx.notify();
                        }
                    }),
                )
                .on_scroll(cx.listener(|app, ev: &ScrollEvent, _, cx| {
                    app.handle_viewport_scroll(ev, cx);
                }))
                .child(match img_arc {
                    Some(arc) => {
                        if zoomed {
                            div()
                                .w(relative(self.zoom_level))
                                .h(relative(self.zoom_level))
                                .flex_shrink_0()
                                .ml(px(pane_pan_x))
                                .mt(px(pane_pan_y))
                                .child(img(arc).size_full().object_fit(ObjectFit::Contain))
                                .into_any_element()
                        } else {
                            img(arc)
                                .size_full()
                                .object_fit(ObjectFit::Contain)
                                .into_any_element()
                        }
                    }
                    None => div()
                        .text_xs()
                        .text_color(rgb(TEXT_MUTED))
                        .child("Loading...")
                        .into_any_element(),
                })
                .child(
                    div()
                        .absolute()
                        .top(px(10.0))
                        .left(px(10.0))
                        .px_2()
                        .py(px(2.0))
                        .rounded_sm()
                        .bg(rgba(0x141418e0))
                        .border_1()
                        .border_color(rgb(badge_color))
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(TEXT_PRIMARY))
                        .child(badge),
                )
                .when(self.show_loupe_hud, |p| {
                    p.child(
                        div()
                            .absolute()
                            .bottom(px(10.0))
                            .left(px(10.0))
                            .right(px(10.0))
                            .px_2p5()
                            .py_1p5()
                            .rounded_sm()
                            .bg(rgba(0x141418dc))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .whitespace_nowrap()
                                            .child(entry.file_name.clone()),
                                    )
                                    .when(!exif.is_empty(), |c| {
                                        c.child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(TEXT_MUTED))
                                                .whitespace_nowrap()
                                                .child(exif),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .when(rating > 0, |r| {
                                        r.child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(ACCENT_STAR))
                                                .child(format!("{rating}★")),
                                        )
                                    })
                                    .when(color != ColorLabel::None, |r| {
                                        r.child(
                                            div()
                                                .size(px(10.0))
                                                .rounded_full()
                                                .bg(rgb(color.rgb_hex())),
                                        )
                                    }),
                            ),
                    )
                })
                .into_any_element()
        };

        let active_versions_count = self
            .primary_index
            .or(sel_idx)
            .and_then(|i| self.photos.get(i))
            .and_then(|e| self.edits.get(&e.path))
            .map(|ed| ed.versions.len())
            .unwrap_or(0);

        let sub_pill = |id: &'static str,
                        label: String,
                        target: CompareSubMode,
                        cx: &mut Context<Self>| {
            let active = self.compare_sub_mode == target;
            div()
                .id(id)
                .px_2()
                .py(px(2.0))
                .rounded_sm()
                .bg(if active { rgb(0x253858) } else { rgb(BG_CARD) })
                .border_1()
                .border_color(if active {
                    rgb(ACCENT_BLUE)
                } else {
                    rgb(BORDER_SUBTLE)
                })
                .text_color(if active {
                    rgb(0x93c5fd)
                } else {
                    rgb(TEXT_SECONDARY)
                })
                .cursor_pointer()
                .on_click(cx.listener(move |app, _, window, cx| {
                    app.set_compare_sub_mode(target, window, cx);
                }))
                .child(label)
        };

        let header = div()
            .h(px(34.0))
            .w_full()
            .px_3()
            .bg(rgb(BG_SURFACE))
            .border_b_1()
            .border_color(rgb(BORDER_SUBTLE))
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
                    .child(sub_pill(
                        "cmp-mode-2up",
                        "2-Up".to_string(),
                        CompareSubMode::SelectCandidate,
                        cx,
                    ))
                    .child(sub_pill(
                        "cmp-mode-burst",
                        format!("Burst ({})", self.compare_burst_indices.len()),
                        CompareSubMode::MultiFrame,
                        cx,
                    ))
                    .child(sub_pill(
                        "cmp-mode-versions",
                        if active_versions_count > 0 {
                            format!("Versions ({})", active_versions_count + 2)
                        } else {
                            "Versions".to_string()
                        },
                        CompareSubMode::Versions,
                        cx,
                    ))
                    .child(
                        div()
                            .ml_2()
                            .text_color(rgb(TEXT_MUTED))
                            .child(match self.compare_sub_mode {
                                CompareSubMode::SelectCandidate => {
                                    "←/→ Candidate • Z synced zoom"
                                }
                                CompareSubMode::MultiFrame => {
                                    "Click frame • X eliminates weakest • Z synced zoom"
                                }
                                CompareSubMode::Versions => {
                                    "Compare Original, Current & saved Develop Versions • Z synced zoom"
                                }
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .when(self.compare_sub_mode == CompareSubMode::SelectCandidate, |r| {
                        r.children(CompareLayout::ALL.into_iter().map(|lay| {
                            let active = self.compare_layout == lay;
                            div()
                                .id(ElementId::Name(SharedString::from(format!(
                                    "cmp-lay-{lay:?}"
                                ))))
                                .px_1p5()
                                .py(px(2.0))
                                .rounded_sm()
                                .bg(if active { rgb(0x253858) } else { rgb(BG_CARD) })
                                .border_1()
                                .border_color(if active {
                                    rgb(ACCENT_BLUE)
                                } else {
                                    rgb(BORDER_SUBTLE)
                                })
                                .text_color(if active {
                                    rgb(0x93c5fd)
                                } else {
                                    rgb(TEXT_SECONDARY)
                                })
                                .cursor_pointer()
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    app.compare_layout = lay;
                                    cx.notify();
                                }))
                                .child(lay.label())
                        }))
                        .when(self.compare_layout != CompareLayout::Wipe, |r2| {
                            r2.child(
                                div()
                                    .id("btn-compare-sync-pan")
                                    .px_1p5()
                                    .py(px(2.0))
                                    .rounded_sm()
                                    .bg(if self.compare_sync_pan {
                                        rgb(0x1f3b2c)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .border_1()
                                    .border_color(if self.compare_sync_pan {
                                        rgb(ACCENT_GREEN)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.compare_sync_pan = !app.compare_sync_pan;
                                        if app.compare_sync_pan {
                                            app.compare_cand_pan_x =
                                                app.pan_x + app.compare_align_offset.0;
                                            app.compare_cand_pan_y =
                                                app.pan_y + app.compare_align_offset.1;
                                        }
                                        cx.notify();
                                    }))
                                    .child(if self.compare_sync_pan {
                                        "Pan: Sync"
                                    } else {
                                        "Pan: Free"
                                    }),
                            )
                            .child({
                                let has_align = self.compare_align_offset.0.abs() > 0.5
                                    || self.compare_align_offset.1.abs() > 0.5;
                                div()
                                    .id("btn-compare-align-b")
                                    .px_1p5()
                                    .py(px(2.0))
                                    .rounded_sm()
                                    .bg(if has_align {
                                        rgb(0x253858)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .border_1()
                                    .border_color(if has_align {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                    .text_color(if has_align {
                                        rgb(0x93c5fd)
                                    } else {
                                        rgb(TEXT_PRIMARY)
                                    })
                                    .cursor_pointer()
                                    .tooltip(make_tooltip(if has_align {
                                        "Reset B→A alignment offset"
                                    } else {
                                        "Lock current Candidate (B) offset relative to Select (A) and sync pan"
                                    }))
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        if has_align {
                                            app.compare_align_offset = (0.0, 0.0);
                                            app.compare_cand_pan_x = app.pan_x;
                                            app.compare_cand_pan_y = app.pan_y;
                                            app.status_message =
                                                "Reset Compare B→A alignment".to_string();
                                        } else {
                                            let dx = app.compare_cand_pan_x - app.pan_x;
                                            let dy = app.compare_cand_pan_y - app.pan_y;
                                            app.compare_align_offset = (dx, dy);
                                            app.compare_sync_pan = true;
                                            app.status_message = format!(
                                                "Aligned B→A (offset {dx:+.0}, {dy:+.0} px) — synced pan active"
                                            );
                                        }
                                        cx.notify();
                                    }))
                                    .child(if has_align {
                                        "Reset Align"
                                    } else {
                                        "Align B→A"
                                    })
                            })
                        })
                        .when(
                            {
                                let a_hdr = sel_idx
                                    .and_then(|i| self.photos.get(i))
                                    .and_then(|e| self.edits.get(&e.path))
                                    .map(|ed| ed.hdr_enabled)
                                    .unwrap_or(false);
                                let b_hdr = cand_idx
                                    .and_then(|i| self.photos.get(i))
                                    .and_then(|e| self.edits.get(&e.path))
                                    .map(|ed| ed.hdr_enabled)
                                    .unwrap_or(false);
                                a_hdr != b_hdr
                            },
                            |r2| {
                                r2.child(
                                    div()
                                        .id("cmp-hdr-mismatch")
                                        .px_1p5()
                                        .py(px(2.0))
                                        .rounded_sm()
                                        .bg(rgb(0x3a2512))
                                        .border_1()
                                        .border_color(rgb(ACCENT_ORANGE))
                                        .text_color(rgb(0xfdba74))
                                        .tooltip(make_tooltip(
                                            "One photo has HDR editing enabled while the other is SDR",
                                        ))
                                        .child("HDR/SDR"),
                                )
                            },
                        )
                        .child(
                            div()
                                .id("btn-compare-swap")
                                .px_2()
                                .py(px(2.0))
                                .rounded_sm()
                                .bg(rgb(BG_CARD))
                                .border_1()
                                .border_color(rgb(BORDER_SUBTLE))
                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                .text_color(rgb(TEXT_PRIMARY))
                                .cursor_pointer()
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.swap_compare_candidate(cx);
                                }))
                                .child("Swap (Tab)"),
                        )
                    })
                    .when(self.compare_sub_mode == CompareSubMode::MultiFrame, |r| {
                        r.when(self.compare_burst_indices.len() < 12, |r2| {
                            r2.child(
                                div()
                                    .id("btn-burst-add")
                                    .px_2()
                                    .py(px(2.0))
                                    .rounded_sm()
                                    .bg(rgb(BG_CARD))
                                    .border_1()
                                    .border_color(rgb(BORDER_SUBTLE))
                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.add_next_burst_frame(window, cx);
                                    }))
                                    .child("+ Add Frame"),
                            )
                        })
                        .when(!self.compare_eliminated_stack.is_empty(), |r2| {
                            r2.child(
                                div()
                                    .id("btn-burst-undo")
                                    .px_2()
                                    .py(px(2.0))
                                    .rounded_sm()
                                    .bg(rgb(BG_CARD))
                                    .border_1()
                                    .border_color(rgb(BORDER_SUBTLE))
                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                    .text_color(rgb(0x93c5fd))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.undo_eliminate_burst_frame(window, cx);
                                    }))
                                    .child(format!(
                                        "Undo Eliminate ({})",
                                        self.compare_eliminated_stack.len()
                                    )),
                            )
                        })
                    })
                    .child(
                        div()
                            .id("btn-compare-trash")
                            .px_2()
                            .py(px(2.0))
                            .rounded_sm()
                            .bg(rgb(0x3a1c20))
                            .border_1()
                            .border_color(rgb(0x7f1d1d))
                            .hover(|s| s.bg(rgb(0x522128)))
                            .text_color(rgb(0xfca5a5))
                            .cursor_pointer()
                            .tooltip(make_tooltip(commands::with_shortcut(
                                cx,
                                "Move selected photos to Trash",
                                crate::keyboard::Command::DeleteSelected,
                            )))
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.trash_selection(window, cx);
                            }))
                            .child("Trash"),
                    )
                    .child(
                        div()
                            .id("btn-compare-close")
                            .px_2()
                            .py(px(2.0))
                            .rounded_sm()
                            .bg(rgb(BG_CARD))
                            .text_color(rgb(TEXT_SECONDARY))
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.mode = ViewMode::Browser;
                                app.reset_zoom_pan();
                                cx.notify();
                            }))
                            .child("Done (Esc)"),
                    ),
            );

        let body: gpui::AnyElement = match self.compare_sub_mode {
            CompareSubMode::SelectCandidate => match self.compare_layout {
                CompareLayout::SideBySide => div()
                    .flex_1()
                    .w_full()
                    .flex()
                    .gap_1()
                    .p_1()
                    .bg(rgb(BG_CANVAS))
                    .overflow_hidden()
                    .child(render_pane(
                        "cmp-select",
                        "SELECT (Pinned)",
                        ACCENT_GREEN,
                        sel_idx,
                        false,
                        cx,
                    ))
                    .child(render_pane(
                        "cmp-cand",
                        "CANDIDATE (←/→)",
                        ACCENT_BLUE,
                        cand_idx,
                        true,
                        cx,
                    ))
                    .into_any_element(),
                CompareLayout::Stacked => div()
                    .flex_1()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_1()
                    .bg(rgb(BG_CANVAS))
                    .overflow_hidden()
                    .child(render_pane(
                        "cmp-select-top",
                        "SELECT (Pinned)",
                        ACCENT_GREEN,
                        sel_idx,
                        false,
                        cx,
                    ))
                    .child(render_pane(
                        "cmp-cand-bot",
                        "CANDIDATE (←/→)",
                        ACCENT_BLUE,
                        cand_idx,
                        true,
                        cx,
                    ))
                    .into_any_element(),
                CompareLayout::Wipe => {
                    let sel_arc = sel_idx.and_then(|i| self.photos.get(i)).and_then(|e| {
                        self.preview_cache
                            .get(&e.path)
                            .map(|(_, _, a)| a.clone())
                            .or_else(|| self.thumbnails.get(&e.path).map(|t| t.image.clone()))
                    });
                    let cand_arc = cand_idx.and_then(|i| self.photos.get(i)).and_then(|e| {
                        self.preview_cache
                            .get(&e.path)
                            .map(|(_, _, a)| a.clone())
                            .or_else(|| self.thumbnails.get(&e.path).map(|t| t.image.clone()))
                    });
                    let sel_name = sel_idx
                        .and_then(|i| self.photos.get(i))
                        .map(|e| e.file_name.clone())
                        .unwrap_or_else(|| "Select".to_string());
                    let cand_name = cand_idx
                        .and_then(|i| self.photos.get(i))
                        .map(|e| e.file_name.clone())
                        .unwrap_or_else(|| "Candidate".to_string());
                    let wipe_bounds_rc = Rc::clone(&self.compare_wipe_bounds);
                    let cur_b = self.compare_wipe_bounds.get();
                    let cur_w: f32 = cur_b.size.width.into();
                    let cur_w = cur_w.max(320.0);
                    let wipe_frac = self.compare_wipe_x.clamp(0.05, 0.95);
                    let zoomed = self.zoom_level > 1.05;

                    let render_wipe_img = |arc_opt: Option<Arc<RenderImage>>| -> gpui::AnyElement {
                        match arc_opt {
                            Some(arc) if zoomed => div()
                                .size_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    div()
                                        .w(relative(self.zoom_level))
                                        .h(relative(self.zoom_level))
                                        .flex_shrink_0()
                                        .ml(px(self.pan_x))
                                        .mt(px(self.pan_y))
                                        .child(img(arc).size_full().object_fit(ObjectFit::Contain)),
                                )
                                .into_any_element(),
                            Some(arc) => img(arc)
                                .size_full()
                                .object_fit(ObjectFit::Contain)
                                .into_any_element(),
                            None => div()
                                .size_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
                                .child("Loading...")
                                .into_any_element(),
                        }
                    };

                    div()
                        .id("cmp-wipe-vp")
                        .flex_1()
                        .w_full()
                        .h_full()
                        .relative()
                        .overflow_hidden()
                        .bg(rgb(0x0f0f11))
                        .on_scroll(cx.listener(|app, ev: &ScrollEvent, _, cx| {
                            app.handle_viewport_scroll(ev, cx);
                        }))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|app, ev: &MouseDownEvent, _, cx| {
                                if ev.click_count >= 2 {
                                    app.toggle_zoom(cx);
                                } else {
                                    let b = app.compare_wipe_bounds.get();
                                    let bw: f32 = b.size.width.into();
                                    let ox: f32 = b.origin.x.into();
                                    let mx: f32 = ev.position.x.into();
                                    if bw > 20.0 {
                                        let frac = ((mx - ox) / bw).clamp(0.05, 0.95);
                                        if (frac - app.compare_wipe_x).abs() < 0.04
                                            || app.zoom_level <= 1.05
                                        {
                                            app.compare_wipe_x = frac;
                                            app.compare_wipe_dragging = true;
                                        } else {
                                            let my: f32 = ev.position.y.into();
                                            app.pan_drag_is_candidate = false;
                                            app.pan_drag_start = Some((mx, my, app.pan_x, app.pan_y));
                                        }
                                        cx.notify();
                                    }
                                }
                            }),
                        )
                        // Track wipe viewport bounds cleanly
                        .child(
                            canvas(
                                move |bounds, _, _| {
                                    wipe_bounds_rc.set(bounds);
                                },
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        )
                        // Base layer: Candidate (right side)
                        .child(
                            div()
                                .absolute()
                                .inset_0()
                                .p_3()
                                .child(render_wipe_img(cand_arc)),
                        )
                        // Clipped left overlay: Select (left side)
                        .child(
                            div()
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .left_0()
                                .w(relative(wipe_frac))
                                .overflow_hidden()
                                .child(
                                    div()
                                        .w(px(cur_w))
                                        .h_full()
                                        .p_3()
                                        .child(render_wipe_img(sel_arc)),
                                ),
                        )
                        // Draggable vertical wipe divider
                        .child(
                            div()
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .left(relative(wipe_frac))
                                .ml(px(-1.0))
                                .w(px(2.0))
                                .bg(rgba(0xffffffd8))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    div()
                                        .px_1p5()
                                        .py(px(3.0))
                                        .rounded_full()
                                        .bg(rgba(0x141418e8))
                                        .border_1()
                                        .border_color(rgb(0xffffff))
                                        .text_size(px(9.5))
                                        .text_color(rgb(0xffffff))
                                        .child("◀ ▶"),
                                ),
                        )
                        // Left & Right badges
                        .child(
                            div()
                                .absolute()
                                .top(px(10.0))
                                .left(px(10.0))
                                .px_2()
                                .py(px(2.0))
                                .rounded_sm()
                                .bg(rgba(0x141418e0))
                                .border_1()
                                .border_color(rgb(ACCENT_GREEN))
                                .text_xs()
                                .text_color(rgb(TEXT_PRIMARY))
                                .child(format!("SELECT: {sel_name}")),
                        )
                        .child(
                            div()
                                .absolute()
                                .top(px(10.0))
                                .right(px(10.0))
                                .px_2()
                                .py(px(2.0))
                                .rounded_sm()
                                .bg(rgba(0x141418e0))
                                .border_1()
                                .border_color(rgb(ACCENT_BLUE))
                                .text_xs()
                                .text_color(rgb(TEXT_PRIMARY))
                                .child(format!("CANDIDATE: {cand_name}")),
                        )
                        .into_any_element()
                }
            },
            CompareSubMode::MultiFrame => {
                let frames: Vec<usize> = self
                    .compare_burst_indices
                    .iter()
                    .copied()
                    .filter(|&i| i < self.photos.len())
                    .collect();
                let (cols, rows) = compare_grid_dims(frames.len());
                let is_winner = frames.len() == 1;
                let zoomed = self.zoom_level > 1.05;

                let mut grid = div()
                    .flex_1()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_1()
                    .bg(rgb(BG_CANVAS))
                    .overflow_hidden();

                for r in 0..rows {
                    let mut row_el = div().flex_1().w_full().flex().gap_1().overflow_hidden();
                    for c in 0..cols {
                        let slot = r * cols + c;
                        let Some(&idx) = frames.get(slot) else {
                            continue;
                        };
                        let Some(entry) = self.photos.get(idx) else {
                            continue;
                        };
                        let meta = self.metadata_map.get(&entry.path);
                        let rating = meta.map(|m| m.rating).unwrap_or(0);
                        let color = meta.map(|m| m.color_label).unwrap_or(ColorLabel::None);
                        let img_arc = self
                            .preview_cache
                            .get(&entry.path)
                            .map(|(_, _, a)| a.clone())
                            .or_else(|| self.thumbnails.get(&entry.path).map(|t| t.image.clone()));
                        let focused = self.primary_index == Some(idx);

                        let card = div()
                            .id(ElementId::Name(SharedString::from(format!("burst-pane-{idx}"))))
                            .flex_1()
                            .h_full()
                            .bg(rgb(0x0f0f11))
                            .border_1()
                            .border_color(if is_winner {
                                rgb(ACCENT_GREEN)
                            } else if focused {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(BORDER_SUBTLE)
                            })
                            .relative()
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .justify_center()
                            .p_2()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                                    app.active_input = None;
                                    if ev.click_count >= 2 {
                                        app.toggle_zoom(cx);
                                    } else {
                                        app.primary_index = Some(idx);
                                        app.selected_indices.clear();
                                        app.selected_indices.insert(idx);
                                        app.sync_form_from_selection();
                                        app.refresh_scope_from_selection(window);
                                        if app.zoom_level > 1.05 {
                                            let mx: f32 = ev.position.x.into();
                                            let my: f32 = ev.position.y.into();
                                            app.pan_drag_start = Some((mx, my, app.pan_x, app.pan_y));
                                        }
                                        cx.notify();
                                    }
                                }),
                            )
                            .on_scroll(cx.listener(|app, ev: &ScrollEvent, _, cx| {
                                app.handle_viewport_scroll(ev, cx);
                            }))
                            .child(match img_arc {
                                Some(arc) if zoomed => div()
                                    .w(relative(self.zoom_level))
                                    .h(relative(self.zoom_level))
                                    .flex_shrink_0()
                                    .ml(px(self.pan_x))
                                    .mt(px(self.pan_y))
                                    .child(img(arc).size_full().object_fit(ObjectFit::Contain))
                                    .into_any_element(),
                                Some(arc) => img(arc)
                                    .size_full()
                                    .object_fit(ObjectFit::Contain)
                                    .into_any_element(),
                                None => div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .child("Loading…")
                                    .into_any_element(),
                            })
                            .child(
                                div()
                                    .absolute()
                                    .top(px(8.0))
                                    .left(px(8.0))
                                    .px_2()
                                    .py(px(1.5))
                                    .rounded_sm()
                                    .bg(rgba(0x141418e0))
                                    .border_1()
                                    .border_color(if is_winner {
                                        rgb(ACCENT_GREEN)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .text_size(px(10.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(if is_winner {
                                        rgb(0x86efac)
                                    } else {
                                        rgb(TEXT_PRIMARY)
                                    })
                                    .child(if is_winner {
                                        "★ WINNER".to_string()
                                    } else {
                                        format!("#{}  {}", slot + 1, entry.file_name)
                                    }),
                            )
                            .when(!is_winner, |d| {
                                d.child(
                                    div()
                                        .id(ElementId::Name(SharedString::from(format!(
                                            "burst-elim-{idx}"
                                        ))))
                                        .absolute()
                                        .top(px(8.0))
                                        .right(px(8.0))
                                        .px_2()
                                        .py(px(1.5))
                                        .rounded_sm()
                                        .bg(rgba(0x281416e0))
                                        .border_1()
                                        .border_color(rgb(0x7f1d1d))
                                        .hover(|s| s.bg(rgb(0xe5484d)))
                                        .text_size(px(10.5))
                                        .text_color(rgb(0xfca5a5))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |app, _, window, cx| {
                                            app.eliminate_burst_frame(idx, window, cx);
                                        }))
                                        .child("× Eliminate"),
                                )
                            })
                            .when(rating > 0 || color != ColorLabel::None, |d| {
                                d.child(
                                    div()
                                        .absolute()
                                        .bottom(px(8.0))
                                        .right(px(8.0))
                                        .px_2()
                                        .py(px(2.0))
                                        .rounded_sm()
                                        .bg(rgba(0x141418dc))
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .when(rating > 0, |r2| {
                                            r2.child(
                                                div()
                                                    .text_xs()
                                                    .text_color(rgb(ACCENT_STAR))
                                                    .child(format!("{rating}★")),
                                            )
                                        })
                                        .when(color != ColorLabel::None, |r2| {
                                            r2.child(
                                                div()
                                                    .size(px(9.0))
                                                    .rounded_full()
                                                    .bg(rgb(color.rgb_hex())),
                                            )
                                        }),
                                )
                            });
                        row_el = row_el.child(card);
                    }
                    grid = grid.child(row_el);
                }
                grid.into_any_element()
            }
            CompareSubMode::Versions => {
                let path_opt = self.compare_version_photo.clone();
                let cur_edits = path_opt
                    .as_ref()
                    .and_then(|p| self.edits.get(p))
                    .cloned()
                    .unwrap_or_default();
                let mut cards: Vec<(String, String, Option<u64>, bool)> = vec![
                    ("original".to_string(), "Original (Unedited)".to_string(), None, false),
                    ("current".to_string(), "Current Edit (Active)".to_string(), None, true),
                ];
                for ver in &cur_edits.versions {
                    cards.push((
                        format!("ver:{}", ver.id),
                        ver.name.clone(),
                        Some(ver.id),
                        false,
                    ));
                }
                let (cols, rows) = compare_grid_dims(cards.len());
                let zoomed = self.zoom_level > 1.05;

                let mut grid = div()
                    .flex_1()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_1()
                    .bg(rgb(BG_CANVAS))
                    .overflow_hidden();

                for r in 0..rows {
                    let mut row_el = div().flex_1().w_full().flex().gap_1().overflow_hidden();
                    for c in 0..cols {
                        let slot = r * cols + c;
                        let Some((key, title, ver_id, is_current)) = cards.get(slot).cloned() else {
                            continue;
                        };
                        let img_arc = self.compare_version_previews.get(&key).cloned();
                        let card = div()
                            .id(ElementId::Name(SharedString::from(format!("ver-cmp-{key}"))))
                            .flex_1()
                            .h_full()
                            .bg(rgb(0x0f0f11))
                            .border_1()
                            .border_color(if is_current {
                                rgb(ACCENT_GREEN)
                            } else {
                                rgb(BORDER_SUBTLE)
                            })
                            .relative()
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .justify_center()
                            .p_2()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|app, ev: &MouseDownEvent, _, cx| {
                                    if ev.click_count >= 2 {
                                        app.toggle_zoom(cx);
                                    } else if app.zoom_level > 1.05 {
                                        let mx: f32 = ev.position.x.into();
                                        let my: f32 = ev.position.y.into();
                                        app.pan_drag_start = Some((mx, my, app.pan_x, app.pan_y));
                                        cx.notify();
                                    }
                                }),
                            )
                            .on_scroll(cx.listener(|app, ev: &ScrollEvent, _, cx| {
                                app.handle_viewport_scroll(ev, cx);
                            }))
                            .child(match img_arc {
                                Some(arc) if zoomed => div()
                                    .w(relative(self.zoom_level))
                                    .h(relative(self.zoom_level))
                                    .flex_shrink_0()
                                    .ml(px(self.pan_x))
                                    .mt(px(self.pan_y))
                                    .child(img(arc).size_full().object_fit(ObjectFit::Contain))
                                    .into_any_element(),
                                Some(arc) => img(arc)
                                    .size_full()
                                    .object_fit(ObjectFit::Contain)
                                    .into_any_element(),
                                None => div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .child("Rendering…")
                                    .into_any_element(),
                            })
                            .child(
                                div()
                                    .absolute()
                                    .top(px(8.0))
                                    .left(px(8.0))
                                    .px_2()
                                    .py(px(1.5))
                                    .rounded_sm()
                                    .bg(rgba(0x141418e0))
                                    .border_1()
                                    .border_color(if is_current {
                                        rgb(ACCENT_GREEN)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .text_size(px(10.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(if is_current {
                                        rgb(0x86efac)
                                    } else {
                                        rgb(TEXT_PRIMARY)
                                    })
                                    .child(title),
                            )
                            .when(!is_current, |d| {
                                d.child(
                                    div()
                                        .id(ElementId::Name(SharedString::from(format!(
                                            "ver-promote-{key}"
                                        ))))
                                        .absolute()
                                        .top(px(8.0))
                                        .right(px(8.0))
                                        .px_2()
                                        .py(px(1.5))
                                        .rounded_sm()
                                        .bg(rgb(0x253858))
                                        .border_1()
                                        .border_color(rgb(ACCENT_BLUE))
                                        .hover(|s| s.bg(rgb(ACCENT_BLUE)))
                                        .text_size(px(10.5))
                                        .text_color(rgb(0xffffff))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |app, _, window, cx| {
                                            app.promote_compare_version(ver_id, window, cx);
                                        }))
                                        .child("Make Active"),
                                )
                            });
                        row_el = row_el.child(card);
                    }
                    grid = grid.child(row_el);
                }
                grid.into_any_element()
            }
        };

        let filmstrip = self.render_shared_filmstrip(&visible, false, cx);

        div()
            .flex_1()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(header)
            .child(body)
            .child(filmstrip)
            .into_any_element()
    }

}
