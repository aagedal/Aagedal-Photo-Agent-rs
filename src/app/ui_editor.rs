use super::*;

impl PhotoApp {
    // -------------------------------------------------------------------------
    // Edit Mode: Viewport + Filmstrip + Edit Inspector (matching Screenshot 2)
    // -------------------------------------------------------------------------

    pub(super) fn render_slider(&self, param: SliderParam, cx: &mut Context<Self>) -> impl IntoElement {
        let value = self.slider_current_value(param);
        let default_val = param.default_value();
        let (min, max) = param.range();
        let norm = ((value - min) / (max - min)).clamp(0.0, 1.0);
        let center = ((default_val - min) / (max - min)).clamp(0.0, 1.0);
        let is_non_default = (value - default_val).abs() > 1e-2;
        let is_tool = param.is_tool_slider();
        let bounds_cell = self.slider_bounds[&param].clone();
        let bounds_for_down = bounds_cell.clone();

        let fill_left = if is_tool { 0.0 } else { norm.min(center) };
        let fill_width = if is_tool {
            norm
        } else {
            (norm - center).abs()
        };

        let track_color = match param.track_tint() {
            Some((left_c, right_c)) => {
                if value < default_val {
                    left_c
                } else if value > default_val {
                    right_c
                } else {
                    ACCENT_BLUE
                }
            }
            None => ACCENT_BLUE,
        };

        let is_typing_num = self.active_input == Some(InputFieldId::SliderNumeric(param));

        div()
            .flex()
            .flex_col()
            .gap(px(1.0))
            .py(px(1.0))
            // Compact label + click-to-type numeric readout (double-click label resets)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .id(ElementId::Name(SharedString::from(format!(
                                "sl-lbl-{param:?}"
                            ))))
                            .text_size(px(11.0))
                            .line_height(px(13.0))
                            .text_color(if is_non_default {
                                rgb(TEXT_PRIMARY)
                            } else {
                                rgb(TEXT_SECONDARY)
                            })
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                                    if ev.click_count >= 2 {
                                        app.set_slider_value(
                                            param,
                                            param.default_value(),
                                            true,
                                            window,
                                            cx,
                                        );
                                    }
                                }),
                            )
                            .child(crate::l10n::tr(param.label())),
                    )
                    .child(if is_typing_num {
                        div()
                            .w(px(58.0))
                            .px_1()
                            .rounded_sm()
                            .bg(rgb(BG_INPUT))
                            .border_1()
                            .border_color(rgb(ACCENT_BLUE))
                            .text_size(px(10.5))
                            .text_color(rgb(TEXT_PRIMARY))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(self.slider_numeric_buf.display_with_caret(true))
                            .into_any_element()
                    } else {
                        div()
                            .id(ElementId::Name(SharedString::from(format!(
                                "sl-val-{param:?}"
                            ))))
                            .px_1()
                            .rounded_sm()
                            .hover(|s| s.bg(rgb(0x282830)))
                            .text_size(px(11.0))
                            .line_height(px(13.0))
                            .text_color(if is_non_default {
                                rgb(TEXT_PRIMARY)
                            } else {
                                rgb(TEXT_MUTED)
                            })
                            .cursor_text()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                                    if ev.click_count >= 2 {
                                        app.set_slider_value(
                                            param,
                                            param.default_value(),
                                            true,
                                            window,
                                            cx,
                                        );
                                    } else {
                                        let cur_v = app.slider_current_value(param);
                                        app.slider_numeric_buf.set_value(format!("{cur_v:.2}"));
                                        app.slider_numeric_buf.select_all();
                                        app.slider_numeric_param = Some(param);
                                        app.active_input = Some(InputFieldId::SliderNumeric(param));
                                        cx.notify();
                                    }
                                }),
                            )
                            .child(param.format_value(value))
                            .into_any_element()
                    }),
            )
            // Compact Swift-style thin track with crisp vertical tick handle (or blue pill for brush sliders)
            .child(
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "sl-trk-{param:?}"
                    ))))
                    .h(px(12.0))
                    .w_full()
                    .relative()
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                            if ev.click_count >= 2 {
                                app.set_slider_value(
                                    param,
                                    param.default_value(),
                                    true,
                                    window,
                                    cx,
                                );
                                return;
                            }
                            let b = bounds_for_down.get();
                            app.structure.develop.focused_slider = Some(param);
                            if !param.is_tool_slider() {
                                app.drag_start_edits = Some(app.current_edits());
                            }
                            app.active_drag = Some(ActiveSliderDrag { param, bounds: b });
                            app.apply_slider_pointer(param, b, ev.position.x, false, window, cx);
                        }),
                    )
                    .child(
                        canvas(
                            move |bounds, _, _| {
                                bounds_cell.set(bounds);
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(if is_tool { 3.5 } else { 2.0 }))
                            .rounded_full()
                            .bg(rgb(0x3a3a43))
                            .relative()
                            // Subtle dual-color background hint for WB Temp / Tint / Sat
                            .when_some(param.track_tint(), |trk, (lc, rc)| {
                                trk.child(
                                    div()
                                        .absolute()
                                        .top_0()
                                        .bottom_0()
                                        .left_0()
                                        .w(relative(0.5))
                                        .rounded_l_full()
                                        .bg(rgb(lc))
                                        .opacity(0.28),
                                )
                                .child(
                                    div()
                                        .absolute()
                                        .top_0()
                                        .bottom_0()
                                        .left(relative(0.5))
                                        .w(relative(0.5))
                                        .rounded_r_full()
                                        .bg(rgb(rc))
                                        .opacity(0.28),
                                )
                            })
                            .when(!is_tool && min < 0.0 && max > 0.0, |trk| {
                                trk.child(
                                    div()
                                        .absolute()
                                        .top(px(-2.0))
                                        .left(relative(center))
                                        .w(px(1.0))
                                        .h(px(6.0))
                                        .bg(rgb(0x636370)),
                                )
                            })
                            .child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .bottom_0()
                                    .left(relative(fill_left))
                                    .w(relative(fill_width))
                                    .rounded_full()
                                    .bg(rgb(track_color)),
                            ),
                    )
                    .child(if is_tool {
                        div()
                            .absolute()
                            .left(relative(norm))
                            .ml(px(-5.0))
                            .size(px(10.0))
                            .rounded_full()
                            .bg(rgb(0xf2f2f7))
                            .border_1()
                            .border_color(rgb(0x161618))
                    } else {
                        div()
                            .absolute()
                            .left(relative(norm))
                            .ml(px(-1.0))
                            .w(px(2.0))
                            .h(px(10.0))
                            .rounded_full()
                            .bg(rgb(0xf2f2f7))
                    }),
            )
    }

    pub(super) fn render_tone_curve_widget(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let ch = self.active_curve_channel;
        let curve = *self.current_edits().curve_for_channel(ch);
        let ch_hex = ch.hex();
        let ch_fill_rgba = (ch_hex << 8) | 0x26;
        let labels = [tr!("Blk"), tr!("Shd"), tr!("Mid"), tr!("Hi"), tr!("Wht")];
        let active_pt = self.tone_curve_drag;
        let bounds_cell = self.tone_curve_bounds.clone();
        const PAD: f32 = 8.0;

        let preset_btn = |id: &'static str,
                          label: &'static str,
                          target: [f32; 5],
                          cx: &mut Context<Self>| {
            let is_match = curve
                .iter()
                .zip(target.iter())
                .all(|(a, b)| (a - b).abs() < 0.015);
            div()
                .id(id)
                .px_1p5()
                .py(px(1.0))
                .rounded_sm()
                .text_size(px(9.5))
                .cursor_pointer()
                .bg(if is_match {
                    rgb(0x253858)
                } else {
                    rgb(0x222228)
                })
                .text_color(if is_match {
                    rgb(0x93c5fd)
                } else {
                    rgb(TEXT_SECONDARY)
                })
                .hover(|s| s.bg(rgb(0x2e2e37)).text_color(rgb(TEXT_PRIMARY)))
                .on_click(cx.listener(move |app, _, window, cx| {
                    let c = app.active_curve_channel;
                    app.update_current_edits(
                        |s| *s.curve_for_channel_mut(c) = target,
                        true,
                        window,
                        cx,
                    );
                }))
                .child(label)
        };

        div()
            .p_1p5()
            .rounded_md()
            .bg(rgb(0x141417))
            .border_1()
            .border_color(rgb(0x2d2d34))
            .flex()
            .flex_col()
            .gap_1p5()
            // Channel tabs: RGB | Red | Green | Blue
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .children(CurveChannel::ALL.into_iter().map(|chan| {
                        let active = ch == chan;
                        div()
                            .id(ElementId::Name(SharedString::from(format!(
                                "tc-ch-{chan:?}"
                            ))))
                            .flex_1()
                            .py(px(1.5))
                            .rounded_sm()
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap_1()
                            .text_size(px(9.5))
                            .cursor_pointer()
                            .bg(if active {
                                rgb(0x282832)
                            } else {
                                rgb(0x19191d)
                            })
                            .border_1()
                            .border_color(if active {
                                rgb(chan.hex())
                            } else {
                                rgb(0x26262e)
                            })
                            .text_color(if active {
                                rgb(TEXT_PRIMARY)
                            } else {
                                rgb(TEXT_MUTED)
                            })
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.active_curve_channel = chan;
                                cx.notify();
                            }))
                            .child(div().size(px(6.0)).rounded_full().bg(rgb(chan.hex())))
                            .child(chan.label())
                    })),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_0p5()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(preset_btn("tc-pre-lin", tr!("Linear"), DEFAULT_TONE_CURVE, cx))
                            .child(preset_btn(
                                "tc-pre-s",
                                tr!("S-Curve"),
                                [0.0, 0.20, 0.50, 0.80, 1.0],
                                cx,
                            ))
                            .child(preset_btn(
                                "tc-pre-matte",
                                tr!("Matte"),
                                [0.06, 0.25, 0.52, 0.78, 0.96],
                                cx,
                            )),
                    )
                    .child(
                        div()
                            .id("btn-reset-curve")
                            .size(px(18.0))
                            .rounded_sm()
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .tooltip(make_tooltip(tr!("Reset active channel tone curve")))
                            .on_click(cx.listener(|app, _, window, cx| {
                                let c = app.active_curve_channel;
                                app.update_current_edits(
                                    |s| *s.curve_for_channel_mut(c) = DEFAULT_TONE_CURVE,
                                    true,
                                    window,
                                    cx,
                                );
                            }))
                            .child(icons::icon(icons::RESET_ARROW, 10.5, TEXT_MUTED)),
                    ),
            )
            // Interactive Draggable Curve Canvas
            .child(
                div()
                    .id("tone-curve-graph")
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|app, ev: &MouseDownEvent, window, cx| {
                            let (idx, _) = tone_curve_hit(app.tone_curve_bounds.get(), ev.position);
                            app.structure.develop.selected_curve_point = Some((app.active_curve_channel, idx));
                            app.open_curve_point_menu(idx, ev.position, window, cx);
                        }),
                    )
                    .h(px(136.0))
                    .w_full()
                    .relative()
                    .rounded_sm()
                    .bg(rgb(0x101013))
                    .border_1()
                    .border_color(rgb(0x2a2a32))
                    .cursor(gpui::CursorStyle::Crosshair)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|app, ev: &MouseDownEvent, window, cx| {
                            let bounds = app.tone_curve_bounds.get();
                            let (idx, val) = tone_curve_hit(bounds, ev.position);
                            let c = app.active_curve_channel;
                            app.structure.develop.selected_curve_point = Some((c, idx));
                            if ev.click_count >= 2 {
                                let default_v = DEFAULT_TONE_CURVE[idx];
                                app.update_current_edits(
                                    |s| s.curve_for_channel_mut(c)[idx] = default_v,
                                    true,
                                    window,
                                    cx,
                                );
                            } else {
                                app.drag_start_edits = Some(app.current_edits());
                                app.tone_curve_drag = Some(idx);
                                app.update_current_edits(
                                    |s| s.curve_for_channel_mut(c)[idx] = val,
                                    false,
                                    window,
                                    cx,
                                );
                            }
                        }),
                    )
                    // Inner padded coordinate space for both painted curve and draggable handles
                    .child(
                        div()
                            .absolute()
                            .inset(px(PAD))
                            .child(
                                canvas(
                                    move |bounds, _, _| {
                                        bounds_cell.set(bounds);
                                        bounds
                                    },
                                    move |bounds, _, window, _| {
                                        let bx: f32 = bounds.origin.x.into();
                                        let by: f32 = bounds.origin.y.into();
                                        let bw: f32 = bounds.size.width.into();
                                        let bh: f32 = bounds.size.height.into();
                                        if bw <= 2.0 || bh <= 2.0 {
                                            return;
                                        }

                                        // 4x4 darkroom grid lines
                                        let mut grid = PathBuilder::stroke(px(1.0));
                                        for step in 1..4 {
                                            let f = step as f32 * 0.25;
                                            let gx = bx + f * bw;
                                            let gy = by + f * bh;
                                            grid.move_to(point(px(gx), px(by)));
                                            grid.line_to(point(px(gx), px(by + bh)));
                                            grid.move_to(point(px(bx), px(gy)));
                                            grid.line_to(point(px(bx + bw), px(gy)));
                                        }
                                        if let Ok(path) = grid.build() {
                                            window.paint_path(path, rgba(0xffffff12));
                                        }

                                        // Diagonal linear identity guide
                                        let mut diag = PathBuilder::stroke(px(1.0));
                                        diag.move_to(point(px(bx), px(by + bh)));
                                        diag.line_to(point(px(bx + bw), px(by)));
                                        if let Ok(path) = diag.build() {
                                            window.paint_path(path, rgba(0xffffff22));
                                        }

                                        // Filled translucent area under the tone curve
                                        let steps = 48usize;
                                        let mut area = PathBuilder::fill();
                                        area.move_to(point(px(bx), px(by + bh)));
                                        for i in 0..=steps {
                                            let t = i as f32 / steps as f32;
                                            let y = eval_tone_curve(&curve, t);
                                            let px_x = bx + t * bw;
                                            let px_y = by + (1.0 - y) * bh;
                                            area.line_to(point(px(px_x), px(px_y)));
                                        }
                                        area.line_to(point(px(bx + bw), px(by + bh)));
                                        area.close();
                                        if let Ok(path) = area.build() {
                                            window.paint_path(path, rgba(ch_fill_rgba));
                                        }

                                        // Smooth Fritsch-Carlson monotonic cubic curve
                                        let mut stroke = PathBuilder::stroke(px(1.8));
                                        for i in 0..=steps {
                                            let t = i as f32 / steps as f32;
                                            let y = eval_tone_curve(&curve, t);
                                            let pt = point(px(bx + t * bw), px(by + (1.0 - y) * bh));
                                            if i == 0 {
                                                stroke.move_to(pt);
                                            } else {
                                                stroke.line_to(pt);
                                            }
                                        }
                                        if let Ok(path) = stroke.build() {
                                            window.paint_path(path, rgb(ch_hex));
                                        }
                                    },
                                )
                                .size_full(),
                            )
                            // 5 Draggable Control Point Nodes
                            .children((0..5).map(|i| {
                                let x_frac = i as f32 * 0.25;
                                let y_frac = 1.0 - curve[i].clamp(0.0, 1.0);
                                let is_dragging = active_pt == Some(i);
                                let is_modified = (curve[i] - DEFAULT_TONE_CURVE[i]).abs() > 0.01;
                                let dot_sz = if is_dragging { 11.0 } else { 9.0 };
                                let half = dot_sz * 0.5;
                                div()
                                    .absolute()
                                    .left(relative(x_frac))
                                    .top(relative(y_frac))
                                    .ml(px(-half))
                                    .mt(px(-half))
                                    .size(px(dot_sz))
                                    .rounded_full()
                                    .bg(if is_dragging {
                                        rgb(0xffffff)
                                    } else if is_modified {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(0x1f2937)
                                    })
                                    .border_2()
                                    .border_color(if is_dragging {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(0xe5e7eb)
                                    })
                            })),
                    ),
            )
            // Compact label + value readout row
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_0p5()
                    .children((0..5).map(|i| {
                        let v = (curve[i].clamp(0.0, 1.0) * 100.0).round() as i32;
                        let is_active = active_pt == Some(i);
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .child(
                                div()
                                    .text_size(px(9.5))
                                    .text_color(if is_active {
                                        rgb(0x93c5fd)
                                    } else {
                                        rgb(TEXT_MUTED)
                                    })
                                    .child(labels[i]),
                            )
                            .child(
                                div()
                                    .text_size(px(9.0))
                                    .text_color(if is_active {
                                        rgb(TEXT_PRIMARY)
                                    } else {
                                        rgb(TEXT_SECONDARY)
                                    })
                                    .child(format!("{v}")),
                            )
                    })),
            )
    }



    /// Hovering glass HUD over the Develop canvas showing live AI mask model download progress,
    /// a Cancel button, retry on failure, and a brief auto-dismissing "Model Ready" confirmation
    /// (SwiftUI `aiMaskModelDownloadOverlay`, PR #167).
    fn render_ai_mask_download_overlay(
        &self,
        banner: crate::ai_mask_downloads::AiMaskDownloadBanner,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        use crate::ai_mask_downloads::AiMaskDownloadBannerKind;
        let title = banner.title();
        let subtitle = banner.subtitle();
        let kinds: Vec<crate::ai_masking::AiMaskModelKind> = banner.kinds().to_vec();

        let dismiss_btn = |cx: &mut Context<Self>| {
            div()
                .id("ai-dl-banner-dismiss")
                .size(px(20.0))
                .flex_shrink_0()
                .rounded_sm()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(|s| s.bg(rgb(0x34343c)))
                .tooltip(make_tooltip(tr!("Dismiss")))
                .on_click(cx.listener(|app, _, _, cx| {
                    app.dismiss_ai_mask_download_banner(cx);
                }))
                .child(icons::icon(icons::CLOSE_X, 9.0, TEXT_MUTED))
        };
        let pill_btn = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .flex_shrink_0()
                .px_2()
                .py(px(3.0))
                .rounded_md()
                .bg(rgb(0x2c2c34))
                .border_1()
                .border_color(rgb(0x45454f))
                .hover(|s| s.bg(rgb(0x383842)))
                .text_size(px(10.5))
                .text_color(rgb(TEXT_PRIMARY))
                .cursor_pointer()
                .child(label)
        };

        let body = match banner.kind {
            AiMaskDownloadBannerKind::Downloading {
                fraction, preparing, ..
            } => {
                let pct = (fraction * 100.0).round() as i32;
                let cancel_kinds = kinds.clone();
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(icons::icon(icons::ARROW_DOWN, 16.0, ACCENT_BLUE))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .child(title),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_size(px(11.0))
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .child(if preparing {
                                                tr!("Preparing…").to_string()
                                            } else {
                                                format!("{pct}%")
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .h(px(4.0))
                                    .rounded_full()
                                    .bg(rgb(0x16161a))
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .h_full()
                                            .rounded_full()
                                            .bg(rgb(ACCENT_BLUE))
                                            .w(gpui::relative(fraction.clamp(0.0, 1.0))),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(rgb(TEXT_MUTED))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(subtitle),
                            ),
                    )
                    .child(
                        pill_btn("ai-dl-banner-cancel", tr!("Cancel")).on_click(cx.listener(
                            move |app, _, _, cx| {
                                app.cancel_ai_mask_banner_downloads(&cancel_kinds, cx);
                            },
                        )),
                    )
                    .into_any_element()
            }
            AiMaskDownloadBannerKind::Ready { .. } => div()
                .flex()
                .items_center()
                .gap_3()
                .child(icons::icon(icons::CHECK, 16.0, ACCENT_GREEN))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(TEXT_PRIMARY))
                                .child(title),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(rgb(TEXT_SECONDARY))
                                .child(subtitle),
                        ),
                )
                .child(dismiss_btn(cx))
                .into_any_element(),
            AiMaskDownloadBannerKind::Failed { .. } => {
                let retry_kinds = kinds.clone();
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(icons::icon(icons::ALERT_TRIANGLE, 16.0, ACCENT_ORANGE))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child(title),
                            )
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .line_clamp(2)
                                    .child(subtitle),
                            ),
                    )
                    .child(
                        pill_btn("ai-dl-banner-retry", tr!("Try Again")).on_click(cx.listener(
                            move |app, _, window, cx| {
                                app.retry_ai_mask_banner_downloads(&retry_kinds, window, cx);
                            },
                        )),
                    )
                    .child(dismiss_btn(cx))
                    .into_any_element()
            }
        };

        div()
            .id("ai-mask-download-overlay")
            .w_full()
            .max_w(px(420.0))
            .px(px(14.0))
            .py(px(10.0))
            .rounded_xl()
            .bg(rgba(0x1e1e24f2))
            .border_1()
            .border_color(rgb(0x3a3a44))
            .shadow_lg()
            .cursor(gpui::CursorStyle::Arrow)
            // Keep clicks on the HUD from reaching the canvas (crop, AI clicks, brush strokes).
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(body)
            .into_any_element()
    }

    pub(super) fn render_edit_center(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let visible = self.visible_indices();
        let zoomed = self.zoom_level > 1.05;
        let bounds_cell = self.edit_viewport_bounds.clone();
        let edr_host_edit = self.edr_host.clone();
        let edit_hdr_linear = self.active_edit_edr_linear();
        let cur_edits_for_vp = self.current_edits();
        let active_layer_kind = self.selected_layer_id.and_then(|lid| {
            cur_edits_for_vp
                .layers
                .iter()
                .find(|l| l.id == lid)
                .map(|l| l.kind)
        });
        let layer_interactive = active_layer_kind.is_some_and(|k| {
            !matches!(k, MaskKind::Global | MaskKind::Lut)
                && (k != MaskKind::Brush || self.brush_painting)
        });
        let crop_interactive = self.show_crop_panel && !zoomed;
        let wb_mode = self.wb_eyedropper_active;

        // Compute interactive crop overlay rectangle in viewport pixels when Crop panel is open
        let crop_overlay_px: Option<(f32, f32, f32, f32, f32, f32, f32, f32)> =
            if crop_interactive {
                let bounds = self.edit_viewport_bounds.get();
                let bw: f32 = bounds.size.width.into();
                let bh: f32 = bounds.size.height.into();
                self.working.as_ref().filter(|_| bw > 10.0 && bh > 10.0).map(|working| {
                    let (rw, rh) = if cur_edits_for_vp.rotation_quarter_turns % 2 == 1 {
                        (working.linear.height as f32, working.linear.width as f32)
                    } else {
                        (working.linear.width as f32, working.linear.height as f32)
                    };
                    let img_aspect = rw.max(1.0) / rh.max(1.0);
                    let box_aspect = bw.max(1.0) / bh.max(1.0);
                    let (disp_w, disp_h) = if box_aspect > img_aspect {
                        (bh * img_aspect, bh)
                    } else {
                        (bw, bw / img_aspect)
                    };
                    let ox = (bw - disp_w) * 0.5 + 16.0;
                    let oy = (bh - disp_h) * 0.5 + 16.0;
                    let c = cur_edits_for_vp.crop.sanitized();
                    (
                        ox,
                        oy,
                        disp_w,
                        disp_h,
                        ox + c.x * disp_w,
                        oy + c.y * disp_h,
                        (c.w * disp_w).max(16.0),
                        (c.h * disp_h).max(16.0),
                    )
                })
            } else {
                None
            };

        let viewport = div()
            .id("edit-viewport")
            .flex_1()
            .w_full()
            .bg(rgb(BG_CANVAS))
            .relative()
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .p_4()
            .cursor(if wb_mode || crop_interactive || layer_interactive {
                gpui::CursorStyle::Crosshair
            } else if zoomed {
                gpui::CursorStyle::OpenHand
            } else {
                gpui::CursorStyle::PointingHand
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|app, ev: &MouseDownEvent, window, cx| {
                    app.update_edit_cursor_local(ev.position, cx);
                    let mx: f32 = ev.position.x.into();
                    let my: f32 = ev.position.y.into();

                    if app.wb_eyedropper_active {
                        if let Some((vx, vy)) = app.map_edit_viewport_point(mx, my) {
                            app.apply_wb_eyedropper_at(vx, vy, window, cx);
                        }
                        return;
                    }

                    if app.show_crop_panel && app.zoom_level <= 1.05 {
                        if let Some((vx, vy)) = app.map_edit_viewport_point(mx, my) {
                            app.begin_interactive_crop_drag(vx, vy);
                            cx.notify();
                        }
                        return;
                    }

                    // Alt-drag (or a drag with Space held) pans even while a layer tool is
                    // active when zoomed in
                    if app.zoom_level > 1.05 && (ev.modifiers.alt || app.structure.develop.space_held) {
                        app.pan_drag_start = Some((mx, my, app.pan_x, app.pan_y));
                        return;
                    }

                    if let Some(lid) = app.selected_layer_id {
                        let kind = app
                            .current_edits()
                            .layers
                            .iter()
                            .find(|l| l.id == lid)
                            .map(|l| l.kind);
                        if let (Some(k), Some(pt)) = (kind, app.map_edit_viewport_point(mx, my)) {
                            if (k == MaskKind::Brush || k == MaskKind::AiMask) && app.brush_painting {
                                app.drag_start_edits = Some(app.current_edits());
                                app.layer_canvas_dragging = true;
                                app.layer_drag_start = None;
                                app.paint_brush_stroke_to(pt, window, cx);
                                return;
                            } else if k == MaskKind::AiMask {
                                app.begin_ai_box_or_click_drag(mx, my);
                                cx.notify();
                                return;
                            } else if !matches!(k, MaskKind::Brush | MaskKind::AiMask | MaskKind::Global | MaskKind::Lut) {
                                app.drag_start_edits = Some(app.current_edits());
                                app.layer_canvas_dragging = true;
                                app.layer_drag_start = Some(pt);
                                app.update_shape_layer_drag(pt, pt, window, cx);
                                return;
                            }
                        }
                    }

                    if app.is_speed_edit_active() && app.zoom_level <= 1.05 {
                        if app.drag_start_edits.is_none() {
                            app.drag_start_edits = Some(app.current_edits());
                        }
                        let cur_val = app.slider_current_value(app.speed_edit_param);
                        app.speed_edit_drag = Some((mx, cur_val));
                        cx.notify();
                        return;
                    }

                    if ev.click_count >= 2 {
                        app.toggle_zoom(cx);
                    } else if app.zoom_level > 1.05 {
                        app.pan_drag_start = Some((mx, my, app.pan_x, app.pan_y));
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|app, ev: &MouseDownEvent, window, cx| {
                    if let Some(lid) = app.selected_layer_id {
                        let is_ai = app
                            .current_edits()
                            .layers
                            .iter()
                            .any(|l| l.id == lid && l.kind == MaskKind::AiMask);
                        if is_ai && !app.brush_painting && !app.show_crop_panel {
                            let mx: f32 = ev.position.x.into();
                            let my: f32 = ev.position.y.into();
                            if let Some(pt) = app.map_edit_viewport_point(mx, my) {
                                cx.stop_propagation();
                                let (fx, fy) = app.ai_viewport_point_to_full(pt.0, pt.1);
                                app.add_ai_mask_point_prompt(fx, fy, false, window, cx);
                            }
                        }
                    }
                }),
            )
            .on_scroll(cx.listener(|app, ev: &ScrollEvent, window, cx| {
                if !app.apply_speed_edit_scroll(ev, window, cx) {
                    app.handle_viewport_scroll(ev, cx);
                }
            }))
            .child(
                canvas(
                    move |bounds, _, _| {
                        bounds_cell.set(bounds);
                    },
                    move |bounds, _, window, _| {
                        if let Some(ref host) = edr_host_edit {
                            if let Some(ref lin) = edit_hdr_linear {
                                host.present_linear(lin, bounds, window.scale_factor());
                            } else {
                                host.set_hidden(true);
                            }
                        }
                    },
                )
                .absolute()
                .inset_4(),
            )
            .child({
                let preview_arc = self.rendered_preview.as_ref().or_else(|| {
                    self.editing_path.as_ref().and_then(|p| {
                        self.preview_cache
                            .get(p)
                            .map(|(_, _, arc)| arc)
                            .or_else(|| self.thumbnails.get(p).map(|t| &t.image))
                    })
                });
                let partner_preview = if self.develop_color_match_compare {
                    self.develop_color_match_partner_index().and_then(|idx| {
                        let p = &self.photos.get(idx)?.path;
                        let img = self
                            .preview_cache
                            .get(p)
                            .map(|(_, _, arc)| arc.clone())
                            .or_else(|| self.thumbnails.get(p).map(|t| t.image.clone()))?;
                        let fname = self.photos[idx].file_name.clone();
                        Some((img, fname))
                    })
                } else {
                    None
                };
                match preview_arc {
                    Some(img_arc) => {
                        if let Some((partner_img, partner_name)) = partner_preview {
                            div()
                                .size_full()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .h_full()
                                        .relative()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(
                                            img(img_arc.clone())
                                                .size_full()
                                                .object_fit(ObjectFit::Contain),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .h_full()
                                        .relative()
                                        .border_l_1()
                                        .border_color(rgb(0x2e2e36))
                                        .pl_2()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(
                                            img(partner_img)
                                                .size_full()
                                                .object_fit(ObjectFit::Contain),
                                        )
                                        .child(
                                            div()
                                                .absolute()
                                                .top(px(8.0))
                                                .right(px(8.0))
                                                .px_2()
                                                .py(px(2.0))
                                                .rounded_sm()
                                                .bg(rgba(0x141416d8))
                                                .border_1()
                                                .border_color(rgb(0x3a3a44))
                                                .text_xs()
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .child(tr!("Ref: %@", partner_name)),
                                        ),
                                )
                                .into_any_element()
                        } else if zoomed {
                            div()
                                .w(relative(self.zoom_level))
                                .h(relative(self.zoom_level))
                                .flex_shrink_0()
                                .ml(px(self.pan_x))
                                .mt(px(self.pan_y))
                                .relative()
                                .child(
                                    img(img_arc.clone())
                                        .size_full()
                                        .object_fit(ObjectFit::Contain),
                                )
                                .children(super::image_scaling::nearest_overlay(
                                    "develop",
                                    img_arc.clone(),
                                    cx.entity_id(),
                                ))
                                .into_any_element()
                        } else {
                            div()
                                .size_full()
                                .relative()
                                .child(
                                    img(img_arc.clone())
                                        .size_full()
                                        .object_fit(ObjectFit::Contain),
                                )
                                .children(super::image_scaling::nearest_overlay(
                                    "develop",
                                    img_arc.clone(),
                                    cx.entity_id(),
                                ))
                                .into_any_element()
                        }
                    }
                    None => div()
                        .text_sm()
                        .text_color(rgb(TEXT_MUTED))
                        .child(tr!("Developing photo..."))
                        .into_any_element(),
                }
            })
            // Interactive on-canvas Crop overlay (Rule-of-Thirds + 4 corner handles)
            .when_some(
                crop_overlay_px,
                |vp, (ox, oy, dw, dh, cx0, cy0, cw, ch)| {
                    let right_w = ((ox + dw) - (cx0 + cw)).max(0.0);
                    let bottom_h = ((oy + dh) - (cy0 + ch)).max(0.0);
                    vp
                        // Dark outside-crop scrim (top, bottom, left, right)
                        .child(
                            div()
                                .absolute()
                                .left(px(ox))
                                .top(px(oy))
                                .w(px(dw))
                                .h(px((cy0 - oy).max(0.0)))
                                .bg(rgba(0x00000088)),
                        )
                        .child(
                            div()
                                .absolute()
                                .left(px(ox))
                                .top(px(cy0 + ch))
                                .w(px(dw))
                                .h(px(bottom_h))
                                .bg(rgba(0x00000088)),
                        )
                        .child(
                            div()
                                .absolute()
                                .left(px(ox))
                                .top(px(cy0))
                                .w(px((cx0 - ox).max(0.0)))
                                .h(px(ch))
                                .bg(rgba(0x00000088)),
                        )
                        .child(
                            div()
                                .absolute()
                                .left(px(cx0 + cw))
                                .top(px(cy0))
                                .w(px(right_w))
                                .h(px(ch))
                                .bg(rgba(0x00000088)),
                        )
                        // Active crop frame + Rule-of-Thirds lines + full edge/corner resize cursors (PR #147)
                        .child(
                            div()
                                .absolute()
                                .left(px(cx0))
                                .top(px(cy0))
                                .w(px(cw))
                                .h(px(ch))
                                .border_2()
                                .border_color(rgb(0xffffff))
                                .cursor(if self.crop_drag_kind.is_some() {
                                    gpui::CursorStyle::ClosedHand
                                } else {
                                    gpui::CursorStyle::OpenHand
                                })
                                .child(
                                    div()
                                        .absolute()
                                        .left(relative(1.0 / 3.0))
                                        .top_0()
                                        .bottom_0()
                                        .w(px(1.0))
                                        .bg(rgba(0xffffff55)),
                                )
                                .child(
                                    div()
                                        .absolute()
                                        .left(relative(2.0 / 3.0))
                                        .top_0()
                                        .bottom_0()
                                        .w(px(1.0))
                                        .bg(rgba(0xffffff55)),
                                )
                                .child(
                                    div()
                                        .absolute()
                                        .top(relative(1.0 / 3.0))
                                        .left_0()
                                        .right_0()
                                        .h(px(1.0))
                                        .bg(rgba(0xffffff55)),
                                )
                                .child(
                                    div()
                                        .absolute()
                                        .top(relative(2.0 / 3.0))
                                        .left_0()
                                        .right_0()
                                        .h(px(1.0))
                                        .bg(rgba(0xffffff55)),
                                )
                                // 4 edge resize bands with native directional cursors
                                .child(
                                    div()
                                        .absolute()
                                        .top(px(-4.0))
                                        .left(px(10.0))
                                        .right(px(10.0))
                                        .h(px(8.0))
                                        .cursor(gpui::CursorStyle::ResizeUpDown),
                                )
                                .child(
                                    div()
                                        .absolute()
                                        .bottom(px(-4.0))
                                        .left(px(10.0))
                                        .right(px(10.0))
                                        .h(px(8.0))
                                        .cursor(gpui::CursorStyle::ResizeUpDown),
                                )
                                .child(
                                    div()
                                        .absolute()
                                        .left(px(-4.0))
                                        .top(px(10.0))
                                        .bottom(px(10.0))
                                        .w(px(8.0))
                                        .cursor(gpui::CursorStyle::ResizeLeftRight),
                                )
                                .child(
                                    div()
                                        .absolute()
                                        .right(px(-4.0))
                                        .top(px(10.0))
                                        .bottom(px(10.0))
                                        .w(px(8.0))
                                        .cursor(gpui::CursorStyle::ResizeLeftRight),
                                )
                                // 4 corner handles with diagonal resize cursors
                                .child(
                                    div()
                                        .absolute()
                                        .top(px(-6.0))
                                        .left(px(-6.0))
                                        .size(px(12.0))
                                        .rounded_sm()
                                        .bg(rgb(ACCENT_BLUE))
                                        .border_1()
                                        .border_color(rgb(0xffffff))
                                        .cursor(gpui::CursorStyle::ResizeUpLeftDownRight),
                                )
                                .child(
                                    div()
                                        .absolute()
                                        .top(px(-6.0))
                                        .right(px(-6.0))
                                        .size(px(12.0))
                                        .rounded_sm()
                                        .bg(rgb(ACCENT_BLUE))
                                        .border_1()
                                        .border_color(rgb(0xffffff))
                                        .cursor(gpui::CursorStyle::ResizeUpRightDownLeft),
                                )
                                .child(
                                    div()
                                        .absolute()
                                        .bottom(px(-6.0))
                                        .left(px(-6.0))
                                        .size(px(12.0))
                                        .rounded_sm()
                                        .bg(rgb(ACCENT_BLUE))
                                        .border_1()
                                        .border_color(rgb(0xffffff))
                                        .cursor(gpui::CursorStyle::ResizeUpRightDownLeft),
                                )
                                .child(
                                    div()
                                        .absolute()
                                        .bottom(px(-6.0))
                                        .right(px(-6.0))
                                        .size(px(12.0))
                                        .rounded_sm()
                                        .bg(rgb(ACCENT_BLUE))
                                        .border_1()
                                        .border_color(rgb(0xffffff))
                                        .cursor(gpui::CursorStyle::ResizeUpLeftDownRight),
                                ),
                        )
                },
            )
            // Live AI Mask drag-box & prompt markers overlay (Click or Drag-to-Box)
            .when_some(
                self.edit_viewport_image_rect().and_then(|(ox, oy, dw, dh)| {
                    let lid = self.selected_layer_id?;
                    let cur = self.current_edits();
                    let layer = cur
                        .layers
                        .iter()
                        .find(|l| l.id == lid && l.kind == MaskKind::AiMask)?;
                    if self.brush_painting || self.show_crop_panel {
                        return None;
                    }
                    let projected = if cur.crop.is_full() {
                        layer.clone()
                    } else {
                        layer.project_into_crop(cur.crop)
                    };
                    let live_box = self.ai_box_drag_start.zip(self.ai_box_drag_curr).and_then(
                        |(a, b)| crate::ai_masking::AiMaskPromptBox::from_corners(a, b),
                    );
                    if live_box.is_none()
                        && (!self.show_mask_overlay
                            || (projected.ai_box.is_none() && projected.ai_points.is_empty()))
                    {
                        return None;
                    }
                    let visible_points: Vec<_> = projected
                        .ai_points
                        .into_iter()
                        .filter(|p| (0.0..=1.0).contains(&p.x) && (0.0..=1.0).contains(&p.y))
                        .collect();
                    Some((ox, oy, dw, dh, live_box, projected.ai_box, visible_points))
                }),
                |vp, (ox, oy, dw, dh, live_box, saved_box, points)| {
                    vp.when_some(saved_box, |vp, b| {
                        let x0 = ox + b.x * dw;
                        let y0 = oy + b.y * dh;
                        let bw = (b.width * dw).max(4.0);
                        let bh = (b.height * dh).max(4.0);
                        vp.child(
                            div()
                                .absolute()
                                .left(px(x0))
                                .top(px(y0))
                                .w(px(bw))
                                .h(px(bh))
                                .border_1()
                                .border_color(rgba(0x60a5facc))
                                .bg(rgba(0x3b82f614)),
                        )
                    })
                    .when_some(live_box, |vp, b| {
                        let x0 = ox + b.x * dw;
                        let y0 = oy + b.y * dh;
                        let bw = (b.width * dw).max(4.0);
                        let bh = (b.height * dh).max(4.0);
                        vp.child(
                            div()
                                .absolute()
                                .left(px(x0))
                                .top(px(y0))
                                .w(px(bw))
                                .h(px(bh))
                                .border_2()
                                .border_color(rgb(0x38bdf8))
                                .bg(rgba(0x38bdf822)),
                        )
                    })
                    .children(points.into_iter().map(move |pt| {
                        let cx_px = ox + pt.x * dw;
                        let cy_px = oy + pt.y * dh;
                        let fill = if pt.positive {
                            rgb(0x22c55e)
                        } else {
                            rgb(0xef4444)
                        };
                        div()
                            .absolute()
                            .left(px(cx_px - 6.0))
                            .top(px(cy_px - 6.0))
                            .size(px(12.0))
                            .rounded_full()
                            .bg(fill)
                            .border_1()
                            .border_color(rgb(0xffffff))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(9.0))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(0xffffff))
                            .child(if pt.positive { "+" } else { "−" })
                    }))
                },
            )
            // Live dual-ring Brush Width (outer) + Feather/Hardness (inner) preview
            .when_some(
                self.compute_brush_preview_rings(),
                |vp, (cx_px, cy_px, outer_r, inner_r)| {
                    let outer_d = (outer_r * 2.0).max(6.0);
                    let inner_d = (inner_r * 2.0).max(2.0);
                    let is_erase = self.brush_erase;
                    let outer_col = if is_erase {
                        rgba(0xf97316e8)
                    } else {
                        rgba(0xffffffe8)
                    };
                    let inner_col = if is_erase {
                        rgba(0xf9731680)
                    } else {
                        rgba(0xffffff78)
                    };
                    let show_inner = (outer_r - inner_r) >= 2.5 && inner_r >= 2.0;

                    vp.child(
                        // Outer dark contrast halo so ring is crisp over bright skies too
                        div()
                            .absolute()
                            .left(px(cx_px - outer_r - 1.0))
                            .top(px(cy_px - outer_r - 1.0))
                            .size(px(outer_d + 2.0))
                            .rounded_full()
                            .border_1()
                            .border_color(rgba(0x00000090))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                // Main outer width ring
                                div()
                                    .size(px(outer_d))
                                    .rounded_full()
                                    .border_1()
                                    .border_color(outer_col)
                                    .relative()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    // Inner feather boundary ring
                                    .when(show_inner, |ring| {
                                        ring.child(
                                            div()
                                                .size(px(inner_d))
                                                .rounded_full()
                                                .border_1()
                                                .border_color(inner_col),
                                        )
                                    })
                                    // Center dot
                                    .child(
                                        div()
                                            .absolute()
                                            .size(px(3.0))
                                            .rounded_full()
                                            .bg(outer_col),
                                    ),
                            ),
                    )
                },
            )
            .when(self.is_speed_edit_active(), |vp| {
                let param = self.speed_edit_param;
                let cur_val = self.slider_current_value(param);
                let (min_v, max_v) = param.range();
                let norm = ((cur_val - min_v) / (max_v - min_v).max(1e-4)).clamp(0.0, 1.0);
                let is_bipolar = min_v < 0.0 && max_v > 0.0;
                let zero_norm = ((-min_v) / (max_v - min_v).max(1e-4)).clamp(0.0, 1.0);
                let (fill_left, fill_w) = if is_bipolar {
                    if norm >= zero_norm {
                        (zero_norm, norm - zero_norm)
                    } else {
                        (norm, zero_norm - norm)
                    }
                } else {
                    (0.0, norm)
                };
                let is_held = self.speed_edit_held_key.is_some();
                let is_pinned = self.speed_edit_pinned;

                vp.child(
                    div()
                        .absolute()
                        .bottom(px(16.0))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .id("speed-edit-hud")
                                .px_3()
                                .py_2()
                                .rounded_md()
                                .bg(rgba(0x141418eb))
                                .border_1()
                                .border_color(if is_held {
                                    rgb(ACCENT_ORANGE)
                                } else {
                                    rgb(ACCENT_BLUE)
                                })
                                .shadow_lg()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .min_w(px(300.0))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_3()
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_1p5()
                                                .child(
                                                    div()
                                                        .px_1p5()
                                                        .py(px(1.0))
                                                        .rounded_sm()
                                                        .bg(if is_held {
                                                            rgb(ACCENT_ORANGE)
                                                        } else {
                                                            rgb(ACCENT_BLUE)
                                                        })
                                                        .text_xs()
                                                        .font_weight(gpui::FontWeight::BOLD)
                                                        .text_color(rgb(0xffffff))
                                                        .child(tr!("SPEED EDIT")),
                                                )
                                                .child(
                                                    div()
                                                        .text_sm()
                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .child(crate::l10n::tr(param.label())),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .text_sm()
                                                        .font_weight(gpui::FontWeight::BOLD)
                                                        .text_color(rgb(0x93c5fd))
                                                        .child(param.format_value(cur_val)),
                                                )
                                                .child(
                                                    div()
                                                        .id("speed-edit-reset-param")
                                                        .px_1p5()
                                                        .py(px(1.0))
                                                        .rounded_sm()
                                                        .bg(rgb(0x27272c))
                                                        .hover(|s| s.bg(rgb(0x3a3a42)))
                                                        .text_xs()
                                                        .text_color(rgb(TEXT_SECONDARY))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(
                                                            move |app, _, window, cx| {
                                                                let p = app.speed_edit_param;
                                                                let prev = app.current_edits();
                                                                app.set_slider_value(
                                                                    p,
                                                                    p.default_value(),
                                                                    true,
                                                                    window,
                                                                    cx,
                                                                );
                                                                if let Some(path) =
                                                                    app.editing_path.clone()
                                                                    && prev != app.current_edits()
                                                                {
                                                                    app.push_edit_undo(&path, prev);
                                                                    app.invalidate_preview_cache(
                                                                        &path, window,
                                                                    );
                                                                }
                                                            },
                                                        ))
                                                        .child("↺"),
                                                ),
                                        ),
                                )
                                // Visual scrub bar
                                .child(
                                    div()
                                        .w_full()
                                        .h(px(6.0))
                                        .rounded_full()
                                        .bg(rgb(0x2a2a32))
                                        .relative()
                                        .when(is_bipolar, |bar| {
                                            bar.child(
                                                div()
                                                    .absolute()
                                                    .left(relative(zero_norm))
                                                    .top_0()
                                                    .bottom_0()
                                                    .w(px(1.0))
                                                    .bg(rgba(0xffffff66)),
                                            )
                                        })
                                        .child(
                                            div()
                                                .absolute()
                                                .left(relative(fill_left))
                                                .top_0()
                                                .bottom_0()
                                                .w(relative(fill_w))
                                                .rounded_full()
                                                .bg(if is_held {
                                                    rgb(ACCENT_ORANGE)
                                                } else {
                                                    rgb(ACCENT_BLUE)
                                                }),
                                        )
                                        .child(
                                            div()
                                                .absolute()
                                                .left(relative(norm))
                                                .top(px(-3.0))
                                                .ml(px(-6.0))
                                                .size(px(12.0))
                                                .rounded_full()
                                                .bg(rgb(0xffffff))
                                                .border_2()
                                                .border_color(if is_held {
                                                    rgb(ACCENT_ORANGE)
                                                } else {
                                                    rgb(ACCENT_BLUE)
                                                }),
                                        ),
                                )
                                .when(is_pinned, |card| {
                                    card.child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .items_center()
                                            .gap_1()
                                            .children(SPEED_EDIT_SLOTS.iter().map(
                                                |&(key_lbl, short_lbl, slot_param)| {
                                                    let selected = slot_param == param;
                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "se-chip-{key_lbl}"
                                                        )))
                                                        .px_1p5()
                                                        .py(px(2.0))
                                                        .rounded_sm()
                                                        .cursor_pointer()
                                                        .bg(if selected {
                                                            rgb(0x253858)
                                                        } else {
                                                            rgb(0x222228)
                                                        })
                                                        .border_1()
                                                        .border_color(if selected {
                                                            rgb(ACCENT_BLUE)
                                                        } else {
                                                            rgb(0x34343e)
                                                        })
                                                        .hover(|s| s.bg(rgb(0x2e2e38)))
                                                        .text_xs()
                                                        .text_color(if selected {
                                                            rgb(0xffffff)
                                                        } else {
                                                            rgb(TEXT_SECONDARY)
                                                        })
                                                        .on_click(cx.listener(
                                                            move |app, _, _, cx| {
                                                                app.speed_edit_param = slot_param;
                                                                app.speed_edit_drag = None;
                                                                cx.notify();
                                                            },
                                                        ))
                                                        .child(format!("[{key_lbl}] {short_lbl}"))
                                                },
                                            )),
                                    )
                                }),
                        ),
                )
            })
            // Floating AI mask model download / ready / failed banner (PR #167)
            .when_some(self.ai_mask_downloads.banner().cloned(), |vp, banner| {
                let bottom = if self.show_crop_panel { 68.0 } else { 18.0 };
                vp.child(
                    div()
                        .absolute()
                        .bottom(px(bottom))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .px_4()
                        .child(self.render_ai_mask_download_overlay(banner, cx)),
                )
            })
            // Floating Bottom-Canvas Crop Toolbar (matching SwiftUI cropPreviewToolbar)
            .when(self.show_crop_panel && !self.is_speed_edit_active(), |vp| {
                let is_cropped = !cur_edits_for_vp.crop.is_full()
                    || cur_edits_for_vp.straighten_degrees.abs() > 0.01
                    || cur_edits_for_vp.rotation_quarter_turns != 0
                    || cur_edits_for_vp.flip_horizontal
                    || cur_edits_for_vp.flip_vertical;
                vp.child(
                    div()
                        .absolute()
                        .bottom(px(14.0))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .id("floating-crop-toolbar")
                                .px_3()
                                .py_1p5()
                                .rounded_lg()
                                .bg(rgba(0x1b1b20ee))
                                .border_1()
                                .border_color(rgb(0x3f3f4a))
                                .shadow_lg()
                                .flex()
                                .items_center()
                                .gap_2()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                // Crop icon + label
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .child(icons::icon(icons::CROP, 12.0, ACCENT_BLUE))
                                        .child(tr!("Crop")),
                                )
                                .child(div().w(px(1.0)).h(px(20.0)).bg(rgb(0x363640)))
                                // Aspect Ratio preset pills
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(3.0))
                                        .children(CropPreset::ALL.into_iter().map(|preset| {
                                            let cur_crop = cur_edits_for_vp.crop;
                                            let is_active = match preset.aspect_ratio() {
                                                None => cur_crop.is_full(),
                                                Some(target_ratio) => {
                                                    !cur_crop.is_full()
                                                        && self.working.as_ref().is_some_and(|w| {
                                                            let (rw, rh) =
                                                                if cur_edits_for_vp.rotation_quarter_turns
                                                                    % 2
                                                                    == 1
                                                                {
                                                                    (
                                                                        w.linear.height as f32,
                                                                        w.linear.width as f32,
                                                                    )
                                                                } else {
                                                                    (
                                                                        w.linear.width as f32,
                                                                        w.linear.height as f32,
                                                                    )
                                                                };
                                                            let actual = (rw * cur_crop.w)
                                                                / (rh * cur_crop.h).max(1.0);
                                                            (actual - target_ratio).abs() < 0.025
                                                        })
                                                }
                                            };
                                            let (icon_w, icon_h) = match preset.aspect_ratio() {
                                                None => (11.0_f32, 9.0_f32),
                                                Some(r) => {
                                                    let diag = 13.0_f32;
                                                    let h = diag / (r * r + 1.0).sqrt();
                                                    let w = (h * r).max(5.0);
                                                    (w.min(13.0), h.clamp(5.0, 11.0))
                                                }
                                            };
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "crop-{preset:?}"
                                                ))))
                                                .px_1p5()
                                                .py(px(2.0))
                                                .rounded_sm()
                                                .bg(if is_active {
                                                    rgb(0x23385c)
                                                } else {
                                                    rgb(0x282830)
                                                })
                                                .border_1()
                                                .border_color(if is_active {
                                                    rgb(ACCENT_BLUE)
                                                } else {
                                                    rgb(0x3a3a44)
                                                })
                                                .hover(|s| s.bg(rgb(0x32323c)))
                                                .flex()
                                                .items_center()
                                                .gap(px(4.0))
                                                .text_size(px(10.5))
                                                .text_color(if is_active {
                                                    rgb(0xffffff)
                                                } else {
                                                    rgb(TEXT_SECONDARY)
                                                })
                                                .cursor_pointer()
                                                .on_click(cx.listener(
                                                    move |app, _, window, cx| {
                                                        app.apply_crop_preset(preset, window, cx);
                                                    },
                                                ))
                                                .child(
                                                    div()
                                                        .w(px(icon_w))
                                                        .h(px(icon_h))
                                                        .rounded(px(1.5))
                                                        .border_1()
                                                        .border_color(if is_active {
                                                            rgb(0x93c5fd)
                                                        } else {
                                                            rgb(TEXT_MUTED)
                                                        }),
                                                )
                                                .child(preset.label())
                                        })),
                                )
                                .child(div().w(px(1.0)).h(px(20.0)).bg(rgb(0x363640)))
                                // Rotate & Flip icons
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(3.0))
                                        .child(
                                            div()
                                                .id("btn-rot-ccw")
                                                .size(px(22.0))
                                                .rounded_sm()
                                                .bg(rgb(0x2a2a32))
                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .tooltip(make_tooltip(tr!("Rotate 90° CCW ([)")))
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
                                                .child(icons::icon(
                                                    icons::ROTATE_CCW,
                                                    12.0,
                                                    TEXT_PRIMARY,
                                                )),
                                        )
                                        .child(
                                            div()
                                                .id("btn-rot-cw")
                                                .size(px(22.0))
                                                .rounded_sm()
                                                .bg(rgb(0x2a2a32))
                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .tooltip(make_tooltip(tr!("Rotate 90° CW (])")))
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
                                                .child(icons::icon(
                                                    icons::ROTATE_CW,
                                                    12.0,
                                                    TEXT_PRIMARY,
                                                )),
                                        )
                                        .child(
                                            div()
                                                .id("btn-flip-h")
                                                .size(px(22.0))
                                                .rounded_sm()
                                                .bg(if cur_edits_for_vp.flip_horizontal {
                                                    rgb(0x253858)
                                                } else {
                                                    rgb(0x2a2a32)
                                                })
                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .tooltip(make_tooltip(tr!("Flip Horizontal")))
                                                .on_click(cx.listener(|app, _, window, cx| {
                                                    app.update_current_edits(
                                                        |s| s.flip_horizontal = !s.flip_horizontal,
                                                        true,
                                                        window,
                                                        cx,
                                                    );
                                                }))
                                                .child(icons::icon(
                                                    icons::FLIP_H,
                                                    12.0,
                                                    TEXT_PRIMARY,
                                                )),
                                        )
                                        .child(
                                            div()
                                                .id("btn-flip-v")
                                                .size(px(22.0))
                                                .rounded_sm()
                                                .bg(if cur_edits_for_vp.flip_vertical {
                                                    rgb(0x253858)
                                                } else {
                                                    rgb(0x2a2a32)
                                                })
                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .tooltip(make_tooltip(tr!("Flip Vertical")))
                                                .on_click(cx.listener(|app, _, window, cx| {
                                                    app.update_current_edits(
                                                        |s| s.flip_vertical = !s.flip_vertical,
                                                        true,
                                                        window,
                                                        cx,
                                                    );
                                                }))
                                                .child(icons::icon(
                                                    icons::FLIP_V,
                                                    12.0,
                                                    TEXT_PRIMARY,
                                                )),
                                        ),
                                )
                                .child(div().w(px(1.0)).h(px(20.0)).bg(rgb(0x363640)))
                                // Inline Straighten Slider
                                .child(
                                    div()
                                        .w(px(136.0))
                                        .child(self.render_slider(SliderParam::Straighten, cx)),
                                )
                                .child(div().w(px(1.0)).h(px(20.0)).bg(rgb(0x363640)))
                                // Reset Crop + Done
                                .child(
                                    div()
                                        .id("btn-crop-reset")
                                        .h(px(24.0))
                                        .px_2()
                                        .rounded_sm()
                                        .bg(rgb(0x2a2a32))
                                        .border_1()
                                        .border_color(rgb(0x3d3d48))
                                        .when(is_cropped, |d| {
                                            d.hover(|s| s.bg(rgb(BG_CARD_HOVER))).cursor_pointer()
                                        })
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .text_xs()
                                        .text_color(if is_cropped {
                                            rgb(TEXT_PRIMARY)
                                        } else {
                                            rgb(TEXT_MUTED)
                                        })
                                        .when(is_cropped, |d| {
                                            d.on_click(cx.listener(|app, _, window, cx| {
                                                app.update_current_edits(
                                                    |s| {
                                                        s.crop = CropRect::default();
                                                        s.straighten_degrees = 0.0;
                                                        s.rotation_quarter_turns = 0;
                                                        s.flip_horizontal = false;
                                                        s.flip_vertical = false;
                                                    },
                                                    true,
                                                    window,
                                                    cx,
                                                );
                                            }))
                                        })
                                        .child(tr!("Reset")),
                                )
                                .child(
                                    div()
                                        .id("btn-crop-done")
                                        .h(px(24.0))
                                        .px_2p5()
                                        .rounded_sm()
                                        .bg(rgb(ACCENT_BLUE))
                                        .hover(|s| s.bg(rgb(0x2563eb)))
                                        .flex()
                                        .items_center()
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(0xffffff))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|app, _, window, cx| {
                                            app.show_crop_panel = false;
                                            app.reprocess_preview(window, cx);
                                        }))
                                        .child(tr!("Done")),
                                ),
                        ),
                )
            })
            // Top-right minimal Speed Edit icon button
            .child(
                div()
                    .absolute()
                    .top(px(12.0))
                    .right(px(12.0))
                    .id("edit-speed-edit-toggle")
                    .h(px(26.0))
                    .px(if self.is_speed_edit_active() { px(7.0) } else { px(6.0) })
                    .rounded_sm()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(4.0))
                    .cursor_pointer()
                    .bg(if self.is_speed_edit_active() {
                        rgba(0x1e3a5fe8)
                    } else {
                        rgba(0x141416d8)
                    })
                    .border_1()
                    .border_color(if self.is_speed_edit_active() {
                        rgb(ACCENT_BLUE)
                    } else {
                        rgb(0x34343e)
                    })
                    .hover(|s| s.bg(rgba(0x25252de8)))
                    .text_xs()
                    .text_color(if self.is_speed_edit_active() {
                        rgb(0xbfdbfe)
                    } else {
                        rgb(TEXT_SECONDARY)
                    })
                    .tooltip(make_tooltip(
                        tr!("Speed Edit [Q] — Hold Q/Y/L/N or Alt+letter + glide/scroll • Shift = fine • 0 = reset • Esc = close"),
                    ))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.speed_edit_pinned = !app.speed_edit_pinned;
                        app.speed_edit_drag = None;
                        cx.notify();
                    }))
                    .child(icons::icon(
                        icons::BOLT,
                        13.0,
                        if self.is_speed_edit_active() { 0x93c5fd } else { TEXT_SECONDARY },
                    ))
                    .when(self.is_speed_edit_active(), |d| {
                        d.child(format!(
                            "{} {}",
                            crate::l10n::tr(self.speed_edit_param.label()),
                            self.speed_edit_param
                                .format_value(self.slider_current_value(self.speed_edit_param))
                        ))
                    }),
            )
            // Top-left minimal wrapping status pills (full details in hover tooltips)
            .child(
                div()
                    .absolute()
                    .top(px(12.0))
                    .left(px(12.0))
                    .max_w(relative(0.75))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .when(
                        self.selected_indices.len() > 1 && self.selected_layer_id.is_none(),
                        |row| {
                            row.child(
                                div()
                                    .id("ed-pill-multiselect")
                                    .px_1p5()
                                    .py(px(2.5))
                                    .rounded_sm()
                                    .bg(rgba(0x1e293be8))
                                    .border_1()
                                    .border_color(rgb(ACCENT_BLUE))
                                    .text_xs()
                                    .text_color(rgb(0x93c5fd))
                                    .tooltip(make_tooltip(
                                        tr!("Multi-Select Global Editing: slider changes selectively update all selected photos"),
                                    ))
                                    .child(tr!("Multi-Edit (%lld photos)", self.selected_indices.len())),
                            )
                        },
                    )
                    .when(self.show_before, |row| {
                        row.child(
                            div()
                                .id("ed-pill-before")
                                .px_1p5()
                                .py(px(2.5))
                                .rounded_sm()
                                .bg(rgba(0x141416d8))
                                .border_1()
                                .border_color(rgb(ACCENT_ORANGE))
                                .text_xs()
                                .text_color(rgb(TEXT_PRIMARY))
                                .tooltip(make_tooltip(tr!("Showing original unedited photo (\\)")))
                                .child(tr!("Before")),
                        )
                    })
                    .when(self.show_before_split && !self.show_before, |row| {
                        row.child(
                            div()
                                .id("ed-pill-split")
                                .px_1p5()
                                .py(px(2.5))
                                .rounded_sm()
                                .bg(rgba(0x141416d8))
                                .border_1()
                                .border_color(rgb(ACCENT_BLUE))
                                .text_xs()
                                .text_color(rgb(0x93c5fd))
                                .tooltip(make_tooltip(tr!("Split Before | After comparison")))
                                .child(tr!("Split")),
                        )
                    })
                    .when(cur_edits_for_vp.hdr_enabled && !self.show_before, |row| {
                        let hdr_tip = if self.hdr_visualize_headroom {
                            tr!("HDR Headroom Map (+%.1f EV • Peak %.0f nits)", cur_edits_for_vp.hdr_headroom_stops, self.hdr_stats.peak_nits)
                        } else if self.active_edit_edr_linear().is_some()
                            && let Some(ref host) = self.edr_host
                        {
                            let (cur, _) = host.screen_edr_headroom();
                            tr!("HDR +%.1f EV (EDR %.1f× • Peak +%.1f EV)", cur_edits_for_vp.hdr_headroom_stops, cur, self.hdr_stats.peak_stops)
                        } else {
                            tr!("HDR +%.1f EV (SDR Preview • Peak +%.1f EV)", cur_edits_for_vp.hdr_headroom_stops, self.hdr_stats.peak_stops)
                        };
                        row.child(
                            div()
                                .id("ed-pill-hdr")
                                .px_1p5()
                                .py(px(2.5))
                                .rounded_sm()
                                .bg(rgba(0x132b3de8))
                                .border_1()
                                .border_color(rgb(0x38bdf8))
                                .text_xs()
                                .text_color(rgb(0x7dd3fc))
                                .tooltip(make_tooltip(hdr_tip))
                                .child(if self.hdr_visualize_headroom {
                                    tr!("HDR Map").to_string()
                                } else {
                                    format!("HDR +{:.1}", cur_edits_for_vp.hdr_headroom_stops)
                                }),
                        )
                    })
                    .when(self.show_clipping_overlay, |row| {
                        row.child(
                            div()
                                .id("ed-pill-clip")
                                .px_1p5()
                                .py(px(2.5))
                                .rounded_sm()
                                .bg(rgba(0x2a1416e0))
                                .border_1()
                                .border_color(rgb(0xef4444))
                                .text_xs()
                                .text_color(rgb(0xfca5a5))
                                .tooltip(make_tooltip(tr!("Highlight & Shadow Clipping Warning (J)")))
                                .child(tr!("Clip")),
                        )
                    })
                    .when(self.gamut_proof_target != GamutProofTarget::Off, |row| {
                        row.child(
                            div()
                                .id("ed-pill-gamut")
                                .px_1p5()
                                .py(px(2.5))
                                .rounded_sm()
                                .bg(rgba(0x321434e0))
                                .border_1()
                                .border_color(rgb(0xe879f9))
                                .text_xs()
                                .text_color(rgb(0xf5d0fe))
                                .tooltip(make_tooltip(tr!("Gamut Soft-Proof: %@ (%.1f%% out-of-gamut)", self.gamut_proof_target.label(), self.gamut_oob_pct)))
                                .child(format!(
                                    "{} {:.0}%",
                                    self.gamut_proof_target.label(),
                                    self.gamut_oob_pct
                                )),
                        )
                    })
                    .when(wb_mode, |row| {
                        row.child(
                            div()
                                .id("ed-pill-wb")
                                .px_1p5()
                                .py(px(2.5))
                                .rounded_sm()
                                .bg(rgba(0x1b2d4ae8))
                                .border_1()
                                .border_color(rgb(ACCENT_BLUE))
                                .flex()
                                .items_center()
                                .gap_1()
                                .text_xs()
                                .text_color(rgb(0xbfdbfe))
                                .tooltip(make_tooltip(tr!("White Balance Picker — click a neutral gray area on the photo")))
                                .child(icons::icon(icons::EYEDROPPER, 11.0, 0xbfdbfe))
                                .child("WB"),
                        )
                    })
                    .when(crop_interactive, |row| {
                        row.child(
                            div()
                                .id("ed-pill-crop")
                                .px_1p5()
                                .py(px(2.5))
                                .rounded_sm()
                                .bg(rgba(0x141416d8))
                                .border_1()
                                .border_color(rgb(ACCENT_GREEN))
                                .flex()
                                .items_center()
                                .gap_1()
                                .text_xs()
                                .text_color(rgb(0x86efac))
                                .tooltip(make_tooltip(tr!("Crop — drag corners or inside frame to adjust")))
                                .child(icons::icon(icons::CROP, 11.0, 0x86efac))
                                .child(tr!("Crop")),
                        )
                    })
                    .when(self.is_developing_raw, |row| {
                        row.child(
                            div()
                                .id("ed-pill-raw")
                                .px_1p5()
                                .py(px(2.5))
                                .rounded_sm()
                                .bg(rgba(0x141416d8))
                                .border_1()
                                .border_color(rgb(ACCENT_ORANGE))
                                .text_xs()
                                .text_color(rgb(TEXT_PRIMARY))
                                .child(tr!("Developing RAW…")),
                        )
                    })
                    .when(zoomed, |row| {
                        row.child(
                            div()
                                .id("ed-pill-zoom")
                                .px_1p5()
                                .py(px(2.5))
                                .rounded_sm()
                                .bg(rgba(0x141416d8))
                                .border_1()
                                .border_color(rgb(ACCENT_BLUE))
                                .flex()
                                .items_center()
                                .gap_1()
                                .text_xs()
                                .text_color(rgb(TEXT_PRIMARY))
                                .tooltip(make_tooltip(if layer_interactive {
                                    tr!("Paint active — Alt+drag to pan • Z to fit")
                                } else {
                                    tr!("Drag to pan • Z to fit")
                                }))
                                .when(layer_interactive, |d| {
                                    d.child(icons::icon(icons::BRUSH, 10.5, 0x93c5fd))
                                })
                                .child(format!("{:.0}%", self.zoom_level * 100.0)),
                        )
                    }),
            );

        let filmstrip = self.render_shared_filmstrip(&visible, true, cx);

        div()
            .flex_1()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(viewport)
            .child(filmstrip)
    }

}

#[cfg(test)]
mod l10n_tests {
    use super::*;

    /// Slider labels come from `SliderParam::label()` (English, in `types.rs`) and are
    /// translated where they are shown with `tr()`, so every one needs a catalog row.
    #[test]
    fn slider_labels_are_translated() {
        let tables = [
            include_str!(concat!(env!("OUT_DIR"), "/l10n_nb.json")),
            include_str!(concat!(env!("OUT_DIR"), "/l10n_de.json")),
            include_str!(concat!(env!("OUT_DIR"), "/l10n_fr.json")),
            include_str!(concat!(env!("OUT_DIR"), "/l10n_es.json")),
            include_str!(concat!(env!("OUT_DIR"), "/l10n_zh-Hans.json")),
        ]
        .map(|json| serde_json::from_str::<std::collections::HashMap<String, String>>(json).unwrap());
        let missing: Vec<&str> = SliderParam::all_params()
            .into_iter()
            .map(SliderParam::label)
            .filter(|label| tables.iter().any(|t| !t.contains_key(*label)))
            .collect();
        assert!(missing.is_empty(), "untranslated slider labels: {missing:?}");
    }
}
