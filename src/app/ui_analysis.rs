use super::*;

impl PhotoApp {
    /// Compute Meeus/NOAA solar & shadow azimuth telemetry for the active photo's GPS + timestamp.
    pub(super) fn compute_active_analysis_solar_day(&self) -> Option<SolarDay> {
        let (lat, lon, _) = self.primary_photo_gps()?;
        let entry = self.primary_index.and_then(|i| self.photos.get(i))?;
        let ts_str = self
            .technical_map
            .get(&entry.path)
            .and_then(|t| t.captured.as_deref())
            .or_else(|| {
                self.metadata_map
                    .get(&entry.path)
                    .and_then(|m| m.date_created.as_deref())
            })?;
        let ts = parse_exif_or_iso_timestamp_utc(ts_str)?;
        let approx_offset_mins = ((lon / 15.0).round() as i32 * 60).clamp(-12 * 60, 14 * 60);
        calculate_solar_day(ts, lat, lon, approx_offset_mins).ok()
    }

    // -------------------------------------------------------------------------
    // Primary Workspace 6: Image Analysis & OSINT Geolocation
    //   Minimal Icon Header + Left Rail (GPS/C2PA badges) + Pixel / OSINT Map Canvas + Right Inspector
    // -------------------------------------------------------------------------

    pub(super) fn render_analysis_center(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let visible = self.visible_indices();
        let primary_idx = self.primary_index.or_else(|| visible.first().copied());
        let active_entry = primary_idx.and_then(|i| self.photos.get(i));
        let vp_bounds_cell = self.analysis_viewport_bounds.clone();
        let active_gps = self.primary_photo_gps();

        // Compact icon-first Analysis Header Bar
        let header = div()
            .h(px(44.0))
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
            // Left: Mode segmented icon toggle + mode-specific icon tools
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    // Pixel Analysis | OSINT & Evidence
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .p(px(2.0))
                            .rounded_md()
                            .bg(rgb(0x232328))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .children(AnalysisWorkspaceMode::ALL.into_iter().map(|am| {
                                let active = self.analysis_mode == am;
                                let (ic, tip) = match am {
                                    AnalysisWorkspaceMode::PixelAnalysis => (
                                        icons::CONTRAST_HALF,
                                        tr!("Pixel Analysis — RGB channels, ELA residual, Sobel edges, noise, false color IRE"),
                                    ),
                                    AnalysisWorkspaceMode::OsintEvidence => (
                                        icons::GLOBE_LOCATE,
                                        tr!("OSINT & Evidence — interactive geolocation map, reverse geocoding & provenance verification"),
                                    ),
                                };
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "an-mode-{am:?}"
                                    ))))
                                    .h(px(26.0))
                                    .px_2()
                                    .rounded_sm()
                                    .bg(if active {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(0x232328)
                                    })
                                    .flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(if active {
                                        rgb(0xffffff)
                                    } else {
                                        rgb(TEXT_SECONDARY)
                                    })
                                    .cursor_pointer()
                                    .tooltip(make_tooltip(tip))
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        app.analysis_mode = am;
                                        if am == AnalysisWorkspaceMode::OsintEvidence {
                                            if app.analysis_inspector_tab == AnalysisInspectorTab::Scopes {
                                                app.analysis_inspector_tab = AnalysisInspectorTab::Evidence;
                                            }
                                            app.sync_analysis_geo_for_primary(cx);
                                        }
                                        cx.notify();
                                    }))
                                    .child(icons::icon(
                                        ic,
                                        13.0,
                                        if active { 0xffffff } else { TEXT_SECONDARY },
                                    ))
                                    .when(active, |d| {
                                        d.child(match am {
                                            AnalysisWorkspaceMode::PixelAnalysis => tr!("Pixel"),
                                            AnalysisWorkspaceMode::OsintEvidence => tr!("OSINT"),
                                        })
                                    })
                            })),
                    )
                    // Pixel Analysis Dropdowns & Controls (matching SwiftUI AnalysisWorkspaceView)
                    .when(self.analysis_mode == AnalysisWorkspaceMode::PixelAnalysis, |r| {
                        let ch_col = match self.analysis_channel {
                            AnalysisPixelChannel::Rgb => TEXT_PRIMARY,
                            AnalysisPixelChannel::Red => 0xf87171,
                            AnalysisPixelChannel::Green => 0x4ade80,
                            AnalysisPixelChannel::Blue => 0x60a5fa,
                            AnalysisPixelChannel::Luma => 0xd4d4d8,
                        };
                        let ch_pop = self.toolbar_popover == ToolbarPopover::AnalysisChannel;
                        let vm_pop = self.toolbar_popover == ToolbarPopover::AnalysisView;
                        let ch_bounds = self.analysis_channel_btn_bounds.clone();
                        let vm_bounds = self.analysis_view_btn_bounds.clone();
                        r.child(
                            div()
                                .id("an-channel-menu")
                                .relative()
                                .h(px(26.0))
                                .px_2()
                                .rounded_sm()
                                .bg(if ch_pop {
                                    rgb(0x253858)
                                } else {
                                    rgb(BG_CARD)
                                })
                                .border_1()
                                .border_color(if ch_pop {
                                    rgb(ACCENT_BLUE)
                                } else if self.analysis_channel != AnalysisPixelChannel::Rgb {
                                    rgb(ch_col)
                                } else {
                                    rgb(BORDER_SUBTLE)
                                })
                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                .flex()
                                .items_center()
                                .gap(px(5.0))
                                .text_xs()
                                .text_color(rgb(ch_col))
                                .cursor_pointer()
                                .tooltip(make_tooltip(tr!("Select color channel for pixel analysis")))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.toolbar_popover =
                                        if app.toolbar_popover == ToolbarPopover::AnalysisChannel {
                                            ToolbarPopover::None
                                        } else {
                                            ToolbarPopover::AnalysisChannel
                                        };
                                    cx.notify();
                                }))
                                .child(
                                    canvas(
                                        move |bounds, _, _| {
                                            ch_bounds.set(bounds);
                                        },
                                        |_, _, _, _| {},
                                    )
                                    .absolute()
                                    .inset_0(),
                                )
                                .child(self.analysis_channel.label())
                                .child(icons::icon(icons::CHEVRON_DOWN, 9.5, TEXT_MUTED)),
                        )
                        .child(
                            div()
                                .id("an-view-menu")
                                .relative()
                                .h(px(26.0))
                                .px_2()
                                .rounded_sm()
                                .bg(if vm_pop || self.analysis_view_mode != AnalysisPixelViewMode::Normal {
                                    rgb(0x253858)
                                } else {
                                    rgb(BG_CARD)
                                })
                                .border_1()
                                .border_color(
                                    if vm_pop || self.analysis_view_mode != AnalysisPixelViewMode::Normal {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    },
                                )
                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                .flex()
                                .items_center()
                                .gap(px(5.0))
                                .text_xs()
                                .text_color(rgb(TEXT_PRIMARY))
                                .cursor_pointer()
                                .tooltip(make_tooltip(tr!("Select forensic pixel inspection view")))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.toolbar_popover =
                                        if app.toolbar_popover == ToolbarPopover::AnalysisView {
                                            ToolbarPopover::None
                                        } else {
                                            ToolbarPopover::AnalysisView
                                        };
                                    cx.notify();
                                }))
                                .child(
                                    canvas(
                                        move |bounds, _, _| {
                                            vm_bounds.set(bounds);
                                        },
                                        |_, _, _, _| {},
                                    )
                                    .absolute()
                                    .inset_0(),
                                )
                                .child(self.analysis_view_mode.label())
                                .child(icons::icon(icons::CHEVRON_DOWN, 9.5, TEXT_MUTED)),
                        )
                        .when(self.analysis_view_mode == AnalysisPixelViewMode::LevelSweep, |row| {
                            row.child(
                                div()
                                    .h(px(26.0))
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .px_1()
                                    .rounded_sm()
                                    .bg(rgb(0x232328))
                                    .border_1()
                                    .border_color(rgb(BORDER_SUBTLE))
                                    .text_xs()
                                    .child(
                                        div()
                                            .id("an-sweep-down")
                                            .size(px(18.0))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .tooltip(make_tooltip(tr!("Level Sweep −16")))
                                            .on_click(cx.listener(|app, _, window, cx| {
                                                app.analysis_sweep_center =
                                                    app.analysis_sweep_center.saturating_sub(16);
                                                app.refresh_analysis_render(window);
                                                cx.notify();
                                            }))
                                            .child(icons::icon(icons::MINUS_SMALL, 11.0, TEXT_PRIMARY)),
                                    )
                                    .child(
                                        div()
                                            .id("an-sweep-val")
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .tooltip(make_tooltip(tr!("Level Sweep luminance center (0–255)")))
                                            .child(format!("{}", self.analysis_sweep_center)),
                                    )
                                    .child(
                                        div()
                                            .id("an-sweep-up")
                                            .size(px(18.0))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .tooltip(make_tooltip(tr!("Level Sweep +16")))
                                            .on_click(cx.listener(|app, _, window, cx| {
                                                app.analysis_sweep_center =
                                                    app.analysis_sweep_center.saturating_add(16);
                                                app.refresh_analysis_render(window);
                                                cx.notify();
                                            }))
                                            .child(icons::icon(icons::PLUS_SMALL, 11.0, TEXT_PRIMARY)),
                                    ),
                            )
                        })
                        .child(
                            div()
                                .id("an-compare-toggle")
                                .h(px(26.0))
                                .px_2()
                                .rounded_sm()
                                .bg(if self.analysis_compare {
                                    rgb(0x253858)
                                } else {
                                    rgb(BG_CARD)
                                })
                                .border_1()
                                .border_color(if self.analysis_compare {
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
                                .tooltip(make_tooltip(tr!("Split Compare: Original vs Analyzed")))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.analysis_compare = !app.analysis_compare;
                                    cx.notify();
                                }))
                                .child(icons::icon(icons::SPLIT_COMPARE, 12.0, TEXT_PRIMARY))
                                .child(tr!("Compare")),
                        )
                        .child(
                            div()
                                .id("an-loupe-toggle")
                                .h(px(26.0))
                                .px_2()
                                .rounded_sm()
                                .bg(if self.analysis_loupe {
                                    rgb(0x253858)
                                } else {
                                    rgb(BG_CARD)
                                })
                                .border_1()
                                .border_color(if self.analysis_loupe {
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
                                .tooltip(make_tooltip(tr!("Pixel Sampler Loupe — hover image for RGB & Luma readout")))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.analysis_loupe = !app.analysis_loupe;
                                    cx.notify();
                                }))
                                .child(icons::icon(icons::CROSSHAIR, 12.0, TEXT_PRIMARY))
                                .child(tr!("Loupe")),
                        )
                        // Nearest-Neighbor pixel scaling toggle (PR #149, default ON)
                        .child(
                            div()
                                .id("an-nearest-toggle")
                                .h(px(26.0))
                                .px_2()
                                .rounded_sm()
                                .bg(if self.analysis_nearest_neighbor {
                                    rgb(0x253858)
                                } else {
                                    rgb(BG_CARD)
                                })
                                .border_1()
                                .border_color(if self.analysis_nearest_neighbor {
                                    rgb(ACCENT_BLUE)
                                } else {
                                    rgb(BORDER_SUBTLE)
                                })
                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                .flex()
                                .items_center()
                                .text_xs()
                                .text_color(rgb(TEXT_PRIMARY))
                                .cursor_pointer()
                                .tooltip(make_tooltip(
                                    tr!("Nearest-neighbor pixel scaling (crisp 1:1 forensic pixel grid)"),
                                ))
                                .on_click(cx.listener(|app, _, window, cx| {
                                    app.analysis_nearest_neighbor = !app.analysis_nearest_neighbor;
                                    app.analysis_rendered_key = None;
                                    app.refresh_analysis_render(window);
                                    cx.notify();
                                }))
                                .child(tr!("Nearest")),
                        )
                        // Original vs Developed toggle (when active photo has Develop edits)
                        .when(
                            active_entry.is_some_and(|e| {
                                self.edits
                                    .get(&e.path)
                                    .is_some_and(|ed| !ed.is_identity())
                            }),
                            |r2| {
                                r2.child(
                                    div()
                                        .id("an-dev-toggle")
                                        .h(px(26.0))
                                        .px_2()
                                        .rounded_sm()
                                        .bg(if self.analysis_show_developed {
                                            rgb(0x28213d)
                                        } else {
                                            rgb(BG_CARD)
                                        })
                                        .border_1()
                                        .border_color(if self.analysis_show_developed {
                                            rgb(0x7c5fd4)
                                        } else {
                                            rgb(BORDER_SUBTLE)
                                        })
                                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                        .flex()
                                        .items_center()
                                        .text_xs()
                                        .text_color(if self.analysis_show_developed {
                                            rgb(0xd8b4fe)
                                        } else {
                                            rgb(TEXT_SECONDARY)
                                        })
                                        .cursor_pointer()
                                        .tooltip(make_tooltip(
                                            tr!("Toggle analyzing Original camera pixels vs Developed edits"),
                                        ))
                                        .on_click(cx.listener(|app, _, window, cx| {
                                            app.analysis_show_developed =
                                                !app.analysis_show_developed;
                                            app.analysis_rendered_key = None;
                                            app.refresh_analysis_render(window);
                                            cx.notify();
                                        }))
                                        .child(if self.analysis_show_developed {
                                            tr!("Developed")
                                        } else {
                                            tr!("Original")
                                        }),
                                )
                            },
                        )
                        // Photo Markup Tool Strip (Select | Box | Pin # | Measure)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .p(px(1.5))
                                .rounded_sm()
                                .bg(rgb(0x232328))
                                .border_1()
                                .border_color(rgb(BORDER_SUBTLE))
                                .gap(px(1.0))
                                .children(AnalysisAnnotationTool::ALL.into_iter().map(|tool| {
                                    let active = self.analysis_ann_tool == tool;
                                    div()
                                        .id(ElementId::Name(SharedString::from(format!(
                                            "an-ann-tool-{tool:?}"
                                        ))))
                                        .h(px(22.0))
                                        .px_1p5()
                                        .rounded_sm()
                                        .bg(if active {
                                            rgb(0x253858)
                                        } else {
                                            rgb(0x232328)
                                        })
                                        .flex()
                                        .items_center()
                                        .text_size(px(10.0))
                                        .text_color(if active {
                                            rgb(0x93c5fd)
                                        } else {
                                            rgb(TEXT_SECONDARY)
                                        })
                                        .cursor_pointer()
                                        .tooltip(make_tooltip(match super::analysis_keys::key_for_tool(tool) {
                                            Some(key) => tr!("Markup tool: %1$@ (%2$@)", tool.label(), key),
                                            None => tr!("Markup tool: %@", tool.label()),
                                        }))
                                        .on_click(cx.listener(move |app, _, _, cx| {
                                            app.analysis_ann_tool = tool;
                                            cx.notify();
                                        }))
                                        .child(tool.label())
                                })),
                        )
                        .when(self.analysis_region.is_some(), |r| {
                            r.child(
                                div()
                                    .id("an-clear-region")
                                    .size(px(26.0))
                                    .rounded_sm()
                                    .bg(rgb(0x1f3640))
                                    .border_1()
                                    .border_color(rgb(0x22d3ee))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .tooltip(make_tooltip(tr!("Clear Scope Region (Esc)")))
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.clear_analysis_region(window, cx);
                                    }))
                                    .child(icons::icon(icons::CLOSE_X, 11.5, 0x67e8f9)),
                            )
                        })
                    })
                    // OSINT Geolocation Map Icon Controls
                    .when(self.analysis_mode == AnalysisWorkspaceMode::OsintEvidence, |r| {
                        r.child(
                            div()
                                .id("an-osint-split")
                                .size(px(26.0))
                                .rounded_sm()
                                .bg(if self.analysis_map_split {
                                    rgb(0x253858)
                                } else {
                                    rgb(BG_CARD)
                                })
                                .border_1()
                                .border_color(if self.analysis_map_split {
                                    rgb(ACCENT_BLUE)
                                } else {
                                    rgb(BORDER_SUBTLE)
                                })
                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .tooltip(make_tooltip(tr!("Toggle Photo + Map split workspace")))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.analysis_map_split = !app.analysis_map_split;
                                    cx.notify();
                                }))
                                .child(icons::icon(icons::SPLIT_RIGHT, 13.0, TEXT_PRIMARY)),
                        )
                        .child(
                            div()
                                .id("an-osint-folder-pins")
                                .size(px(26.0))
                                .rounded_sm()
                                .bg(if self.analysis_map_show_folder_pins {
                                    rgb(0x1b333a)
                                } else {
                                    rgb(BG_CARD)
                                })
                                .border_1()
                                .border_color(if self.analysis_map_show_folder_pins {
                                    rgb(0x22d3ee)
                                } else {
                                    rgb(BORDER_SUBTLE)
                                })
                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .tooltip(make_tooltip(tr!("Show all geotagged folder photos on map")))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.analysis_map_show_folder_pins = !app.analysis_map_show_folder_pins;
                                    cx.notify();
                                }))
                                .child(icons::icon(
                                    icons::MAP_PIN,
                                    13.0,
                                    if self.analysis_map_show_folder_pins {
                                        0x22d3ee
                                    } else {
                                        TEXT_SECONDARY
                                    },
                                )),
                        )
                        .child(
                            div()
                                .id("an-osint-solar-rays")
                                .h(px(26.0))
                                .px_1p5()
                                .rounded_sm()
                                .bg(if self.analysis_map_show_solar_rays {
                                    rgb(0x362b14)
                                } else {
                                    rgb(BG_CARD)
                                })
                                .border_1()
                                .border_color(if self.analysis_map_show_solar_rays {
                                    rgb(0xfbbf24)
                                } else {
                                    rgb(BORDER_SUBTLE)
                                })
                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .text_xs()
                                .text_color(if self.analysis_map_show_solar_rays {
                                    rgb(0xfde68a)
                                } else {
                                    rgb(TEXT_SECONDARY)
                                })
                                .cursor_pointer()
                                .tooltip(make_tooltip(
                                    tr!("Toggle graphical Sun & Shadow azimuth ray overlay on OSINT map"),
                                ))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.analysis_map_show_solar_rays =
                                        !app.analysis_map_show_solar_rays;
                                    cx.notify();
                                }))
                                .child(tr!("Sun Rays")),
                        )
                        .child(
                            div()
                                .id("an-osint-revgeo")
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
                                .tooltip(make_tooltip(tr!("Refresh reverse geocode (OpenStreetMap Nominatim)")))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    if let Some((lat, lon)) = app
                                        .analysis_probed_coord
                                        .or_else(|| app.primary_photo_gps().map(|(a, b, _)| (a, b)))
                                    {
                                        app.request_reverse_geocode(lat, lon, None, None, true, cx);
                                    }
                                }))
                                .child(icons::icon(icons::REFINE, 12.5, 0x93c5fd)),
                        )
                    }),
            )
            // Right: Verify ▾ + Report .md + Zoom + Close icon
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child({
                        let ver_pop = self.toolbar_popover == ToolbarPopover::AnalysisVerify;
                        let ver_bounds = self.analysis_verify_btn_bounds.clone();
                        div()
                            .id("an-verify-menu")
                            .relative()
                            .h(px(26.0))
                            .px_2()
                            .rounded_sm()
                            .bg(if ver_pop {
                                rgb(0x253858)
                            } else {
                                rgb(BG_CARD)
                            })
                            .border_1()
                            .border_color(if ver_pop {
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
                                tr!("External Verification Links (C2PA, Meta Content Seal, Google SynthID, ImageWhisperer, Maps)"),
                            ))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.toolbar_popover =
                                    if app.toolbar_popover == ToolbarPopover::AnalysisVerify {
                                        ToolbarPopover::None
                                    } else {
                                        ToolbarPopover::AnalysisVerify
                                    };
                                cx.notify();
                            }))
                            .child(
                                canvas(
                                    move |bounds, _, _| {
                                        ver_bounds.set(bounds);
                                    },
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            )
                            .child(icons::icon(icons::SHIELD_CHECK, 12.0, 0x86efac))
                            .child(tr!("Verify"))
                            .child(icons::icon(icons::CHEVRON_DOWN, 9.0, TEXT_MUTED))
                    })
                    .when_some(active_entry.map(|e| e.path.clone()), |r, active_path| {
                        let active_path_md = active_path.clone();
                        let active_path_pdf = active_path.clone();
                        let active_path_arch = active_path;
                        r.child(
                            div()
                                .id("an-export-report")
                                .h(px(26.0))
                                .px_2()
                                .rounded_sm()
                                .bg(rgb(BG_CARD))
                                .border_1()
                                .border_color(rgb(BORDER_SUBTLE))
                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .text_xs()
                                .text_color(rgb(TEXT_PRIMARY))
                                .cursor_pointer()
                                .tooltip(make_tooltip(
                                    tr!("Export Forensic Analysis Report (.md) next to this photo"),
                                ))
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    let active_path = active_path_md.clone();
                                    let meta = app
                                        .metadata_map
                                        .get(&active_path)
                                        .cloned()
                                        .unwrap_or_default();
                                    let tech = app
                                        .technical_map
                                        .get(&active_path)
                                        .cloned()
                                        .unwrap_or_default();
                                    let sha = app
                                        .analysis_sha256_cache
                                        .get(&active_path)
                                        .map(String::as_str);
                                    let geo = app
                                        .primary_photo_gps()
                                        .map(|(lat, lon, _)| geocode_cache_key(lat, lon))
                                        .and_then(|k| app.geocode_cache.get(&k));
                                    let findings = build_evidence_findings(
                                        &active_path,
                                        &meta,
                                        &tech,
                                        sha,
                                        geo,
                                        false,
                                    );
                                    let pk = active_path.to_string_lossy().to_string();
                                    let notes = app
                                        .analysis_notes
                                        .notes_by_path
                                        .get(&pk)
                                        .cloned()
                                        .unwrap_or_default();
                                    let anns = app
                                        .analysis_annotations
                                        .by_path
                                        .get(&pk)
                                        .cloned()
                                        .unwrap_or_default();
                                    let fname = active_path
                                        .file_name()
                                        .and_then(|s| s.to_str())
                                        .unwrap_or("photo");
                                    let dims = if tech.width > 0 && tech.height > 0 {
                                        Some((tech.width, tech.height))
                                    } else {
                                        None
                                    };
                                    let md = build_analysis_report_markdown(
                                        fname,
                                        &active_path,
                                        &findings,
                                        &anns,
                                        &notes,
                                        dims,
                                    );
                                    let stem = active_path
                                        .file_stem()
                                        .and_then(|s| s.to_str())
                                        .unwrap_or("photo");
                                    let out_path = active_path
                                        .parent()
                                        .unwrap_or_else(|| Path::new("."))
                                        .join(format!("{stem}_analysis_report.md"));
                                    match std::fs::write(&out_path, md) {
                                        Ok(()) => {
                                            app.status_message = tr!(
                                                "Exported forensic report → %@",
                                                out_path
                                                    .file_name()
                                                    .and_then(|s| s.to_str())
                                                    .unwrap_or("report.md")
                                            );
                                        }
                                        Err(e) => {
                                            app.status_message =
                                                tr!("Failed to write report: %@", e);
                                        }
                                    }
                                    cx.notify();
                                }))
                                .child(icons::icon(icons::STRUCTURED_DOC, 11.5, TEXT_SECONDARY))
                                .child("MD"),
                        )
                        .child({
                            let active_path_pdf = active_path_pdf.clone();
                            div()
                                .id("an-export-pdf")
                                .h(px(26.0))
                                .px_2()
                                .rounded_sm()
                                .bg(rgb(0x20324a))
                                .border_1()
                                .border_color(rgb(ACCENT_BLUE))
                                .hover(|s| s.bg(rgb(0x284162)))
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .text_xs()
                                .text_color(rgb(0x93c5fd))
                                .cursor_pointer()
                                .tooltip(make_tooltip(
                                    tr!("Export multi-page annotated Forensic PDF Report with Region Close-Ups"),
                                ))
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    let meta = app
                                        .metadata_map
                                        .get(&active_path_pdf)
                                        .cloned()
                                        .unwrap_or_default();
                                    let tech = app
                                        .technical_map
                                        .get(&active_path_pdf)
                                        .cloned()
                                        .unwrap_or_default();
                                    let sha = app
                                        .analysis_sha256_cache
                                        .get(&active_path_pdf)
                                        .map(String::as_str);
                                    let geo = app
                                        .primary_photo_gps()
                                        .map(|(lat, lon, _)| geocode_cache_key(lat, lon))
                                        .and_then(|k| app.geocode_cache.get(&k));
                                    let findings = build_evidence_findings(
                                        &active_path_pdf,
                                        &meta,
                                        &tech,
                                        sha,
                                        geo,
                                        false,
                                    );
                                    let pk = active_path_pdf.to_string_lossy().to_string();
                                    let notes = app
                                        .analysis_notes
                                        .notes_by_path
                                        .get(&pk)
                                        .cloned()
                                        .unwrap_or_default();
                                    let anns = app
                                        .analysis_annotations
                                        .by_path
                                        .get(&pk)
                                        .cloned()
                                        .unwrap_or_default();
                                    let solar_day = app.compute_active_analysis_solar_day();
                                    let fname = active_path_pdf
                                        .file_name()
                                        .and_then(|s| s.to_str())
                                        .unwrap_or("photo");
                                    let src_ref = app
                                        .analysis_scope_full_bgra
                                        .as_ref()
                                        .map(|(b, w, h)| (b.as_slice(), *w, *h));
                                    let opts = AnalysisPdfReportOptions {
                                        closeup_columns: app.analysis_closeup_cols.clamp(1, 2),
                                        ..Default::default()
                                    };
                                    match render_analysis_pdf_report(
                                        fname,
                                        &active_path_pdf,
                                        src_ref,
                                        &findings,
                                        &anns,
                                        &notes,
                                        solar_day.as_ref(),
                                        opts,
                                    ) {
                                        Ok(pdf_bytes) => {
                                            let stem = active_path_pdf
                                                .file_stem()
                                                .and_then(|s| s.to_str())
                                                .unwrap_or("photo");
                                            let out_path = active_path_pdf
                                                .parent()
                                                .unwrap_or_else(|| Path::new("."))
                                                .join(format!("{stem}_analysis_report.pdf"));
                                            match std::fs::write(&out_path, pdf_bytes) {
                                                Ok(()) => {
                                                    app.status_message = tr!(
                                                        "Exported PDF forensic report → %@",
                                                        out_path
                                                            .file_name()
                                                            .and_then(|s| s.to_str())
                                                            .unwrap_or("report.pdf")
                                                    );
                                                }
                                                Err(e) => {
                                                    app.status_message =
                                                        tr!("Failed to write PDF: %@", e);
                                                }
                                            }
                                        }
                                        Err(e) => {
                                            app.status_message =
                                                tr!("PDF generation error: %@", e);
                                        }
                                    }
                                    cx.notify();
                                }))
                                .child("PDF")
                        })
                        .child({
                            let active_path_jpg = active_path_pdf.clone();
                            div()
                                .id("an-export-evidence-jpg")
                                .h(px(26.0))
                                .px_2()
                                .rounded_sm()
                                .bg(rgb(BG_CARD))
                                .border_1()
                                .border_color(rgb(BORDER_SUBTLE))
                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .text_xs()
                                .text_color(rgb(TEXT_PRIMARY))
                                .cursor_pointer()
                                .tooltip(make_tooltip(
                                    tr!("Export standalone Annotated Evidence JPEG with burned-in annotations"),
                                ))
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    let Some((ref bgra, w, h)) = app.analysis_scope_full_bgra else {
                                        app.status_message =
                                            tr!("Load an image in Analysis before exporting Evidence JPEG")
                                                .to_string();
                                        cx.notify();
                                        return;
                                    };
                                    let pk = active_path_jpg.to_string_lossy().to_string();
                                    let anns = app
                                        .analysis_annotations
                                        .by_path
                                        .get(&pk)
                                        .cloned()
                                        .unwrap_or_default();
                                    match render_analysis_evidence_jpeg(bgra, w, h, &anns, 92) {
                                        Ok(jpg_bytes) => {
                                            let stem = active_path_jpg
                                                .file_stem()
                                                .and_then(|s| s.to_str())
                                                .unwrap_or("photo");
                                            let out_path = active_path_jpg
                                                .parent()
                                                .unwrap_or_else(|| Path::new("."))
                                                .join(format!("{stem}_evidence.jpg"));
                                            match std::fs::write(&out_path, jpg_bytes) {
                                                Ok(()) => {
                                                    app.status_message = tr!(
                                                        "Exported Annotated Evidence JPEG → %@",
                                                        out_path
                                                            .file_name()
                                                            .and_then(|s| s.to_str())
                                                            .unwrap_or("evidence.jpg")
                                                    );
                                                }
                                                Err(e) => {
                                                    app.status_message = tr!(
                                                        "Failed to write Evidence JPEG: %@", e
                                                    );
                                                }
                                            }
                                        }
                                        Err(e) => {
                                            app.status_message =
                                                tr!("Evidence JPEG error: %@", e);
                                        }
                                    }
                                    cx.notify();
                                }))
                                .child("JPG")
                        })
                        .child({
                            let active_path_arch = active_path_arch.clone();
                            div()
                                .id("an-export-archive")
                                .h(px(26.0))
                                .px_1p5()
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
                                .tooltip(make_tooltip(
                                    tr!("Save / Load portable .analysis project archive (click exports, Shift+click imports adjacent .analysis)"),
                                ))
                                .on_click(cx.listener(move |app, ev: &gpui::ClickEvent, _, cx| {
                                    let stem = active_path_arch
                                        .file_stem()
                                        .and_then(|s| s.to_str())
                                        .unwrap_or("case");
                                    let arch_path = active_path_arch
                                        .parent()
                                        .unwrap_or_else(|| Path::new("."))
                                        .join(format!("{stem}.analysis"));
                                    let pk = active_path_arch.to_string_lossy().to_string();
                                    if ev.modifiers().shift {
                                        match import_analysis_archive(&arch_path) {
                                            Ok(loaded) => {
                                                app.analysis_view_mode = loaded.pixel_view_mode;
                                                app.analysis_channel = loaded.pixel_channel;
                                                app.analysis_sweep_center = loaded.sweep_center;
                                                app.analysis_annotations
                                                    .by_path
                                                    .insert(pk.clone(), loaded.annotations);
                                                app.analysis_notes
                                                    .notes_by_path
                                                    .insert(pk, loaded.notes);
                                                app.commit_analysis_annotations();
                                                save_analysis_notes(&app.analysis_notes);
                                                app.status_message = tr!(
                                                    "Imported .analysis archive ← %@.analysis",
                                                    stem
                                                );
                                            }
                                            Err(e) => {
                                                app.status_message =
                                                    tr!("Import .analysis failed: %@", e);
                                            }
                                        }
                                    } else {
                                        let archive = AnalysisProjectArchive {
                                            source_file_name: active_path_arch
                                                .file_name()
                                                .and_then(|s| s.to_str())
                                                .unwrap_or("photo")
                                                .to_string(),
                                            source_path: pk.clone(),
                                            source_sha256: app
                                                .analysis_sha256_cache
                                                .get(&active_path_arch)
                                                .cloned(),
                                            pixel_view_mode: app.analysis_view_mode,
                                            pixel_channel: app.analysis_channel,
                                            sweep_center: app.analysis_sweep_center,
                                            compare_source_path: app
                                                .analysis_compare_index
                                                .and_then(|i| app.photos.get(i))
                                                .map(|p| p.path.to_string_lossy().to_string()),
                                            annotations: app
                                                .analysis_annotations
                                                .by_path
                                                .get(&pk)
                                                .cloned()
                                                .unwrap_or_default(),
                                            notes: app
                                                .analysis_notes
                                                .notes_by_path
                                                .get(&pk)
                                                .cloned()
                                                .unwrap_or_default(),
                                            solar_day: app.compute_active_analysis_solar_day(),
                                            ..Default::default()
                                        };
                                        match export_analysis_archive(&archive, &arch_path) {
                                            Ok(()) => {
                                                app.status_message = tr!(
                                                    "Saved .analysis archive → %@.analysis (Shift+click to re-import)",
                                                    stem
                                                );
                                            }
                                            Err(e) => {
                                                app.status_message =
                                                    tr!("Export .analysis failed: %@", e);
                                            }
                                        }
                                    }
                                    cx.notify();
                                }))
                                .child(".analysis")
                        })
                        .child(
                            div()
                                .id("an-toggle-compare")
                                .h(px(26.0))
                                .px_1p5()
                                .rounded_sm()
                                .bg(if self.analysis_compare_enabled {
                                    rgb(0x253858)
                                } else {
                                    rgb(BG_CARD)
                                })
                                .border_1()
                                .border_color(if self.analysis_compare_enabled {
                                    rgb(ACCENT_BLUE)
                                } else {
                                    rgb(BORDER_SUBTLE)
                                })
                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .text_xs()
                                .text_color(if self.analysis_compare_enabled {
                                    rgb(0x93c5fd)
                                } else {
                                    rgb(TEXT_SECONDARY)
                                })
                                .cursor_pointer()
                                .tooltip(make_tooltip(
                                    tr!("Toggle Two-Image Forensic Compare & Dual Loupe (100% + 400%)"),
                                ))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.analysis_compare_enabled = !app.analysis_compare_enabled;
                                    if app.analysis_compare_enabled
                                        && app.analysis_compare_index.is_none()
                                        && app.photos.len() > 1
                                    {
                                        let cur = app.primary_index.unwrap_or(0);
                                        app.analysis_compare_index =
                                            Some((cur + 1) % app.photos.len());
                                    }
                                    cx.notify();
                                }))
                                .child(tr!("Compare")),
                        )
                    })
                    .when(self.analysis_mode == AnalysisWorkspaceMode::PixelAnalysis, |r| {
                        r.child(
                            div()
                                .id("an-zoom-fit")
                                .h(px(26.0))
                                .px_2()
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
                                .tooltip(make_tooltip(tr!("Reset Zoom to Fit (Esc)")))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.reset_zoom_pan();
                                    cx.notify();
                                }))
                                .child(format!("{:.0}%", self.zoom_level * 100.0)),
                        )
                    })
                    .child(
                        div()
                            .id("an-close")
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
                            .tooltip(make_tooltip(tr!("Return to Organize workspace (Esc)")))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.return_to_organize_workspace(cx);
                            }))
                            .child(icons::icon(icons::CLOSE_X, 13.0, TEXT_PRIMARY)),
                    ),
            );

        // Left Vertical Image Rail (104px) with GPS + C2PA status dots and tooltips
        let image_rail = div()
            .id("analysis-image-rail")
            .w(px(104.0))
            .h_full()
            .flex_shrink_0()
            .bg(rgb(0x18181c))
            .border_r_1()
            .border_color(rgb(0x2d2d33))
            .overflow_y_scroll()
            .p_2()
            .flex()
            .flex_col()
            .gap_1p5()
            .children(visible.iter().copied().filter_map(|idx| {
                let entry = self.photos.get(idx)?;
                let active = primary_idx == Some(idx);
                let thumb = self.thumbnails.get(&entry.path);
                let meta_i = self.metadata_map.get(&entry.path);
                let tech_i = self.technical_map.get(&entry.path);
                let has_gps = meta_i
                    .and_then(|m| m.gps_latitude)
                    .or_else(|| tech_i.and_then(|t| t.gps_latitude))
                    .is_some();
                let has_c2pa = tech_i.map(|t| t.has_c2pa).unwrap_or(false);
                let rail_tip = format!(
                    "{}{}{}",
                    entry.file_name,
                    if has_gps { " · GPS" } else { "" },
                    if has_c2pa { " · C2PA" } else { "" }
                );
                Some(
                    div()
                        .id(ElementId::Name(SharedString::from(format!("an-rail-{idx}"))))
                        .p(px(3.0))
                        .rounded_sm()
                        .bg(if active {
                            rgb(0x24344e)
                        } else {
                            rgb(0x1f1f24)
                        })
                        .border_1()
                        .border_color(if active {
                            rgb(ACCENT_BLUE)
                        } else {
                            rgb(0x2b2b33)
                        })
                        .cursor_pointer()
                        .tooltip(make_tooltip(rail_tip))
                        .flex()
                        .flex_col()
                        .gap(px(3.0))
                        .on_click(cx.listener(move |app, _, window, cx| {
                            app.active_input = None;
                            app.selected_indices.clear();
                            app.selected_indices.insert(idx);
                            app.primary_index = Some(idx);
                            app.sync_form_from_selection();
                            app.analysis_region = None;
                            app.reset_zoom_pan();
                            app.refresh_analysis_render(window);
                            app.sync_analysis_geo_for_primary(cx);
                            cx.notify();
                        }))
                        .child(
                            div()
                                .relative()
                                .w_full()
                                .h(px(60.0))
                                .rounded_sm()
                                .overflow_hidden()
                                .bg(rgb(0x101012))
                                .flex()
                                .items_center()
                                .justify_center()
                                .when_some(thumb, |d, t| {
                                    d.child(
                                        img(t.image.clone())
                                            .size_full()
                                            .object_fit(ObjectFit::Cover),
                                    )
                                })
                                .when(has_gps || has_c2pa, |d| {
                                    d.child(
                                        div()
                                            .absolute()
                                            .top(px(3.0))
                                            .right(px(3.0))
                                            .flex()
                                            .gap(px(2.0))
                                            .when(has_gps, |r| {
                                                r.child(
                                                    div()
                                                        .size(px(6.0))
                                                        .rounded_full()
                                                        .bg(rgb(0x22c55e))
                                                        .border_1()
                                                        .border_color(rgb(0x0b1016)),
                                                )
                                            })
                                            .when(has_c2pa, |r| {
                                                r.child(
                                                    div()
                                                        .size(px(6.0))
                                                        .rounded_full()
                                                        .bg(rgb(0x14b8a6))
                                                        .border_1()
                                                        .border_color(rgb(0x0b1016)),
                                                )
                                            }),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(9.5))
                                .text_color(if active {
                                    rgb(0xffffff)
                                } else {
                                    rgb(TEXT_SECONDARY)
                                })
                                .child(entry.file_name.clone()),
                        ),
                )
            }));

        // Center Workspace (Pixel Canvas OR OSINT Interactive Map) + Right Inspector
        let body_detail = if let Some(entry) = active_entry {
            let path = entry.path.clone();
            let meta = self.metadata_map.get(&path).cloned().unwrap_or_default();
            let tech = self.technical_map.get(&path).cloned().unwrap_or_default();
            let sha_opt = self.analysis_sha256_cache.get(&path).map(String::as_str);
            let active_coord = active_gps.map(|(lat, lon, _)| (lat, lon));
            let active_geo = active_coord
                .map(|(lat, lon)| geocode_cache_key(lat, lon))
                .and_then(|k| self.geocode_cache.get(&k))
                .cloned();
            let probed_geo = self
                .analysis_probed_coord
                .map(|(lat, lon)| geocode_cache_key(lat, lon))
                .and_then(|k| self.geocode_cache.get(&k))
                .cloned();
            let findings = build_evidence_findings(
                &path,
                &meta,
                &tech,
                sha_opt,
                active_geo.as_ref(),
                true,
            );
            let orig_img = self.thumbnails.get(&path).map(|t| t.image.clone());
            let analyzed_img = self.analysis_rendered_image.clone().or_else(|| orig_img.clone());
            let path_key = path.to_string_lossy().to_string();
            let notes_list: Vec<String> = self
                .analysis_notes
                .notes_by_path
                .get(&path_key)
                .cloned()
                .unwrap_or_default();
            let anns_list: Vec<AnalysisAnnotation> = self
                .analysis_annotations
                .by_path
                .get(&path_key)
                .cloned()
                .unwrap_or_default();

            let canvas_area = if self.analysis_mode == AnalysisWorkspaceMode::OsintEvidence {
                // Collect secondary folder pins for other geotagged photos
                let secondary_pins: Vec<(usize, f64, f64, String)> = if self.analysis_map_show_folder_pins {
                    visible
                        .iter()
                        .copied()
                        .filter(|&i| Some(i) != primary_idx)
                        .filter_map(|i| {
                            let e = self.photos.get(i)?;
                            let m = self.metadata_map.get(&e.path);
                            let t = self.technical_map.get(&e.path);
                            let lat = m.and_then(|x| x.gps_latitude).or_else(|| t.and_then(|x| x.gps_latitude))?;
                            let lon = m.and_then(|x| x.gps_longitude).or_else(|| t.and_then(|x| x.gps_longitude))?;
                            let cap = t.and_then(|x| x.captured.as_deref()).unwrap_or("");
                            let tip = if cap.is_empty() {
                                format!("{} · {lat:.4}, {lon:.4}", e.file_name)
                            } else {
                                format!("{} · {cap} · {lat:.4}, {lon:.4}", e.file_name)
                            };
                            Some((i, lat, lon, tip))
                        })
                        .collect()
                } else {
                    Vec::new()
                };

                let readout_geo = probed_geo.as_ref().or(active_geo.as_ref());
                let probed_coord = self.analysis_probed_coord;

                div()
                    .flex_1()
                    .h_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .bg(rgb(0x101013))
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .p_2p5()
                            .flex()
                            .gap_2p5()
                            .when(self.analysis_map_split, |row| {
                                row.child(
                                    div()
                                        .w(relative(0.42))
                                        .h_full()
                                        .rounded_md()
                                        .overflow_hidden()
                                        .bg(rgb(0x131317))
                                        .border_1()
                                        .border_color(rgb(0x282830))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .p_2()
                                        .when_some(orig_img.clone(), |d, im| {
                                            d.child(img(im).size_full().object_fit(ObjectFit::Contain))
                                        }),
                                )
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .h_full()
                                    .relative()
                                    .flex()
                                    .flex_col()
                                    .child(self.render_interactive_map(
                                        MapPanelId::Analysis,
                                        None,
                                        active_coord,
                                        &secondary_pins,
                                        probed_coord,
                                        cx,
                                    ))
                                    // Floating status pill when photo lacks embedded GPS or when probing a coordinate
                                    .when(active_coord.is_none() && probed_coord.is_none(), |c| {
                                        c.child(
                                            div()
                                                .id("osint-no-gps-pill")
                                                .absolute()
                                                .top(px(8.0))
                                                .left(px(8.0))
                                                .px_2()
                                                .py(px(3.0))
                                                .rounded_sm()
                                                .bg(rgba(0x18181ee0))
                                                .border_1()
                                                .border_color(rgb(BORDER_SUBTLE))
                                                .text_xs()
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .tooltip(make_tooltip(
                                                    tr!("No embedded GPS on active photo — click anywhere on the map to probe & reverse-geocode, or click a cyan folder pin"),
                                                ))
                                                .child(tr!("No GPS · click map to probe")),
                                        )
                                    })
                                    .when_some(probed_coord, |c, (plat, plon)| {
                                        let probed_geo_apply = probed_geo.clone();
                                        c.child(
                                            div()
                                                .absolute()
                                                .top(px(8.0))
                                                .left(px(8.0))
                                                .px_2()
                                                .py(px(3.0))
                                                .rounded_sm()
                                                .bg(rgba(0x241d15e8))
                                                .border_1()
                                                .border_color(rgb(ACCENT_ORANGE))
                                                .flex()
                                                .items_center()
                                                .gap_1p5()
                                                .text_xs()
                                                .text_color(rgb(0xfdba74))
                                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                                .child(format!("{plat:.5}, {plon:.5}"))
                                                .child(
                                                    div()
                                                        .id("osint-stamp-probe-gps")
                                                        .size(px(18.0))
                                                        .rounded_sm()
                                                        .bg(rgb(0x3a2614))
                                                        .hover(|s| s.bg(rgb(ACCENT_ORANGE)))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .cursor_pointer()
                                                        .tooltip(make_tooltip(
                                                            tr!("Write probed GPS (+ reverse-geocoded location) to active photo"),
                                                        ))
                                                        .on_click(cx.listener(move |app, _, _, cx| {
                                                            if let Some(idx) = app.primary_index
                                                                && let Some(e) = app.photos.get(idx)
                                                            {
                                                                let p = e.path.clone();
                                                                let m = app.metadata_map.entry(p.clone()).or_default();
                                                                m.gps_latitude = Some(plat);
                                                                m.gps_longitude = Some(plon);
                                                                if let Some(ref g) = probed_geo_apply {
                                                                    g.apply_to_location(&mut m.location_created, false);
                                                                }
                                                                let updated = m.clone();
                                                                let ed = app.edits.get(&p).cloned();
                                                                app.enqueue_metadata_write(p, updated, ed);
                                                                app.sync_form_from_selection();
                                                                app.analysis_probed_coord = None;
                                                                app.status_message = tr!("Stamped GPS %@", format!("{plat:.5}, {plon:.5}"));
                                                                cx.notify();
                                                            }
                                                        }))
                                                        .child(icons::icon(icons::CHECK, 10.5, 0xffffff)),
                                                )
                                                .child(
                                                    div()
                                                        .id("osint-clear-probe")
                                                        .size(px(18.0))
                                                        .rounded_sm()
                                                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .cursor_pointer()
                                                        .tooltip(make_tooltip(tr!("Clear probed pin")))
                                                        .on_click(cx.listener(|app, _, _, cx| {
                                                            app.analysis_probed_coord = None;
                                                            cx.notify();
                                                        }))
                                                        .child(icons::icon(icons::CLOSE_X, 9.5, TEXT_MUTED)),
                                                ),
                                        )
                                    }),
                            ),
                    )
                    // OSINT Bottom Geolocation Bar
                    .child(
                        div()
                            .h(px(28.0))
                            .w_full()
                            .flex_shrink_0()
                            .px_3()
                            .bg(rgb(0x18181c))
                            .border_t_1()
                            .border_color(rgb(0x2a2a32))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(
                                div()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(if let Some((hlat, hlon)) = self.analysis_map_hover_coord {
                                        tr!("%1$@  ·  Cursor %2$@", entry.file_name, format!("{hlat:.5}, {hlon:.5}"))
                                    } else if let Some((lat, lon, alt)) = active_gps {
                                        let a = alt.map(|v| format!(" · {v:.0}m")).unwrap_or_default();
                                        format!("{}  ·  {lat:.5}, {lon:.5}{a}", entry.file_name)
                                    } else {
                                        entry.file_name.clone()
                                    }),
                            )
                            .child(
                                div()
                                    .id("osint-bottom-place")
                                    .flex_shrink_0()
                                    .text_color(rgb(0x93c5fd))
                                    .tooltip(make_tooltip(
                                        readout_geo
                                            .map(|g| g.display_name.clone())
                                            .unwrap_or_else(|| tr!("Click map or refresh icon to reverse geocode").to_string()),
                                    ))
                                    .child(
                                        readout_geo
                                            .map(|g| g.short_label())
                                            .unwrap_or_else(|| "—".to_string()),
                                    ),
                            ),
                    )
            } else {
                // Pixel Analysis Canvas
                let show_mode_badge = self.analysis_view_mode != AnalysisPixelViewMode::Normal
                    || self.analysis_channel != AnalysisPixelChannel::Rgb
                    || self.analysis_compare;
                div()
                    .flex_1()
                    .h_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .bg(rgb(0x101013))
                    .child(
                        div()
                            .id("analysis-canvas-viewport")
                            .on_hover(cx.listener(|app, hovered: &bool, _, _| {
                                app.structure.analysis.canvas_hovered = *hovered;
                            }))
                            .flex_1()
                            .w_full()
                            .relative()
                            .overflow_hidden()
                            .p_4()
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap_3()
                            .cursor_crosshair()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|app, ev: &MouseDownEvent, _, cx| {
                                    let b = app.analysis_viewport_bounds.get();
                                    let bw: f32 = b.size.width.into();
                                    let bh: f32 = b.size.height.into();
                                    if bw > 10.0 && bh > 10.0 {
                                        let ox: f32 = b.origin.x.into();
                                        let oy: f32 = b.origin.y.into();
                                        let mx: f32 = ev.position.x.into();
                                        let my: f32 = ev.position.y.into();
                                        let nx = ((mx - ox) / bw).clamp(0.0, 1.0);
                                        let ny = ((my - oy) / bh).clamp(0.0, 1.0);
                                        if app.analysis_ann_tool == AnalysisAnnotationTool::Polygon {
                                            let close_hit = app.analysis_polygon_draft.len() >= 3
                                                && app.analysis_polygon_draft.first().is_some_and(|p0| {
                                                    (p0[0] - nx).hypot(p0[1] - ny) < 0.028
                                                });
                                            if ev.click_count >= 2 || close_hit {
                                                if !close_hit {
                                                    app.analysis_polygon_draft.push([nx, ny]);
                                                }
                                                if app.analysis_polygon_draft.len() >= 3
                                                    && let Some(idx) = app.primary_index
                                                    && let Some(entry) = app.photos.get(idx)
                                                {
                                                    let key = entry.path.to_string_lossy().to_string();
                                                    let pts = std::mem::take(&mut app.analysis_polygon_draft);
                                                    let new_id = app.analysis_annotations.add(
                                                        &key,
                                                        AnalysisAnnotation {
                                                            tool: AnalysisAnnotationTool::Polygon,
                                                            polygon_points: pts,
                                                            color_hex: app.analysis_annotation_color(0x10b981),
                                                            ..AnalysisAnnotation::default()
                                                        },
                                                    );
                                                    app.analysis_selected_ann_ids.clear();
                                                    app.analysis_selected_ann_ids.insert(new_id);
                                                    app.commit_analysis_annotations();
                                                    app.status_message = tr!("Added Polygon markup").to_string();
                                                }
                                            } else {
                                                app.analysis_polygon_draft.push([nx, ny]);
                                                app.status_message = tr!(
                                                    "Polygon vertex %lld placed (click first vertex or double-click to close)",
                                                    app.analysis_polygon_draft.len()
                                                );
                                            }
                                        } else if app.analysis_ann_tool != AnalysisAnnotationTool::Select {
                                            app.analysis_ann_drag_start = Some((nx, ny));
                                            app.analysis_ann_drag_curr = Some((nx, ny));
                                        } else {
                                            app.analysis_region_drag_start = Some((nx, ny));
                                            app.analysis_region = Some([nx, ny, nx, ny]);
                                        }
                                        cx.notify();
                                    }
                                }),
                            )
                            .child(
                                canvas(
                                    move |bounds, _, _| {
                                        vp_bounds_cell.set(bounds);
                                    },
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            )
                            .when(self.analysis_compare, |vp| {
                                vp.child(
                                    div()
                                        .flex_1()
                                        .h_full()
                                        .relative()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .when_some(orig_img.clone(), |d, im| {
                                            d.child(img(im).size_full().object_fit(ObjectFit::Contain))
                                        })
                                        .child(
                                            div()
                                                .absolute()
                                                .top_2()
                                                .left_2()
                                                .px_2()
                                                .py(px(2.0))
                                                .rounded_sm()
                                                .bg(rgba(0x161618d8))
                                                .text_xs()
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .child(tr!("Original")),
                                        ),
                                )
                                .child(div().w(px(1.0)).h_full().bg(rgb(0x2e2e36)))
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .h_full()
                                    .relative()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .when_some(analyzed_img, |d, im| {
                                        d.child(img(im).size_full().object_fit(ObjectFit::Contain))
                                    })
                                    .when(show_mode_badge, |c| {
                                        c.child(
                                            div()
                                                .id("an-mode-badge")
                                                .absolute()
                                                .top_2()
                                                .left_2()
                                                .px_2()
                                                .py(px(2.0))
                                                .rounded_sm()
                                                .bg(rgba(0x161618d8))
                                                .text_xs()
                                                .text_color(rgb(0x93c5fd))
                                                .child(format!(
                                                    "{} · {}",
                                                    self.analysis_view_mode.label(),
                                                    self.analysis_channel.label()
                                                )),
                                        )
                                    }),
                            )
                            .when_some(self.analysis_region, |vp, reg| {
                                let x0 = reg[0].min(reg[2]).clamp(0.0, 1.0);
                                let y0 = reg[1].min(reg[3]).clamp(0.0, 1.0);
                                let w = (reg[2] - reg[0]).abs().clamp(0.005, 1.0 - x0);
                                let h = (reg[3] - reg[1]).abs().clamp(0.005, 1.0 - y0);
                                vp.child(
                                    div()
                                        .absolute()
                                        .left(relative(x0))
                                        .top(relative(y0))
                                        .w(relative(w))
                                        .h(relative(h))
                                        .bg(rgba(0x22d3ee22))
                                        .border_2()
                                        .border_color(rgb(0x22d3ee)),
                                )
                            })
                            // Saved photo markup annotations (Boxes, Ellipses, Bendable Bézier Arrows, Pins, Measurements)
                            .children(anns_list.iter().filter(|a| a.visible).map(|ann| {
                                let x0 = ann.x0.min(ann.x1).clamp(0.0, 0.99);
                                let y0 = ann.y0.min(ann.y1).clamp(0.0, 0.99);
                                let w = (ann.x1 - ann.x0).abs().clamp(0.01, 1.0 - x0);
                                let h = (ann.y1 - ann.y0).abs().clamp(0.01, 1.0 - y0);
                                let is_sel = self.analysis_selected_ann_ids.contains(&ann.id);
                                let border_col = if is_sel { 0xffffff } else { ann.color_hex };
                                match ann.tool {
                                    AnalysisAnnotationTool::Pin => div()
                                        .absolute()
                                        .left(relative(ann.x0.clamp(0.0, 0.98)))
                                        .top(relative(ann.y0.clamp(0.0, 0.98)))
                                        .ml(px(-11.0))
                                        .mt(px(-11.0))
                                        .size(px(22.0))
                                        .rounded_full()
                                        .bg(rgb(ann.color_hex))
                                        .border_2()
                                        .border_color(rgb(border_col))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_size(px(10.0))
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .text_color(rgb(0xffffff))
                                        .child(ann.label.clone())
                                        .into_any_element(),
                                    AnalysisAnnotationTool::Text => div()
                                        .absolute()
                                        .left(relative(ann.x0.clamp(0.0, 0.92)))
                                        .top(relative(ann.y0.clamp(0.0, 0.92)))
                                        .px_2()
                                        .py(px(3.0))
                                        .rounded_full()
                                        .bg(rgba(0x141418ee))
                                        .border_2()
                                        .border_color(rgb(border_col))
                                        .text_size(px(13.0))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(0xffffff))
                                        .whitespace_nowrap()
                                        .child(ann.label.clone())
                                        .into_any_element(),
                                    AnalysisAnnotationTool::Ellipse => div()
                                        .absolute()
                                        .left(relative(x0))
                                        .top(relative(y0))
                                        .w(relative(w))
                                        .h(relative(h))
                                        .rounded_full()
                                        .border_2()
                                        .border_color(rgb(border_col))
                                        .bg(rgba(0xa855f718))
                                        .child(
                                            div()
                                                .absolute()
                                                .top(px(-18.0))
                                                .left_0()
                                                .px_1p5()
                                                .py(px(1.0))
                                                .rounded_sm()
                                                .bg(rgba(0x141418e8))
                                                .text_size(px(9.5))
                                                .text_color(rgb(0xffffff))
                                                .whitespace_nowrap()
                                                .child(ann.label.clone()),
                                        )
                                        .into_any_element(),
                                    AnalysisAnnotationTool::Polygon => {
                                        let edge_pts = ann.sample_polygon_edges(10);
                                        let verts = ann.polygon_points.clone();
                                        let col = ann.color_hex;
                                        div()
                                            .absolute()
                                            .inset_0()
                                            .children(edge_pts.into_iter().map(|pt| {
                                                div()
                                                    .absolute()
                                                    .left(relative(pt[0].clamp(0.0, 0.995)))
                                                    .top(relative(pt[1].clamp(0.0, 0.995)))
                                                    .ml(px(-2.0))
                                                    .mt(px(-2.0))
                                                    .size(px(4.0))
                                                    .rounded_full()
                                                    .bg(rgb(col))
                                            }))
                                            .children(verts.into_iter().map(|pt| {
                                                div()
                                                    .absolute()
                                                    .left(relative(pt[0].clamp(0.0, 0.99)))
                                                    .top(relative(pt[1].clamp(0.0, 0.99)))
                                                    .ml(px(-4.0))
                                                    .mt(px(-4.0))
                                                    .size(px(8.0))
                                                    .rounded_full()
                                                    .bg(rgb(border_col))
                                                    .border_1()
                                                    .border_color(rgb(col))
                                            }))
                                            .child(
                                                div()
                                                    .absolute()
                                                    .left(relative(x0))
                                                    .top(relative(y0))
                                                    .mt(px(-18.0))
                                                    .px_1p5()
                                                    .py(px(1.0))
                                                    .rounded_sm()
                                                    .bg(rgba(0x141418e8))
                                                    .border_1()
                                                    .border_color(rgb(col))
                                                    .text_size(px(9.5))
                                                    .text_color(rgb(0xffffff))
                                                    .whitespace_nowrap()
                                                    .child(ann.label.clone()),
                                            )
                                            .into_any_element()
                                    }
                                    AnalysisAnnotationTool::Arrow => {
                                        let aid = ann.id;
                                        let pts = ann.sample_arrow_points(20);
                                        let mid = ann.effective_arrow_midpoint();
                                        let col = ann.color_hex;
                                        div()
                                            .absolute()
                                            .inset_0()
                                            .children(pts.into_iter().enumerate().map(|(pi, pt)| {
                                                let sz = if pi == 20 { 9.0 } else { 4.5 };
                                                div()
                                                    .absolute()
                                                    .left(relative(pt[0].clamp(0.0, 0.99)))
                                                    .top(relative(pt[1].clamp(0.0, 0.99)))
                                                    .ml(px(-sz * 0.5))
                                                    .mt(px(-sz * 0.5))
                                                    .size(px(sz))
                                                    .rounded_full()
                                                    .bg(rgb(if pi == 20 { 0xffffff } else { col }))
                                                    .border_1()
                                                    .border_color(rgb(col))
                                            }))
                                            // Draggable midpoint bend handle (quadratic Bézier anchor)
                                            .child(
                                                div()
                                                    .id(ElementId::Name(SharedString::from(
                                                        format!("an-arrow-mid-{aid}"),
                                                    )))
                                                    .absolute()
                                                    .left(relative(mid[0].clamp(0.0, 0.99)))
                                                    .top(relative(mid[1].clamp(0.0, 0.99)))
                                                    .ml(px(-6.0))
                                                    .mt(px(-6.0))
                                                    .size(px(12.0))
                                                    .rounded_full()
                                                    .bg(rgb(0x0ea5e9))
                                                    .border_2()
                                                    .border_color(rgb(0xffffff))
                                                    .cursor_pointer()
                                                    .tooltip(make_tooltip(
                                                        tr!("Drag to bend Bézier arrow (double-click to straighten)"),
                                                    ))
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(move |app, ev: &MouseDownEvent, _, cx| {
                                                            cx.stop_propagation();
                                                            if ev.click_count >= 2
                                                                && let Some(idx) = app.primary_index
                                                                && let Some(e) = app.photos.get(idx)
                                                            {
                                                                let k = e.path.to_string_lossy().to_string();
                                                                if let Some(list) = app.analysis_annotations.by_path.get_mut(&k)
                                                                    && let Some(a) = list.iter_mut().find(|a| a.id == aid)
                                                                {
                                                                    a.curve_midpoint = None;
                                                                    app.commit_analysis_annotations();
                                                                    cx.notify();
                                                                }
                                                            } else {
                                                                app.analysis_dragging_arrow_mid_id = Some(aid);
                                                                cx.notify();
                                                            }
                                                        }),
                                                    ),
                                            )
                                            .into_any_element()
                                    }
                                    AnalysisAnnotationTool::Measure => {
                                        let dist = ((ann.x1 - ann.x0).powi(2)
                                            + (ann.y1 - ann.y0).powi(2))
                                        .sqrt()
                                            * 100.0;
                                        div()
                                            .absolute()
                                            .left(relative(x0))
                                            .top(relative(y0))
                                            .w(relative(w))
                                            .h(relative(h))
                                            .border_2()
                                            .border_color(rgb(border_col))
                                            .child(
                                                div()
                                                    .absolute()
                                                    .top(px(-18.0))
                                                    .left_0()
                                                    .px_1p5()
                                                    .py(px(1.0))
                                                    .rounded_sm()
                                                    .bg(rgba(0x141418e8))
                                                    .border_1()
                                                    .border_color(rgb(ann.color_hex))
                                                    .text_size(px(9.5))
                                                    .text_color(rgb(0xffffff))
                                                    .whitespace_nowrap()
                                                    .child(format!(
                                                        "{} ({dist:.1}%)",
                                                        ann.label
                                                    )),
                                            )
                                            .into_any_element()
                                    }
                                    _ => div()
                                        .absolute()
                                        .left(relative(x0))
                                        .top(relative(y0))
                                        .w(relative(w))
                                        .h(relative(h))
                                        .border_2()
                                        .border_color(rgb(border_col))
                                        .bg(rgba(0xf9731618))
                                        .child(
                                            div()
                                                .absolute()
                                                .top(px(-18.0))
                                                .left_0()
                                                .px_1p5()
                                                .py(px(1.0))
                                                .rounded_sm()
                                                .bg(rgba(0x141418e8))
                                                .text_size(px(9.5))
                                                .text_color(rgb(0xffffff))
                                                .whitespace_nowrap()
                                                .child(ann.label.clone()),
                                        )
                                        .into_any_element(),
                                }
                            }))
                            // Two-Image Compare & Dual Loupe (100% + 400%) Dock Overlay
                            .when(self.analysis_compare_enabled, |vp| {
                                let cmp_entry = self
                                    .analysis_compare_index
                                    .and_then(|i| self.photos.get(i));
                                let cmp_name = cmp_entry
                                    .map(|p| p.file_name.clone())
                                    .unwrap_or_else(|| tr!("Same image").to_string());
                                let cmp_img = cmp_entry
                                    .and_then(|p| {
                                        self.preview_cache
                                            .get(&p.path)
                                            .map(|(_, _, a)| a.clone())
                                            .or_else(|| self.thumbnails.get(&p.path).map(|t| t.image.clone()))
                                    })
                                    .or_else(|| self.analysis_rendered_image.clone());
                                vp.child(
                                    div()
                                        .absolute()
                                        .bottom(px(10.0))
                                        .right(px(10.0))
                                        .w(px(320.0))
                                        .p_2()
                                        .rounded_md()
                                        .bg(rgba(0x141418ec))
                                        .border_1()
                                        .border_color(rgb(ACCENT_BLUE))
                                        .flex()
                                        .flex_col()
                                        .gap_1p5()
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
                                                        .text_xs()
                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                        .text_color(rgb(0x93c5fd))
                                                        .child(tr!("Compare: %@", cmp_name)),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap_1()
                                                        .child(
                                                            div()
                                                                .id("an-cmp-cycle")
                                                                .px_1p5()
                                                                .py(px(1.5))
                                                                .rounded_sm()
                                                                .bg(rgb(0x25252c))
                                                                .hover(|s| s.bg(rgb(0x32323c)))
                                                                .text_size(px(10.0))
                                                                .text_color(rgb(TEXT_PRIMARY))
                                                                .cursor_pointer()
                                                                .on_click(cx.listener(|app, _, _, cx| {
                                                                    if app.photos.is_empty() {
                                                                        app.analysis_compare_index = None;
                                                                    } else {
                                                                        app.analysis_compare_index = match app.analysis_compare_index {
                                                                            None => Some(0),
                                                                            Some(i) if i + 1 < app.photos.len() => Some(i + 1),
                                                                            Some(_) => None,
                                                                        };
                                                                    }
                                                                    cx.notify();
                                                                }))
                                                                .child(tr!("Source ▸")),
                                                        )
                                                        .child(
                                                            div()
                                                                .id("an-cmp-loupe")
                                                                .px_1p5()
                                                                .py(px(1.5))
                                                                .rounded_sm()
                                                                .bg(if self.analysis_dual_loupe_enabled {
                                                                    rgb(ACCENT_BLUE)
                                                                } else {
                                                                    rgb(0x25252c)
                                                                })
                                                                .text_size(px(10.0))
                                                                .text_color(rgb(0xffffff))
                                                                .cursor_pointer()
                                                                .on_click(cx.listener(|app, _, _, cx| {
                                                                    app.analysis_dual_loupe_enabled =
                                                                        !app.analysis_dual_loupe_enabled;
                                                                    cx.notify();
                                                                }))
                                                                .child("100%/400%"),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .h(px(170.0))
                                                .w_full()
                                                .rounded_sm()
                                                .overflow_hidden()
                                                .bg(rgb(0x0b0b0e))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .when_some(cmp_img.clone(), |d, im| {
                                                    d.child(
                                                        img(im)
                                                            .size_full()
                                                            .object_fit(ObjectFit::Contain),
                                                    )
                                                }),
                                        )
                                        .when(self.analysis_dual_loupe_enabled, |d| {
                                            let primary_src = self.analysis_scope_full_bgra.as_ref();
                                            let cmp_src = cmp_entry
                                                .and_then(|p| self.thumbnails.get(&p.path))
                                                .map(|t| (t.bgra.as_slice(), t.width, t.height));
                                            let [cx_n, cy_n] = self.analysis_dual_loupe_norm;
                                            let make_loupe = |src: Option<(&[u8], u32, u32)>, half: f32| {
                                                let (buf, w, h) = src?;
                                                let (crop, cw, ch) = crop_bgra8_region(
                                                    buf,
                                                    w,
                                                    h,
                                                    [
                                                        (cx_n - half).clamp(0.0, 1.0),
                                                        (cy_n - half).clamp(0.0, 1.0),
                                                        (cx_n + half).clamp(0.0, 1.0),
                                                        (cy_n + half).clamp(0.0, 1.0),
                                                    ],
                                                );
                                                bgra8_to_render_image(cw, ch, crop).map(Arc::new)
                                            };
                                            let p100 = make_loupe(
                                                primary_src.map(|(b, w, h)| (b.as_slice(), *w, *h)),
                                                0.16,
                                            );
                                            let p400 = make_loupe(
                                                primary_src.map(|(b, w, h)| (b.as_slice(), *w, *h)),
                                                0.04,
                                            );
                                            let c100 = make_loupe(cmp_src, 0.16);
                                            let c400 = make_loupe(cmp_src, 0.04);
                                            let cell = |lbl: &'static str, im: Option<Arc<RenderImage>>| {
                                                div()
                                                    .flex_1()
                                                    .h(px(64.0))
                                                    .rounded_sm()
                                                    .overflow_hidden()
                                                    .bg(rgb(0x0b0b0e))
                                                    .border_1()
                                                    .border_color(rgb(0x2e2e36))
                                                    .relative()
                                                    .when_some(im, |b, i| {
                                                        b.child(img(i).size_full().object_fit(ObjectFit::Cover))
                                                    })
                                                    .child(
                                                        div()
                                                            .absolute()
                                                            .bottom(px(2.0))
                                                            .left(px(3.0))
                                                            .px_1()
                                                            .rounded_sm()
                                                            .bg(rgba(0x000000b8))
                                                            .text_size(px(9.0))
                                                            .text_color(rgb(0xe4e4e7))
                                                            .child(lbl),
                                                    )
                                            };
                                            d.child(
                                                div()
                                                    .flex()
                                                    .gap_1()
                                                    .child(cell("A 100%", p100))
                                                    .child(cell("A 400%", p400))
                                                    .child(cell("B 100%", c100))
                                                    .child(cell("B 400%", c400)),
                                            )
                                        }),
                                )
                            })
                            // Live draft polygon preview while placing vertices
                            .when(!self.analysis_polygon_draft.is_empty(), |vp| {
                                let pts = self.analysis_polygon_draft.clone();
                                let mut edge_samples = Vec::new();
                                for win in pts.windows(2) {
                                    for s in 0..8 {
                                        let t = s as f32 / 8.0;
                                        edge_samples.push([
                                            win[0][0] + (win[1][0] - win[0][0]) * t,
                                            win[0][1] + (win[1][1] - win[0][1]) * t,
                                        ]);
                                    }
                                }
                                let can_close = pts.len() >= 3;
                                vp.children(edge_samples.into_iter().map(|pt| {
                                    div()
                                        .absolute()
                                        .left(relative(pt[0].clamp(0.0, 0.995)))
                                        .top(relative(pt[1].clamp(0.0, 0.995)))
                                        .ml(px(-2.0))
                                        .mt(px(-2.0))
                                        .size(px(4.0))
                                        .rounded_full()
                                        .bg(rgb(0x34d399))
                                }))
                                .children(pts.into_iter().enumerate().map(|(i, pt)| {
                                    div()
                                        .absolute()
                                        .left(relative(pt[0].clamp(0.0, 0.99)))
                                        .top(relative(pt[1].clamp(0.0, 0.99)))
                                        .ml(px(-4.5))
                                        .mt(px(-4.5))
                                        .size(px(9.0))
                                        .rounded_full()
                                        .bg(rgb(if i == 0 && can_close { 0xfbbf24 } else { 0x10b981 }))
                                        .border_1()
                                        .border_color(rgb(0xffffff))
                                }))
                                .child(
                                    div()
                                        .absolute()
                                        .bottom(px(10.0))
                                        .left(px(10.0))
                                        .px_2()
                                        .py_1()
                                        .rounded_md()
                                        .bg(rgba(0x141418ec))
                                        .border_1()
                                        .border_color(rgb(0x10b981))
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation();
                                        })
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(0x6ee7b7))
                                                .child(tr!(
                                                    "Polygon: %lld pts",
                                                    self.analysis_polygon_draft.len()
                                                )),
                                        )
                                        .when(can_close, |row| {
                                            row.child(
                                                div()
                                                    .id("an-poly-finish")
                                                    .px_1p5()
                                                    .py(px(1.5))
                                                    .rounded_sm()
                                                    .bg(rgb(0x10b981))
                                                    .text_size(px(10.0))
                                                    .text_color(rgb(0x062016))
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|app, _, _, cx| {
                                                        if app.analysis_polygon_draft.len() >= 3
                                                            && let Some(idx) = app.primary_index
                                                            && let Some(entry) = app.photos.get(idx)
                                                        {
                                                            let key = entry.path.to_string_lossy().to_string();
                                                            let pts = std::mem::take(&mut app.analysis_polygon_draft);
                                                            let new_id = app.analysis_annotations.add(
                                                                &key,
                                                                AnalysisAnnotation {
                                                                    tool: AnalysisAnnotationTool::Polygon,
                                                                    polygon_points: pts,
                                                                    color_hex: app.analysis_annotation_color(0x10b981),
                                                                    ..AnalysisAnnotation::default()
                                                                },
                                                            );
                                                            app.analysis_selected_ann_ids.clear();
                                                            app.analysis_selected_ann_ids.insert(new_id);
                                                            app.commit_analysis_annotations();
                                                            app.status_message = tr!("Added Polygon markup").to_string();
                                                            cx.notify();
                                                        }
                                                    }))
                                                    .child(tr!("Close Polygon")),
                                            )
                                        })
                                        .child(
                                            div()
                                                .id("an-poly-cancel")
                                                .px_1p5()
                                                .py(px(1.5))
                                                .rounded_sm()
                                                .bg(rgb(0x2a2a32))
                                                .text_size(px(10.0))
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|app, _, _, cx| {
                                                    app.analysis_polygon_draft.clear();
                                                    cx.notify();
                                                }))
                                                .child(tr!("Cancel")),
                                        ),
                                )
                            })
                            // Live draft annotation preview while dragging
                            .when_some(
                                self.analysis_ann_drag_start.zip(self.analysis_ann_drag_curr),
                                |vp, ((x0, y0), (x1, y1))| {
                                    let rx = x0.min(x1).clamp(0.0, 0.99);
                                    let ry = y0.min(y1).clamp(0.0, 0.99);
                                    let rw = (x1 - x0).abs().clamp(0.01, 1.0 - rx);
                                    let rh = (y1 - y0).abs().clamp(0.01, 1.0 - ry);
                                    vp.child(
                                        div()
                                            .absolute()
                                            .left(relative(rx))
                                            .top(relative(ry))
                                            .w(relative(rw))
                                            .h(relative(rh))
                                            .border_2()
                                            .border_color(rgb(ACCENT_ORANGE))
                                            .bg(rgba(0xf9731624)),
                                    )
                                },
                            ),
                    )
                    // Minimal Bottom Readout Bar (help text hidden in tooltip)
                    .child(
                        div()
                            .h(px(28.0))
                            .w_full()
                            .flex_shrink_0()
                            .px_3()
                            .bg(rgb(0x18181c))
                            .border_t_1()
                            .border_color(rgb(0x2a2a32))
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(if let Some((px_x, px_y, r, g, b, y)) = self.analysis_hover_sample {
                                format!(
                                    "{}  ·  ({px_x}, {px_y}) RGB({r},{g},{b}) Y:{y}",
                                    entry.file_name
                                )
                            } else {
                                entry.file_name.clone()
                            })
                            .child(
                                div()
                                    .id("an-scope-src-badge")
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .tooltip(make_tooltip(if self.analysis_region.is_some() {
                                        tr!("Scope source: dragged sub-region (Esc to clear)")
                                    } else {
                                        tr!("Scope source: full image — drag anywhere on image to scope a sub-region")
                                    }))
                                    .child(icons::icon(icons::BOX_DASHED, 11.0, TEXT_MUTED))
                                    .child(if let Some(reg) = self.analysis_region {
                                        let rw = ((reg[2] - reg[0]).abs() * 100.0).round();
                                        let rh = ((reg[3] - reg[1]).abs() * 100.0).round();
                                        format!("{rw:.0}×{rh:.0}%")
                                    } else {
                                        tr!("Full").to_string()
                                    }),
                            ),
                    )
            };

            // Right Analysis Inspector (308px): Icon-tabbed Evidence | Scopes | Metadata | Notes
            let has_warnings = findings
                .iter()
                .any(|f| f.severity == EvidenceSeverity::Warning);
            let inspector = div()
                .w(px(308.0))
                .h_full()
                .flex_shrink_0()
                .bg(rgb(BG_SIDEBAR))
                .border_l_1()
                .border_color(rgb(0x2d2d33))
                .flex()
                .flex_col()
                .overflow_hidden()
                // 4-icon tab bar with tooltips
                .child(
                    div()
                        .p_2()
                        .flex_shrink_0()
                        .border_b_1()
                        .border_color(rgb(0x2d2d33))
                        .flex()
                        .gap_1()
                        .children(AnalysisInspectorTab::ALL.into_iter().map(|tab| {
                            let active = self.analysis_inspector_tab == tab;
                            let (ic, tip) = match tab {
                                AnalysisInspectorTab::Evidence => (
                                    icons::SHIELD_CHECK,
                                    tr!("Forensic Evidence & Geolocation Verification").to_string(),
                                ),
                                AnalysisInspectorTab::Scopes => {
                                    (icons::WAVEFORM, tr!("Video Scopes").to_string())
                                }
                                AnalysisInspectorTab::CloseUps => (
                                    icons::SEARCH,
                                    tr!("Annotated Region Close-Ups (1 or 2 columns)").to_string(),
                                ),
                                AnalysisInspectorTab::Metadata => (
                                    icons::STRUCTURED_DOC,
                                    tr!("Structured Geolocation & Provenance Metadata").to_string(),
                                ),
                                AnalysisInspectorTab::Notes => (
                                    icons::PEN_LINE,
                                    tr!("Investigation Notes (%lld)", notes_list.len()),
                                ),
                            };
                            div()
                                .id(ElementId::Name(SharedString::from(format!(
                                    "an-tab-{tab:?}"
                                ))))
                                .relative()
                                .flex_1()
                                .h(px(26.0))
                                .rounded_sm()
                                .bg(if active {
                                    rgb(0x283a56)
                                } else {
                                    rgb(0x222227)
                                })
                                .border_1()
                                .border_color(if active {
                                    rgb(ACCENT_BLUE)
                                } else {
                                    rgb(0x2e2e36)
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap(px(4.0))
                                .cursor_pointer()
                                .tooltip(make_tooltip(tip))
                                .on_click(cx.listener(move |app, _, window, cx| {
                                    app.analysis_inspector_tab = tab;
                                    if tab == AnalysisInspectorTab::Scopes {
                                        app.refresh_analysis_render(window);
                                    }
                                    cx.notify();
                                }))
                                .child(icons::icon(
                                    ic,
                                    13.0,
                                    if active { 0xffffff } else { TEXT_SECONDARY },
                                ))
                                .when(
                                    tab == AnalysisInspectorTab::Evidence && has_warnings,
                                    |d| {
                                        d.child(
                                            div()
                                                .size(px(5.0))
                                                .rounded_full()
                                                .bg(rgb(ACCENT_ORANGE)),
                                        )
                                    },
                                )
                                .when(
                                    tab == AnalysisInspectorTab::Notes && !notes_list.is_empty(),
                                    |d| {
                                        d.child(
                                            div()
                                                .text_size(px(9.5))
                                                .text_color(rgb(0x93c5fd))
                                                .child(format!("{}", notes_list.len())),
                                        )
                                    },
                                )
                        })),
                )
                // Active tab content
                .child(
                    div()
                        .id("an-inspector-scroll")
                        .flex_1()
                        .overflow_y_scroll()
                        .p_3()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(match self.analysis_inspector_tab {
                            AnalysisInspectorTab::Evidence => {
                                let geo_for_actions = active_geo.clone();
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1p5()
                                    .children(findings.into_iter().enumerate().map(|(fi, f)| {
                                        let (bg, border, title_col) = match f.severity {
                                            EvidenceSeverity::Ok => (0x16291d, ACCENT_GREEN, 0x86efac),
                                            EvidenceSeverity::Warning => {
                                                (0x312314, ACCENT_ORANGE, 0xfdba74)
                                            }
                                            EvidenceSeverity::Info => (0x212127, BORDER_SUBTLE, TEXT_PRIMARY),
                                        };
                                        let is_c2pa = f.title == "C2PA";
                                        let is_gps = f.title == "GPS";
                                        let is_geo = f.title == tr!("Geolocation");
                                        let tip = f.tooltip.unwrap_or_else(|| f.detail.clone());
                                        let geo_c1 = geo_for_actions.clone();
                                        let geo_c2 = geo_for_actions.clone();
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!("an-ev-{fi}"))))
                                            .p_2()
                                            .rounded_md()
                                            .bg(rgb(bg))
                                            .border_1()
                                            .border_color(rgb(border))
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.0))
                                            .tooltip(make_tooltip(tip))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                                            .text_color(rgb(title_col))
                                                            .child(f.title),
                                                    )
                                                    // Inline icon actions on C2PA / GPS / Geolocation cards
                                                    .when(is_c2pa, |r| {
                                                        r.child(
                                                            div()
                                                                .id("an-ev-c2pa-detail")
                                                                .px_1p5()
                                                                .py(px(1.5))
                                                                .rounded_sm()
                                                                .bg(rgb(0x20324a))
                                                                .hover(|s| s.bg(rgb(0x284162)))
                                                                .text_size(px(9.5))
                                                                .text_color(rgb(0x93c5fd))
                                                                .cursor_pointer()
                                                                .on_click(cx.listener(|app, _, _, cx| {
                                                                    app.show_c2pa_detail_modal = true;
                                                                    cx.notify();
                                                                }))
                                                                .child(tr!("Inspect")),
                                                        )
                                                    })
                                                    .when(is_gps, |r| {
                                                        r.when_some(active_coord, |row, (lat, lon)| {
                                                            row.child(
                                                                div()
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap(px(3.0))
                                                                    .child(
                                                                        div()
                                                                            .id("an-ev-copy-gps")
                                                                            .size(px(18.0))
                                                                            .rounded_sm()
                                                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                                            .flex()
                                                                            .items_center()
                                                                            .justify_center()
                                                                            .cursor_pointer()
                                                                            .tooltip(make_tooltip(tr!("Copy GPS coordinates")))
                                                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                                                cx.write_to_clipboard(ClipboardItem::new_string(format!("{lat:.6}, {lon:.6}")));
                                                                                app.status_message = tr!("Copied GPS %@", format!("{lat:.5}, {lon:.5}"));
                                                                                cx.notify();
                                                                            }))
                                                                            .child(icons::icon(icons::COPY, 10.5, TEXT_SECONDARY)),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .id("an-ev-focus-map")
                                                                            .size(px(18.0))
                                                                            .rounded_sm()
                                                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                                            .flex()
                                                                            .items_center()
                                                                            .justify_center()
                                                                            .cursor_pointer()
                                                                            .tooltip(make_tooltip(tr!("Focus on OSINT Map")))
                                                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                                                app.analysis_mode = AnalysisWorkspaceMode::OsintEvidence;
                                                                                app.analysis_map_center = (lat, lon);
                                                                                app.request_reverse_geocode(lat, lon, None, None, false, cx);
                                                                                cx.notify();
                                                                            }))
                                                                            .child(icons::icon(icons::CROSSHAIR, 10.5, 0x93c5fd)),
                                                                    ),
                                                            )
                                                        })
                                                    })
                                                    .when(is_geo, |r| {
                                                        r.when_some(geo_c1, |row, g1| {
                                                            let g2 = geo_c2.unwrap_or_else(|| g1.clone());
                                                            row.child(
                                                                div()
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap(px(3.0))
                                                                    .child(
                                                                        div()
                                                                            .id("an-ev-apply-loc-created")
                                                                            .size(px(18.0))
                                                                            .rounded_sm()
                                                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                                            .flex()
                                                                            .items_center()
                                                                            .justify_center()
                                                                            .cursor_pointer()
                                                                            .tooltip(make_tooltip(tr!("Save reverse geocode → IPTC Location Created")))
                                                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                                                app.apply_geocode_to_primary_photo(&g1, false, cx);
                                                                            }))
                                                                            .child(icons::icon(icons::CHECK, 10.5, 0x86efac)),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .id("an-ev-apply-loc-shown")
                                                                            .size(px(18.0))
                                                                            .rounded_sm()
                                                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                                            .flex()
                                                                            .items_center()
                                                                            .justify_center()
                                                                            .cursor_pointer()
                                                                            .tooltip(make_tooltip(tr!("Save reverse geocode → IPTC Location Shown")))
                                                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                                                app.apply_geocode_to_primary_photo(&g2, true, cx);
                                                                            }))
                                                                            .child(icons::icon(icons::MAP_PIN, 10.5, 0x93c5fd)),
                                                                    ),
                                                            )
                                                        })
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(rgb(TEXT_SECONDARY))
                                                    .child(f.detail),
                                            )
                                    }))
                                    // Solar Position & Shadow Azimuth Telemetry Card (Meeus/NOAA v1)
                                    .when_some(self.compute_active_analysis_solar_day(), |col, solar| {
                                        let shadow_az = solar.position.expected_shadow_azimuth_deg();
                                        let shadow_len = solar
                                            .position
                                            .expected_shadow_length_meters(1.0)
                                            .map(|m| tr!("%.2f m / 1m height", m))
                                            .unwrap_or_else(|| tr!("Below horizon").to_string());
                                        let polar_note = match solar.polar_condition {
                                            Some(SolarPolarCondition::PolarDay) => tr!("Polar Day (Midnight Sun)").to_string(),
                                            Some(SolarPolarCondition::PolarNight) => tr!("Polar night").to_string(),
                                            None => {
                                                let sr = solar
                                                    .sunrise
                                                    .and_then(|e| chrono::DateTime::from_timestamp(e.timestamp_utc, 0))
                                                    .map(|d| crate::locale_format::format_time(d, crate::locale_format::TimeStyle::Shortened))
                                                    .unwrap_or_else(|| "—".to_string());
                                                let ss = solar
                                                    .sunset
                                                    .and_then(|e| chrono::DateTime::from_timestamp(e.timestamp_utc, 0))
                                                    .map(|d| crate::locale_format::format_time(d, crate::locale_format::TimeStyle::Shortened))
                                                    .unwrap_or_else(|| "—".to_string());
                                                tr!("Sunrise %1$@ · Sunset %2$@ UTC", sr, ss)
                                            }
                                        };
                                        col.child(
                                            div()
                                                .mt_2()
                                                .p_2()
                                                .rounded_md()
                                                .bg(rgb(0x1f242c))
                                                .border_1()
                                                .border_color(rgb(0x334155))
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .text_size(px(10.5))
                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                        .text_color(rgb(0xfbbf24))
                                                        .child(tr!("Solar & Shadow Azimuth (NOAA)")),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .child(tr!(
                                                            "Sun %1$.1f° Az · %2$.1f° Elev",
                                                            solar.position.azimuth_deg,
                                                            solar.position.apparent_elevation_deg
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(rgb(0x93c5fd))
                                                        .child(tr!(
                                                            "Shadow → %.1f° (%@)",
                                                            shadow_az, shadow_len
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(10.5))
                                                        .text_color(rgb(TEXT_MUTED))
                                                        .child(polar_note),
                                                ),
                                        )
                                    })
                                    .into_any_element()
                            }
                            AnalysisInspectorTab::CloseUps => {
                                let cols = self.analysis_closeup_cols.clamp(1, 2);
                                let closeups = self
                                    .analysis_scope_full_bgra
                                    .as_ref()
                                    .map(|(b, w, h)| {
                                        extract_annotation_closeups(b, *w, *h, &anns_list)
                                    })
                                    .unwrap_or_default();
                                div()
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
                                                    .child(tr!(
                                                        "Region Close-Ups (%lld)",
                                                        closeups.len()
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .gap_1()
                                                    .children([1usize, 2usize].into_iter().map(|c| {
                                                        let active = cols == c;
                                                        div()
                                                            .id(ElementId::Name(SharedString::from(
                                                                format!("an-cu-col-{c}"),
                                                            )))
                                                            .px_1p5()
                                                            .py(px(1.5))
                                                            .rounded_sm()
                                                            .bg(if active {
                                                                rgb(ACCENT_BLUE)
                                                            } else {
                                                                rgb(0x25252c)
                                                            })
                                                            .text_size(px(10.0))
                                                            .text_color(rgb(0xffffff))
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                                app.analysis_closeup_cols = c;
                                                                cx.notify();
                                                            }))
                                                            .child(tr!("%lld-Col", c))
                                                    })),
                                            ),
                                    )
                                    .when(closeups.is_empty(), |d| {
                                        d.child(
                                            div()
                                                .p_3()
                                                .rounded_md()
                                                .bg(rgb(0x1f1f24))
                                                .text_xs()
                                                .text_color(rgb(TEXT_MUTED))
                                                .child(tr!("Draw Box or Ellipse markup regions on the photo to inspect zoomed Close-Ups here and in exported PDF reports.")),
                                        )
                                    })
                                    .children(closeups.chunks(cols).map(|row| {
                                        div()
                                            .flex()
                                            .gap_1p5()
                                            .children(row.iter().map(|cu| {
                                                let im = bgra8_to_render_image(
                                                    cu.width,
                                                    cu.height,
                                                    cu.bgra.clone(),
                                                )
                                                .map(Arc::new);
                                                div()
                                                    .flex_1()
                                                    .p_1p5()
                                                    .rounded_md()
                                                    .bg(rgb(0x1e1e24))
                                                    .border_1()
                                                    .border_color(rgb(cu.color_hex))
                                                    .flex()
                                                    .flex_col()
                                                    .gap_1()
                                                    .child(
                                                        div()
                                                            .h(px(if cols == 1 { 160.0 } else { 96.0 }))
                                                            .w_full()
                                                            .rounded_sm()
                                                            .overflow_hidden()
                                                            .bg(rgb(0x0b0b0e))
                                                            .when_some(im, |b, i| {
                                                                b.child(
                                                                    img(i)
                                                                        .size_full()
                                                                        .object_fit(ObjectFit::Contain),
                                                                )
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(10.5))
                                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                                            .text_color(rgb(TEXT_PRIMARY))
                                                            .child(format!(
                                                                "{} ({}×{})",
                                                                cu.label, cu.width, cu.height
                                                            )),
                                                    )
                                            }))
                                    }))
                                    .into_any_element()
                            }
                            AnalysisInspectorTab::Scopes => {
                                let ordered_scopes = self.analysis_scope_order.clone();
                                let scope_count = ordered_scopes.len();
                                let has_selection = self.analysis_region.is_some();
                                let sel_dims = self.analysis_selection_pixel_dims;
                                let sel_wf = self.analysis_selection_waveform.clone();
                                let sel_vec = self.analysis_selection_vectorscope.clone();

                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_2()
                                    // Selection Mini-Scopes Card (auto-shown above full-image cards when region selected)
                                    .when(has_selection, |col| {
                                        col.child(
                                            div()
                                                .rounded_md()
                                                .bg(rgb(0x1f222b))
                                                .border_1()
                                                .border_color(rgb(0x2d4b7a))
                                                .p_1p5()
                                                .flex()
                                                .flex_col()
                                                .gap_1p5()
                                                .child(
                                                    div()
                                                        .px_0p5()
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .gap_1()
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .gap_1()
                                                                .child(icons::icon(
                                                                    icons::BOX_DASHED,
                                                                    10.5,
                                                                    ACCENT_BLUE,
                                                                ))
                                                                .child(
                                                                    div()
                                                                        .text_xs()
                                                                        .font_weight(
                                                                            gpui::FontWeight::SEMIBOLD,
                                                                        )
                                                                        .text_color(rgb(TEXT_PRIMARY))
                                                                        .child(tr!("Selection")),
                                                                )
                                                                .when_some(sel_dims, |r, (sw, sh)| {
                                                                    r.child(
                                                                        div()
                                                                            .text_size(px(10.0))
                                                                            .text_color(rgb(TEXT_MUTED))
                                                                            .child(format!("{sw}×{sh}")),
                                                                    )
                                                                }),
                                                        )
                                                        .child(
                                                            div()
                                                                .id("an-mini-clear-sel")
                                                                .size(px(18.0))
                                                                .rounded_sm()
                                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .cursor_pointer()
                                                                .tooltip(make_tooltip(
                                                                    tr!("Clear the selected scope region (Esc)"),
                                                                ))
                                                                .on_click(cx.listener(
                                                                    |app, _, window, cx| {
                                                                        app.clear_analysis_region(
                                                                            window, cx,
                                                                        );
                                                                    },
                                                                ))
                                                                .child(icons::icon(
                                                                    icons::CLOSE_X,
                                                                    10.0,
                                                                    TEXT_SECONDARY,
                                                                )),
                                                        ),
                                                )
                                                // Side-by-side Waveform (flex) + Vectorscope (square 120px)
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_start()
                                                        .gap_1p5()
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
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
                                                                                .text_color(rgb(
                                                                                    TEXT_SECONDARY,
                                                                                ))
                                                                                .child(tr!("Waveform")),
                                                                        )
                                                                        .child(
                                                                            self.render_detached_scope_btn(
                                                                                "an-sel-wf",
                                                                                DetachedScopeWindowId {
                                                                                    context: DetachedScopeContext::AnalysisSelection,
                                                                                    mode: ScopeMode::Waveform,
                                                                                },
                                                                                cx,
                                                                            ),
                                                                        ),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .w_full()
                                                                        .h(px(116.0))
                                                                        .rounded_sm()
                                                                        .overflow_hidden()
                                                                        .bg(rgb(0x000000))
                                                                        .border_1()
                                                                        .border_color(rgb(0x282830))
                                                                        .flex()
                                                                        .items_center()
                                                                        .justify_center()
                                                                        .child(match sel_wf {
                                                                            Some(im) => img(im)
                                                                                .size_full()
                                                                                .object_fit(
                                                                                    ObjectFit::Fill,
                                                                                )
                                                                                .into_any_element(),
                                                                            None => div()
                                                                                .text_size(px(10.0))
                                                                                .text_color(rgb(
                                                                                    TEXT_MUTED,
                                                                                ))
                                                                                .child("—")
                                                                                .into_any_element(),
                                                                        }),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .w(px(116.0))
                                                                .flex_shrink_0()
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
                                                                                .text_color(rgb(
                                                                                    TEXT_SECONDARY,
                                                                                ))
                                                                                .child(tr!("Vectorscope")),
                                                                        )
                                                                        .child(
                                                                            self.render_detached_scope_btn(
                                                                                "an-sel-vec",
                                                                                DetachedScopeWindowId {
                                                                                    context: DetachedScopeContext::AnalysisSelection,
                                                                                    mode: ScopeMode::Vectorscope,
                                                                                },
                                                                                cx,
                                                                            ),
                                                                        ),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .size(px(116.0))
                                                                        .rounded_sm()
                                                                        .overflow_hidden()
                                                                        .bg(rgb(0x000000))
                                                                        .border_1()
                                                                        .border_color(rgb(0x282830))
                                                                        .flex()
                                                                        .items_center()
                                                                        .justify_center()
                                                                        .child(match sel_vec {
                                                                            Some(im) => img(im)
                                                                                .size_full()
                                                                                .object_fit(
                                                                                    ObjectFit::Contain,
                                                                                )
                                                                                .into_any_element(),
                                                                            None => div()
                                                                                .text_size(px(10.0))
                                                                                .text_color(rgb(
                                                                                    TEXT_MUTED,
                                                                                ))
                                                                                .child("—")
                                                                                .into_any_element(),
                                                                        }),
                                                                ),
                                                        ),
                                                ),
                                        )
                                    })
                                    // Stacked, collapsible, reorderable full-image scope cards
                                    .children(ordered_scopes.into_iter().enumerate().map(|(pos, mode)| {
                                        let expanded = self.analysis_expanded_scopes.contains(&mode);
                                        let card_h = match mode {
                                            ScopeMode::Vectorscope => 210.0,
                                            ScopeMode::Chromaticity => 195.0,
                                            _ => 170.0,
                                        };
                                        let scope_img =
                                            self.analysis_multi_scope_images.get(&mode).cloned();
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "an-scope-card-{mode:?}"
                                            ))))
                                            .rounded_md()
                                            .bg(rgb(0x212126))
                                            .border_1()
                                            .border_color(rgb(0x303038))
                                            .flex()
                                            .flex_col()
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
                                                            .id(ElementId::Name(SharedString::from(
                                                                format!("an-scope-toggle-{mode:?}"),
                                                            )))
                                                            .flex_1()
                                                            .flex()
                                                            .items_center()
                                                            .gap_1p5()
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(
                                                                move |app, _, window, cx| {
                                                                    app.toggle_analysis_scope(
                                                                        mode, window, cx,
                                                                    );
                                                                },
                                                            ))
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
                                                                    .font_weight(
                                                                        gpui::FontWeight::SEMIBOLD,
                                                                    )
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
                                                            .child(self.render_detached_scope_btn(
                                                                "an-full-sc",
                                                                DetachedScopeWindowId {
                                                                    context: DetachedScopeContext::AnalysisFullImage,
                                                                    mode,
                                                                },
                                                                cx,
                                                            ))
                                                            .when(pos > 0, |r| {
                                                                r.child(
                                                                    div()
                                                                        .id(ElementId::Name(
                                                                            SharedString::from(format!(
                                                                                "an-scope-up-{mode:?}"
                                                                            )),
                                                                        ))
                                                                        .px(px(2.0))
                                                                        .rounded_sm()
                                                                        .hover(|s| {
                                                                            s.bg(rgb(BG_CARD_HOVER))
                                                                        })
                                                                        .cursor_pointer()
                                                                        .tooltip(make_tooltip(
                                                                            tr!("Move scope up"),
                                                                        ))
                                                                        .on_click(cx.listener(
                                                                            move |app, _, _, cx| {
                                                                                app.move_analysis_scope(
                                                                                    mode, -1, cx,
                                                                                );
                                                                            },
                                                                        ))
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
                                                                        .id(ElementId::Name(
                                                                            SharedString::from(format!(
                                                                                "an-scope-dn-{mode:?}"
                                                                            )),
                                                                        ))
                                                                        .px(px(2.0))
                                                                        .rounded_sm()
                                                                        .hover(|s| {
                                                                            s.bg(rgb(BG_CARD_HOVER))
                                                                        })
                                                                        .cursor_pointer()
                                                                        .tooltip(make_tooltip(
                                                                            tr!("Move scope down"),
                                                                        ))
                                                                        .on_click(cx.listener(
                                                                            move |app, _, _, cx| {
                                                                                app.move_analysis_scope(
                                                                                    mode, 1, cx,
                                                                                );
                                                                            },
                                                                        ))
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
                                                        .bg(rgb(0x000000))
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
                                                                .child(tr!("No image"))
                                                                .into_any_element(),
                                                        }),
                                                )
                                            })
                                    }))
                                    .into_any_element()
                            }
                            AnalysisInspectorTab::Metadata => {
                                let kv_row = |k: &'static str, v: String| {
                                    div()
                                        .flex()
                                        .items_start()
                                        .justify_between()
                                        .gap_2()
                                        .py(px(2.0))
                                        .border_b_1()
                                        .border_color(rgb(0x282830))
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .text_size(px(10.5))
                                                .text_color(rgb(TEXT_MUTED))
                                                .child(k),
                                        )
                                        .child(
                                            div()
                                                .min_w_0()
                                                .text_size(px(10.5))
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .child(v),
                                        )
                                };
                                let fmt_loc = |l: &crate::metadata::LocationInfo| -> String {
                                    let parts: Vec<&str> = [
                                        l.sublocation.trim(),
                                        l.city.trim(),
                                        l.state.trim(),
                                        l.country.trim(),
                                        l.country_code.trim(),
                                    ]
                                    .into_iter()
                                    .filter(|s| !s.is_empty())
                                    .collect();
                                    if parts.is_empty() {
                                        "—".to_string()
                                    } else {
                                        parts.join(", ")
                                    }
                                };
                                div()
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
                                                    .text_color(rgb(TEXT_MUTED))
                                                    .child(tr!("GEOLOCATION & PROVENANCE")),
                                            )
                                            .child(
                                                div()
                                                    .id("an-open-raw-json")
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
                                                    .tooltip(make_tooltip(tr!("Inspect Full Raw EXIF/XMP/IPTC JSON")))
                                                    .on_click(cx.listener(|app, _, _, cx| {
                                                        app.show_raw_metadata_modal = true;
                                                        cx.notify();
                                                    }))
                                                    .child(icons::icon(icons::VARIABLES, 12.0, 0x93c5fd)),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .p_2()
                                            .rounded_md()
                                            .bg(rgb(0x212127))
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.0))
                                            .child(kv_row(
                                                "GPS",
                                                active_gps
                                                    .map(|(lat, lon, alt)| {
                                                        let a = alt.map(|v| format!(" · {v:.0}m")).unwrap_or_default();
                                                        format!("{lat:.5}, {lon:.5}{a}")
                                                    })
                                                    .unwrap_or_else(|| "—".to_string()),
                                            ))
                                            .child(kv_row(
                                                tr!("Geocode"),
                                                active_geo
                                                    .as_ref()
                                                    .map(|g| g.short_label())
                                                    .unwrap_or_else(|| "—".to_string()),
                                            ))
                                            .child(kv_row(tr!("Created"), fmt_loc(&meta.location_created)))
                                            .child(kv_row(tr!("Shown"), fmt_loc(&meta.location_shown)))
                                            .child(kv_row(
                                                tr!("Source"),
                                                meta.digital_source_type.label().to_string(),
                                            ))
                                            .child(kv_row(
                                                tr!("Camera"),
                                                tech.camera.clone().unwrap_or_else(|| "—".to_string()),
                                            ))
                                            .child(kv_row(
                                                tr!("Lens"),
                                                tech.lens.clone().unwrap_or_else(|| "—".to_string()),
                                            ))
                                            .child(kv_row(
                                                tr!("Serial"),
                                                tech.serial_number.clone().unwrap_or_else(|| "—".to_string()),
                                            ))
                                            .child(kv_row(
                                                tr!("Software"),
                                                tech.software.clone().unwrap_or_else(|| "—".to_string()),
                                            ))
                                            .child(kv_row(
                                                tr!("Captured"),
                                                tech.captured.clone().unwrap_or_else(|| "—".to_string()),
                                            ))
                                            .child(kv_row(
                                                tr!("Creator"),
                                                {
                                                    let c = meta.creators_semicolon();
                                                    if c.is_empty() { "—".to_string() } else { c }
                                                },
                                            )),
                                    )
                                    .into_any_element()
                            }
                            AnalysisInspectorTab::Notes => {
                                let pk_rm = path_key.clone();
                                let pk_ann = path_key.clone();
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_2()
                                    .when(!anns_list.is_empty(), |col| {
                                        let sel_count = self.analysis_selected_ann_ids.len();
                                        let pk_batch1 = pk_ann.clone();
                                        let pk_batch2 = pk_ann.clone();
                                        let pk_batch3 = pk_ann.clone();
                                        let pk_batch4 = pk_ann.clone();
                                        let pk_batch5 = pk_ann.clone();
                                        col.child(
                                            div()
                                                .p_2()
                                                .rounded_md()
                                                .bg(rgb(0x212127))
                                                .border_1()
                                                .border_color(rgb(0x2e2e36))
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
                                                                .text_size(px(10.0))
                                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                                .text_color(rgb(TEXT_MUTED))
                                                                .child(if sel_count > 1 {
                                                                    tr!(
                                                                        "MARKUP LAYERS (%1$lld · %2$lld sel)",
                                                                        anns_list.len(),
                                                                        sel_count
                                                                    )
                                                                } else {
                                                                    tr!("MARKUP LAYERS (%lld)", anns_list.len())
                                                                }),
                                                        ),
                                                )
                                                .when(sel_count > 0, |box_d| {
                                                    box_d.child(
                                                        div()
                                                            .flex()
                                                            .flex_wrap()
                                                            .gap_1()
                                                            .child(
                                                                div()
                                                                    .id("an-batch-show")
                                                                    .px_1p5()
                                                                    .py(px(1.5))
                                                                    .rounded_sm()
                                                                    .bg(rgb(0x282832))
                                                                    .text_size(px(9.5))
                                                                    .text_color(rgb(0x93c5fd))
                                                                    .cursor_pointer()
                                                                    .on_click(cx.listener(move |app, _, _, cx| {
                                                                        app.analysis_annotations.batch_set_visible(
                                                                            &pk_batch1,
                                                                            &app.analysis_selected_ann_ids,
                                                                            true,
                                                                        );
                                                                        app.commit_analysis_annotations();
                                                                        cx.notify();
                                                                    }))
                                                                    .child(tr!("Show")),
                                                            )
                                                            .child(
                                                                div()
                                                                    .id("an-batch-hide")
                                                                    .px_1p5()
                                                                    .py(px(1.5))
                                                                    .rounded_sm()
                                                                    .bg(rgb(0x282832))
                                                                    .text_size(px(9.5))
                                                                    .text_color(rgb(TEXT_SECONDARY))
                                                                    .cursor_pointer()
                                                                    .on_click(cx.listener(move |app, _, _, cx| {
                                                                        app.analysis_annotations.batch_set_visible(
                                                                            &pk_batch2,
                                                                            &app.analysis_selected_ann_ids,
                                                                            false,
                                                                        );
                                                                        app.commit_analysis_annotations();
                                                                        cx.notify();
                                                                    }))
                                                                    .child(tr!("Hide")),
                                                            )
                                                            .child(
                                                                div()
                                                                    .id("an-batch-nudge-l")
                                                                    .px_1()
                                                                    .py(px(1.5))
                                                                    .rounded_sm()
                                                                    .bg(rgb(0x282832))
                                                                    .text_size(px(9.5))
                                                                    .text_color(rgb(TEXT_PRIMARY))
                                                                    .cursor_pointer()
                                                                    .on_click(cx.listener(move |app, _, _, cx| {
                                                                        app.analysis_annotations.translate_selected(
                                                                            &pk_batch3,
                                                                            &app.analysis_selected_ann_ids,
                                                                            -0.015,
                                                                            0.0,
                                                                        );
                                                                        app.commit_analysis_annotations();
                                                                        cx.notify();
                                                                    }))
                                                                    .child("←"),
                                                            )
                                                            .child(
                                                                div()
                                                                    .id("an-batch-nudge-r")
                                                                    .px_1()
                                                                    .py(px(1.5))
                                                                    .rounded_sm()
                                                                    .bg(rgb(0x282832))
                                                                    .text_size(px(9.5))
                                                                    .text_color(rgb(TEXT_PRIMARY))
                                                                    .cursor_pointer()
                                                                    .on_click(cx.listener(move |app, _, _, cx| {
                                                                        app.analysis_annotations.translate_selected(
                                                                            &pk_batch4,
                                                                            &app.analysis_selected_ann_ids,
                                                                            0.015,
                                                                            0.0,
                                                                        );
                                                                        app.commit_analysis_annotations();
                                                                        cx.notify();
                                                                    }))
                                                                    .child("→"),
                                                            )
                                                            .child(
                                                                div()
                                                                    .id("an-batch-del")
                                                                    .px_1p5()
                                                                    .py(px(1.5))
                                                                    .rounded_sm()
                                                                    .bg(rgb(0x451a1a))
                                                                    .text_size(px(9.5))
                                                                    .text_color(rgb(0xfca5a5))
                                                                    .cursor_pointer()
                                                                    .on_click(cx.listener(move |app, _, _, cx| {
                                                                        app.analysis_annotations.batch_remove(
                                                                            &pk_batch5,
                                                                            &app.analysis_selected_ann_ids,
                                                                        );
                                                                        app.analysis_selected_ann_ids.clear();
                                                                        app.commit_analysis_annotations();
                                                                        cx.notify();
                                                                    }))
                                                                    .child(tr!("Del Sel")),
                                                            ),
                                                    )
                                                })
                                                .children(anns_list.into_iter().map(|ann| {
                                                    let aid = ann.id;
                                                    let vis = ann.visible;
                                                    let is_sel = self.analysis_selected_ann_ids.contains(&aid);
                                                    let k1 = pk_ann.clone();
                                                    let k2 = pk_ann.clone();
                                                    div()
                                                        .id(ElementId::Name(SharedString::from(
                                                            format!("an-ann-row-{aid}"),
                                                        )))
                                                        .on_mouse_down(
                                                            MouseButton::Right,
                                                            cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                                                                app.open_analysis_annotation_menu(aid, ev.position, window, cx);
                                                            }),
                                                        )
                                                        .px_1p5()
                                                        .py(px(3.0))
                                                        .rounded_sm()
                                                        .bg(if is_sel {
                                                            rgb(0x253858)
                                                        } else {
                                                            rgb(0x1a1a20)
                                                        })
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .gap_1p5()
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(move |app, ev: &gpui::ClickEvent, _, cx| {
                                                            if ev.modifiers().shift || ev.modifiers().platform || ev.modifiers().control {
                                                                if !app.analysis_selected_ann_ids.remove(&aid) {
                                                                    app.analysis_selected_ann_ids.insert(aid);
                                                                }
                                                            } else {
                                                                app.analysis_selected_ann_ids.clear();
                                                                app.analysis_selected_ann_ids.insert(aid);
                                                            }
                                                            cx.notify();
                                                        }))
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .gap_1p5()
                                                                .min_w_0()
                                                                .child(
                                                                    div()
                                                                        .size(px(8.0))
                                                                        .rounded_full()
                                                                        .flex_shrink_0()
                                                                        .bg(rgb(ann.color_hex)),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .text_xs()
                                                                        .text_color(if vis {
                                                                            rgb(TEXT_PRIMARY)
                                                                        } else {
                                                                            rgb(TEXT_MUTED)
                                                                        })
                                                                        .overflow_hidden()
                                                                        .whitespace_nowrap()
                                                                        .text_ellipsis()
                                                                        .child(format!(
                                                                            "{} ({})",
                                                                            ann.label,
                                                                            ann.tool.label()
                                                                        )),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .gap_1()
                                                                .child(
                                                                    div()
                                                                        .id(ElementId::Name(
                                                                            SharedString::from(
                                                                                format!(
                                                                                    "an-ann-vis-{aid}"
                                                                                ),
                                                                            ),
                                                                        ))
                                                                        .size(px(18.0))
                                                                        .rounded_sm()
                                                                        .hover(|s| {
                                                                            s.bg(rgb(BG_CARD_HOVER))
                                                                        })
                                                                        .flex()
                                                                        .items_center()
                                                                        .justify_center()
                                                                        .cursor_pointer()
                                                                        .on_click(cx.listener(
                                                                            move |app, _, _, cx| {
                                                                                app.analysis_annotations
                                                                                    .toggle_visible(
                                                                                        &k1, aid,
                                                                                    );
                                                                                save_analysis_annotations(
                                                                                    &app.analysis_annotations,
                                                                                );
                                                                                cx.notify();
                                                                            },
                                                                        ))
                                                                        .child(icons::icon(
                                                                            if vis {
                                                                                icons::EYE
                                                                            } else {
                                                                                icons::EYE_OFF
                                                                            },
                                                                            10.5,
                                                                            if vis {
                                                                                0x93c5fd
                                                                            } else {
                                                                                TEXT_MUTED
                                                                            },
                                                                        )),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .id(ElementId::Name(
                                                                            SharedString::from(
                                                                                format!(
                                                                                    "an-ann-del-{aid}"
                                                                                ),
                                                                            ),
                                                                        ))
                                                                        .size(px(18.0))
                                                                        .rounded_sm()
                                                                        .hover(|s| {
                                                                            s.bg(rgb(BG_CARD_HOVER))
                                                                        })
                                                                        .flex()
                                                                        .items_center()
                                                                        .justify_center()
                                                                        .cursor_pointer()
                                                                        .on_click(cx.listener(
                                                                            move |app, _, _, cx| {
                                                                                app.analysis_annotations
                                                                                    .remove(
                                                                                        &k2, aid,
                                                                                    );
                                                                                save_analysis_annotations(
                                                                                    &app.analysis_annotations,
                                                                                );
                                                                                cx.notify();
                                                                            },
                                                                        ))
                                                                        .child(icons::icon(
                                                                            icons::CLOSE_X,
                                                                            10.0,
                                                                            TEXT_MUTED,
                                                                        )),
                                                                ),
                                                        )
                                                })),
                                        )
                                    })
                                    .child(self.render_text_box(
                                        InputFieldId::AnalysisNewNote,
                                        &self.analysis_note_buf,
                                        tr!("Add note…"),
                                        false,
                                        cx,
                                    ))
                                    .children(notes_list.into_iter().enumerate().map(|(ni, note)| {
                                        let key_del = pk_rm.clone();
                                        div()
                                            .p_2()
                                            .rounded_sm()
                                            .bg(rgb(0x222228))
                                            .border_1()
                                            .border_color(rgb(0x30303a))
                                            .flex()
                                            .items_start()
                                            .justify_between()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .flex_1()
                                                    .text_xs()
                                                    .text_color(rgb(TEXT_PRIMARY))
                                                    .child(note),
                                            )
                                            .child(
                                                div()
                                                    .id(ElementId::Name(SharedString::from(format!(
                                                        "an-rm-note-{ni}"
                                                    ))))
                                                    .flex_shrink_0()
                                                    .cursor_pointer()
                                                    .tooltip(make_tooltip(tr!("Delete Note")))
                                                    .on_click(cx.listener(move |app, _, _, cx| {
                                                        if let Some(list) = app
                                                            .analysis_notes
                                                            .notes_by_path
                                                            .get_mut(&key_del)
                                                            && ni < list.len()
                                                        {
                                                            list.remove(ni);
                                                            save_analysis_notes(&app.analysis_notes);
                                                            cx.notify();
                                                        }
                                                    }))
                                                    .child(icons::icon(icons::CLOSE_X, 10.5, TEXT_MUTED)),
                                            )
                                    }))
                                    .into_any_element()
                            }
                        }),
                );

            div()
                .flex_1()
                .min_h_0()
                .flex()
                .overflow_hidden()
                .child(image_rail)
                .child(canvas_area)
                .child(inspector)
                .into_any_element()
        } else {
            div()
                .id("an-empty-state")
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .tooltip(make_tooltip(
                    tr!("Open a folder in Organize to inspect pixels, C2PA credentials, and OSINT geolocation"),
                ))
                .child(icons::icon(icons::SHIELD_CHECK, 24.0, TEXT_MUTED))
                .child(
                    div()
                        .text_xs()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(tr!("No Photo Selected")),
                )
                .into_any_element()
        };

        div()
            .flex_1()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(rgb(BG_CANVAS))
            .child(header)
            .child(body_detail)
    }

}
