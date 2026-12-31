use super::*;

impl PhotoApp {
    // -------------------------------------------------------------------------
    // UI Helpers (Text Box with Selection Highlight, Masking & Inline `{` Autocomplete)
    // -------------------------------------------------------------------------

    pub(super) fn render_text_box(
        &self,
        id: InputFieldId,
        buf: &TextFieldBuffer,
        placeholder: &'static str,
        multiline: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let focused = self.active_input == Some(id);
        let masked = id == InputFieldId::UploadPassword
            && !self.show_upload_password
            && !buf.value.starts_with('$');
        let is_mixed = self.form.is_multi && self.form.mixed.contains(&id) && buf.value.is_empty();
        let is_empty = buf.value.is_empty();

        // Inline `{` variable autocomplete suggestions when typing `{...` in any variable-capable field
        let brace_suggestions: Vec<String> = if focused && id.supports_variables() {
            if let Some(prefix) = buf.active_brace_prefix() {
                let p_low = prefix.to_ascii_lowercase();
                let mut matches: Vec<String> = self
                    .custom_vars
                    .keys()
                    .map(|k| format!("{{{k}}}"))
                    .chain(VARIABLE_CATALOG.iter().map(|d| d.token.to_string()))
                    .filter(|tok| {
                        p_low.is_empty() || tok.to_ascii_lowercase().contains(&p_low)
                    })
                    .take(6)
                    .collect();
                matches.dedup();
                matches
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        };

        let (seg_before, seg_sel, seg_after) = buf.display_segments(masked);
        let effective_placeholder = if is_mixed {
            "<Multiple Values>"
        } else {
            placeholder
        };

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(3.0))
            .child(
                div()
                    .id(ElementId::Name(SharedString::from(format!("input-{id:?}"))))
                    .w_full()
                    .when(multiline, |d| d.min_h(px(64.0)).py_1p5())
                    .when(!multiline, |d| d.min_h(px(26.0)).py_1())
                    .px_2()
                    .rounded_sm()
                    .bg(rgb(BG_INPUT))
                    .border_1()
                    .border_color(if focused {
                        rgb(ACCENT_BLUE)
                    } else if is_mixed {
                        rgb(0x4b4230)
                    } else {
                        rgb(BORDER_SUBTLE)
                    })
                    .text_xs()
                    .text_color(if is_mixed && !focused {
                        rgb(ACCENT_ORANGE)
                    } else if is_empty && !focused {
                        rgb(TEXT_MUTED)
                    } else {
                        rgb(TEXT_PRIMARY)
                    })
                    .cursor_text()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |app, _, _, cx| {
                            app.active_input = Some(id);
                            if id.supports_variables() {
                                app.variable_target_field = id;
                            }
                            cx.notify();
                        }),
                    )
                    .child(if let Some(drawn) = self.render_inline_provenance(id, buf, focused) {
                        drawn
                    } else if !focused {
                        div()
                            .w_full()
                            .child(if is_empty {
                                effective_placeholder.to_string()
                            } else if masked {
                                "•".repeat(buf.value.chars().count())
                            } else {
                                buf.value.clone()
                            })
                            .into_any_element()
                    } else if !seg_sel.is_empty() {
                        // Crisp blue selection highlight when text is selected (Cmd+A / Shift+Arrows)
                        div()
                            .w_full()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .when(!seg_before.is_empty(), |d| d.child(seg_before))
                            .child(
                                div()
                                    .bg(rgb(0x2b579a))
                                    .text_color(rgb(0xffffff))
                                    .rounded(px(2.0))
                                    .child(seg_sel),
                            )
                            .when(!seg_after.is_empty(), |d| d.child(seg_after))
                            .into_any_element()
                    } else {
                        div()
                            .w_full()
                            .child(if masked {
                                buf.display_masked_with_caret(true)
                            } else {
                                buf.display_with_caret(true)
                            })
                            .into_any_element()
                    }),
            )
            .when(!brace_suggestions.is_empty(), |col| {
                col.child(
                    div()
                        .w_full()
                        .px_1p5()
                        .py_1()
                        .rounded_sm()
                        .bg(rgb(0x1f2430))
                        .border_1()
                        .border_color(rgb(0x3b4a68))
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .children(brace_suggestions.into_iter().enumerate().map(|(si, tok)| {
                            let tok_click = tok.clone();
                            div()
                                .id(ElementId::Name(SharedString::from(format!(
                                    "brace-sug-{id:?}-{si}"
                                ))))
                                .px_1p5()
                                .py(px(2.0))
                                .rounded_sm()
                                .bg(rgb(0x28354e))
                                .hover(|s| s.bg(rgb(ACCENT_BLUE)).text_color(rgb(0xffffff)))
                                .text_xs()
                                .text_color(rgb(0x93c5fd))
                                .cursor_pointer()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |app, _, _, cx| {
                                        app.variable_target_field = id;
                                        app.insert_variable_token(&tok_click, cx);
                                    }),
                                )
                                .child(tok)
                        })),
                )
            })
    }

    // -------------------------------------------------------------------------
    // Top Toolbar
    // -------------------------------------------------------------------------

    pub(super) fn render_top_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        const TB_BG: u32 = 0x1f1f22;
        const TB_SEG_BG: u32 = 0x242429;
        const TB_PILL_BG: u32 = 0x2b2b30;
        const TB_PILL_HOVER: u32 = 0x36363c;
        const TB_PILL_ACTIVE: u32 = 0x253858;
        const TB_PILL_BORDER: u32 = 0x3d3d45;
        const TB_DIVIDER: u32 = 0x2d2d33;

        let frame_pop = self.toolbar_popover == ToolbarPopover::Framing;
        let meta_pop = self.toolbar_popover == ToolbarPopover::MetaFilter;
        let sort_pop = self.toolbar_popover == ToolbarPopover::SortField;
        let meta_filter_active = self.quick_filter != QuickFilter::All
            || self.filter_face_cluster.is_some()
            || self.filter_person_shown != PersonShownFilter::Any
            || self.filter_required_meta != RequiredMetadataFilter::Any
            || !self.filter_missing_fields.is_empty();
        let any_color_filter = !self.filter_colors.is_empty();
        let search_focused = self.active_input == Some(InputFieldId::Search);
        let search_has_text = !self.search_input.value.is_empty();

        #[cfg(target_os = "macos")]
        let traffic_light_inset = 76.0_f32;
        #[cfg(not(target_os = "macos"))]
        let traffic_light_inset = 10.0_f32;

        let sidebar_btn = div()
            .id("btn-toggle-sidebar")
            .size(px(32.0))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .bg(if self.show_sidebar {
                rgb(TB_PILL_BG)
            } else {
                rgb(0x252529)
            })
            .border_1()
            .border_color(rgb(TB_PILL_BORDER))
            .hover(|s| s.bg(rgb(TB_PILL_HOVER)))
            .on_click(cx.listener(|app, _, _, cx| {
                app.show_sidebar = !app.show_sidebar;
                app.toolbar_popover = ToolbarPopover::None;
                app.save_workspace_settings();
                cx.notify();
            }))
            .tooltip(make_tooltip("Toggle Sidebar (B)"))
            .child(icons::icon(icons::SIDEBAR, 15.0, TEXT_PRIMARY));

        let has_visible_photo = !self.visible_indices().is_empty();
        let active_primary_tab = self.mode.primary_workspace_tab();
        let show_full_browser_filters = self.mode == ViewMode::Browser;
        let show_shared_detail_filters = matches!(
            self.mode,
            ViewMode::Browser | ViewMode::Edit | ViewMode::Caption | ViewMode::Deliver
        );
        let show_right_inspector_toggle = matches!(
            self.mode,
            ViewMode::Browser | ViewMode::Loupe | ViewMode::Compare | ViewMode::Edit
        );

        let primary_tab_btn = |tab: PrimaryWorkspaceTab,
                               disabled: bool,
                               cx: &mut Context<Self>| {
            let is_selected = active_primary_tab == Some(tab);
            let tip = match tab {
                PrimaryWorkspaceTab::Planning => "Planning — Missions & Metadata Preprogramming",
                PrimaryWorkspaceTab::Organize => "Organize — Photo Grid, Culling & Metadata (⌘G)",
                PrimaryWorkspaceTab::Develop => "Develop — Non-Destructive RAW/JXL Editing (⌘E)",
                PrimaryWorkspaceTab::Review => "Review — Caption Desk & Editorial Walkthrough (⇧⌘M)",
                PrimaryWorkspaceTab::Deliver => "Deliver — Export & FTP/SFTP Upload Queue",
                PrimaryWorkspaceTab::Analysis => "Analysis — Forensic Pixel & OSINT Geolocation",
            };
            let fg = if is_selected {
                0xffffff
            } else if disabled {
                0x5a5a66
            } else {
                TEXT_PRIMARY
            };
            div()
                .id(ElementId::Name(SharedString::from(format!(
                    "tb-primary-{tab:?}"
                ))))
                .h(px(28.0))
                .px(px(11.0))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .bg(if is_selected {
                    rgb(ACCENT_BLUE)
                } else {
                    rgb(0x00000000)
                })
                .tooltip(make_tooltip(tip))
                .when(!disabled, |d| {
                    d.cursor_pointer().hover(move |s| {
                        s.bg(if is_selected {
                            rgb(0x2563eb)
                        } else {
                            rgb(TB_PILL_HOVER)
                        })
                    })
                })
                .text_xs()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(fg))
                .when(!disabled, |d| {
                    d.on_click(cx.listener(move |app, _, window, cx| {
                        app.toolbar_popover = ToolbarPopover::None;
                        match tab {
                            PrimaryWorkspaceTab::Planning => app.open_planning_workspace(cx),
                            PrimaryWorkspaceTab::Organize => app.return_to_organize_workspace(cx),
                            PrimaryWorkspaceTab::Develop => {
                                if let Some(idx) = app.active_selected_photo_index() {
                                    let needs_open = app.mode != ViewMode::Edit
                                        || app.editing_path.as_ref()
                                            != app.photos.get(idx).map(|e| &e.path);
                                    if needs_open {
                                        app.reset_zoom_pan();
                                        app.open_in_editor(idx, window, cx);
                                    }
                                }
                            }
                            PrimaryWorkspaceTab::Review => {
                                if app.mode != ViewMode::Caption {
                                    if let Some(idx) = app.active_selected_photo_index() {
                                        app.open_in_caption(idx, window, cx);
                                    }
                                }
                            }
                            PrimaryWorkspaceTab::Deliver => app.open_deliver_workspace(cx),
                            PrimaryWorkspaceTab::Analysis => {
                                app.open_analysis_workspace(window, cx);
                            }
                        }
                    }))
                })
                .child(tab.label())
        };

        let start_titlebar_drag = |ev: &MouseDownEvent, window: &mut Window, _: &mut gpui::App| {
            if ev.click_count >= 2 {
                window.titlebar_double_click();
            } else {
                window.start_window_move();
            }
        };

        // Left sidebar-aligned header zone (traffic lights + sidebar toggle)
        let left_zone = if self.show_sidebar {
            div()
                .w(px(236.0))
                .h_full()
                .flex_shrink_0()
                .flex()
                .items_center()
                .pr_2p5()
                .border_r_1()
                .border_color(rgb(TB_DIVIDER))
                .child(
                    div()
                        .w(px(traffic_light_inset))
                        .h_full()
                        .flex_shrink_0()
                        .window_control_area(WindowControlArea::Drag)
                        .on_mouse_down(MouseButton::Left, start_titlebar_drag),
                )
                .child(
                    div()
                        .flex_1()
                        .h_full()
                        .window_control_area(WindowControlArea::Drag)
                        .on_mouse_down(MouseButton::Left, start_titlebar_drag),
                )
                .child(sidebar_btn)
        } else {
            div()
                .h_full()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap_2()
                .pr_1()
                .child(
                    div()
                        .w(px(traffic_light_inset))
                        .h_full()
                        .flex_shrink_0()
                        .window_control_area(WindowControlArea::Drag)
                        .on_mouse_down(MouseButton::Left, start_titlebar_drag),
                )
                .child(sidebar_btn)
        };

        let sort_display_label = if self.is_analyzing_similarity {
            format!("Sim {}/{}", self.similarity_done, self.similarity_total)
        } else {
            self.sort_field.label().to_string()
        };

        let framing_bounds_cell = self.framing_btn_bounds.clone();
        let meta_bounds_cell = self.meta_filter_btn_bounds.clone();
        let sort_bounds_cell = self.sort_field_btn_bounds.clone();
        let color_bounds_cell = self.color_filter_bounds.clone();
        let star_bounds_cell = self.star_filter_bounds.clone();

        div()
            .h(px(52.0))
            .w_full()
            .flex_shrink_0()
            .flex()
            .items_center()
            .bg(rgb(TB_BG))
            .border_b_1()
            .border_color(rgb(TB_DIVIDER))
            // Left traffic lights + Sidebar button
            .child(left_zone)
            // Main unified toolbar body
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .px_3()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .overflow_hidden()
                    // Six-Stage Primary Workspace Switcher (3.0.0-beta.10):
                    // Planning · Organize · Develop · Review · Deliver · Analysis
                    .child(
                        div()
                            .id("tb-primary-workspaces")
                            .h(px(34.0))
                            .px(px(3.0))
                            .rounded_full()
                            .bg(rgb(TB_SEG_BG))
                            .border_1()
                            .border_color(rgb(TB_PILL_BORDER))
                            .flex()
                            .items_center()
                            .gap(px(2.0))
                            .flex_shrink_0()
                            .child(primary_tab_btn(PrimaryWorkspaceTab::Planning, false, cx))
                            .child(primary_tab_btn(PrimaryWorkspaceTab::Organize, false, cx))
                            .child(primary_tab_btn(
                                PrimaryWorkspaceTab::Develop,
                                !has_visible_photo,
                                cx,
                            ))
                            .child(primary_tab_btn(
                                PrimaryWorkspaceTab::Review,
                                !has_visible_photo,
                                cx,
                            ))
                            .child(primary_tab_btn(PrimaryWorkspaceTab::Deliver, false, cx))
                            .child(primary_tab_btn(PrimaryWorkspaceTab::Analysis, false, cx)),
                    )
                    // Back button when in secondary view modes (Loupe / Compare / Face Groups)
                    .when(active_primary_tab.is_none(), |row| {
                        let (secondary_icon, secondary_label) = match self.mode {
                            ViewMode::Loupe => (icons::PHOTO_FRAME, "Loupe"),
                            ViewMode::Compare => (icons::VIEW_COMPARE, "Compare"),
                            ViewMode::Faces => (icons::FACE_SCAN, "Face Groups"),
                            ViewMode::KnownPeople => (icons::TEAM_USERS, "Known People"),
                            _ => (icons::VIEW_GRID, "Back"),
                        };
                        row.child(
                            div()
                                .id("tb-back-to-organize")
                                .h(px(30.0))
                                .px(px(8.0))
                                .rounded_full()
                                .bg(rgb(TB_PILL_BG))
                                .border_1()
                                .border_color(rgb(TB_PILL_BORDER))
                                .hover(|s| s.bg(rgb(TB_PILL_HOVER)))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .flex_shrink_0()
                                .tooltip(make_tooltip(format!(
                                    "Back to Organize from {secondary_label} (Esc)"
                                )))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.return_to_organize_workspace(cx);
                                }))
                                .child(icons::icon(icons::CHEVRON_LEFT, 11.0, TEXT_SECONDARY))
                                .child(icons::icon(secondary_icon, 13.0, TEXT_PRIMARY)),
                        )
                    })
                    // Flexible draggable window titlebar space
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(12.0))
                            .h_full()
                            .window_control_area(WindowControlArea::Drag)
                            .on_mouse_down(MouseButton::Left, start_titlebar_drag),
                    )
                    // Aspect / Framing & Display Options Dropdown (Organize only)
                    .when(show_full_browser_filters, |row| {
                        row.child(
                            div()
                                .id("tb-framing-menu")
                                .relative()
                                .h(px(32.0))
                                .px(px(9.0))
                                .rounded_full()
                                .bg(if frame_pop {
                                    rgb(TB_PILL_ACTIVE)
                                } else {
                                    rgb(TB_PILL_BG)
                                })
                                .border_1()
                                .border_color(if frame_pop {
                                    rgb(ACCENT_BLUE)
                                } else {
                                    rgb(TB_PILL_BORDER)
                                })
                                .hover(|s| s.bg(rgb(TB_PILL_HOVER)))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .flex_shrink_0()
                                .tooltip(make_tooltip("Thumbnail Framing & Panels"))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.toolbar_popover =
                                        if app.toolbar_popover == ToolbarPopover::Framing {
                                            ToolbarPopover::None
                                        } else {
                                            ToolbarPopover::Framing
                                        };
                                    cx.notify();
                                }))
                                .child(
                                    canvas(
                                        move |bounds, _, _| {
                                            framing_bounds_cell.set(bounds);
                                        },
                                        |_, _, _, _| {},
                                    )
                                    .absolute()
                                    .inset_0(),
                                )
                                .child(icons::icon(icons::ASPECT_RATIO, 15.0, TEXT_PRIMARY))
                                .child(icons::icon(icons::CHEVRON_DOWN, 10.0, TEXT_SECONDARY)),
                        )
                    })
                    // Shared Filter & Sort Controls (Organize, Develop, Review, Deliver)
                    .when(show_shared_detail_filters, |row| {
                        row.child(
                            // Unified Multi-Color Label + Star Rating Filter Capsule
                            div()
                                .id("tb-filter-capsule")
                                .h(px(32.0))
                                .px(px(8.0))
                                .rounded_full()
                                .bg(rgb(TB_PILL_BG))
                                .border_1()
                                .border_color(if any_color_filter || self.filter_min_rating > 0 {
                                    rgb(0x525260)
                                } else {
                                    rgb(TB_PILL_BORDER)
                                })
                                .flex()
                                .items_center()
                                .flex_shrink_0()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                // Contiguous 10-slot color label strip
                                .child(
                                    div()
                                        .id("tb-color-filter-strip")
                                        .h(px(26.0))
                                        .relative()
                                        .flex()
                                        .items_center()
                                        .cursor_pointer()
                                        .tooltip(make_tooltip("Filter by color label (click or drag across dots)"))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|app, ev: &MouseDownEvent, window, cx| {
                                                cx.stop_propagation();
                                                app.toolbar_popover = ToolbarPopover::None;
                                                if let Some(idx) = color_slot_from_x(
                                                    app.color_filter_bounds.get(),
                                                    ev.position.x,
                                                    ColorLabel::ALL.len(),
                                                ) {
                                                    let color = ColorLabel::ALL[idx];
                                                    let paint_on = !app.filter_colors.contains(&color);
                                                    app.apply_color_filter_range(idx, idx, paint_on);
                                                    app.color_filter_drag = Some((paint_on, idx));
                                                    app.prune_selection_to_visible(window);
                                                    cx.notify();
                                                }
                                            }),
                                        )
                                        .child(
                                            canvas(
                                                move |bounds, _, _| {
                                                    color_bounds_cell.set(bounds);
                                                },
                                                |_, _, _, _| {},
                                            )
                                            .absolute()
                                            .inset_0(),
                                        )
                                        .children(ColorLabel::ALL.iter().copied().map(|color| {
                                            let active = self.filter_colors.contains(&color);
                                            let dimmed = any_color_filter && !active;
                                            div()
                                                .w(px(15.5))
                                                .h_full()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(if color == ColorLabel::None {
                                                    div()
                                                        .size(px(11.0))
                                                        .rounded_full()
                                                        .border_2()
                                                        .border_color(if active {
                                                            rgb(0xffffff)
                                                        } else if any_color_filter {
                                                            rgb(0x4b4b54)
                                                        } else {
                                                            rgb(0x747480)
                                                        })
                                                } else {
                                                    div()
                                                        .size(px(11.5))
                                                        .rounded_full()
                                                        .bg(rgb(color.rgb_hex()))
                                                        .when(dimmed, |d| d.opacity(0.32))
                                                        .when(active, |d| {
                                                            d.border_2().border_color(rgb(0xffffff))
                                                        })
                                                })
                                        })),
                                )
                                // Star filter operator toggle (`≥` / `=` / `0★`)
                                .child(
                                    div()
                                        .id("tb-star-filter-mode")
                                        .ml(px(4.0))
                                        .px(px(4.0))
                                        .py(px(1.0))
                                        .rounded_sm()
                                        .bg(if self.star_filter_mode != StarFilterMode::AtLeast {
                                            rgb(TB_PILL_ACTIVE)
                                        } else {
                                            rgb(0x232328)
                                        })
                                        .hover(|s| s.bg(rgb(TB_PILL_HOVER)))
                                        .text_xs()
                                        .text_color(if self.star_filter_mode != StarFilterMode::AtLeast {
                                            rgb(0x93c5fd)
                                        } else {
                                            rgb(TEXT_MUTED)
                                        })
                                        .cursor_pointer()
                                        .tooltip(make_tooltip("Star filter mode: ≥ At Least / = Exact / 0★ Unrated"))
                                        .on_click(cx.listener(|app, _, window, cx| {
                                            app.star_filter_mode = app.star_filter_mode.next();
                                            if app.star_filter_mode == StarFilterMode::Unrated {
                                                app.filter_min_rating = 0;
                                            }
                                            app.prune_selection_to_visible(window);
                                            cx.notify();
                                        }))
                                        .child(self.star_filter_mode.badge()),
                                )
                                // Contiguous 5-slot star rating strip
                                .child(
                                    div()
                                        .id("tb-star-filter-strip")
                                        .ml(px(2.0))
                                        .h(px(26.0))
                                        .relative()
                                        .flex()
                                        .items_center()
                                        .cursor_pointer()
                                        .tooltip(make_tooltip("Filter by star rating (click or drag)"))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|app, ev: &MouseDownEvent, window, cx| {
                                                cx.stop_propagation();
                                                app.toolbar_popover = ToolbarPopover::None;
                                                if app.star_filter_mode == StarFilterMode::Unrated {
                                                    app.star_filter_mode = StarFilterMode::AtLeast;
                                                }
                                                let star =
                                                    star_from_x(app.star_filter_bounds.get(), ev.position.x)
                                                        .max(1);
                                                app.filter_min_rating =
                                                    if app.filter_min_rating == star {
                                                        0
                                                    } else {
                                                        star
                                                    };
                                                app.star_filter_drag = Some(StarFilterDrag {
                                                    start_star: star,
                                                    dragged: false,
                                                });
                                                app.prune_selection_to_visible(window);
                                                cx.notify();
                                            }),
                                        )
                                        .child(
                                            canvas(
                                                move |bounds, _, _| {
                                                    star_bounds_cell.set(bounds);
                                                },
                                                |_, _, _, _| {},
                                            )
                                            .absolute()
                                            .inset_0(),
                                        )
                                        .children((1u8..=5).map(|star| {
                                            let active = self.filter_min_rating >= star;
                                            div()
                                                .w(px(15.5))
                                                .h_full()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(if active {
                                                    icons::icon(icons::STAR_FILLED, 12.5, ACCENT_STAR)
                                                } else {
                                                    icons::icon(icons::STAR_OUTLINE, 12.5, 0x7a7a88)
                                                })
                                        })),
                                ),
                        )
                        // Metadata / Quick Filter Dropdown
                        .child(
                            div()
                                .id("tb-meta-filter")
                                .relative()
                                .h(px(32.0))
                                .px(px(9.0))
                                .rounded_full()
                                .bg(if meta_pop || meta_filter_active {
                                    rgb(TB_PILL_ACTIVE)
                                } else {
                                    rgb(TB_PILL_BG)
                                })
                                .border_1()
                                .border_color(if meta_filter_active {
                                    rgb(ACCENT_ORANGE)
                                } else if meta_pop {
                                    rgb(ACCENT_BLUE)
                                } else {
                                    rgb(TB_PILL_BORDER)
                                })
                                .hover(|s| s.bg(rgb(TB_PILL_HOVER)))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .flex_shrink_0()
                                .tooltip(make_tooltip("Metadata & Quick Filters"))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.toolbar_popover =
                                        if app.toolbar_popover == ToolbarPopover::MetaFilter {
                                            ToolbarPopover::None
                                        } else {
                                            ToolbarPopover::MetaFilter
                                        };
                                    cx.notify();
                                }))
                                .child(
                                    canvas(
                                        move |bounds, _, _| {
                                            meta_bounds_cell.set(bounds);
                                        },
                                        |_, _, _, _| {},
                                    )
                                    .absolute()
                                    .inset_0(),
                                )
                                .child(icons::icon(
                                    icons::META_FILTER_CIRCLE,
                                    15.0,
                                    if meta_filter_active {
                                        ACCENT_ORANGE
                                    } else {
                                        TEXT_PRIMARY
                                    },
                                ))
                                .child(icons::icon(icons::CHEVRON_DOWN, 10.0, TEXT_SECONDARY)),
                        )
                        // Sort Direction Circle Button
                        .child(
                            div()
                                .id("btn-sort-dir")
                                .size(px(32.0))
                                .rounded_full()
                                .bg(rgb(TB_PILL_BG))
                                .border_1()
                                .border_color(rgb(TB_PILL_BORDER))
                                .hover(|s| s.bg(rgb(TB_PILL_HOVER)))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .flex_shrink_0()
                                .tooltip(make_tooltip("Reverse Sort Order (Shift+S)"))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.sort_ascending = !app.sort_ascending;
                                    app.save_workspace_settings();
                                    cx.notify();
                                }))
                                .child(icons::icon(
                                    if self.sort_ascending {
                                        icons::ARROW_UP
                                    } else {
                                        icons::ARROW_DOWN
                                    },
                                    14.0,
                                    TEXT_PRIMARY,
                                )),
                        )
                        // Sort Field Dropdown Capsule
                        .child(
                            div()
                                .id("btn-sort-field")
                                .relative()
                                .h(px(32.0))
                                .px(px(11.0))
                                .rounded_full()
                                .bg(if sort_pop || self.sort_field == SortField::Similarity {
                                    rgb(TB_PILL_ACTIVE)
                                } else {
                                    rgb(TB_PILL_BG)
                                })
                                .border_1()
                                .border_color(
                                    if sort_pop || self.sort_field == SortField::Similarity {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(TB_PILL_BORDER)
                                    },
                                )
                                .hover(|s| s.bg(rgb(TB_PILL_HOVER)))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .flex_shrink_0()
                                .tooltip(make_tooltip(format!("Sort by: {sort_display_label}")))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.toolbar_popover =
                                        if app.toolbar_popover == ToolbarPopover::SortField {
                                            ToolbarPopover::None
                                        } else {
                                            ToolbarPopover::SortField
                                        };
                                    cx.notify();
                                }))
                                .child(
                                    canvas(
                                        move |bounds, _, _| {
                                            sort_bounds_cell.set(bounds);
                                        },
                                        |_, _, _, _| {},
                                    )
                                    .absolute()
                                    .inset_0(),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .whitespace_nowrap()
                                        .child(sort_display_label),
                                )
                                .child(icons::icon(icons::CHEVRON_DOWN, 10.0, TEXT_SECONDARY)),
                        )
                    })
                    // Search Capsule (Organize only)
                    .when(show_full_browser_filters, |row| {
                        row.child(
                            div()
                                .id("tb-search-pill")
                                .h(px(32.0))
                                .w(px(164.0))
                                .px(px(10.0))
                                .rounded_full()
                                .bg(rgb(0x26262a))
                                .border_1()
                                .border_color(if search_focused {
                                    rgb(ACCENT_BLUE)
                                } else {
                                    rgb(TB_PILL_BORDER)
                                })
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .flex_shrink_0()
                                .cursor_text()
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.active_input = Some(InputFieldId::Search);
                                    app.toolbar_popover = ToolbarPopover::None;
                                    cx.notify();
                                }))
                                .child(icons::icon(
                                    icons::SEARCH,
                                    13.0,
                                    if search_focused {
                                        TEXT_PRIMARY
                                    } else {
                                        TEXT_MUTED
                                    },
                                ))
                                .child(
                                    div()
                                        .flex_1()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_xs()
                                        .text_color(if search_has_text || search_focused {
                                            rgb(TEXT_PRIMARY)
                                        } else {
                                            rgb(TEXT_MUTED)
                                        })
                                        .child(if !search_has_text && !search_focused {
                                            "Search".to_string()
                                        } else {
                                            self.search_input.display_with_caret(search_focused)
                                        }),
                                )
                                .when(search_has_text, |row| {
                                    row.child(
                                        div()
                                            .id("btn-clear-search")
                                            .size(px(16.0))
                                            .rounded_full()
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .tooltip(make_tooltip("Clear search"))
                                            .on_click(cx.listener(|app, _, _, cx| {
                                                app.search_input.clear();
                                                cx.notify();
                                            }))
                                            .child(icons::icon(icons::CLOSE_X, 10.0, TEXT_MUTED)),
                                    )
                                }),
                        )
                    })
                    // Conflict Recovery Pill (appears whenever unsaved edits were retained after a write conflict/failure)
                    .when(!self.conflict_store.is_empty(), |row| {
                        let count = self.conflict_store.total_count();
                        let photo_count = self.conflict_store.photos_with_conflicts().len();
                        row.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .flex_shrink_0()
                                .child(
                                    div()
                                        .id("tb-btn-conflict-review")
                                        .h(px(28.0))
                                        .px_2p5()
                                        .rounded_full()
                                        .bg(rgb(0x3b2612))
                                        .border_1()
                                        .border_color(rgb(ACCENT_ORANGE))
                                        .hover(|s| s.bg(rgb(0x4c3016)))
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(0xfdba74))
                                        .cursor_pointer()
                                        .tooltip(make_tooltip(
                                            "Review unsaved edits for a photo, optionally export a recovery file, retry, or discard them.",
                                        ))
                                        .on_click(cx.listener(|app, _, _, cx| {
                                            app.open_conflict_review(None, cx);
                                        }))
                                        .child(icons::icon(icons::ALERT_TRIANGLE, 11.5, ACCENT_ORANGE))
                                        .child(format!(
                                            "{count} Conflict{}",
                                            if photo_count == 1 && count == 1 { "" } else { "s" }
                                        )),
                                )
                                .child(
                                    div()
                                        .id("tb-btn-conflict-retry")
                                        .h(px(28.0))
                                        .px_2()
                                        .rounded_full()
                                        .bg(rgb(TB_PILL_BG))
                                        .border_1()
                                        .border_color(rgb(TB_PILL_BORDER))
                                        .hover(|s| s.bg(rgb(TB_PILL_HOVER)))
                                        .flex()
                                        .items_center()
                                        .text_xs()
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .cursor_pointer()
                                        .tooltip(make_tooltip("Retry all queued conflicted writes"))
                                        .on_click(cx.listener(|app, _, _, cx| {
                                            app.retry_all_conflicts(cx);
                                        }))
                                        .child("Retry"),
                                ),
                        )
                    })
                    // Settings Window Gear Button (Cmd/Ctrl+,)
                    .child(
                        div()
                            .id("tb-btn-settings")
                            .size(px(32.0))
                            .rounded_full()
                            .bg(rgb(TB_PILL_BG))
                            .border_1()
                            .border_color(rgb(TB_PILL_BORDER))
                            .hover(|s| s.bg(rgb(TB_PILL_HOVER)))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .flex_shrink_0()
                            .tooltip(make_tooltip("Settings & Template Editor (⌘,)"))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.toolbar_popover = ToolbarPopover::None;
                                app.open_settings_window(SettingsTab::General, cx);
                            }))
                            .child(icons::icon(icons::SETTINGS, 15.0, TEXT_PRIMARY)),
                    )
                    // Right Inspector Toggle Button (Cmd/Ctrl+I)
                    .when(show_right_inspector_toggle, |row| {
                        row.child(
                            div()
                                .id("tb-btn-inspector")
                                .size(px(32.0))
                                .rounded_full()
                                .bg(if self.show_inspector {
                                    rgb(TB_PILL_BG)
                                } else {
                                    rgb(0x252529)
                                })
                                .border_1()
                                .border_color(rgb(TB_PILL_BORDER))
                                .hover(|s| s.bg(rgb(TB_PILL_HOVER)))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .flex_shrink_0()
                                .tooltip(make_tooltip("Toggle Right Inspector (⌘I)"))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.show_inspector = !app.show_inspector;
                                    app.toolbar_popover = ToolbarPopover::None;
                                    app.save_workspace_settings();
                                    cx.notify();
                                }))
                                .child(icons::icon(
                                    icons::INSPECTOR_RIGHT,
                                    15.0,
                                    if self.show_inspector {
                                        TEXT_PRIMARY
                                    } else {
                                        TEXT_MUTED
                                    },
                                )),
                        )
                    }),
            )
    }

    pub(super) fn render_toolbar_popover(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if self.toolbar_popover == ToolbarPopover::None {
            return None;
        }

        let pop_item = |id: &'static str,
                        label: String,
                        shortcut: &'static str,
                        checked: bool,
                        handler: Box<dyn Fn(&mut PhotoApp, &mut Window, &mut Context<PhotoApp>)>| {
            div()
                .id(id)
                .w_full()
                .px_2p5()
                .py(px(5.0))
                .rounded_sm()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .text_xs()
                .cursor_pointer()
                .hover(|s| s.bg(rgb(ACCENT_BLUE)).text_color(rgb(0xffffff)))
                .text_color(rgb(TEXT_PRIMARY))
                .on_click(cx.listener(move |app, _, window, cx| {
                    app.toolbar_popover = ToolbarPopover::None;
                    handler(app, window, cx);
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .w(px(12.0))
                                .text_color(rgb(ACCENT_BLUE))
                                .child(if checked { "✓" } else { "" }),
                        )
                        .child(label),
                )
                .when(!shortcut.is_empty(), |row| {
                    row.child(div().text_color(rgb(TEXT_MUTED)).child(shortcut))
                })
        };

        let pop_sep = || div().h(px(1.0)).w_full().my_1().bg(rgb(BORDER_SUBTLE));

        let (trigger_bounds, width_f, content) = match self.toolbar_popover {
            ToolbarPopover::None
            | ToolbarPopover::PlanningMonth
            | ToolbarPopover::PlanningYear
            | ToolbarPopover::PlanningCalendarDay => return None,
            ToolbarPopover::Framing => (
                self.framing_btn_bounds.get(),
                232.0_f32,
                div()
                    .flex()
                    .flex_col()
                    .child(pop_item(
                        "pop-f-fit",
                        "Fit to Aspect Ratio".to_string(),
                        "",
                        !self.thumb_fill,
                        Box::new(|app, _, cx| {
                            app.thumb_fill = false;
                            app.save_workspace_settings();
                            cx.notify();
                        }),
                    ))
                    .child(pop_item(
                        "pop-f-fill",
                        "Fill Thumbnail Frame".to_string(),
                        "",
                        self.thumb_fill,
                        Box::new(|app, _, cx| {
                            app.thumb_fill = true;
                            app.save_workspace_settings();
                            cx.notify();
                        }),
                    ))
                    .child(pop_item(
                        "pop-f-proprows",
                        "Proportional Rows Layout".to_string(),
                        "",
                        self.browser_proportional_rows,
                        Box::new(|app, _, cx| {
                            app.browser_proportional_rows = !app.browser_proportional_rows;
                            app.save_workspace_settings();
                            cx.notify();
                        }),
                    ))
                    .child(pop_sep())
                    .child(pop_item(
                        "pop-f-name",
                        "Show Filenames".to_string(),
                        "",
                        self.show_filename,
                        Box::new(|app, _, cx| {
                            app.show_filename = !app.show_filename;
                            app.save_workspace_settings();
                            cx.notify();
                        }),
                    ))
                    .child(pop_item(
                        "pop-f-color-border",
                        "Color Label Borders".to_string(),
                        "",
                        self.thumb_color_border,
                        Box::new(|app, _, cx| {
                            app.thumb_color_border = !app.thumb_color_border;
                            app.save_workspace_settings();
                            cx.notify();
                        }),
                    ))
                    .child(pop_item(
                        "pop-f-compact-stars",
                        "Compact Star Badges".to_string(),
                        "",
                        self.thumb_compact_stars,
                        Box::new(|app, _, cx| {
                            app.thumb_compact_stars = !app.thumb_compact_stars;
                            app.save_workspace_settings();
                            cx.notify();
                        }),
                    ))
                    .child(pop_item(
                        "pop-f-ext",
                        "Show Format Badges".to_string(),
                        "",
                        self.show_format_badge,
                        Box::new(|app, _, cx| {
                            app.show_format_badge = !app.show_format_badge;
                            app.save_workspace_settings();
                            cx.notify();
                        }),
                    ))
                    .child(pop_item(
                        "pop-f-subfolders",
                        "Always Show Sub-folders".to_string(),
                        "",
                        self.browser_always_show_subfolders,
                        Box::new(|app, _, cx| {
                            app.browser_always_show_subfolders = !app.browser_always_show_subfolders;
                            app.save_workspace_settings();
                            cx.notify();
                        }),
                    ))
                    .child(pop_item(
                        "pop-f-pair",
                        "Stack RAW+JPEG Pairs".to_string(),
                        "",
                        self.pair_raw_jpeg,
                        Box::new(|app, window, cx| {
                            app.pair_raw_jpeg = !app.pair_raw_jpeg;
                            app.save_workspace_settings();
                            app.prune_selection_to_visible(window);
                            app.status_message = if app.pair_raw_jpeg {
                                "RAW+JPEG Pair Stacking ON (ratings/metadata/trash sync to both)"
                                    .to_string()
                            } else {
                                "RAW+JPEG Pair Stacking OFF".to_string()
                            };
                            cx.notify();
                        }),
                    ))
                    .child(pop_item(
                        "pop-f-autosave",
                        "Auto-Save Dirty Metadata".to_string(),
                        "",
                        self.auto_save_metadata,
                        Box::new(|app, _, cx| {
                            app.auto_save_metadata = !app.auto_save_metadata;
                            app.save_workspace_settings();
                            cx.notify();
                        }),
                    ))
                    .child(pop_sep())
                    .child(pop_item(
                        "pop-f-faces",
                        "Show Face Strip".to_string(),
                        "F",
                        self.show_face_bar,
                        Box::new(|app, _, cx| {
                            app.show_face_bar = !app.show_face_bar;
                            app.save_workspace_settings();
                            cx.notify();
                        }),
                    ))
                    .child(pop_item(
                        "pop-f-auto",
                        "Auto-Advance on Rating".to_string(),
                        "⇧A",
                        self.auto_advance,
                        Box::new(|app, _, cx| {
                            app.auto_advance = !app.auto_advance;
                            app.save_workspace_settings();
                            cx.notify();
                        }),
                    ))
                    .child(pop_sep())
                    .child(pop_item(
                        "pop-f-insp",
                        "Show Right Inspector".to_string(),
                        "I",
                        self.show_inspector,
                        Box::new(|app, _, cx| {
                            app.show_inspector = !app.show_inspector;
                            app.save_workspace_settings();
                            cx.notify();
                        }),
                    ))
                    .child(pop_item(
                        "pop-f-scopes",
                        "Show Sidebar Scopes & EXIF".to_string(),
                        "",
                        self.show_sidebar_scopes,
                        Box::new(|app, window, cx| {
                            app.show_sidebar_scopes = !app.show_sidebar_scopes;
                            app.save_workspace_settings();
                            if app.show_sidebar_scopes {
                                app.refresh_scope_from_selection(window);
                            }
                            cx.notify();
                        }),
                    )),
            ),
            ToolbarPopover::MetaFilter => (
                self.meta_filter_btn_bounds.get(),
                268.0_f32,
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .children(QuickFilter::ALL.into_iter().map(|qf| {
                        let active = self.quick_filter == qf;
                        div()
                            .id(ElementId::Name(SharedString::from(format!("pop-qf-{qf:?}"))))
                            .w_full()
                            .px_2p5()
                            .py(px(4.5))
                            .rounded_sm()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .text_xs()
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(ACCENT_BLUE)).text_color(rgb(0xffffff)))
                            .text_color(rgb(TEXT_PRIMARY))
                            .on_click(cx.listener(move |app, _, window, cx| {
                                app.quick_filter = qf;
                                app.prune_selection_to_visible(window);
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .w(px(12.0))
                                    .text_color(rgb(ACCENT_BLUE))
                                    .child(if active { "✓" } else { "" }),
                            )
                            .child(qf.label())
                    }))
                    .child(pop_sep())
                    // Person Shown tri-state row
                    .child(
                        div()
                            .px_2()
                            .py(px(2.0))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(rgb(TEXT_MUTED))
                                    .child("Person Shown"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(2.0))
                                    .children(PersonShownFilter::ALL.into_iter().map(|pf| {
                                        let active = self.filter_person_shown == pf;
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "pop-pf-{pf:?}"
                                            ))))
                                            .px_1p5()
                                            .py(px(1.5))
                                            .rounded_sm()
                                            .bg(if active {
                                                rgb(ACCENT_BLUE)
                                            } else {
                                                rgb(BG_CARD)
                                            })
                                            .text_size(px(10.0))
                                            .text_color(if active {
                                                rgb(0xffffff)
                                            } else {
                                                rgb(TEXT_SECONDARY)
                                            })
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |app, _, window, cx| {
                                                app.filter_person_shown = pf;
                                                app.prune_selection_to_visible(window);
                                                cx.notify();
                                            }))
                                            .child(pf.label())
                                    })),
                            ),
                    )
                    // Required Metadata tri-state row
                    .child(
                        div()
                            .px_2()
                            .py(px(2.0))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(rgb(TEXT_MUTED))
                                    .child("Required"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(2.0))
                                    .children(RequiredMetadataFilter::ALL.into_iter().map(|rf| {
                                        let active = self.filter_required_meta == rf;
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "pop-rf-{rf:?}"
                                            ))))
                                            .px_1p5()
                                            .py(px(1.5))
                                            .rounded_sm()
                                            .bg(if active {
                                                rgb(ACCENT_BLUE)
                                            } else {
                                                rgb(BG_CARD)
                                            })
                                            .text_size(px(10.0))
                                            .text_color(if active {
                                                rgb(0xffffff)
                                            } else {
                                                rgb(TEXT_SECONDARY)
                                            })
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |app, _, window, cx| {
                                                app.filter_required_meta = rf;
                                                app.prune_selection_to_visible(window);
                                                cx.notify();
                                            }))
                                            .child(rf.label())
                                    })),
                            ),
                    )
                    // Specific Missing Fields multi-select chips
                    .child(
                        div()
                            .px_2()
                            .pt(px(3.0))
                            .pb(px(2.0))
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(rgb(TEXT_MUTED))
                                    .child("Missing Specific Field(s):"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(3.0))
                                    .children(MissingFieldKind::ALL.into_iter().map(|mf| {
                                        let active = self.filter_missing_fields.contains(&mf);
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "pop-mf-{mf:?}"
                                            ))))
                                            .px_1p5()
                                            .py(px(1.5))
                                            .rounded_sm()
                                            .bg(if active {
                                                rgb(0x3a2512)
                                            } else {
                                                rgb(BG_CARD)
                                            })
                                            .border_1()
                                            .border_color(if active {
                                                rgb(ACCENT_ORANGE)
                                            } else {
                                                rgb(BORDER_SUBTLE)
                                            })
                                            .text_size(px(10.0))
                                            .text_color(if active {
                                                rgb(0xfdba74)
                                            } else {
                                                rgb(TEXT_SECONDARY)
                                            })
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |app, _, window, cx| {
                                                if !app.filter_missing_fields.remove(&mf) {
                                                    app.filter_missing_fields.insert(mf);
                                                }
                                                app.prune_selection_to_visible(window);
                                                cx.notify();
                                            }))
                                            .child(mf.label())
                                    })),
                            ),
                    )
                    .child(pop_sep())
                    .child(pop_item(
                        "pop-qf-clear",
                        "Clear All Filters".to_string(),
                        "⌥X",
                        false,
                        Box::new(|app, _, cx| {
                            app.clear_all_filters(cx);
                        }),
                    )),
            ),
            ToolbarPopover::SortField => (
                self.sort_field_btn_bounds.get(),
                206.0_f32,
                div()
                    .flex()
                    .flex_col()
                    .children(SortField::ALL.into_iter().map(|sf| {
                        let active = self.sort_field == sf;
                        div()
                            .id(ElementId::Name(SharedString::from(format!("pop-sf-{sf:?}"))))
                            .w_full()
                            .px_2p5()
                            .py(px(5.0))
                            .rounded_sm()
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_xs()
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(ACCENT_BLUE)).text_color(rgb(0xffffff)))
                            .text_color(rgb(TEXT_PRIMARY))
                            .on_click(cx.listener(move |app, _, window, cx| {
                                app.toolbar_popover = ToolbarPopover::None;
                                if sf == SortField::Similarity {
                                    app.activate_similarity_sort(window, cx);
                                } else {
                                    app.sort_field = sf;
                                    app.save_workspace_settings();
                                    app.status_message = format!("Sorted by {}", sf.label());
                                    cx.notify();
                                }
                            }))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .w(px(12.0))
                                            .text_color(rgb(ACCENT_BLUE))
                                            .child(if active { "✓" } else { "" }),
                                    )
                                    .child(sf.label()),
                            )
                            .when(sf == SortField::Similarity, |row| {
                                row.child(div().text_color(rgb(TEXT_MUTED)).child("⇧V"))
                            })
                    })),
            ),
            ToolbarPopover::EditAddLayer => (
                self.edit_add_layer_btn_bounds.get(),
                220.0_f32,
                div()
                    .flex()
                    .flex_col()
                    .child(pop_item(
                        "pop-layer-radial",
                        "Radial Gradient Mask".to_string(),
                        "",
                        false,
                        Box::new(|app, window, cx| {
                            app.add_mask_layer(MaskKind::Radial, false, window, cx);
                        }),
                    ))
                    .child(pop_item(
                        "pop-layer-linear",
                        "Linear Gradient Mask".to_string(),
                        "",
                        false,
                        Box::new(|app, window, cx| {
                            app.add_mask_layer(MaskKind::Linear, false, window, cx);
                        }),
                    ))
                    .child(pop_item(
                        "pop-layer-brush",
                        "Brush Mask".to_string(),
                        "",
                        false,
                        Box::new(|app, window, cx| {
                            app.add_mask_layer(MaskKind::Brush, false, window, cx);
                        }),
                    ))
                    .child(pop_item(
                        "pop-layer-box",
                        "Rectangle / Box Mask".to_string(),
                        "",
                        false,
                        Box::new(|app, window, cx| {
                            app.add_mask_layer(MaskKind::Box, false, window, cx);
                        }),
                    ))
                    .child(pop_sep())
                    .child(pop_item(
                        "pop-layer-ai-subject",
                        "Subject Mask (AI)".to_string(),
                        "",
                        false,
                        Box::new(|app, window, cx| {
                            app.add_ai_mask_layer(
                                crate::ai_masking::AiMaskTarget::Subject,
                                window,
                                cx,
                            );
                        }),
                    ))
                    .child(pop_item(
                        "pop-layer-ai-sky",
                        "Sky Mask (AI)".to_string(),
                        "",
                        false,
                        Box::new(|app, window, cx| {
                            app.add_ai_mask_layer(
                                crate::ai_masking::AiMaskTarget::Sky,
                                window,
                                cx,
                            );
                        }),
                    ))
                    .child(pop_item(
                        "pop-layer-ai-background",
                        "Background Mask (AI)".to_string(),
                        "",
                        false,
                        Box::new(|app, window, cx| {
                            app.add_ai_mask_layer(
                                crate::ai_masking::AiMaskTarget::Background,
                                window,
                                cx,
                            );
                        }),
                    ))
                    .child(pop_item(
                        "pop-layer-ai-object",
                        "Object Mask (Click / Drag Box)".to_string(),
                        "",
                        false,
                        Box::new(|app, window, cx| {
                            app.add_ai_mask_layer(
                                crate::ai_masking::AiMaskTarget::Object,
                                window,
                                cx,
                            );
                        }),
                    ))
                    .child(pop_item(
                        "pop-layer-ai-person",
                        "Person Mask (AI)".to_string(),
                        "",
                        false,
                        Box::new(|app, window, cx| {
                            app.add_ai_mask_layer(
                                crate::ai_masking::AiMaskTarget::Person,
                                window,
                                cx,
                            );
                        }),
                    ))
                    .child(pop_sep())
                    .child(pop_item(
                        "pop-layer-global",
                        "Extra Global Layer".to_string(),
                        "",
                        false,
                        Box::new(|app, window, cx| {
                            app.add_mask_layer(MaskKind::Global, false, window, cx);
                        }),
                    ))
                    .child(pop_item(
                        "pop-layer-lut",
                        ".cube 3D / 1D LUT Layer".to_string(),
                        "",
                        false,
                        Box::new(|app, window, cx| {
                            app.add_mask_layer(MaskKind::Lut, false, window, cx);
                        }),
                    ))
                    .child(pop_sep())
                    .child(pop_item(
                        "pop-layer-faces",
                        "Face Anonymizer Layer".to_string(),
                        "",
                        false,
                        Box::new(|app, window, cx| {
                            app.add_face_anonymizer_layer(window, cx);
                        }),
                    ))
                    .child(pop_item(
                        "pop-layer-anon-brush",
                        "Anonymizer Brush Layer".to_string(),
                        "",
                        false,
                        Box::new(|app, window, cx| {
                            app.add_mask_layer(MaskKind::Brush, true, window, cx);
                        }),
                    )),
            ),
            ToolbarPopover::EditTools => (
                self.edit_tools_btn_bounds.get(),
                238.0_f32,
                div()
                    .flex()
                    .flex_col()
                    .child(pop_item(
                        "pop-et-split",
                        "Split Before / After".to_string(),
                        "",
                        self.show_before_split,
                        Box::new(|app, window, cx| {
                            app.show_before_split = !app.show_before_split;
                            if app.show_before_split {
                                app.show_before = false;
                            }
                            app.reprocess_preview(window, cx);
                        }),
                    ))
                    .child(pop_item(
                        "pop-et-clip",
                        "Highlight & Shadow Clipping".to_string(),
                        "J",
                        self.show_clipping_overlay,
                        Box::new(|app, window, cx| {
                            app.show_clipping_overlay = !app.show_clipping_overlay;
                            app.reprocess_preview(window, cx);
                        }),
                    ))
                    .child(pop_item(
                        "pop-et-hdr-map",
                        "HDR Stop Bands Map".to_string(),
                        "H",
                        self.hdr_visualize_headroom,
                        Box::new(|app, window, cx| {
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
                        }),
                    ))
                    .child(pop_item(
                        "pop-et-gamut",
                        format!("Gamut Proof: {}", self.gamut_proof_target.label()),
                        "",
                        self.gamut_proof_target != GamutProofTarget::Off,
                        Box::new(|app, window, cx| {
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
                        }),
                    ))
                    .child(pop_sep())
                    .child(pop_item(
                        "pop-et-selpaste",
                        "Selective Copy / Paste".to_string(),
                        "",
                        self.show_selective_paste_panel,
                        Box::new(|app, _, cx| {
                            app.show_selective_paste_panel = !app.show_selective_paste_panel;
                            cx.notify();
                        }),
                    )),
            ),
            ToolbarPopover::AnalysisChannel => (
                self.analysis_channel_btn_bounds.get(),
                156.0_f32,
                div()
                    .flex()
                    .flex_col()
                    .children(AnalysisPixelChannel::ALL.into_iter().map(|ch| {
                        let active = self.analysis_channel == ch;
                        pop_item(
                            match ch {
                                AnalysisPixelChannel::Rgb => "pop-anch-rgb",
                                AnalysisPixelChannel::Red => "pop-anch-r",
                                AnalysisPixelChannel::Green => "pop-anch-g",
                                AnalysisPixelChannel::Blue => "pop-anch-b",
                                AnalysisPixelChannel::Luma => "pop-anch-y",
                            },
                            ch.label().to_string(),
                            "",
                            active,
                            Box::new(move |app, window, cx| {
                                app.analysis_channel = ch;
                                app.refresh_analysis_render(window);
                                cx.notify();
                            }),
                        )
                    })),
            ),
            ToolbarPopover::AnalysisView => (
                self.analysis_view_btn_bounds.get(),
                192.0_f32,
                div()
                    .flex()
                    .flex_col()
                    .children(AnalysisPixelViewMode::ALL.into_iter().map(|vm| {
                        let active = self.analysis_view_mode == vm;
                        pop_item(
                            match vm {
                                AnalysisPixelViewMode::Normal => "pop-anvm-norm",
                                AnalysisPixelViewMode::ErrorLevel => "pop-anvm-ela",
                                AnalysisPixelViewMode::EdgeSobel => "pop-anvm-edge",
                                AnalysisPixelViewMode::NoiseResidual => "pop-anvm-noise",
                                AnalysisPixelViewMode::LevelSweep => "pop-anvm-sweep",
                                AnalysisPixelViewMode::FalseColor => "pop-anvm-ire",
                                AnalysisPixelViewMode::CloneDetection => "pop-anvm-clone",
                            },
                            vm.label().to_string(),
                            "",
                            active,
                            Box::new(move |app, window, cx| {
                                app.analysis_view_mode = vm;
                                app.refresh_analysis_render(window);
                                cx.notify();
                            }),
                        )
                    })),
            ),
            ToolbarPopover::PlanningColor => (
                self.planning_color_btn_bounds.get(),
                156.0_f32,
                div()
                    .flex()
                    .flex_col()
                    .children(MissionColorPreset::ALL.into_iter().map(|preset| {
                        let active = self
                            .planning_selected_mission_id
                            .as_deref()
                            .and_then(|id| self.mission_store.mission(id))
                            .is_some_and(|m| m.color_hex.eq_ignore_ascii_case(preset.hex()));
                        div()
                            .id(ElementId::Name(SharedString::from(format!(
                                "pop-mcol-{preset:?}"
                            ))))
                            .w_full()
                            .px_2p5()
                            .py(px(5.0))
                            .rounded_sm()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .text_xs()
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(ACCENT_BLUE)).text_color(rgb(0xffffff)))
                            .text_color(rgb(TEXT_PRIMARY))
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.toolbar_popover = ToolbarPopover::None;
                                if let Some(mid) = app.planning_selected_mission_id.clone()
                                    && let Some(m) = app.mission_store.mission_mut(&mid)
                                {
                                    m.color_hex = preset.hex().to_string();
                                    save_mission_store(&app.mission_store);
                                }
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .size(px(10.0))
                                            .rounded_full()
                                            .bg(rgb(preset.rgb())),
                                    )
                                    .child(preset.label()),
                            )
                            .when(active, |r| {
                                r.child(div().text_color(rgb(ACCENT_BLUE)).child("✓"))
                            })
                    })),
            ),
            ToolbarPopover::PlanningTemplate => (
                self.planning_template_btn_bounds.get(),
                238.0_f32,
                div()
                    .flex()
                    .flex_col()
                    .when(self.templates.is_empty(), |col| {
                        col.child(
                            div()
                                .px_2()
                                .py_2()
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
                                .child("No metadata templates saved yet"),
                        )
                    })
                    .children(self.templates.iter().enumerate().map(|(ti, tpl)| {
                        let tname = tpl.name.clone();
                        div()
                            .id(ElementId::Name(SharedString::from(format!(
                                "pop-ptpl-{ti}"
                            ))))
                            .w_full()
                            .px_2p5()
                            .py(px(5.0))
                            .rounded_sm()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .text_xs()
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(ACCENT_BLUE)).text_color(rgb(0xffffff)))
                            .text_color(rgb(TEXT_PRIMARY))
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.toolbar_popover = ToolbarPopover::None;
                                if let Some(mid) = app.planning_selected_mission_id.clone()
                                    && let Some(tpl) = app.templates.get(ti).cloned()
                                    && let Some(m) = app.mission_store.mission_mut(&mid)
                                {
                                    apply_template_to_mission(m, &tpl);
                                    save_mission_store(&app.mission_store);
                                    app.sync_mission_editor_buffers();
                                    app.status_message = format!(
                                        "Applied template '{}' to mission",
                                        tpl.name
                                    );
                                }
                                cx.notify();
                            }))
                            .child(tname)
                            .when_some(tpl.shortcut_slot, |r, slot| {
                                r.child(
                                    div()
                                        .text_size(px(10.0))
                                        .text_color(rgb(TEXT_MUTED))
                                        .child(format!("⌃{slot}")),
                                )
                            })
                    })),
            ),
            ToolbarPopover::AnalysisVerify => {
                let coords = self
                    .analysis_probed_coord
                    .or_else(|| self.primary_photo_gps().map(|(a, b, _)| (a, b)));
                (
                    self.analysis_verify_btn_bounds.get(),
                    236.0_f32,
                    div()
                        .flex()
                        .flex_col()
                        .child(pop_item(
                            "pop-ver-c2pa",
                            "Content Credentials Verify".to_string(),
                            "↗",
                            false,
                            Box::new(|app, _, cx| {
                                app.open_external_url("https://verify.contentauthenticity.org/", cx);
                            }),
                        ))
                        .child(pop_item(
                            "pop-ver-meta",
                            "Meta Content Seal".to_string(),
                            "↗",
                            false,
                            Box::new(|app, _, cx| {
                                app.open_external_url("https://www.meta.ai/identification/", cx);
                            }),
                        ))
                        .child(pop_item(
                            "pop-ver-synthid",
                            "Google SynthID Detector".to_string(),
                            "↗",
                            false,
                            Box::new(|app, _, cx| {
                                app.open_external_url("https://deepmind.google/technologies/synthid/", cx);
                            }),
                        ))
                        .child(pop_item(
                            "pop-ver-whisperer",
                            "ImageWhisperer Forensic".to_string(),
                            "↗",
                            false,
                            Box::new(|app, _, cx| {
                                app.open_external_url("https://imagewhisperer.org/", cx);
                            }),
                        ))
                        .when_some(coords, |col, (lat, lon)| {
                            let osm_url = format!(
                                "https://www.openstreetmap.org/?mlat={lat:.6}&mlon={lon:.6}#map=16/{lat:.6}/{lon:.6}"
                            );
                            let gmaps_url = format!(
                                "https://www.google.com/maps/search/?api=1&query={lat:.6},{lon:.6}"
                            );
                            col.child(pop_sep())
                                .child(pop_item(
                                    "pop-ver-osm",
                                    "Open GPS in OpenStreetMap".to_string(),
                                    "↗",
                                    false,
                                    Box::new(move |app, _, cx| {
                                        app.open_external_url(&osm_url, cx);
                                    }),
                                ))
                                .child(pop_item(
                                    "pop-ver-gmaps",
                                    "Open GPS in Google Maps".to_string(),
                                    "↗",
                                    false,
                                    Box::new(move |app, _, cx| {
                                        app.open_external_url(&gmaps_url, cx);
                                    }),
                                ))
                        }),
                )
            }
            ToolbarPopover::InspectorTools => (
                self.inspector_tools_btn_bounds.get(),
                238.0_f32,
                div()
                    .flex()
                    .flex_col()
                    .child(pop_item(
                        "pop-insp-tpl",
                        "Templates & Preprogramming…".to_string(),
                        "⇧⌘T",
                        false,
                        Box::new(|app, _, cx| {
                            app.open_settings_window(SettingsTab::Templates, cx);
                        }),
                    ))
                    .child(pop_item(
                        "pop-insp-kw",
                        "Structured Keywords".to_string(),
                        "⇧K",
                        self.active_drawer == ActiveDrawer::Keywords,
                        Box::new(|app, _, cx| {
                            app.active_drawer = if app.active_drawer == ActiveDrawer::Keywords {
                                ActiveDrawer::None
                            } else {
                                ActiveDrawer::Keywords
                            };
                            cx.notify();
                        }),
                    ))
                    .child(pop_item(
                        "pop-insp-import",
                        "Structured Metadata Import…".to_string(),
                        "",
                        false,
                        Box::new(|app, _, cx| {
                            app.open_settings_window(SettingsTab::StructuredImport, cx);
                        }),
                    ))
                    .child(pop_item(
                        "pop-insp-tools",
                        "Find & Replace / Shift Time".to_string(),
                        "⇧⌘H",
                        self.active_drawer == ActiveDrawer::MetadataTools,
                        Box::new(|app, _, cx| {
                            app.active_drawer =
                                if app.active_drawer == ActiveDrawer::MetadataTools {
                                    ActiveDrawer::None
                                } else {
                                    ActiveDrawer::MetadataTools
                                };
                            cx.notify();
                        }),
                    ))
                    .child(pop_sep())
                    .child(pop_item(
                        "pop-insp-revert",
                        "Revert Unsaved Edits".to_string(),
                        "",
                        false,
                        Box::new(|app, _, cx| {
                            app.sync_form_from_selection();
                            cx.notify();
                        }),
                    )),
            ),
        };

        let trigger_x: f32 = trigger_bounds.origin.x.into();
        let trigger_y: f32 = trigger_bounds.origin.y.into();
        let trigger_w: f32 = trigger_bounds.size.width.into();
        let trigger_h: f32 = trigger_bounds.size.height.into();
        let align_left = matches!(
            self.toolbar_popover,
            ToolbarPopover::AnalysisChannel
                | ToolbarPopover::AnalysisView
                | ToolbarPopover::AnalysisVerify
                | ToolbarPopover::PlanningColor
                | ToolbarPopover::PlanningTemplate
        );
        let left_offset = if align_left {
            trigger_x.max(8.0)
        } else {
            (trigger_x + trigger_w - width_f).max(8.0)
        };
        let top_offset = if trigger_y > 1.0 && trigger_h > 1.0 {
            (trigger_y + trigger_h + 4.0).max(54.0)
        } else {
            54.0
        };

        Some(
            div()
                .id("toolbar-popover-backdrop")
                .absolute()
                .inset_0()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|app, _, _, cx| {
                        app.toolbar_popover = ToolbarPopover::None;
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .id("toolbar-popover-card")
                        .absolute()
                        .top(px(top_offset))
                        .left(px(left_offset))
                        .w(px(width_f))
                        .p_1p5()
                        .rounded_lg()
                        .bg(rgb(0x26262b))
                        .border_1()
                        .border_color(rgb(0x45454f))
                        .shadow_lg()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .child(content),
                ),
        )
    }

    // -------------------------------------------------------------------------

    /// Right-click context menu on open Organize tabs (PR #156: Show in Sidebar, Reveal in Finder, Close Tab).
    pub(super) fn render_tab_context_menu(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let (tab_idx, pos) = self.tab_context_menu?;
        let dir = self.browser_tabs.get(tab_idx)?.clone();
        let dir_finder = dir.clone();

        Some(
            div()
                .id("tab-context-menu-backdrop")
                .absolute()
                .inset_0()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|app, _, _, cx| {
                        app.tab_context_menu = None;
                        cx.notify();
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|app, _, _, cx| {
                        app.tab_context_menu = None;
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .id("tab-context-menu-panel")
                        .absolute()
                        .left(pos.x)
                        .top(pos.y)
                        .w(px(196.0))
                        .p_1()
                        .rounded_md()
                        .bg(rgb(0x232329))
                        .border_1()
                        .border_color(rgb(0x3a3a44))
                        .shadow_lg()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .id("tab-ctx-show-sidebar")
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .text_xs()
                                .text_color(rgb(TEXT_PRIMARY))
                                .hover(|s| s.bg(rgb(ACCENT_BLUE)))
                                .cursor_pointer()
                                .on_click(cx.listener(move |app, _, window, cx| {
                                    app.show_tab_in_sidebar(tab_idx, window, cx);
                                }))
                                .child("Show in Sidebar"),
                        )
                        .child(
                            div()
                                .id("tab-ctx-reveal-finder")
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .text_xs()
                                .text_color(rgb(TEXT_PRIMARY))
                                .hover(|s| s.bg(rgb(ACCENT_BLUE)))
                                .cursor_pointer()
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    app.reveal_folder_in_finder(&dir_finder, cx);
                                }))
                                .child("Reveal in Finder"),
                        )
                        .child(div().h(px(1.0)).my(px(2.0)).bg(rgb(0x35353f)))
                        .child(
                            div()
                                .id("tab-ctx-close")
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .text_xs()
                                .text_color(rgb(0xfca5a5))
                                .hover(|s| s.bg(rgb(0x4c1d24)))
                                .cursor_pointer()
                                .on_click(cx.listener(move |app, _, window, cx| {
                                    app.close_browser_tab(tab_idx, window, cx);
                                }))
                                .child("Close Tab"),
                        ),
                ),
        )
    }

    pub(super) fn render_context_menu(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let menu = self.context_menu?;
        let sel_count = self.selected_indices.len().max(1);
        let idx = menu.photo_index;
        let header_title = if sel_count > 1 {
            format!("{sel_count} photos selected")
        } else {
            self.photos
                .get(idx)
                .map(|e| e.file_name.clone())
                .unwrap_or_else(|| "Photo".to_string())
        };
        let cur_rating = self
            .photos
            .get(idx)
            .and_then(|e| self.metadata_map.get(&e.path))
            .map(|m| m.rating)
            .unwrap_or(0);
        let cur_color = self
            .photos
            .get(idx)
            .and_then(|e| self.metadata_map.get(&e.path))
            .map(|m| m.color_label)
            .unwrap_or(ColorLabel::None);

        #[cfg(target_os = "macos")]
        let reveal_label = "Reveal in Finder";
        #[cfg(not(target_os = "macos"))]
        let reveal_label = "Show in File Manager";

        let copy_path_label = if sel_count > 1 {
            format!("Copy Image Paths ({sel_count})")
        } else {
            "Copy Image Path".to_string()
        };
        let copy_name_label = if sel_count > 1 {
            format!("Copy Filenames ({sel_count})")
        } else {
            "Copy Filename".to_string()
        };

        let sep = || div().my_1().h(px(1.0)).w_full().bg(rgb(BORDER_SUBTLE));

        let menu_row = |id: &'static str,
                        label: String,
                        shortcut: &str,
                        danger: bool| {
            div()
                .id(id)
                .px_2p5()
                .py_1()
                .rounded_sm()
                .cursor_pointer()
                .hover(|s| {
                    s.bg(if danger {
                        rgb(0x4c1d24)
                    } else {
                        rgb(ACCENT_BLUE)
                    })
                })
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .text_xs()
                .child(
                    div()
                        .text_color(if danger {
                            rgb(0xfca5a5)
                        } else {
                            rgb(TEXT_PRIMARY)
                        })
                        .child(label),
                )
                .when(!shortcut.is_empty(), |row| {
                    row.child(div().text_color(rgb(TEXT_MUTED)).child(shortcut.to_string()))
                })
        };

        Some(
            div()
                .id("photo-ctx-backdrop")
                .absolute()
                .inset_0()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|app, _, _, cx| {
                        app.context_menu = None;
                        cx.notify();
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|app, _, _, cx| {
                        app.context_menu = None;
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .id("photo-ctx-panel")
                        .absolute()
                        .left(px(menu.x))
                        .top(px(menu.y))
                        .w(px(248.0))
                        .p_1p5()
                        .rounded_md()
                        .bg(rgb(0x222227))
                        .border_1()
                        .border_color(rgb(0x454552))
                        .shadow_lg()
                        .flex()
                        .flex_col()
                        .gap(px(1.0))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .on_mouse_down(MouseButton::Right, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        // Header
                        .child(
                            div()
                                .px_2p5()
                                .py_1()
                                .text_xs()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(TEXT_SECONDARY))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .child(header_title),
                        )
                        .child(sep())
                        // File paths & OS integration (front and center!)
                        .child(menu_row("ctx-copy-path", copy_path_label, "⌘⌥C", false).on_click(
                            cx.listener(|app, _, _, cx| {
                                app.context_menu = None;
                                app.copy_selected_image_paths(false, cx);
                            }),
                        ))
                        .child(menu_row("ctx-copy-name", copy_name_label, "", false).on_click(
                            cx.listener(|app, _, _, cx| {
                                app.context_menu = None;
                                app.copy_selected_image_paths(true, cx);
                            }),
                        ))
                        .child(
                            menu_row("ctx-reveal", reveal_label.to_string(), "", false).on_click(
                                cx.listener(|app, _, _, cx| {
                                    app.context_menu = None;
                                    app.reveal_selected_in_file_manager(cx);
                                }),
                            ),
                        )
                        .child(
                            menu_row(
                                "ctx-open-external",
                                "Open in Default App".to_string(),
                                "",
                                false,
                            )
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.context_menu = None;
                                app.open_selected_in_default_app(cx);
                            })),
                        )
                        .child(sep())
                        // Views & similarity
                        .child(
                            menu_row("ctx-loupe", "Open in Loupe".to_string(), "Space", false)
                                .on_click(cx.listener(move |app, _, window, cx| {
                                    app.context_menu = None;
                                    app.open_in_loupe(idx, window, cx);
                                })),
                        )
                        .child(
                            menu_row("ctx-edit", "Edit Photo".to_string(), "⌘E", false).on_click(
                                cx.listener(move |app, _, window, cx| {
                                    app.context_menu = None;
                                    app.reset_zoom_pan();
                                    app.open_in_editor(idx, window, cx);
                                }),
                            ),
                        )
                        .child(
                            menu_row(
                                "ctx-compare",
                                "Compare Side-by-Side".to_string(),
                                "C",
                                false,
                            )
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.context_menu = None;
                                app.open_in_compare(window, cx);
                            })),
                        )
                        .child(
                            menu_row(
                                "ctx-similar",
                                "Sort by Visual Similarity".to_string(),
                                "⇧V",
                                false,
                            )
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.context_menu = None;
                                app.activate_similarity_sort(window, cx);
                            })),
                        )
                        .child(sep())
                        // Quick Rating & Color Label bar
                        .child(
                            div()
                                .px_2()
                                .py_1()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .child(
                                            div()
                                                .id("ctx-rate-0")
                                                .px_1()
                                                .rounded_sm()
                                                .text_xs()
                                                .cursor_pointer()
                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                .text_color(rgb(TEXT_MUTED))
                                                .on_click(cx.listener(|app, _, window, cx| {
                                                    app.context_menu = None;
                                                    app.set_rating_for_selection(0, window, cx);
                                                }))
                                                .child("✕"),
                                        )
                                        .children((1u8..=5).map(|star| {
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "ctx-rate-{star}"
                                                ))))
                                                .px(px(2.0))
                                                .rounded_sm()
                                                .text_xs()
                                                .cursor_pointer()
                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                .text_color(if star <= cur_rating {
                                                    rgb(ACCENT_STAR)
                                                } else {
                                                    rgb(TEXT_MUTED)
                                                })
                                                .on_click(cx.listener(
                                                    move |app, _, window, cx| {
                                                        app.context_menu = None;
                                                        app.set_rating_for_selection(
                                                            star, window, cx,
                                                        );
                                                    },
                                                ))
                                                .child("★")
                                        })),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(4.0))
                                        .children(ColorLabel::ALL.iter().skip(1).copied().map(
                                            |col| {
                                                let active = cur_color == col;
                                                div()
                                                    .id(ElementId::Name(SharedString::from(
                                                        format!("ctx-col-{col:?}"),
                                                    )))
                                                    .size(px(11.0))
                                                    .rounded_full()
                                                    .cursor_pointer()
                                                    .bg(rgb(col.rgb_hex()))
                                                    .border_1()
                                                    .border_color(if active {
                                                        rgb(0xffffff)
                                                    } else {
                                                        rgb(0x161618)
                                                    })
                                                    .on_click(cx.listener(
                                                        move |app, _, window, cx| {
                                                            app.context_menu = None;
                                                            app.set_color_for_selection(
                                                                col, window, cx,
                                                            );
                                                        },
                                                    ))
                                            },
                                        )),
                                ),
                        )
                        .child(sep())
                        // Metadata, Edits & Geometry
                        .child(
                            menu_row(
                                "ctx-copy-meta",
                                "Copy IPTC Metadata".to_string(),
                                "⌘C",
                                false,
                            )
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.context_menu = None;
                                app.copied_metadata = Some(app.form.to_snapshot_metadata());
                                app.status_message =
                                    "Copied IPTC metadata (Cmd/Ctrl+V to paste)".to_string();
                                cx.notify();
                            })),
                        )
                        .when(self.copied_metadata.is_some(), |col| {
                            col.child(
                                menu_row(
                                    "ctx-paste-meta",
                                    "Paste IPTC Metadata".to_string(),
                                    "⌘V",
                                    false,
                                )
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.context_menu = None;
                                    app.paste_copied_metadata_to_selection(cx);
                                })),
                            )
                        })
                        .child(
                            menu_row("ctx-copy-edits", "Copy Edits".to_string(), "⌘⇧C", false)
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.context_menu = None;
                                    app.copy_edits_from_selection(cx);
                                })),
                        )
                        .when(self.copied_edits.is_some(), |col| {
                            col.child(
                                menu_row(
                                    "ctx-paste-edits",
                                    "Paste Edits".to_string(),
                                    "⌘⇧V",
                                    false,
                                )
                                .on_click(cx.listener(|app, _, window, cx| {
                                    app.context_menu = None;
                                    app.paste_edits_to_selection(window, cx);
                                })),
                            )
                        })
                        .child(
                            menu_row("ctx-rot-cw", "Rotate 90° CW".to_string(), "]", false)
                                .on_click(cx.listener(|app, _, window, cx| {
                                    app.context_menu = None;
                                    app.rotate_selection(1, window, cx);
                                })),
                        )
                        .child(
                            menu_row("ctx-rot-ccw", "Rotate 90° CCW".to_string(), "[", false)
                                .on_click(cx.listener(|app, _, window, cx| {
                                    app.context_menu = None;
                                    app.rotate_selection(3, window, cx);
                                })),
                        )
                        .child(sep())
                        // Batch Rename & Export
                        .child(
                            menu_row(
                                "ctx-rename",
                                if sel_count > 1 {
                                    format!("Batch Rename ({sel_count})...")
                                } else {
                                    "Rename...".to_string()
                                },
                                "F2",
                                false,
                            )
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.context_menu = None;
                                app.active_drawer = ActiveDrawer::Rename;
                                cx.notify();
                            })),
                        )
                        .child(
                            menu_row(
                                "ctx-export",
                                if sel_count > 1 {
                                    format!("Export ({sel_count})...")
                                } else {
                                    "Export...".to_string()
                                },
                                "E",
                                false,
                            )
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.context_menu = None;
                                app.active_drawer = ActiveDrawer::Export;
                                cx.notify();
                            })),
                        )
                        .child(
                            menu_row(
                                "ctx-upload",
                                if sel_count > 1 {
                                    format!("Upload / Deliver ({sel_count})...")
                                } else {
                                    "Upload / Deliver...".to_string()
                                },
                                "U",
                                false,
                            )
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.context_menu = None;
                                app.active_drawer = ActiveDrawer::Upload;
                                cx.notify();
                            })),
                        )
                        .child(sep())
                        .child(
                            menu_row(
                                "ctx-trash",
                                if sel_count > 1 {
                                    format!("Move {sel_count} Photos to Trash")
                                } else {
                                    "Move to Trash".to_string()
                                },
                                &commands::shortcut_label(cx, crate::keyboard::Command::DeleteSelected),
                                true,
                            )
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.context_menu = None;
                                app.trash_selection(window, cx);
                            })),
                        ),
                ),
        )
    }

    pub(super) fn render_shortcuts_modal(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if !self.show_shortcuts_help {
            return None;
        }
        Some(
            div()
                .id("shortcuts-backdrop")
                .absolute()
                .inset_0()
                .bg(rgba(0x09090bcc))
                .flex()
                .items_center()
                .justify_center()
                .p_6()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|app, _, _, cx| {
                        app.show_shortcuts_help = false;
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .id("shortcuts-modal")
                        .w(px(860.0))
                        .max_h(px(700.0))
                        .overflow_y_scroll()
                        .rounded_lg()
                        .bg(rgb(BG_SIDEBAR))
                        .border_1()
                        .border_color(rgb(ACCENT_BLUE))
                        .p_5()
                        .flex()
                        .flex_col()
                        .gap_4()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .pb_2()
                                .border_b_1()
                                .border_color(rgb(BORDER_SUBTLE))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .child(
                                            div()
                                                .text_base()
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .child("Keyboard Shortcuts — Aagedal Photo Agent"),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(TEXT_MUTED))
                                                .child("Press ? or Esc anytime to toggle this reference"),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .id("btn-open-whats-new")
                                                .px_2p5()
                                                .py_1()
                                                .rounded_sm()
                                                .bg(rgb(0x253858))
                                                .hover(|s| s.bg(rgb(0x2e456e)))
                                                .text_xs()
                                                .text_color(rgb(0x93c5fd))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|app, _, _, cx| {
                                                    app.show_shortcuts_help = false;
                                                    app.show_whats_new_modal = true;
                                                    cx.notify();
                                                }))
                                                .child("What's New…"),
                                        )
                                        .child(
                                            div()
                                                .id("btn-close-shortcuts")
                                                .px_2p5()
                                                .py_1()
                                                .rounded_sm()
                                                .bg(rgb(BG_CARD))
                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                .text_xs()
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|app, _, _, cx| {
                                                    app.show_shortcuts_help = false;
                                                    cx.notify();
                                                }))
                                                .child("Close (Esc)"),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_wrap()
                                .gap_4()
                                .children({
                                    let keymap = cx.global::<Keymap>();
                                    shortcut_groups(keymap.profile(), keymap.os())
                                }
                                .into_iter()
                                .map(|group| {
                                    div()
                                        .w(px(390.0))
                                        .p_3()
                                        .rounded_md()
                                        .bg(rgb(BG_SURFACE))
                                        .border_1()
                                        .border_color(rgb(BORDER_SUBTLE))
                                        .flex()
                                        .flex_col()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .pb_1()
                                                .border_b_1()
                                                .border_color(rgb(BORDER_SUBTLE))
                                                .text_xs()
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(rgb(0x93c5fd))
                                                .child(group.title),
                                        )
                                        .children(group.items.into_iter().map(|doc| {
                                            div()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap_2()
                                                .text_xs()
                                                .child(
                                                    div()
                                                        .text_color(rgb(TEXT_SECONDARY))
                                                        .child(doc.description),
                                                )
                                                .child(
                                                    div()
                                                        .px_1p5()
                                                        .py(px(1.0))
                                                        .rounded_sm()
                                                        .bg(rgb(BG_CARD))
                                                        .border_1()
                                                        .border_color(rgb(BORDER_SUBTLE))
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .whitespace_nowrap()
                                                        .child(doc.keys),
                                                )
                                        }))
                                })),
                        ),
                ),
        )
    }

    pub(super) fn render_raw_metadata_modal(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if !self.show_raw_metadata_modal {
            return None;
        }
        let (title_name, json_text) = if let Some(entry) = self
            .primary_index
            .and_then(|i| self.photos.get(i))
        {
            let bundle = MetadataBundle {
                metadata: self
                    .metadata_map
                    .get(&entry.path)
                    .cloned()
                    .unwrap_or_default(),
                technical: self
                    .technical_map
                    .get(&entry.path)
                    .cloned()
                    .unwrap_or_default(),
                edits: self.edits.get(&entry.path).cloned(),
            };
            (entry.file_name.clone(), bundle.to_raw_json_pretty())
        } else {
            (
                "No Photo Selected".to_string(),
                "{}".to_string(),
            )
        };
        let copy_json = json_text.clone();
        Some(
            div()
                .id("raw-meta-backdrop")
                .absolute()
                .inset_0()
                .bg(rgba(0x09090bcc))
                .flex()
                .items_center()
                .justify_center()
                .p_6()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|app, _, _, cx| {
                        app.show_raw_metadata_modal = false;
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .id("raw-meta-modal")
                        .w(px(760.0))
                        .max_h(px(640.0))
                        .rounded_lg()
                        .bg(rgb(BG_SIDEBAR))
                        .border_1()
                        .border_color(rgb(ACCENT_BLUE))
                        .p_4()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .pb_2()
                                .border_b_1()
                                .border_color(rgb(BORDER_SUBTLE))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .child(format!("Raw Metadata — {title_name}")),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(TEXT_MUTED))
                                                .child("Full IPTC / XMP / EXIF / MakerNote / ICC / C2PA snapshot"),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .id("btn-copy-raw-meta-json")
                                                .px_2p5()
                                                .py_1()
                                                .rounded_sm()
                                                .bg(rgb(0x1f3254))
                                                .border_1()
                                                .border_color(rgb(ACCENT_BLUE))
                                                .text_xs()
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |app, _, _, cx| {
                                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                                        copy_json.clone(),
                                                    ));
                                                    app.status_message =
                                                        "Copied raw metadata JSON to clipboard"
                                                            .to_string();
                                                    cx.notify();
                                                }))
                                                .child("Copy JSON"),
                                        )
                                        .child(
                                            div()
                                                .id("btn-close-raw-meta")
                                                .px_2p5()
                                                .py_1()
                                                .rounded_sm()
                                                .bg(rgb(BG_CARD))
                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                .text_xs()
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|app, _, _, cx| {
                                                    app.show_raw_metadata_modal = false;
                                                    cx.notify();
                                                }))
                                                .child("Close (Esc)"),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .id("raw-meta-json-scroll")
                                .flex_1()
                                .max_h(px(520.0))
                                .overflow_y_scroll()
                                .p_2p5()
                                .rounded_sm()
                                .bg(rgb(BG_INPUT))
                                .border_1()
                                .border_color(rgb(BORDER_SUBTLE))
                                .text_xs()
                                .text_color(rgb(0xd4d4d8))
                                .child(json_text),
                        ),
                ),
        )
    }

    pub(super) fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .h(px(24.0))
            .w_full()
            .px_3()
            .flex()
            .items_center()
            .justify_between()
            .bg(rgb(BG_SURFACE))
            .border_t_1()
            .border_color(rgb(BORDER_SUBTLE))
            .text_xs()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .overflow_hidden()
                    .when_some(self.current_meta_write_error(), |row, err| {
                        row.child(
                            div()
                                .id("status-meta-err-pill")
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
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(self.status_message.clone()),
                    ),
            )
            .child(
                div()
                    .text_color(rgb(TEXT_MUTED))
                    .child(status_bar_hints(cx)),
            )
    }
    pub(super) fn render_quick_template_modal(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if !self.show_quick_template_modal {
            return None;
        }
        let is_develop_mode = self.mode == ViewMode::Edit;
        let sel_count = self.selected_indices.len();
        let selected_file_name = self
            .primary_index
            .and_then(|i| self.photos.get(i))
            .map(|e| e.file_name.clone());
        let has_selected_image = selected_file_name.is_some();
        let query_trimmed = self.quick_template_query.value.trim().to_string();
        let filtered = self.filtered_quick_template_indices();
        let cursor = if filtered.is_empty() {
            0
        } else {
            self.quick_template_cursor.min(filtered.len() - 1)
        };
        let meta_capture_summary: Option<String> = if !is_develop_mode && self.quick_template_creating {
            self.selected_image_metadata_for_template().map(|(_, m)| {
                let mut parts: Vec<String> = Vec::new();
                if !m.headline.trim().is_empty() {
                    parts.push("Headline".to_string());
                }
                if !m.description.trim().is_empty() {
                    parts.push("Caption".to_string());
                }
                if !m.keywords.is_empty() {
                    parts.push(format!("{} keyword(s)", m.keywords.len()));
                }
                if !m.person_shown.is_empty() {
                    parts.push(format!("{} person(s)", m.person_shown.len()));
                }
                if !m.creators.is_empty() {
                    parts.push("Creator".to_string());
                }
                if !m.copyright.trim().is_empty() || !m.credit.trim().is_empty() {
                    parts.push("Rights/Credit".to_string());
                }
                if !m.location_created.city.trim().is_empty()
                    || !m.location_created.country.trim().is_empty()
                    || m.gps_latitude.is_some()
                {
                    parts.push("Location".to_string());
                }
                if parts.is_empty() {
                    "No populated IPTC fields yet (saves blank template)".to_string()
                } else {
                    format!("Captures: {}", parts.join(" · "))
                }
            })
        } else {
            None
        };

        Some(
            div()
                .id("quick-tpl-backdrop")
                .absolute()
                .inset_0()
                .bg(rgba(0x09090bc0))
                .flex()
                .items_start()
                .justify_center()
                .pt(px(96.0))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|app, _, _, cx| {
                        app.close_quick_template_modal(cx);
                    }),
                )
                .child(
                    div()
                        .id("quick-tpl-modal")
                        .w(px(560.0))
                        .max_h(px(540.0))
                        .rounded_lg()
                        .bg(rgb(BG_SIDEBAR))
                        .border_1()
                        .border_color(rgb(ACCENT_BLUE))
                        .p_3()
                        .flex()
                        .flex_col()
                        .gap_2p5()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .child(if is_develop_mode {
                                                    "Quick-Apply Develop Preset"
                                                } else {
                                                    "Quick-Apply Metadata Template"
                                                }),
                                        )
                                        .child(
                                            div()
                                                .px_1p5()
                                                .py(px(1.0))
                                                .rounded_sm()
                                                .bg(rgb(0x1f3254))
                                                .text_size(px(10.0))
                                                .text_color(rgb(0x93c5fd))
                                                .child(if is_develop_mode {
                                                    format!("{} presets", self.develop_templates.len())
                                                } else {
                                                    format!("{sel_count} selected")
                                                }),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .id("btn-qtpl-new-from-img")
                                                .px_2()
                                                .py(px(2.0))
                                                .rounded_sm()
                                                .bg(if self.quick_template_creating {
                                                    rgb(ACCENT_BLUE)
                                                } else if has_selected_image {
                                                    rgb(0x1f3629)
                                                } else {
                                                    rgb(BG_CARD)
                                                })
                                                .border_1()
                                                .border_color(if self.quick_template_creating {
                                                    rgb(0x60a5fa)
                                                } else if has_selected_image {
                                                    rgb(0x2f6b47)
                                                } else {
                                                    rgb(BORDER_SUBTLE)
                                                })
                                                .hover(|s| {
                                                    s.bg(if has_selected_image {
                                                        rgb(0x284936)
                                                    } else {
                                                        rgb(BG_CARD)
                                                    })
                                                })
                                                .text_xs()
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(if self.quick_template_creating {
                                                    rgb(0xffffff)
                                                } else if has_selected_image {
                                                    rgb(0x86efac)
                                                } else {
                                                    rgb(TEXT_MUTED)
                                                })
                                                .cursor_pointer()
                                                .tooltip(make_tooltip(if !has_selected_image {
                                                    "Select an image first to create a template from it"
                                                } else if is_develop_mode {
                                                    "Save current selected image's Develop edits as a new preset"
                                                } else {
                                                    "Save current selected image's metadata as a new template"
                                                }))
                                                .on_click(cx.listener(|app, _, _, cx| {
                                                    if app.quick_template_creating {
                                                        app.quick_template_creating = false;
                                                        app.active_input =
                                                            Some(InputFieldId::QuickTemplateFilter);
                                                        cx.notify();
                                                    } else {
                                                        app.begin_quick_template_create(None, cx);
                                                    }
                                                }))
                                                .child("+ New from Image"),
                                        )
                                        .when(!is_develop_mode, |r| {
                                            r.child(
                                                div()
                                                    .id("btn-qtpl-manage")
                                                    .px_2()
                                                    .py(px(2.0))
                                                    .rounded_sm()
                                                    .bg(rgb(BG_CARD))
                                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                    .text_xs()
                                                    .text_color(rgb(0x93c5fd))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|app, _, _, cx| {
                                                        app.close_quick_template_modal(cx);
                                                        app.open_settings_window(
                                                            SettingsTab::Templates,
                                                            cx,
                                                        );
                                                    }))
                                                    .child("Template Editor…"),
                                            )
                                        })
                                        .child(
                                            div()
                                                .id("btn-qtpl-close")
                                                .text_xs()
                                                .text_color(rgb(TEXT_MUTED))
                                                .hover(|s| s.text_color(rgb(TEXT_PRIMARY)))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|app, _, _, cx| {
                                                    app.close_quick_template_modal(cx);
                                                }))
                                                .child("Esc"),
                                        ),
                                ),
                        )
                        // Inline Create Template from Current Selected Image panel
                        .when(self.quick_template_creating, |modal| {
                            let src_label = selected_file_name
                                .as_deref()
                                .unwrap_or("selected image");
                            let dev_summary = if is_develop_mode {
                                let ed = self.current_edits();
                                Some(format!(
                                    "Captures current edits · Exp {:+.2} · Con {:+.0} · Sat {:+.0}{}",
                                    ed.exposure,
                                    ed.contrast,
                                    ed.saturation,
                                    if self.develop_template_include_crop {
                                        " · +Crop/Rotate"
                                    } else {
                                        ""
                                    }
                                ))
                            } else {
                                meta_capture_summary.clone()
                            };
                            modal.child(
                                div()
                                    .p_2p5()
                                    .rounded_md()
                                    .bg(rgb(0x16221c))
                                    .border_1()
                                    .border_color(rgb(0x2f6b47))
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
                                                    .text_xs()
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(rgb(0x86efac))
                                                    .child(if is_develop_mode {
                                                        format!(
                                                            "New Develop Preset from {src_label}"
                                                        )
                                                    } else {
                                                        format!(
                                                            "New Metadata Template from {src_label}"
                                                        )
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .id("btn-qtpl-create-cancel")
                                                    .text_size(px(10.0))
                                                    .text_color(rgb(TEXT_MUTED))
                                                    .hover(|s| s.text_color(rgb(TEXT_PRIMARY)))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|app, _, _, cx| {
                                                        app.quick_template_creating = false;
                                                        app.active_input =
                                                            Some(InputFieldId::QuickTemplateFilter);
                                                        cx.notify();
                                                    }))
                                                    .child("Cancel"),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .child(div().flex_1().child(if is_develop_mode {
                                                self.render_text_box(
                                                    InputFieldId::NewDevelopTemplateName,
                                                    &self.new_develop_template_name_buf,
                                                    "Preset name (Enter to save)…",
                                                    false,
                                                    cx,
                                                )
                                            } else {
                                                self.render_text_box(
                                                    InputFieldId::NewTemplateName,
                                                    &self.new_template_name,
                                                    "Template name (Enter to save)…",
                                                    false,
                                                    cx,
                                                )
                                            }))
                                            .when(is_develop_mode, |row| {
                                                row.child(
                                                    div()
                                                        .id("btn-qtpl-dev-crop")
                                                        .px_2()
                                                        .py_1()
                                                        .rounded_sm()
                                                        .bg(if self.develop_template_include_crop {
                                                            rgb(0x253858)
                                                        } else {
                                                            rgb(BG_CARD)
                                                        })
                                                        .border_1()
                                                        .border_color(
                                                            if self.develop_template_include_crop {
                                                                rgb(ACCENT_BLUE)
                                                            } else {
                                                                rgb(BORDER_SUBTLE)
                                                            },
                                                        )
                                                        .text_xs()
                                                        .text_color(
                                                            if self.develop_template_include_crop {
                                                                rgb(0x93c5fd)
                                                            } else {
                                                                rgb(TEXT_MUTED)
                                                            },
                                                        )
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
                                            })
                                            .child(
                                                div()
                                                    .id("btn-qtpl-create-save")
                                                    .px_2p5()
                                                    .py_1()
                                                    .rounded_sm()
                                                    .bg(rgb(ACCENT_GREEN))
                                                    .hover(|s| s.bg(rgb(0x16a34a)))
                                                    .text_xs()
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(rgb(0xffffff))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(
                                                        move |app, _, window, cx| {
                                                            let target = if is_develop_mode {
                                                                InputFieldId::NewDevelopTemplateName
                                                            } else {
                                                                InputFieldId::NewTemplateName
                                                            };
                                                            app.handle_input_submit(
                                                                target, window, cx,
                                                            );
                                                        },
                                                    ))
                                                    .child("Save"),
                                            ),
                                    )
                                    .when_some(dev_summary, |card, summary| {
                                        card.child(
                                            div()
                                                .text_size(px(10.0))
                                                .text_color(rgb(TEXT_MUTED))
                                                .child(summary),
                                        )
                                    }),
                            )
                        })
                        .child(self.render_text_box(
                            InputFieldId::QuickTemplateFilter,
                            &self.quick_template_query,
                            if is_develop_mode {
                                "Type develop preset name • ↑/↓ & Enter to apply…"
                            } else {
                                "Type template name, headline, keyword, or 1–9 • ↑/↓ & Enter to apply…"
                            },
                            false,
                            cx,
                        ))
                        .child(if filtered.is_empty() {
                            let seed_empty = query_trimmed.clone();
                            let cta_label = if query_trimmed.is_empty() {
                                if is_develop_mode {
                                    "Create Develop Preset from Current Image".to_string()
                                } else {
                                    "Create Metadata Template from Current Image".to_string()
                                }
                            } else if is_develop_mode {
                                format!("+ Create Develop Preset \"{query_trimmed}\" from Current Image")
                            } else {
                                format!("+ Create Metadata Template \"{query_trimmed}\" from Current Image")
                            };
                            div()
                                .py_6()
                                .flex()
                                .flex_col()
                                .items_center()
                                .justify_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(TEXT_MUTED))
                                        .child(if is_develop_mode {
                                            "No matching develop presets."
                                        } else {
                                            "No matching metadata templates."
                                        }),
                                )
                                .when(has_selected_image && !self.quick_template_creating, |box_col| {
                                    box_col.child(
                                        div()
                                            .id("btn-qtpl-empty-create")
                                            .px_3()
                                            .py_1p5()
                                            .rounded_md()
                                            .bg(rgb(0x1f3629))
                                            .border_1()
                                            .border_color(rgb(0x2f6b47))
                                            .hover(|s| s.bg(rgb(0x284936)))
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(rgb(0x86efac))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                app.begin_quick_template_create(
                                                    Some(seed_empty.clone()),
                                                    cx,
                                                );
                                            }))
                                            .child(cta_label),
                                    )
                                })
                                .into_any_element()
                        } else if is_develop_mode {
                            div()
                                .id("quick-dev-tpl-list")
                                .max_h(px(370.0))
                                .overflow_y_scroll()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .children(filtered.into_iter().enumerate().map(|(pos, idx)| {
                                    let dt = &self.develop_templates[idx];
                                    let is_cur = pos == cursor;
                                    let summary = format!(
                                        "Exp {:+.2} · Con {:+.0} · Sat {:+.0}{}",
                                        dt.settings.exposure,
                                        dt.settings.contrast,
                                        dt.settings.saturation,
                                        if dt.include_crop { " · +Crop" } else { "" }
                                    );
                                    div()
                                        .id(ElementId::Name(SharedString::from(format!(
                                            "qdtpl-row-{idx}"
                                        ))))
                                        .px_2p5()
                                        .py_1p5()
                                        .rounded_md()
                                        .bg(if is_cur {
                                            rgb(0x23344f)
                                        } else {
                                            rgb(BG_CARD)
                                        })
                                        .border_1()
                                        .border_color(if is_cur {
                                            rgb(ACCENT_BLUE)
                                        } else {
                                            rgb(BORDER_SUBTLE)
                                        })
                                        .hover(|s| s.bg(rgb(0x283c5c)))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |app, _, window, cx| {
                                            app.close_quick_template_modal(cx);
                                            app.apply_develop_template_by_index(idx, window, cx);
                                        }))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .flex()
                                                .flex_col()
                                                .gap(px(1.5))
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .child(dt.name.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(10.5))
                                                        .text_color(rgb(TEXT_MUTED))
                                                        .child(summary),
                                                ),
                                        )
                                        .when(is_cur, |r| {
                                            r.child(
                                                div()
                                                    .text_size(px(10.0))
                                                    .text_color(rgb(0x93c5fd))
                                                    .child("↵"),
                                            )
                                        })
                                }))
                                .into_any_element()
                        } else {
                            div()
                                .id("quick-tpl-list")
                                .max_h(px(370.0))
                                .overflow_y_scroll()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .children(filtered.into_iter().enumerate().map(|(pos, tpl_idx)| {
                                    let tpl = &self.templates[tpl_idx];
                                    let is_cur = pos == cursor;
                                    let slot = tpl.shortcut_slot;
                                    let assigning = self.assigning_template_shortcut == Some(tpl_idx);
                                    let preview = if !tpl.headline.trim().is_empty() {
                                        self.resolve_preview_for_primary(&tpl.headline)
                                    } else if !tpl.description.trim().is_empty() {
                                        self.resolve_preview_for_primary(&tpl.description)
                                    } else if !tpl.keywords.is_empty() {
                                        tpl.keywords.join(", ")
                                    } else {
                                        "Metadata fields".to_string()
                                    };

                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "qtpl-row-{tpl_idx}"
                                                ))))
                                                .px_2p5()
                                                .py_1p5()
                                                .rounded_md()
                                                .bg(if is_cur {
                                                    rgb(0x23344f)
                                                } else {
                                                    rgb(BG_CARD)
                                                })
                                                .border_1()
                                                .border_color(if is_cur {
                                                    rgb(ACCENT_BLUE)
                                                } else {
                                                    rgb(BORDER_SUBTLE)
                                                })
                                                .hover(|s| s.bg(rgb(0x283c5c)))
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap_2()
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |app, _, _, cx| {
                                                    app.close_quick_template_modal(cx);
                                                    app.apply_template_to_selection(tpl_idx, cx);
                                                }))
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .flex()
                                                        .flex_col()
                                                        .gap(px(1.5))
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                                .text_color(rgb(TEXT_PRIMARY))
                                                                .child(tpl.name.clone()),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(10.5))
                                                                .text_color(rgb(TEXT_MUTED))
                                                                .overflow_hidden()
                                                                .whitespace_nowrap()
                                                                .child(preview),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap_1p5()
                                                        .child(
                                                            div()
                                                                .id(ElementId::Name(
                                                                    SharedString::from(format!(
                                                                        "qtpl-hk-{tpl_idx}"
                                                                    )),
                                                                ))
                                                                .px_1p5()
                                                                .py(px(1.5))
                                                                .rounded_sm()
                                                                .bg(if slot.is_some() {
                                                                    rgb(0x1f3254)
                                                                } else {
                                                                    rgb(BG_SURFACE)
                                                                })
                                                                .border_1()
                                                                .border_color(if slot.is_some() || assigning {
                                                                    rgb(ACCENT_BLUE)
                                                                } else {
                                                                    rgb(BORDER_SUBTLE)
                                                                })
                                                                .hover(|s| s.bg(rgb(0x28416e)))
                                                                .text_size(px(10.0))
                                                                .text_color(if slot.is_some() {
                                                                    rgb(0x93c5fd)
                                                                } else {
                                                                    rgb(TEXT_MUTED)
                                                                })
                                                                .cursor_pointer()
                                                                .tooltip(make_tooltip(
                                                                    "Assign Control + 1..9 shortcut",
                                                                ))
                                                                .on_click(cx.listener(
                                                                    move |app, _, _, cx| {
                                                                        cx.stop_propagation();
                                                                        app.assigning_template_shortcut =
                                                                            if app.assigning_template_shortcut
                                                                                == Some(tpl_idx)
                                                                            {
                                                                                None
                                                                            } else {
                                                                                Some(tpl_idx)
                                                                            };
                                                                        cx.notify();
                                                                    },
                                                                ))
                                                                .child(match slot {
                                                                    Some(s) => format!("⌃{s}"),
                                                                    None => "+ ⌃#".to_string(),
                                                                }),
                                                        )
                                                        .when(is_cur, |r| {
                                                            r.child(
                                                                div()
                                                                    .text_size(px(10.0))
                                                                    .text_color(rgb(0x93c5fd))
                                                                    .child("↵"),
                                                            )
                                                        }),
                                                ),
                                        )
                                        .when(assigning, |col| {
                                            col.child(
                                                div()
                                                    .px_2()
                                                    .py_1()
                                                    .rounded_sm()
                                                    .bg(rgb(0x182030))
                                                    .border_1()
                                                    .border_color(rgb(ACCENT_BLUE))
                                                    .flex()
                                                    .items_center()
                                                    .flex_wrap()
                                                    .gap(px(3.0))
                                                    .child(
                                                        div()
                                                            .id(ElementId::Name(
                                                                SharedString::from(format!(
                                                                    "qtpl-slot-{tpl_idx}-none"
                                                                )),
                                                            ))
                                                            .px_1p5()
                                                            .py(px(1.5))
                                                            .rounded_sm()
                                                            .bg(if slot.is_none() {
                                                                rgb(ACCENT_BLUE)
                                                            } else {
                                                                rgb(BG_CARD)
                                                            })
                                                            .text_size(px(10.0))
                                                            .text_color(rgb(TEXT_PRIMARY))
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(
                                                                move |app, _, _, cx| {
                                                                    assign_template_shortcut(
                                                                        &mut app.templates,
                                                                        tpl_idx,
                                                                        None,
                                                                    );
                                                                    save_templates(&app.templates);
                                                                    app.assigning_template_shortcut =
                                                                        None;
                                                                    cx.notify();
                                                                },
                                                            ))
                                                            .child("None"),
                                                    )
                                                    .children((1u8..=9).map(|s| {
                                                        div()
                                                            .id(ElementId::Name(
                                                                SharedString::from(format!(
                                                                    "qtpl-slot-{tpl_idx}-{s}"
                                                                )),
                                                            ))
                                                            .px_1p5()
                                                            .py(px(1.5))
                                                            .rounded_sm()
                                                            .bg(if slot == Some(s) {
                                                                rgb(ACCENT_BLUE)
                                                            } else {
                                                                rgb(BG_CARD)
                                                            })
                                                            .hover(|st| st.bg(rgb(ACCENT_BLUE)))
                                                            .text_size(px(10.0))
                                                            .text_color(rgb(TEXT_PRIMARY))
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(
                                                                move |app, _, _, cx| {
                                                                    let tname = app
                                                                        .templates
                                                                        .get(tpl_idx)
                                                                        .map(|t| t.name.clone())
                                                                        .unwrap_or_default();
                                                                    assign_template_shortcut(
                                                                        &mut app.templates,
                                                                        tpl_idx,
                                                                        Some(s),
                                                                    );
                                                                    save_templates(&app.templates);
                                                                    app.assigning_template_shortcut =
                                                                        None;
                                                                    app.status_message = format!(
                                                                        "Assigned ⌃{s} to template '{tname}'"
                                                                    );
                                                                    cx.notify();
                                                                },
                                                            ))
                                                            .child(format!("⌃{s}"))
                                                    })),
                                            )
                                        })
                                }))
                                .into_any_element()
                        })
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .pt_1()
                                .border_t_1()
                                .border_color(rgb(BORDER_SUBTLE))
                                .text_size(px(10.0))
                                .text_color(rgb(TEXT_MUTED))
                                .child(if is_develop_mode {
                                    "↑/↓ select • Enter apply • + New from Image saves current edits"
                                        .to_string()
                                } else if cfg!(target_os = "macos") {
                                    "↑/↓ select • ↩ replace • ⌥↩ fill empty • ⇧↩ append • ⌘, manage"
                                        .to_string()
                                } else {
                                    "↑/↓ select • Enter replace • Alt+Enter fill empty • Shift+Enter append • Ctrl+, manage"
                                        .to_string()
                                })
                                .child(if is_develop_mode {
                                    "Esc close"
                                } else {
                                    "Click + ⌃# to bind shortcut • + New from Image to save"
                                }),
                        ),
                ),
        )
    }

    pub(super) fn render_conflict_recovery_modal(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let snapshot = self.conflict_review_snapshot.as_ref()?;
        let fname = snapshot
            .photo_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("photo")
            .to_string();
        let full_path = snapshot.photo_path.display().to_string();
        let origin = snapshot.origin;
        let count = snapshot.request_count;
        let noun = if count == 1 { "edit" } else { "edits" };
        let receipt_path = self
            .conflict_export_receipt
            .as_ref()
            .map(|r| r.export_path.display().to_string());
        let has_receipt = receipt_path.is_some();
        let confirm_no_backup = self.conflict_confirm_discard_without_backup;
        let error_msg = self.conflict_review_error.clone();

        Some(
            div()
                .id("conflict-recovery-backdrop")
                .absolute()
                .inset_0()
                .bg(rgba(0x000000b8))
                .flex()
                .items_center()
                .justify_center()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|app, _, _, cx| {
                        app.close_conflict_review(cx);
                    }),
                )
                .child(
                    div()
                        .id("conflict-recovery-card")
                        .w(px(540.0))
                        .p_5()
                        .rounded_lg()
                        .bg(rgb(0x1f1f24))
                        .border_1()
                        .border_color(rgb(0x3a3a44))
                        .shadow_lg()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        // Header
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(icons::icon(
                                            icons::ALERT_TRIANGLE,
                                            16.0,
                                            ACCENT_ORANGE,
                                        ))
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .child(origin.review_title()),
                                        ),
                                )
                                .child(
                                    div()
                                        .px_2()
                                        .py(px(2.0))
                                        .rounded_full()
                                        .bg(rgb(0x2b2b34))
                                        .text_size(px(10.0))
                                        .text_color(rgb(TEXT_SECONDARY))
                                        .child(origin.short_label()),
                                ),
                        )
                        // Photo & reason details
                        .child(
                            div()
                                .p_2p5()
                                .rounded_md()
                                .bg(rgb(0x17171b))
                                .border_1()
                                .border_color(rgb(0x2c2c34))
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .child(fname.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(rgb(TEXT_MUTED))
                                        .child(full_path),
                                )
                                .child(
                                    div()
                                        .pt_1()
                                        .text_xs()
                                        .text_color(rgb(0xfdba74))
                                        .child(snapshot.reason.clone()),
                                ),
                        )
                        // Explanation copy matching PR #146
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .text_xs()
                                .text_color(rgb(TEXT_SECONDARY))
                                .child(format!(
                                    "{count} queued {noun} for this photo will be included if you export a recovery file."
                                ))
                                .child(
                                    "You can export the queued metadata and Develop settings to a JSON recovery file first, retry the write, or discard these edits without exporting. Your photo, saved files, and queued edits for other photos will be kept.",
                                ),
                        )
                        // Export receipt status
                        .child(if let Some(path_str) = receipt_path {
                            div()
                                .p_2()
                                .rounded_md()
                                .bg(rgb(0x142a1e))
                                .border_1()
                                .border_color(rgb(ACCENT_GREEN))
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(0x86efac))
                                        .child(icons::icon(icons::CHECK, 12.0, 0x86efac))
                                        .child("Recovery file saved and checked"),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.0))
                                        .text_color(rgb(TEXT_SECONDARY))
                                        .child(path_str),
                                )
                                .into_any_element()
                        } else {
                            div()
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
                                .child(
                                    "Optional: export a recovery file first, or discard directly without a backup.",
                                )
                                .into_any_element()
                        })
                        // Error notice if export/discard validation failed
                        .when_some(error_msg, |col, err| {
                            col.child(
                                div()
                                    .p_2()
                                    .rounded_md()
                                    .bg(rgb(0x3a1c22))
                                    .border_1()
                                    .border_color(rgb(0xe5484d))
                                    .text_xs()
                                    .text_color(rgb(0xfca5a5))
                                    .child(err),
                            )
                        })
                        // Inline confirmation step before discarding without a backup
                        .when(confirm_no_backup && !has_receipt, |col| {
                            col.child(
                                div()
                                    .p_2p5()
                                    .rounded_md()
                                    .bg(rgb(0x361d22))
                                    .border_1()
                                    .border_color(rgb(0xdc2626))
                                    .flex()
                                    .flex_col()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(0xfca5a5))
                                            .child(origin.discard_confirm_title()),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .child(format!(
                                                "These queued edits for {fname} will be permanently removed without saving a recovery file. Your photo, saved metadata, and queued edits for other photos will be kept."
                                            )),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .justify_end()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .id("btn-conflict-confirm-cancel")
                                                    .px_2p5()
                                                    .py_1()
                                                    .rounded_sm()
                                                    .bg(rgb(BG_CARD))
                                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                    .text_xs()
                                                    .text_color(rgb(TEXT_PRIMARY))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|app, _, _, cx| {
                                                        app.conflict_confirm_discard_without_backup =
                                                            false;
                                                        cx.notify();
                                                    }))
                                                    .child("Cancel"),
                                            )
                                            .child(
                                                div()
                                                    .id("btn-conflict-confirm-discard")
                                                    .px_2p5()
                                                    .py_1()
                                                    .rounded_sm()
                                                    .bg(rgb(0xb91c1c))
                                                    .hover(|s| s.bg(rgb(0xdc2626)))
                                                    .text_xs()
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(rgb(0xffffff))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|app, _, _, cx| {
                                                        app.discard_active_conflict(cx);
                                                    }))
                                                    .child("Discard Edits"),
                                            ),
                                    ),
                            )
                        })
                        // Footer action row
                        .child(
                            div()
                                .pt_1()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .id("btn-conflict-cancel")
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
                                                .on_click(cx.listener(|app, _, _, cx| {
                                                    app.close_conflict_review(cx);
                                                }))
                                                .child("Cancel"),
                                        )
                                        .child(
                                            div()
                                                .id("btn-conflict-retry-one")
                                                .px_3()
                                                .py_1p5()
                                                .rounded_md()
                                                .bg(rgb(BG_CARD))
                                                .border_1()
                                                .border_color(rgb(BORDER_SUBTLE))
                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                .text_xs()
                                                .text_color(rgb(0x93c5fd))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|app, _, _, cx| {
                                                    app.retry_active_conflict(cx);
                                                }))
                                                .child("Retry Write"),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .id("btn-conflict-export")
                                                .px_3()
                                                .py_1p5()
                                                .rounded_md()
                                                .bg(rgb(ACCENT_BLUE))
                                                .hover(|s| s.bg(rgb(0x2563eb)))
                                                .text_xs()
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(rgb(0xffffff))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|app, _, _, cx| {
                                                    app.export_active_conflict_recovery(cx);
                                                }))
                                                .child("Export Recovery File…"),
                                        )
                                        .child(
                                            div()
                                                .id("btn-conflict-discard")
                                                .px_3()
                                                .py_1p5()
                                                .rounded_md()
                                                .bg(rgb(0x4c1d24))
                                                .border_1()
                                                .border_color(rgb(0xb91c1c))
                                                .hover(|s| s.bg(rgb(0x69222b)))
                                                .text_xs()
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(rgb(0xfca5a5))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |app, _, _, cx| {
                                                    if has_receipt {
                                                        app.discard_active_conflict(cx);
                                                    } else {
                                                        app.conflict_confirm_discard_without_backup =
                                                            true;
                                                        cx.notify();
                                                    }
                                                }))
                                                .child(if has_receipt {
                                                    "Discard These Edits"
                                                } else {
                                                    "Discard Without Backup…"
                                                }),
                                        ),
                                ),
                        ),
                ),
        )
    }

    pub(super) fn render_c2pa_detail_modal(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if !self.show_c2pa_detail_modal {
            return None;
        }
        let entry = self.primary_index.and_then(|i| self.photos.get(i))?;
        let tech = self.technical_map.get(&entry.path).cloned().unwrap_or_default();
        let sha = self.analysis_sha256_cache.get(&entry.path).cloned();
        let sidecar_exists = crate::metadata::sidecar_xmp_path(&entry.path).is_file();
        let status_label = if !tech.has_c2pa {
            "No Content Credentials detected in this file."
        } else if tech.c2pa_edited {
            "C2PA Content Credentials present — edited assertion recorded. Original file is preserved untouched via XMP sidecar routing."
        } else {
            "C2PA Content Credentials verified present — camera-original manifest preserved via XMP sidecar routing."
        };
        let claim_gen = tech
            .c2pa_claim_generator
            .unwrap_or_else(|| "None".to_string());

        Some(
            div()
                .id("c2pa-detail-backdrop")
                .absolute()
                .inset_0()
                .bg(rgba(0x000000b8))
                .flex()
                .items_center()
                .justify_center()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|app, _, _, cx| {
                        app.show_c2pa_detail_modal = false;
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .id("c2pa-detail-card")
                        .w(px(560.0))
                        .p_5()
                        .rounded_lg()
                        .bg(rgb(BG_SURFACE))
                        .border_1()
                        .border_color(rgb(ACCENT_BLUE))
                        .flex()
                        .flex_col()
                        .gap_3()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(icons::icon(icons::SHIELD_CHECK, 16.0, 0x60a5fa))
                                        .child(
                                            div()
                                                .text_base()
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .child(format!(
                                                    "Content Credentials (C2PA) — {}",
                                                    entry.file_name
                                                )),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("btn-close-c2pa-modal")
                                        .px_2()
                                        .py_1()
                                        .rounded_sm()
                                        .bg(rgb(BG_CARD))
                                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                        .text_xs()
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|app, _, _, cx| {
                                            app.show_c2pa_detail_modal = false;
                                            cx.notify();
                                        }))
                                        .child("Done"),
                                ),
                        )
                        .child(
                            div()
                                .p_3()
                                .rounded_md()
                                .bg(rgb(0x1f242c))
                                .border_1()
                                .border_color(if tech.has_c2pa {
                                    rgb(0x2563eb)
                                } else {
                                    rgb(0x3a3a44)
                                })
                                .text_xs()
                                .text_color(rgb(TEXT_PRIMARY))
                                .child(status_label),
                        )
                        .child(
                            div()
                                .p_3()
                                .rounded_md()
                                .bg(rgb(BG_SURFACE))
                                .flex()
                                .flex_col()
                                .gap_1p5()
                                .text_xs()
                                .child(format!("Claim Generator: {claim_gen}"))
                                .child(format!(
                                    "Edited Assertion: {}",
                                    if tech.c2pa_edited { "Yes" } else { "No" }
                                ))
                                .child(format!(
                                    "XMP Sidecar Preservation: {}",
                                    if sidecar_exists {
                                        "Active (.xmp sidecar present)"
                                    } else {
                                        "Ready (original file never overwritten)"
                                    }
                                ))
                                .child(format!(
                                    "Source SHA-256: {}",
                                    sha.unwrap_or_else(|| "Compute in Analysis to verify".to_string())
                                )),
                        ),
                ),
        )
    }

    pub(super) fn render_whats_new_modal(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if !self.show_whats_new_modal {
            return None;
        }
        let highlights: [(&str, &str); 7] = [
            (
                "Develop Multi-Select, RAW Decode Profiles & Clean Feed",
                "Live selective Global editing across multi-selected photos, per-image Camera/Linear RAW decode override (XMP-persisted), live color-match comparison, and secondary-display Clean Feed window.",
            ),
            (
                "Analysis Forensics Suite",
                "Clone Detection, Meeus/NOAA Solar & Shadow Azimuth telemetry, bendable Bézier arrows, multi-layer batch selection, Dual-Loupe 100%/400% Compare, Close-Ups inspector, multi-page Forensic PDF reports, and portable .analysis archives.",
            ),
            (
                "Advanced Export Preview & Backup Edited Files",
                "Live Reference vs Encoded split-loupe preview with real-time file-size estimation, plus SHA-256 verified Backup Edited Files with cancellation.",
            ),
            (
                "Deadline Workspace, Delivery Plans & Receipts",
                "Newsroom Deadline Profiles, live preflight blockers/warnings, immutable fingerprinted Delivery Plans, and privacy-preserving Delivery Receipts.",
            ),
            (
                "Match Setup & A4 Roster PDF Exporter",
                "Per-folder Home/Away Team Match or Individual Event setup persisted in .photo_metadata, plus 2-column A4 Roster PDF export.",
            ),
            (
                "Voice Memos & Content Credentials",
                "SHA-256 verified WAV voice memo association with local playback & FFmpeg Whisper arguments, plus C2PA Content Credentials detail inspection.",
            ),
            (
                "Local MCP Automation Server (photo-agent-mcp)",
                "Cross-platform stdio JSON-RPC 2.0 MCP server for agentic inspection, team/template/mission discovery, and reviewed IPTC patch plans.",
            ),
        ];

        Some(
            div()
                .id("whats-new-backdrop")
                .absolute()
                .inset_0()
                .bg(rgba(0x000000b8))
                .flex()
                .items_center()
                .justify_center()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|app, _, _, cx| {
                        app.show_whats_new_modal = false;
                        app.whats_new_seen_version = env!("CARGO_PKG_VERSION").to_string();
                        app.save_workspace_settings();
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .id("whats-new-card")
                        .w(px(600.0))
                        .max_h(px(640.0))
                        .p_5()
                        .rounded_lg()
                        .bg(rgb(BG_SURFACE))
                        .border_1()
                        .border_color(rgb(ACCENT_BLUE))
                        .flex()
                        .flex_col()
                        .gap_3()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_base()
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .child(format!(
                                            "What's New in Aagedal Photo Agent {}",
                                            env!("CARGO_PKG_VERSION")
                                        )),
                                )
                                .child(
                                    div()
                                        .id("btn-close-whats-new")
                                        .px_3()
                                        .py_1()
                                        .rounded_sm()
                                        .bg(rgb(ACCENT_BLUE))
                                        .text_xs()
                                        .text_color(rgb(0xffffff))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|app, _, _, cx| {
                                            app.show_whats_new_modal = false;
                                            app.whats_new_seen_version =
                                                env!("CARGO_PKG_VERSION").to_string();
                                            app.save_workspace_settings();
                                            cx.notify();
                                        }))
                                        .child("Continue"),
                                ),
                        )
                        .child(
                            div()
                                .id("whats-new-scroll")
                                .flex_1()
                                .overflow_y_scroll()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .children(highlights.into_iter().map(|(title, desc)| {
                                    div()
                                        .p_2p5()
                                        .rounded_md()
                                        .bg(rgb(BG_SURFACE))
                                        .border_1()
                                        .border_color(rgb(0x2a2a32))
                                        .flex()
                                        .flex_col()
                                        .gap(px(3.0))
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(rgb(0x93c5fd))
                                                .child(title),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .child(desc),
                                        )
                                })),
                        ),
                ),
        )
    }

    pub(super) fn edr_overlay_blocked(&self) -> bool {
        self.show_shortcuts_help
            || self.show_raw_metadata_modal
            || self.show_quick_template_modal
            || self.show_whats_new_modal
            || self.show_c2pa_detail_modal
            || self.conflict_review_snapshot.is_some()
            || self.toolbar_popover != ToolbarPopover::None
            || self.context_menu.is_some()
            || self.zoom_level > 1.05
            || self.show_before
    }

    pub(super) fn active_edit_edr_linear(&self) -> Option<Arc<LinearImage>> {
        if self.mode != ViewMode::Edit
            || self.edr_overlay_blocked()
            || self.show_crop_panel
            || self.show_before_split
            || self.show_clipping_overlay
            || self.gamut_proof_target != GamutProofTarget::Off
            || self.hdr_visualize_headroom
            || self.show_mask_overlay
            || self.brush_painting
            || self.selected_layer_id.is_some()
        {
            return None;
        }
        self.rendered_hdr_linear.clone()
    }

    pub(super) fn active_loupe_edr_linear(&self, path: &PathBuf) -> Option<Arc<LinearImage>> {
        if self.mode != ViewMode::Loupe
            || self.edr_overlay_blocked()
            || self.show_face_boxes
            || self.manual_face_draw_mode
        {
            return None;
        }
        self.hdr_preview_cache.get(path).cloned()
    }


}

/// The status-bar key hints, read from the shortcut profile so they never advertise a key that
/// does something else.
fn status_bar_hints(cx: &gpui::App) -> String {
    use crate::keyboard::Command;
    let label = |command| commands::shortcut_label(cx, command);
    let mut parts = vec!["Space: Loupe".to_string()];
    for (command, what) in [
        (Command::OpenInEditor, "Develop"),
        (Command::Organize, "Organize"),
        (Command::CompareTwoImages, "Compare"),
    ] {
        let key = label(command);
        if !key.is_empty() {
            parts.push(format!("{key}: {what}"));
        }
    }
    parts.push("C: Crop (Develop)".to_string());
    parts.push("0-5: Stars".to_string());
    parts.push("6-9: Color".to_string());
    for (command, what) in [(Command::DeleteSelected, "Trash"), (Command::ShortcutsHelp, "Shortcuts")] {
        let key = label(command);
        if !key.is_empty() {
            parts.push(format!("{key}: {what}"));
        }
    }
    parts.push(if cfg!(target_os = "macos") { "⌘Z: Undo" } else { "Ctrl+Z: Undo" }.to_string());
    parts.join("  ")
}
