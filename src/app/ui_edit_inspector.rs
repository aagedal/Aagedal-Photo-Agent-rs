use super::*;

impl PhotoApp {

    /// Layer strip with overflow-aware leading/trailing scroll chevrons and a proportional
    /// horizontal scroll indicator beneath it (SwiftUI `maskSelectorBar`, PR #167).
    fn render_layer_strip_with_overflow(
        &self,
        layer_bar: gpui::Stateful<gpui::Div>,
        metrics: LayerStripScrollMetrics,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let chevron = |left: bool, cx: &mut Context<Self>| {
            let target = metrics.step_target(left);
            div()
                .id(if left {
                    "layer-strip-scroll-left"
                } else {
                    "layer-strip-scroll-right"
                })
                .absolute()
                .top(px(4.0))
                .when(left, |d| d.left_0())
                .when(!left, |d| d.right_0())
                .w(px(26.0))
                .h(px(44.0))
                .flex()
                .items_center()
                .when(left, |d| d.justify_start())
                .when(!left, |d| d.justify_end())
                .cursor_pointer()
                .tooltip(make_tooltip(if left {
                    "Scroll layers left"
                } else {
                    "Scroll layers right to see more layers and add controls"
                }))
                .on_click(cx.listener(move |app, _, _, cx| {
                    let y = app.layer_strip_scroll.offset().y;
                    app.layer_strip_scroll.set_offset(point(px(-target), y));
                    cx.notify();
                }))
                .child(
                    div()
                        .w(px(18.0))
                        .h(px(28.0))
                        .rounded_full()
                        .bg(rgba(0x2a2a31e8))
                        .border_1()
                        .border_color(rgba(0xffffff26))
                        .hover(|s| s.bg(rgb(0x3a3a44)))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icons::icon(
                            if left {
                                icons::CHEVRON_LEFT
                            } else {
                                icons::CHEVRON_RIGHT
                            },
                            10.0,
                            TEXT_PRIMARY,
                        )),
                )
        };

