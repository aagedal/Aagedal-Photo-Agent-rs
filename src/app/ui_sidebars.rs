use super::*;

impl PhotoApp {
    // Context-Aware Workspace Left Sidebar (3.0.0-beta.10):
    //   Planning -> Mini month calendar + Window missions + Quick mission presets
    //   Develop  -> Collapsible & reorderable multi-scope live sidebar + EXIF
    //   Default  -> Favorites + Locations + Trash + Activity + Single Scope + EXIF
    // -------------------------------------------------------------------------

    pub(super) fn render_workspace_sidebar(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        match self.mode {
            ViewMode::Planning => self.render_planning_sidebar(cx).into_any_element(),
            ViewMode::Edit => self.render_develop_scopes_sidebar(cx).into_any_element(),
            _ => self.render_left_sidebar(cx).into_any_element(),
        }
    }

    pub(super) fn render_develop_scopes_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let primary_path = self
            .primary_index
            .and_then(|i| self.photos.get(i))
            .map(|e| e.path.clone());
        let tech = primary_path
            .as_ref()
            .and_then(|p| self.technical_map.get(p))
            .cloned()
            .unwrap_or_default();
        let res_str = tech.oriented_resolution(None);
        let size_str = if tech.file_size_bytes > 0 {
            if tech.file_size_bytes >= 1024 * 1024 {
                Some(tr!("%.1f MB", tech.file_size_bytes as f64 / (1024.0 * 1024.0)))
            } else {
                Some(tr!("%lld KB", tech.file_size_bytes / 1024))
            }
        } else {
            None
        };
        let is_hdr_scale = self.scope_scale != ScopeScale::Sdr;
        let ordered_scopes = self.develop_scope_order.clone();
        let scope_count = ordered_scopes.len();

