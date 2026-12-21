use super::*;

impl PhotoApp {

    pub(super) fn render_edit_inspector(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let cur_edits = self.current_edits();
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

        let mini_tool_btn = |id: &'static str,
                             svg_data: &'static [u8],
                             tip: &'static str,
                             color: u32,
                             cx: &mut Context<Self>,
                             handler: Box<dyn Fn(&mut PhotoApp, &mut Window, &mut Context<PhotoApp>)>| {
            div()
                .id(id)
                .size(px(21.0))
                .rounded_sm()
                .bg(rgb(0x26262c))
                .border_1()
                .border_color(rgb(0x3a3a44))
                .hover(|s| s.bg(rgb(0x33333c)))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .tooltip(make_tooltip(tip))
                .on_click(cx.listener(move |app, _, window, cx| {
                    handler(app, window, cx);
                }))
                .child(icons::icon(svg_data, 12.0, color))
        };

        let section_hdr = |title: &'static str,
                           reset_id: &'static str,
                           cx: &mut Context<Self>,
                           reset_fn: Box<dyn Fn(&mut PhotoApp, &mut Window, &mut Context<PhotoApp>)>| {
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
                        .text_color(rgb(TEXT_PRIMARY))
                        .child(title),
                )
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
                )
        };

        // Horizontal Layer Bar (right above the main edit controls, matching Swift screenshots!)
        let layer_bar = div()
            .id("edit-layer-bar")
            .w_full()
            .py(px(4.0))
            .flex()
            .items_start()
            .gap(px(5.0))
            .overflow_x_scroll()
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
                    .on_click(cx.listener(move |app, _, window, cx| {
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
                            ),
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
            // Compact 3×2 Add-Layer Tool Grid (exact match to Swift screenshots!)
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(3.0))
                            .child(mini_tool_btn(
                                "add-layer-radial",
                                icons::RADIAL_DASHED,
                                "Add Radial Gradient Mask",
                                0x60a5fa,
                                cx,
                                Box::new(|app, window, cx| {
                                    app.add_mask_layer(MaskKind::Radial, false, window, cx);
                                }),
                            ))
                            .child(mini_tool_btn(
                                "add-layer-brush",
                                icons::BRUSH,
                                "Add Brush Mask",
                                0x38bdf8,
                                cx,
                                Box::new(|app, window, cx| {
                                    app.add_mask_layer(MaskKind::Brush, false, window, cx);
                                }),
                            ))
                            .child(mini_tool_btn(
                                "add-layer-box",
                                icons::BOX_DASHED,
                                "Add Box / Rectangle Mask",
                                0xa78bfa,
                                cx,
                                Box::new(|app, window, cx| {
                                    app.add_mask_layer(MaskKind::Box, false, window, cx);
                                }),
                            ))
                            .child(mini_tool_btn(
                                "add-layer-global",
                                icons::EDIT_SPARK,
                                "Add Extra Global Adjustment Layer",
                                0x34d399,
                                cx,
                                Box::new(|app, window, cx| {
                                    app.add_mask_layer(MaskKind::Global, false, window, cx);
                                }),
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(3.0))
                            .child(mini_tool_btn(
                                "add-layer-linear",
                                icons::LINEAR_GRAD,
                                "Add Linear Gradient Mask",
                                0x4ade80,
                                cx,
                                Box::new(|app, window, cx| {
                                    app.add_mask_layer(MaskKind::Linear, false, window, cx);
                                }),
                            ))
                            .child(mini_tool_btn(
                                "add-layer-faces",
                                icons::FACE_SCAN,
                                "Add Face Anonymizer Layer (detected faces)",
                                0xfbbf24,
                                cx,
                                Box::new(|app, window, cx| {
                                    app.add_face_anonymizer_layer(window, cx);
                                }),
                            ))
                            .child(mini_tool_btn(
                                "add-layer-anon-brush",
                                icons::MASK_OVERLAY,
                                "Add Anonymizer Brush Layer (Blur + Mosaic)",
                                0xf472b6,
                                cx,
                                Box::new(|app, window, cx| {
                                    app.add_mask_layer(MaskKind::Brush, true, window, cx);
                                }),
                            ))
                            .child(mini_tool_btn(
                                "add-layer-lut",
                                icons::TEMPLATES,
                                "Add .cube 3D / 1D LUT Layer",
                                0xf59e0b,
                                cx,
                                Box::new(|app, window, cx| {
                                    app.add_mask_layer(MaskKind::Lut, false, window, cx);
                                }),
                            )),
                    ),
            );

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
                                "Crop, Straighten & Flip (K)",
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
            // Uniform 7-Icon Fast Develop Tool Strip (HDR | HDR Map | Split B/A | Clipping | Gamut | WB Picker | Sync)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(3.0))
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
                                13.0,
                                if cur_edits.hdr_enabled { 0x7dd3fc } else { TEXT_PRIMARY },
                            )),
                    )
                    .child(
                        div()
                            .id("btn-edit-hdr-map")
                            .flex_1()
                            .h(px(24.0))
                            .rounded_sm()
                            .cursor_pointer()
                            .bg(if self.hdr_visualize_headroom {
                                rgb(0x1f3b2c)
                            } else {
                                rgb(0x24242b)
                            })
                            .border_1()
                            .border_color(if self.hdr_visualize_headroom {
                                rgb(0x34d399)
                            } else {
                                rgb(0x34343d)
                            })
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .tooltip(make_tooltip("Visualize HDR Stop Bands (H)"))
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.hdr_visualize_headroom = !app.hdr_visualize_headroom;
                                if app.hdr_visualize_headroom && !app.current_edits().hdr_enabled {
                                    if app.scope_scale == ScopeScale::Sdr {
                                        app.scope_scale = ScopeScale::HdrStops;
                                    }
                                    app.update_current_edits(
                                        |s| s.hdr_enabled = true,
                                        true,
                                        window,
                                        cx,
                                    );
                                } else {
                                    app.reprocess_preview(window, cx);
                                }
                            }))
                            .child(icons::icon(
                                icons::LAYERS,
                                12.5,
                                if self.hdr_visualize_headroom { 0x6ee7b7 } else { TEXT_SECONDARY },
                            )),
                    )
                    .child(
                        div()
                            .id("btn-edit-split-ba")
                            .flex_1()
                            .h(px(24.0))
                            .rounded_sm()
                            .cursor_pointer()
                            .bg(if self.show_before_split {
                                rgb(0x253858)
                            } else {
                                rgb(0x24242b)
                            })
                            .border_1()
                            .border_color(if self.show_before_split {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(0x34343d)
                            })
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .tooltip(make_tooltip("Split Before / After Comparison"))
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.show_before_split = !app.show_before_split;
                                if app.show_before_split {
                                    app.show_before = false;
                                }
                                app.reprocess_preview(window, cx);
                            }))
                            .child(icons::icon(
                                icons::SPLIT_COMPARE,
                                12.5,
                                if self.show_before_split { 0x93c5fd } else { TEXT_PRIMARY },
                            )),
                    )
                    .child(
                        div()
                            .id("btn-edit-clipping")
                            .flex_1()
                            .h(px(24.0))
                            .rounded_sm()
                            .cursor_pointer()
                            .bg(if self.show_clipping_overlay {
                                rgb(0x3f1d20)
                            } else {
                                rgb(0x24242b)
                            })
                            .border_1()
                            .border_color(if self.show_clipping_overlay {
                                rgb(0xef4444)
                            } else {
                                rgb(0x34343d)
                            })
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .tooltip(make_tooltip("Highlight & Shadow Clipping Overlay (J)"))
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.show_clipping_overlay = !app.show_clipping_overlay;
                                app.reprocess_preview(window, cx);
                            }))
                            .child(icons::icon(
                                icons::ALERT_TRIANGLE,
                                12.5,
                                if self.show_clipping_overlay { 0xfca5a5 } else { TEXT_PRIMARY },
                            )),
                    )
                    .child(
                        div()
                            .id("btn-edit-gamut-proof")
                            .flex_1()
                            .h(px(24.0))
                            .rounded_sm()
                            .cursor_pointer()
                            .bg(if self.gamut_proof_target != GamutProofTarget::Off {
                                rgb(0x3c1b44)
                            } else {
                                rgb(0x24242b)
                            })
                            .border_1()
                            .border_color(if self.gamut_proof_target != GamutProofTarget::Off {
                                rgb(0xd946ef)
                            } else {
                                rgb(0x34343d)
                            })
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .tooltip(make_tooltip(format!(
                                "Gamut Soft-Proof: {} (click to cycle sRGB / P3 / AdobeRGB / Rec.2020)",
                                self.gamut_proof_target.label()
                            )))
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.gamut_proof_target = app.gamut_proof_target.next();
                                app.status_message = if app.gamut_proof_target == GamutProofTarget::Off {
                                    "Gamut soft-proof off".to_string()
                                } else {
                                    format!(
                                        "Gamut soft-proof: {} (magenta = out-of-gamut)",
                                        app.gamut_proof_target.label()
                                    )
                                };
                                app.reprocess_preview(window, cx);
                            }))
                            .child(icons::icon(
                                icons::GAMUT_TRIANGLE,
                                12.5,
                                if self.gamut_proof_target != GamutProofTarget::Off {
                                    0xf5d0fe
                                } else {
                                    TEXT_PRIMARY
                                },
                            )),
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
                                12.5,
                                if self.wb_eyedropper_active { 0x93c5fd } else { TEXT_PRIMARY },
                            )),
                    )
                    .child(
                        div()
                            .id("btn-edit-sel-paste")
                            .flex_1()
                            .h(px(24.0))
                            .rounded_sm()
                            .cursor_pointer()
                            .bg(if self.show_selective_paste_panel {
                                rgb(0x253858)
                            } else {
                                rgb(0x24242b)
                            })
                            .border_1()
                            .border_color(if self.show_selective_paste_panel {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(0x34343d)
                            })
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .tooltip(make_tooltip("Selective Copy / Paste Adjustments across photos"))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.show_selective_paste_panel = !app.show_selective_paste_panel;
                                cx.notify();
                            }))
                            .child(icons::icon(
                                icons::MERGE_TABS,
                                12.5,
                                if self.show_selective_paste_panel { 0x93c5fd } else { TEXT_SECONDARY },
                            )),
                    ),
            )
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
                                            .child(format!(
                                                "Main ({} saved)",
                                                cur_edits.versions.len()
                                            )),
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
                                .children(cur_edits.versions.iter().map(|ver| {
                                    let vid = ver.id;
                                    let vname = ver.name.clone();
                                    let vname_msg = vname.clone();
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
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "ver-load-{vid}"
                                                ))))
                                                .flex_1()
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
                                                .child(vname),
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
            // Horizontal Layer Bar right above main edit controls!
            .child(layer_bar)
            // Collapsible Crop & Rotate Bar (shown when Crop icon toggled)
            .when(self.show_crop_panel, |col| {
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
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .child("Crop & Rotate"),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .gap_1()
                                        .child(
                                            div()
                                                .id("btn-rot-ccw")
                                                .size(px(22.0))
                                                .rounded_sm()
                                                .bg(rgb(0x2d2d35))
                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .tooltip(make_tooltip("Rotate 90° CCW ([)"))
                                                .on_click(cx.listener(|app, _, window, cx| {
                                                    app.update_current_edits(
                                                        |s| {
                                                            s.rotation_quarter_turns =
                                                                (s.rotation_quarter_turns + 3) % 4
                                                        },
                                                        true,
                                                        window,
                                                        cx,
                                                    );
                                                }))
                                                .child(icons::icon(icons::ROTATE_CCW, 12.0, TEXT_PRIMARY)),
                                        )
                                        .child(
                                            div()
                                                .id("btn-rot-cw")
                                                .size(px(22.0))
                                                .rounded_sm()
                                                .bg(rgb(0x2d2d35))
                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .tooltip(make_tooltip("Rotate 90° CW (])"))
                                                .on_click(cx.listener(|app, _, window, cx| {
                                                    app.update_current_edits(
                                                        |s| {
                                                            s.rotation_quarter_turns =
                                                                (s.rotation_quarter_turns + 1) % 4
                                                        },
                                                        true,
                                                        window,
                                                        cx,
                                                    );
                                                }))
                                                .child(icons::icon(icons::ROTATE_CW, 12.0, TEXT_PRIMARY)),
                                        )
                                        .child(
                                            div()
                                                .id("btn-flip-h")
                                                .size(px(22.0))
                                                .rounded_sm()
                                                .bg(if cur_edits.flip_horizontal {
                                                    rgb(0x253858)
                                                } else {
                                                    rgb(0x2d2d35)
                                                })
                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .tooltip(make_tooltip("Flip Horizontal"))
                                                .on_click(cx.listener(|app, _, window, cx| {
                                                    app.update_current_edits(
                                                        |s| s.flip_horizontal = !s.flip_horizontal,
                                                        true,
                                                        window,
                                                        cx,
                                                    );
                                                }))
                                                .child(icons::icon(icons::FLIP_H, 12.0, TEXT_PRIMARY)),
                                        )
                                        .child(
                                            div()
                                                .id("btn-flip-v")
                                                .size(px(22.0))
                                                .rounded_sm()
                                                .bg(if cur_edits.flip_vertical {
                                                    rgb(0x253858)
                                                } else {
                                                    rgb(0x2d2d35)
                                                })
                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .tooltip(make_tooltip("Flip Vertical"))
                                                .on_click(cx.listener(|app, _, window, cx| {
                                                    app.update_current_edits(
                                                        |s| s.flip_vertical = !s.flip_vertical,
                                                        true,
                                                        window,
                                                        cx,
                                                    );
                                                }))
                                                .child(icons::icon(icons::FLIP_V, 12.0, TEXT_PRIMARY)),
                                        ),
                                ),
                        )
                        .child(self.render_slider(SliderParam::Straighten, cx))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(3.0))
                                .children(CropPreset::ALL.into_iter().map(|preset| {
                                    let cur_crop = cur_edits.crop;
                                    let is_active = match preset.aspect_ratio() {
                                        None => cur_crop.is_full(),
                                        Some(target_ratio) => {
                                            !cur_crop.is_full()
                                                && self.working.as_ref().is_some_and(|w| {
                                                    let (rw, rh) = if cur_edits.rotation_quarter_turns % 2 == 1 {
                                                        (w.linear.height as f32, w.linear.width as f32)
                                                    } else {
                                                        (w.linear.width as f32, w.linear.height as f32)
                                                    };
                                                    let actual = (rw * cur_crop.w) / (rh * cur_crop.h).max(1.0);
                                                    (actual - target_ratio).abs() < 0.025
                                                })
                                        }
                                    };
                                    div()
                                        .id(ElementId::Name(SharedString::from(format!(
                                            "crop-{preset:?}"
                                        ))))
                                        .px_1p5()
                                        .py(px(1.5))
                                        .rounded_sm()
                                        .bg(if is_active {
                                            rgb(0x23385c)
                                        } else {
                                            rgb(0x2c2c34)
                                        })
                                        .border_1()
                                        .border_color(if is_active {
                                            rgb(ACCENT_BLUE)
                                        } else {
                                            rgb(0x3a3a44)
                                        })
                                        .text_size(px(10.0))
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |app, _, window, cx| {
                                            app.apply_crop_preset(preset, window, cx);
                                        }))
                                        .child(preset.label())
                                })),
                        ),
                )
            })
            // Body: Global Edit Controls OR Selected Local Layer Controls
            .child(match active_layer {
                None => div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    // Color section (with WB Presets + B&W toggle)
                    .child(section_hdr(
                        "Color",
                        "rst-sec-color",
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
                    .child(self.render_slider(SliderParam::Saturation, cx))
                    .child(self.render_slider(SliderParam::Vibrance, cx))
                    .child(self.render_slider(SliderParam::Density, cx))
                    // Exposure section (with Auto Tone button right in the header!)
                    .child(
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
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child("Exposure"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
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
                            ),
                    )
                    .child(self.render_slider(SliderParam::Exposure, cx))
                    .child(self.render_slider(SliderParam::Contrast, cx))
                    .child(self.render_slider(SliderParam::Highlights, cx))
                    .child(self.render_slider(SliderParam::Shadows, cx))
                    .child(self.render_slider(SliderParam::Whites, cx))
                    .child(self.render_slider(SliderParam::Blacks, cx))
                    .child(self.render_slider(SliderParam::HighlightRecovery, cx))
                    // Detail & Noise Reduction section
                    .child(section_hdr(
                        "Detail & Noise Reduction",
                        "rst-sec-detail",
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
                    .child(self.render_slider(SliderParam::Sharpness, cx))
                    .child(self.render_slider(SliderParam::Clarity, cx))
                    .child(self.render_slider(SliderParam::Dehaze, cx))
                    .child(self.render_slider(SliderParam::LumaNR, cx))
                    .child(self.render_slider(SliderParam::ChromaNR, cx))
                    // Tone Curve section
                    .child(section_hdr(
                        "Tone Curve",
                        "rst-sec-curve",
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
                    // Collapsible HSL / Color Mixer (8 vectorscope-aligned channels)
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
                    // Collapsible Color Grading / Split Toning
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
                    })
                    // Collapsible Film & Optical (Vignette, Grain, Halation, Bloom)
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
                        .child(self.render_slider(SliderParam::VignetteAmount, cx))
                        .child(self.render_slider(SliderParam::VignetteMidpoint, cx))
                        .child(self.render_slider(SliderParam::VignetteFeather, cx))
                        .child(self.render_slider(SliderParam::GrainAmount, cx))
                        .child(self.render_slider(SliderParam::GrainSize, cx))
                        .child(self.render_slider(SliderParam::Halation, cx))
                        .child(self.render_slider(SliderParam::Bloom, cx))
                        .child(self.render_slider(SliderParam::EdgeBlur, cx))
                    })
                    // Non-destructive Per-Photo Watermark Layers (up to 4, placed relative to crop)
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
                    })
                    .into_any_element(),
                Some(layer) => {
                    let lid = layer.id;
                    let is_brush = layer.kind == MaskKind::Brush;
                    let is_enabled = layer.enabled;
                    let is_inverted = layer.inverted;
                    let anon_on = layer.anonymizer_enabled;
                    let anon_blur = layer.anon_blur;
                    let anon_mosaic = layer.anon_mosaic;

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
                                            "Toggle Red Mask Overlay",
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
                                            ),
                                    )
                                    .when(anon_blur, |c| {
                                        c.child(self.render_slider(SliderParam::AnonBlurRadius, cx))
                                    })
                                    .when(anon_mosaic, |c| {
                                        c.child(self.render_slider(SliderParam::AnonMosaicSize, cx))
                                    })
                                }),
                        )
                        .into_any_element()
                }
            })
    }


}