        let thumb_fraction = metrics.thumb_width_fraction();
        let progress = metrics.scroll_progress();
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(
                div()
                    .relative()
                    .w_full()
                    .child(layer_bar)
                    .when(metrics.can_scroll_left(), |d| d.child(chevron(true, cx)))
                    .when(metrics.can_scroll_right(), |d| d.child(chevron(false, cx))),
            )
            .when(metrics.has_overflow(), |col| {
                // Thumb offset as a fraction of the track: progress × (1 − thumb width).
                let lead = (1.0 - thumb_fraction) * progress;
                col.child(
                    div()
                        .w_full()
                        .h(px(3.0))
                        .px(px(1.0))
                        .child(
                            div()
                                .relative()
                                .size_full()
                                .rounded_full()
                                .bg(rgba(0xffffff14))
                                .child(
                                    div()
                                        .absolute()
                                        .top_0()
                                        .bottom_0()
                                        .left(gpui::relative(lead))
                                        .w(gpui::relative(thumb_fraction))
                                        .rounded_full()
                                        .bg(rgba(0xa1a1aa80)),
                                ),
                        ),
                )
            })
    }

    pub(super) fn render_edit_inspector(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let cur_edits = self.current_edits();
        let swift_only_notice = cur_edits.xmp_provenance.notice();
        let active_layer = self
            .selected_layer_id
            .and_then(|lid| cur_edits.layers.iter().find(|l| l.id == lid).cloned());
        let is_global = active_layer.is_none();
        let cur_thumb = self
            .editing_path
            .as_ref()
            .and_then(|p| self.thumbnails.get(p))
            .map(|t| t.image.clone());

        let hdr_icon = |id: &'static str,
                        svg_data: &'static [u8],
                        tip: &'static str,
                        active: bool,
                        cx: &mut Context<Self>,
                        handler: Box<dyn Fn(&mut PhotoApp, &mut Window, &mut Context<PhotoApp>)>| {
            div()
                .id(id)
                .size(px(22.0))
                .rounded_sm()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .bg(if active {
                    rgb(0x253858)
                } else {
                    rgb(0x1b1b1e)
                })
                .hover(|s| s.bg(rgb(0x2b2b32)))
                .tooltip(make_tooltip(tip))
                .on_click(cx.listener(move |app, _, window, cx| {
                    handler(app, window, cx);
                }))
                .child(icons::icon(
                    svg_data,
                    13.0,
                    if active { 0x93c5fd } else { TEXT_SECONDARY },
                ))
        };

        let section_hdr = |title: &'static str,
                           reset_id: &'static str,
                           mute_sec: Option<DevelopSection>,
                           cx: &mut Context<Self>,
                           reset_fn: Box<dyn Fn(&mut PhotoApp, &mut Window, &mut Context<PhotoApp>)>| {
            let is_muted = mute_sec.is_some_and(|s| self.develop_muted_sections.contains(&s));
            div()
                .mt(px(4.0))
                .pt(px(3.0))
                .border_t_1()
                .border_color(rgb(0x2a2a30))
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(if is_muted {
                            rgb(TEXT_MUTED)
                        } else {
                            rgb(TEXT_PRIMARY)
                        })
                        .child(if is_muted {
                            format!("{title} (Muted)")
                        } else {
                            title.to_string()
                        }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(2.0))
                        .when_some(mute_sec, |row, sec| {
                            row.child(
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "mute-sec-{sec:?}"
                                    ))))
                                    .size(px(16.0))
                                    .rounded_sm()
                                    .bg(if is_muted {
                                        rgb(0x3a2512)
                                    } else {
                                        rgb(0x1b1b1e)
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .hover(|s| s.bg(rgb(0x2b2b32)))
                                    .cursor_pointer()
                                    .tooltip(make_tooltip(if is_muted {
                                        format!("Unmute {} section", sec.label())
                                    } else {
                                        format!("Temporarily bypass {} section", sec.label())
                                    }))
                                    .on_click(cx.listener(move |app, _, window, cx| {
                                        app.toggle_develop_section_mute(sec, window, cx);
                                    }))
                                    .child(icons::icon(
                                        if is_muted { icons::EYE_OFF } else { icons::EYE },
                                        10.5,
                                        if is_muted { ACCENT_ORANGE } else { TEXT_MUTED },
                                    )),
                            )
                        })
                        .child(
                            div()
                                .id(reset_id)
                                .size(px(16.0))
                                .rounded_sm()
                                .flex()
                                .items_center()
                                .justify_center()
                                .hover(|s| s.bg(rgb(0x2b2b32)))
                                .cursor_pointer()
                                .on_click(cx.listener(move |app, _, window, cx| {
                                    reset_fn(app, window, cx);
                                }))
                                .child(icons::icon(icons::RESET_ARROW, 10.5, TEXT_MUTED)),
                        ),
                )
        };

        // Horizontal Layer Bar (right above the main edit controls, matching Swift screenshots!)
        let layer_strip_metrics = LayerStripScrollMetrics::from_handle(&self.layer_strip_scroll);
        let hovered_layer_card = self.hovered_layer_card;
        let layer_bar = div()
            .id("edit-layer-bar")
            .w_full()
            .py(px(4.0))
            .flex()
            .items_start()
            .gap(px(5.0))
            .overflow_x_scroll()
            .track_scroll(&self.layer_strip_scroll)
            // Re-render so the overflow chevrons and indicator follow trackpad scrolling.
            .on_scroll(cx.listener(|_, _, _, cx| cx.notify()))
            // Global layer card
            .child(
                div()
                    .id("layer-card-global")
                    .w(px(50.0))
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(2.0))
                    .cursor_pointer()
                    .tooltip(make_tooltip("Global Adjustments — affects entire image"))
                    .on_click(cx.listener(|app, _, window, cx| {
                        app.flush_active_develop_drag(window, cx);
                        app.selected_layer_id = None;
                        app.brush_painting = false;
                        app.show_mask_overlay = false;
                        app.reprocess_preview(window, cx);
                    }))
                    .child(
                        div()
                            .w(px(48.0))
                            .h(px(42.0))
                            .rounded_md()
                            .overflow_hidden()
                            .bg(rgb(0x111114))
                            .border_2()
                            .border_color(if is_global {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(0x34343c)
                            })
                            .relative()
                            .flex()
                            .items_center()
                            .justify_center()
                            .when_some(cur_thumb.clone(), |tile, thumb_img| {
                                tile.child(
                                    img(thumb_img)
                                        .size_full()
                                        .object_fit(ObjectFit::Cover)
                                        .opacity(0.75),
                                )
                            })
                            .child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(rgba(0x00000044))
                                    .child(icons::icon(icons::CONTRAST_HALF, 18.0, 0xffffff)),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(if is_global {
                                rgb(TEXT_PRIMARY)
                            } else {
                                rgb(TEXT_MUTED)
                            })
                            .child("Global"),
                    ),
            )
            // Local MaskLayer cards
            .children(cur_edits.layers.iter().map(|layer| {
                let lid = layer.id;
                let selected = self.selected_layer_id == Some(lid);
                let kind_icon = match layer.kind {
                    MaskKind::Brush => icons::BRUSH,
                    MaskKind::Radial => icons::RADIAL_DASHED,
                    MaskKind::Linear => icons::LINEAR_GRAD,
                    MaskKind::Box => icons::BOX_DASHED,
                    MaskKind::AiMask => icons::EDIT_SPARK,
                    MaskKind::Global => icons::EDIT_SPARK,
                    MaskKind::Lut => icons::TEMPLATES,
                };
                let enabled = layer.enabled;
                let kind = layer.kind;
                let name = layer.name.clone();
                let mut tip_parts = vec![format!("{name} — {} Mask", kind.default_prefix())];
                if !enabled {
                    tip_parts.push("Hidden".to_string());
                }
                if layer.inverted {
                    tip_parts.push("Inverted".to_string());
                }
                if layer.anonymizer_enabled {
                    tip_parts.push("Anonymizer ON".to_string());
                }
                let layer_tooltip = tip_parts.join(" • ");
                let name_for_delete = name.clone();

                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "layer-card-{lid}"
                    ))))
                    .w(px(50.0))
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(2.0))
                    .cursor_pointer()
                    .tooltip(make_tooltip(layer_tooltip))
                    .on_hover(cx.listener(move |app, hovered: &bool, _, cx| {
                        if *hovered {
                            if app.hovered_layer_card != Some(lid) {
                                app.hovered_layer_card = Some(lid);
                                cx.notify();
                            }
                        } else if app.hovered_layer_card == Some(lid) {
                            app.hovered_layer_card = None;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |app, _, window, cx| {
                        app.flush_active_develop_drag(window, cx);
                        app.selected_layer_id = Some(lid);
                        app.brush_painting = kind == MaskKind::Brush;
                        app.reprocess_preview(window, cx);
                    }))
                    .child(
                        div()
                            .w(px(48.0))
                            .h(px(42.0))
                            .rounded_md()
                            .overflow_hidden()
                            .bg(rgb(0x111114))
                            .border_2()
                            .border_color(if selected {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(0x34343c)
                            })
                            .when(!enabled, |d| d.opacity(0.45))
                            .relative()
                            .flex()
                            .items_center()
                            .justify_center()
                            .when_some(cur_thumb.clone(), |tile, thumb_img| {
                                tile.child(
                                    img(thumb_img)
                                        .size_full()
                                        .object_fit(ObjectFit::Cover)
                                        .opacity(0.68),
                                )
                            })
                            .child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(rgba(0x00000050))
                                    .child(icons::icon(kind_icon, 16.0, 0xffffff)),
                            )
                            // On-hover delete (PR #167); keeps the current selection when the
                            // hovered layer is not the selected one.
                            .when(hovered_layer_card == Some(lid), |tile| {
                                tile.child(
                                    div()
                                        .id(ElementId::Name(SharedString::from(format!(
                                            "layer-card-del-{lid}"
                                        ))))
                                        .absolute()
                                        .top(px(2.0))
                                        .right(px(2.0))
                                        .size(px(15.0))
                                        .rounded_full()
                                        .bg(rgba(0x000000b8))
                                        .border_1()
                                        .border_color(rgba(0xffffff4d))
                                        .hover(|s| s.bg(rgb(0xb42318)))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .tooltip(make_tooltip(format!("Delete {name_for_delete}")))
                                        .on_click(cx.listener(move |app, _, window, cx| {
                                            cx.stop_propagation();
                                            app.delete_layer(lid, window, cx);
                                        }))
                                        .child(icons::icon(icons::CLOSE_X, 7.0, 0xffffff)),
                                )
                            }),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .justify_center()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_size(px(10.0))
                            .text_color(if selected {
                                rgb(TEXT_PRIMARY)
                            } else {
                                rgb(TEXT_MUTED)
                            })
                            .child(name),
                    )
            }))
            // Single "+" Add Layer Card (opens EditAddLayer popover, matching SwiftUI addLayerButton)
            .child({
                let add_pop = self.toolbar_popover == ToolbarPopover::EditAddLayer;
                let add_bounds = self.edit_add_layer_btn_bounds.clone();
                div()
                    .id("btn-edit-add-layer")
                    .relative()
                    .w(px(50.0))
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(2.0))
                    .cursor_pointer()
                    .tooltip(make_tooltip("Add Mask, Global, LUT, or Anonymizer Layer"))
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.toolbar_popover =
                            if app.toolbar_popover == ToolbarPopover::EditAddLayer {
                                ToolbarPopover::None
                            } else {
                                ToolbarPopover::EditAddLayer
                            };
                        cx.notify();
                    }))
                    .child(
                        canvas(
                            move |bounds, _, _| {
                                add_bounds.set(bounds);
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .child(
                        div()
                            .w(px(48.0))
                            .h(px(42.0))
                            .rounded_md()
                            .bg(if add_pop {
                                rgb(0x253858)
                            } else {
                                rgb(0x222228)
                            })
                            .border_1()
                            .border_color(if add_pop {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(0x3d3d48)
                            })
                            .hover(|s| s.bg(rgb(0x2c2c35)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icons::icon(
                                icons::PLUS_SMALL,
                                18.0,
                                if add_pop { 0x93c5fd } else { TEXT_PRIMARY },
                            )),
                    )
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(rgb(TEXT_MUTED))
                            .child("Add"),
                    )
            });

        div()
            .id("edit-inspector")
            .w(px(278.0))
            .h_full()
            .flex_shrink_0()
            .bg(rgb(0x1b1b1e))
            .border_l_1()
            .border_color(rgb(0x2d2d33))
            .overflow_y_scroll()
            .px_2p5()
            .py_2()
            .flex()
            .flex_col()
            .gap(px(4.0))
            // Compact Top Icon Bar (Close × on left; Before/After, Export, Crop, Rotate, Undo, Reset on right)
            .child(
                div()
                    .h(px(24.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .id("btn-close-edit")
                            .size(px(20.0))
                            .rounded_full()
                            .bg(rgb(0x2d2d35))
                            .hover(|s| s.bg(rgb(0x3c3c46)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .tooltip(make_tooltip("Exit Edit Mode (Esc)"))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.persist_current_edits_to_xmp();
                                app.mode = ViewMode::Browser;
                                app.selected_layer_id = None;
                                app.brush_painting = false;
                                app.reset_zoom_pan();
                                cx.notify();
                            }))
                            .child(icons::icon(icons::CLOSE_X, 10.5, TEXT_PRIMARY)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(2.0))
                            .child(hdr_icon(
                                "btn-before-after",
                                icons::SPLIT_COMPARE,
                                "Before / After Original (\\)",
                                self.show_before,
                                cx,
                                Box::new(|app, window, cx| {
                                    app.show_before = !app.show_before;
                                    app.reprocess_preview(window, cx);
                                }),
                            ))
                            .child(hdr_icon(
                                "btn-color-match-compare",
                                icons::VIEW_COMPARE,
                                "Live Color-Match Side-by-Side Comparison",
                                self.develop_color_match_compare,
                                cx,
                                Box::new(|app, window, cx| {
                                    app.develop_color_match_compare =
                                        !app.develop_color_match_compare;
                                    if app.develop_color_match_compare
                                        && let Some(partner_idx) =
                                            app.develop_color_match_partner_index()
                                    {
                                        app.ensure_loupe_and_neighbors_loaded(
                                            partner_idx,
                                            window,
                                            cx,
                                        );
                                    }
                                    cx.notify();
                                }),
                            ))
                            .child(hdr_icon(
                                "btn-clean-feed",
                                icons::POPOUT_WINDOW,
                                "Toggle Clean Feed Output Window",
                                self.is_clean_feed_open(),
                                cx,
                                Box::new(|app, _, cx| {
                                    app.toggle_clean_feed_window(cx);
                                }),
                            ))
                            .child(hdr_icon(
                                "btn-edit-export",
                                icons::UPLOAD,
                                "Export Studio (E)",
                                self.active_drawer == ActiveDrawer::Export,
                                cx,
                                Box::new(|app, _, cx| {
                                    app.active_drawer =
                                        if app.active_drawer == ActiveDrawer::Export {
                                            ActiveDrawer::None
                                        } else {
                                            ActiveDrawer::Export
                                        };
                                    cx.notify();
                                }),
                            ))
                            .child(hdr_icon(
                                "btn-edit-crop-toggle",
                                icons::CROP,
                                "Crop, Straighten & Flip (C)",
                                self.show_crop_panel || !cur_edits.crop.is_full(),
                                cx,
                                Box::new(|app, window, cx| {
                                    app.show_crop_panel = !app.show_crop_panel;
                                    if app.show_crop_panel {
                                        app.zoom_level = 1.0;
                                        app.pan_x = 0.0;
                                        app.pan_y = 0.0;
                                    }
                                    app.reprocess_preview(window, cx);
                                }),
                            ))
                            .child(hdr_icon(
                                "btn-undo-edit",
                                icons::UNDO_ARROW,
                                "Undo Edit (Cmd+Z)",
                                false,
                                cx,
                                Box::new(|app, window, cx| {
                                    app.undo_edit(window, cx);
                                }),
                            ))
                            .child(hdr_icon(
                                "btn-reset-edit",
                                icons::RESET_ARROW,
                                "Reset All Edits (R)",
                                false,
                                cx,
                                Box::new(|app, window, cx| {
                                    app.selected_layer_id = None;
                                    app.brush_painting = false;
                                    app.update_current_edits(
                                        |s| *s = EditSettings::default(),
                                        true,
                                        window,
                                        cx,
                                    );
                                }),
                            )),
                    ),
            )
            // Slim 3-pill Develop Tool Strip (HDR | WB | Overlays & Tools ▾)
            .child({
                let tools_pop = self.toolbar_popover == ToolbarPopover::EditTools;
                let any_overlay_active = self.show_before_split
                    || self.show_clipping_overlay
                    || self.hdr_visualize_headroom
                    || self.gamut_proof_target != GamutProofTarget::Off
                    || self.show_selective_paste_panel;
                let tools_bounds = self.edit_tools_btn_bounds.clone();
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .child(
                        div()
                            .id("btn-edit-hdr-mode")
                            .flex_1()
                            .h(px(24.0))
                            .rounded_sm()
                            .cursor_pointer()
                            .bg(if cur_edits.hdr_enabled {
                                rgb(0x133248)
                            } else {
                                rgb(0x24242b)
                            })
                            .border_1()
                            .border_color(if cur_edits.hdr_enabled {
                                rgb(0x38bdf8)
                            } else {
                                rgb(0x34343d)
                            })
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(4.0))
                            .text_size(px(10.5))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(if cur_edits.hdr_enabled {
                                rgb(0x7dd3fc)
                            } else {
                                rgb(TEXT_SECONDARY)
                            })
                            .tooltip(make_tooltip(
                                "Toggle Float32 HDR Editing (unbounded linear highlights above 203 nits)",
                            ))
                            .on_click(cx.listener(|app, _, window, cx| {
                                let next = !app.current_edits().hdr_enabled;
                                if next && app.scope_scale == ScopeScale::Sdr {
                                    app.scope_scale = ScopeScale::HdrStops;
                                } else if !next {
                                    app.hdr_visualize_headroom = false;
                                }
                                app.update_current_edits(
                                    |s| s.hdr_enabled = next,
                                    true,
                                    window,
                                    cx,
                                );
                                app.status_message = if next {
                                    "HDR Editing ON — float32 headroom & HDR scopes active"
                                        .to_string()
                                } else {
                                    "HDR Editing OFF (SDR 0–100%)".to_string()
                                };
                            }))
                            .child(icons::icon(
                                icons::HDR_SUN,
                                12.0,
                                if cur_edits.hdr_enabled {
                                    0x7dd3fc
                                } else {
                                    TEXT_SECONDARY
                                },
                            ))
                            .child("HDR"),
                    )
                    .child(
                        div()
                            .id("btn-edit-wb-picker")
                            .flex_1()
                            .h(px(24.0))
                            .rounded_sm()
                            .cursor_pointer()
                            .bg(if self.wb_eyedropper_active {
                                rgb(0x253858)
                            } else {
                                rgb(0x24242b)
                            })
                            .border_1()
                            .border_color(if self.wb_eyedropper_active {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(0x34343d)
                            })
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(4.0))
                            .text_size(px(10.5))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(if self.wb_eyedropper_active {
                                rgb(0x93c5fd)
                            } else {
                                rgb(TEXT_SECONDARY)
                            })
                            .tooltip(make_tooltip("White Balance Eyedropper — click a neutral gray area"))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.wb_eyedropper_active = !app.wb_eyedropper_active;
                                app.status_message = if app.wb_eyedropper_active {
                                    "WB Eyedropper active — click a neutral gray area on the photo"
                                        .to_string()
                                } else {
                                    "WB Eyedropper cancelled".to_string()
                                };
                                cx.notify();
                            }))
                            .child(icons::icon(
                                icons::EYEDROPPER,
                                12.0,
                                if self.wb_eyedropper_active {
                                    0x93c5fd
                                } else {
                                    TEXT_SECONDARY
                                },
                            ))
                            .child("WB"),
                    )
                    .child(
                        div()
                            .id("btn-edit-tools-menu")
                            .relative()
                            .flex_1()
                            .h(px(24.0))
                            .rounded_sm()
                            .cursor_pointer()
                            .bg(if tools_pop || any_overlay_active {
                                rgb(0x253858)
                            } else {
                                rgb(0x24242b)
                            })
                            .border_1()
                            .border_color(if tools_pop || any_overlay_active {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(0x34343d)
                            })
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(4.0))
                            .text_size(px(10.5))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(if tools_pop || any_overlay_active {
                                rgb(0x93c5fd)
                            } else {
                                rgb(TEXT_SECONDARY)
                            })
                            .tooltip(make_tooltip(
                                "Overlays & Tools (Split Compare, Clipping, HDR Map, Gamut Proof, Selective Paste)",
                            ))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.toolbar_popover =
                                    if app.toolbar_popover == ToolbarPopover::EditTools {
                                        ToolbarPopover::None
                                    } else {
                                        ToolbarPopover::EditTools
                                    };
                                cx.notify();
                            }))
                            .child(
                                canvas(
                                    move |bounds, _, _| {
                                        tools_bounds.set(bounds);
                                    },
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            )
                            .child("Tools")
                            .child(icons::icon(icons::CHEVRON_DOWN, 9.0, TEXT_MUTED)),
                    )
            })
            // Collapsible Selective Copy / Paste Panel
            .when(self.show_selective_paste_panel, |col| {
                let m = self.selective_edit_mask;
                let toggle_pill = |id: &'static str,
                                   label: &'static str,
                                   on: bool,
                                   cx: &mut Context<Self>,
                                   f: fn(&mut SelectiveEditMask)| {
                    div()
                        .id(id)
                        .px_1p5()
                        .py(px(1.0))
                        .rounded_sm()
                        .text_size(px(9.5))
                        .cursor_pointer()
                        .bg(if on { rgb(0x1f3b2c) } else { rgb(0x26262e) })
                        .border_1()
                        .border_color(if on {
                            rgb(ACCENT_GREEN)
                        } else {
                            rgb(0x3a3a44)
                        })
                        .text_color(if on {
                            rgb(0x86efac)
                        } else {
                            rgb(TEXT_MUTED)
                        })
                        .on_click(cx.listener(move |app, _, _, cx| {
                            f(&mut app.selective_edit_mask);
                            cx.notify();
                        }))
                        .child(label)
                };
                col.child(
                    div()
                        .p_1p5()
                        .rounded_md()
                        .bg(rgb(0x232329))
                        .border_1()
                        .border_color(rgb(0x34343d))
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(3.0))
                                .child(toggle_pill("sp-tone", "Tone", m.tone, cx, |s| s.tone = !s.tone))
                                .child(toggle_pill("sp-color", "Color", m.color, cx, |s| s.color = !s.color))
                                .child(toggle_pill("sp-hsl", "HSL", m.hsl, cx, |s| s.hsl = !s.hsl))
                                .child(toggle_pill("sp-curve", "Curves", m.curves, cx, |s| s.curves = !s.curves))
                                .child(toggle_pill("sp-detail", "Detail", m.detail, cx, |s| s.detail = !s.detail))
                                .child(toggle_pill("sp-film", "Film", m.film, cx, |s| s.film = !s.film))
                                .child(toggle_pill("sp-crop", "Crop", m.geometry, cx, |s| s.geometry = !s.geometry))
                                .child(toggle_pill("sp-layers", "Layers", m.layers, cx, |s| s.layers = !s.layers)),
                        )
                        .child(
                            div()
                                .flex()
                                .gap_1()
                                .child(
                                    div()
                                        .id("sp-btn-copy")
                                        .flex_1()
                                        .py(px(2.0))
                                        .rounded_sm()
                                        .bg(rgb(0x2c2c35))
                                        .text_size(px(10.0))
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .flex()
                                        .justify_center()
                                        .cursor_pointer()
                                        .on_click(cx.listener(|app, _, _, cx| {
                                            app.copy_edits_from_selection(cx);
                                        }))
                                        .child("Copy Edits"),
                                )
                                .child(
                                    div()
                                        .id("sp-btn-paste")
                                        .flex_1()
                                        .py(px(2.0))
                                        .rounded_sm()
                                        .bg(rgb(ACCENT_BLUE))
                                        .text_size(px(10.0))
                                        .text_color(rgb(0xffffff))
                                        .flex()
                                        .justify_center()
                                        .cursor_pointer()
                                        .on_click(cx.listener(|app, _, window, cx| {
                                            app.paste_edits_to_selection(window, cx);
                                        }))
                                        .child("Paste Checked"),
                                ),
                        ),
                )
            })
            // Active HDR Headroom Controls & False-Color Stop Legend
            .when(cur_edits.hdr_enabled, |col| {
                col.child(
                    div()
                        .p_1p5()
                        .rounded_md()
                        .bg(rgb(0x14222f))
                        .border_1()
                        .border_color(rgb(0x285678))
                        .flex()
                        .flex_col()
                        .gap(px(3.0))
                        .child(self.render_slider(SliderParam::HdrHeadroom, cx))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .text_size(px(9.5))
                                .child(
                                    div()
                                        .text_color(rgb(0x7dd3fc))
                                        .child(format!(
                                            "Peak +{:.1} EV ({:.0} nits)",
                                            self.hdr_stats.peak_stops, self.hdr_stats.peak_nits
                                        )),
                                )
                                .child(
                                    div()
                                        .text_color(rgb(TEXT_SECONDARY))
                                        .child({
                                            let edr_str = self
                                                .edr_host
                                                .as_ref()
                                                .map(|h| {
                                                    let (cur, _) = h.screen_edr_headroom();
                                                    if self.active_edit_edr_linear().is_some() {
                                                        format!("EDR {:.1}× · ", cur)
                                                    } else {
                                                        String::new()
                                                    }
                                                })
                                                .unwrap_or_default();
                                            format!(
                                                "{edr_str}{:.1}% HDR",
                                                self.hdr_stats.hdr_pixel_pct
                                            )
                                        }),
                                ),
                        )
                        .when(self.hdr_visualize_headroom, |box_el| {
                            box_el.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(2.0))
                                    .pt(px(2.0))
                                    .children([
                                        ("+1", 0x38bdf8u32),
                                        ("+2", 0x34d399u32),
                                        ("+3", 0xfbbf24u32),
                                        ("+4", 0xf97316u32),
                                        (">4", 0xe879f9u32),
                                    ].into_iter().map(|(lbl, hex)| {
                                        div()
                                            .flex_1()
                                            .py(px(1.0))
                                            .rounded_sm()
                                            .bg(rgb(hex))
                                            .flex()
                                            .justify_center()
                                            .text_size(px(8.5))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(0x0b0b0e))
                                            .child(lbl)
                                    })),
                            )
                        }),
                )
            })
            // Compact Docked Scopes (when Left Sidebar is closed)
            .when(!self.show_sidebar, |col| {
                col.child(
                    div()
                        .p_1p5()
                        .rounded_md()
                        .bg(rgb(0x161619))
                        .border_1()
                        .border_color(rgb(0x2a2a32))
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .children([
                                    ("edsc-w", "Wave", ScopeMode::Waveform),
                                    ("edsc-p", "Parade", ScopeMode::Parade),
                                    ("edsc-v", "Vec", ScopeMode::Vectorscope),
                                    ("edsc-c", "CIE", ScopeMode::Chromaticity),
                                    ("edsc-h", "Hist", ScopeMode::Histogram),
                                ].into_iter().map(|(id, lbl, mode)| {
                                    let active = self.scope_mode == mode;
                                    div()
                                        .id(id)
                                        .flex_1()
                                        .py(px(1.0))
                                        .rounded_sm()
                                        .flex()
                                        .justify_center()
                                        .text_size(px(9.5))
                                        .cursor_pointer()
                                        .bg(if active { rgb(0x253858) } else { rgb(0x202026) })
                                        .text_color(if active {
                                            rgb(0x93c5fd)
                                        } else {
                                            rgb(TEXT_MUTED)
                                        })
                                        .on_click(cx.listener(move |app, _, window, cx| {
                                            app.scope_mode = mode;
                                            app.reprocess_preview(window, cx);
                                        }))
                                        .child(lbl)
                                })),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .children(ScopeScale::ALL.into_iter().map(|sc_scale| {
                                    let active = self.scope_scale == sc_scale;
                                    div()
                                        .id(ElementId::Name(SharedString::from(format!(
                                            "edsc-scale-{sc_scale:?}"
                                        ))))
                                        .flex_1()
                                        .py(px(1.0))
                                        .rounded_sm()
                                        .flex()
                                        .justify_center()
                                        .text_size(px(9.0))
                                        .cursor_pointer()
                                        .bg(if active {
                                            if sc_scale == ScopeScale::Sdr {
                                                rgb(0x253858)
                                            } else {
                                                rgb(0x133248)
                                            }
                                        } else {
                                            rgb(0x1d1d22)
                                        })
                                        .text_color(if active {
                                            rgb(0x7dd3fc)
                                        } else {
                                            rgb(TEXT_MUTED)
                                        })
                                        .on_click(cx.listener(move |app, _, window, cx| {
                                            app.scope_scale = sc_scale;
                                            app.reprocess_preview(window, cx);
                                        }))
                                        .child(sc_scale.label())
                                })),
                        )
                        .child(
                            div()
                                .w_full()
                                .h(px(216.0))
                                .min_h(px(216.0))
                                .flex_shrink_0()
                                .rounded_sm()
                                .overflow_hidden()
                                .bg(rgb(0x0e0e10))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(match &self.scope_image {
                                    Some(sc) => img(sc.clone())
                                        .size_full()
                                        .object_fit(ObjectFit::Fill)
                                        .into_any_element(),
                                    None => div()
                                        .text_xs()
                                        .text_color(rgb(TEXT_MUTED))
                                        .child("Scope")
                                        .into_any_element(),
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .justify_between()
                                .text_size(px(9.0))
                                .text_color(if self.hdr_stats.peak_stops > 0.05 {
                                    rgb(0x7dd3fc)
                                } else {
                                    rgb(TEXT_MUTED)
                                })
                                .child(format!(
                                    "Peak +{:.1} EV ({:.0} nits)",
                                    self.hdr_stats.peak_stops, self.hdr_stats.peak_nits
                                ))
                                .child(format!("{:.1}% HDR", self.hdr_stats.hdr_pixel_pct)),
                        ),
                )
            })
            // Interactive Named Versions / Snapshots Header + Collapsible Panel
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .id("btn-toggle-versions")
                            .flex()
                            .items_center()
                            .justify_between()
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.show_versions_panel = !app.show_versions_panel;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(if self.show_versions_panel {
                                                "▾ Versions"
                                            } else {
                                                "▸ Versions"
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child(
                                                if !cur_edits.versions.is_empty()
                                                    && cur_edits.default_version_id.is_none()
                                                {
                                                    format!(
                                                        "Main ({} saved) • Default",
                                                        cur_edits.versions.len()
                                                    )
                                                } else {
                                                    format!(
                                                        "Main ({} saved)",
                                                        cur_edits.versions.len()
                                                    )
                                                },
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .size(px(13.0))
                                    .rounded_full()
                                    .bg(rgb(ACCENT_GREEN))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icons::icon(icons::CHECK, 8.5, 0xffffff)),
                            ),
                    )
                    .when(self.show_versions_panel, |col| {
                        col.child(
                            div()
                                .p_1p5()
                                .rounded_md()
                                .bg(rgb(0x232329))
                                .border_1()
                                .border_color(rgb(0x34343d))
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .flex()
                                        .gap_1()
                                        .child(div().flex_1().child(self.render_text_box(
                                            InputFieldId::NewVersionName,
                                            &self.new_version_name_buf,
                                            "Snapshot name (Enter)",
                                            false,
                                            cx,
                                        )))
                                        .child(
                                            div()
                                                .id("btn-save-version")
                                                .px_2()
                                                .py_1()
                                                .rounded_sm()
                                                .bg(rgb(ACCENT_BLUE))
                                                .text_size(px(10.0))
                                                .text_color(rgb(0xffffff))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|app, _, window, cx| {
                                                    app.handle_input_submit(
                                                        InputFieldId::NewVersionName,
                                                        window,
                                                        cx,
                                                    );
                                                }))
                                                .child("+ Save"),
                                        )
                                        .child(
                                            div()
                                                .id("btn-compare-versions-from-edit")
                                                .px_1p5()
                                                .py(px(2.0))
                                                .rounded_sm()
                                                .bg(rgb(0x253858))
                                                .text_size(px(10.0))
                                                .text_color(rgb(0x93c5fd))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|app, _, window, cx| {
                                                    app.open_compare_versions(window, cx);
                                                }))
                                                .child("Compare"),
                                        ),
                                )
                                // Main Edit row: shows when it is the Export/Deliver default and
                                // offers "Set as Default" while another version holds it (PR #167).
                                .when(!cur_edits.versions.is_empty(), |list| {
                                    let main_is_default = cur_edits.default_version_id.is_none();
                                    list.child(
                                        div()
                                            .px_1p5()
                                            .py(px(2.0))
                                            .rounded_sm()
                                            .bg(if main_is_default {
                                                rgb(0x1f2d44)
                                            } else {
                                                rgb(0x1b1b20)
                                            })
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .overflow_hidden()
                                                    .whitespace_nowrap()
                                                    .text_xs()
                                                    .text_color(rgb(TEXT_PRIMARY))
                                                    .child(if main_is_default {
                                                        "★ Main Edit (Default)"
                                                    } else {
                                                        "Main Edit"
                                                    }),
                                            )
                                            .child(if main_is_default {
                                                div()
                                                    .px_1()
                                                    .text_size(px(9.5))
                                                    .text_color(rgb(ACCENT_STAR))
                                                    .child("Def")
                                                    .into_any_element()
                                            } else {
                                                div()
                                                    .id("ver-main-set-default")
                                                    .px_1()
                                                    .rounded_sm()
                                                    .text_size(px(9.5))
                                                    .text_color(rgb(TEXT_MUTED))
                                                    .hover(|s| s.text_color(rgb(ACCENT_STAR)))
                                                    .cursor_pointer()
                                                    .tooltip(make_tooltip(
                                                        "Set Main Edit as the Default version for Export/Deliver",
                                                    ))
                                                    .on_click(cx.listener(|app, _, window, cx| {
                                                        app.update_current_edits(
                                                            |s| {
                                                                s.default_version_id = None;
                                                            },
                                                            true,
                                                            window,
                                                            cx,
                                                        );
                                                        app.status_message =
                                                            "Main Edit is now the default version"
                                                                .to_string();
                                                    }))
                                                    .child("Set as Default")
                                                    .into_any_element()
                                            }),
                                    )
                                })
                                .children(cur_edits.versions.iter().map(|ver| {
                                    let vid = ver.id;
                                    let vname = ver.name.clone();
                                    let vname_msg = vname.clone();
                                    let vname_prom = vname.clone();
                                    let is_default = cur_edits.default_version_id == Some(vid);
                                    div()
                                        .px_1p5()
                                        .py(px(2.0))
                                        .rounded_sm()
                                        .bg(if is_default {
                                            rgb(0x1f2d44)
                                        } else {
                                            rgb(0x1b1b20)
                                        })
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_1()
                                        .child(
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "ver-load-{vid}"
                                                ))))
                                                .flex_1()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .whitespace_nowrap()
                                                .text_xs()
                                                .text_color(rgb(0x93c5fd))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |app, _, window, cx| {
                                                    app.selected_layer_id = None;
                                                    app.update_current_edits(
                                                        |s| {
                                                            s.apply_named_version(vid);
                                                        },
                                                        true,
                                                        window,
                                                        cx,
                                                    );
                                                    app.status_message =
                                                        format!("Loaded snapshot '{vname_msg}'");
                                                }))
                                                .child(if is_default {
                                                    format!("★ {vname}")
                                                } else {
                                                    vname
                                                }),
                                        )
                                        .child(
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "ver-default-{vid}"
                                                ))))
                                                .px_1()
                                                .rounded_sm()
                                                .text_size(px(9.5))
                                                .text_color(if is_default {
                                                    rgb(ACCENT_STAR)
                                                } else {
                                                    rgb(TEXT_MUTED)
                                                })
                                                .hover(|s| s.text_color(rgb(ACCENT_STAR)))
                                                .cursor_pointer()
                                                .tooltip(make_tooltip(if is_default {
                                                    "Default version for Export/Deliver (click to clear)"
                                                } else {
                                                    "Set as Default version for Export/Deliver"
                                                }))
                                                .on_click(cx.listener(move |app, _, window, cx| {
                                                    app.update_current_edits(
                                                        |s| {
                                                            s.default_version_id =
                                                                if s.default_version_id == Some(vid)
                                                                {
                                                                    None
                                                                } else {
                                                                    Some(vid)
                                                                };
                                                        },
                                                        true,
                                                        window,
                                                        cx,
                                                    );
                                                }))
                                                .child(if is_default { "Def" } else { "☆" }),
                                        )
                                        .child(
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "ver-promote-{vid}"
                                                ))))
                                                .px_1()
                                                .rounded_sm()
                                                .text_size(px(9.5))
                                                .text_color(rgb(TEXT_MUTED))
                                                .hover(|s| s.text_color(rgb(TEXT_PRIMARY)))
                                                .cursor_pointer()
                                                .tooltip(make_tooltip(
                                                    "Make Main Edit (promotes version & clears default)",
                                                ))
                                                .on_click(cx.listener(move |app, _, window, cx| {
                                                    app.selected_layer_id = None;
                                                    app.update_current_edits(
                                                        |s| {
                                                            s.promote_version_to_main(vid);
                                                        },
                                                        true,
                                                        window,
                                                        cx,
                                                    );
                                                    app.status_message = format!(
                                                        "Promoted '{vname_prom}' to Main Edit"
                                                    );
                                                }))
                                                .child("Main"),
                                        )
                                        .child(
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "ver-del-{vid}"
                                                ))))
                                                .text_xs()
                                                .text_color(rgb(TEXT_MUTED))
                                                .hover(|s| s.text_color(rgb(0xe5484d)))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |app, _, window, cx| {
                                                    app.update_current_edits(
                                                        |s| {
                                                            s.versions.retain(|v| v.id != vid);
                                                            if s.default_version_id == Some(vid) {
                                                                s.default_version_id = None;
                                                            }
                                                        },
                                                        true,
                                                        window,
                                                        cx,
                                                    );
                                                }))
                                                .child("×"),
                                        )
                                })),
                        )
                    }),
            )
            // Collapsible Develop Presets / Templates Panel
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .id("btn-toggle-dev-presets")
                            .flex()
                            .items_center()
                            .justify_between()
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.show_develop_templates_panel =
                                    !app.show_develop_templates_panel;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(if self.show_develop_templates_panel {
                                                "▾ Presets"
                                            } else {
                                                "▸ Presets"
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child(format!("{} saved", self.develop_templates.len())),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(9.5))
                                    .text_color(rgb(TEXT_MUTED))
                                    .child("⌘T"),
                            ),
                    )
                    .when(self.show_develop_templates_panel, |col| {
                        col.child(
                            div()
                                .p_1p5()
                                .rounded_md()
                                .bg(rgb(0x232329))
                                .border_1()
                                .border_color(rgb(0x34343d))
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .flex()
                                        .gap_1()
                                        .child(div().flex_1().child(self.render_text_box(
                                            InputFieldId::NewDevelopTemplateName,
                                            &self.new_develop_template_name_buf,
                                            "Preset name (Enter)",
                                            false,
                                            cx,
                                        )))
                                        .child(
                                            div()
                                                .id("btn-dev-tpl-crop")
                                                .px_1p5()
                                                .py_1()
                                                .rounded_sm()
                                                .bg(if self.develop_template_include_crop {
                                                    rgb(0x253858)
                                                } else {
                                                    rgb(BG_CARD)
                                                })
                                                .border_1()
                                                .border_color(if self.develop_template_include_crop {
                                                    rgb(ACCENT_BLUE)
                                                } else {
                                                    rgb(BORDER_SUBTLE)
                                                })
                                                .text_size(px(9.5))
                                                .text_color(if self.develop_template_include_crop {
                                                    rgb(0x93c5fd)
                                                } else {
                                                    rgb(TEXT_MUTED)
                                                })
                                                .cursor_pointer()
                                                .tooltip(make_tooltip(
                                                    "Include crop & rotation in saved preset",
                                                ))
                                                .on_click(cx.listener(|app, _, _, cx| {
                                                    app.develop_template_include_crop =
                                                        !app.develop_template_include_crop;
                                                    cx.notify();
                                                }))
                                                .child("Crop"),
                                        )
                                        .child(
                                            div()
                                                .id("btn-save-dev-tpl")
                                                .px_2()
                                                .py_1()
                                                .rounded_sm()
                                                .bg(rgb(ACCENT_BLUE))
                                                .text_size(px(10.0))
                                                .text_color(rgb(0xffffff))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|app, _, window, cx| {
                                                    app.handle_input_submit(
                                                        InputFieldId::NewDevelopTemplateName,
                                                        window,
                                                        cx,
                                                    );
                                                }))
                                                .child("+ Save"),
                                        ),
                                )
                                .when(self.develop_templates.is_empty(), |c| {
                                    c.child(
                                        div()
                                            .text_size(px(10.0))
                                            .text_color(rgb(TEXT_MUTED))
                                            .child("Save current sliders as a reusable preset"),
                                    )
                                })
                                .children(self.develop_templates.iter().enumerate().map(
                                    |(di, dt)| {
                                        let dname = dt.name.clone();
                                        div()
                                            .px_1p5()
                                            .py(px(2.0))
                                            .rounded_sm()
                                            .bg(rgb(0x1b1b20))
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .id(ElementId::Name(SharedString::from(
                                                        format!("dev-tpl-apply-{di}"),
                                                    )))
                                                    .flex_1()
                                                    .min_w_0()
                                                    .overflow_hidden()
                                                    .whitespace_nowrap()
                                                    .text_ellipsis()
                                                    .text_xs()
                                                    .text_color(rgb(0x93c5fd))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(
                                                        move |app, _, window, cx| {
                                                            app.apply_develop_template_by_index(
                                                                di, window, cx,
                                                            );
                                                        },
                                                    ))
                                                    .child(dname),
                                            )
                                            .child(
                                                div()
                                                    .id(ElementId::Name(SharedString::from(
                                                        format!("dev-tpl-del-{di}"),
                                                    )))
                                                    .text_xs()
                                                    .text_color(rgb(TEXT_MUTED))
                                                    .hover(|s| s.text_color(rgb(0xe5484d)))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(
                                                        move |app, _, _, cx| {
                                                            app.delete_develop_template_by_index(
                                                                di, cx,
                                                            );
                                                        },
                                                    ))
                                                    .child("×"),
                                            )
                                    },
                                )),
                        )
                    }),
            )
            // Horizontal Layer Bar right above main edit controls!
            .child(self.render_layer_strip_with_overflow(layer_bar, layer_strip_metrics, cx))
            // Develop features from Photo Agent for Mac this app keeps but can't render yet.
            .when_some(swift_only_notice, |col, notice| {
                col.child(
                    div()
                        .mt(px(2.0))
                        .px(px(6.0))
                        .py(px(3.0))
                        .rounded_sm()
                        .bg(rgb(0x2a2112))
                        .text_size(px(10.5))
                        .text_color(rgb(ACCENT_ORANGE))
                        .child(notice),
                )
            })
            // Body: Global Edit Controls OR Selected Local Layer Controls
            .child(match active_layer {
                None => {
                    // Global Develop sections are built individually, then emitted in the user's
                    // Settings → Develop → Sliders order. Hidden optional controls are skipped and
                    // sections whose optional controls are all hidden disappear; Color and Exposure
                    // always stay for their White Balance / Tint and Exposure controls.
                    let develop_layout = &self.develop_controls;
                    let show = |slider: DevelopSlider| develop_layout.is_slider_visible(slider);
                    let shows =
                        |section: DevelopPanelSection| develop_layout.shows_section(section);

                    // Color section (with WB Presets + B&W toggle)
                    let color_section = div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(section_hdr(
                            "Color",
                            "rst-sec-color",
                            Some(DevelopSection::Color),
                            cx,
                            Box::new(|app, window, cx| {
                                app.update_current_edits(
                                    |s| {
                                        s.temperature = 0.0;
                                        s.tint = 0.0;
                                        s.saturation = 0.0;
                                        s.vibrance = 0.0;
                                        s.density = 0.0;
                                        s.black_and_white = false;
                                    },
                                    true,
                                    window,
                                    cx,
                                );
                            }),
                        ))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(3.0))
                                .py(px(2.0))
                                .children(WhiteBalancePreset::ALL.into_iter().map(|wb| {
                                    let (wt, wi) = wb.temp_tint();
                                    let active = (cur_edits.temperature - wt).abs() < 1.0
                                        && (cur_edits.tint - wi).abs() < 1.0;
                                    let wb_icon = match wb {
                                        WhiteBalancePreset::AsShot => icons::CAMERA,
                                        WhiteBalancePreset::Daylight => icons::HDR_SUN,
                                        WhiteBalancePreset::Cloudy => icons::WB_CLOUD,
                                        WhiteBalancePreset::Shade => icons::WB_SHADE,
                                        WhiteBalancePreset::Tungsten => icons::WB_BULB,
                                        WhiteBalancePreset::Fluorescent => icons::WB_FLUOR,
                                    };
                                    div()
                                        .id(ElementId::Name(SharedString::from(format!("wb-{wb:?}"))))
                                        .flex_1()
                                        .h(px(22.0))
                                        .rounded_sm()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .bg(if active {
                                            rgb(0x253858)
                                        } else {
                                            rgb(0x24242b)
                                        })
                                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                        .tooltip(make_tooltip(format!("White Balance: {}", wb.label())))
                                        .on_click(cx.listener(move |app, _, window, cx| {
                                            app.update_current_edits(
                                                |s| {
                                                    s.temperature = wt;
                                                    s.tint = wi;
                                                },
                                                true,
                                                window,
                                                cx,
                                            );
                                        }))
                                        .child(icons::icon(
                                            wb_icon,
                                            12.0,
                                            if active { 0x93c5fd } else { TEXT_SECONDARY },
                                        ))
                                }))
                                .child(
                                    div()
                                        .id("btn-toggle-bw")
                                        .flex_1()
                                        .h(px(22.0))
                                        .rounded_sm()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .bg(if cur_edits.black_and_white {
                                            rgb(0xe5e7eb)
                                        } else {
                                            rgb(0x24242b)
                                        })
                                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                        .tooltip(make_tooltip("Toggle Black & White"))
                                        .on_click(cx.listener(|app, _, window, cx| {
                                            app.update_current_edits(
                                                |s| s.black_and_white = !s.black_and_white,
                                                true,
                                                window,
                                                cx,
                                            );
                                        }))
                                        .child(icons::icon(
                                            icons::CONTRAST_HALF,
                                            12.0,
                                            if cur_edits.black_and_white { 0x111114 } else { TEXT_SECONDARY },
                                        )),
                                ),
                        )
                        .child(self.render_slider(SliderParam::Temperature, cx))
                        .child(self.render_slider(SliderParam::Tint, cx))
                        .when(show(DevelopSlider::Saturation), |c| {
                            c.child(self.render_slider(SliderParam::Saturation, cx))
                        })
                        .when(show(DevelopSlider::Vibrance), |c| {
                            c.child(self.render_slider(SliderParam::Vibrance, cx))
                        })
                        .when(show(DevelopSlider::Density), |c| {
                            c.child(self.render_slider(SliderParam::Density, cx))
                        })
                        .into_any_element();

                    // Exposure section (with Auto Tone button & Mute Eye right in the header!)
                    let exposure_section = div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child({
                            let exp_muted = self
                                .develop_muted_sections
                                .contains(&DevelopSection::Exposure);
                            div()
                                .mt(px(4.0))
                                .pt(px(3.0))
                                .border_t_1()
                                .border_color(rgb(0x2a2a30))
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(if exp_muted {
                                            rgb(TEXT_MUTED)
                                        } else {
                                            rgb(TEXT_PRIMARY)
                                        })
                                        .child(if exp_muted {
                                            "Exposure (Muted)"
                                        } else {
                                            "Exposure"
                                        }),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .id("mute-sec-exposure")
                                                .size(px(16.0))
                                                .rounded_sm()
                                                .bg(if exp_muted {
                                                    rgb(0x3a2512)
                                                } else {
                                                    rgb(0x1b1b1e)
                                                })
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .hover(|s| s.bg(rgb(0x2b2b32)))
                                                .cursor_pointer()
                                                .tooltip(make_tooltip(if exp_muted {
                                                    "Unmute Exposure section"
                                                } else {
                                                    "Temporarily bypass Exposure section"
                                                }))
                                                .on_click(cx.listener(|app, _, window, cx| {
                                                    app.toggle_develop_section_mute(
                                                        DevelopSection::Exposure,
                                                        window,
                                                        cx,
                                                    );
                                                }))
                                                .child(icons::icon(
                                                    if exp_muted { icons::EYE_OFF } else { icons::EYE },
                                                    10.5,
                                                    if exp_muted { ACCENT_ORANGE } else { TEXT_MUTED },
                                                )),
                                        )
                                        .child(
                                            div()
                                                .id("btn-toggle-agx")
                                                .px_1p5()
                                                .py(px(1.0))
                                                .rounded_sm()
                                                .bg(if cur_edits.tone_mapping == ToneMappingMode::AgX {
                                                    rgb(0x253858)
                                                } else {
                                                    rgb(0x25252c)
                                                })
                                                .hover(|s| s.bg(rgb(0x253858)))
                                                .text_size(px(10.0))
                                                .text_color(if cur_edits.tone_mapping == ToneMappingMode::AgX {
                                                    rgb(0x93c5fd)
                                                } else {
                                                    rgb(TEXT_MUTED)
                                                })
                                                .cursor_pointer()
                                                .tooltip(make_tooltip("AgX Filmic Tone Mapping (smooth highlight rolloff)"))
                                                .on_click(cx.listener(|app, _, window, cx| {
                                                    app.update_current_edits(
                                                        |s| {
                                                            s.tone_mapping =
                                                                if s.tone_mapping == ToneMappingMode::AgX {
                                                                    ToneMappingMode::Standard
                                                                } else {
                                                                    ToneMappingMode::AgX
                                                                };
                                                        },
                                                        true,
                                                        window,
                                                        cx,
                                                    );
                                                }))
                                                .child("AgX"),
                                        )
                                        .child(
                                            div()
                                                .id("btn-auto-tone")
                                                .size(px(19.0))
                                                .rounded_sm()
                                                .bg(rgb(0x25252c))
                                                .hover(|s| s.bg(rgb(0x253858)))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .tooltip(make_tooltip("Auto Tone (A)"))
                                                .on_click(cx.listener(|app, _, window, cx| {
                                                    app.apply_auto_tone(window, cx);
                                                }))
                                                .child(icons::icon(icons::EDIT_SPARK, 11.0, 0x93c5fd)),
                                        )
                                        .child(
                                            div()
                                                .id("btn-vlm-advise")
                                                .h(px(19.0))
                                                .px_1p5()
                                                .rounded_sm()
                                                .bg(if self.vlm_advisor_busy {
                                                    rgb(0x253858)
                                                } else {
                                                    rgb(0x25252c)
                                                })
                                                .hover(|s| s.bg(rgb(0x253858)))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_size(px(9.5))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(rgb(0x93c5fd))
                                                .cursor_pointer()
                                                .tooltip(make_tooltip(
                                                    "AutoDevelopVLMAdvisor: ask local VLM for exposure/WB/tone advice",
                                                ))
                                                .on_click(cx.listener(|app, _, window, cx| {
                                                    app.run_vlm_auto_draft_advisor(window, cx);
                                                }))
                                                .child(if self.vlm_advisor_busy { "…" } else { "VLM" }),
                                        )
                                        .child(
                                            div()
                                                .id("rst-sec-exp")
                                                .size(px(16.0))
                                                .rounded_sm()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .hover(|s| s.bg(rgb(0x2b2b32)))
                                                .cursor_pointer()
                                                .tooltip(make_tooltip("Reset Exposure section"))
                                                .on_click(cx.listener(|app, _, window, cx| {
                                                    app.update_current_edits(
                                                        |s| {
                                                            s.exposure = 0.0;
                                                            s.contrast = 0.0;
                                                            s.highlights = 0.0;
                                                            s.shadows = 0.0;
                                                            s.whites = 0.0;
                                                            s.blacks = 0.0;
                                                            s.highlight_recovery = 0.0;
                                                            s.tone_mapping = ToneMappingMode::Standard;
                                                        },
                                                        true,
                                                        window,
                                                        cx,
                                                    );
                                                }))
                                                .child(icons::icon(
                                                    icons::RESET_ARROW,
                                                    10.5,
                                                    TEXT_MUTED,
                                                )),
                                        ),
                                )
                        })
                        .child(self.render_slider(SliderParam::Exposure, cx))
                        .when(show(DevelopSlider::Contrast), |c| {
                            c.child(self.render_slider(SliderParam::Contrast, cx))
                        })
                        .when(show(DevelopSlider::Highlights), |c| {
                            c.child(self.render_slider(SliderParam::Highlights, cx))
                        })
                        .when(show(DevelopSlider::Shadows), |c| {
                            c.child(self.render_slider(SliderParam::Shadows, cx))
                        })
                        .when(show(DevelopSlider::Whites), |c| {
                            c.child(self.render_slider(SliderParam::Whites, cx))
                        })
                        .when(show(DevelopSlider::Blacks), |c| {
                            c.child(self.render_slider(SliderParam::Blacks, cx))
                        })
                        .child(self.render_slider(SliderParam::HighlightRecovery, cx))
                        // Per-image RAW Decode Profile override (Default / Camera RAW / Linear RAW)
                        .when(
                            self.editing_path
                                .as_ref()
                                .is_some_and(|p| crate::decoder::is_raw_path(p)),
                            |sec| {
                                let cur_prof = cur_edits.raw_decode_profile;
                                let def_label = format!(
                                    "Default ({})",
                                    match self.default_raw_decode_profile {
                                        RawDecodeProfile::Camera => "Cam",
                                        RawDecodeProfile::Linear => "Lin",
                                    }
                                );
                                let prof_pill = |id: &'static str,
                                                 label: String,
                                                 val: Option<RawDecodeProfile>,
                                                 cx: &mut Context<Self>| {
                                    let active = cur_prof == val;
                                    div()
                                        .id(id)
                                        .flex_1()
                                        .py(px(2.0))
                                        .rounded_sm()
                                        .bg(if active {
                                            rgb(0x253858)
                                        } else {
                                            rgb(0x202026)
                                        })
                                        .hover(|s| s.bg(rgb(0x2d3f60)))
                                        .text_size(px(10.0))
                                        .text_color(if active {
                                            rgb(0x93c5fd)
                                        } else {
                                            rgb(TEXT_MUTED)
                                        })
                                        .flex()
                                        .justify_center()
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |app, _, window, cx| {
                                            app.set_per_image_raw_decode_profile(val, window, cx);
                                        }))
                                        .child(label)
                                };
                                sec.child(
                                    div()
                                        .mt(px(3.0))
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .text_size(px(10.0))
                                                .text_color(rgb(TEXT_MUTED))
                                                .child("RAW Decode Profile"),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(3.0))
                                                .child(prof_pill("raw-prof-def", def_label, None, cx))
                                                .child(prof_pill(
                                                    "raw-prof-cam",
                                                    "Camera".to_string(),
                                                    Some(RawDecodeProfile::Camera),
                                                    cx,
                                                ))
                                                .child(prof_pill(
                                                    "raw-prof-lin",
                                                    "Linear".to_string(),
                                                    Some(RawDecodeProfile::Linear),
                                                    cx,
                                                )),
                                        ),
                                )
                            },
                        )
                        .into_any_element();

                    // Detail & Noise Reduction section (Noise Reduction follows the section)
                    let detail_section = shows(DevelopPanelSection::Detail).then(|| {
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(section_hdr(
                                "Detail & Noise Reduction",
                                "rst-sec-detail",
                                Some(DevelopSection::Detail),
                                cx,
                                Box::new(|app, window, cx| {
                                    app.update_current_edits(
                                        |s| {
                                            s.sharpness = 0.0;
                                            s.clarity = 0.0;
                                            s.dehaze = 0.0;
                                            s.luma_noise_reduction = 0.0;
                                            s.chroma_noise_reduction = 0.0;
                                        },
                                        true,
                                        window,
                                        cx,
                                    );
                                }),
                            ))
                            .when(show(DevelopSlider::Sharpness), |c| {
                                c.child(self.render_slider(SliderParam::Sharpness, cx))
                            })
                            .when(show(DevelopSlider::Clarity), |c| {
                                c.child(self.render_slider(SliderParam::Clarity, cx))
                            })
                            .when(show(DevelopSlider::Dehaze), |c| {
                                c.child(self.render_slider(SliderParam::Dehaze, cx))
                            })
                            .child(self.render_slider(SliderParam::LumaNR, cx))
                            .child(self.render_slider(SliderParam::ChromaNR, cx))
                            .into_any_element()
                    });

                    // Tone Curve section
                    let tone_curve_section = shows(DevelopPanelSection::ToneCurve).then(|| {
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(section_hdr(
                                "Tone Curve",
                                "rst-sec-curve",
                                Some(DevelopSection::ToneCurve),
                                cx,
                                Box::new(|app, window, cx| {
                                    app.update_current_edits(
                                        |s| {
                                            s.tone_curve = DEFAULT_TONE_CURVE;
                                            s.tone_curve_r = DEFAULT_TONE_CURVE;
                                            s.tone_curve_g = DEFAULT_TONE_CURVE;
                                            s.tone_curve_b = DEFAULT_TONE_CURVE;
                                        },
                                        true,
                                        window,
                                        cx,
                                    );
                                }),
                            ))
                            .child(self.render_tone_curve_widget(cx))
                            .into_any_element()
                    });

                    // Collapsible HSL / Color Mixer (8 vectorscope-aligned channels)
                    let hsl_section = shows(DevelopPanelSection::Hsl).then(|| {
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .id("toggle-hsl-sec")
                                    .mt(px(4.0))
                                    .pt(px(3.0))
                                    .border_t_1()
                                    .border_color(rgb(0x2a2a30))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.show_hsl_panel = !app.show_hsl_panel;
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child(if self.show_hsl_panel {
                                                "▾ HSL / Color Mixer"
                                            } else {
                                                "▸ HSL / Color Mixer"
                                            }),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(2.0))
                                            .child({
                                                let hsl_muted = self
                                                    .develop_muted_sections
                                                    .contains(&DevelopSection::Hsl);
                                                div()
                                                    .id("mute-sec-hsl")
                                                    .size(px(16.0))
                                                    .rounded_sm()
                                                    .bg(if hsl_muted {
                                                        rgb(0x3a2512)
                                                    } else {
                                                        rgb(0x1b1b1e)
                                                    })
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .hover(|s| s.bg(rgb(0x2b2b32)))
                                                    .cursor_pointer()
                                                    .tooltip(make_tooltip(if hsl_muted {
                                                        "Unmute HSL section"
                                                    } else {
                                                        "Temporarily bypass HSL section"
                                                    }))
                                                    .on_click(cx.listener(|app, _, window, cx| {
                                                        cx.stop_propagation();
                                                        app.toggle_develop_section_mute(
                                                            DevelopSection::Hsl,
                                                            window,
                                                            cx,
                                                        );
                                                    }))
                                                    .child(icons::icon(
                                                        if hsl_muted { icons::EYE_OFF } else { icons::EYE },
                                                        10.5,
                                                        if hsl_muted { ACCENT_ORANGE } else { TEXT_MUTED },
                                                    ))
                                            })
                                            .child(
                                                div()
                                                    .id("rst-sec-hsl")
                                                    .size(px(16.0))
                                                    .rounded_sm()
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .hover(|s| s.bg(rgb(0x2b2b32)))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|app, _, window, cx| {
                                                        cx.stop_propagation();
                                                        app.update_current_edits(
                                                            |s| s.hsl = Default::default(),
                                                            true,
                                                            window,
                                                            cx,
                                                        );
                                                    }))
                                                    .child(icons::icon(icons::RESET_ARROW, 10.5, TEXT_MUTED)),
                                            ),
                                    ),
                            )
                            .when(self.show_hsl_panel, |col| {
                                let ch = self.active_hsl_channel.min(7);
                                col.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .py(px(2.0))
                                        .children((0..8).map(|ci| {
                                            let active = ch == ci;
                                            let has_edit = cur_edits.hsl[ci].hue.abs() > 0.1
                                                || cur_edits.hsl[ci].saturation.abs() > 0.1
                                                || cur_edits.hsl[ci].luminance.abs() > 0.1;
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "hsl-ch-{ci}"
                                                ))))
                                                .size(px(20.0))
                                                .rounded_full()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .border_2()
                                                .border_color(if active {
                                                    rgb(0xffffff)
                                                } else if has_edit {
                                                    rgb(ACCENT_BLUE)
                                                } else {
                                                    rgb(0x1b1b1e)
                                                })
                                                .tooltip(make_tooltip(HSL_CHANNEL_NAMES[ci]))
                                                .on_click(cx.listener(move |app, _, _, cx| {
                                                    app.active_hsl_channel = ci;
                                                    cx.notify();
                                                }))
                                                .child(
                                                    div()
                                                        .size(px(12.0))
                                                        .rounded_full()
                                                        .bg(rgb(HSL_CHANNEL_HEX[ci])),
                                                )
                                        })),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.0))
                                        .text_color(rgb(TEXT_MUTED))
                                        .child(format!("Channel: {}", HSL_CHANNEL_NAMES[ch])),
                                )
                                .child(self.render_slider(SliderParam::HslHue(ch), cx))
                                .child(self.render_slider(SliderParam::HslSat(ch), cx))
                                .child(self.render_slider(SliderParam::HslLum(ch), cx))
                            })
                            .into_any_element()
                    });

                    // Collapsible Film & Optical (Vignette, Grain, Halation, Bloom)
                    let film_section = shows(DevelopPanelSection::FilmEmulation).then(|| {
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .id("toggle-film-sec")
                                    .mt(px(4.0))
                                    .pt(px(3.0))
                                    .border_t_1()
                                    .border_color(rgb(0x2a2a30))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.show_film_panel = !app.show_film_panel;
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child(if self.show_film_panel {
                                                "▾ Film & Optical"
                                            } else {
                                                "▸ Film & Optical"
                                            }),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(2.0))
                                            .child({
                                                let film_muted = self
                                                    .develop_muted_sections
                                                    .contains(&DevelopSection::Film);
                                                div()
                                                    .id("mute-sec-film")
                                                    .size(px(16.0))
                                                    .rounded_sm()
                                                    .bg(if film_muted {
                                                        rgb(0x3a2512)
                                                    } else {
                                                        rgb(0x1b1b1e)
                                                    })
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .hover(|s| s.bg(rgb(0x2b2b32)))
                                                    .cursor_pointer()
                                                    .tooltip(make_tooltip(if film_muted {
                                                        "Unmute Film & Optical section"
                                                    } else {
                                                        "Temporarily bypass Film & Optical section"
                                                    }))
                                                    .on_click(cx.listener(|app, _, window, cx| {
                                                        cx.stop_propagation();
                                                        app.toggle_develop_section_mute(
                                                            DevelopSection::Film,
                                                            window,
                                                            cx,
                                                        );
                                                    }))
                                                    .child(icons::icon(
                                                        if film_muted { icons::EYE_OFF } else { icons::EYE },
                                                        10.5,
                                                        if film_muted { ACCENT_ORANGE } else { TEXT_MUTED },
                                                    ))
                                            })
                                            .child(
                                                div()
                                                    .id("rst-sec-film")
                                                    .size(px(16.0))
                                                    .rounded_sm()
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .hover(|s| s.bg(rgb(0x2b2b32)))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|app, _, window, cx| {
                                                        cx.stop_propagation();
                                                        app.update_current_edits(
                                                            |s| {
                                                                s.vignette_amount = 0.0;
                                                                s.vignette_midpoint = 50.0;
                                                                s.vignette_feather = 50.0;
                                                                s.grain_amount = 0.0;
                                                                s.grain_size = 25.0;
                                                                s.halation = 0.0;
                                                                s.bloom = 0.0;
                                                                s.edge_blur = 0.0;
                                                            },
                                                            true,
                                                            window,
                                                            cx,
                                                        );
                                                    }))
                                                    .child(icons::icon(icons::RESET_ARROW, 10.5, TEXT_MUTED)),
                                            ),
                                    ),
                            )
                            .when(self.show_film_panel, |col| {
                                col.child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .gap(px(3.0))
                                        .mb(px(2.0))
                                        .children(FilmLookPreset::ALL.into_iter().map(|look| {
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "film-look-{look:?}"
                                                ))))
                                                .px_1p5()
                                                .py(px(1.5))
                                                .rounded_sm()
                                                .bg(rgb(BG_CARD))
                                                .border_1()
                                                .border_color(rgb(BORDER_SUBTLE))
                                                .hover(|s| {
                                                    s.bg(rgb(0x253858))
                                                        .border_color(rgb(ACCENT_BLUE))
                                                })
                                                .text_size(px(9.5))
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |app, _, window, cx| {
                                                    app.update_current_edits(
                                                        |s| look.apply(s),
                                                        true,
                                                        window,
                                                        cx,
                                                    );
                                                    app.status_message =
                                                        format!("Applied Film Look: {}", look.label());
                                                }))
                                                .child(look.label())
                                        })),
                                )
                                .when(show(DevelopSlider::Vignette), |c| {
                                    c.child(self.render_slider(SliderParam::VignetteAmount, cx))
                                        .child(self.render_slider(SliderParam::VignetteMidpoint, cx))
                                        .child(self.render_slider(SliderParam::VignetteFeather, cx))
                                })
                                .when(show(DevelopSlider::FilmGrain), |c| {
                                    c.child(self.render_slider(SliderParam::GrainAmount, cx))
                                })
                                .when(show(DevelopSlider::FilmGrainCoarseness), |c| {
                                    c.child(self.render_slider(SliderParam::GrainSize, cx))
                                })
                                .when(show(DevelopSlider::Halation), |c| {
                                    c.child(self.render_slider(SliderParam::Halation, cx))
                                })
                                .when(show(DevelopSlider::Bloom), |c| {
                                    c.child(self.render_slider(SliderParam::Bloom, cx))
                                })
                                .when(show(DevelopSlider::EdgeBlur), |c| {
                                    c.child(self.render_slider(SliderParam::EdgeBlur, cx))
                                })
                            })
                            .into_any_element()
                    });

                    // Collapsible Color Grading / Split Toning (not part of the ordered sections)
                    let split_toning_section = div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .id("toggle-split-sec")
                                .mt(px(4.0))
                                .pt(px(3.0))
                                .border_t_1()
                                .border_color(rgb(0x2a2a30))
                                .flex()
                                .items_center()
                                .justify_between()
                                .cursor_pointer()
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.show_split_tone_panel = !app.show_split_tone_panel;
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .child(if self.show_split_tone_panel {
                                            "▾ Split Toning"
                                        } else {
                                            "▸ Split Toning"
                                        }),
                                )
                                .child(
                                    div()
                                        .id("rst-sec-split")
                                        .size(px(16.0))
                                        .rounded_sm()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .hover(|s| s.bg(rgb(0x2b2b32)))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|app, _, window, cx| {
                                            cx.stop_propagation();
                                            app.update_current_edits(
                                                |s| {
                                                    s.split_shadow_sat = 0.0;
                                                    s.split_highlight_sat = 0.0;
                                                    s.split_balance = 0.0;
                                                },
                                                true,
                                                window,
                                                cx,
                                            );
                                        }))
                                        .child(icons::icon(icons::RESET_ARROW, 10.5, TEXT_MUTED)),
                                ),
                        )
                        .when(self.show_split_tone_panel, |col| {
                            col.child(self.render_slider(SliderParam::SplitShadowHue, cx))
                                .child(self.render_slider(SliderParam::SplitShadowSat, cx))
                                .child(self.render_slider(SliderParam::SplitHighlightHue, cx))
                                .child(self.render_slider(SliderParam::SplitHighlightSat, cx))
                                .child(self.render_slider(SliderParam::SplitBalance, cx))
                        });

                    // Non-destructive Per-Photo Watermark Layers (up to 4, placed relative to crop)
                    let watermarks_section = div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .id("toggle-wm-layers-sec")
                                .mt(px(4.0))
                                .pt(px(3.0))
                                .border_t_1()
                                .border_color(rgb(0x2a2a30))
                                .flex()
                                .items_center()
                                .justify_between()
                                .cursor_pointer()
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.show_watermarks_panel = !app.show_watermarks_panel;
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .child(format!(
                                            "{} Watermarks ({}/4)",
                                            if self.show_watermarks_panel { "▾" } else { "▸" },
                                            cur_edits.watermarks.len()
                                        )),
                                )
                                .child(
                                    div()
                                        .id("btn-add-wm-layer")
                                        .size(px(19.0))
                                        .rounded_sm()
                                        .bg(rgb(0x253858))
                                        .border_1()
                                        .border_color(rgb(ACCENT_BLUE))
                                        .hover(|s| s.bg(rgb(0x2f4972)))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .tooltip(make_tooltip("Add non-destructive text or PNG watermark layer (up to 4)"))
                                        .on_click(cx.listener(|app, _, window, cx| {
                                            cx.stop_propagation();
                                            app.add_watermark_layer(window, cx);
                                        }))
                                        .child(icons::icon(icons::PLUS_SMALL, 11.0, 0x93c5fd)),
                                ),
                        )
                        .when(self.show_watermarks_panel, |col| {
                            let sel_wm_id = self
                                .selected_wm_layer_id
                                .filter(|id| cur_edits.watermarks.iter().any(|w| w.id == *id))
                                .or_else(|| cur_edits.watermarks.first().map(|w| w.id));
                            let sel_wm = sel_wm_id.and_then(|id| {
                                cur_edits.watermarks.iter().find(|w| w.id == id).cloned()
                            });
                            col.when(cur_edits.watermarks.is_empty(), |c| {
                                c.child(
                                    div()
                                        .text_size(px(10.0))
                                        .text_color(rgb(TEXT_MUTED))
                                        .child("None"),
                                )
                            })
                            .when(!cur_edits.watermarks.is_empty(), |c| {
                                c.child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .gap(px(3.0))
                                        .children(cur_edits.watermarks.iter().map(|wm| {
                                            let wid = wm.id;
                                            let active = sel_wm_id == Some(wid);
                                            let wm_txt = wm.text.clone();
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "wm-chip-{wid}"
                                                ))))
                                                .px_1p5()
                                                .py(px(1.5))
                                                .rounded_sm()
                                                .bg(if active { rgb(0x253858) } else { rgb(BG_CARD) })
                                                .border_1()
                                                .border_color(if active {
                                                    rgb(ACCENT_BLUE)
                                                } else {
                                                    rgb(BORDER_SUBTLE)
                                                })
                                                .text_size(px(9.5))
                                                .text_color(if wm.enabled {
                                                    rgb(TEXT_PRIMARY)
                                                } else {
                                                    rgb(TEXT_MUTED)
                                                })
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |app, _, _, cx| {
                                                    app.selected_wm_layer_id = Some(wid);
                                                    app.wm_layer_text_buf.set_value(wm_txt.clone());
                                                    cx.notify();
                                                }))
                                                .child(wm.name.clone())
                                        })),
                                )
                            })
                            .when_some(sel_wm, |c, wm| {
                                let wid = wm.id;
                                let logo_label = wm
                                    .image_path
                                    .as_deref()
                                    .and_then(|p| Path::new(p).file_name())
                                    .and_then(|s| s.to_str())
                                    .map(str::to_string);
                                c.child(
                                    div()
                                        .p_2()
                                        .rounded_md()
                                        .bg(rgb(0x232329))
                                        .border_1()
                                        .border_color(rgb(0x32323b))
                                        .flex()
                                        .flex_col()
                                        .gap(px(4.0))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .child(
                                                    div()
                                                        .id("btn-wm-layer-vis")
                                                        .size(px(22.0))
                                                        .rounded_sm()
                                                        .bg(if wm.enabled {
                                                            rgb(0x1f3b2c)
                                                        } else {
                                                            rgb(BG_CARD)
                                                        })
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .cursor_pointer()
                                                        .tooltip(make_tooltip(if wm.enabled {
                                                            "Hide watermark"
                                                        } else {
                                                            "Show watermark"
                                                        }))
                                                        .on_click(cx.listener(move |app, _, window, cx| {
                                                            app.update_current_edits(
                                                                |s| {
                                                                    if let Some(w) = s
                                                                        .watermarks
                                                                        .iter_mut()
                                                                        .find(|w| w.id == wid)
                                                                    {
                                                                        w.enabled = !w.enabled;
                                                                    }
                                                                },
                                                                true,
                                                                window,
                                                                cx,
                                                            );
                                                        }))
                                                        .child(icons::icon(
                                                            if wm.enabled { icons::EYE } else { icons::EYE_OFF },
                                                            12.0,
                                                            if wm.enabled { 0x86efac } else { TEXT_MUTED },
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .id("btn-wm-layer-del")
                                                        .size(px(22.0))
                                                        .rounded_sm()
                                                        .bg(rgb(0x3b1d20))
                                                        .hover(|s| s.bg(rgb(0x522128)))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .cursor_pointer()
                                                        .tooltip(make_tooltip("Remove watermark layer"))
                                                        .on_click(cx.listener(move |app, _, window, cx| {
                                                            app.update_current_edits(
                                                                |s| {
                                                                    s.watermarks.retain(|w| w.id != wid);
                                                                },
                                                                true,
                                                                window,
                                                                cx,
                                                            );
                                                            app.selected_wm_layer_id = None;
                                                        }))
                                                        .child(icons::icon(icons::TRASH, 11.5, 0xfca5a5)),
                                                ),
                                        )
                                        .child(self.render_text_box(
                                            InputFieldId::WatermarkLayerText,
                                            &self.wm_layer_text_buf,
                                            "Watermark text...",
                                            false,
                                            cx,
                                        ))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .id("btn-wm-layer-logo")
                                                        .flex_1()
                                                        .px_1p5()
                                                        .py(px(1.5))
                                                        .rounded_sm()
                                                        .bg(rgb(BG_CARD))
                                                        .border_1()
                                                        .border_color(rgb(BORDER_SUBTLE))
                                                        .text_size(px(9.5))
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .overflow_hidden()
                                                        .whitespace_nowrap()
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(move |app, _, window, cx| {
                                                            app.pick_watermark_layer_logo(wid, window, cx);
                                                        }))
                                                        .child(match logo_label {
                                                            Some(ref f) => format!("PNG: {f}"),
                                                            None => "Pick PNG Logo...".to_string(),
                                                        }),
                                                )
                                                .when(wm.image_path.is_some(), |r| {
                                                    r.child(
                                                        div()
                                                            .id("btn-wm-layer-clear-logo")
                                                            .px_1p5()
                                                            .py(px(1.5))
                                                            .rounded_sm()
                                                            .bg(rgb(BG_CARD))
                                                            .text_size(px(9.5))
                                                            .text_color(rgb(TEXT_MUTED))
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(move |app, _, window, cx| {
                                                                app.update_current_edits(
                                                                    |s| {
                                                                        if let Some(w) = s
                                                                            .watermarks
                                                                            .iter_mut()
                                                                            .find(|w| w.id == wid)
                                                                        {
                                                                            w.image_path = None;
                                                                        }
                                                                    },
                                                                    true,
                                                                    window,
                                                                    cx,
                                                                );
                                                            }))
                                                            .child("✕"),
                                                    )
                                                }),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_wrap()
                                                .gap(px(2.0))
                                                .children(WatermarkLayerPos::ALL.into_iter().map(|pos| {
                                                    let active = wm.position == pos;
                                                    div()
                                                        .id(ElementId::Name(SharedString::from(format!(
                                                            "wml-pos-{pos:?}"
                                                        ))))
                                                        .min_w(px(46.0))
                                                        .flex_1()
                                                        .py(px(1.5))
                                                        .rounded_sm()
                                                        .flex()
                                                        .justify_center()
                                                        .text_size(px(9.0))
                                                        .cursor_pointer()
                                                        .bg(if active { rgb(0x253858) } else { rgb(BG_CARD) })
                                                        .border_1()
                                                        .border_color(if active {
                                                            rgb(ACCENT_BLUE)
                                                        } else {
                                                            rgb(BORDER_SUBTLE)
                                                        })
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .on_click(cx.listener(move |app, _, window, cx| {
                                                            app.update_current_edits(
                                                                |s| {
                                                                    if let Some(w) = s
                                                                        .watermarks
                                                                        .iter_mut()
                                                                        .find(|w| w.id == wid)
                                                                    {
                                                                        w.position = pos;
                                                                    }
                                                                },
                                                                true,
                                                                window,
                                                                cx,
                                                            );
                                                        }))
                                                        .child(pos.label())
                                                })),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(3.0))
                                                .child(div().text_size(px(9.0)).text_color(rgb(TEXT_MUTED)).child("Op"))
                                                .children([0.30f32, 0.55, 0.75, 0.95].into_iter().map(|op| {
                                                    let pct = (op * 100.0).round() as u32;
                                                    let active = (wm.opacity - op).abs() < 0.08;
                                                    div()
                                                        .id(ElementId::Name(SharedString::from(format!("wml-op-{pct}"))))
                                                        .flex_1()
                                                        .py(px(1.0))
                                                        .rounded_sm()
                                                        .flex()
                                                        .justify_center()
                                                        .text_size(px(9.0))
                                                        .cursor_pointer()
                                                        .bg(if active { rgb(0x253858) } else { rgb(BG_CARD) })
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .on_click(cx.listener(move |app, _, window, cx| {
                                                            app.update_current_edits(
                                                                |s| {
                                                                    if let Some(w) = s
                                                                        .watermarks
                                                                        .iter_mut()
                                                                        .find(|w| w.id == wid)
                                                                    {
                                                                        w.opacity = op;
                                                                    }
                                                                },
                                                                true,
                                                                window,
                                                                cx,
                                                            );
                                                        }))
                                                        .child(format!("{pct}%"))
                                                })),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(3.0))
                                                .child(div().text_size(px(9.0)).text_color(rgb(TEXT_MUTED)).child("Sz"))
                                                .children([0.12f32, 0.18, 0.28, 0.40].into_iter().map(|sc| {
                                                    let pct = (sc * 100.0).round() as u32;
                                                    let active = (wm.scale - sc).abs() < 0.04;
                                                    div()
                                                        .id(ElementId::Name(SharedString::from(format!("wml-sc-{pct}"))))
                                                        .flex_1()
                                                        .py(px(1.0))
                                                        .rounded_sm()
                                                        .flex()
                                                        .justify_center()
                                                        .text_size(px(9.0))
                                                        .cursor_pointer()
                                                        .bg(if active { rgb(0x253858) } else { rgb(BG_CARD) })
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .on_click(cx.listener(move |app, _, window, cx| {
                                                            app.update_current_edits(
                                                                |s| {
                                                                    if let Some(w) = s
                                                                        .watermarks
                                                                        .iter_mut()
                                                                        .find(|w| w.id == wid)
                                                                    {
                                                                        w.scale = sc;
                                                                    }
                                                                },
                                                                true,
                                                                window,
                                                                cx,
                                                            );
                                                        }))
                                                        .child(format!("{pct}%"))
                                                })),
                                        ),
                                )
                            })
                        });

                    // The Global anonymizer has no controls in this port (anonymizers are mask
                    // layers), so `DevelopPanelSection::Anonymizer` contributes nothing here.
                    let mut global_sections = vec![
                        (DevelopPanelSection::Color, Some(color_section)),
                        (DevelopPanelSection::Exposure, Some(exposure_section)),
                        (DevelopPanelSection::Detail, detail_section),
                        (DevelopPanelSection::ToneCurve, tone_curve_section),
                        (DevelopPanelSection::Hsl, hsl_section),
                        (DevelopPanelSection::FilmEmulation, film_section),
                    ];
                    global_sections.sort_by_key(|(section, _)| {
                        develop_layout
                            .section_order
                            .iter()
                            .position(|s| s == section)
                            .unwrap_or(usize::MAX)
                    });
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .children(global_sections.into_iter().filter_map(|(_, section)| section))
                        .child(split_toning_section)
                        .child(watermarks_section)
                        .into_any_element()
                }
                Some(layer) => {
                    let lid = layer.id;
                    let is_brush = layer.kind == MaskKind::Brush;
                    let is_enabled = layer.enabled;
                    let is_inverted = layer.inverted;
                    let anon_on = layer.anonymizer_enabled;
                    let anon_blur = layer.anon_blur;
                    let anon_mosaic = layer.anon_mosaic;
                    let anon_blackout = layer.anon_blackout;
                    let anon_mosaic_shape = layer.anon_mosaic_shape;
                    let overlay_tip: &'static str = match self.mask_overlay_style {
                        MaskOverlayStyle::RubyRed => {
                            "Toggle Mask Overlay (O) • Style: Ruby Red (Shift+O to cycle)"
                        }
                        MaskOverlayStyle::Green => {
                            "Toggle Mask Overlay (O) • Style: Green (Shift+O to cycle)"
                        }
                        MaskOverlayStyle::White => {
                            "Toggle Mask Overlay (O) • Style: White (Shift+O to cycle)"
                        }
                        MaskOverlayStyle::AlphaMatte => {
                            "Toggle Mask Overlay (O) • Style: B&W Matte (Shift+O to cycle)"
                        }
                    };

                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        // Layer Utility Strip: Visibility Eye | Mask Overlay | Invert | Delete Trash
                        .child(
                            div()
                                .py(px(2.0))
                                .border_t_1()
                                .border_b_1()
                                .border_color(rgb(0x2a2a30))
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(4.0))
                                        .child(hdr_icon(
                                            "lyr-toggle-vis",
                                            if is_enabled {
                                                icons::EYE
                                            } else {
                                                icons::EYE_OFF
                                            },
                                            if is_enabled {
                                                "Hide Layer"
                                            } else {
                                                "Show Layer"
                                            },
                                            is_enabled,
                                            cx,
                                            Box::new(move |app, window, cx| {
                                                app.update_current_edits(
                                                    |s| {
                                                        if let Some(l) =
                                                            s.layers.iter_mut().find(|l| l.id == lid)
                                                        {
                                                            l.enabled = !l.enabled;
                                                        }
                                                    },
                                                    true,
                                                    window,
                                                    cx,
                                                );
                                            }),
                                        ))
                                        .child(hdr_icon(
                                            "lyr-toggle-overlay",
                                            icons::MASK_OVERLAY,
                                            overlay_tip,
                                            self.show_mask_overlay,
                                            cx,
                                            Box::new(|app, window, cx| {
                                                app.show_mask_overlay = !app.show_mask_overlay;
                                                app.reprocess_preview(window, cx);
                                            }),
                                        ))
                                        .child(hdr_icon(
                                            "lyr-toggle-invert",
                                            icons::INVERT_MASK,
                                            "Invert Mask",
                                            is_inverted,
                                            cx,
                                            Box::new(move |app, window, cx| {
                                                app.update_current_edits(
                                                    |s| {
                                                        if let Some(l) =
                                                            s.layers.iter_mut().find(|l| l.id == lid)
                                                        {
                                                            l.inverted = !l.inverted;
                                                        }
                                                    },
                                                    true,
                                                    window,
                                                    cx,
                                                );
                                            }),
                                        )),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .id("lyr-move-left")
                                                .size(px(20.0))
                                                .rounded_sm()
                                                .hover(|s| s.bg(rgb(0x2b2b32)))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .tooltip(make_tooltip("Move Layer Earlier"))
                                                .on_click(cx.listener(|app, _, window, cx| {
                                                    app.move_selected_layer(-1, window, cx);
                                                }))
                                                .child(icons::icon(icons::CHEVRON_LEFT, 11.0, TEXT_SECONDARY)),
                                        )
                                        .child(
                                            div()
                                                .id("lyr-move-right")
                                                .size(px(20.0))
                                                .rounded_sm()
                                                .hover(|s| s.bg(rgb(0x2b2b32)))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .tooltip(make_tooltip("Move Layer Later"))
                                                .on_click(cx.listener(|app, _, window, cx| {
                                                    app.move_selected_layer(1, window, cx);
                                                }))
                                                .child(icons::icon(icons::CHEVRON_RIGHT, 11.0, TEXT_SECONDARY)),
                                        )
                                        .child(
                                            div()
                                                .id("lyr-duplicate")
                                                .size(px(20.0))
                                                .rounded_sm()
                                                .hover(|s| s.bg(rgb(0x2b2b32)))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .tooltip(make_tooltip("Duplicate Layer"))
                                                .on_click(cx.listener(|app, _, window, cx| {
                                                    app.duplicate_selected_layer(window, cx);
                                                }))
                                                .child(icons::icon(icons::MERGE_TABS, 11.5, 0x93c5fd)),
                                        )
                                        .child(hdr_icon(
                                            "lyr-delete",
                                            icons::TRASH,
                                            "Delete Layer",
                                            false,
                                            cx,
                                            Box::new(|app, window, cx| {
                                                app.delete_selected_layer(window, cx);
                                            }),
                                        )),
                                ),
                        )
                        // Brush or Shape Tool Card (matching Screenshot 2!)
                        .child(if is_brush {
                            div()
                                .p_2()
                                .rounded_md()
                                .bg(rgb(0x232329))
                                .border_1()
                                .border_color(rgb(0x32323b))
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_1()
                                                .child(icons::icon(icons::BRUSH, 12.0, TEXT_PRIMARY))
                                                .child(
                                                    div()
                                                        .text_size(px(11.0))
                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .child("Brush"),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id("btn-brush-painting")
                                                .size(px(22.0))
                                                .rounded_sm()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .bg(if self.brush_painting {
                                                    rgb(ACCENT_BLUE)
                                                } else {
                                                    rgb(0x303038)
                                                })
                                                .tooltip(make_tooltip(
                                                    "Toggle Brush Painting (Drag to paint • X = Add/Erase • Esc = exit)",
                                                ))
                                                .on_click(cx.listener(|app, _, _, cx| {
                                                    app.brush_painting = !app.brush_painting;
                                                    if app.brush_painting {
                                                        app.reset_zoom_pan();
                                                    }
                                                    cx.notify();
                                                }))
                                                .child(icons::icon(icons::BRUSH, 12.0, 0xffffff)),
                                        ),
                                )
                                // Add | Erase | Clear icon strip
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(4.0))
                                        .child(
                                            div()
                                                .id("btn-brush-add")
                                                .size(px(22.0))
                                                .rounded_sm()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .bg(if !self.brush_erase {
                                                    rgb(ACCENT_BLUE)
                                                } else {
                                                    rgb(0x2d2d35)
                                                })
                                                .tooltip(make_tooltip("Brush Add to Mask (X)"))
                                                .on_click(cx.listener(|app, _, _, cx| {
                                                    app.brush_erase = false;
                                                    cx.notify();
                                                }))
                                                .child(icons::icon(icons::PLUS_SMALL, 12.0, 0xffffff)),
                                        )
                                        .child(
                                            div()
                                                .id("btn-brush-erase")
                                                .size(px(22.0))
                                                .rounded_sm()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .bg(if self.brush_erase {
                                                    rgb(ACCENT_BLUE)
                                                } else {
                                                    rgb(0x2d2d35)
                                                })
                                                .tooltip(make_tooltip("Brush Erase from Mask (X)"))
                                                .on_click(cx.listener(|app, _, _, cx| {
                                                    app.brush_erase = true;
                                                    cx.notify();
                                                }))
                                                .child(icons::icon(icons::ERASER, 12.0, 0xffffff)),
                                        )
                                        .child(
                                            div()
                                                .id("btn-brush-clear")
                                                .ml_auto()
                                                .size(px(22.0))
                                                .rounded_sm()
                                                .hover(|s| s.bg(rgb(0x3b1d20)))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .tooltip(make_tooltip("Clear all brush strokes"))
                                                .on_click(cx.listener(move |app, _, window, cx| {
                                                    app.update_current_edits(
                                                        |s| {
                                                            if let Some(l) = s
                                                                .layers
                                                                .iter_mut()
                                                                .find(|l| l.id == lid)
                                                            {
                                                                l.dabs.clear();
                                                            }
                                                        },
                                                        true,
                                                        window,
                                                        cx,
                                                    );
                                                }))
                                                .child(icons::icon(icons::RESET_ARROW, 11.5, TEXT_MUTED)),
                                        ),
                                )
                                .child(self.render_slider(SliderParam::BrushSize, cx))
                                .child(self.render_slider(SliderParam::BrushHardness, cx))
                                .child(self.render_slider(SliderParam::BrushFlow, cx))
                                .into_any_element()
                        } else {
                            div()
                                .p_2()
                                .rounded_md()
                                .bg(rgb(0x232329))
                                .border_1()
                                .border_color(rgb(0x32323b))
                                .flex()
                                .flex_col()
                                .gap(px(3.0))
                                .child(
                                    div()
                                        .id("lyr-kind-hdr")
                                        .text_size(px(11.0))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .tooltip(make_tooltip(match layer.kind {
                                            MaskKind::Global => {
                                                "Full-frame reorderable adjustment layer. Adjust Opacity & sliders below."
                                            }
                                            MaskKind::Lut => {
                                                "Applies Adobe .cube LUT in sRGB space. Use Opacity below for LUT strength."
                                            }
                                            _ => "Drag on the image to position & resize mask.",
                                        }))
                                        .child(match layer.kind {
                                            MaskKind::Global => "Extra Global Layer".to_string(),
                                            MaskKind::Lut => "3D / 1D .cube LUT Layer".to_string(),
                                            _ => format!("{} Mask", layer.kind.default_prefix()),
                                        }),
                                )
                                .when(layer.kind == MaskKind::AiMask, |card| {
                                    let active_target = layer
                                        .ai_target
                                        .unwrap_or(crate::ai_masking::AiMaskTarget::Object);
                                    let active_size = layer.ai_selection_size;
                                    let pt_count = layer.ai_points.len();
                                    let has_box = layer.ai_box.is_some();
                                    let refine_on = self.brush_painting;
                                    let subtract_mode = self.ai_mask_point_subtract_mode;
                                    let busy = self.ai_mask_busy;
                                    let bp = layer.ai_black_point;
                                    let wp = layer.ai_white_point;
                                    let blur = layer.ai_blur_radius;
                                    let model_status =
                                        crate::ai_masking::AiMaskModelStatus::probe();
                                    let downloadable_kind =
                                        model_status.downloadable_kind_for_target(active_target);
                                    let downloading_kind = downloadable_kind
                                        .filter(|&k| self.ai_mask_downloads.is_pending(k));
                                    let status_caption: SharedString = match downloading_kind {
                                        Some(k) => {
                                            format!("Downloading {}…", k.spec().model_title).into()
                                        }
                                        None => model_status
                                            .caption_for_target(active_target)
                                            .into(),
                                    };
                                    let is_interactive = !active_target.is_one_click();

                                    card.child(
                                        // One-click row: Subject | Sky | Background
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(3.0))
                                            .children(
                                                crate::ai_masking::AiMaskTarget::ONE_CLICK_CASES
                                                    .into_iter()
                                                    .map(|t| {
                                                        let active = active_target == t;
                                                        div()
                                                            .id(ElementId::Name(
                                                                SharedString::from(format!(
                                                                    "btn-ai-target-{t:?}"
                                                                )),
                                                            ))
                                                            .flex_1()
                                                            .py(px(2.5))
                                                            .rounded_sm()
                                                            .bg(if active {
                                                                rgb(ACCENT_BLUE)
                                                            } else {
                                                                rgb(0x25252c)
                                                            })
                                                            .hover(|s| {
                                                                s.bg(if active {
                                                                    rgb(ACCENT_BLUE)
                                                                } else {
                                                                    rgb(0x30303a)
                                                                })
                                                            })
                                                            .text_size(px(10.0))
                                                            .font_weight(gpui::FontWeight::MEDIUM)
                                                            .text_color(rgb(0xffffff))
                                                            .flex()
                                                            .justify_center()
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(
                                                                move |app, _, window, cx| {
                                                                    if !app.ai_mask_busy {
                                                                        app.switch_ai_mask_target(
                                                                            lid, t, window, cx,
                                                                        );
                                                                    }
                                                                },
                                                            ))
                                                            .child(t.label())
                                                    }),
                                            ),
                                    )
                                    .child(
                                        // Interactive row: Object | Person
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(3.0))
                                            .children(
                                                crate::ai_masking::AiMaskTarget::INTERACTIVE_CASES
                                                    .into_iter()
                                                    .map(|t| {
                                                        let active = active_target == t
                                                            || (t
                                                                == crate::ai_masking::AiMaskTarget::Object
                                                                && active_target
                                                                    == crate::ai_masking::AiMaskTarget::PointPrompt);
                                                        div()
                                                            .id(ElementId::Name(
                                                                SharedString::from(format!(
                                                                    "btn-ai-target-{t:?}"
                                                                )),
                                                            ))
                                                            .flex_1()
                                                            .py(px(2.5))
                                                            .rounded_sm()
                                                            .bg(if active {
                                                                rgb(ACCENT_BLUE)
                                                            } else {
                                                                rgb(0x25252c)
                                                            })
                                                            .hover(|s| {
                                                                s.bg(if active {
                                                                    rgb(ACCENT_BLUE)
                                                                } else {
                                                                    rgb(0x30303a)
                                                                })
                                                            })
                                                            .text_size(px(10.0))
                                                            .font_weight(gpui::FontWeight::MEDIUM)
                                                            .text_color(rgb(0xffffff))
                                                            .flex()
                                                            .justify_center()
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(
                                                                move |app, _, window, cx| {
                                                                    if !app.ai_mask_busy {
                                                                        app.switch_ai_mask_target(
                                                                            lid, t, window, cx,
                                                                        );
                                                                    }
                                                                },
                                                            ))
                                                            .child(t.label())
                                                    }),
                                            ),
                                    )
                                    .when(is_interactive, |col| {
                                        col.child(
                                            // SAM 2.1 proposal size picker: Auto | Small | Medium | Large
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(2.0))
                                                .child(
                                                    div()
                                                        .text_size(px(9.5))
                                                        .text_color(rgb(TEXT_MUTED))
                                                        .mr_1()
                                                        .child("Size"),
                                                )
                                                .children(
                                                    crate::ai_masking::AiMaskSelectionSize::ALL
                                                        .into_iter()
                                                        .map(|sz| {
                                                            let active = active_size == sz;
                                                            div()
                                                                .id(ElementId::Name(
                                                                    SharedString::from(format!(
                                                                        "btn-ai-size-{sz:?}"
                                                                    )),
                                                                ))
                                                                .flex_1()
                                                                .py(px(1.5))
                                                                .rounded_sm()
                                                                .bg(if active {
                                                                    rgb(ACCENT_BLUE)
                                                                } else {
                                                                    rgb(0x23232a)
                                                                })
                                                                .text_size(px(9.5))
                                                                .text_color(if active {
                                                                    rgb(0xffffff)
                                                                } else {
                                                                    rgb(TEXT_SECONDARY)
                                                                })
                                                                .flex()
                                                                .justify_center()
                                                                .cursor_pointer()
                                                                .on_click(cx.listener(
                                                                    move |app, _, window, cx| {
                                                                        if !app.ai_mask_busy {
                                                                            app.set_ai_mask_selection_size(
                                                                                lid, sz, window, cx,
                                                                            );
                                                                        }
                                                                    },
                                                                ))
                                                                .child(sz.label())
                                                        }),
                                                ),
                                        )
                                        .child(
                                            // Click Add / Subtract mode + Clear prompts
                                            div()
                                                .flex()
                                                .flex_wrap()
                                                .items_center()
                                                .gap(px(3.0))
                                                .child(
                                                    div()
                                                        .id("btn-ai-pt-add")
                                                        .px_2()
                                                        .py(px(1.5))
                                                        .rounded_sm()
                                                        .bg(if !subtract_mode && !refine_on {
                                                            rgb(0x166534)
                                                        } else {
                                                            rgb(0x25252c)
                                                        })
                                                        .text_size(px(9.5))
                                                        .text_color(rgb(0xffffff))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(|app, _, _, cx| {
                                                            app.brush_painting = false;
                                                            app.ai_mask_point_subtract_mode = false;
                                                            cx.notify();
                                                        }))
                                                        .child("+ Add"),
                                                )
                                                .child(
                                                    div()
                                                        .id("btn-ai-pt-sub")
                                                        .px_2()
                                                        .py(px(1.5))
                                                        .rounded_sm()
                                                        .bg(if subtract_mode && !refine_on {
                                                            rgb(0x991b1b)
                                                        } else {
                                                            rgb(0x25252c)
                                                        })
                                                        .text_size(px(9.5))
                                                        .text_color(rgb(0xffffff))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(|app, _, _, cx| {
                                                            app.brush_painting = false;
                                                            app.ai_mask_point_subtract_mode = true;
                                                            cx.notify();
                                                        }))
                                                        .child("− Subtract"),
                                                )
                                                .when(pt_count > 0 || has_box, |row| {
                                                    row.child(
                                                        div()
                                                            .id("btn-ai-clear-pts")
                                                            .ml_auto()
                                                            .px_2()
                                                            .py(px(1.5))
                                                            .rounded_sm()
                                                            .bg(rgb(0x2c2428))
                                                            .text_size(px(9.5))
                                                            .text_color(rgb(0xfca5a5))
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(
                                                                move |app, _, window, cx| {
                                                                    app.update_current_edits(
                                                                        |s| {
                                                                            if let Some(l) = s
                                                                                .layers
                                                                                .iter_mut()
                                                                                .find(|l| {
                                                                                    l.id == lid
                                                                                })
                                                                            {
                                                                                l.ai_points.clear();
                                                                                l.ai_box = None;
                                                                                l.ai_mask = None;
                                                                            }
                                                                        },
                                                                        true,
                                                                        window,
                                                                        cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child(match (pt_count > 0, has_box) {
                                                                (true, true) => format!(
                                                                    "Clear Box + {pt_count} pt"
                                                                ),
                                                                (true, false) => {
                                                                    format!("Clear {pt_count} pt")
                                                                }
                                                                (false, true) => {
                                                                    "Clear Box".to_string()
                                                                }
                                                                _ => "Clear".to_string(),
                                                            }),
                                                    )
                                                }),
                                        )
                                    })
                                    .child(
                                        // Matte refinement: Black Point, White Point, Blur
                                        div()
                                            .pt(px(3.0))
                                            .border_t_1()
                                            .border_color(rgb(0x2b2b34))
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.0))
                                            .child({
                                                let bp_pct = (bp * 100.0).round() as i32;
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .text_size(px(9.5))
                                                    .text_color(rgb(TEXT_SECONDARY))
                                                    .child(format!("Black point: {bp_pct}%"))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(2.0))
                                                            .child(
                                                                div()
                                                                    .id("btn-ai-bp-dec")
                                                                    .px_1p5()
                                                                    .rounded_sm()
                                                                    .bg(rgb(0x25252c))
                                                                    .cursor_pointer()
                                                                    .on_click(cx.listener(
                                                                        move |app, _, window, cx| {
                                                                            app.update_current_edits(
                                                                                |s| {
                                                                                    if let Some(l) = s.layers.iter_mut().find(|l| l.id == lid) {
                                                                                        l.ai_black_point = (l.ai_black_point - 0.05).clamp(0.0, (l.ai_white_point - 0.01).max(0.0));
                                                                                    }
                                                                                },
                                                                                true,
                                                                                window,
                                                                                cx,
                                                                            );
                                                                        },
                                                                    ))
                                                                    .child("−"),
                                                            )
                                                            .child(
                                                                div()
                                                                    .id("btn-ai-bp-inc")
                                                                    .px_1p5()
                                                                    .rounded_sm()
                                                                    .bg(rgb(0x25252c))
                                                                    .cursor_pointer()
                                                                    .on_click(cx.listener(
                                                                        move |app, _, window, cx| {
                                                                            app.update_current_edits(
                                                                                |s| {
                                                                                    if let Some(l) = s.layers.iter_mut().find(|l| l.id == lid) {
                                                                                        l.ai_black_point = (l.ai_black_point + 0.05).clamp(0.0, (l.ai_white_point - 0.01).max(0.0));
                                                                                    }
                                                                                },
                                                                                true,
                                                                                window,
                                                                                cx,
                                                                            );
                                                                        },
                                                                    ))
                                                                    .child("+"),
                                                            ),
                                                    )
                                            })
                                            .child({
                                                let wp_pct = (wp * 100.0).round() as i32;
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .text_size(px(9.5))
                                                    .text_color(rgb(TEXT_SECONDARY))
                                                    .child(format!("White point: {wp_pct}%"))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(2.0))
                                                            .child(
                                                                div()
                                                                    .id("btn-ai-wp-dec")
                                                                    .px_1p5()
                                                                    .rounded_sm()
                                                                    .bg(rgb(0x25252c))
                                                                    .cursor_pointer()
                                                                    .on_click(cx.listener(
                                                                        move |app, _, window, cx| {
                                                                            app.update_current_edits(
                                                                                |s| {
                                                                                    if let Some(l) = s.layers.iter_mut().find(|l| l.id == lid) {
                                                                                        l.ai_white_point = (l.ai_white_point - 0.05).clamp((l.ai_black_point + 0.01).min(1.0), 1.0);
                                                                                    }
                                                                                },
                                                                                true,
                                                                                window,
                                                                                cx,
                                                                            );
                                                                        },
                                                                    ))
                                                                    .child("−"),
                                                            )
                                                            .child(
                                                                div()
                                                                    .id("btn-ai-wp-inc")
                                                                    .px_1p5()
                                                                    .rounded_sm()
                                                                    .bg(rgb(0x25252c))
                                                                    .cursor_pointer()
                                                                    .on_click(cx.listener(
                                                                        move |app, _, window, cx| {
                                                                            app.update_current_edits(
                                                                                |s| {
                                                                                    if let Some(l) = s.layers.iter_mut().find(|l| l.id == lid) {
                                                                                        l.ai_white_point = (l.ai_white_point + 0.05).clamp((l.ai_black_point + 0.01).min(1.0), 1.0);
                                                                                    }
                                                                                },
                                                                                true,
                                                                                window,
                                                                                cx,
                                                                            );
                                                                        },
                                                                    ))
                                                                    .child("+"),
                                                            ),
                                                    )
                                            })
                                            .child({
                                                let blur_pct = blur * 100.0;
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .text_size(px(9.5))
                                                    .text_color(rgb(TEXT_SECONDARY))
                                                    .child(format!("Blur: {blur_pct:.2}%"))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(2.0))
                                                            .child(
                                                                div()
                                                                    .id("btn-ai-blur-dec")
                                                                    .px_1p5()
                                                                    .rounded_sm()
                                                                    .bg(rgb(0x25252c))
                                                                    .cursor_pointer()
                                                                    .on_click(cx.listener(
                                                                        move |app, _, window, cx| {
                                                                            app.update_current_edits(
                                                                                |s| {
                                                                                    if let Some(l) = s.layers.iter_mut().find(|l| l.id == lid) {
                                                                                        l.ai_blur_radius = (l.ai_blur_radius - 0.002).clamp(0.0, 0.02);
                                                                                    }
                                                                                },
                                                                                true,
                                                                                window,
                                                                                cx,
                                                                            );
                                                                        },
                                                                    ))
                                                                    .child("−"),
                                                            )
                                                            .child(
                                                                div()
                                                                    .id("btn-ai-blur-inc")
                                                                    .px_1p5()
                                                                    .rounded_sm()
                                                                    .bg(rgb(0x25252c))
                                                                    .cursor_pointer()
                                                                    .on_click(cx.listener(
                                                                        move |app, _, window, cx| {
                                                                            app.update_current_edits(
                                                                                |s| {
                                                                                    if let Some(l) = s.layers.iter_mut().find(|l| l.id == lid) {
                                                                                        l.ai_blur_radius = (l.ai_blur_radius + 0.002).clamp(0.0, 0.02);
                                                                                    }
                                                                                },
                                                                                true,
                                                                                window,
                                                                                cx,
                                                                            );
                                                                        },
                                                                    ))
                                                                    .child("+"),
                                                            ),
                                                    )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .id("btn-ai-brush-refine")
                                                    .px_2()
                                                    .py(px(2.0))
                                                    .rounded_sm()
                                                    .bg(if refine_on {
                                                        rgb(ACCENT_BLUE)
                                                    } else {
                                                        rgb(0x25252c)
                                                    })
                                                    .text_size(px(10.0))
                                                    .text_color(rgb(0xffffff))
                                                    .cursor_pointer()
                                                    .tooltip(make_tooltip(
                                                        "Toggle AI + Brush refinement (paint/erase dabs on top of AI mask)",
                                                    ))
                                                    .on_click(cx.listener(|app, _, _, cx| {
                                                        app.brush_painting = !app.brush_painting;
                                                        cx.notify();
                                                    }))
                                                    .child(if refine_on {
                                                        "✓ AI + Brush"
                                                    } else {
                                                        "Refine with Brush"
                                                    }),
                                            )
                                            .when(!busy, |row| {
                                                row.child(
                                                    div()
                                                        .id("btn-ai-regenerate")
                                                        .px_2()
                                                        .py(px(2.0))
                                                        .rounded_sm()
                                                        .bg(rgb(0x25252c))
                                                        .hover(|s| s.bg(rgb(0x30303a)))
                                                        .text_size(px(10.0))
                                                        .text_color(rgb(TEXT_SECONDARY))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(
                                                            move |app, _, window, cx| {
                                                                app.regenerate_ai_mask_layer(
                                                                    lid, window, cx,
                                                                );
                                                            },
                                                        ))
                                                        .child("Regenerate"),
                                                )
                                            }),
                                    )
                                    .when(refine_on, |col| {
                                        col.child(
                                            div()
                                                .mt(px(3.0))
                                                .pt(px(3.0))
                                                .border_t_1()
                                                .border_color(rgb(0x2f2f38))
                                                .flex()
                                                .flex_col()
                                                .gap(px(3.0))
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(4.0))
                                                        .child(
                                                            div()
                                                                .id("btn-ai-brush-add")
                                                                .px_1p5()
                                                                .py(px(1.5))
                                                                .rounded_sm()
                                                                .cursor_pointer()
                                                                .bg(if !self.brush_erase {
                                                                    rgb(ACCENT_BLUE)
                                                                } else {
                                                                    rgb(0x2d2d35)
                                                                })
                                                                .text_size(px(9.5))
                                                                .text_color(rgb(0xffffff))
                                                                .on_click(cx.listener(|app, _, _, cx| {
                                                                    app.brush_erase = false;
                                                                    cx.notify();
                                                                }))
                                                                .child("+ Add"),
                                                        )
                                                        .child(
                                                            div()
                                                                .id("btn-ai-brush-erase")
                                                                .px_1p5()
                                                                .py(px(1.5))
                                                                .rounded_sm()
                                                                .cursor_pointer()
                                                                .bg(if self.brush_erase {
                                                                    rgb(ACCENT_BLUE)
                                                                } else {
                                                                    rgb(0x2d2d35)
                                                                })
                                                                .text_size(px(9.5))
                                                                .text_color(rgb(0xffffff))
                                                                .on_click(cx.listener(|app, _, _, cx| {
                                                                    app.brush_erase = true;
                                                                    cx.notify();
                                                                }))
                                                                .child("− Erase"),
                                                        )
                                                        .child(
                                                            div()
                                                                .id("btn-ai-brush-clear-dabs")
                                                                .ml_auto()
                                                                .px_1p5()
                                                                .py(px(1.5))
                                                                .rounded_sm()
                                                                .cursor_pointer()
                                                                .bg(rgb(0x2c2428))
                                                                .text_size(px(9.5))
                                                                .text_color(rgb(0xfca5a5))
                                                                .on_click(cx.listener(
                                                                    move |app, _, window, cx| {
                                                                        app.update_current_edits(
                                                                            |s| {
                                                                                if let Some(l) = s
                                                                                    .layers
                                                                                    .iter_mut()
                                                                                    .find(|l| l.id == lid)
                                                                                {
                                                                                    l.dabs.clear();
                                                                                }
                                                                            },
                                                                            true,
                                                                            window,
                                                                            cx,
                                                                        );
                                                                    },
                                                                ))
                                                                .child("Clear Strokes"),
                                                        ),
                                                )
                                                .child(self.render_slider(SliderParam::BrushSize, cx))
                                                .child(
                                                    self.render_slider(SliderParam::BrushHardness, cx),
                                                )
                                                .child(self.render_slider(SliderParam::BrushFlow, cx)),
                                        )
                                    })
                                    .child(
                                        div()
                                            .text_size(px(9.0))
                                            .text_color(if busy {
                                                rgb(0x93c5fd)
                                            } else {
                                                rgb(TEXT_MUTED)
                                            })
                                            .child(if busy {
                                                SharedString::from("Running AI segmentation…")
                                            } else if refine_on {
                                                SharedString::from(
                                                    "Brush Refine ON: Drag to paint/erase (X flips Add/Erase)",
                                                )
                                            } else {
                                                status_caption
                                            }),
                                    )
                                    // Inline model download for the active target (PR #167)
                                    .when_some(
                                        downloadable_kind.filter(|_| downloading_kind.is_none()),
                                        |card, kind| {
                                            let spec = kind.spec();
                                            card.child(
                                                div()
                                                    .id("btn-ai-download-model")
                                                    .w_full()
                                                    .py(px(3.0))
                                                    .rounded_sm()
                                                    .bg(rgb(0x25252c))
                                                    .border_1()
                                                    .border_color(rgb(0x3d3d48))
                                                    .hover(|s| s.bg(rgb(0x30303a)))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .gap_1()
                                                    .cursor_pointer()
                                                    .tooltip(make_tooltip(format!(
                                                        "{} ({}) — {}",
                                                        spec.model_title,
                                                        spec.license_name,
                                                        spec.detail
                                                    )))
                                                    .on_click(cx.listener(
                                                        move |app, _, window, cx| {
                                                            app.download_ai_mask_models(
                                                                Some(kind),
                                                                window,
                                                                cx,
                                                            );
                                                        },
                                                    ))
                                                    .child(icons::icon(
                                                        icons::ARROW_DOWN,
                                                        10.0,
                                                        0x93c5fd,
                                                    ))
                                                    .child(
                                                        div()
                                                            .text_size(px(10.0))
                                                            .font_weight(gpui::FontWeight::MEDIUM)
                                                            .text_color(rgb(TEXT_PRIMARY))
                                                            .child(format!(
                                                                "Download {} (~{} MB)",
                                                                spec.model_title,
                                                                spec.approx_mb()
                                                            )),
                                                    ),
                                            )
                                        },
                                    )
                                    .child(
                                        div()
                                            .id("btn-ai-manage-models")
                                            .text_size(px(9.0))
                                            .text_color(rgb(0x93c5fd))
                                            .hover(|s| s.text_color(rgb(0xbfdbfe)))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|app, _, _, cx| {
                                                app.open_settings_masking_models(cx);
                                            }))
                                            .child("Manage models in Settings › Develop › Masking Models"),
                                    )
                                })
                                .when(layer.kind == MaskKind::Lut, |card| {
                                    let lut_file = layer
                                        .lut_path
                                        .as_deref()
                                        .and_then(|p| Path::new(p).file_name())
                                        .and_then(|s| s.to_str())
                                        .unwrap_or("No .cube LUT loaded")
                                        .to_string();
                                    card.child(
                                        div()
                                            .id("btn-pick-layer-lut")
                                            .px_2()
                                            .py_1()
                                            .rounded_sm()
                                            .bg(rgb(0x253858))
                                            .border_1()
                                            .border_color(rgb(ACCENT_BLUE))
                                            .hover(|s| s.bg(rgb(0x2d466d)))
                                            .text_size(px(10.0))
                                            .text_color(rgb(0xbfdbfe))
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |app, _, window, cx| {
                                                app.pick_lut_file_for_layer(lid, window, cx);
                                            }))
                                            .child(format!("Load .cube: {lut_file}")),
                                    )
                                })
                                .when(
                                    matches!(layer.kind, MaskKind::Radial | MaskKind::Box),
                                    |card| {
                                        card.child(self.render_slider(SliderParam::LayerFeather, cx))
                                    },
                                )
                                .when(layer.kind == MaskKind::Box, |card| {
                                    card.child(
                                        self.render_slider(SliderParam::LayerCornerRadius, cx),
                                    )
                                })
                                .into_any_element()
                        })
                        // Linked Mask & Quick Mask Actions (PR #153) + Collapsible Luminance Range (PR #156)
                        .child({
                            let link_candidates: Vec<(u64, String)> = cur_edits
                                .layers
                                .iter()
                                .filter(|l| {
                                    l.id != lid
                                        && !matches!(l.kind, MaskKind::Global | MaskKind::Lut)
                                })
                                .map(|l| (l.id, l.name.clone()))
                                .collect();
                            let linked_id = layer.linked_mask_id;
                            let lum_expanded = self.luminance_range_expanded;
                            let lum_active = layer.has_lum_range();
                            let lum_min = layer.lum_range_min;
                            let lum_max = layer.lum_range_max;
                            let lum_sm = layer.lum_range_smoothness;
                            let lum_feather = layer.lum_range_feather;

                            let lum_step_row = |id_pfx: &'static str,
                                                lbl: &'static str,
                                                val: f32,
                                                disabled: bool,
                                                cx: &mut Context<Self>,
                                                dec_fn: Box<dyn Fn(&mut MaskLayer)>,
                                                inc_fn: Box<dyn Fn(&mut MaskLayer)>| {
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_1()
                                    .opacity(if disabled { 0.45 } else { 1.0 })
                                    .child(
                                        div()
                                            .text_size(px(10.0))
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .child(lbl),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(3.0))
                                            .child(
                                                div()
                                                    .id(ElementId::Name(SharedString::from(
                                                        format!("lum-dec-{id_pfx}"),
                                                    )))
                                                    .size(px(18.0))
                                                    .rounded_sm()
                                                    .bg(rgb(0x2a2a32))
                                                    .hover(|s| s.bg(rgb(0x363640)))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .text_xs()
                                                    .text_color(rgb(TEXT_PRIMARY))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(
                                                        move |app, _, window, cx| {
                                                            if disabled {
                                                                return;
                                                            }
                                                            app.update_current_edits(
                                                                |s| {
                                                                    if let Some(l) = s
                                                                        .layers
                                                                        .iter_mut()
                                                                        .find(|l| l.id == lid)
                                                                    {
                                                                        dec_fn(l);
                                                                    }
                                                                },
                                                                true,
                                                                window,
                                                                cx,
                                                            );
                                                        },
                                                    ))
                                                    .child("−"),
                                            )
                                            .child(
                                                div()
                                                    .w(px(34.0))
                                                    .flex()
                                                    .justify_center()
                                                    .text_size(px(10.0))
                                                    .text_color(rgb(TEXT_PRIMARY))
                                                    .child(format!("{:.0}%", val * 100.0)),
                                            )
                                            .child(
                                                div()
                                                    .id(ElementId::Name(SharedString::from(
                                                        format!("lum-inc-{id_pfx}"),
                                                    )))
                                                    .size(px(18.0))
                                                    .rounded_sm()
                                                    .bg(rgb(0x2a2a32))
                                                    .hover(|s| s.bg(rgb(0x363640)))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .text_xs()
                                                    .text_color(rgb(TEXT_PRIMARY))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(
                                                        move |app, _, window, cx| {
                                                            if disabled {
                                                                return;
                                                            }
                                                            app.update_current_edits(
                                                                |s| {
                                                                    if let Some(l) = s
                                                                        .layers
                                                                        .iter_mut()
                                                                        .find(|l| l.id == lid)
                                                                    {
                                                                        inc_fn(l);
                                                                    }
                                                                },
                                                                true,
                                                                window,
                                                                cx,
                                                            );
                                                        },
                                                    ))
                                                    .child("+"),
                                            ),
                                    )
                            };

                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
                                // Quick Mask Actions: Duplicate & Invert + Reset Adjustments (PR #153)
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(4.0))
                                        .child(
                                            div()
                                                .id("btn-lyr-dup-inv")
                                                .flex_1()
                                                .py(px(2.5))
                                                .rounded_sm()
                                                .bg(rgb(0x26262e))
                                                .border_1()
                                                .border_color(rgb(0x35353f))
                                                .hover(|s| s.bg(rgb(0x31313b)))
                                                .flex()
                                                .justify_center()
                                                .text_size(px(9.5))
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .cursor_pointer()
                                                .tooltip(make_tooltip(
                                                    "Duplicate mask layer with inverted polarity",
                                                ))
                                                .on_click(cx.listener(|app, _, window, cx| {
                                                    app.duplicate_and_invert_selected_layer(
                                                        window, cx,
                                                    );
                                                }))
                                                .child("Dup & Invert"),
                                        )
                                        .child(
                                            div()
                                                .id("btn-lyr-reset-adj")
                                                .flex_1()
                                                .py(px(2.5))
                                                .rounded_sm()
                                                .bg(rgb(0x26262e))
                                                .border_1()
                                                .border_color(rgb(0x35353f))
                                                .hover(|s| s.bg(rgb(0x31313b)))
                                                .flex()
                                                .justify_center()
                                                .text_size(px(9.5))
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .cursor_pointer()
                                                .tooltip(make_tooltip(
                                                    "Reset tonal/color sliders on this mask (keeps shape)",
                                                ))
                                                .on_click(cx.listener(|app, _, window, cx| {
                                                    app.reset_selected_layer_adjustments(
                                                        window, cx,
                                                    );
                                                }))
                                                .child("Reset Adj"),
                                        ),
                                )
                                // Resolve-style Linked Mask geometry selector (PR #153)
                                .when(!link_candidates.is_empty(), |col| {
                                    col.child(
                                        div()
                                            .p_1p5()
                                            .rounded_md()
                                            .bg(rgb(0x212127))
                                            .border_1()
                                            .border_color(rgb(0x30303a))
                                            .flex()
                                            .flex_col()
                                            .gap(px(3.0))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .child(
                                                        div()
                                                            .text_size(px(10.0))
                                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                                            .text_color(rgb(TEXT_SECONDARY))
                                                            .child("Link Geometry"),
                                                    )
                                                    .when(linked_id.is_some(), |row| {
                                                        row.child(
                                                            div()
                                                                .id("btn-unlink-mask")
                                                                .text_size(px(9.5))
                                                                .text_color(rgb(0x93c5fd))
                                                                .cursor_pointer()
                                                                .on_click(cx.listener(
                                                                    move |app, _, window, cx| {
                                                                        app.update_current_edits(
                                                                            |s| {
                                                                                let snap = s.layers.clone();
                                                                                if let Some(l) = s
                                                                                    .layers
                                                                                    .iter_mut()
                                                                                    .find(|l| l.id == lid)
                                                                                {
                                                                                    l.materialize_from_source(&snap);
                                                                                }
                                                                            },
                                                                            true,
                                                                            window,
                                                                            cx,
                                                                        );
                                                                    },
                                                                ))
                                                                .child("Unlink"),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_wrap()
                                                    .gap(px(3.0))
                                                    .children(link_candidates.into_iter().map(
                                                        |(cid, cname)| {
                                                            let is_linked = linked_id == Some(cid);
                                                            div()
                                                                .id(ElementId::Name(
                                                                    SharedString::from(format!(
                                                                        "link-src-{cid}"
                                                                    )),
                                                                ))
                                                                .px_1p5()
                                                                .py(px(1.5))
                                                                .rounded_sm()
                                                                .text_size(px(9.5))
                                                                .cursor_pointer()
                                                                .bg(if is_linked {
                                                                    rgb(0x23385c)
                                                                } else {
                                                                    rgb(0x2a2a32)
                                                                })
                                                                .border_1()
                                                                .border_color(if is_linked {
                                                                    rgb(ACCENT_BLUE)
                                                                } else {
                                                                    rgb(0x383842)
                                                                })
                                                                .text_color(if is_linked {
                                                                    rgb(0xbfdbfe)
                                                                } else {
                                                                    rgb(TEXT_MUTED)
                                                                })
                                                                .on_click(cx.listener(
                                                                    move |app, _, window, cx| {
                                                                        app.update_current_edits(
                                                                            |s| {
                                                                                if let Some(l) = s
                                                                                    .layers
                                                                                    .iter_mut()
                                                                                    .find(|l| l.id == lid)
                                                                                {
                                                                                    l.linked_mask_id =
                                                                                        if l.linked_mask_id == Some(cid) {
                                                                                            None
                                                                                        } else {
                                                                                            Some(cid)
                                                                                        };
                                                                                }
                                                                            },
                                                                            true,
                                                                            window,
                                                                            cx,
                                                                        );
                                                                    },
                                                                ))
                                                                .child(cname)
                                                        },
                                                    )),
                                            ),
                                    )
                                })
                                // Collapsible Luminance Range Gating (PR #153 & #156)
                                .child(
                                    div()
                                        .p_1p5()
                                        .rounded_md()
                                        .bg(rgb(0x212127))
                                        .border_1()
                                        .border_color(if lum_active {
                                            rgb(ACCENT_BLUE)
                                        } else {
                                            rgb(0x30303a)
                                        })
                                        .flex()
                                        .flex_col()
                                        .gap(px(3.0))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .child(
                                                    div()
                                                        .id("btn-toggle-lum-range")
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(4.0))
                                                        .text_size(px(10.5))
                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                        .text_color(if lum_active {
                                                            rgb(0x93c5fd)
                                                        } else {
                                                            rgb(TEXT_PRIMARY)
                                                        })
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(|app, _, _, cx| {
                                                            app.luminance_range_expanded =
                                                                !app.luminance_range_expanded;
                                                            app.save_workspace_settings();
                                                            cx.notify();
                                                        }))
                                                        .child(icons::icon(
                                                            if lum_expanded {
                                                                icons::CHEVRON_DOWN
                                                            } else {
                                                                icons::CHEVRON_RIGHT
                                                            },
                                                            9.0,
                                                            TEXT_MUTED,
                                                        ))
                                                        .child(if lum_active {
                                                            format!(
                                                                "Luminance ({:.0}–{:.0}%)",
                                                                lum_min * 100.0,
                                                                lum_max * 100.0
                                                            )
                                                        } else {
                                                            "Luminance Range".to_string()
                                                        }),
                                                )
                                                .when(lum_active, |row| {
                                                    row.child(
                                                        div()
                                                            .id("btn-reset-lum-range")
                                                            .text_size(px(9.5))
                                                            .text_color(rgb(TEXT_MUTED))
                                                            .hover(|s| {
                                                                s.text_color(rgb(TEXT_PRIMARY))
                                                            })
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(
                                                                move |app, _, window, cx| {
                                                                    app.update_current_edits(
                                                                        |s| {
                                                                            if let Some(l) = s
                                                                                .layers
                                                                                .iter_mut()
                                                                                .find(|l| {
                                                                                    l.id == lid
                                                                                })
                                                                            {
                                                                                l.lum_range_min =
                                                                                    0.0;
                                                                                l.lum_range_max =
                                                                                    1.0;
                                                                                l.lum_range_smoothness =
                                                                                    0.15;
                                                                                l.lum_range_feather =
                                                                                    0.0;
                                                                            }
                                                                        },
                                                                        true,
                                                                        window,
                                                                        cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child("Reset"),
                                                    )
                                                }),
                                        )
                                        .when(lum_expanded, |c| {
                                            c.child(lum_step_row(
                                                "min",
                                                "Min Luma",
                                                lum_min,
                                                false,
                                                cx,
                                                Box::new(|l| {
                                                    l.lum_range_min =
                                                        (l.lum_range_min - 0.05).clamp(0.0, 0.95);
                                                }),
                                                Box::new(|l| {
                                                    l.lum_range_min = (l.lum_range_min + 0.05)
                                                        .clamp(0.0, (l.lum_range_max - 0.05).max(0.0));
                                                }),
                                            ))
                                            .child(lum_step_row(
                                                "max",
                                                "Max Luma",
                                                lum_max,
                                                false,
                                                cx,
                                                Box::new(|l| {
                                                    l.lum_range_max = (l.lum_range_max - 0.05)
                                                        .clamp((l.lum_range_min + 0.05).min(1.0), 1.0);
                                                }),
                                                Box::new(|l| {
                                                    l.lum_range_max =
                                                        (l.lum_range_max + 0.05).clamp(0.05, 1.0);
                                                }),
                                            ))
                                            // Always show Smoothness & Feather (dimmed when full-range) to prevent layout shift (PR #156)
                                            .child(lum_step_row(
                                                "sm",
                                                "Smoothness",
                                                lum_sm,
                                                !lum_active,
                                                cx,
                                                Box::new(|l| {
                                                    l.lum_range_smoothness =
                                                        (l.lum_range_smoothness - 0.05)
                                                            .clamp(0.0, 0.5);
                                                }),
                                                Box::new(|l| {
                                                    l.lum_range_smoothness =
                                                        (l.lum_range_smoothness + 0.05)
                                                            .clamp(0.0, 0.5);
                                                }),
                                            ))
                                            .child(lum_step_row(
                                                "fth",
                                                "Feather",
                                                lum_feather,
                                                !lum_active,
                                                cx,
                                                Box::new(|l| {
                                                    l.lum_range_feather =
                                                        (l.lum_range_feather - 0.05)
                                                            .clamp(0.0, 1.0);
                                                }),
                                                Box::new(|l| {
                                                    l.lum_range_feather =
                                                        (l.lum_range_feather + 0.05)
                                                            .clamp(0.0, 1.0);
                                                }),
                                            ))
                                        }),
                                )
                        })
                        // Mask Adjustments header + sliders (matches Screenshot 2!)
                        .child(
                            div()
                                .mt(px(2.0))
                                .text_size(px(11.0))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(TEXT_PRIMARY))
                                .child("Mask Adjustments"),
                        )
                        .child(self.render_slider(SliderParam::LayerOpacity, cx))
                        .child(self.render_slider(SliderParam::Temperature, cx))
                        .child(self.render_slider(SliderParam::Tint, cx))
                        .child(self.render_slider(SliderParam::Exposure, cx))
                        .child(self.render_slider(SliderParam::Contrast, cx))
                        .child(self.render_slider(SliderParam::Highlights, cx))
                        .child(self.render_slider(SliderParam::Shadows, cx))
                        .child(self.render_slider(SliderParam::Whites, cx))
                        .child(self.render_slider(SliderParam::Blacks, cx))
                        .child(self.render_slider(SliderParam::Saturation, cx))
                        .child(self.render_slider(SliderParam::Vibrance, cx))
                        .child(self.render_slider(SliderParam::Clarity, cx))
                        .child(self.render_slider(SliderParam::Dehaze, cx))
                        .child(self.render_slider(SliderParam::Sharpness, cx))
                        // Anonymizer section (matches Screenshot 2!)
                        .child(
                            div()
                                .mt(px(4.0))
                                .pt(px(4.0))
                                .border_t_1()
                                .border_color(rgb(0x2a2a30))
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
                                .child(
                                    div()
                                        .id("lyr-toggle-anon")
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |app, _, window, cx| {
                                            app.update_current_edits(
                                                |s| {
                                                    if let Some(l) =
                                                        s.layers.iter_mut().find(|l| l.id == lid)
                                                    {
                                                        l.anonymizer_enabled =
                                                            !l.anonymizer_enabled;
                                                    }
                                                },
                                                true,
                                                window,
                                                cx,
                                            );
                                        }))
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .child("Anonymizer"),
                                        )
                                        .child(
                                            div()
                                                .size(px(14.0))
                                                .rounded_sm()
                                                .bg(if anon_on {
                                                    rgb(ACCENT_BLUE)
                                                } else {
                                                    rgb(0x2e2e36)
                                                })
                                                .border_1()
                                                .border_color(if anon_on {
                                                    rgb(ACCENT_BLUE)
                                                } else {
                                                    rgb(0x4a4a55)
                                                })
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .when(anon_on, |b| {
                                                    b.child(icons::icon(icons::CHECK, 9.5, 0xffffff))
                                                }),
                                        ),
                                )
                                .when(anon_on, |col| {
                                    col.child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .text_size(px(10.5))
                                            .child(
                                                div()
                                                    .id("lyr-anon-blur")
                                                    .flex()
                                                    .items_center()
                                                    .gap_1()
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(
                                                        move |app, _, window, cx| {
                                                            app.update_current_edits(
                                                                |s| {
                                                                    if let Some(l) = s
                                                                        .layers
                                                                        .iter_mut()
                                                                        .find(|l| l.id == lid)
                                                                    {
                                                                        l.anon_blur = !l.anon_blur;
                                                                    }
                                                                },
                                                                true,
                                                                window,
                                                                cx,
                                                            );
                                                        },
                                                    ))
                                                    .child(
                                                        div()
                                                            .size(px(12.0))
                                                            .rounded_sm()
                                                            .bg(if anon_blur {
                                                                rgb(ACCENT_BLUE)
                                                            } else {
                                                                rgb(0x2e2e36)
                                                            })
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .when(anon_blur, |b| {
                                                                b.child(icons::icon(
                                                                    icons::CHECK,
                                                                    8.5,
                                                                    0xffffff,
                                                                ))
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_color(rgb(TEXT_PRIMARY))
                                                            .child("Blur"),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .id("lyr-anon-mosaic")
                                                    .flex()
                                                    .items_center()
                                                    .gap_1()
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(
                                                        move |app, _, window, cx| {
                                                            app.update_current_edits(
                                                                |s| {
                                                                    if let Some(l) = s
                                                                        .layers
                                                                        .iter_mut()
                                                                        .find(|l| l.id == lid)
                                                                    {
                                                                        l.anon_mosaic =
                                                                            !l.anon_mosaic;
                                                                    }
                                                                },
                                                                true,
                                                                window,
                                                                cx,
                                                            );
                                                        },
                                                    ))
                                                    .child(
                                                        div()
                                                            .size(px(12.0))
                                                            .rounded_sm()
                                                            .bg(if anon_mosaic {
                                                                rgb(ACCENT_BLUE)
                                                            } else {
                                                                rgb(0x2e2e36)
                                                            })
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .when(anon_mosaic, |b| {
                                                                b.child(icons::icon(
                                                                    icons::CHECK,
                                                                    8.5,
                                                                    0xffffff,
                                                                ))
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_color(rgb(TEXT_PRIMARY))
                                                            .child("Mosaic"),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .id("lyr-anon-blackout")
                                                    .flex()
                                                    .items_center()
                                                    .gap_1()
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(
                                                        move |app, _, window, cx| {
                                                            app.update_current_edits(
                                                                |s| {
                                                                    if let Some(l) = s
                                                                        .layers
                                                                        .iter_mut()
                                                                        .find(|l| l.id == lid)
                                                                    {
                                                                        l.anon_blackout =
                                                                            !l.anon_blackout;
                                                                    }
                                                                },
                                                                true,
                                                                window,
                                                                cx,
                                                            );
                                                        },
                                                    ))
                                                    .child(
                                                        div()
                                                            .size(px(12.0))
                                                            .rounded_sm()
                                                            .bg(if anon_blackout {
                                                                rgb(ACCENT_BLUE)
                                                            } else {
                                                                rgb(0x2e2e36)
                                                            })
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .when(anon_blackout, |b| {
                                                                b.child(icons::icon(
                                                                    icons::CHECK,
                                                                    8.5,
                                                                    0xffffff,
                                                                ))
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_color(rgb(TEXT_PRIMARY))
                                                            .child("Blackout"),
                                                    ),
                                            ),
                                    )
                                    .when(anon_mosaic && !anon_blackout, |c| {
                                        c.child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_1()
                                                .text_size(px(9.5))
                                                .child(
                                                    div()
                                                        .text_color(rgb(TEXT_MUTED))
                                                        .child("Cell:"),
                                                )
                                                .children(
                                                    [
                                                        (MosaicShape::Square, "Square"),
                                                        (MosaicShape::Hexagon, "Hex"),
                                                        (MosaicShape::Triangle, "Tri"),
                                                    ]
                                                    .into_iter()
                                                    .map(|(shape, label)| {
                                                        let active = anon_mosaic_shape == shape;
                                                        div()
                                                            .id(ElementId::Name(SharedString::from(
                                                                format!("lyr-anon-shape-{label}"),
                                                            )))
                                                            .px_1p5()
                                                            .py(px(1.5))
                                                            .rounded_sm()
                                                            .cursor_pointer()
                                                            .bg(if active {
                                                                rgb(ACCENT_BLUE)
                                                            } else {
                                                                rgb(0x26262e)
                                                            })
                                                            .text_color(if active {
                                                                rgb(0xffffff)
                                                            } else {
                                                                rgb(TEXT_MUTED)
                                                            })
                                                            .on_click(cx.listener(
                                                                move |app, _, window, cx| {
                                                                    app.update_current_edits(
                                                                        |s| {
                                                                            if let Some(l) = s
                                                                                .layers
                                                                                .iter_mut()
                                                                                .find(|l| l.id == lid)
                                                                            {
                                                                                l.anon_mosaic_shape =
                                                                                    shape;
                                                                            }
                                                                        },
                                                                        true,
                                                                        window,
                                                                        cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child(label)
                                                    }),
                                                ),
                                        )
                                    })
                                    .when(anon_blur && !anon_blackout, |c| {
                                        c.child(self.render_slider(SliderParam::AnonBlurRadius, cx))
                                    })
                                    .when(anon_mosaic && !anon_blackout, |c| {
                                        c.child(self.render_slider(SliderParam::AnonMosaicSize, cx))
                                    })
                                }),
                        )
                        .into_any_element()
                }
            })
    }


}
