use super::super::*;

impl PhotoApp {
    pub(super) fn refresh_advanced_export_preview(&mut self, cx: &mut Context<Self>) {
        let Some(idx) = self
            .primary_index
            .or_else(|| self.selected_indices.iter().next().copied())
        else {
            self.status_message = "Select a photo to preview export size & quality".to_string();
            cx.notify();
            return;
        };
        let Some(entry) = self.photos.get(idx).cloned() else {
            return;
        };
        let decoder = self.decoder.clone();
        let path = entry.path.clone();
        let settings = self
            .edits
            .get(&path)
            .cloned()
            .unwrap_or_default()
            .resolve_export_settings();
        let raw_profile = self.effective_raw_decode_profile(&path);
        let preset = self.export_preset.clone();
        self.export_preview_busy = true;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let working = decoder.load_linear_working_with_profile(&path, 1280, raw_profile)?;
                    generate_advanced_export_preview(&working.linear, &settings, &preset)
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.export_preview_busy = false;
                match res {
                    Ok(prev) => {
                        app.export_preview_ref_img =
                            bgra8_to_render_image(prev.width, prev.height, prev.ref_bgra)
                                .map(Arc::new);
                        app.export_preview_enc_img =
                            bgra8_to_render_image(prev.width, prev.height, prev.encoded_bgra)
                                .map(Arc::new);
                        app.export_preview_bytes = Some(prev.estimated_bytes);
                        app.export_preview_dims = Some((prev.full_width, prev.full_height));
                    }
                    Err(e) => {
                        app.status_message = format!("Export preview error: {e}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn run_backup_edited_files_dialog(&mut self, cx: &mut Context<Self>) {
        let Some(src_dir) = self.current_dir.clone() else {
            self.status_message = "Open a folder before backing up edited files".to_string();
            cx.notify();
            return;
        };
        let custom_sub = (self.export_preset.location_mode == ExportLocationMode::CustomSubfolder)
            .then(|| sanitize_export_subfolder_name(&self.export_preset.custom_subfolder_name))
            .flatten();
        let discovery = discover_edited_folder_backup(&src_dir, custom_sub.as_deref());
        self.backup_discovery = Some(discovery.clone());
        if discovery.total_files == 0 {
            self.status_message = "No edited folders, sidecars, or XMP files found to back up".to_string();
            cx.notify();
            return;
        }
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose Destination Folder for Edited Files Backup".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let Some(dest_dir) = paths.into_iter().next() else {
                return;
            };
            let jobs = build_backup_copy_jobs(&discovery, &src_dir, &dest_dir);
            let total = jobs.len();
            let cancel = Arc::new(AtomicBool::new(false));
            let cancel_bg = Arc::clone(&cancel);
            let _ = this.update(cx, |app, cx| {
                app.backup_running = true;
                app.backup_cancel = cancel;
                app.backup_progress = (0, total);
                app.status_message = format!("Backing up {total} edited/sidecar file(s) with SHA-256 verification…");
                cx.notify();
            });
            let res = cx
                .background_executor()
                .spawn(async move {
                    run_edited_folder_backup(&jobs, true, &cancel_bg, |_, _| {})
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.backup_running = false;
                app.backup_progress = (res.copied_files, total);
                app.status_message = if res.cancelled {
                    format!("Backup cancelled ({}/{total} copied)", res.copied_files)
                } else {
                    format!(
                        "Backed up {} file(s) ({} SHA-256 verified, {:.1} MB) → {}",
                        res.copied_files,
                        res.verified_files,
                        res.total_bytes as f64 / (1024.0 * 1024.0),
                        dest_dir.display()
                    )
                };
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn render_drawer_export(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
                let indices = self.selected_indices_in_display_order();
                let sel_count = indices.len();
                let req_report = check_required_fields(indices.iter().filter_map(|&idx| {
                    let e = self.photos.get(idx)?;
                    self.metadata_map.get(&e.path)
                }));
                let layer_report = crate::develop_fidelity::export_report(indices.iter().filter_map(|&idx| {
                    let e = self.photos.get(idx)?;
                    self.edits.get(&e.path)
                }));
                let sample_name = indices
                    .first()
                    .and_then(|&idx| self.photos.get(idx))
                    .map(|e| {
                        let meta = self.metadata_map.get(&e.path).cloned().unwrap_or_default();
                        let tech = self.technical_map.get(&e.path).cloned().unwrap_or_default();
                        resolve_export_filename(
                            &self.export_preset,
                            &e.path,
                            &meta,
                            &tech,
                            &self.custom_vars,
                            1,
                        )
                    })
                    .unwrap_or_else(|| format!("photo.{}", self.export_preset.format.extension()));

                div()
                    .id("drawer-export")
                    .w(px(360.0))
                    .h_full()
                    .flex_shrink_0()
                    .bg(rgb(BG_SURFACE))
                    .border_l_1()
                    .border_color(rgb(ACCENT_BLUE))
                    .overflow_y_scroll()
                    .p_3()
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
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child("Export Studio"),
                            )
                            .child(
                                div()
                                    .id("btn-close-exp")
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.active_drawer = ActiveDrawer::None;
                                        cx.notify();
                                    }))
                                    .child("Close ✕"),
                            ),
                    )
                    // Pre-export Required-Fields Warning banner
                    .when(
                        self.export_preset.check_required_fields && req_report.has_warnings(),
                        |col| {
                            col.child(
                                div()
                                    .p_2()
                                    .rounded_sm()
                                    .bg(rgb(0x3a2614))
                                    .border_1()
                                    .border_color(rgb(ACCENT_ORANGE))
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .text_xs()
                                    .child(
                                        div()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(ACCENT_ORANGE))
                                            .child("Pre-Delivery Metadata Check"),
                                    )
                                    .child(
                                        div()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child(req_report.summary_line()),
                                    ),
                            )
                        },
                    )
                    // D10a: develop layers that render differently here than in Photo Agent for Mac
                    .when(layer_report.has_warnings(), |col| {
                        col.child(
                            div()
                                .p_2()
                                .rounded_sm()
                                .bg(rgb(0x3a2614))
                                .border_1()
                                .border_color(rgb(ACCENT_ORANGE))
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .text_xs()
                                .child(
                                    div()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(ACCENT_ORANGE))
                                        .child("Develop Layers Not Rendered"),
                                )
                                .child(
                                    div()
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .child(layer_report.summary_line()),
                                ),
                        )
                    })
                    // Saved presets
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_SECONDARY))
                            .child("Presets"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .children(self.export_presets.iter().enumerate().map(|(i, pr)| {
                                    let pr_clone = pr.clone();
                                    let active = self.export_preset.name == pr.name;
                                    let can_del = self.export_presets.len() > 1;
                                    div()
                                        .flex()
                                        .items_center()
                                        .rounded_sm()
                                        .bg(if active {
                                            rgb(0x23385c)
                                        } else {
                                            rgb(BG_CARD)
                                        })
                                        .border_1()
                                        .border_color(if active {
                                            rgb(ACCENT_BLUE)
                                        } else {
                                            rgb(BORDER_SUBTLE)
                                        })
                                        .child(
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "epre-{i}"
                                                ))))
                                                .px_2()
                                                .py(px(2.0))
                                                .text_xs()
                                                .cursor_pointer()
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .on_click(cx.listener(move |app, _, _, cx| {
                                                    app.load_export_preset_into_inputs(
                                                        pr_clone.clone(),
                                                    );
                                                    cx.notify();
                                                }))
                                                .child(pr.name.clone()),
                                        )
                                        .when(can_del, |r| {
                                            r.child(
                                                div()
                                                    .id(ElementId::Name(SharedString::from(format!(
                                                        "epre-rm-{i}"
                                                    ))))
                                                    .pr_1()
                                                    .text_size(px(10.0))
                                                    .text_color(rgb(TEXT_MUTED))
                                                    .hover(|s| s.text_color(rgb(0xe5484d)))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |app, _, _, cx| {
                                                        if i < app.export_presets.len()
                                                            && app.export_presets.len() > 1
                                                        {
                                                            app.export_presets.remove(i);
                                                            save_export_presets(&app.export_presets);
                                                            cx.notify();
                                                        }
                                                    }))
                                                    .child("×"),
                                            )
                                        })
                                })),
                    )
                    // Format selector
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .child("Format"),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .children(ExportFormat::ALL.into_iter().map(|fmt| {
                                let active = self.export_preset.format == fmt;
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "efmt-{fmt:?}"
                                    ))))
                                    .flex_1()
                                    .py_1()
                                    .rounded_sm()
                                    .text_xs()
                                    .flex()
                                    .justify_center()
                                    .cursor_pointer()
                                    .bg(if active {
                                        rgb(0x23385c)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .border_1()
                                    .border_color(if active {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        app.export_preset.format = fmt;
                                        cx.notify();
                                    }))
                                    .child(fmt.label())
                            })),
                    )
                    // Quality pills (JPEG / AVIF / JPEG XL)
                    .when(
                        matches!(
                            self.export_preset.format,
                            ExportFormat::Jpeg | ExportFormat::Avif | ExportFormat::Jxl
                        ),
                        |col| {
                            col.child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .child(format!(
                                        "{} Quality ({}%)",
                                        self.export_preset.format.label(),
                                        self.export_preset.jpeg_quality
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap_1()
                                    .children([75u8, 82, 90, 95, 100].into_iter().map(|q| {
                                        let active = self.export_preset.jpeg_quality == q;
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!("eq-{q}"))))
                                            .flex_1()
                                            .py(px(2.0))
                                            .rounded_sm()
                                            .text_xs()
                                            .flex()
                                            .justify_center()
                                            .cursor_pointer()
                                            .bg(if active {
                                                rgb(0x23385c)
                                            } else {
                                                rgb(BG_CARD)
                                            })
                                            .border_1()
                                            .border_color(if active {
                                                rgb(ACCENT_BLUE)
                                            } else {
                                                rgb(BORDER_SUBTLE)
                                            })
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                app.export_preset.jpeg_quality = q;
                                                cx.notify();
                                            }))
                                            .child(format!("{q}"))
                                    })),
                            )
                        },
                    )
                    // HDR Transfer Mode pills (AVIF & JPEG XL: SDR / HDR 10-bit PQ / HDR 10-bit HLG)
                    .when(self.export_preset.format.supports_hdr(), |col| {
                        col.child(
                            div()
                                .text_xs()
                                .text_color(rgb(TEXT_SECONDARY))
                                .child("Dynamic Range (10-bit HDR)"),
                        )
                        .child(
                            div()
                                .flex()
                                .gap_1()
                                .children(crate::export::ExportHdrMode::ALL.into_iter().map(|hm| {
                                    let active = self.export_preset.hdr_mode == hm;
                                    div()
                                        .id(ElementId::Name(SharedString::from(format!(
                                            "ehdr-{hm:?}"
                                        ))))
                                        .flex_1()
                                        .py(px(2.0))
                                        .rounded_sm()
                                        .text_xs()
                                        .flex()
                                        .justify_center()
                                        .cursor_pointer()
                                        .bg(if active {
                                            rgb(0x23385c)
                                        } else {
                                            rgb(BG_CARD)
                                        })
                                        .border_1()
                                        .border_color(if active {
                                            rgb(ACCENT_BLUE)
                                        } else {
                                            rgb(BORDER_SUBTLE)
                                        })
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .on_click(cx.listener(move |app, _, _, cx| {
                                            app.export_preset.hdr_mode = hm;
                                            if hm != crate::export::ExportHdrMode::Sdr {
                                                app.export_preset.color_space =
                                                    crate::export::ExportColorSpace::Rec2020;
                                            }
                                            cx.notify();
                                        }))
                                        .child(hm.label())
                                })),
                        )
                    })
                    // Cryptographic C2PA Signing toggle
                    .child(
                        div()
                            .id("export-toggle-c2pa-sign")
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .bg(if self.export_preset.sign_c2pa {
                                rgb(0x163222)
                            } else {
                                rgb(BG_CARD)
                            })
                            .border_1()
                            .border_color(if self.export_preset.sign_c2pa {
                                rgb(ACCENT_GREEN)
                            } else {
                                rgb(BORDER_SUBTLE)
                            })
                            .text_xs()
                            .text_color(if self.export_preset.sign_c2pa {
                                rgb(0x86efac)
                            } else {
                                rgb(TEXT_SECONDARY)
                            })
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.export_preset.sign_c2pa = !app.export_preset.sign_c2pa;
                                cx.notify();
                            }))
                            .child(if self.export_preset.sign_c2pa {
                                "✓ Cryptographically Sign with C2PA (c2patool)"
                            } else {
                                "Sign Export with C2PA Content Credentials"
                            }),
                    )
                    // Bit Depth pills for PNG / TIFF (8-bit vs 16-bit Archival)
                    .when(
                        matches!(self.export_preset.format, ExportFormat::Png | ExportFormat::Tiff),
                        |col| {
                            col.child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .child("Bit Depth"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap_1()
                                    .children(ExportBitDepth::ALL.into_iter().map(|bd| {
                                        let active = self.export_preset.bit_depth == bd;
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "ebd-{bd:?}"
                                            ))))
                                            .flex_1()
                                            .py(px(2.0))
                                            .rounded_sm()
                                            .text_xs()
                                            .flex()
                                            .justify_center()
                                            .cursor_pointer()
                                            .bg(if active {
                                                rgb(0x23385c)
                                            } else {
                                                rgb(BG_CARD)
                                            })
                                            .border_1()
                                            .border_color(if active {
                                                rgb(ACCENT_BLUE)
                                            } else {
                                                rgb(BORDER_SUBTLE)
                                            })
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                app.export_preset.bit_depth = bd;
                                                cx.notify();
                                            }))
                                            .child(bd.label())
                                    })),
                            )
                        },
                    )
                    // Resize max long edge
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .child("Max Long Edge"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .children(RESIZE_OPTIONS.iter().copied().enumerate().map(|(i, opt)| {
                                let active = self.export_preset.max_long_edge == opt;
                                div()
                                    .id(ElementId::Name(SharedString::from(format!("eres-{i}"))))
                                    .px_2()
                                    .py(px(2.0))
                                    .rounded_sm()
                                    .text_xs()
                                    .cursor_pointer()
                                    .bg(if active {
                                        rgb(0x23385c)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .border_1()
                                    .border_color(if active {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        app.export_preset.max_long_edge = opt;
                                        cx.notify();
                                    }))
                                    .child(resize_label(opt))
                            })),
                    )
                    // Filename pattern
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .child("Filename Pattern"),
                    )
                    .child(self.render_text_box(
                        InputFieldId::ExportFilenamePattern,
                        &self.export_filename_buf,
                        "{dateCaptured:YYYYMMDD}_{filenameNoExt}",
                        false,
                        cx,
                    ))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(0x86efac))
                            .child(format!("Preview: {sample_name}")),
                    )
                    // Color space & embedded ICC profile
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .child("Color Space"),
                            )
                            .child(
                                div()
                                    .id("btn-exp-embed-icc")
                                    .px_2()
                                    .py(px(1.0))
                                    .rounded_sm()
                                    .text_xs()
                                    .cursor_pointer()
                                    .bg(if self.export_preset.embed_icc_profile {
                                        rgb(0x23385c)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .border_1()
                                    .border_color(if self.export_preset.embed_icc_profile {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .text_color(if self.export_preset.embed_icc_profile {
                                        rgb(0x93c5fd)
                                    } else {
                                        rgb(TEXT_MUTED)
                                    })
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.export_preset.embed_icc_profile =
                                            !app.export_preset.embed_icc_profile;
                                        cx.notify();
                                    }))
                                    .child(if self.export_preset.embed_icc_profile {
                                        "Embed ICC: On"
                                    } else {
                                        "Embed ICC: Off"
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .children(ExportColorSpace::ALL.into_iter().map(|cs| {
                                let active = self.export_preset.color_space == cs;
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "ecs-{cs:?}"
                                    ))))
                                    .flex_1()
                                    .py(px(2.0))
                                    .rounded_sm()
                                    .text_xs()
                                    .flex()
                                    .justify_center()
                                    .cursor_pointer()
                                    .bg(if active {
                                        rgb(0x23385c)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .border_1()
                                    .border_color(if active {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        app.export_preset.color_space = cs;
                                        cx.notify();
                                    }))
                                    .child(cs.label())
                            })),
                    )
                    // Metadata policy
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .child("Metadata Embedding"),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .children(ExportMetadataPolicy::ALL.into_iter().map(|pol| {
                                let active = self.export_preset.metadata_policy == pol;
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "epol-{pol:?}"
                                    ))))
                                    .flex_1()
                                    .py(px(2.0))
                                    .rounded_sm()
                                    .text_xs()
                                    .flex()
                                    .justify_center()
                                    .cursor_pointer()
                                    .bg(if active {
                                        rgb(0x23385c)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .border_1()
                                    .border_color(if active {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        app.export_preset.metadata_policy = pol;
                                        cx.notify();
                                    }))
                                    .child(pol.label())
                            })),
                    )
                    // Output Destination Mode (matches SwiftUI ExportLocationMode)
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_SECONDARY))
                            .child("Output Destination"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .children(ExportLocationMode::ALL.into_iter().map(|lm| {
                                let active = self.export_preset.location_mode == lm;
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "eloc-{lm:?}"
                                    ))))
                                    .px_1p5()
                                    .py(px(2.0))
                                    .rounded_sm()
                                    .text_xs()
                                    .cursor_pointer()
                                    .bg(if active {
                                        rgb(0x23385c)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .border_1()
                                    .border_color(if active {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        app.export_preset.location_mode = lm;
                                        cx.notify();
                                    }))
                                    .child(lm.label())
                            })),
                    )
                    .when(
                        self.export_preset.location_mode == ExportLocationMode::CustomSubfolder,
                        |col| {
                            col.child(self.render_text_box(
                                InputFieldId::ExportCustomSubfolder,
                                &self.export_custom_subfolder_buf,
                                "Subfolder name (e.g. Edited)",
                                false,
                                cx,
                            ))
                        },
                    )
                    .when(
                        self.export_preset.location_mode == ExportLocationMode::SpecificFolder,
                        |col| {
                            let chosen = self
                                .export_preset
                                .specific_folder_path
                                .as_ref()
                                .map(|p| p.display().to_string())
                                .unwrap_or_else(|| "No folder selected".to_string());
                            col.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        div()
                                            .flex_1()
                                            .text_size(px(10.0))
                                            .text_color(rgb(TEXT_MUTED))
                                            .overflow_hidden()
                                            .child(chosen),
                                    )
                                    .child(
                                        div()
                                            .id("btn-exp-pick-specific")
                                            .px_2()
                                            .py(px(2.0))
                                            .rounded_sm()
                                            .bg(rgb(0x23385c))
                                            .border_1()
                                            .border_color(rgb(ACCENT_BLUE))
                                            .text_size(px(10.0))
                                            .text_color(rgb(0xffffff))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|_app, _, _, cx| {
                                                let rx = cx.prompt_for_paths(PathPromptOptions {
                                                    files: false,
                                                    directories: true,
                                                    multiple: false,
                                                    prompt: Some(
                                                        "Choose Specific Export Destination Folder"
                                                            .into(),
                                                    ),
                                                });
                                                cx.spawn(async move |this, cx| {
                                                    if let Ok(Ok(Some(paths))) = rx.await
                                                        && let Some(dir) = paths.into_iter().next()
                                                    {
                                                        let _ = this.update(cx, |app, cx| {
                                                            app.export_preset.specific_folder_path =
                                                                Some(dir);
                                                            cx.notify();
                                                        });
                                                    }
                                                })
                                                .detach();
                                            }))
                                            .child("Choose…"),
                                    ),
                            )
                        },
                    )
                    // Edit Versions export mode (PR #156: All Edit Versions vs Main Version Only)
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_SECONDARY))
                            .child("Edit Versions"),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .children(ExportEditVersionsMode::ALL.into_iter().map(|vm| {
                                let active = self.export_preset.edit_versions_mode == vm;
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "evmode-{vm:?}"
                                    ))))
                                    .flex_1()
                                    .py(px(2.0))
                                    .rounded_sm()
                                    .text_xs()
                                    .flex()
                                    .justify_center()
                                    .cursor_pointer()
                                    .bg(if active {
                                        rgb(0x23385c)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .border_1()
                                    .border_color(if active {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        app.export_preset.edit_versions_mode = vm;
                                        cx.notify();
                                    }))
                                    .child(vm.label())
                            })),
                    )
                    // Pre-export required fields check toggle
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .child("Pre-Delivery Field Check"),
                            )
                            .child(
                                div()
                                    .id("btn-exp-req-check")
                                    .px_2()
                                    .py(px(1.0))
                                    .rounded_sm()
                                    .text_xs()
                                    .cursor_pointer()
                                    .bg(if self.export_preset.check_required_fields {
                                        rgb(0x1f3254)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .border_1()
                                    .border_color(if self.export_preset.check_required_fields {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.export_preset.check_required_fields =
                                            !app.export_preset.check_required_fields;
                                        cx.notify();
                                    }))
                                    .child(if self.export_preset.check_required_fields {
                                        "On"
                                    } else {
                                        "Off"
                                    }),
                            ),
                    )
                    // Watermark section
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .mt_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .child("Watermark (Text / PNG Logo)"),
                            )
                            .child(
                                div()
                                    .id("btn-wm-toggle")
                                    .px_2()
                                    .py(px(1.0))
                                    .rounded_sm()
                                    .text_xs()
                                    .cursor_pointer()
                                    .bg(if self.export_preset.watermark_enabled {
                                        rgb(0x1f3b2c)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .border_1()
                                    .border_color(if self.export_preset.watermark_enabled {
                                        rgb(ACCENT_GREEN)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.export_preset.watermark_enabled =
                                            !app.export_preset.watermark_enabled;
                                        cx.notify();
                                    }))
                                    .child(if self.export_preset.watermark_enabled {
                                        "Enabled"
                                    } else {
                                        "Off"
                                    }),
                            ),
                    )
                    .when(self.export_preset.watermark_enabled, |col| {
                        let logo_name = self
                            .export_preset
                            .watermark_image_path
                            .as_ref()
                            .and_then(|p| p.file_name())
                            .and_then(|s| s.to_str())
                            .map(str::to_string);
                        let has_logo = logo_name.is_some();
                        col.child(self.render_text_box(
                            InputFieldId::ExportWatermarkText,
                            &self.export_watermark_buf,
                            "© {year} {creator} (or pick PNG logo below)",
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
                                        .id("btn-pick-wm-logo")
                                        .flex_1()
                                        .px_2()
                                        .py(px(2.0))
                                        .rounded_sm()
                                        .bg(if has_logo {
                                            rgb(0x1f3652)
                                        } else {
                                            rgb(BG_CARD)
                                        })
                                        .border_1()
                                        .border_color(if has_logo {
                                            rgb(ACCENT_BLUE)
                                        } else {
                                            rgb(BORDER_SUBTLE)
                                        })
                                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                        .text_xs()
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .cursor_pointer()
                                        .on_click(cx.listener(|app, _, window, cx| {
                                            app.pick_watermark_image_file(window, cx);
                                        }))
                                        .child(match logo_name {
                                            Some(name) => format!("PNG Logo: {name}"),
                                            None => "Pick PNG Logo...".to_string(),
                                        }),
                                )
                                .when(has_logo, |row| {
                                    row.child(
                                        div()
                                            .id("btn-clear-wm-logo")
                                            .px_2()
                                            .py(px(2.0))
                                            .rounded_sm()
                                            .bg(rgb(BG_CARD))
                                            .border_1()
                                            .border_color(rgb(BORDER_SUBTLE))
                                            .hover(|s| s.bg(rgb(0x4c1d24)))
                                            .text_xs()
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|app, _, _, cx| {
                                                app.export_preset.watermark_image_path = None;
                                                cx.notify();
                                            }))
                                            .child("Clear"),
                                    )
                                }),
                        )
                        .when(has_logo, |c| {
                            c.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(TEXT_MUTED))
                                            .child("Size"),
                                    )
                                    .children([0.12f32, 0.18, 0.28, 0.40].into_iter().map(|sc| {
                                        let pct = (sc * 100.0).round() as u32;
                                        let active =
                                            (self.export_preset.watermark_scale - sc).abs() < 0.04;
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "wsc-{pct}"
                                            ))))
                                            .flex_1()
                                            .py(px(2.0))
                                            .rounded_sm()
                                            .text_xs()
                                            .flex()
                                            .justify_center()
                                            .cursor_pointer()
                                            .bg(if active {
                                                rgb(0x23385c)
                                            } else {
                                                rgb(BG_CARD)
                                            })
                                            .border_1()
                                            .border_color(if active {
                                                rgb(ACCENT_BLUE)
                                            } else {
                                                rgb(BORDER_SUBTLE)
                                            })
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                app.export_preset.watermark_scale = sc;
                                                cx.notify();
                                            }))
                                            .child(format!("{pct}%"))
                                    })),
                            )
                        })
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap_1()
                                .children(WatermarkPosition::ALL.into_iter().map(|pos| {
                                    let active = self.export_preset.watermark_position == pos;
                                    div()
                                        .id(ElementId::Name(SharedString::from(format!(
                                            "wpos-{pos:?}"
                                        ))))
                                        .min_w(px(64.0))
                                        .flex_1()
                                        .py(px(2.0))
                                        .rounded_sm()
                                        .text_xs()
                                        .flex()
                                        .justify_center()
                                        .cursor_pointer()
                                        .bg(if active {
                                            rgb(0x23385c)
                                        } else {
                                            rgb(BG_CARD)
                                        })
                                        .border_1()
                                        .border_color(if active {
                                            rgb(ACCENT_BLUE)
                                        } else {
                                            rgb(BORDER_SUBTLE)
                                        })
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .on_click(cx.listener(move |app, _, _, cx| {
                                            app.export_preset.watermark_position = pos;
                                            cx.notify();
                                        }))
                                        .child(pos.label())
                                })),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(TEXT_MUTED))
                                        .child("Opacity"),
                                )
                                .children([0.35f32, 0.55, 0.75, 0.95].into_iter().map(|op| {
                                    let pct = (op * 100.0).round() as u32;
                                    let active =
                                        (self.export_preset.watermark_opacity - op).abs() < 0.08;
                                    div()
                                        .id(ElementId::Name(SharedString::from(format!(
                                            "wop-{pct}"
                                        ))))
                                        .flex_1()
                                        .py(px(2.0))
                                        .rounded_sm()
                                        .text_xs()
                                        .flex()
                                        .justify_center()
                                        .cursor_pointer()
                                        .bg(if active {
                                            rgb(0x23385c)
                                        } else {
                                            rgb(BG_CARD)
                                        })
                                        .border_1()
                                        .border_color(if active {
                                            rgb(ACCENT_BLUE)
                                        } else {
                                            rgb(BORDER_SUBTLE)
                                        })
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .on_click(cx.listener(move |app, _, _, cx| {
                                            app.export_preset.watermark_opacity = op;
                                            cx.notify();
                                        }))
                                        .child(format!("{pct}%"))
                                })),
                        )
                    })
                    // Save preset row
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .mt_1()
                            .child(div().flex_1().child(self.render_text_box(
                                InputFieldId::ExportPresetName,
                                &self.export_preset_name_buf,
                                "Save as preset name (Enter)...",
                                false,
                                cx,
                            )))
                            .child(
                                div()
                                    .id("btn-save-epre")
                                    .px_2()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(rgb(BG_CARD))
                                    .border_1()
                                    .border_color(rgb(BORDER_SUBTLE))
                                    .text_xs()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.handle_input_submit(
                                            InputFieldId::ExportPresetName,
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child("Save"),
                            ),
                    )
                    // Primary Export CTA
                    .child(
                        div()
                            .id("btn-exec-export")
                            .mt_1()
                            .py_1p5()
                            .rounded_sm()
                            .bg(rgb(ACCENT_BLUE))
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(0xffffff))
                            .flex()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.export_selected_photo(window, cx);
                            }))
                            .child(if sel_count > 1 {
                                format!(
                                    "Batch Export {sel_count} {} Photos...",
                                    self.export_preset.format.label()
                                )
                            } else {
                                format!("Export {} Photo...", self.export_preset.format.label())
                            }),
                    )
                    .child(
                        div()
                            .id("btn-exec-export-all-versions")
                            .py_1()
                            .rounded_sm()
                            .bg(rgb(BG_CARD))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .text_xs()
                            .text_color(rgb(TEXT_PRIMARY))
                            .flex()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.export_all_versions_for_selection(window, cx);
                            }))
                            .child("Export All Named Versions..."),
                    )
                    // Live Advanced Export Split-Loupe Preview & Real-Time Size Estimation
                    .child(div().h(px(1.0)).w_full().my_1().bg(rgb(BORDER_SUBTLE)))
                    .child(
                        div()
                            .p_2()
                            .rounded_md()
                            .bg(rgb(0x1f1f25))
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
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child("Live Split-Loupe & Size Estimate"),
                                    )
                                    .child(
                                        div()
                                            .id("btn-refresh-exp-preview")
                                            .px_2()
                                            .py(px(2.0))
                                            .rounded_sm()
                                            .bg(rgb(0x253858))
                                            .hover(|s| s.bg(rgb(0x2f4870)))
                                            .text_size(px(10.0))
                                            .text_color(rgb(0x93c5fd))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|app, _, _, cx| {
                                                app.refresh_advanced_export_preview(cx);
                                            }))
                                            .child(if self.export_preview_busy {
                                                "Encoding…"
                                            } else {
                                                "Preview"
                                            }),
                                    ),
                            )
                            .when_some(self.export_preview_bytes, |d, bytes| {
                                let size_str = if bytes >= 1024 * 1024 {
                                    format!("{:.2} MB", bytes as f64 / (1024.0 * 1024.0))
                                } else {
                                    format!("{:.0} KB", bytes as f64 / 1024.0)
                                };
                                let dim_str = self
                                    .export_preview_dims
                                    .map(|(w, h)| format!("{w}×{h} px"))
                                    .unwrap_or_default();
                                d.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .text_xs()
                                        .child(
                                            div()
                                                .text_color(rgb(0x86efac))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .child(format!("Est: {size_str}")),
                                        )
                                        .child(
                                            div()
                                                .text_color(rgb(TEXT_MUTED))
                                                .child(dim_str),
                                        ),
                                )
                            })
                            .when_some(
                                self.export_preview_ref_img
                                    .clone()
                                    .zip(self.export_preview_enc_img.clone()),
                                |d, (ref_img, enc_img)| {
                                    d.child(
                                        div()
                                            .h(px(120.0))
                                            .w_full()
                                            .flex()
                                            .gap(px(2.0))
                                            .rounded_sm()
                                            .overflow_hidden()
                                            .bg(rgb(0x0b0b0e))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .h_full()
                                                    .relative()
                                                    .child(
                                                        img(ref_img)
                                                            .size_full()
                                                            .object_fit(ObjectFit::Cover),
                                                    )
                                                    .child(
                                                        div()
                                                            .absolute()
                                                            .bottom(px(2.0))
                                                            .left(px(4.0))
                                                            .px_1()
                                                            .rounded_sm()
                                                            .bg(rgba(0x000000b8))
                                                            .text_size(px(9.0))
                                                            .text_color(rgb(0xe4e4e7))
                                                            .child("Ref"),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .h_full()
                                                    .relative()
                                                    .child(
                                                        img(enc_img)
                                                            .size_full()
                                                            .object_fit(ObjectFit::Cover),
                                                    )
                                                    .child(
                                                        div()
                                                            .absolute()
                                                            .bottom(px(2.0))
                                                            .right(px(4.0))
                                                            .px_1()
                                                            .rounded_sm()
                                                            .bg(rgba(0x000000b8))
                                                            .text_size(px(9.0))
                                                            .text_color(rgb(0x93c5fd))
                                                            .child(self.export_preset.format.label()),
                                                    ),
                                            ),
                                    )
                                },
                            ),
                    )
                    // Backup Edited Files Sheet (Edited_*, Signed_*, Uploaded/, .photo_metadata, .face_data, *.xmp)
                    .child(
                        div()
                            .p_2()
                            .rounded_md()
                            .bg(rgb(0x1f1f25))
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
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child("Backup Edited Files"),
                                    )
                                    .when(self.backup_running, |r| {
                                        r.child(
                                            div()
                                                .id("btn-cancel-backup")
                                                .px_1p5()
                                                .py(px(1.5))
                                                .rounded_sm()
                                                .bg(rgb(0x451a1a))
                                                .text_size(px(10.0))
                                                .text_color(rgb(0xfca5a5))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|app, _, _, cx| {
                                                    app.backup_cancel.store(true, Ordering::Relaxed);
                                                    cx.notify();
                                                }))
                                                .child("Cancel"),
                                        )
                                    }),
                            )
                            .when_some(self.backup_discovery.as_ref(), |d, disc| {
                                d.child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(rgb(TEXT_MUTED))
                                        .child(format!(
                                            "{} group(s) · {} file(s) · {:.1} MB (SHA-256 verified)",
                                            disc.groups.len(),
                                            disc.total_files,
                                            disc.total_bytes as f64 / (1024.0 * 1024.0)
                                        )),
                                )
                            })
                            .child(
                                div()
                                    .id("btn-run-backup-edited")
                                    .py_1()
                                    .rounded_sm()
                                    .bg(rgb(BG_CARD))
                                    .border_1()
                                    .border_color(rgb(BORDER_SUBTLE))
                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                    .text_xs()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .flex()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.run_backup_edited_files_dialog(cx);
                                    }))
                                    .child(if self.backup_running {
                                        format!(
                                            "Backing up ({}/{})…",
                                            self.backup_progress.0, self.backup_progress.1
                                        )
                                    } else {
                                        "Backup Edited & Sidecars…".to_string()
                                    }),
                            ),
                    )
                    // Metadata CSV & HTML Contact Sheet reports
                    .child(div().h(px(1.0)).w_full().my_1().bg(rgb(BORDER_SUBTLE)))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .child("Reports & Client Proofs"),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_1p5()
                            .child(
                                div()
                                    .id("btn-export-csv")
                                    .flex_1()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(rgb(BG_CARD))
                                    .border_1()
                                    .border_color(rgb(BORDER_SUBTLE))
                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                    .text_xs()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .flex()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.export_selection_csv(window, cx);
                                    }))
                                    .child("Metadata CSV..."),
                            )
                            .child(
                                div()
                                    .id("btn-export-sheet")
                                    .flex_1()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(rgb(BG_CARD))
                                    .border_1()
                                    .border_color(rgb(BORDER_SUBTLE))
                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                    .text_xs()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .flex()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.export_selection_contact_sheet(window, cx);
                                    }))
                                    .child("Contact Sheet..."),
                            ),
                    )
                    .into_any_element()
    }
}