        let tech_row = |id_suffix: &'static str,
                        label: &'static str,
                        val: Option<String>,
                        cx: &mut Context<Self>| {
            val.map(|v| {
                let v_copy = v.clone();
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "dev-tech-{id_suffix}"
                    ))))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_1p5()
                    .px(px(2.0))
                    .py(px(0.5))
                    .rounded_sm()
                    .text_size(px(10.0))
                    .line_height(px(13.0))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(0x26262c)))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(v_copy.clone()));
                        app.status_message = tr!("Copied %@: %@", label, v_copy);
                        cx.notify();
                    }))
                    .child(div().flex_shrink_0().text_color(rgb(TEXT_MUTED)).child(label))
                    .child(
                        div()
                            .min_w_0()
                            .text_color(rgb(TEXT_PRIMARY))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(v),
                    )
            })
        };

        div()
            .w(px(236.0))
            .h_full()
            .flex_shrink_0()
            .bg(rgb(0x1b1b1e))
            .border_r_1()
            .border_color(rgb(0x2d2d33))
            .flex()
            .flex_col()
            .overflow_hidden()
            // Top: Collapsible & Reorderable Multi-Scope Stack
            .child(
                div()
                    .id("develop-multi-scopes-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .p_2p5()
                    .flex()
                    .flex_col()
                    .gap_2()
                    // Dynamic range scale selector (SDR / +Stops / PQ Nits)
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap_1()
                            .children(ScopeScale::ALL.into_iter().map(|sc_scale| {
                                let active = self.scope_scale == sc_scale;
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "dev-sc-scale-{sc_scale:?}"
                                    ))))
                                    .flex_1()
                                    .py(px(2.0))
                                    .rounded_sm()
                                    .flex()
                                    .justify_center()
                                    .text_size(px(9.5))
                                    .cursor_pointer()
                                    .bg(if active {
                                        if sc_scale == ScopeScale::Sdr {
                                            rgb(BG_CARD_HOVER)
                                        } else {
                                            rgb(0x1f3652)
                                        }
                                    } else {
                                        rgb(BG_SIDEBAR)
                                    })
                                    .border_1()
                                    .border_color(if active && sc_scale != ScopeScale::Sdr {
                                        rgb(0x38bdf8)
                                    } else {
                                        rgb(0x2d2d35)
                                    })
                                    .text_color(if active {
                                        if sc_scale == ScopeScale::Sdr {
                                            rgb(TEXT_PRIMARY)
                                        } else {
                                            rgb(0x7dd3fc)
                                        }
                                    } else {
                                        rgb(TEXT_MUTED)
                                    })
                                    .on_click(cx.listener(move |app, _, window, cx| {
                                        app.scope_scale = sc_scale;
                                        if app.working.is_some() {
                                            app.reprocess_preview(window, cx);
                                        } else {
                                            cx.notify();
                                        }
                                    }))
                                    .child(sc_scale.label())
                            })),
                    )
                    // Individual Collapsible + Reorderable Scope Cards
                    .children(ordered_scopes.into_iter().enumerate().map(|(pos, mode)| {
                        let expanded = self.develop_expanded_scopes.contains(&mode);
                        let card_h = match mode {
                            ScopeMode::Vectorscope => 196.0,
                            ScopeMode::Chromaticity => 184.0,
                            _ => 152.0,
                        };
                        let scope_img = self.develop_multi_scope_images.get(&mode).cloned();
                        let show_scale_badge =
                            expanded && matches!(mode, ScopeMode::Waveform | ScopeMode::Parade);

                        div()
                            .id(ElementId::Name(SharedString::from(format!(
                                "dev-scope-card-{mode:?}"
                            ))))
                            .flex_shrink_0()
                            .rounded_md()
                            .bg(rgb(0x212126))
                            .border_1()
                            .border_color(rgb(0x303038))
                            .flex()
                            .flex_col()
                            // Card header: chevron + label + SDR/HDR badge + reorder controls
                            .child(
                                div()
                                    .px_2()
                                    .py(px(5.5))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_1()
                                    .child(
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "dev-scope-toggle-{mode:?}"
                                            ))))
                                            .flex_1()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |app, _, window, cx| {
                                                app.toggle_develop_scope(mode, window, cx);
                                            }))
                                            .child(icons::icon(
                                                if expanded {
                                                    icons::CHEVRON_DOWN
                                                } else {
                                                    icons::CHEVRON_RIGHT
                                                },
                                                9.5,
                                                TEXT_SECONDARY,
                                            ))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(if expanded {
                                                        rgb(TEXT_PRIMARY)
                                                    } else {
                                                        rgb(TEXT_SECONDARY)
                                                    })
                                                    .child(mode.full_label()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(3.0))
                                            .when(show_scale_badge, |r| {
                                                r.child(
                                                    div()
                                                        .px_1()
                                                        .py(px(0.5))
                                                        .rounded_sm()
                                                        .bg(rgb(0x2a2a32))
                                                        .text_size(px(9.0))
                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                        .text_color(if is_hdr_scale {
                                                            rgb(ACCENT_ORANGE)
                                                        } else {
                                                            rgb(TEXT_SECONDARY)
                                                        })
                                                        .child(if is_hdr_scale { "HDR" } else { "SDR" }),
                                                )
                                            })
                                            .child(self.render_detached_scope_btn(
                                                "dev-sc",
                                                DetachedScopeWindowId {
                                                    context: DetachedScopeContext::Develop,
                                                    mode,
                                                },
                                                cx,
                                            ))
                                            .when(pos > 0, |r| {
                                                r.child(
                                                    div()
                                                        .id(ElementId::Name(SharedString::from(
                                                            format!("dev-scope-up-{mode:?}"),
                                                        )))
                                                        .px(px(2.0))
                                                        .rounded_sm()
                                                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                        .cursor_pointer()
                                                        .tooltip(make_tooltip(tr!("Move scope up")))
                                                        .on_click(cx.listener(move |app, _, _, cx| {
                                                            app.move_develop_scope(mode, -1, cx);
                                                        }))
                                                        .child(icons::icon(
                                                            icons::CHEVRON_UP,
                                                            9.0,
                                                            TEXT_MUTED,
                                                        )),
                                                )
                                            })
                                            .when(pos + 1 < scope_count, |r| {
                                                r.child(
                                                    div()
                                                        .id(ElementId::Name(SharedString::from(
                                                            format!("dev-scope-down-{mode:?}"),
                                                        )))
                                                        .px(px(2.0))
                                                        .rounded_sm()
                                                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                        .cursor_pointer()
                                                        .tooltip(make_tooltip(tr!("Move scope down")))
                                                        .on_click(cx.listener(move |app, _, _, cx| {
                                                            app.move_develop_scope(mode, 1, cx);
                                                        }))
                                                        .child(icons::icon(
                                                            icons::CHEVRON_DOWN,
                                                            9.0,
                                                            TEXT_MUTED,
                                                        )),
                                                )
                                            }),
                                    ),
                            )
                            .when(expanded, |card| {
                                card.child(
                                    div()
                                        .mx(px(5.0))
                                        .mb(px(5.0))
                                        .h(px(card_h))
                                        .rounded_sm()
                                        .overflow_hidden()
                                        .bg(rgb(0x0b0b0d))
                                        .border_1()
                                        .border_color(rgb(0x282830))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(match scope_img {
                                            Some(sc) => img(sc)
                                                .size_full()
                                                .object_fit(ObjectFit::Contain)
                                                .into_any_element(),
                                            None => div()
                                                .text_xs()
                                                .text_color(rgb(TEXT_MUTED))
                                                .child(tr!("Rendering…"))
                                                .into_any_element(),
                                        }),
                                )
                            })
                    }))
                    // Compact HDR peak telemetry footer
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_between()
                            .px(px(2.0))
                            .text_size(px(9.5))
                            .child(
                                div()
                                    .text_color(if self.hdr_stats.peak_stops > 0.05 {
                                        rgb(0x7dd3fc)
                                    } else {
                                        rgb(TEXT_MUTED)
                                    })
                                    .child(if self.hdr_stats.peak_stops > 0.05 {
                                        tr!("Peak +%.1f EV (%.0f nits)", self.hdr_stats.peak_stops, self.hdr_stats.peak_nits)
                                    } else {
                                        tr!("Peak %.0f nits (SDR)", self.hdr_stats.peak_nits)
                                    }),
                            )
                            .child(div().text_color(rgb(TEXT_MUTED)).child(
                                if self.hdr_stats.hdr_pixel_pct >= 0.1 {
                                    tr!("%.1f%% HDR", self.hdr_stats.hdr_pixel_pct)
                                } else {
                                    "0–100%".to_string()
                                },
                            )),
                    ),
            )
            // Bottom pinned Technical EXIF Inspector (collapsible to Essentials mode, PR #147)
            .child({
                let tech_expanded = self.technical_metadata_expanded;
                let cropped_str = primary_path
                    .as_ref()
                    .and_then(|p| self.edits.get(p))
                    .filter(|e| !e.crop.is_full() && tech.width > 0 && tech.height > 0)
                    .map(|e| {
                        let cw = (tech.width as f32 * e.crop.w).round().max(1.0) as u32;
                        let ch = (tech.height as f32 * e.crop.h).round().max(1.0) as u32;
                        format!("{cw} × {ch}")
                    });
                let bit_str = tech.bit_depth.map(|b| tr!("%lld-bit", b));
                let has_essentials = res_str.is_some()
                    || cropped_str.is_some()
                    || bit_str.is_some()
                    || tech.color_space.is_some();
                div()
                    .id("dev-sidebar-exif")
                    .flex_shrink_0()
                    .max_h(px(if tech_expanded { 210.0 } else { 96.0 }))
                    .overflow_y_scroll()
                    .border_t_1()
                    .border_color(rgb(0x2d2d33))
                    .p_2p5()
                    .flex()
                    .flex_col()
                    .gap(px(1.5))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .mb(px(2.0))
                            .child(
                                div()
                                    .id("dev-exif-hdr")
                                    .flex()
                                    .items_center()
                                    .gap(px(4.0))
                                    .text_size(px(9.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .cursor_pointer()
                                    .tooltip(make_tooltip(if tech_expanded {
                                        tr!("Collapse Technical Metadata to essentials")
                                    } else {
                                        tr!("Expand full Technical EXIF")
                                    }))
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.technical_metadata_expanded =
                                            !app.technical_metadata_expanded;
                                        app.save_workspace_settings();
                                        cx.notify();
                                    }))
                                    .child(icons::icon(
                                        if tech_expanded {
                                            icons::CHEVRON_DOWN
                                        } else {
                                            icons::CHEVRON_RIGHT
                                        },
                                        8.5,
                                        TEXT_MUTED,
                                    ))
                                    .child(tr!("TECHNICAL")),
                            )
                            .child(
                                div()
                                    .id("dev-btn-raw-json")
                                    .size(px(19.0))
                                    .rounded_sm()
                                    .bg(rgb(BG_CARD))
                                    .border_1()
                                    .border_color(rgb(BORDER_SUBTLE))
                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .tooltip(make_tooltip(tr!("Inspect Raw EXIF / XMP JSON")))
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.show_raw_metadata_modal = true;
                                        cx.notify();
                                    }))
                                    .child(icons::icon(icons::VARIABLES, 11.0, 0x93c5fd)),
                            ),
                    )
                    .when(tech_expanded, |c| {
                        c.children(tech_row("cam", tr!("Camera"), tech.camera.clone(), cx))
                            .children(tech_row("lens", tr!("Lens"), tech.lens.clone(), cx))
                            .children(tech_row("cap", tr!("Captured"), tech.captured.clone(), cx))
                            .children(tech_row("fl", tr!("Focal"), tech.focal_length.clone(), cx))
                            .children(tech_row("ap", tr!("Aperture"), tech.aperture.clone(), cx))
                            .children(tech_row("sh", tr!("Shutter"), tech.shutter.clone(), cx))
                            .children(tech_row("iso", tr!("ISO"), tech.iso.map(|v| v.to_string()), cx))
                    })
                    .children(tech_row("res", tr!("Resolution"), res_str, cx))
                    .children(tech_row("crop", tr!("Cropped"), cropped_str, cx))
                    .children(tech_row("bits", tr!("Bit Depth"), bit_str, cx))
                    .children(tech_row("cs", tr!("Color Space"), tech.color_space, cx))
                    .when(tech_expanded || !has_essentials, |c| {
                        c.children(tech_row("sz", tr!("File Size"), size_str, cx))
                    })
            })
    }

    pub(super) fn render_planning_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let today = chrono::Local::now().date_naive();
        let year = self.planning_displayed_year;
        let month = self.planning_displayed_month;
        let cells = monday_first_month_cells(year, month);
        let window_start = self.planning_window_start;
        let window_end = window_start + chrono::Duration::days(self.planning_visible_days as i64);
        let selected_day = self
            .planning_selected_mission_id
            .as_deref()
            .and_then(|id| self.mission_store.mission(id))
            .and_then(|m| m.parsed_date());
        let window_missions: Vec<PlannedMission> = self
            .mission_store
            .missions_in_window(window_start, self.planning_visible_days)
            .into_iter()
            .cloned()
            .collect();

        let quick_presets = self.mission_store.quick_presets.clone();
        let has_selected_mission = self.planning_selected_mission_id.is_some();

        div()
            .w(px(236.0))
            .h_full()
            .flex_shrink_0()
            .bg(rgb(0x1b1b1e))
            .border_r_1()
            .border_color(rgb(0x2d2d33))
            .p_3()
            .flex()
            .flex_col()
            .gap_3()
            .overflow_hidden()
            // Mini Month Calendar (Monday-first)
            .child(
                div()
                    .flex_shrink_0()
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
                                    .id("plan-cal-prev")
                                    .size(px(22.0))
                                    .rounded_sm()
                                    .bg(rgb(BG_CARD))
                                    .border_1()
                                    .border_color(rgb(BORDER_SUBTLE))
                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .tooltip(make_tooltip(tr!("Previous month")))
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        let (ny, nm) = shift_month(
                                            app.planning_displayed_year,
                                            app.planning_displayed_month,
                                            -1,
                                        );
                                        app.planning_displayed_year = ny;
                                        app.planning_displayed_month = nm;
                                        cx.notify();
                                    }))
                                    .child(icons::icon(icons::CHEVRON_LEFT, 10.0, TEXT_PRIMARY)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        div()
                                            .id("plan-cal-month-btn")
                                            .px_1p5()
                                            .py(px(1.5))
                                            .rounded_sm()
                                            .bg(if self.toolbar_popover == ToolbarPopover::PlanningMonth {
                                                rgb(0x253858)
                                            } else {
                                                rgb(BG_CARD)
                                            })
                                            .border_1()
                                            .border_color(rgb(BORDER_SUBTLE))
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .cursor_pointer()
                                            .tooltip(make_tooltip(tr!("Choose month")))
                                            .on_click(cx.listener(|app, _, _, cx| {
                                                app.toolbar_popover = if app.toolbar_popover
                                                    == ToolbarPopover::PlanningMonth
                                                {
                                                    ToolbarPopover::None
                                                } else {
                                                    ToolbarPopover::PlanningMonth
                                                };
                                                cx.notify();
                                            }))
                                            .child(
                                                if (1..=12).contains(&month) {
                                                    crate::locale_format::month_name(month)
                                                } else {
                                                    tr!("Month").to_string()
                                                },
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id("plan-cal-year-btn")
                                            .px_1p5()
                                            .py(px(1.5))
                                            .rounded_sm()
                                            .bg(if self.toolbar_popover == ToolbarPopover::PlanningYear {
                                                rgb(0x253858)
                                            } else {
                                                rgb(BG_CARD)
                                            })
                                            .border_1()
                                            .border_color(rgb(BORDER_SUBTLE))
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .cursor_pointer()
                                            .tooltip(make_tooltip(tr!("Choose year")))
                                            .on_click(cx.listener(|app, _, _, cx| {
                                                app.toolbar_popover = if app.toolbar_popover
                                                    == ToolbarPopover::PlanningYear
                                                {
                                                    ToolbarPopover::None
                                                } else {
                                                    ToolbarPopover::PlanningYear
                                                };
                                                cx.notify();
                                            }))
                                            .child(format!("{year}")),
                                    ),
                            )
                            .child(
                                div()
                                    .id("plan-cal-next")
                                    .size(px(22.0))
                                    .rounded_sm()
                                    .bg(rgb(BG_CARD))
                                    .border_1()
                                    .border_color(rgb(BORDER_SUBTLE))
                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .tooltip(make_tooltip(tr!("Next month")))
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        let (ny, nm) = shift_month(
                                            app.planning_displayed_year,
                                            app.planning_displayed_month,
                                            1,
                                        );
                                        app.planning_displayed_year = ny;
                                        app.planning_displayed_month = nm;
                                        cx.notify();
                                    }))
                                    .child(icons::icon(icons::CHEVRON_RIGHT, 10.0, TEXT_PRIMARY)),
                            ),
                    )
                    // Inline Month dropdown grid
                    .when(self.toolbar_popover == ToolbarPopover::PlanningMonth, |cal| {
                        cal.child(
                            div()
                                .p_1p5()
                                .rounded_md()
                                .bg(rgb(0x222228))
                                .border_1()
                                .border_color(rgb(0x363642))
                                .flex()
                                .flex_wrap()
                                .gap_1()
                                .children((0..12usize).map(|mi| {
                                    let mnum = (mi + 1) as u32;
                                    let cur = mnum == month;
                                    div()
                                        .id(ElementId::Name(SharedString::from(format!(
                                            "plan-pick-mo-{mnum}"
                                        ))))
                                        .px_1p5()
                                        .py(px(2.0))
                                        .rounded_sm()
                                        .bg(if cur { rgb(ACCENT_BLUE) } else { rgb(BG_CARD) })
                                        .hover(|s| s.bg(if cur { rgb(ACCENT_BLUE) } else { rgb(BG_CARD_HOVER) }))
                                        .text_size(px(10.0))
                                        .text_color(if cur { rgb(0xffffff) } else { rgb(TEXT_PRIMARY) })
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |app, _, _, cx| {
                                            app.planning_displayed_month = mnum;
                                            app.toolbar_popover = ToolbarPopover::None;
                                            cx.notify();
                                        }))
                                        .child(crate::locale_format::month_abbrev_number(mi as u32 + 1))
                                })),
                        )
                    })
                    // Inline Year dropdown grid
                    .when(self.toolbar_popover == ToolbarPopover::PlanningYear, |cal| {
                        let years = calendar_year_options(year, chrono::Datelike::year(&today));
                        cal.child(
                            div()
                                .p_1p5()
                                .rounded_md()
                                .bg(rgb(0x222228))
                                .border_1()
                                .border_color(rgb(0x363642))
                                .flex()
                                .flex_wrap()
                                .gap_1()
                                .children(years.into_iter().map(|y| {
                                    let cur = y == year;
                                    div()
                                        .id(ElementId::Name(SharedString::from(format!(
                                            "plan-pick-yr-{y}"
                                        ))))
                                        .px_1p5()
                                        .py(px(2.0))
                                        .rounded_sm()
                                        .bg(if cur { rgb(ACCENT_BLUE) } else { rgb(BG_CARD) })
                                        .hover(|s| s.bg(if cur { rgb(ACCENT_BLUE) } else { rgb(BG_CARD_HOVER) }))
                                        .text_size(px(10.0))
                                        .text_color(if cur { rgb(0xffffff) } else { rgb(TEXT_PRIMARY) })
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |app, _, _, cx| {
                                            app.planning_displayed_year = y;
                                            app.toolbar_popover = ToolbarPopover::None;
                                            cx.notify();
                                        }))
                                        .child(format!("{y}"))
                                })),
                        )
                    })
                    // Weekday headers (M T W T F S S)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .children(["M", "T", "W", "T", "F", "S", "S"].into_iter().map(|wd| {
                                div()
                                    .flex_1()
                                    .flex()
                                    .justify_center()
                                    .text_size(px(10.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(wd)
                            })),
                    )
                    // Calendar rows (7 columns per week)
                    .children(cells.chunks(7).enumerate().map(|(wi, week)| {
                        div()
                            .id(ElementId::Name(SharedString::from(format!("plan-wk-{wi}"))))
                            .flex()
                            .items_center()
                            .gap(px(2.0))
                            .children(week.iter().enumerate().map(|(di, maybe_date)| {
                                if let Some(d) = *maybe_date {
                                    let is_today = d == today;
                                    let is_sel = selected_day == Some(d);
                                    let in_win = d >= window_start && d < window_end;
                                    let day_m_count = self.mission_store.missions_on_day(d).len();
                                    let has_m = day_m_count > 0;
                                    let day_num = chrono::Datelike::day(&d);
                                    let day_lbl = crate::locale_format::format_date(d, crate::locale_format::DateStyle::WeekdayMonthDay);
                                    let day_tip = match (is_today, day_m_count) {
                                        (false, 0) => day_lbl,
                                        (true, 0) => tr!("%@ · Today", day_lbl),
                                        (false, 1) => tr!("%@ · 1 mission", day_lbl),
                                        (true, 1) => tr!("%@ · Today · 1 mission", day_lbl),
                                        (false, n) => tr!("%@ · %lld missions", day_lbl, n),
                                        (true, n) => tr!("%@ · Today · %lld missions", day_lbl, n),
                                    };
                                    div()
                                        .id(ElementId::Name(SharedString::from(format!(
                                            "plan-day-{wi}-{di}"
                                        ))))
                                        .flex_1()
                                        .h(px(24.0))
                                        .rounded_sm()
                                        .cursor_pointer()
                                        .tooltip(make_tooltip(day_tip))
                                        .flex()
                                        .flex_col()
                                        .items_center()
                                        .justify_center()
                                        .bg(if is_sel {
                                            rgb(ACCENT_BLUE)
                                        } else if in_win {
                                            rgb(0x1f2f49)
                                        } else {
                                            rgb(0x1b1b1e)
                                        })
                                        .when(is_today && !is_sel, |c| {
                                            c.border_1().border_color(rgb(ACCENT_BLUE))
                                        })
                                        .hover(|s| {
                                            s.bg(if is_sel {
                                                rgb(0x2563eb)
                                            } else {
                                                rgb(BG_CARD_HOVER)
                                            })
                                        })
                                        .on_click(cx.listener(move |app, _, _, cx| {
                                            app.planning_window_start = d;
                                            app.planning_calendar_menu_day = None;
                                            if let Some(first) =
                                                app.mission_store.missions_on_day(d).first()
                                            {
                                                let id = first.id.clone();
                                                app.select_mission(Some(id), cx);
                                            } else {
                                                cx.notify();
                                            }
                                        }))
                                        .on_mouse_down(
                                            MouseButton::Right,
                                            cx.listener(move |app, _, _, cx| {
                                                app.planning_calendar_menu_day = Some(d);
                                                app.toolbar_popover =
                                                    ToolbarPopover::PlanningCalendarDay;
                                                cx.notify();
                                            }),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(10.5))
                                                .text_color(if is_sel {
                                                    rgb(0xffffff)
                                                } else {
                                                    rgb(TEXT_PRIMARY)
                                                })
                                                .child(format!("{day_num}")),
                                        )
                                        .when(has_m, |c| {
                                            c.child(
                                                div()
                                                    .size(px(3.5))
                                                    .rounded_full()
                                                    .bg(if is_sel {
                                                        rgb(0xffffff)
                                                    } else {
                                                        rgb(0x22d3ee)
                                                    }),
                                            )
                                        })
                                        .into_any_element()
                                } else {
                                    div().flex_1().h(px(24.0)).into_any_element()
                                }
                            }))
                    })),
            )
            // Right-clicked calendar day quick actions (Copy/Move selected mission to day, Copy/Shift/Delete day missions)
            .when_some(
                (self.toolbar_popover == ToolbarPopover::PlanningCalendarDay)
                    .then_some(self.planning_calendar_menu_day)
                    .flatten(),
                |col, menu_day| {
                    let day_cnt = self.mission_store.missions_on_day(menu_day).len();
                    let sel_m_title = self
                        .planning_selected_mission_id
                        .as_deref()
                        .and_then(|id| self.mission_store.mission(id))
                        .filter(|m| m.parsed_date() != Some(menu_day))
                        .map(|m| m.display_title());
                    let day_lbl = crate::locale_format::format_date(menu_day, crate::locale_format::DateStyle::WeekdayMonthDay);
                    let action_btn =
                        |id: &'static str, text: String, danger: bool, on_click: Box<dyn Fn(&mut PhotoApp, &mut Context<PhotoApp>)>| {
                            div()
                                .id(id)
                                .px_2()
                                .py(px(3.0))
                                .rounded_sm()
                                .hover(|s| s.bg(if danger { rgb(0x4c2026) } else { rgb(BG_CARD_HOVER) }))
                                .text_size(px(10.5))
                                .text_color(if danger { rgb(0xfca5a5) } else { rgb(TEXT_PRIMARY) })
                                .cursor_pointer()
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    on_click(app, cx);
                                    app.toolbar_popover = ToolbarPopover::None;
                                    app.planning_calendar_menu_day = None;
                                    cx.notify();
                                }))
                                .child(text)
                        };
                    col.child(
                        div()
                            .p_1p5()
                            .rounded_md()
                            .bg(rgb(0x222229))
                            .border_1()
                            .border_color(rgb(ACCENT_BLUE))
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .px_2()
                                    .pb(px(2.0))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(px(10.0))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(0x93c5fd))
                                            .child(day_lbl.clone()),
                                    )
                                    .child(
                                        div()
                                            .id("plan-cal-menu-x")
                                            .text_size(px(10.0))
                                            .text_color(rgb(TEXT_MUTED))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|app, _, _, cx| {
                                                app.toolbar_popover = ToolbarPopover::None;
                                                app.planning_calendar_menu_day = None;
                                                cx.notify();
                                            }))
                                            .child("×"),
                                    ),
                            )
                            .child(action_btn(
                                "pcal-add",
                                tr!("+ Add Mission on %@", day_lbl),
                                false,
                                Box::new(move |app, cx| {
                                    let color = MissionColorPreset::ALL
                                        [app.mission_store.missions.len() % MissionColorPreset::ALL.len()];
                                    app.create_mission_on_day(
                                        menu_day,
                                        12 * 60,
                                        15 * 60,
                                        "New Mission",
                                        color,
                                        &[],
                                        cx,
                                    );
                                }),
                            ))
                            .when_some(sel_m_title, |mcol, stitle| {
                                mcol.child(action_btn(
                                    "pcal-copy-sel",
                                    tr!("Copy “%@” here", stitle),
                                    false,
                                    Box::new(move |app, cx| {
                                        app.copy_selected_mission_to_day(menu_day, cx);
                                    }),
                                ))
                                .child(action_btn(
                                    "pcal-move-sel",
                                    tr!("Move “%@” here", stitle),
                                    false,
                                    Box::new(move |app, cx| {
                                        app.move_selected_mission_to_day(menu_day, cx);
                                    }),
                                ))
                            })
                            .when(day_cnt > 0, |mcol| {
                                mcol.child(action_btn(
                                    "pcal-copy-next",
                                    if day_cnt == 1 {
                                        tr!("Copy Mission to Next Day").to_string()
                                    } else {
                                        tr!("Copy %lld Missions to Next Day", day_cnt)
                                    },
                                    false,
                                    Box::new(move |app, cx| {
                                        app.copy_day_missions(menu_day, 1, cx);
                                    }),
                                ))
                                .child(action_btn(
                                    "pcal-move-next",
                                    if day_cnt == 1 {
                                        tr!("Move Mission to Next Day").to_string()
                                    } else {
                                        tr!("Move %lld Missions to Next Day", day_cnt)
                                    },
                                    false,
                                    Box::new(move |app, cx| {
                                        app.shift_day_missions(menu_day, 1, cx);
                                    }),
                                ))
                                .child(action_btn(
                                    "pcal-del-day",
                                    if day_cnt == 1 {
                                        tr!("Delete Mission").to_string()
                                    } else {
                                        tr!("Delete %lld Missions", day_cnt)
                                    },
                                    true,
                                    Box::new(move |app, cx| {
                                        app.delete_day_missions(menu_day, cx);
                                    }),
                                ))
                            }),
                    )
                },
            )
            .child(div().h(px(1.0)).w_full().bg(rgb(0x2d2d33)))
            // Missions in visible day window
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .overflow_hidden()
                    .child(
                        div()
                            .id("plan-win-hdr")
                            .text_size(px(9.5))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_MUTED))
                            .tooltip(make_tooltip(tr!("Missions in visible %lld-day window", self.planning_visible_days)))
                            .child(tr!("MISSIONS (%lldd)", self.planning_visible_days)),
                    )
                    .child(
                        div()
                            .id("plan-window-missions-scroll")
                            .flex_1()
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .when(window_missions.is_empty(), |col| {
                                col.child(
                                    div()
                                        .id("plan-no-missions")
                                        .text_xs()
                                        .text_color(rgb(TEXT_MUTED))
                                        .tooltip(make_tooltip(
                                            tr!("Click + in the timeline header or a quick preset below to add a mission"),
                                        ))
                                        .child(tr!("No missions")),
                                )
                            })
                            .children(window_missions.into_iter().enumerate().map(|(i, m)| {
                                let is_sel =
                                    self.planning_selected_mission_id.as_deref() == Some(&m.id);
                                let id_click = m.id.clone();
                                let id_ingest = m.id.clone();
                                let col_hex = parse_mission_hex(&m.color_hex);
                                let has_gps = m.metadata.gps_latitude.is_some()
                                    && m.metadata.gps_longitude.is_some();
                                let tip = if has_gps {
                                    tr!("%1$@ · %2$@ · GPS pinned", m.display_title(), m.sidebar_subtitle())
                                } else {
                                    format!("{} · {}", m.display_title(), m.sidebar_subtitle())
                                };
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "plan-side-m-{i}"
                                    ))))
                                    .on_mouse_down(MouseButton::Right, {
                                        let mission_id = m.id.clone();
                                        cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                                            cx.stop_propagation();
                                            app.select_mission(Some(mission_id.clone()), cx);
                                            app.open_mission_context_menu(mission_id.clone(), ev.position, window, cx);
                                        })
                                    })
                                    .px_2()
                                    .py_1p5()
                                    .rounded_md()
                                    .cursor_pointer()
                                    .tooltip(make_tooltip(tip))
                                    .bg(if is_sel {
                                        rgb(0x20314c)
                                    } else {
                                        rgb(0x212126)
                                    })
                                    .border_1()
                                    .border_color(if is_sel {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(0x2e2e36)
                                    })
                                    .hover(|s| s.bg(rgb(0x28364e)))
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        app.select_mission(Some(id_click.clone()), cx);
                                    }))
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .flex()
                                                    .items_center()
                                                    .gap_1p5()
                                                    .child(
                                                        div()
                                                            .size(px(7.5))
                                                            .flex_shrink_0()
                                                            .rounded_full()
                                                            .bg(rgb(col_hex)),
                                                    )
                                                    .child(
                                                        div()
                                                            .min_w_0()
                                                            .overflow_hidden()
                                                            .whitespace_nowrap()
                                                            .text_xs()
                                                            .font_weight(gpui::FontWeight::MEDIUM)
                                                            .text_color(rgb(TEXT_PRIMARY))
                                                            .child(m.display_title()),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap_1()
                                                    .flex_shrink_0()
                                                    .when(m.is_ingested(), |r| {
                                                        r.child(icons::icon(
                                                            icons::CHECK,
                                                            10.0,
                                                            ACCENT_GREEN,
                                                        ))
                                                    })
                                                    .child(
                                                        div()
                                                            .id(ElementId::Name(SharedString::from(
                                                                format!("plan-side-ingest-{i}"),
                                                            )))
                                                            .size(px(18.0))
                                                            .rounded_sm()
                                                            .hover(|s| s.bg(rgb(0x2d4469)))
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .cursor_pointer()
                                                            .tooltip(make_tooltip(
                                                                tr!("Ingest This Shoot…"),
                                                            ))
                                                            .on_click(cx.listener(
                                                                move |app, _, _, cx| {
                                                                    cx.stop_propagation();
                                                                    app.ingest_planned_mission(
                                                                        &id_ingest, cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child(icons::icon(
                                                                icons::INGEST,
                                                                10.5,
                                                                0x93c5fd,
                                                            )),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_size(px(10.0))
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(m.sidebar_subtitle()),
                                    )
                            })),
                    ),
            )
            .child(div().h(px(1.0)).w_full().bg(rgb(0x2d2d33)))
            // Editable persisted Quick Mission Presets (2-hour default duration, PR #149)
            .child(
                div()
                    .flex_shrink_0()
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
                                    .id("plan-presets-hdr")
                                    .text_size(px(9.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_MUTED))
                                    .tooltip(make_tooltip(tr!("Click a preset to create a mission on the first visible day")))
                                    .child(tr!("PRESETS")),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .when(has_selected_mission, |row| {
                                        row.child(
                                            div()
                                                .id("plan-preset-save-cur")
                                                .text_size(px(9.5))
                                                .text_color(rgb(0x93c5fd))
                                                .cursor_pointer()
                                                .tooltip(make_tooltip(tr!("Save selected mission as a Quick Preset")))
                                                .on_click(cx.listener(|app, _, _, cx| {
                                                    if let Some(m) = app
                                                        .planning_selected_mission_id
                                                        .as_deref()
                                                        .and_then(|id| app.mission_store.mission(id))
                                                        .cloned()
                                                    {
                                                        let dur = (m.end_minute - m.start_minute).max(30);
                                                        let preset = crate::planning::QuickMissionPreset {
                                                            id: format!("qmp-{}", now_unix_ms()),
                                                            title: m.display_title(),
                                                            duration_minutes: dur,
                                                            color_hex: m.color_hex.clone(),
                                                            default_event: m.metadata.event.clone(),
                                                            default_keywords: m.metadata.keywords.clone(),
                                                            match_mode: m
                                                                .match_configuration
                                                                .as_ref()
                                                                .map(|c| c.mode),
                                                        };
                                                        let pname = preset.title.clone();
                                                        app.mission_store.quick_presets.push(preset);
                                                        save_mission_store(&app.mission_store);
                                                        app.status_message = tr!("Saved preset '%@'", pname);
                                                        cx.notify();
                                                    }
                                                }))
                                                .child(tr!("+ Save")),
                                        )
                                    })
                                    .child(
                                        div()
                                            .id("plan-preset-reset")
                                            .text_size(px(9.5))
                                            .text_color(rgb(TEXT_MUTED))
                                            .hover(|s| s.text_color(rgb(TEXT_PRIMARY)))
                                            .cursor_pointer()
                                            .tooltip(make_tooltip(tr!("Reset Quick Presets to defaults")))
                                            .on_click(cx.listener(|app, _, _, cx| {
                                                app.mission_store.reset_quick_presets();
                                                save_mission_store(&app.mission_store);
                                                app.status_message = tr!("Reset Quick Mission Presets to defaults").to_string();
                                                cx.notify();
                                            }))
                                            .child(tr!("Reset")),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .children(quick_presets.into_iter().enumerate().map(|(pi, preset)| {
                                let pid = preset.id.clone();
                                let title = preset.title.clone();
                                let dur_hr = preset.duration_minutes as f32 / 60.0;
                                let color_rgb = parse_mission_hex(&preset.color_hex);
                                let preset_apply = preset.clone();
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(3.0))
                                    .child(
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "plan-qmp-{pi}"
                                            ))))
                                            .on_mouse_down(MouseButton::Right, {
                                                let preset_id = pid.clone();
                                                cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                                                    app.open_mission_preset_menu(preset_id.clone(), ev.position, window, cx);
                                                })
                                            })
                                            .flex_1()
                                            .min_w_0()
                                            .h(px(24.0))
                                            .px_2()
                                            .rounded_sm()
                                            .bg(rgb(0x212126))
                                            .border_1()
                                            .border_color(rgb(0x34343e))
                                            .hover(|s| s.bg(rgb(0x2a2a32)))
                                            .cursor_pointer()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap_1()
                                            .tooltip(make_tooltip(tr!("Add %@ (%.1fh) on %@", title, dur_hr, self.planning_window_start)))
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                let created = app.mission_store.create_from_preset(
                                                    &preset_apply,
                                                    app.planning_window_start,
                                                    12 * 60,
                                                );
                                                app.planning_selected_mission_id = Some(created.id.clone());
                                                app.sync_mission_editor_buffers();
                                                save_mission_store(&app.mission_store);
                                                app.status_message =
                                                    tr!("Created '%@' from preset", created.title);
                                                cx.notify();
                                            }))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(5.0))
                                                    .min_w_0()
                                                    .child(
                                                        div()
                                                            .size(px(7.0))
                                                            .flex_shrink_0()
                                                            .rounded_full()
                                                            .bg(rgb(color_rgb)),
                                                    )
                                                    .child(
                                                        div()
                                                            .min_w_0()
                                                            .overflow_hidden()
                                                            .whitespace_nowrap()
                                                            .text_size(px(10.5))
                                                            .text_color(rgb(TEXT_PRIMARY))
                                                            .child(title),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .text_size(px(9.5))
                                                    .text_color(rgb(TEXT_MUTED))
                                                    .child(format!("{dur_hr:.0}h")),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "plan-qmp-rm-{pi}"
                                            ))))
                                            .size(px(18.0))
                                            .rounded_sm()
                                            .hover(|s| s.bg(rgb(0x3a1f24)))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_xs()
                                            .text_color(rgb(TEXT_MUTED))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                app.mission_store
                                                    .quick_presets
                                                    .retain(|p| p.id != pid);
                                                save_mission_store(&app.mission_store);
                                                cx.notify();
                                            }))
                                            .child("×"),
                                    )
                            })),
                    ),
            )
    }

    // -------------------------------------------------------------------------
    // Left Sidebar: Favorites + Subfolders + Activity + Scopes + Technical EXIF
    // -------------------------------------------------------------------------

    pub(super) fn render_left_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let primary_path = self
            .primary_index
            .and_then(|i| self.photos.get(i))
            .map(|e| e.path.clone());
        let tech = primary_path
            .as_ref()
            .and_then(|p| self.technical_map.get(p))
            .cloned()
            .unwrap_or_default();

        let show_scopes_panel = self.show_sidebar_scopes || self.mode == ViewMode::Edit;
        let current_in_favorites = self
            .current_dir
            .as_ref()
            .map(|c| self.favorites.contains(c))
            .unwrap_or(false);

        let scope_tab = |id: &'static str, label: &'static str, target: ScopeMode, cx: &mut Context<Self>| {
            let active = self.scope_mode == target;
            div()
                .id(id)
                .px_1p5()
                .py(px(1.0))
                .rounded_sm()
                .text_xs()
                .cursor_pointer()
                .text_color(if active {
                    rgb(TEXT_PRIMARY)
                } else {
                    rgb(TEXT_MUTED)
                })
                .bg(if active {
                    rgb(BG_CARD_HOVER)
                } else {
                    rgb(BG_SIDEBAR)
                })
                .on_click(cx.listener(move |app, _, window, cx| {
                    app.scope_mode = target;
                    if app.mode == ViewMode::Edit && app.working.is_some() {
                        app.reprocess_preview(window, cx);
                    } else {
                        app.refresh_scope_from_selection(window);
                        cx.notify();
                    }
                }))
                .child(label)
        };

        let tech_row = |id_suffix: &'static str,
                        label: &'static str,
                        val: Option<String>,
                        cx: &mut Context<Self>| {
            val.map(|v| {
                let v_copy = v.clone();
                div()
                    .id(ElementId::Name(SharedString::from(format!("tech-{id_suffix}"))))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_1p5()
                    .px(px(2.0))
                    .py(px(0.5))
                    .rounded_sm()
                    .text_size(px(10.0))
                    .line_height(px(12.5))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(0x26262c)))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(v_copy.clone()));
                        app.status_message = tr!("Copied %@: %@", label, v_copy);
                        cx.notify();
                    }))
                    .child(div().flex_shrink_0().text_color(rgb(TEXT_MUTED)).child(label))
                    .child(
                        div()
                            .min_w_0()
                            .text_color(rgb(TEXT_PRIMARY))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(v),
                    )
            })
        };

        let res_str = tech.oriented_resolution(None);
        let c2pa_str = if tech.has_c2pa {
            let mut parts = Vec::new();
            if let Some(ref generator) = tech.c2pa_claim_generator {
                parts.push(generator.clone());
            } else {
                parts.push(tr!("Present").to_string());
            }
            if tech.c2pa_edited {
                parts.push(tr!("Edited").to_string());
            }
            Some(parts.join(" · "))
        } else {
            None
        };
        let size_str = if tech.file_size_bytes > 0 {
            if tech.file_size_bytes >= 1024 * 1024 {
                Some(tr!("%.1f MB", tech.file_size_bytes as f64 / (1024.0 * 1024.0)))
            } else {
                Some(tr!("%lld KB", tech.file_size_bytes / 1024))
            }
        } else {
            None
        };

        div()
            .w(px(236.0))
            .h_full()
            .flex_shrink_0()
            .bg(rgb(0x1b1b1e))
            .border_r_1()
            .border_color(rgb(0x2d2d33))
            .flex()
            .flex_col()
            .overflow_hidden()
            // Top section: Favorites (with inline nested subfolders) + Locations
            .child(
                div()
                    .id("sidebar-folders")
                    .flex_1()
                    .overflow_y_scroll()
                    .px_2()
                    .py_2p5()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    // Favorites section header
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .px_1p5()
                            .mb_1()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(tr!("Favorites")),
                            )
                            .when_some(self.current_dir.clone(), |d, cur| {
                                let already = self.favorites.contains(&cur);
                                d.when(!already, |row| {
                                    row.child(
                                        div()
                                            .id("btn-pin-fav")
                                            .size(px(18.0))
                                            .rounded_sm()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(rgb(BG_CARD)))
                                            .tooltip(make_tooltip(tr!("Pin active folder to Favorites")))
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                if !app.favorites.contains(&cur) {
                                                    app.favorites.push(cur.clone());
                                                    save_favorites(&app.favorites);
                                                    cx.notify();
                                                }
                                            }))
                                            .child(icons::icon(icons::PLUS_SMALL, 12.0, ACCENT_BLUE)),
                                    )
                                })
                            }),
                    )
                    // Favorites list (click chevron to expand recursive subfolders inline)
                    .children(self.favorites.iter().enumerate().map(|(i, fav)| {
                        let is_active = self
                            .current_dir
                            .as_ref()
                            .is_some_and(|cur| Self::sidebar_dir_matches(cur, fav));
                        let is_highlighted = self
                            .sidebar_highlighted_dir
                            .as_ref()
                            .is_some_and(|h| Self::sidebar_dir_matches(h, fav));
                        let is_expanded = is_active || self.is_sidebar_dir_expanded(fav);
                        let name = fav
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or("/")
                            .to_string();
                        let path_clone = fav.clone();
                        let chev_path = fav.clone();
                        let inline_subs: Vec<PathBuf> = if is_expanded {
                            let key = Self::normalize_dir_key(fav);
                            self.sidebar_children_cache
                                .get(&key)
                                .cloned()
                                .unwrap_or_else(|| {
                                    if is_active {
                                        self.subfolders.clone()
                                    } else {
                                        Vec::new()
                                    }
                                })
                                .into_iter()
                                .take(24)
                                .collect()
                        } else {
                            Vec::new()
                        };

                        div()
                            .flex()
                            .flex_col()
                            .gap(px(1.0))
                            .child(
                                div()
                                    .id(ElementId::Name(SharedString::from(format!("fav-{i}"))))
                                    .on_mouse_down(MouseButton::Right, {
                                        let dir = fav.clone();
                                        cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                                            app.open_folder_context_menu(
                                                dir.clone(),
                                                super::context_menus::FolderRowKind::FavoriteRoot,
                                                ev.position,
                                                window,
                                                cx,
                                            );
                                        })
                                    })
                                    .px_1p5()
                                    .py(px(4.0))
                                    .rounded_md()
                                    .text_xs()
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .bg(if is_highlighted {
                                        rgb(0x1f3d66)
                                    } else if is_active {
                                        rgb(0x283a56)
                                    } else {
                                        rgb(0x1b1b1e)
                                    })
                                    .when(is_highlighted, |d| {
                                        d.border_1().border_color(rgb(ACCENT_BLUE))
                                    })
                                    .hover(|s| {
                                        s.bg(if is_active || is_highlighted {
                                            rgb(0x2d4364)
                                        } else {
                                            rgb(0x25252a)
                                        })
                                    })
                                    .text_color(if is_active || is_highlighted {
                                        rgb(0xffffff)
                                    } else {
                                        rgb(TEXT_PRIMARY)
                                    })
                                    .on_click(cx.listener(move |app, _, window, cx| {
                                        app.sidebar_highlighted_dir = None;
                                        app.load_directory(path_clone.clone(), window, cx);
                                    }))
                                    .child(
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "fav-chev-{i}"
                                            ))))
                                            .p(px(2.0))
                                            .rounded_sm()
                                            .hover(|s| s.bg(rgb(0x3a3a44)))
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                app.toggle_sidebar_dir_expanded(&chev_path, cx);
                                            }))
                                            .child(icons::icon(
                                                if is_expanded && !inline_subs.is_empty() {
                                                    icons::CHEVRON_DOWN
                                                } else {
                                                    icons::CHEVRON_RIGHT
                                                },
                                                10.0,
                                                if is_active {
                                                    0xdbeafe
                                                } else {
                                                    TEXT_MUTED
                                                },
                                            )),
                                    )
                                    .child(icons::icon(
                                        icons::FOLDER,
                                        13.0,
                                        if is_active {
                                            0x93c5fd
                                        } else {
                                            TEXT_SECONDARY
                                        },
                                    ))
                                    .child(
                                        div()
                                            .flex_1()
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .child(name),
                                    )
                                    .children(self.other_pane_marker(fav))
                                    .child(
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "unpin-fav-{i}"
                                            ))))
                                            .px_1()
                                            .rounded_sm()
                                            .text_xs()
                                            .text_color(rgb(TEXT_MUTED))
                                            .hover(|s| s.text_color(rgb(0xe5484d)))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                cx.stop_propagation();
                                                if i < app.favorites.len() {
                                                    app.favorites.remove(i);
                                                    save_favorites(&app.favorites);
                                                    cx.notify();
                                                }
                                            }))
                                            .child("×"),
                                    ),
                            )
                            .children(inline_subs.into_iter().enumerate().map(|(si, sub)| {
                                let sname = sub
                                    .file_name()
                                    .and_then(|s| s.to_str())
                                    .unwrap_or("")
                                    .to_string();
                                let sub_clone = sub.clone();
                                let sub_fav = sub.clone();
                                let already_fav = self.favorites.contains(&sub);
                                let sub_highlighted = self
                                    .sidebar_highlighted_dir
                                    .as_ref()
                                    .is_some_and(|h| Self::sidebar_dir_matches(h, &sub));
                                let sub_active = self
                                    .current_dir
                                    .as_ref()
                                    .is_some_and(|cur| Self::sidebar_dir_matches(cur, &sub));
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "fav-sub-{i}-{si}"
                                    ))))
                                    .on_mouse_down(MouseButton::Right, {
                                        let dir = sub.clone();
                                        cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                                            app.open_folder_context_menu(
                                                dir.clone(),
                                                super::context_menus::FolderRowKind::Child,
                                                ev.position,
                                                window,
                                                cx,
                                            );
                                        })
                                    })
                                    .pl(px(28.0))
                                    .pr_2()
                                    .py(px(3.5))
                                    .rounded_md()
                                    .text_xs()
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .when(sub_highlighted, |d| {
                                        d.bg(rgb(0x1f3d66))
                                            .border_1()
                                            .border_color(rgb(ACCENT_BLUE))
                                    })
                                    .when(!sub_highlighted && sub_active, |d| d.bg(rgb(0x283a56)))
                                    .hover(|s| s.bg(rgb(0x25252a)))
                                    .text_color(if sub_highlighted || sub_active {
                                        rgb(0xffffff)
                                    } else {
                                        rgb(TEXT_SECONDARY)
                                    })
                                    .on_click(cx.listener(move |app, _, window, cx| {
                                        app.sidebar_highlighted_dir = None;
                                        app.load_directory(sub_clone.clone(), window, cx);
                                    }))
                                    .child(icons::icon(icons::FOLDER, 12.0, TEXT_MUTED))
                                    .child(
                                        div()
                                            .flex_1()
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .child(sname),
                                    )
                                    .children(self.other_pane_marker(&sub))
                                    .when(!already_fav, |row| {
                                        row.child(
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "fav-sub-pin-{i}-{si}"
                                                ))))
                                                .px(px(3.0))
                                                .rounded_sm()
                                                .text_size(px(10.0))
                                                .text_color(rgb(TEXT_MUTED))
                                                .hover(|s| s.text_color(rgb(ACCENT_STAR)))
                                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                    cx.stop_propagation();
                                                })
                                                .on_click(cx.listener(move |app, _, _, cx| {
                                                    if !app.favorites.contains(&sub_fav) {
                                                        app.favorites.push(sub_fav.clone());
                                                        save_favorites(&app.favorites);
                                                        app.status_message = tr!("Added '%@' to Favorites", sub_fav
                                                                .file_name()
                                                                .and_then(|s| s.to_str())
                                                                .unwrap_or("folder"));
                                                        cx.notify();
                                                    }
                                                }))
                                                .child("☆"),
                                        )
                                    })
                            }))
                    }))
                    // Subfolders for non-favorited active folder
                    .when(!current_in_favorites && !self.subfolders.is_empty(), |col| {
                        col.child(
                            div()
                                .mt_2()
                                .px_1p5()
                                .mb_1()
                                .text_xs()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(TEXT_MUTED))
                                .child(tr!("Subfolders")),
                        )
                        .children(self.subfolders.iter().take(24).enumerate().map(
                            |(i, sub)| {
                                let name = sub
                                    .file_name()
                                    .and_then(|s| s.to_str())
                                    .unwrap_or("")
                                    .to_string();
                                let sub_clone = sub.clone();
                                let sub_highlighted = self
                                    .sidebar_highlighted_dir
                                    .as_ref()
                                    .is_some_and(|h| Self::sidebar_dir_matches(h, sub));
                                div()
                                    .id(ElementId::Name(SharedString::from(format!("sub-{i}"))))
                                    .on_mouse_down(MouseButton::Right, {
                                        let dir = sub.clone();
                                        cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                                            app.open_folder_context_menu(
                                                dir.clone(),
                                                super::context_menus::FolderRowKind::Child,
                                                ev.position,
                                                window,
                                                cx,
                                            );
                                        })
                                    })
                                    .pl_4()
                                    .pr_2()
                                    .py(px(3.5))
                                    .rounded_md()
                                    .text_xs()
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .when(sub_highlighted, |d| {
                                        d.bg(rgb(0x1f3d66))
                                            .border_1()
                                            .border_color(rgb(ACCENT_BLUE))
                                    })
                                    .hover(|s| s.bg(rgb(0x25252a)))
                                    .text_color(if sub_highlighted {
                                        rgb(0xffffff)
                                    } else {
                                        rgb(TEXT_SECONDARY)
                                    })
                                    .on_click(cx.listener(move |app, _, window, cx| {
                                        app.sidebar_highlighted_dir = None;
                                        app.load_directory(sub_clone.clone(), window, cx);
                                    }))
                                    .child(icons::icon(icons::FOLDER, 12.0, TEXT_MUTED))
                                    .child(
                                        div()
                                            .flex_1()
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .child(name),
                                    )
                                    .children(self.other_pane_marker(sub))
                            },
                        ))
                    })
                    // Locations section (Home + Mounted Volumes / SD Cards with expandable folder tree)
                    .child(div().h(px(1.0)).w_full().my_2().bg(rgb(0x2a2a30)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .px_1p5()
                            .mb_1()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(tr!("Locations")),
                            )
                            .child(
                                div()
                                    .id("btn-refresh-sidebar-tree")
                                    .size(px(18.0))
                                    .rounded_sm()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgb(BG_CARD)))
                                    .tooltip(make_tooltip(
                                        tr!("Refresh mounted volumes & expanded subfolders"),
                                    ))
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.refresh_sidebar_tree(cx);
                                    }))
                                    .child(icons::icon(icons::RESET_ARROW, 11.0, TEXT_MUTED)),
                            ),
                    )
                    .children(self.locations.iter().enumerate().map(|(i, loc)| {
                        let is_active = self
                            .current_dir
                            .as_ref()
                            .is_some_and(|cur| Self::sidebar_dir_matches(cur, &loc.path));
                        let is_highlighted = self
                            .sidebar_highlighted_dir
                            .as_ref()
                            .is_some_and(|h| Self::sidebar_dir_matches(h, &loc.path));
                        let is_expanded = self.is_sidebar_dir_expanded(&loc.path);
                        let loc_path = loc.path.clone();
                        let chev_path = loc.path.clone();
                        let loc_children: Vec<PathBuf> = if is_expanded {
                            self.sidebar_children_cache
                                .get(&Self::normalize_dir_key(&loc.path))
                                .cloned()
                                .unwrap_or_default()
                                .into_iter()
                                .take(24)
                                .collect()
                        } else {
                            Vec::new()
                        };
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(1.0))
                            .child(
                                div()
                                    .id(ElementId::Name(SharedString::from(format!("loc-{i}"))))
                                    .on_mouse_down(MouseButton::Right, {
                                        let dir = loc.path.clone();
                                        cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                                            app.open_folder_context_menu(
                                                dir.clone(),
                                                super::context_menus::FolderRowKind::LocationRoot,
                                                ev.position,
                                                window,
                                                cx,
                                            );
                                        })
                                    })
                                    .px_1p5()
                                    .py(px(4.0))
                                    .rounded_md()
                                    .text_xs()
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .bg(if is_highlighted {
                                        rgb(0x1f3d66)
                                    } else if is_active {
                                        rgb(0x283a56)
                                    } else {
                                        rgb(0x1b1b1e)
                                    })
                                    .when(is_highlighted, |d| {
                                        d.border_1().border_color(rgb(ACCENT_BLUE))
                                    })
                                    .hover(|s| s.bg(rgb(0x25252a)))
                                    .text_color(if is_active || is_highlighted {
                                        rgb(0xffffff)
                                    } else {
                                        rgb(TEXT_PRIMARY)
                                    })
                                    .on_click(cx.listener(move |app, _, window, cx| {
                                        app.sidebar_highlighted_dir = None;
                                        app.load_directory(loc_path.clone(), window, cx);
                                    }))
                                    .child(
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "loc-chev-{i}"
                                            ))))
                                            .p(px(2.0))
                                            .rounded_sm()
                                            .hover(|s| s.bg(rgb(0x3a3a44)))
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                app.toggle_sidebar_dir_expanded(&chev_path, cx);
                                            }))
                                            .child(icons::icon(
                                                if is_expanded {
                                                    icons::CHEVRON_DOWN
                                                } else {
                                                    icons::CHEVRON_RIGHT
                                                },
                                                10.0,
                                                TEXT_MUTED,
                                            )),
                                    )
                                    .child(icons::icon(
                                        if loc.is_home {
                                            icons::HOME
                                        } else {
                                            icons::DRIVE
                                        },
                                        13.0,
                                        TEXT_SECONDARY,
                                    ))
                                    .child(
                                        div()
                                            .flex_1()
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .child(loc.label.clone()),
                                    )
                                    .children(self.other_pane_marker(&loc.path))
                                    .when(loc.is_removable, |row| {
                                        let eject_path = loc.path.clone();
                                        let eject_label = loc.label.clone();
                                        row.child(
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "loc-eject-{i}"
                                                ))))
                                                .px(px(4.0))
                                                .py(px(1.0))
                                                .rounded_sm()
                                                .text_xs()
                                                .text_color(rgb(TEXT_MUTED))
                                                .hover(|s| {
                                                    s.bg(rgb(0x3a3a44)).text_color(rgb(0xffffff))
                                                })
                                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                    cx.stop_propagation();
                                                })
                                                .on_click(cx.listener(move |app, _, window, cx| {
                                                    app.eject_location_volume(
                                                        eject_path.clone(),
                                                        eject_label.clone(),
                                                        window,
                                                        cx,
                                                    );
                                                }))
                                                .child("⏏"),
                                        )
                                    }),
                            )
                            .children(loc_children.into_iter().enumerate().map(|(ci, child)| {
                                let cname = child
                                    .file_name()
                                    .and_then(|s| s.to_str())
                                    .unwrap_or("")
                                    .to_string();
                                let child_active = self
                                    .current_dir
                                    .as_ref()
                                    .is_some_and(|cur| Self::sidebar_dir_matches(cur, &child));
                                let child_hl = self
                                    .sidebar_highlighted_dir
                                    .as_ref()
                                    .is_some_and(|h| Self::sidebar_dir_matches(h, &child));
                                let child_exp = self.is_sidebar_dir_expanded(&child);
                                let child_click = child.clone();
                                let child_chev = child.clone();
                                let grand_children: Vec<PathBuf> = if child_exp {
                                    self.sidebar_children_cache
                                        .get(&Self::normalize_dir_key(&child))
                                        .cloned()
                                        .unwrap_or_default()
                                        .into_iter()
                                        .take(20)
                                        .collect()
                                } else {
                                    Vec::new()
                                };
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(1.0))
                                    .child(
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "loc-sub-{i}-{ci}"
                                            ))))
                                            .on_mouse_down(MouseButton::Right, {
                                                let dir = child.clone();
                                                cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                                                    app.open_folder_context_menu(
                                                        dir.clone(),
                                                        super::context_menus::FolderRowKind::Child,
                                                        ev.position,
                                                        window,
                                                        cx,
                                                    );
                                                })
                                            })
                                            .pl(px(20.0))
                                            .pr_2()
                                            .py(px(3.0))
                                            .rounded_md()
                                            .text_xs()
                                            .cursor_pointer()
                                            .flex()
                                            .items_center()
                                            .gap(px(5.0))
                                            .when(child_hl, |d| {
                                                d.bg(rgb(0x1f3d66))
                                                    .border_1()
                                                    .border_color(rgb(ACCENT_BLUE))
                                            })
                                            .when(!child_hl && child_active, |d| {
                                                d.bg(rgb(0x283a56))
                                            })
                                            .hover(|s| s.bg(rgb(0x25252a)))
                                            .text_color(if child_hl || child_active {
                                                rgb(0xffffff)
                                            } else {
                                                rgb(TEXT_SECONDARY)
                                            })
                                            .on_click(cx.listener(move |app, _, window, cx| {
                                                app.sidebar_highlighted_dir = None;
                                                app.load_directory(
                                                    child_click.clone(),
                                                    window,
                                                    cx,
                                                );
                                            }))
                                            .child(
                                                div()
                                                    .id(ElementId::Name(SharedString::from(format!(
                                                        "loc-sub-chev-{i}-{ci}"
                                                    ))))
                                                    .p(px(1.5))
                                                    .rounded_sm()
                                                    .hover(|s| s.bg(rgb(0x3a3a44)))
                                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                        cx.stop_propagation();
                                                    })
                                                    .on_click(cx.listener(move |app, _, _, cx| {
                                                        app.toggle_sidebar_dir_expanded(
                                                            &child_chev,
                                                            cx,
                                                        );
                                                    }))
                                                    .child(icons::icon(
                                                        if child_exp {
                                                            icons::CHEVRON_DOWN
                                                        } else {
                                                            icons::CHEVRON_RIGHT
                                                        },
                                                        9.0,
                                                        TEXT_MUTED,
                                                    )),
                                            )
                                            .child(icons::icon(icons::FOLDER, 12.0, TEXT_MUTED))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .overflow_hidden()
                                                    .whitespace_nowrap()
                                                    .child(cname),
                                            )
                                            .children(self.other_pane_marker(&child)),
                                    )
                                    .children(grand_children.into_iter().enumerate().map(
                                        |(gi, gc)| {
                                            let gname = gc
                                                .file_name()
                                                .and_then(|s| s.to_str())
                                                .unwrap_or("")
                                                .to_string();
                                            let gc_active = self.current_dir.as_ref().is_some_and(
                                                |cur| Self::sidebar_dir_matches(cur, &gc),
                                            );
                                            let gc_hl = self
                                                .sidebar_highlighted_dir
                                                .as_ref()
                                                .is_some_and(|h| Self::sidebar_dir_matches(h, &gc));
                                            let gc_click = gc.clone();
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "loc-gc-{i}-{ci}-{gi}"
                                                ))))
                                                .on_mouse_down(MouseButton::Right, {
                                                    let dir = gc.clone();
                                                    cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                                                        app.open_folder_context_menu(
                                                            dir.clone(),
                                                            super::context_menus::FolderRowKind::Child,
                                                            ev.position,
                                                            window,
                                                            cx,
                                                        );
                                                    })
                                                })
                                                .pl(px(36.0))
                                                .pr_2()
                                                .py(px(2.5))
                                                .rounded_md()
                                                .text_xs()
                                                .cursor_pointer()
                                                .flex()
                                                .items_center()
                                                .gap(px(5.0))
                                                .when(gc_hl, |d| {
                                                    d.bg(rgb(0x1f3d66))
                                                        .border_1()
                                                        .border_color(rgb(ACCENT_BLUE))
                                                })
                                                .when(!gc_hl && gc_active, |d| d.bg(rgb(0x283a56)))
                                                .hover(|s| s.bg(rgb(0x25252a)))
                                                .text_color(if gc_hl || gc_active {
                                                    rgb(0xffffff)
                                                } else {
                                                    rgb(TEXT_SECONDARY)
                                                })
                                                .on_click(cx.listener(move |app, _, window, cx| {
                                                    app.sidebar_highlighted_dir = None;
                                                    app.load_directory(
                                                        gc_click.clone(),
                                                        window,
                                                        cx,
                                                    );
                                                }))
                                                .child(icons::icon(icons::FOLDER, 11.5, TEXT_MUTED))
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .overflow_hidden()
                                                        .whitespace_nowrap()
                                                        .child(gname),
                                                )
                                        },
                                    ))
                            }))
                    }))
                    // Folder Trash quick entry (persistent across sessions)
                    .when(
                        self.current_dir.is_some()
                            && (!crate::trash::uses_system_trash()
                                || !self.folder_trash_items.is_empty()),
                        |col| {
                        let trash_count = self.folder_trash_items.len();
                        let active = self.active_drawer == ActiveDrawer::Trash;
                        col.child(div().h(px(1.0)).w_full().my_2().bg(rgb(0x2a2a30)))
                            .child(
                                div()
                                    .id("sidebar-folder-trash")
                                    .px_1p5()
                                    .py(px(4.5))
                                    .rounded_md()
                                    .text_xs()
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .bg(if active {
                                        rgb(0x3a2026)
                                    } else {
                                        rgb(0x1b1b1e)
                                    })
                                    .hover(|s| s.bg(rgb(0x282126)))
                                    .text_color(if trash_count > 0 {
                                        rgb(0xfca5a5)
                                    } else {
                                        rgb(TEXT_MUTED)
                                    })
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.refresh_folder_trash();
                                        app.active_drawer =
                                            if app.active_drawer == ActiveDrawer::Trash {
                                                ActiveDrawer::None
                                            } else {
                                                ActiveDrawer::Trash
                                            };
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(icons::icon(
                                                icons::TRASH,
                                                12.5,
                                                if trash_count > 0 {
                                                    0xf87171
                                                } else {
                                                    TEXT_MUTED
                                                },
                                            ))
                                            .child(if crate::trash::uses_system_trash() {
                                                tr!("Legacy Trash")
                                            } else {
                                                tr!("Folder Trash")
                                            }),
                                    )
                                    .child(
                                        div()
                                            .px_1p5()
                                            .rounded_full()
                                            .bg(if trash_count > 0 {
                                                rgb(0x521d24)
                                            } else {
                                                rgb(BG_CARD)
                                            })
                                            .text_color(if trash_count > 0 {
                                                rgb(0xfecaca)
                                            } else {
                                                rgb(TEXT_MUTED)
                                            })
                                            .child(format!("{trash_count}")),
                                    ),
                            )
                    },
                    ),
            )
            // Collapsible Scopes + Technical EXIF panel (auto-shown in Edit mode or via Scopes toggle)
            .when(show_scopes_panel, |col| {
                col.child(
                    div()
                        .id("sidebar-scopes-panel")
                        .flex_shrink_0()
                        .max_h(px(540.0))
                        .border_t_1()
                        .border_color(rgb(0x2d2d33))
                        .p_2p5()
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .child(
                            div()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(scope_tab("sc-wave", tr!("Wave"), ScopeMode::Waveform, cx))
                                .child(scope_tab("sc-parade", tr!("Parade"), ScopeMode::Parade, cx))
                                .child(scope_tab("sc-vec", tr!("Vec"), ScopeMode::Vectorscope, cx))
                                .child(scope_tab("sc-cie", tr!("CIE"), ScopeMode::Chromaticity, cx))
                                .child(scope_tab("sc-hist", tr!("Hist"), ScopeMode::Histogram, cx)),
                        )
                        // Scope dynamic-range scale: SDR (0-100%) | +Stops (EDR headroom) | PQ Nits (ST 2084)
                        .child(
                            div()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .gap_1()
                                .children(ScopeScale::ALL.into_iter().map(|sc_scale| {
                                    let active = self.scope_scale == sc_scale;
                                    div()
                                        .id(ElementId::Name(SharedString::from(format!(
                                            "sc-scale-{sc_scale:?}"
                                        ))))
                                        .flex_1()
                                        .py(px(1.0))
                                        .rounded_sm()
                                        .flex()
                                        .justify_center()
                                        .text_size(px(9.5))
                                        .cursor_pointer()
                                        .bg(if active {
                                            if sc_scale == ScopeScale::Sdr {
                                                rgb(BG_CARD_HOVER)
                                            } else {
                                                rgb(0x1f3652)
                                            }
                                        } else {
                                            rgb(BG_SIDEBAR)
                                        })
                                        .border_1()
                                        .border_color(if active && sc_scale != ScopeScale::Sdr {
                                            rgb(0x38bdf8)
                                        } else {
                                            rgb(0x282830)
                                        })
                                        .text_color(if active {
                                            if sc_scale == ScopeScale::Sdr {
                                                rgb(TEXT_PRIMARY)
                                            } else {
                                                rgb(0x7dd3fc)
                                            }
                                        } else {
                                            rgb(TEXT_MUTED)
                                        })
                                        .on_click(cx.listener(move |app, _, window, cx| {
                                            app.scope_scale = sc_scale;
                                            if app.mode == ViewMode::Edit && app.working.is_some() {
                                                app.reprocess_preview(window, cx);
                                            } else {
                                                app.refresh_scope_from_selection(window);
                                                cx.notify();
                                            }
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
                                .border_1()
                                .border_color(rgb(BORDER_SUBTLE))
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
                                        .child(tr!("No Scope"))
                                        .into_any_element(),
                                }),
                        )
                        // Scale legend + live HDR peak telemetry
                        .child(
                            div()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_between()
                                .text_size(px(9.5))
                                .child(
                                    div()
                                        .text_color(if self.hdr_stats.peak_stops > 0.05 {
                                            rgb(0x7dd3fc)
                                        } else {
                                            rgb(TEXT_MUTED)
                                        })
                                        .child(if self.hdr_stats.peak_stops > 0.05 {
                                            tr!("Peak +%.1f EV (%.0f nits)", self.hdr_stats.peak_stops, self.hdr_stats.peak_nits)
                                        } else {
                                            tr!("Peak %.0f nits (SDR)", self.hdr_stats.peak_nits)
                                        }),
                                )
                                .child(
                                    div()
                                        .text_color(rgb(TEXT_MUTED))
                                        .child(if self.hdr_stats.hdr_pixel_pct >= 0.1 {
                                            tr!("%.1f%% HDR", self.hdr_stats.hdr_pixel_pct)
                                        } else {
                                            match self.scope_scale {
                                                ScopeScale::Sdr => "0-100%".to_string(),
                                                ScopeScale::HdrStops => "203 nit | +4 EV".to_string(),
                                                ScopeScale::HdrPqNits => "0-10k nits".to_string(),
                                            }
                                        }),
                                ),
                        )
                        .child({
                            let tech_expanded = self.technical_metadata_expanded;
                            let cropped_str = self
                                .primary_index
                                .and_then(|i| self.photos.get(i))
                                .and_then(|p| self.edits.get(&p.path))
                                .filter(|e| !e.crop.is_full() && tech.width > 0 && tech.height > 0)
                                .map(|e| {
                                    let cw = (tech.width as f32 * e.crop.w).round().max(1.0) as u32;
                                    let ch = (tech.height as f32 * e.crop.h).round().max(1.0) as u32;
                                    format!("{cw} × {ch}")
                                });
                            let bit_str = tech.bit_depth.map(|b| tr!("%lld-bit", b));
                            let has_essentials = res_str.is_some()
                                || cropped_str.is_some()
                                || bit_str.is_some()
                                || tech.color_space.is_some();
                            div()
                                .id("sidebar-exif-scroll")
                                .flex_1()
                                .min_h(px(if tech_expanded { 96.0 } else { 52.0 }))
                                .max_h(px(if tech_expanded { 235.0 } else { 92.0 }))
                                .overflow_y_scroll()
                                .flex()
                                .flex_col()
                                .gap(px(1.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .mb(px(1.0))
                                        .child(
                                            div()
                                                .id("lbl-exif-sidebar")
                                                .flex()
                                                .items_center()
                                                .gap(px(4.0))
                                                .text_size(px(9.5))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .cursor_pointer()
                                                .tooltip(make_tooltip(if tech_expanded {
                                                    tr!("Collapse Technical Metadata to essentials")
                                                } else {
                                                    tr!("Expand full Technical EXIF")
                                                }))
                                                .on_click(cx.listener(|app, _, _, cx| {
                                                    app.technical_metadata_expanded =
                                                        !app.technical_metadata_expanded;
                                                    app.save_workspace_settings();
                                                    cx.notify();
                                                }))
                                                .child(icons::icon(
                                                    if tech_expanded {
                                                        icons::CHEVRON_DOWN
                                                    } else {
                                                        icons::CHEVRON_RIGHT
                                                    },
                                                    8.5,
                                                    TEXT_MUTED,
                                                ))
                                                .child(tr!("TECHNICAL")),
                                        )
                                        .child(
                                            div()
                                                .id("btn-open-raw-meta-json")
                                                .size(px(20.0))
                                                .rounded_sm()
                                                .bg(rgb(BG_CARD))
                                                .border_1()
                                                .border_color(rgb(BORDER_SUBTLE))
                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .tooltip(make_tooltip(tr!("Inspect Raw EXIF / XMP JSON")))
                                                .on_click(cx.listener(|app, _, _, cx| {
                                                    app.show_raw_metadata_modal = true;
                                                    cx.notify();
                                                }))
                                                .child(icons::icon(icons::VARIABLES, 11.0, 0x93c5fd)),
                                        ),
                                )
                                .when(tech_expanded, |c| {
                                    c.children(tech_row("camera", tr!("Camera"), tech.camera.clone(), cx))
                                        .children(tech_row(
                                            "serial",
                                            tr!("Serial No."),
                                            tech.serial_number.clone(),
                                            cx,
                                        ))
                                        .children(tech_row(
                                            "fw",
                                            tr!("Firmware"),
                                            tech.software.clone(),
                                            cx,
                                        ))
                                        .children(tech_row("lens", tr!("Lens"), tech.lens.clone(), cx))
                                        .children(tech_row(
                                            "lens-id",
                                            tr!("Lens ID"),
                                            tech.lens_id.clone(),
                                            cx,
                                        ))
                                        .children(tech_row(
                                            "captured",
                                            tr!("Captured"),
                                            tech.captured.clone(),
                                            cx,
                                        ))
                                        .children(tech_row(
                                            "modified",
                                            tr!("Modified"),
                                            tech.modified.clone(),
                                            cx,
                                        ))
                                        .children(tech_row(
                                            "fl",
                                            tr!("Focal Length"),
                                            tech.focal_length.clone(),
                                            cx,
                                        ))
                                        .children(tech_row(
                                            "fl35",
                                            tr!("35mm Eq."),
                                            tech.focal_length_35mm.clone(),
                                            cx,
                                        ))
                                        .children(tech_row(
                                            "ap",
                                            tr!("Aperture"),
                                            tech.aperture.clone(),
                                            cx,
                                        ))
                                        .children(tech_row(
                                            "shutter",
                                            tr!("Shutter"),
                                            tech.shutter.clone(),
                                            cx,
                                        ))
                                        .children(tech_row(
                                            "ev",
                                            tr!("EV Comp."),
                                            tech.exposure_bias.clone(),
                                            cx,
                                        ))
                                        .children(tech_row(
                                            "iso",
                                            tr!("ISO"),
                                            tech.iso.map(|v| v.to_string()),
                                            cx,
                                        ))
                                        .children(tech_row(
                                            "wb",
                                            tr!("White Bal."),
                                            tech.white_balance.clone(),
                                            cx,
                                        ))
                                        .children(tech_row(
                                            "meter",
                                            tr!("Metering"),
                                            tech.metering_mode.clone(),
                                            cx,
                                        ))
                                        .children(tech_row(
                                            "prog",
                                            tr!("Program"),
                                            tech.exposure_program.clone(),
                                            cx,
                                        ))
                                        .children(tech_row("flash", tr!("Flash"), tech.flash.clone(), cx))
                                        .children(tech_row(
                                            "sc",
                                            tr!("Shutter Count"),
                                            tech.shutter_count.map(crate::locale_format::format_int),
                                            cx,
                                        ))
                                        .children(tech_row(
                                            "temp",
                                            tr!("Camera Temp."),
                                            tech.camera_temperature.map(|t| format!("{t} °C")),
                                            cx,
                                        ))
                                })
                                .children(tech_row("res", tr!("Resolution"), res_str, cx))
                                .children(tech_row("crop", tr!("Cropped"), cropped_str, cx))
                                .children(tech_row("bits", tr!("Bit Depth"), bit_str, cx))
                                .children(tech_row("cs", tr!("Color Space"), tech.color_space, cx))
                                .when(tech_expanded || !has_essentials, |c| {
                                    c.children(tech_row("size", tr!("File Size"), size_str, cx))
                                })
                                .when(tech_expanded, |c| {
                                    c.children(tech_row("c2pa", tr!("C2PA"), c2pa_str, cx))
                                })
                        })
                )
            })
            // Face model download progress strip (always visible while downloading, PR #170)
            .children(self.render_face_model_sidebar_strip(cx))
            // Bottom Sidebar Footer: dedicated Activity toggle + dedicated Scopes/EXIF toggle
            .child(
                div()
                    .h(px(32.0))
                    .border_t_1()
                    .border_color(rgb(0x2d2d33))
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .id("sidebar-activity-footer")
                            .flex_1()
                            .h_full()
                            .px_2()
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_xs()
                            .cursor_pointer()
                            .bg(if self.show_sidebar_activity {
                                rgb(0x232836)
                            } else {
                                rgb(0x1b1b1e)
                            })
                            .hover(|s| s.bg(rgb(0x242429)))
                            .tooltip(make_tooltip(tr!("Activity: running tasks and recent history")))
                            .on_click(cx.listener(|app, _, _, cx| app.toggle_activity_popover(cx)))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .child(icons::icon(
                                        icons::CLOCK_ACTIVITY,
                                        13.0,
                                        if self.activity_text == "Idle" {
                                            TEXT_SECONDARY
                                        } else {
                                            ACCENT_ORANGE
                                        },
                                    ))
                                    .child(
                                        div()
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_color(if self.activity_text == "Idle" {
                                                rgb(TEXT_SECONDARY)
                                            } else {
                                                rgb(ACCENT_ORANGE)
                                            })
                                            .child(if self.activity_text == "Idle" {
                                                tr!("Activity").to_string()
                                            } else {
                                                crate::l10n::tr(&self.activity_text).to_string()
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(if self.show_sidebar_activity { "▾" } else { "▴" }),
                            ),
                    )
                    .child(div().w(px(1.0)).h(px(18.0)).bg(rgb(0x2d2d33)))
                    .child(
                        div()
                            .id("sidebar-scopes-footer")
                            .h_full()
                            .px_2()
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_xs()
                            .cursor_pointer()
                            .bg(if show_scopes_panel {
                                rgb(0x232836)
                            } else {
                                rgb(0x1b1b1e)
                            })
                            .hover(|s| s.bg(rgb(0x242429)))
                            .tooltip(make_tooltip(tr!("Show / hide Scopes & Technical EXIF")))
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.show_sidebar_scopes = !app.show_sidebar_scopes;
                                app.save_workspace_settings();
                                if app.show_sidebar_scopes {
                                    app.refresh_scope_from_selection(window);
                                }
                                cx.notify();
                            }))
                            .child(icons::icon(
                                icons::SLIDERS,
                                12.0,
                                if show_scopes_panel {
                                    0x93c5fd
                                } else {
                                    TEXT_SECONDARY
                                },
                            ))
                            .child(
                                div()
                                    .text_color(if show_scopes_panel {
                                        rgb(0x93c5fd)
                                    } else {
                                        rgb(TEXT_SECONDARY)
                                    })
                                    .child(tr!("Scopes")),
                            ),
                    ),
            )
    }


}

impl PhotoApp {
    /// The live part of Activity: running background tasks and this session's log. Shown at the
    /// top of the Activity popover (SwiftUI's active-task rows).
    pub(super) fn render_activity_live_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
                let total_photos = self.photos.len();
                let thumbs_loading = total_photos > 0 && self.thumb_loaded_count < total_photos;
                let meta_err = self
                    .meta_write_error
                    .lock()
                    .ok()
                    .and_then(|g| g.clone());
                let mut active_tasks: Vec<(String, String, Option<f32>, Option<&'static str>)> =
                    Vec::new();
                if thumbs_loading {
                    let frac = (self.thumb_loaded_count as f32 / total_photos.max(1) as f32)
                        .clamp(0.0, 1.0);
                    active_tasks.push((
                        tr!("Thumbnails").to_string(),
                        format!("{}/{}", self.thumb_loaded_count, total_photos),
                        Some(frac),
                        None,
                    ));
                }
                if self.is_scanning_faces {
                    let frac = (self.face_scan_done as f32 / self.face_scan_total.max(1) as f32)
                        .clamp(0.0, 1.0);
                    let detail = if self.face_scan_failed > 0 {
                        tr!("%lld/%lld (%lld failed)", self.face_scan_done, self.face_scan_total, self.face_scan_failed)
                    } else {
                        format!("{}/{}", self.face_scan_done, self.face_scan_total)
                    };
                    active_tasks.push((
                        tr!("Face Scan").to_string(),
                        detail,
                        Some(frac),
                        Some("faces"),
                    ));
                }
                if self.is_ingesting {
                    active_tasks.push((
                        tr!("Ingest").to_string(),
                        tr!("Copying…").to_string(),
                        None,
                        Some("ingest"),
                    ));
                }
                if self.is_uploading {
                    active_tasks.push((
                        tr!("Upload").to_string(),
                        tr!("Delivering…").to_string(),
                        None,
                        Some("upload"),
                    ));
                }
                if self.is_running_auto_draft {
                    let frac = (self.auto_draft_done as f32
                        / self.auto_draft_total.max(1) as f32)
                        .clamp(0.0, 1.0);
                    active_tasks.push((
                        tr!("Auto Draft").to_string(),
                        format!("{}/{}", self.auto_draft_done, self.auto_draft_total),
                        Some(frac),
                        Some("autodraft"),
                    ));
                }
                if let Some(progress) = self.face_model_download.progress() {
                    active_tasks.push((
                        tr!("Face Models").to_string(),
                        if face_model_progress_is_preparing(progress) {
                            tr!("Preparing…").to_string()
                        } else {
                            format!("{}%", face_model_progress_percent(progress))
                        },
                        Some(progress.clamp(0.0, 1.0)),
                        Some("models"),
                    ));
                }
                if self.is_analyzing_similarity {
                    let frac = (self.similarity_done as f32
                        / self.similarity_total.max(1) as f32)
                        .clamp(0.0, 1.0);
                    active_tasks.push((
                        tr!("Visual Similarity").to_string(),
                        format!("{}/{}", self.similarity_done, self.similarity_total),
                        Some(frac),
                        None,
                    ));
                }
                if self.is_developing_raw {
                    active_tasks.push((
                        tr!("RAW Develop").to_string(),
                        tr!("Processing…").to_string(),
                        None,
                        None,
                    ));
                }
                if active_tasks.is_empty() && self.activity_text != "Idle" {
                    active_tasks.push((
                        tr!("Task").to_string(),
                        crate::l10n::tr(&self.activity_text).to_string(),
                        None,
                        None,
                    ));
                }

                    div()
                        .id("sidebar-activity-panel")
                        .max_h(px(260.0))
                        .border_t_1()
                        .border_color(rgb(0x2d2d33))
                        .bg(rgb(0x18181b))
                        .p_2p5()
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
                                        .text_size(px(10.0))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(TEXT_SECONDARY))
                                        .child(tr!("ACTIVITY")),
                                )
                                .when(!self.activity_log.is_empty(), |r| {
                                    r.child(
                                        div()
                                            .id("btn-clear-activity-log")
                                            .size(px(18.0))
                                            .rounded_sm()
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .tooltip(make_tooltip(tr!("Clear activity log")))
                                            .on_click(cx.listener(|app, _, _, cx| {
                                                app.activity_log.clear();
                                                cx.notify();
                                            }))
                                            .child(icons::icon(icons::TRASH, 11.0, TEXT_MUTED)),
                                    )
                                }),
                        )
                        // Active background tasks
                        .child(if active_tasks.is_empty() {
                            div()
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .bg(rgb(BG_CARD))
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
                                .child(tr!("Idle"))
                                .into_any_element()
                        } else {
                            div()
                                .flex()
                                .flex_col()
                                .gap_1p5()
                                .children(active_tasks.into_iter().map(
                                    |(label, detail, pct, cancel_kind)| {
                                        div()
                                            .px_2()
                                            .py_1p5()
                                            .rounded_sm()
                                            .bg(rgb(0x232632))
                                            .border_1()
                                            .border_color(rgb(0x364463))
                                            .flex()
                                            .flex_col()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap_1()
                                                    .text_xs()
                                                    .child(
                                                        div()
                                                            .font_weight(gpui::FontWeight::MEDIUM)
                                                            .text_color(rgb(0xfbbf24))
                                                            .child(label),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap_1()
                                                            .child(
                                                                div()
                                                                    .text_size(px(10.0))
                                                                    .text_color(rgb(TEXT_SECONDARY))
                                                                    .child(detail),
                                                            )
                                                            .when_some(cancel_kind, |r, kind| {
                                                                r.child(
                                                                    div()
                                                                        .id(ElementId::Name(
                                                                            SharedString::from(
                                                                                format!(
                                                                                    "act-cancel-{kind}"
                                                                                ),
                                                                            ),
                                                                        ))
                                                                        .px(px(4.0))
                                                                        .rounded_sm()
                                                                        .bg(rgb(0x3a2328))
                                                                        .hover(|s| {
                                                                            s.bg(rgb(0x522a32))
                                                                        })
                                                                        .text_size(px(9.5))
                                                                        .text_color(rgb(0xfca5a5))
                                                                        .cursor_pointer()
                                                                        .on_click(cx.listener(
                                                                            move |app, _, _, cx| {
                                                                                match kind {
                                                                                    "faces" => app
                                                                                        .face_scan_cancel
                                                                                        .store(
                                                                                            true,
                                                                                            Ordering::Relaxed,
                                                                                        ),
                                                                                    "ingest" => app
                                                                                        .ingest_cancel
                                                                                        .store(
                                                                                            true,
                                                                                            Ordering::Relaxed,
                                                                                        ),
                                                                                    "upload" => app
                                                                                        .upload_cancel
                                                                                        .store(
                                                                                            true,
                                                                                            Ordering::Relaxed,
                                                                                        ),
                                                                                    "autodraft" => app
                                                                                        .auto_draft_cancel
                                                                                        .store(
                                                                                            true,
                                                                                            Ordering::Relaxed,
                                                                                        ),
                                                                                    "models" => app
                                                                                        .face_model_download_cancel
                                                                                        .store(
                                                                                            true,
                                                                                            Ordering::Relaxed,
                                                                                        ),
                                                                                    _ => {}
                                                                                }
                                                                                let task_name = match kind {
                                                                                    "faces" => tr!("Face Scan"),
                                                                                    "ingest" => tr!("Ingest"),
                                                                                    "upload" => tr!("Upload"),
                                                                                    "autodraft" => tr!("Auto Draft"),
                                                                                    "models" => tr!("Face Models"),
                                                                                    _ => tr!("Task"),
                                                                                };
                                                                                app.status_message =
                                                                                    tr!("Cancelling %@...", task_name);
                                                                                cx.notify();
                                                                            },
                                                                        ))
                                                                        .child("✕"),
                                                                )
                                                            }),
                                                    ),
                                            )
                                            .when_some(pct, |c, frac| {
                                                c.child(
                                                    div()
                                                        .w_full()
                                                        .h(px(4.0))
                                                        .rounded_full()
                                                        .bg(rgb(0x16161a))
                                                        .overflow_hidden()
                                                        .child(
                                                            div()
                                                                .h_full()
                                                                .w(relative(frac))
                                                                .bg(rgb(ACCENT_BLUE)),
                                                        ),
                                                )
                                            })
                                    },
                                ))
                                .into_any_element()
                        })
                        // Metadata writer error banner if any
                        .when_some(meta_err, |c, err_text| {
                            c.child(
                                div()
                                    .px_2()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(rgb(0x3a1d24))
                                    .border_1()
                                    .border_color(rgb(0x7f1d1d))
                                    .text_size(px(10.0))
                                    .text_color(rgb(0xfca5a5))
                                    .child(err_text),
                            )
                        })
                        // Recent Imported Folders quick-open strip (reopen any shoot folder in a tab)
                        .when_some(
                            {
                                let recent = self.recent_imported_folders();
                                if recent.is_empty() { None } else { Some(recent) }
                            },
                            |c, recent_folders| {
                                c.child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_size(px(9.0))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(rgb(TEXT_MUTED))
                                                .child(tr!("RECENT IMPORTED FOLDERS")),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_wrap()
                                                .gap_1()
                                                .children(recent_folders.into_iter().enumerate().map(
                                                    |(fi, folder)| {
                                                        let name = folder
                                                            .file_name()
                                                            .and_then(|s| s.to_str())
                                                            .unwrap_or(tr!("Folder"))
                                                            .to_string();
                                                        let tip = tr!("Open in tab: %@", folder.display());
                                                        div()
                                                            .id(ElementId::Name(SharedString::from(
                                                                format!("act-recent-imp-{fi}"),
                                                            )))
                                                            .px_1p5()
                                                            .py(px(2.0))
                                                            .rounded_sm()
                                                            .bg(rgb(0x1b2b44))
                                                            .border_1()
                                                            .border_color(rgb(0x305080))
                                                            .hover(|s| s.bg(rgb(0x243b5e)))
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(3.0))
                                                            .text_size(px(10.0))
                                                            .text_color(rgb(0x93c5fd))
                                                            .cursor_pointer()
                                                            .tooltip(make_tooltip(tip))
                                                            .on_click(cx.listener(
                                                                move |app, _, window, cx| {
                                                                    app.open_folder_in_new_tab_or_focus(
                                                                        folder.clone(),
                                                                        window,
                                                                        cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child(icons::icon(
                                                                icons::FOLDER,
                                                                10.0,
                                                                0x93c5fd,
                                                            ))
                                                            .child(name)
                                                    },
                                                )),
                                        ),
                                )
                            },
                        )
                        // Recent activity log
                        .when(!self.activity_log.is_empty(), |c| {
                            c.child(
                                div()
                                    .id("sidebar-activity-log-scroll")
                                    .max_h(px(120.0))
                                    .overflow_y_scroll()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.0))
                                    .children(self.activity_log.iter().enumerate().map(|(ei, entry)| {
                                        let folders = entry.imported_folders.clone();
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_start()
                                                    .gap_1p5()
                                                    .text_size(px(10.0))
                                                    .child(
                                                        div()
                                                            .flex_shrink_0()
                                                            .text_color(rgb(TEXT_MUTED))
                                                            .child(entry.time.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .text_color(if entry.is_error {
                                                                rgb(0xfca5a5)
                                                            } else {
                                                                rgb(TEXT_SECONDARY)
                                                            })
                                                            .child(entry.message.clone()),
                                                    ),
                                            )
                                            .when(!folders.is_empty(), |row| {
                                                row.child(
                                                    div()
                                                        .pl_3()
                                                        .flex()
                                                        .flex_wrap()
                                                        .gap_1()
                                                        .children(folders.into_iter().enumerate().map(
                                                            |(fi, folder)| {
                                                                let exists = folder.is_dir();
                                                                let fname = folder
                                                                    .file_name()
                                                                    .and_then(|s| s.to_str())
                                                                    .unwrap_or(tr!("Folder"))
                                                                    .to_string();
                                                                div()
                                                                    .id(ElementId::Name(
                                                                        SharedString::from(format!(
                                                                            "act-log-f-{ei}-{fi}"
                                                                        )),
                                                                    ))
                                                                    .px_1p5()
                                                                    .py(px(1.0))
                                                                    .rounded_sm()
                                                                    .bg(if exists {
                                                                        rgb(0x1b2b44)
                                                                    } else {
                                                                        rgb(BG_CARD)
                                                                    })
                                                                    .text_size(px(9.5))
                                                                    .text_color(if exists {
                                                                        rgb(0x93c5fd)
                                                                    } else {
                                                                        rgb(TEXT_MUTED)
                                                                    })
                                                                    .when(exists, |b| {
                                                                        b.cursor_pointer().on_click(
                                                                            cx.listener(
                                                                                move |app, _, window, cx| {
                                                                                    app.open_folder_in_new_tab_or_focus(
                                                                                        folder.clone(),
                                                                                        window,
                                                                                        cx,
                                                                                    );
                                                                                },
                                                                            ),
                                                                        )
                                                                    })
                                                                    .child(fname)
                                                            },
                                                        )),
                                                )
                                            })
                                    })),
                            )
                        })
    }
}
