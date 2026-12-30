use super::*;

impl PhotoApp {
    // -------------------------------------------------------------------------
    // Primary Workspace 1: Personal Mission Planning (3.0.0-beta.9/10)
    //   Top = 7-Day NLE Timeline, Bottom = Two-Column Inline Mission Editor
    // -------------------------------------------------------------------------

    pub(super) fn render_planning_center(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let today = chrono::Local::now().date_naive();
        let start_day = self.planning_window_start;
        let visible_days = self.planning_visible_days.clamp(3, 7);
        let end_day = start_day + chrono::Duration::days(visible_days as i64 - 1);
        let range_title = format!(
            "{} – {}",
            start_day.format("%b %e"),
            end_day.format("%b %e, %Y")
        );
        let hours_mode = self.planning_hours_mode;
        let start_min = hours_mode.start_minute();
        let total_min = hours_mode.total_minutes().max(60) as f32;
        let selected_mission = self
            .planning_selected_mission_id
            .as_deref()
            .and_then(|id| self.mission_store.mission(id))
            .cloned();

        let timeline_header = div()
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
            .gap_2()
            // Left: date window navigation
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .id("plan-win-prev")
                            .size(px(26.0))
                            .rounded_sm()
                            .bg(rgb(BG_CARD))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .tooltip(make_tooltip("Previous window"))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.planning_window_start -=
                                    chrono::Duration::days(app.planning_visible_days as i64);
                                cx.notify();
                            }))
                            .child(icons::icon(icons::CHEVRON_LEFT, 11.0, TEXT_PRIMARY)),
                    )
                    .child(
                        div()
                            .id("plan-win-today")
                            .size(px(26.0))
                            .rounded_sm()
                            .bg(rgb(BG_CARD))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .tooltip(make_tooltip("Jump to Today"))
                            .on_click(cx.listener(|app, _, _, cx| {
                                let t = chrono::Local::now().date_naive();
                                app.planning_window_start = t;
                                app.planning_displayed_year = chrono::Datelike::year(&t);
                                app.planning_displayed_month = chrono::Datelike::month(&t);
                                cx.notify();
                            }))
                            .child(icons::icon(icons::CALENDAR, 13.0, TEXT_PRIMARY)),
                    )
                    .child(
                        div()
                            .id("plan-win-next")
                            .size(px(26.0))
                            .rounded_sm()
                            .bg(rgb(BG_CARD))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .tooltip(make_tooltip("Next window"))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.planning_window_start +=
                                    chrono::Duration::days(app.planning_visible_days as i64);
                                cx.notify();
                            }))
                            .child(icons::icon(icons::CHEVRON_RIGHT, 11.0, TEXT_PRIMARY)),
                    )
                    .child(
                        div()
                            .ml_1p5()
                            .text_sm()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_PRIMARY))
                            .child(range_title),
                    ),
            )
            // Right: day count, hours mode, snap interval, + Mission button
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    // Day count (3d / 5d / 7d)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .rounded_sm()
                            .bg(rgb(0x232328))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .children([3usize, 5, 7].into_iter().map(|d| {
                                let active = visible_days == d;
                                div()
                                    .id(ElementId::Name(SharedString::from(format!("plan-days-{d}"))))
                                    .px_2()
                                    .py(px(3.0))
                                    .rounded_sm()
                                    .bg(if active {
                                        rgb(0x283a56)
                                    } else {
                                        rgb(0x232328)
                                    })
                                    .text_xs()
                                    .text_color(if active {
                                        rgb(0xffffff)
                                    } else {
                                        rgb(TEXT_SECONDARY)
                                    })
                                    .cursor_pointer()
                                    .tooltip(make_tooltip(format!("Show {d}-day timeline")))
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        app.planning_visible_days = d;
                                        app.save_workspace_settings();
                                        cx.notify();
                                    }))
                                    .child(format!("{d}d"))
                            })),
                    )
                    // Hours mode icon toggle
                    .child(
                        div()
                            .id("plan-hours-mode")
                            .size(px(26.0))
                            .rounded_sm()
                            .bg(if hours_mode == PlanningTimelineHoursMode::FullDay {
                                rgb(0x253858)
                            } else {
                                rgb(BG_CARD)
                            })
                            .border_1()
                            .border_color(if hours_mode == PlanningTimelineHoursMode::FullDay {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(BORDER_SUBTLE)
                            })
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .tooltip(make_tooltip(format!(
                                "Timeline hours: {} (click to toggle 24h)",
                                hours_mode.label()
                            )))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.planning_hours_mode = match app.planning_hours_mode {
                                    PlanningTimelineHoursMode::Daytime => {
                                        PlanningTimelineHoursMode::FullDay
                                    }
                                    PlanningTimelineHoursMode::FullDay => {
                                        PlanningTimelineHoursMode::Daytime
                                    }
                                };
                                cx.notify();
                            }))
                            .child(icons::icon(
                                icons::CLOCK_ACTIVITY,
                                13.0,
                                if hours_mode == PlanningTimelineHoursMode::FullDay {
                                    0x93c5fd
                                } else {
                                    TEXT_SECONDARY
                                },
                            )),
                    )
                    // Compact Snap interval icon+badge cycler
                    .child({
                        let snap = self.planning_snap_interval;
                        let short = match snap {
                            PlanningSnapInterval::FifteenMinutes => "15m",
                            PlanningSnapInterval::ThirtyMinutes => "30m",
                            PlanningSnapInterval::SixtyMinutes => "1h",
                        };
                        div()
                            .id("plan-snap-cycle")
                            .h(px(26.0))
                            .px_1p5()
                            .rounded_sm()
                            .bg(rgb(BG_CARD))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .cursor_pointer()
                            .tooltip(make_tooltip(format!(
                                "Snap step: {} (click to cycle 15m / 30m / 1h)",
                                snap.label()
                            )))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.planning_snap_interval = match app.planning_snap_interval {
                                    PlanningSnapInterval::FifteenMinutes => {
                                        PlanningSnapInterval::ThirtyMinutes
                                    }
                                    PlanningSnapInterval::ThirtyMinutes => {
                                        PlanningSnapInterval::SixtyMinutes
                                    }
                                    PlanningSnapInterval::SixtyMinutes => {
                                        PlanningSnapInterval::FifteenMinutes
                                    }
                                };
                                cx.notify();
                            }))
                            .child(icons::icon(icons::MAGNET, 11.5, TEXT_MUTED))
                            .child(short)
                    })
                    // Undo Deleted Mission button (when undo stack has deleted missions)
                    .when(!self.planning_deleted_undo.is_empty(), |row| {
                        row.child(
                            div()
                                .id("plan-btn-undo-del")
                                .h(px(26.0))
                                .px_2()
                                .rounded_sm()
                                .bg(rgb(BG_CARD))
                                .border_1()
                                .border_color(rgb(ACCENT_BLUE))
                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                .flex()
                                .items_center()
                                .gap_1()
                                .text_xs()
                                .text_color(rgb(0x93c5fd))
                                .cursor_pointer()
                                .tooltip(make_tooltip("Undo last deleted mission (⌘Z)"))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.undo_delete_mission(cx);
                                }))
                                .child(icons::icon(icons::UNDO_ARROW, 11.5, 0x93c5fd))
                                .child("Undo"),
                        )
                    })
                    // New Mission icon button
                    .child(
                        div()
                            .id("plan-btn-new-mission")
                            .size(px(26.0))
                            .rounded_sm()
                            .bg(rgb(ACCENT_BLUE))
                            .hover(|s| s.bg(rgb(0x2563eb)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .tooltip(make_tooltip("New mission"))
                            .on_click(cx.listener(|app, _, _, cx| {
                                let color = MissionColorPreset::ALL
                                    [app.mission_store.missions.len() % MissionColorPreset::ALL.len()];
                                app.create_mission_on_day(
                                    app.planning_window_start,
                                    12 * 60,
                                    15 * 60,
                                    "New Mission",
                                    color,
                                    &[],
                                    cx,
                                );
                            }))
                            .child(icons::icon(icons::PLUS_SMALL, 14.0, 0xffffff)),
                    ),
            );

        // Time ruler header
        let ruler = div()
            .h(px(24.0))
            .w_full()
            .flex_shrink_0()
            .bg(rgb(0x18181b))
            .border_b_1()
            .border_color(rgb(0x2a2a30))
            .flex()
            .items_center()
            .child(
                div()
                    .w(px(90.0))
                    .flex_shrink_0()
                    .px_2p5()
                    .flex()
                    .items_center()
                    .child(icons::icon(icons::CALENDAR, 11.0, TEXT_MUTED)),
            )
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .relative()
                    .children(hours_mode.ruler_hours().iter().copied().map(|hr| {
                        let frac = ((hr * 60 - start_min) as f32 / total_min).clamp(0.0, 1.0);
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left(relative(frac))
                            .pl(px(4.0))
                            .border_l_1()
                            .border_color(rgb(0x2a2a32))
                            .flex()
                            .items_center()
                            .text_size(px(9.5))
                            .text_color(rgb(TEXT_MUTED))
                            .child(format!("{hr:02}:00"))
                    })),
            );

        // NLE Day Tracks — fits visible days tightly without empty vertical slack
        let base_track_h = 48.0_f32;
        let natural_tracks_h =
            total_tracks_height(&self.mission_store, start_day, visible_days, base_track_h)
                .max(base_track_h);
        let viewport_h = self
            .planning_max_tracks_height
            .map(|cap| natural_tracks_h.min(cap.max(base_track_h)))
            .unwrap_or(natural_tracks_h)
            .min(360.0);

        let day_tracks = div()
            .id("plan-timeline-tracks")
            .w_full()
            .h(px(viewport_h))
            .flex_shrink_0()
            .overflow_y_scroll()
            .bg(rgb(0x141417))
            .flex()
            .flex_col()
            .children((0..visible_days).map(|day_off| {
                let d = start_day + chrono::Duration::days(day_off as i64);
                let is_today = d == today;
                let day_missions = self.mission_store.missions_on_day(d);
                let (placed, lanes) = place_day_clips(&day_missions);
                let day_seams: Vec<MissionClipSeam> = find_day_clip_seams(&placed);
                let lane_h = 44.0_f32;
                let row_h = (lanes as f32 * base_track_h).max(base_track_h);

                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "plan-track-{day_off}"
                    ))))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                            app.open_planning_day_menu(d, ev.position, window, cx);
                        }),
                    )
                    .w_full()
                    .h(px(row_h))
                    .flex_shrink_0()
                    .border_b_1()
                    .border_color(rgb(0x24242b))
                    .flex()
                    // Day gutter
                    .child(
                        div()
                            .w(px(90.0))
                            .h_full()
                            .flex_shrink_0()
                            .px_2p5()
                            .bg(if is_today {
                                rgb(0x1b2638)
                            } else {
                                rgb(0x19191d)
                            })
                            .border_r_1()
                            .border_color(rgb(0x2a2a32))
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(if is_today {
                                                gpui::FontWeight::SEMIBOLD
                                            } else {
                                                gpui::FontWeight::MEDIUM
                                            })
                                            .text_color(if is_today {
                                                rgb(0x93c5fd)
                                            } else {
                                                rgb(TEXT_PRIMARY)
                                            })
                                            .child(d.format("%a %e").to_string()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(9.0))
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(d.format("%b").to_string()),
                                    ),
                            )
                            .child(
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "plan-add-day-{day_off}"
                                    ))))
                                    .size(px(18.0))
                                    .rounded_sm()
                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .cursor_pointer()
                                    .tooltip(make_tooltip("Add mission on this day"))
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        let color = MissionColorPreset::ALL
                                            [app.mission_store.missions.len() % MissionColorPreset::ALL.len()];
                                        app.create_mission_on_day(
                                            d,
                                            10 * 60,
                                            13 * 60,
                                            "New Mission",
                                            color,
                                            &[],
                                            cx,
                                        );
                                    }))
                                    .child(icons::icon(icons::PLUS_SMALL, 11.0, TEXT_MUTED)),
                            ),
                    )
                    // Timeline clip track (drag empty space or double-click to create mission, drag clips to move/resize)
                    .child({
                        let track_bounds_cell = self.planning_track_bounds.clone();
                        let day_clip_edges: Vec<(String, i32, i32)> = day_missions
                            .iter()
                            .map(|m| (m.id.clone(), m.start_minute, m.end_minute))
                            .collect();
                        let day_all_edges: Vec<i32> = day_clip_edges
                            .iter()
                            .flat_map(|(_, s, e)| [*s, *e])
                            .collect();
                        let create_preview = self
                            .planning_create_drag
                            .as_ref()
                            .filter(|draft| draft.active && draft.day == d)
                            .map(|draft| (draft.start_minute, draft.end_minute, draft.space_held));
                        div()
                            .id(ElementId::Name(SharedString::from(format!(
                                "plan-track-lane-{day_off}"
                            ))))
                            .flex_1()
                            .h_full()
                            .relative()
                            .overflow_hidden()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |app, ev: &MouseDownEvent, _, cx| {
                                    let b = app.planning_track_bounds.get();
                                    let bw: f32 = b.size.width.into();
                                    let ox: f32 = b.origin.x.into();
                                    if bw <= 20.0 {
                                        return;
                                    }
                                    app.active_input = None;
                                    let mx: f32 = ev.position.x.into();
                                    if ev.click_count >= 2 {
                                        app.planning_create_drag = None;
                                        let frac = ((mx - ox) / bw).clamp(0.0, 0.96);
                                        let step = app.planning_snap_interval.minutes().max(15);
                                        let min_m = app.planning_hours_mode.start_minute();
                                        let max_m = app.planning_hours_mode.end_minute();
                                        let raw_min = start_min + (frac * total_min).round() as i32;
                                        let snapped_start =
                                            ((raw_min as f32 / step as f32).round() as i32 * step)
                                                .clamp(min_m, max_m - step);
                                        let snapped_end = (snapped_start + 120).min(max_m);
                                        let color = MissionColorPreset::ALL
                                            [app.mission_store.missions.len()
                                                % MissionColorPreset::ALL.len()];
                                        app.create_mission_on_day(
                                            d,
                                            snapped_start,
                                            snapped_end,
                                            "New Mission",
                                            color,
                                            &[],
                                            cx,
                                        );
                                    } else {
                                        let frac = ((mx - ox) / bw).clamp(0.0, 1.0);
                                        let step = app.planning_snap_interval.minutes().max(15);
                                        let min_m = app.planning_hours_mode.start_minute();
                                        let max_m = app.planning_hours_mode.end_minute();
                                        let raw_min = start_min + (frac * total_min).round() as i32;
                                        let anchor = snap_minute_magnetic(
                                            raw_min,
                                            step,
                                            &day_all_edges,
                                            min_m,
                                            max_m,
                                        );
                                        app.planning_create_drag = Some(PlanningCreateDrag {
                                            day: d,
                                            origin_x: ox,
                                            start_x: mx,
                                            last_x: mx,
                                            track_width: bw,
                                            neighbor_edges: day_all_edges.clone(),
                                            start_minute: anchor,
                                            end_minute: (anchor + step).min(max_m),
                                            active: false,
                                            space_held: false,
                                            move_origin_x: mx,
                                            move_origin_start_minute: anchor,
                                            move_duration_minutes: step,
                                            drag_from_left: true,
                                        });
                                        cx.notify();
                                    }
                                }),
                            )
                            .child(
                                canvas(
                                    move |bounds, _, _| {
                                        track_bounds_cell.set(bounds);
                                    },
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            )
                            // Background hour lines
                            .children(hours_mode.ruler_hours().iter().copied().map(|hr| {
                                let frac =
                                    ((hr * 60 - start_min) as f32 / total_min).clamp(0.0, 1.0);
                                div()
                                    .absolute()
                                    .top_0()
                                    .bottom_0()
                                    .left(relative(frac))
                                    .w(px(1.0))
                                    .bg(rgb(0x212128))
                            }))
                            // Live ghost preview while drag-creating a new mission range (supports holding Space to move, PR #160)
                            .when_some(create_preview, |track, (ps, pe, is_moving)| {
                                let vis_start = (ps - start_min).max(0) as f32;
                                let vis_end =
                                    (pe - start_min).clamp(vis_start as i32 + 15, total_min as i32) as f32;
                                let left_f = (vis_start / total_min).clamp(0.0, 0.96);
                                let width_f = ((vis_end - vis_start) / total_min).clamp(0.03, 1.0 - left_f);
                                let range_lbl = format!(
                                    "{}–{} · {}",
                                    format_minutes_hhmm(ps),
                                    format_minutes_hhmm(pe),
                                    if is_moving {
                                        "Release Space to resize"
                                    } else {
                                        "Hold Space to move"
                                    }
                                );
                                track.child(
                                    div()
                                        .absolute()
                                        .top(px(4.0))
                                        .left(relative(left_f))
                                        .w(relative(width_f))
                                        .h(px(38.0))
                                        .rounded_sm()
                                        .bg(if is_moving {
                                            rgba(0x2563ebcc)
                                        } else {
                                            rgba(0x2563eb66)
                                        })
                                        .border_2()
                                        .border_color(if is_moving {
                                            rgb(0xfbbf24)
                                        } else {
                                            rgb(0x60a5fa)
                                        })
                                        .px_1p5()
                                        .flex()
                                        .flex_col()
                                        .justify_center()
                                        .gap(px(1.0))
                                        .overflow_hidden()
                                        .child(
                                            div()
                                                .w_full()
                                                .overflow_hidden()
                                                .whitespace_nowrap()
                                                .text_ellipsis()
                                                .text_size(px(11.0))
                                                .line_height(px(13.5))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(rgb(0xffffff))
                                                .child(if is_moving {
                                                    "Moving New Mission"
                                                } else {
                                                    "New Mission"
                                                }),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .overflow_hidden()
                                                .whitespace_nowrap()
                                                .text_ellipsis()
                                                .text_size(px(9.5))
                                                .line_height(px(11.5))
                                                .text_color(rgb(0xdbeafe))
                                                .child(range_lbl),
                                        ),
                                )
                            })
                            // Mission Clips (drag body to move magnetically, drag left/right handles to resize)
                            .children(placed.into_iter().filter_map(|clip| {
                                let m = self.mission_store.mission(&clip.mission_id)?;
                                let vis_start = (clip.start_minute - start_min).max(0) as f32;
                                let vis_end =
                                    (clip.end_minute - start_min).clamp(vis_start as i32 + 15, total_min as i32) as f32;
                                let left_f = (vis_start / total_min).clamp(0.0, 0.96);
                                let width_f = ((vis_end - vis_start) / total_min).clamp(0.04, 1.0 - left_f);
                                let top_px = 4.0 + clip.sub_lane as f32 * lane_h;
                                let is_sel = self.planning_selected_mission_id.as_deref()
                                    == Some(&m.id);
                                let col_hex = parse_mission_hex(&m.color_hex);
                                let id_move = m.id.clone();
                                let id_left = m.id.clone();
                                let id_right = m.id.clone();
                                let orig_start = m.start_minute;
                                let orig_end = m.end_minute;
                                let neighbors: Vec<i32> = day_clip_edges
                                    .iter()
                                    .filter(|(oid, _, _)| oid != &m.id)
                                    .flat_map(|(_, s, e)| [*s, *e])
                                    .collect();
                                let neighbors_l = neighbors.clone();
                                let neighbors_r = neighbors.clone();

                                let clip_tip = format!(
                                    "{} · {} (drag to move, edges to resize, Backspace to delete)",
                                    m.display_title(),
                                    m.sidebar_subtitle()
                                );
                                Some(
                                    div()
                                        .id(ElementId::Name(SharedString::from(format!(
                                            "plan-clip-{}",
                                            m.id
                                        ))))
                                        .on_mouse_down(MouseButton::Right, {
                                            let mission_id = m.id.clone();
                                            cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                                                cx.stop_propagation();
                                                app.select_mission(Some(mission_id.clone()), cx);
                                                app.open_mission_context_menu(mission_id.clone(), ev.position, window, cx);
                                            })
                                        })
                                        .absolute()
                                        .top(px(top_px))
                                        .left(relative(left_f))
                                        .w(relative(width_f))
                                        .h(px(38.0))
                                        .rounded_sm()
                                        .bg(rgb(col_hex))
                                        .border_2()
                                        .border_color(if is_sel {
                                            rgb(0xffffff)
                                        } else {
                                            rgb(0x141417)
                                        })
                                        .cursor_grab()
                                        .tooltip(make_tooltip(clip_tip))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .overflow_hidden()
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |app, ev: &MouseDownEvent, _, cx| {
                                                cx.stop_propagation();
                                                app.active_input = None;
                                                app.planning_confirm_delete_id = None;
                                                app.select_mission(Some(id_move.clone()), cx);
                                                let mx: f32 = ev.position.x.into();
                                                let tw: f32 =
                                                    app.planning_track_bounds.get().size.width.into();
                                                app.planning_clip_drag = Some(PlanningClipDrag {
                                                    mission_id: id_move.clone(),
                                                    kind: PlanningClipDragKind::Move,
                                                    start_x: mx,
                                                    orig_start_minute: orig_start,
                                                    orig_end_minute: orig_end,
                                                    track_width: tw.max(120.0),
                                                    neighbor_edges: neighbors.clone(),
                                                });
                                            }),
                                        )
                                        // Left resize handle
                                        .child(
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "plan-clip-l-{}",
                                                    m.id
                                                ))))
                                                .w(px(6.0))
                                                .h_full()
                                                .flex_shrink_0()
                                                .cursor_col_resize()
                                                .hover(|s| s.bg(rgba(0xffffff44)))
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(move |app, ev: &MouseDownEvent, _, cx| {
                                                        cx.stop_propagation();
                                                        app.select_mission(Some(id_left.clone()), cx);
                                                        let mx: f32 = ev.position.x.into();
                                                        let tw: f32 = app
                                                            .planning_track_bounds
                                                            .get()
                                                            .size
                                                            .width
                                                            .into();
                                                        app.planning_clip_drag =
                                                            Some(PlanningClipDrag {
                                                                mission_id: id_left.clone(),
                                                                kind: PlanningClipDragKind::ResizeStart,
                                                                start_x: mx,
                                                                orig_start_minute: orig_start,
                                                                orig_end_minute: orig_end,
                                                                track_width: tw.max(120.0),
                                                                neighbor_edges: neighbors_l.clone(),
                                                            });
                                                    }),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .px_1()
                                                .flex()
                                                .flex_col()
                                                .justify_center()
                                                .gap(px(1.0))
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .overflow_hidden()
                                                        .whitespace_nowrap()
                                                        .text_ellipsis()
                                                        .text_size(px(11.0))
                                                        .line_height(px(13.5))
                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                        .text_color(rgb(0xffffff))
                                                        .child(m.display_title()),
                                                )
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .overflow_hidden()
                                                        .whitespace_nowrap()
                                                        .text_ellipsis()
                                                        .text_size(px(9.5))
                                                        .line_height(px(11.5))
                                                        .text_color(rgb(0xe2e8f0))
                                                        .child(m.time_range_label()),
                                                ),
                                        )
                                        // Right resize handle
                                        .child(
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "plan-clip-r-{}",
                                                    m.id
                                                ))))
                                                .w(px(6.0))
                                                .h_full()
                                                .flex_shrink_0()
                                                .cursor_col_resize()
                                                .hover(|s| s.bg(rgba(0xffffff44)))
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(move |app, ev: &MouseDownEvent, _, cx| {
                                                        cx.stop_propagation();
                                                        app.select_mission(Some(id_right.clone()), cx);
                                                        let mx: f32 = ev.position.x.into();
                                                        let tw: f32 = app
                                                            .planning_track_bounds
                                                            .get()
                                                            .size
                                                            .width
                                                            .into();
                                                        app.planning_clip_drag =
                                                            Some(PlanningClipDrag {
                                                                mission_id: id_right.clone(),
                                                                kind: PlanningClipDragKind::ResizeEnd,
                                                                start_x: mx,
                                                                orig_start_minute: orig_start,
                                                                orig_end_minute: orig_end,
                                                                track_width: tw.max(120.0),
                                                                neighbor_edges: neighbors_r.clone(),
                                                            });
                                                    }),
                                                ),
                                        ),
                                )
                            }))
                            // NLE Rolling-Edit Seam Handles between touching or colliding clips
                            .children(day_seams.into_iter().enumerate().map(|(si, seam)| {
                                let dragging_this = self.planning_seam_drag.as_ref().and_then(|d| {
                                    (d.seam.left_clip_id == seam.left_clip_id
                                        && d.seam.right_clip_id == seam.right_clip_id)
                                        .then_some(d.current_boundary)
                                });
                                let active_min = dragging_this.unwrap_or_else(|| seam.indicator_minute());
                                let frac = ((active_min - start_min) as f32 / total_min).clamp(0.0, 1.0);
                                let seam_col = if seam.is_overlapping { 0xf97316 } else { 0x06b6d4 };
                                let seam_tip = if seam.is_overlapping {
                                    "Drag to resolve overlap — adjusts left out-point and right in-point together"
                                } else {
                                    "Rolling edit — drag to adjust left out-point and right in-point together"
                                };
                                let seam_for_drag = seam.clone();
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "plan-seam-{day_off}-{si}"
                                    ))))
                                    .absolute()
                                    .top_0()
                                    .bottom_0()
                                    .left(relative(frac))
                                    .ml(px(-11.0))
                                    .w(px(22.0))
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .justify_center()
                                    .cursor_col_resize()
                                    .tooltip(make_tooltip(seam_tip))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |app, ev: &MouseDownEvent, _, cx| {
                                            cx.stop_propagation();
                                            app.active_input = None;
                                            let mx: f32 = ev.position.x.into();
                                            let tw: f32 =
                                                app.planning_track_bounds.get().size.width.into();
                                            let init_boundary = seam_for_drag.indicator_minute();
                                            if seam_for_drag.is_overlapping {
                                                // Immediately snap colliding edges to the seam midpoint on grab
                                                if let Some(left) = app
                                                    .mission_store
                                                    .mission_mut(&seam_for_drag.left_clip_id)
                                                {
                                                    left.end_minute = init_boundary;
                                                }
                                                if let Some(right) = app
                                                    .mission_store
                                                    .mission_mut(&seam_for_drag.right_clip_id)
                                                {
                                                    right.start_minute = init_boundary;
                                                }
                                            }
                                            app.planning_seam_drag = Some(PlanningSeamDrag {
                                                seam: seam_for_drag.clone(),
                                                start_x: mx,
                                                track_width: tw.max(120.0),
                                                current_boundary: init_boundary,
                                            });
                                            cx.notify();
                                        }),
                                    )
                                    // Vertical seam indicator line
                                    .child(
                                        div()
                                            .absolute()
                                            .top_0()
                                            .bottom_0()
                                            .w(px(if dragging_this.is_some() { 3.0 } else { 2.0 }))
                                            .bg(rgb(seam_col)),
                                    )
                                    // Center sliding grip pill
                                    .child(
                                        div()
                                            .px_1()
                                            .py(px(1.5))
                                            .rounded_full()
                                            .bg(rgb(seam_col))
                                            .border_1()
                                            .border_color(rgb(0x141417))
                                            .text_size(px(8.5))
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(rgb(0xffffff))
                                            .child("⇄"),
                                    )
                                    // Live HH:MM readout badge while dragging
                                    .when_some(dragging_this, |el, live_min| {
                                        el.child(
                                            div()
                                                .absolute()
                                                .top(px(2.0))
                                                .px_1()
                                                .py(px(1.0))
                                                .rounded_sm()
                                                .bg(rgba(0x09090be8))
                                                .border_1()
                                                .border_color(rgb(seam_col))
                                                .text_size(px(9.0))
                                                .font_weight(gpui::FontWeight::BOLD)
                                                .text_color(rgb(0xffffff))
                                                .whitespace_nowrap()
                                                .child(format_minutes_hhmm(live_min)),
                                        )
                                    })
                            }))
                    })
            }));

        // Bottom Pane: Inline Two-Column Mission Editor
        let editor_pane = if let Some(mission) = selected_mission {
            let m_id = mission.id.clone();
            let m_id_ingest = mission.id.clone();
            let m_id_link = mission.id.clone();
            let m_id_stamp = mission.id.clone();
            let m_id_dup = mission.id.clone();
            let m_id_copy_next = mission.id.clone();
            let m_id_del = mission.id.clone();
            let m_id_earlier = mission.id.clone();
            let m_id_later = mission.id.clone();
            let m_id_shorter = mission.id.clone();
            let m_id_longer = mission.id.clone();
            let m_id_prev_day = mission.id.clone();
            let m_id_next_day = mission.id.clone();
            let linked_folder = mission.linked_folder_paths.last().map(PathBuf::from);
            let active_dir_open = self.current_dir.is_some();

            div()
                .flex_1()
                .min_h(px(240.0))
                .w_full()
                .bg(rgb(BG_SIDEBAR))
                .border_t_1()
                .border_color(rgb(0x2d2d33))
                .flex()
                .flex_col()
                .overflow_hidden()
                // Editor Header Bar
                .child(
                    div()
                        .h(px(42.0))
                        .w_full()
                        .flex_shrink_0()
                        .px_3()
                        .bg(rgb(0x1f1f24))
                        .border_b_1()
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
                                // Single Color Swatch Dropdown (matching SwiftUI MissionEditorPanelView)
                                .child({
                                    let col_pop =
                                        self.toolbar_popover == ToolbarPopover::PlanningColor;
                                    let col_bounds = self.planning_color_btn_bounds.clone();
                                    let cur_hex = parse_mission_hex(&mission.color_hex);
                                    div()
                                        .id("m-color-menu")
                                        .relative()
                                        .h(px(24.0))
                                        .px_1p5()
                                        .rounded_sm()
                                        .bg(if col_pop {
                                            rgb(0x253858)
                                        } else {
                                            rgb(BG_CARD)
                                        })
                                        .border_1()
                                        .border_color(if col_pop {
                                            rgb(ACCENT_BLUE)
                                        } else {
                                            rgb(BORDER_SUBTLE)
                                        })
                                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                        .flex()
                                        .items_center()
                                        .gap(px(4.0))
                                        .cursor_pointer()
                                        .tooltip(make_tooltip("Change mission color"))
                                        .on_click(cx.listener(|app, _, _, cx| {
                                            app.toolbar_popover = if app.toolbar_popover
                                                == ToolbarPopover::PlanningColor
                                            {
                                                ToolbarPopover::None
                                            } else {
                                                ToolbarPopover::PlanningColor
                                            };
                                            cx.notify();
                                        }))
                                        .child(
                                            canvas(
                                                move |bounds, _, _| {
                                                    col_bounds.set(bounds);
                                                },
                                                |_, _, _, _| {},
                                            )
                                            .absolute()
                                            .inset_0(),
                                        )
                                        .child(
                                            div()
                                                .size(px(12.0))
                                                .rounded(px(3.0))
                                                .bg(rgb(cur_hex)),
                                        )
                                        .child(icons::icon(icons::CHEVRON_DOWN, 9.0, TEXT_MUTED))
                                })
                                // Mission Title input
                                .child(
                                    div().w(px(210.0)).child(self.render_text_box(
                                        InputFieldId::MissionTitle,
                                        &self.mission_title_buf,
                                        "Mission title",
                                        false,
                                        cx,
                                    )),
                                )
                                // Compact icon Day & Time controls
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(3.0))
                                        .text_xs()
                                        .text_color(rgb(TEXT_SECONDARY))
                                        .child(
                                            div()
                                                .id("m-shift-prev-day")
                                                .size(px(24.0))
                                                .rounded_sm()
                                                .bg(rgb(BG_CARD))
                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .tooltip(make_tooltip("Move to previous day"))
                                                .on_click(cx.listener(move |app, _, _, cx| {
                                                    if let Some(m) =
                                                        app.mission_store.mission_mut(&m_id_prev_day)
                                                    {
                                                        m.shift_days(-1);
                                                        app.mission_store.sort_missions();
                                                        save_mission_store(&app.mission_store);
                                                        cx.notify();
                                                    }
                                                }))
                                                .child(icons::icon(icons::CHEVRON_LEFT, 11.0, TEXT_PRIMARY)),
                                        )
                                        .child(
                                            div()
                                                .px_1p5()
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .whitespace_nowrap()
                                                .child(format!(
                                                    "{} · {}",
                                                    mission.date,
                                                    mission.time_range_label()
                                                )),
                                        )
                                        .child(
                                            div()
                                                .id("m-shift-next-day")
                                                .size(px(24.0))
                                                .rounded_sm()
                                                .bg(rgb(BG_CARD))
                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .tooltip(make_tooltip("Move to next day"))
                                                .on_click(cx.listener(move |app, _, _, cx| {
                                                    if let Some(m) =
                                                        app.mission_store.mission_mut(&m_id_next_day)
                                                    {
                                                        m.shift_days(1);
                                                        app.mission_store.sort_missions();
                                                        save_mission_store(&app.mission_store);
                                                        cx.notify();
                                                    }
                                                }))
                                                .child(icons::icon(icons::CHEVRON_RIGHT, 11.0, TEXT_PRIMARY)),
                                        )
                                        .child(
                                            div()
                                                .id("m-start-earlier")
                                                .ml_1()
                                                .size(px(24.0))
                                                .rounded_sm()
                                                .bg(rgb(BG_CARD))
                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .tooltip(make_tooltip("Shift earlier by snap step"))
                                                .on_click(cx.listener(move |app, _, _, cx| {
                                                    let step = app.planning_snap_interval.minutes();
                                                    if let Some(m) =
                                                        app.mission_store.mission_mut(&m_id_earlier)
                                                    {
                                                        let dur = m.end_minute - m.start_minute;
                                                        m.start_minute = (m.start_minute - step).max(0);
                                                        m.end_minute = (m.start_minute + dur).min(24 * 60);
                                                        save_mission_store(&app.mission_store);
                                                        cx.notify();
                                                    }
                                                }))
                                                .child(icons::icon(icons::ARROW_LEFT, 11.5, TEXT_SECONDARY)),
                                        )
                                        .child(
                                            div()
                                                .id("m-start-later")
                                                .size(px(24.0))
                                                .rounded_sm()
                                                .bg(rgb(BG_CARD))
                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .tooltip(make_tooltip("Shift later by snap step"))
                                                .on_click(cx.listener(move |app, _, _, cx| {
                                                    let step = app.planning_snap_interval.minutes();
                                                    if let Some(m) =
                                                        app.mission_store.mission_mut(&m_id_later)
                                                    {
                                                        let dur = m.end_minute - m.start_minute;
                                                        m.start_minute =
                                                            (m.start_minute + step).min(24 * 60 - dur);
                                                        m.end_minute = (m.start_minute + dur).min(24 * 60);
                                                        save_mission_store(&app.mission_store);
                                                        cx.notify();
                                                    }
                                                }))
                                                .child(icons::icon(icons::ARROW_RIGHT, 11.5, TEXT_SECONDARY)),
                                        )
                                        .child(
                                            div()
                                                .id("m-dur-shorter")
                                                .ml_1()
                                                .size(px(24.0))
                                                .rounded_sm()
                                                .bg(rgb(BG_CARD))
                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .tooltip(make_tooltip("Shorten duration"))
                                                .on_click(cx.listener(move |app, _, _, cx| {
                                                    let step = app.planning_snap_interval.minutes();
                                                    if let Some(m) =
                                                        app.mission_store.mission_mut(&m_id_shorter)
                                                    {
                                                        m.end_minute =
                                                            (m.end_minute - step).max(m.start_minute + 15);
                                                        save_mission_store(&app.mission_store);
                                                        cx.notify();
                                                    }
                                                }))
                                                .child(icons::icon(icons::MINUS_SMALL, 11.5, TEXT_SECONDARY)),
                                        )
                                        .child(
                                            div()
                                                .id("m-dur-longer")
                                                .size(px(24.0))
                                                .rounded_sm()
                                                .bg(rgb(BG_CARD))
                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .tooltip(make_tooltip("Extend duration"))
                                                .on_click(cx.listener(move |app, _, _, cx| {
                                                    let step = app.planning_snap_interval.minutes();
                                                    if let Some(m) =
                                                        app.mission_store.mission_mut(&m_id_longer)
                                                    {
                                                        m.end_minute = (m.end_minute + step).min(24 * 60);
                                                        save_mission_store(&app.mission_store);
                                                        cx.notify();
                                                    }
                                                }))
                                                .child(icons::icon(icons::PLUS_SMALL, 11.5, TEXT_SECONDARY)),
                                        ),
                                ),
                        )
                        // Right icon actions: Ingest / Open Linked Folder / Link / Stamp / Duplicate / Delete
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    div()
                                        .id("m-ingest-shoot")
                                        .h(px(26.0))
                                        .px_2()
                                        .rounded_sm()
                                        .bg(rgb(0x1f3254))
                                        .border_1()
                                        .border_color(rgb(ACCENT_BLUE))
                                        .hover(|s| s.bg(rgb(0x28416e)))
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(rgb(0xdbeafe))
                                        .cursor_pointer()
                                        .tooltip(make_tooltip(
                                            "Ingest This Shoot… (pre-select this mission in Ingest)",
                                        ))
                                        .on_click(cx.listener(move |app, _, _, cx| {
                                            app.ingest_planned_mission(&m_id_ingest, cx);
                                        }))
                                        .child(icons::icon(icons::INGEST, 12.0, 0x93c5fd))
                                        .child("Ingest…"),
                                )
                                .when_some(linked_folder, |r, folder| {
                                    let tip = format!("Open linked folder: {}", folder.display());
                                    r.child(
                                        div()
                                            .id("m-open-linked")
                                            .size(px(26.0))
                                            .rounded_sm()
                                            .bg(rgb(0x163222))
                                            .border_1()
                                            .border_color(rgb(ACCENT_GREEN))
                                            .hover(|s| s.bg(rgb(0x1e452f)))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .tooltip(make_tooltip(tip))
                                            .on_click(cx.listener(move |app, _, window, cx| {
                                                app.open_folder_in_new_tab_or_focus(
                                                    folder.clone(),
                                                    window,
                                                    cx,
                                                );
                                            }))
                                            .child(icons::icon(icons::FOLDER, 13.0, 0x86efac)),
                                    )
                                })
                                .when(active_dir_open, |r| {
                                    r.child(
                                        div()
                                            .id("m-link-folder")
                                            .size(px(26.0))
                                            .rounded_sm()
                                            .bg(rgb(BG_CARD))
                                            .border_1()
                                            .border_color(rgb(BORDER_SUBTLE))
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .tooltip(make_tooltip("Link active folder to this mission"))
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                app.apply_mission_to_current_folder(&m_id_link, cx);
                                            }))
                                            .child(icons::icon(icons::LINK, 13.0, TEXT_PRIMARY)),
                                    )
                                    .child(
                                        div()
                                            .id("m-stamp-meta")
                                            .size(px(26.0))
                                            .rounded_sm()
                                            .bg(rgb(0x253858))
                                            .border_1()
                                            .border_color(rgb(ACCENT_BLUE))
                                            .hover(|s| s.bg(rgb(0x2c4670)))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .tooltip(make_tooltip(
                                                "Apply pre-programmed IPTC & GPS metadata to selected/visible photos",
                                            ))
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                app.stamp_mission_metadata_to_selection(
                                                    &m_id_stamp,
                                                    cx,
                                                );
                                            }))
                                            .child(icons::icon(icons::CHECK, 13.0, 0xdbeafe)),
                                    )
                                })
                                .child(
                                    div()
                                        .id("m-duplicate")
                                        .size(px(26.0))
                                        .rounded_sm()
                                        .bg(rgb(BG_CARD))
                                        .border_1()
                                        .border_color(rgb(BORDER_SUBTLE))
                                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .tooltip(make_tooltip("Duplicate mission"))
                                        .on_click(cx.listener(move |app, _, _, cx| {
                                            if let Some(orig) =
                                                app.mission_store.mission(&m_id_dup).cloned()
                                            {
                                                let copy = orig.duplicated();
                                                let cid = copy.id.clone();
                                                app.mission_store.upsert(copy);
                                                save_mission_store(&app.mission_store);
                                                app.select_mission(Some(cid), cx);
                                            }
                                        }))
                                        .child(icons::icon(icons::MERGE_TABS, 13.0, TEXT_SECONDARY)),
                                )
                                .child(
                                    div()
                                        .id("m-copy-next-day")
                                        .h(px(26.0))
                                        .px_1p5()
                                        .rounded_sm()
                                        .bg(rgb(BG_CARD))
                                        .border_1()
                                        .border_color(rgb(BORDER_SUBTLE))
                                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                        .flex()
                                        .items_center()
                                        .text_size(px(10.0))
                                        .text_color(rgb(TEXT_SECONDARY))
                                        .cursor_pointer()
                                        .tooltip(make_tooltip("Copy mission to next day (preserving time & metadata)"))
                                        .on_click(cx.listener(move |app, _, _, cx| {
                                            app.copy_mission_by_days(&m_id_copy_next, 1, cx);
                                        }))
                                        .child("+1d"),
                                )
                                // Apply Template ▾ button
                                .child({
                                    let tpl_pop =
                                        self.toolbar_popover == ToolbarPopover::PlanningTemplate;
                                    let tpl_bounds = self.planning_template_btn_bounds.clone();
                                    div()
                                        .id("m-apply-tpl-menu")
                                        .relative()
                                        .h(px(26.0))
                                        .px_2()
                                        .rounded_sm()
                                        .bg(if tpl_pop {
                                            rgb(0x253858)
                                        } else {
                                            rgb(BG_CARD)
                                        })
                                        .border_1()
                                        .border_color(if tpl_pop {
                                            rgb(ACCENT_BLUE)
                                        } else {
                                            rgb(BORDER_SUBTLE)
                                        })
                                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                        .flex()
                                        .items_center()
                                        .gap(px(4.0))
                                        .text_xs()
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .cursor_pointer()
                                        .tooltip(make_tooltip(
                                            "Pre-fill this mission from a saved Metadata Template",
                                        ))
                                        .on_click(cx.listener(|app, _, _, cx| {
                                            app.toolbar_popover = if app.toolbar_popover
                                                == ToolbarPopover::PlanningTemplate
                                            {
                                                ToolbarPopover::None
                                            } else {
                                                ToolbarPopover::PlanningTemplate
                                            };
                                            cx.notify();
                                        }))
                                        .child(
                                            canvas(
                                                move |bounds, _, _| {
                                                    tpl_bounds.set(bounds);
                                                },
                                                |_, _, _, _| {},
                                            )
                                            .absolute()
                                            .inset_0(),
                                        )
                                        .child(icons::icon(icons::TEMPLATES, 11.5, TEXT_SECONDARY))
                                        .child("Template")
                                        .child(icons::icon(icons::CHEVRON_DOWN, 9.0, TEXT_MUTED))
                                })
                                .child(
                                    div()
                                        .id("m-delete")
                                        .size(px(26.0))
                                        .rounded_sm()
                                        .bg(rgb(0x3a1c20))
                                        .border_1()
                                        .border_color(rgb(0x7f1d1d))
                                        .hover(|s| s.bg(rgb(0x522128)))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .tooltip(make_tooltip("Delete mission (⌘Z to undo)"))
                                        .on_click(cx.listener(move |app, _, _, cx| {
                                            app.delete_mission_with_undo(&m_id_del, cx);
                                        }))
                                        .child(icons::icon(icons::TRASH, 13.0, 0xfca5a5)),
                                ),
                        ),
                )
                // Three-column mission editor body (IPTC + Interactive Location Map + People & Notes)
                .child({
                    let m_gps = mission.metadata.gps_latitude.zip(mission.metadata.gps_longitude);
                    let m_geo_key = m_gps.map(|(lat, lon)| geocode_cache_key(lat, lon));
                    let m_geo = m_geo_key
                        .as_ref()
                        .and_then(|k| self.geocode_cache.get(k))
                        .cloned();
                    let m_geo_loading = m_geo_key
                        .as_ref()
                        .is_some_and(|k| self.geocode_inflight.contains(k));
                    let m_id_rev = m_id.clone();
                    let m_id_clr = m_id.clone();
                    div()
                        .id("plan-editor-body")
                        .flex_1()
                        .overflow_y_scroll()
                        .p_3()
                        .flex()
                        .gap_3()
                        // Column 1: Pre-programmed IPTC & Location Metadata
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .p_2p5()
                                .rounded_md()
                                .bg(rgb(0x1f1f24))
                                .border_1()
                                .border_color(rgb(0x2e2e36))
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
                                                .id("plan-iptc-hdr")
                                                .flex()
                                                .items_center()
                                                .gap_1()
                                                .text_xs()
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .tooltip(make_tooltip(
                                                    "Pre-programmed IPTC & GPS metadata stamped onto photos",
                                                ))
                                                .child(icons::icon(icons::TEMPLATES, 11.5, TEXT_MUTED))
                                                .child("IPTC"),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(3.0))
                                                .when_some(m_gps, |r, (lat, lon)| {
                                                    let mid_r = m_id_rev.clone();
                                                    let mid_c = m_id_clr.clone();
                                                    r.child(
                                                        div()
                                                            .id("m-btn-revgeo")
                                                            .size(px(20.0))
                                                            .rounded_sm()
                                                            .bg(rgb(BG_CARD))
                                                            .border_1()
                                                            .border_color(if m_geo_loading {
                                                                rgb(ACCENT_ORANGE)
                                                            } else {
                                                                rgb(BORDER_SUBTLE)
                                                            })
                                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .cursor_pointer()
                                                            .tooltip(make_tooltip(
                                                                "Reverse geocode GPS → IPTC Location fields",
                                                            ))
                                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                                app.request_reverse_geocode(
                                                                    lat,
                                                                    lon,
                                                                    Some(mid_r.clone()),
                                                                    None,
                                                                    true,
                                                                    cx,
                                                                );
                                                            }))
                                                            .child(icons::icon(
                                                                icons::GLOBE_LOCATE,
                                                                11.0,
                                                                if m_geo_loading { ACCENT_ORANGE } else { 0x93c5fd },
                                                            )),
                                                    )
                                                    .child(
                                                        div()
                                                            .id("m-btn-clr-gps")
                                                            .size(px(20.0))
                                                            .rounded_sm()
                                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .cursor_pointer()
                                                            .tooltip(make_tooltip("Clear mission GPS"))
                                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                                if let Some(m) = app.mission_store.mission_mut(&mid_c) {
                                                                    m.metadata.gps_latitude = None;
                                                                    m.metadata.gps_longitude = None;
                                                                    save_mission_store(&app.mission_store);
                                                                    app.mission_gps_buf.clear();
                                                                    cx.notify();
                                                                }
                                                            }))
                                                            .child(icons::icon(icons::CLOSE_X, 10.0, TEXT_MUTED)),
                                                    )
                                                })
                                                .child(
                                                    div()
                                                        .id("m-btn-toggle-map")
                                                        .size(px(20.0))
                                                        .rounded_sm()
                                                        .bg(if self.planning_map_open {
                                                            rgb(0x1f3254)
                                                        } else {
                                                            rgb(BG_CARD)
                                                        })
                                                        .border_1()
                                                        .border_color(if self.planning_map_open {
                                                            rgb(ACCENT_BLUE)
                                                        } else {
                                                            rgb(BORDER_SUBTLE)
                                                        })
                                                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .cursor_pointer()
                                                        .tooltip(make_tooltip("Toggle interactive location map"))
                                                        .on_click(cx.listener(|app, _, _, cx| {
                                                            app.planning_map_open = !app.planning_map_open;
                                                            cx.notify();
                                                        }))
                                                        .child(icons::icon(
                                                            icons::MAP_PIN,
                                                            11.0,
                                                            if self.planning_map_open || m_gps.is_some() {
                                                                0x93c5fd
                                                            } else {
                                                                TEXT_SECONDARY
                                                            },
                                                        )),
                                                ),
                                        ),
                                )
                                .child(self.render_text_box(
                                    InputFieldId::MissionHeadline,
                                    &self.mission_headline_buf,
                                    "Headline",
                                    false,
                                    cx,
                                ))
                                .child(self.render_text_box(
                                    InputFieldId::MissionDescription,
                                    &self.mission_desc_buf,
                                    "Caption…",
                                    true,
                                    cx,
                                ))
                                .child(
                                    div()
                                        .flex()
                                        .gap_1p5()
                                        .child(div().flex_1().child(self.render_text_box(
                                            InputFieldId::MissionVenue,
                                            &self.mission_venue_buf,
                                            "Sublocation",
                                            false,
                                            cx,
                                        )))
                                        .child(div().flex_1().child(self.render_text_box(
                                            InputFieldId::MissionCity,
                                            &self.mission_city_buf,
                                            "City",
                                            false,
                                            cx,
                                        )))
                                        .child(div().flex_1().child(self.render_text_box(
                                            InputFieldId::MissionState,
                                            &self.mission_state_buf,
                                            "State",
                                            false,
                                            cx,
                                        ))),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .gap_1p5()
                                        .child(div().flex_1().child(self.render_text_box(
                                            InputFieldId::MissionCountry,
                                            &self.mission_country_buf,
                                            "Country",
                                            false,
                                            cx,
                                        )))
                                        .child(div().w(px(58.0)).flex_shrink_0().child(self.render_text_box(
                                            InputFieldId::MissionCountryCode,
                                            &self.mission_country_code_buf,
                                            "ISO",
                                            false,
                                            cx,
                                        )))
                                        .child(div().flex_1().child(self.render_text_box(
                                            InputFieldId::MissionGpsCoords,
                                            &self.mission_gps_buf,
                                            "Lat, Lon",
                                            false,
                                            cx,
                                        ))),
                                )
                                // Mission Keyword chips
                                .when(!mission.metadata.keywords.is_empty(), |col| {
                                    col.child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .flex()
                                            .flex_wrap()
                                            .gap_1()
                                            .children(mission.metadata.keywords.iter().enumerate().map(
                                                |(ki, kw)| {
                                                    let kw_rm = kw.clone();
                                                    let mid = m_id.clone();
                                                    div()
                                                        .max_w_full()
                                                        .min_w_0()
                                                        .px_2()
                                                        .py(px(1.5))
                                                        .rounded_full()
                                                        .bg(rgb(BG_CARD))
                                                        .border_1()
                                                        .border_color(rgb(BORDER_SUBTLE))
                                                        .flex()
                                                        .items_center()
                                                        .gap_1()
                                                        .text_xs()
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .child(
                                                            div()
                                                                .min_w_0()
                                                                .overflow_hidden()
                                                                .whitespace_nowrap()
                                                                .text_ellipsis()
                                                                .child(kw.clone()),
                                                        )
                                                        .child(
                                                            div()
                                                                .id(ElementId::Name(
                                                                    SharedString::from(format!(
                                                                        "m-rm-kw-{ki}"
                                                                    )),
                                                                ))
                                                                .flex_shrink_0()
                                                                .cursor_pointer()
                                                                .tooltip(make_tooltip("Remove keyword"))
                                                                .on_click(cx.listener(
                                                                    move |app, _, _, cx| {
                                                                        if let Some(m) = app
                                                                            .mission_store
                                                                            .mission_mut(&mid)
                                                                        {
                                                                            m.metadata
                                                                                .keywords
                                                                                .retain(|k| k != &kw_rm);
                                                                            save_mission_store(
                                                                                &app.mission_store,
                                                                            );
                                                                            cx.notify();
                                                                        }
                                                                    },
                                                                ))
                                                                .child(icons::icon(icons::CLOSE_X, 9.0, TEXT_MUTED)),
                                                        )
                                                },
                                            )),
                                    )
                                })
                                .child(self.render_text_box(
                                    InputFieldId::MissionAddKeyword,
                                    &self.mission_add_kw_buf,
                                    "Add keyword (comma or Return)…",
                                    false,
                                    cx,
                                ))
                                // Live structured keyword suggestions matching Organize's MetadataPanel
                                .when(!self.mission_add_kw_buf.value.trim().is_empty(), |col| {
                                    let hits: Vec<FlattenedKeywordEntry> =
                                        search_structured_keywords(
                                            &self.structured_keyword_lists,
                                            self.mission_add_kw_buf.value.trim(),
                                            6,
                                        )
                                        .into_iter()
                                        .filter(|e| {
                                            !mission
                                                .metadata
                                                .keywords
                                                .iter()
                                                .any(|ek| ek.eq_ignore_ascii_case(&e.name))
                                        })
                                        .collect();
                                    let mid_kw = m_id.clone();
                                    col.when(!hits.is_empty(), |c| {
                                        c.child(
                                            div()
                                                .flex()
                                                .flex_wrap()
                                                .gap_1()
                                                .children(hits.into_iter().enumerate().map(
                                                    |(i, entry)| {
                                                        let lbl = entry.display_path();
                                                        let mid_k = mid_kw.clone();
                                                        let entry_apply = entry.clone();
                                                        div()
                                                            .id(ElementId::Name(SharedString::from(
                                                                format!("m-kw-sug-{i}"),
                                                            )))
                                                            .px_1p5()
                                                            .py(px(1.0))
                                                            .rounded_full()
                                                            .bg(rgb(0x1b2940))
                                                            .border_1()
                                                            .border_color(rgb(0x36507a))
                                                            .hover(|s| s.bg(rgb(0x253959)))
                                                            .text_size(px(10.0))
                                                            .text_color(rgb(0xbfdbfe))
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(
                                                                move |app, _, _, cx| {
                                                                    let inc_p =
                                                                        app.include_parent_keyword;
                                                                    let inc_s =
                                                                        app.include_keyword_synonyms;
                                                                    if let Some(m) = app
                                                                        .mission_store
                                                                        .mission_mut(&mid_k)
                                                                    {
                                                                        for tag in entry_apply
                                                                            .resolved_tags(
                                                                                inc_p, inc_s,
                                                                            )
                                                                        {
                                                                            if !m
                                                                                .metadata
                                                                                .keywords
                                                                                .iter()
                                                                                .any(|k| {
                                                                                    k.eq_ignore_ascii_case(&tag)
                                                                                })
                                                                            {
                                                                                m.metadata
                                                                                    .keywords
                                                                                    .push(tag);
                                                                            }
                                                                        }
                                                                        app.mission_store
                                                                            .touch_and_sync_mission(
                                                                                &mid_k,
                                                                            );
                                                                        save_mission_store(
                                                                            &app.mission_store,
                                                                        );
                                                                    }
                                                                    app.mission_add_kw_buf.clear();
                                                                    cx.notify();
                                                                },
                                                            ))
                                                            .child(format!("+ {lbl}"))
                                                    },
                                                )),
                                        )
                                    })
                                })
                                // Toggle row: Attach GPS + More IPTC Fields (Event, Job ID, Creator, Credit, Copyright, Instructions)
                                .child({
                                    let mid_gps = m_id.clone();
                                    let include_gps = mission.include_gps;
                                    div()
                                        .pt_1()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            div()
                                                .id("m-toggle-more-iptc")
                                                .text_size(px(10.5))
                                                .text_color(rgb(0x93c5fd))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|app, _, _, cx| {
                                                    app.planning_show_more_iptc =
                                                        !app.planning_show_more_iptc;
                                                    cx.notify();
                                                }))
                                                .child(if self.planning_show_more_iptc {
                                                    "▾ Hide More IPTC Fields"
                                                } else {
                                                    "▸ More IPTC Fields (Event, Creator, Copyright…)"
                                                }),
                                        )
                                        .child(
                                            div()
                                                .id("m-toggle-include-gps")
                                                .px_1p5()
                                                .py(px(1.5))
                                                .rounded_sm()
                                                .bg(if include_gps {
                                                    rgb(0x1b3326)
                                                } else {
                                                    rgb(BG_CARD)
                                                })
                                                .border_1()
                                                .border_color(if include_gps {
                                                    rgb(ACCENT_GREEN)
                                                } else {
                                                    rgb(BORDER_SUBTLE)
                                                })
                                                .text_size(px(10.0))
                                                .text_color(if include_gps {
                                                    rgb(0x86efac)
                                                } else {
                                                    rgb(TEXT_MUTED)
                                                })
                                                .cursor_pointer()
                                                .tooltip(make_tooltip(
                                                    "Include GPS coordinates when stamping mission metadata onto photos",
                                                ))
                                                .on_click(cx.listener(move |app, _, _, cx| {
                                                    if let Some(m) =
                                                        app.mission_store.mission_mut(&mid_gps)
                                                    {
                                                        m.include_gps = !m.include_gps;
                                                        save_mission_store(&app.mission_store);
                                                        cx.notify();
                                                    }
                                                }))
                                                .child(if include_gps {
                                                    "✓ Stamp GPS"
                                                } else {
                                                    "Skip GPS"
                                                }),
                                        )
                                })
                                .when(self.planning_show_more_iptc, |col| {
                                    col.child(
                                        div()
                                            .flex()
                                            .gap_1p5()
                                            .child(div().flex_1().child(self.render_text_box(
                                                InputFieldId::MissionEvent,
                                                &self.mission_event_buf,
                                                "Event",
                                                false,
                                                cx,
                                            )))
                                            .child(div().flex_1().child(self.render_text_box(
                                                InputFieldId::MissionJobId,
                                                &self.mission_job_id_buf,
                                                "Job ID",
                                                false,
                                                cx,
                                            ))),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .gap_1p5()
                                            .child(div().flex_1().child(self.render_text_box(
                                                InputFieldId::MissionCreator,
                                                &self.mission_creator_buf,
                                                "Creator",
                                                false,
                                                cx,
                                            )))
                                            .child(div().flex_1().child(self.render_text_box(
                                                InputFieldId::MissionCredit,
                                                &self.mission_credit_buf,
                                                "Credit",
                                                false,
                                                cx,
                                            ))),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .gap_1p5()
                                            .child(div().flex_1().child(self.render_text_box(
                                                InputFieldId::MissionCopyright,
                                                &self.mission_copyright_buf,
                                                "Copyright",
                                                false,
                                                cx,
                                            )))
                                            .child(div().flex_1().child(self.render_text_box(
                                                InputFieldId::MissionInstructions,
                                                &self.mission_instructions_buf,
                                                "Instructions",
                                                false,
                                                cx,
                                            ))),
                                    )
                                }),
                        )
                        // Column 2: Interactive Location Preprogramming Map + Reverse Geocoding
                        .when(self.planning_map_open, |row| {
                            row.child(
                                div()
                                    .w(px(280.0))
                                    .flex_shrink_0()
                                    .p_2()
                                    .rounded_md()
                                    .bg(rgb(0x1f1f24))
                                    .border_1()
                                    .border_color(rgb(0x2e2e36))
                                    .flex()
                                    .flex_col()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .child(div().flex_1().child(self.render_text_box(
                                                InputFieldId::MissionMapSearch,
                                                &self.mission_map_search_buf,
                                                "Search venue or city…",
                                                false,
                                                cx,
                                            )))
                                            .child(
                                                div()
                                                    .id("m-map-search-go")
                                                    .size(px(24.0))
                                                    .rounded_sm()
                                                    .bg(rgb(BG_CARD))
                                                    .border_1()
                                                    .border_color(rgb(BORDER_SUBTLE))
                                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .cursor_pointer()
                                                    .tooltip(make_tooltip(
                                                        "Search venue/city to drop pin & auto-fill IPTC location (Enter)",
                                                    ))
                                                    .on_click(cx.listener(|app, _, window, cx| {
                                                        let q = app.mission_map_search_buf.value.trim().to_string();
                                                        if !q.is_empty() {
                                                            app.request_forward_geocode(
                                                                MapPanelId::Planning,
                                                                q,
                                                                window,
                                                                cx,
                                                            );
                                                        }
                                                    }))
                                                    .child(icons::icon(icons::SEARCH, 12.0, TEXT_PRIMARY)),
                                            ),
                                    )
                                    .child(self.render_interactive_map(
                                        MapPanelId::Planning,
                                        None,
                                        m_gps,
                                        &[],
                                        None,
                                        cx,
                                    ))
                                    .when_some(m_geo, |col, geo| {
                                        col.child(
                                            div()
                                                .id("plan-geo-status")
                                                .px_1p5()
                                                .py(px(2.0))
                                                .rounded_sm()
                                                .bg(rgb(0x182334))
                                                .text_size(px(10.0))
                                                .text_color(rgb(0x93c5fd))
                                                .overflow_hidden()
                                                .whitespace_nowrap()
                                                .text_ellipsis()
                                                .tooltip(make_tooltip(geo.display_name.clone()))
                                                .child(geo.short_label()),
                                        )
                                    }),
                            )
                        })
                        // Column 3: Linked Project Folders + Categorized Prioritized People + Contact & Notes
                        .child({
                            let mid_folders = m_id.clone();
                            let mid_link_cur = m_id.clone();
                            let mid_clear_people = m_id.clone();
                            let mid_import_commit = m_id.clone();
                            let mid_person_sug = m_id.clone();
                            let people_total = mission.prioritized_people.len();
                            let buckets = group_mission_people_by_category(&mission.prioritized_people);
                            let show_cat_headers = buckets.iter().any(|b| !b.is_uncategorized);
                            let query_p = self.mission_add_person_buf.value.trim().to_string();
                            let person_typeahead: Vec<(String, bool)> = if !query_p.is_empty() {
                                let q_low = query_p.to_lowercase();
                                let mut out: Vec<(String, bool)> = Vec::new();
                                for cat_lbl in self.structured_person_shown.all_searchable_category_labels() {
                                    if cat_lbl.to_lowercase().contains(&q_low) {
                                        out.push((cat_lbl, true));
                                        if out.len() >= 4 {
                                            break;
                                        }
                                    }
                                }
                                for name in self.structured_person_shown.all_searchable_names() {
                                    if name.to_lowercase().contains(&q_low)
                                        && !out.iter().any(|(x, _)| x.eq_ignore_ascii_case(&name))
                                    {
                                        out.push((name, false));
                                        if out.len() >= 8 {
                                            break;
                                        }
                                    }
                                }
                                for kp in self.known_people.search(&query_p, 6) {
                                    if !out.iter().any(|(x, _)| x.eq_ignore_ascii_case(&kp.name)) {
                                        out.push((kp.name.clone(), false));
                                        if out.len() >= 10 {
                                            break;
                                        }
                                    }
                                }
                                out
                            } else {
                                Vec::new()
                            };

                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap_2()
                                // Linked Project Folders Card (Auto-Synced with .photo_metadata/mission_context.json)
                                .child(
                                    div()
                                        .p_2p5()
                                        .rounded_md()
                                        .bg(rgb(0x1f1f24))
                                        .border_1()
                                        .border_color(rgb(0x2e2e36))
                                        .flex()
                                        .flex_col()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap_1p5()
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap_1p5()
                                                        .child(icons::icon(icons::FOLDER, 11.5, TEXT_MUTED))
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                                .text_color(rgb(TEXT_SECONDARY))
                                                                .child("LINKED PROJECT FOLDERS"),
                                                        )
                                                        .when(!mission.linked_folder_paths.is_empty(), |r| {
                                                            r.child(
                                                                div()
                                                                    .px_1p5()
                                                                    .py(px(0.5))
                                                                    .rounded_full()
                                                                    .bg(rgb(0x173524))
                                                                    .text_size(px(9.0))
                                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                                    .text_color(rgb(0x86efac))
                                                                    .child("Auto-Synced"),
                                                            )
                                                        }),
                                                )
                                                .child(
                                                    div()
                                                        .id("m-browse-link-folder")
                                                        .px_2()
                                                        .py(px(2.0))
                                                        .rounded_sm()
                                                        .bg(rgb(BG_CARD))
                                                        .border_1()
                                                        .border_color(rgb(BORDER_SUBTLE))
                                                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                        .text_size(px(10.0))
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(move |app, _, window, cx| {
                                                            app.browse_and_link_folder_to_mission(
                                                                mid_folders.clone(),
                                                                window,
                                                                cx,
                                                            );
                                                        }))
                                                        .child("+ Link Folder…"),
                                                ),
                                        )
                                        .child(if mission.linked_folder_paths.is_empty() {
                                            div()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .text_size(px(10.5))
                                                        .text_color(rgb(TEXT_MUTED))
                                                        .child("Select this mission during Ingest or link a folder here."),
                                                )
                                                .when(active_dir_open, |r| {
                                                    r.child(
                                                        div()
                                                            .id("m-link-open-cur")
                                                            .px_2()
                                                            .py(px(2.0))
                                                            .rounded_sm()
                                                            .bg(rgb(BG_CARD))
                                                            .border_1()
                                                            .border_color(rgb(BORDER_SUBTLE))
                                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                            .text_size(px(10.0))
                                                            .text_color(rgb(0x93c5fd))
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                                app.apply_mission_to_current_folder(
                                                                    &mid_link_cur,
                                                                    cx,
                                                                );
                                                            }))
                                                            .child("Link Open Folder"),
                                                    )
                                                })
                                                .into_any_element()
                                        } else {
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .children(mission.linked_folder_paths.iter().enumerate().map(
                                                    |(fi, raw_path)| {
                                                        let path_buf = PathBuf::from(raw_path);
                                                        let exists = path_buf.is_dir();
                                                        let folder_name = path_buf
                                                            .file_name()
                                                            .and_then(|s| s.to_str())
                                                            .unwrap_or(raw_path.as_str())
                                                            .to_string();
                                                        let p_open = path_buf.clone();
                                                        let p_reloc = raw_path.clone();
                                                        let p_unlink = raw_path.clone();
                                                        let mid_reloc = m_id.clone();
                                                        let mid_unlink = m_id.clone();
                                                        div()
                                                            .px_2()
                                                            .py(px(4.0))
                                                            .rounded_sm()
                                                            .bg(if exists {
                                                                rgb(0x16291e)
                                                            } else {
                                                                rgb(0x312314)
                                                            })
                                                            .border_1()
                                                            .border_color(if exists {
                                                                rgb(0x285a3a)
                                                            } else {
                                                                rgb(ACCENT_ORANGE)
                                                            })
                                                            .flex()
                                                            .items_center()
                                                            .justify_between()
                                                            .gap_1p5()
                                                            .child(
                                                                div()
                                                                    .min_w_0()
                                                                    .flex_1()
                                                                    .flex()
                                                                    .flex_col()
                                                                    .child(
                                                                        div()
                                                                            .text_xs()
                                                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                                                            .text_color(if exists {
                                                                                rgb(0x86efac)
                                                                            } else {
                                                                                rgb(0xfdba74)
                                                                            })
                                                                            .overflow_hidden()
                                                                            .whitespace_nowrap()
                                                                            .child(folder_name),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .text_size(px(9.5))
                                                                            .text_color(rgb(TEXT_MUTED))
                                                                            .overflow_hidden()
                                                                            .whitespace_nowrap()
                                                                            .child(if exists {
                                                                                raw_path.clone()
                                                                            } else {
                                                                                format!("Moved or missing: {raw_path}")
                                                                            }),
                                                                    ),
                                                            )
                                                            .child(
                                                                div()
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap_1()
                                                                    .child(if exists {
                                                                        div()
                                                                            .id(ElementId::Name(
                                                                                SharedString::from(format!(
                                                                                    "m-lf-open-{fi}"
                                                                                )),
                                                                            ))
                                                                            .px_2()
                                                                            .py(px(2.0))
                                                                            .rounded_sm()
                                                                            .bg(rgb(BG_CARD))
                                                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                                            .text_size(px(10.0))
                                                                            .text_color(rgb(TEXT_PRIMARY))
                                                                            .cursor_pointer()
                                                                            .on_click(cx.listener(
                                                                                move |app, _, window, cx| {
                                                                                    app.open_folder_in_new_tab_or_focus(
                                                                                        p_open.clone(),
                                                                                        window,
                                                                                        cx,
                                                                                    );
                                                                                },
                                                                            ))
                                                                            .child("Open")
                                                                            .into_any_element()
                                                                    } else {
                                                                        div()
                                                                            .id(ElementId::Name(
                                                                                SharedString::from(format!(
                                                                                    "m-lf-reloc-{fi}"
                                                                                )),
                                                                            ))
                                                                            .px_2()
                                                                            .py(px(2.0))
                                                                            .rounded_sm()
                                                                            .bg(rgb(BG_CARD))
                                                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                                            .text_size(px(10.0))
                                                                            .text_color(rgb(0xfdba74))
                                                                            .cursor_pointer()
                                                                            .on_click(cx.listener(
                                                                                move |app, _, window, cx| {
                                                                                    app.relocate_mission_linked_folder(
                                                                                        mid_reloc.clone(),
                                                                                        p_reloc.clone(),
                                                                                        window,
                                                                                        cx,
                                                                                    );
                                                                                },
                                                                            ))
                                                                            .child("Relocate…")
                                                                            .into_any_element()
                                                                    })
                                                                    .child(
                                                                        div()
                                                                            .id(ElementId::Name(
                                                                                SharedString::from(format!(
                                                                                    "m-lf-rm-{fi}"
                                                                                )),
                                                                            ))
                                                                            .px_1()
                                                                            .text_xs()
                                                                            .text_color(rgb(TEXT_MUTED))
                                                                            .hover(|s| s.text_color(rgb(0xfca5a5)))
                                                                            .cursor_pointer()
                                                                            .tooltip(make_tooltip("Unlink folder from mission"))
                                                                            .on_click(cx.listener(
                                                                                move |app, _, _, cx| {
                                                                                    app.mission_store.unlink_folder(
                                                                                        &mid_unlink,
                                                                                        &p_unlink,
                                                                                        true,
                                                                                    );
                                                                                    save_mission_store(&app.mission_store);
                                                                                    if let Some(cur) = app.current_dir.clone() {
                                                                                        app.refresh_active_folder_mission_context(&cur);
                                                                                    }
                                                                                    cx.notify();
                                                                                },
                                                                            ))
                                                                            .child("×"),
                                                                    ),
                                                            )
                                                    },
                                                ))
                                                .into_any_element()
                                        }),
                                )
                                // Categorized Prioritized People Card (with Show More past 20, Clear All, Undo, Import List…)
                                .child(
                                    div()
                                        .p_2p5()
                                        .rounded_md()
                                        .bg(rgb(0x1f1f24))
                                        .border_1()
                                        .border_color(rgb(0x2e2e36))
                                        .flex()
                                        .flex_col()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .id("plan-people-hdr")
                                                        .flex()
                                                        .items_center()
                                                        .gap_1()
                                                        .text_xs()
                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                        .text_color(rgb(TEXT_SECONDARY))
                                                        .tooltip(make_tooltip(
                                                            "Prioritized People — boosted in Person Shown & Face Groups",
                                                        ))
                                                        .child(icons::icon(icons::TEAM_USERS, 11.5, TEXT_MUTED))
                                                        .child(if people_total > 0 {
                                                            format!("PEOPLE ({people_total})")
                                                        } else {
                                                            "PEOPLE".to_string()
                                                        }),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap_1()
                                                        .when(self.planning_people_undo.is_some(), |r| {
                                                            r.child(
                                                                div()
                                                                    .id("m-people-undo")
                                                                    .px_1p5()
                                                                    .py(px(1.5))
                                                                    .rounded_sm()
                                                                    .bg(rgb(BG_CARD))
                                                                    .border_1()
                                                                    .border_color(rgb(ACCENT_BLUE))
                                                                    .text_size(px(10.0))
                                                                    .text_color(rgb(0x93c5fd))
                                                                    .cursor_pointer()
                                                                    .on_click(cx.listener(|app, _, _, cx| {
                                                                        app.undo_mission_people_change(cx);
                                                                    }))
                                                                    .child("Undo"),
                                                            )
                                                        })
                                                        .when(people_total > 0, |r| {
                                                            r.child(
                                                                div()
                                                                    .id("m-people-clear-all")
                                                                    .px_1p5()
                                                                    .py(px(1.5))
                                                                    .rounded_sm()
                                                                    .bg(rgb(0x361d22))
                                                                    .text_size(px(10.0))
                                                                    .text_color(rgb(0xfca5a5))
                                                                    .cursor_pointer()
                                                                    .on_click(cx.listener(move |app, _, _, cx| {
                                                                        app.mutate_mission_people_with_undo(
                                                                            &mid_clear_people,
                                                                            "Clear Prioritized People",
                                                                            |m| m.prioritized_people.clear(),
                                                                        );
                                                                        cx.notify();
                                                                    }))
                                                                    .child("Clear All"),
                                                            )
                                                        })
                                                        .child(
                                                            div()
                                                                .id("m-people-import-toggle")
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
                                                                .on_click(cx.listener(|app, _, _, cx| {
                                                                    app.planning_show_import_people =
                                                                        !app.planning_show_import_people;
                                                                    cx.notify();
                                                                }))
                                                                .child("Import List…"),
                                                        ),
                                                ),
                                        )
                                        // Inline Bulk People Import Panel (with optional category)
                                        .when(self.planning_show_import_people, |col| {
                                            col.child(
                                                div()
                                                    .p_2()
                                                    .rounded_sm()
                                                    .bg(rgb(0x18181d))
                                                    .border_1()
                                                    .border_color(rgb(0x32323d))
                                                    .flex()
                                                    .flex_col()
                                                    .gap_1p5()
                                                    .child(self.render_text_box(
                                                        InputFieldId::MissionImportPeople,
                                                        &self.planning_import_people_buf,
                                                        "One person per line (e.g. Henrik Bjørdal — Vålerenga)…",
                                                        true,
                                                        cx,
                                                    ))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap_1p5()
                                                            .child(div().flex_1().child(
                                                                self.render_text_box(
                                                                    InputFieldId::MissionImportPeopleCat,
                                                                    &self.planning_import_people_cat_buf,
                                                                    "Optional category (e.g. Press Panel)",
                                                                    false,
                                                                    cx,
                                                                ),
                                                            ))
                                                            .child(
                                                                div()
                                                                    .id("m-import-people-apply")
                                                                    .px_2()
                                                                    .py(px(4.0))
                                                                    .rounded_sm()
                                                                    .bg(rgb(ACCENT_BLUE))
                                                                    .text_xs()
                                                                    .text_color(rgb(0xffffff))
                                                                    .cursor_pointer()
                                                                    .on_click(cx.listener(
                                                                        move |app, _, _, cx| {
                                                                            let draft = app
                                                                                .planning_import_people_buf
                                                                                .value
                                                                                .clone();
                                                                            let cat = app
                                                                                .planning_import_people_cat_buf
                                                                                .value
                                                                                .trim()
                                                                                .to_string();
                                                                            let cat_opt = if cat.is_empty() {
                                                                                None
                                                                            } else {
                                                                                Some(cat.as_str())
                                                                            };
                                                                            app.mutate_mission_people_with_undo(
                                                                                &mid_import_commit,
                                                                                "Import Prioritized People",
                                                                                |m| {
                                                                                    m.prioritized_people =
                                                                                        parse_mission_people_list(
                                                                                            &draft,
                                                                                            &m.prioritized_people,
                                                                                            cat_opt,
                                                                                        );
                                                                                },
                                                                            );
                                                                            app.planning_import_people_buf.clear();
                                                                            app.planning_import_people_cat_buf.clear();
                                                                            app.planning_show_import_people = false;
                                                                            cx.notify();
                                                                        },
                                                                    ))
                                                                    .child("Add People"),
                                                            ),
                                                    ),
                                            )
                                        })
                                        // Categorized People Buckets with per-category collapse & 20-chip Show More
                                        .when(!buckets.is_empty(), |col| {
                                            const COLLAPSED_LIMIT: usize = 20;
                                            col.child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .gap_1p5()
                                                    .children(buckets.into_iter().enumerate().map(|(bi, bucket)| {
                                                        let bkey = bucket.key.clone();
                                                        let bkey_toggle = bucket.key.clone();
                                                        let bkey_more = bucket.key.clone();
                                                        let btitle = bucket.title.clone();
                                                        let bcount = bucket.people.len();
                                                        let is_collapsed = self
                                                            .planning_collapsed_categories
                                                            .contains(&bkey);
                                                        let show_all = self
                                                            .planning_expanded_categories
                                                            .contains(&bkey);
                                                        let visible_cnt = if show_all {
                                                            bcount
                                                        } else {
                                                            bcount.min(COLLAPSED_LIMIT)
                                                        };
                                                        let hidden_cnt = bcount.saturating_sub(visible_cnt);
                                                        let ids_in_bucket: HashSet<String> = bucket
                                                            .people
                                                            .iter()
                                                            .map(|p| p.id.clone())
                                                            .collect();
                                                        let mid_rm_cat = m_id.clone();

                                                        div()
                                                            .flex()
                                                            .flex_col()
                                                            .gap_1()
                                                            .when(show_cat_headers, |c| {
                                                                c.child(
                                                                    div()
                                                                        .px_1p5()
                                                                        .py(px(2.5))
                                                                        .rounded_sm()
                                                                        .bg(rgb(0x25252c))
                                                                        .flex()
                                                                        .items_center()
                                                                        .justify_between()
                                                                        .child(
                                                                            div()
                                                                                .id(ElementId::Name(
                                                                                    SharedString::from(format!(
                                                                                        "m-cat-hdr-{bi}"
                                                                                    )),
                                                                                ))
                                                                                .flex()
                                                                                .items_center()
                                                                                .gap_1()
                                                                                .cursor_pointer()
                                                                                .on_click(cx.listener(
                                                                                    move |app, _, _, cx| {
                                                                                        if !app
                                                                                            .planning_collapsed_categories
                                                                                            .remove(&bkey_toggle)
                                                                                        {
                                                                                            app.planning_collapsed_categories
                                                                                                .insert(bkey_toggle.clone());
                                                                                        }
                                                                                        cx.notify();
                                                                                    },
                                                                                ))
                                                                                .child(icons::icon(
                                                                                    if is_collapsed {
                                                                                        icons::CHEVRON_RIGHT
                                                                                    } else {
                                                                                        icons::CHEVRON_DOWN
                                                                                    },
                                                                                    8.5,
                                                                                    TEXT_MUTED,
                                                                                ))
                                                                                .child(
                                                                                    div()
                                                                                        .text_size(px(10.0))
                                                                                        .font_weight(
                                                                                            gpui::FontWeight::SEMIBOLD,
                                                                                        )
                                                                                        .text_color(if bucket.is_uncategorized {
                                                                                            rgb(TEXT_SECONDARY)
                                                                                        } else {
                                                                                            rgb(TEXT_PRIMARY)
                                                                                        })
                                                                                        .child(format!(
                                                                                            "{btitle} ({bcount})"
                                                                                        )),
                                                                                ),
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .id(ElementId::Name(
                                                                                    SharedString::from(format!(
                                                                                        "m-cat-rm-{bi}"
                                                                                    )),
                                                                                ))
                                                                                .px_1()
                                                                                .text_size(px(10.0))
                                                                                .text_color(rgb(TEXT_MUTED))
                                                                                .hover(|s| s.text_color(rgb(0xfca5a5)))
                                                                                .cursor_pointer()
                                                                                .tooltip(make_tooltip(format!(
                                                                                    "Remove all {bcount} people in {btitle}"
                                                                                )))
                                                                                .on_click(cx.listener(
                                                                                    move |app, _, _, cx| {
                                                                                        let ids = ids_in_bucket.clone();
                                                                                        app.mutate_mission_people_with_undo(
                                                                                            &mid_rm_cat,
                                                                                            &format!("Remove {btitle}"),
                                                                                            |m| {
                                                                                                m.prioritized_people
                                                                                                    .retain(|p| !ids.contains(&p.id));
                                                                                            },
                                                                                        );
                                                                                        cx.notify();
                                                                                    },
                                                                                ))
                                                                                .child("×"),
                                                                        ),
                                                                )
                                                            })
                                                            .when(!is_collapsed, |c| {
                                                                c.child(
                                                                    div()
                                                                        .w_full()
                                                                        .min_w_0()
                                                                        .flex()
                                                                        .flex_wrap()
                                                                        .gap_1()
                                                                        .children(
                                                                            bucket
                                                                                .people
                                                                                .into_iter()
                                                                                .take(visible_cnt)
                                                                                .enumerate()
                                                                                .map(|(pi, person)| {
                                                                                    let pid = person.id.clone();
                                                                                    let pname = person.name.clone();
                                                                                    let prole = person
                                                                                        .role
                                                                                        .clone()
                                                                                        .filter(|r| {
                                                                                            person.category.as_deref()
                                                                                                != Some(r.as_str())
                                                                                        });
                                                                                    let mid = m_id.clone();
                                                                                    div()
                                                                                        .max_w_full()
                                                                                        .min_w_0()
                                                                                        .px_2()
                                                                                        .py(px(1.5))
                                                                                        .rounded_full()
                                                                                        .bg(rgb(0x28233a))
                                                                                        .border_1()
                                                                                        .border_color(rgb(0x5b4699))
                                                                                        .flex()
                                                                                        .items_center()
                                                                                        .gap_1()
                                                                                        .text_xs()
                                                                                        .text_color(rgb(TEXT_PRIMARY))
                                                                                        .child(
                                                                                            div()
                                                                                                .min_w_0()
                                                                                                .overflow_hidden()
                                                                                                .whitespace_nowrap()
                                                                                                .text_ellipsis()
                                                                                                .child(pname.clone()),
                                                                                        )
                                                                                        .when_some(prole, |r, role| {
                                                                                            r.child(
                                                                                                div()
                                                                                                    .text_size(px(9.5))
                                                                                                    .text_color(rgb(TEXT_SECONDARY))
                                                                                                    .child(role),
                                                                                            )
                                                                                        })
                                                                                        .child(
                                                                                            div()
                                                                                                .id(ElementId::Name(
                                                                                                    SharedString::from(format!(
                                                                                                        "m-rm-p-{bi}-{pi}"
                                                                                                    )),
                                                                                                ))
                                                                                                .flex_shrink_0()
                                                                                                .cursor_pointer()
                                                                                                .tooltip(make_tooltip("Remove person"))
                                                                                                .on_click(cx.listener(
                                                                                                    move |app, _, _, cx| {
                                                                                                        let pid_c = pid.clone();
                                                                                                        app.mutate_mission_people_with_undo(
                                                                                                            &mid,
                                                                                                            &format!("Remove {pname}"),
                                                                                                            |m| {
                                                                                                                m.prioritized_people
                                                                                                                    .retain(|p| p.id != pid_c);
                                                                                                            },
                                                                                                        );
                                                                                                        cx.notify();
                                                                                                    },
                                                                                                ))
                                                                                                .child(icons::icon(
                                                                                                    icons::CLOSE_X,
                                                                                                    9.0,
                                                                                                    TEXT_MUTED,
                                                                                                )),
                                                                                        )
                                                                                }),
                                                                        )
                                                                        .when(
                                                                            hidden_cnt > 0
                                                                                || (show_all
                                                                                    && bcount > COLLAPSED_LIMIT),
                                                                            |wrap| {
                                                                                wrap.child(
                                                                                    div()
                                                                                        .id(ElementId::Name(
                                                                                            SharedString::from(format!(
                                                                                                "m-p-showmore-{bi}"
                                                                                            )),
                                                                                        ))
                                                                                        .px_2()
                                                                                        .py(px(1.5))
                                                                                        .rounded_full()
                                                                                        .bg(rgb(BG_CARD))
                                                                                        .border_1()
                                                                                        .border_color(rgb(BORDER_SUBTLE))
                                                                                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                                                        .text_size(px(10.0))
                                                                                        .text_color(rgb(TEXT_SECONDARY))
                                                                                        .cursor_pointer()
                                                                                        .on_click(cx.listener(
                                                                                            move |app, _, _, cx| {
                                                                                                if !app
                                                                                                    .planning_expanded_categories
                                                                                                    .remove(&bkey_more)
                                                                                                {
                                                                                                    app.planning_expanded_categories
                                                                                                        .insert(bkey_more.clone());
                                                                                                }
                                                                                                cx.notify();
                                                                                            },
                                                                                        ))
                                                                                        .child(if show_all {
                                                                                            "Show less".to_string()
                                                                                        } else {
                                                                                            format!("Show {hidden_cnt} more")
                                                                                        }),
                                                                                )
                                                                            },
                                                                        ),
                                                                )
                                                            })
                                                    })),
                                            )
                                        })
                                        .child(self.render_text_box(
                                            InputFieldId::MissionAddPerson,
                                            &self.mission_add_person_buf,
                                            "Add person or category (e.g. Party, or Name — Role)…",
                                            false,
                                            cx,
                                        ))
                                        // Live typeahead suggestions (Structured Person Shown Categories + People + Known People)
                                        .when(!person_typeahead.is_empty(), |col| {
                                            col.child(
                                                div()
                                                    .flex()
                                                    .flex_wrap()
                                                    .gap_1()
                                                    .children(person_typeahead.into_iter().enumerate().map(
                                                        |(i, (cand, is_cat))| {
                                                            let cand_click = cand.clone();
                                                            let mid_s = mid_person_sug.clone();
                                                            div()
                                                                .id(ElementId::Name(SharedString::from(
                                                                    format!("m-psug-{i}"),
                                                                )))
                                                                .px_1p5()
                                                                .py(px(1.5))
                                                                .rounded_full()
                                                                .bg(if is_cat {
                                                                    rgb(0x1f3629)
                                                                } else {
                                                                    rgb(0x1b2940)
                                                                })
                                                                .border_1()
                                                                .border_color(if is_cat {
                                                                    rgb(ACCENT_GREEN)
                                                                } else {
                                                                    rgb(0x36507a)
                                                                })
                                                                .hover(|s| s.bg(rgb(0x253959)))
                                                                .text_size(px(10.0))
                                                                .text_color(if is_cat {
                                                                    rgb(0x86efac)
                                                                } else {
                                                                    rgb(0xbfdbfe)
                                                                })
                                                                .cursor_pointer()
                                                                .on_click(cx.listener(
                                                                    move |app, _, _, cx| {
                                                                        app.add_person_or_category_to_mission(
                                                                            &mid_s,
                                                                            &cand_click,
                                                                            cx,
                                                                        );
                                                                        app.mission_add_person_buf.clear();
                                                                        cx.notify();
                                                                    },
                                                                ))
                                                                .child(format!("+ {cand}"))
                                                        },
                                                    )),
                                            )
                                        })
                                        // Match / Event Team Rosters (auto-activated when folder is linked)
                                        .when(!self.team_store.teams.is_empty(), |col| {
                                            col.child(
                                                div()
                                                    .pt_1()
                                                    .flex()
                                                    .flex_wrap()
                                                    .items_center()
                                                    .gap_1()
                                                    .child(
                                                        div()
                                                            .text_size(px(9.5))
                                                            .text_color(rgb(TEXT_MUTED))
                                                            .child("Rosters:"),
                                                    )
                                                    .children(self.team_store.teams.iter().map(
                                                        |team| {
                                                            let tid = team.id.clone();
                                                            let tname = team.name.clone();
                                                            let mid = m_id.clone();
                                                            let active = mission
                                                                .match_team_ids
                                                                .iter()
                                                                .any(|x| x == &tid);
                                                            div()
                                                                .id(ElementId::Name(
                                                                    SharedString::from(format!(
                                                                        "m-team-{tid}"
                                                                    )),
                                                                ))
                                                                .px_1p5()
                                                                .py(px(1.5))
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
                                                                .text_size(px(10.0))
                                                                .text_color(if active {
                                                                    rgb(0xbfdbfe)
                                                                } else {
                                                                    rgb(TEXT_SECONDARY)
                                                                })
                                                                .cursor_pointer()
                                                                .tooltip(make_tooltip(
                                                                    "Link this team roster to auto-activate when opening the mission folder",
                                                                ))
                                                                .on_click(cx.listener(
                                                                    move |app, _, _, cx| {
                                                                        if let Some(m) = app
                                                                            .mission_store
                                                                            .mission_mut(&mid)
                                                                        {
                                                                            if let Some(pos) = m
                                                                                .match_team_ids
                                                                                .iter()
                                                                                .position(|x| x == &tid)
                                                                            {
                                                                                m.match_team_ids
                                                                                    .remove(pos);
                                                                            } else {
                                                                                m.match_team_ids
                                                                                    .push(tid.clone());
                                                                            }
                                                                            save_mission_store(
                                                                                &app.mission_store,
                                                                            );
                                                                            cx.notify();
                                                                        }
                                                                    },
                                                                ))
                                                                .child(if active {
                                                                    format!("✓ {tname}")
                                                                } else {
                                                                    tname
                                                                })
                                                        },
                                                    )),
                                            )
                                        }),
                                )
                                // Contacts & Notes Card (supports multiple contacts)
                                .child({
                                    let contacts_list: Vec<MissionContact> = if !mission.contacts.is_empty() {
                                        mission.contacts.clone()
                                    } else if !mission.contact.is_empty() {
                                        vec![mission.contact.clone()]
                                    } else {
                                        Vec::new()
                                    };
                                    let active_c_idx = self
                                        .planning_selected_contact_idx
                                        .min(contacts_list.len().saturating_sub(1));
                                    let contact_hdr = if contacts_list.len() > 1 {
                                        format!("NOTES & CONTACTS ({})", contacts_list.len())
                                    } else {
                                        "NOTES & CONTACT".to_string()
                                    };
                                    div()
                                        .p_2p5()
                                        .rounded_md()
                                        .bg(rgb(0x1f1f24))
                                        .border_1()
                                        .border_color(rgb(0x2e2e36))
                                        .flex()
                                        .flex_col()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .id("plan-notes-hdr")
                                                        .flex()
                                                        .items_center()
                                                        .gap_1()
                                                        .text_xs()
                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                        .text_color(rgb(TEXT_SECONDARY))
                                                        .tooltip(make_tooltip(
                                                            "Private contacts & filing notes shown in Deliver (never written to IPTC)",
                                                        ))
                                                        .child(icons::icon(icons::LINES_BADGE, 11.5, TEXT_MUTED))
                                                        .child(contact_hdr),
                                                )
                                                .child(
                                                    div()
                                                        .id("m-contact-add")
                                                        .px_1p5()
                                                        .py(px(1.5))
                                                        .rounded_sm()
                                                        .bg(rgb(BG_CARD))
                                                        .border_1()
                                                        .border_color(rgb(BORDER_SUBTLE))
                                                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                        .text_size(px(10.0))
                                                        .text_color(rgb(0x93c5fd))
                                                        .cursor_pointer()
                                                        .tooltip(make_tooltip(
                                                            "Add another contact person for this shoot",
                                                        ))
                                                        .on_click(cx.listener(|app, _, _, cx| {
                                                            app.add_mission_contact(cx);
                                                        }))
                                                        .child("+ Add Contact"),
                                                ),
                                        )
                                        .when(contacts_list.len() > 1, |card| {
                                            card.child(
                                                div()
                                                    .flex()
                                                    .flex_wrap()
                                                    .gap_1()
                                                    .children(contacts_list.iter().enumerate().map(|(ci, entry)| {
                                                        let selected = ci == active_c_idx;
                                                        let label = if entry.is_empty() {
                                                            format!("Contact {}", ci + 1)
                                                        } else {
                                                            entry.display_summary()
                                                        };
                                                        div()
                                                            .id(ElementId::Name(SharedString::from(format!(
                                                                "m-contact-tab-{ci}"
                                                            ))))
                                                            .px_2()
                                                            .py(px(2.0))
                                                            .rounded_full()
                                                            .bg(if selected {
                                                                rgb(0x1f3254)
                                                            } else {
                                                                rgb(BG_CARD)
                                                            })
                                                            .border_1()
                                                            .border_color(if selected {
                                                                rgb(ACCENT_BLUE)
                                                            } else {
                                                                rgb(BORDER_SUBTLE)
                                                            })
                                                            .flex()
                                                            .items_center()
                                                            .gap_1()
                                                            .text_size(px(10.0))
                                                            .text_color(if selected {
                                                                rgb(0xdbeafe)
                                                            } else {
                                                                rgb(TEXT_SECONDARY)
                                                            })
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                                app.select_mission_contact(ci, cx);
                                                            }))
                                                            .child(label)
                                                            .child(
                                                                div()
                                                                    .id(ElementId::Name(SharedString::from(format!(
                                                                        "m-contact-rm-{ci}"
                                                                    ))))
                                                                    .text_color(rgb(TEXT_MUTED))
                                                                    .hover(|s| s.text_color(rgb(0xfca5a5)))
                                                                    .cursor_pointer()
                                                                    .tooltip(make_tooltip("Remove contact"))
                                                                    .on_click(cx.listener(move |app, _, _, cx| {
                                                                        cx.stop_propagation();
                                                                        app.remove_mission_contact(ci, cx);
                                                                    }))
                                                                    .child("×"),
                                                            )
                                                    })),
                                            )
                                        })
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_1p5()
                                                .child(div().flex_1().child(self.render_text_box(
                                                    InputFieldId::MissionContactName,
                                                    &self.mission_contact_name_buf,
                                                    "Name",
                                                    false,
                                                    cx,
                                                )))
                                                .child(div().flex_1().child(self.render_text_box(
                                                    InputFieldId::MissionContactRole,
                                                    &self.mission_contact_role_buf,
                                                    "Role / Desk",
                                                    false,
                                                    cx,
                                                ))),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_1p5()
                                                .child(div().flex_1().child(self.render_text_box(
                                                    InputFieldId::MissionContactEmail,
                                                    &self.mission_contact_email_buf,
                                                    "Email",
                                                    false,
                                                    cx,
                                                )))
                                                .when(
                                                    !self.mission_contact_email_buf.value.trim().is_empty(),
                                                    |r| {
                                                        let email = self
                                                            .mission_contact_email_buf
                                                            .value
                                                            .trim()
                                                            .to_string();
                                                        let mail_url = format!(
                                                            "mailto:{}?subject={}",
                                                            email,
                                                            mission.display_title().replace(' ', "%20")
                                                        );
                                                        r.child(
                                                            div()
                                                                .id("m-contact-mail")
                                                                .h(px(24.0))
                                                                .px_2()
                                                                .rounded_sm()
                                                                .bg(rgb(BG_CARD))
                                                                .border_1()
                                                                .border_color(rgb(BORDER_SUBTLE))
                                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                                .flex()
                                                                .items_center()
                                                                .text_xs()
                                                                .text_color(rgb(TEXT_PRIMARY))
                                                                .cursor_pointer()
                                                                .tooltip(make_tooltip(format!("Email {email}")))
                                                                .on_click(cx.listener(move |app, _, _, cx| {
                                                                    app.open_external_url(&mail_url, cx);
                                                                }))
                                                                .child("Mail"),
                                                        )
                                                    },
                                                )
                                                .child(div().flex_1().child(self.render_text_box(
                                                    InputFieldId::MissionContactPhone,
                                                    &self.mission_contact_phone_buf,
                                                    "Phone",
                                                    false,
                                                    cx,
                                                )))
                                                .when(
                                                    !self.mission_contact_phone_buf.value.trim().is_empty(),
                                                    |r| {
                                                        let phone: String = self
                                                            .mission_contact_phone_buf
                                                            .value
                                                            .chars()
                                                            .filter(|c| c.is_ascii_digit() || *c == '+')
                                                            .collect();
                                                        let sms_url = format!("sms:{phone}");
                                                        r.child(
                                                            div()
                                                                .id("m-contact-sms")
                                                                .h(px(24.0))
                                                                .px_2()
                                                                .rounded_sm()
                                                                .bg(rgb(BG_CARD))
                                                                .border_1()
                                                                .border_color(rgb(BORDER_SUBTLE))
                                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                                .flex()
                                                                .items_center()
                                                                .text_xs()
                                                                .text_color(rgb(TEXT_PRIMARY))
                                                                .cursor_pointer()
                                                                .tooltip(make_tooltip(format!("Message {phone}")))
                                                                .on_click(cx.listener(move |app, _, _, cx| {
                                                                    app.open_external_url(&sms_url, cx);
                                                                }))
                                                                .child("SMS"),
                                                        )
                                                    },
                                                ),
                                        )
                                        .child(self.render_text_box(
                                            InputFieldId::MissionNotes,
                                            &self.mission_notes_buf,
                                            "Shoot notes…",
                                            true,
                                            cx,
                                        ))
                                })
                        })
                })
                .into_any_element()
        } else {
            div()
                .flex_1()
                .min_h(px(240.0))
                .w_full()
                .bg(rgb(BG_SIDEBAR))
                .border_t_1()
                .border_color(rgb(0x2d2d33))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .child(icons::icon(icons::CALENDAR, 24.0, TEXT_MUTED))
                .child(
                    div()
                        .text_xs()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(rgb(TEXT_SECONDARY))
                        .child("No Mission Selected"),
                )
                .child(
                    div()
                        .id("plan-empty-create")
                        .size(px(32.0))
                        .rounded_md()
                        .bg(rgb(ACCENT_BLUE))
                        .hover(|s| s.bg(rgb(0x2563eb)))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .tooltip(make_tooltip(
                            "Create a new mission to pre-program IPTC & GPS location metadata",
                        ))
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.create_mission_on_day(
                                app.planning_window_start,
                                12 * 60,
                                15 * 60,
                                "New Mission",
                                MissionColorPreset::Blue,
                                &[],
                                cx,
                            );
                        }))
                        .child(icons::icon(icons::PLUS_SMALL, 16.0, 0xffffff)),
                )
                .into_any_element()
        };

        let confirm_delete_mission = self
            .planning_confirm_delete_id
            .as_deref()
            .and_then(|id| self.mission_store.mission(id))
            .cloned();

        div()
            .flex_1()
            .h_full()
            .relative()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(rgb(BG_CANVAS))
            .child(timeline_header)
            .child(ruler)
            .child(day_tracks)
            .child(editor_pane)
            .when_some(confirm_delete_mission, |root, m| {
                let mid = m.id.clone();
                let mtitle = m.display_title();
                let mwhen = format!("{} · {}", m.date, m.time_range_label());
                root.child(
                    div()
                        .id("plan-del-confirm-backdrop")
                        .absolute()
                        .inset_0()
                        .bg(rgba(0x09090bc0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|app, _, _, cx| {
                                app.planning_confirm_delete_id = None;
                                cx.notify();
                            }),
                        )
                        .child(
                            div()
                                .id("plan-del-confirm-card")
                                .w(px(360.0))
                                .p_4()
                                .rounded_lg()
                                .bg(rgb(BG_SIDEBAR))
                                .border_1()
                                .border_color(rgb(0x7f1d1d))
                                .flex()
                                .flex_col()
                                .gap_3()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .child("Delete Metadata Clip?"),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .child(mtitle),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(TEXT_MUTED))
                                                .child(format!("{mwhen} · You can undo with ⌘Z.")),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_end()
                                        .gap_2()
                                        .child(
                                            div()
                                                .id("btn-plan-del-cancel")
                                                .px_3()
                                                .py_1()
                                                .rounded_sm()
                                                .bg(rgb(BG_CARD))
                                                .border_1()
                                                .border_color(rgb(BORDER_SUBTLE))
                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                .text_xs()
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|app, _, _, cx| {
                                                    app.planning_confirm_delete_id = None;
                                                    cx.notify();
                                                }))
                                                .child("Cancel (Esc)"),
                                        )
                                        .child(
                                            div()
                                                .id("btn-plan-del-confirm")
                                                .px_3()
                                                .py_1()
                                                .rounded_sm()
                                                .bg(rgb(0xdc2626))
                                                .hover(|s| s.bg(rgb(0xef4444)))
                                                .text_xs()
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(rgb(0xffffff))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |app, _, _, cx| {
                                                    app.planning_confirm_delete_id = None;
                                                    app.delete_mission_with_undo(&mid, cx);
                                                }))
                                                .child("Delete (Enter)"),
                                        ),
                                ),
                        ),
                )
            })
    }


}
