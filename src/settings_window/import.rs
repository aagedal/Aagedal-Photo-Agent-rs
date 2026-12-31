use super::*;

impl SettingsWindow {
    // -----------------------------------------------------------------------

    pub(super) fn render_lightroom_import_card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let cur_dir_label = self
            .app
            .read(cx)
            .current_dir_snapshot()
            .and_then(|p| p.file_name().and_then(|s| s.to_str()).map(String::from));
        let busy = self.lr_busy;
        let opts = self.lr_options.clone();

        let pill = |bg_hex: u32, fg_hex: u32, label: String| {
            div()
                .px_2()
                .py(px(1.5))
                .rounded_full()
                .bg(rgb(bg_hex))
                .text_size(px(10.5))
                .text_color(rgb(fg_hex))
                .child(label)
        };

        self.render_group_card(tr!("Lightroom Classic Catalog Import (.lrcat)")).child(
            Self::card_body()
                .gap_2p5()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .child(tr!("Import Metadata, Keywords & Edits from a Lightroom Classic Catalog")),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(rgb(TEXT_MUTED))
                                        .child(tr!("Reads a safe read-only copy of your .lrcat file (never modifies Lightroom's database) and writes IPTC/XMP sidecars, Structured Keywords, and optional Develop edits.")),
                                ),
                        )
                        .child(
                            div()
                                .id("btn-pick-lrcat")
                                .px_3()
                                .py_1p5()
                                .rounded_md()
                                .bg(if busy { rgb(BG_CARD) } else { rgb(ACCENT_BLUE) })
                                .hover(|s| if busy { s } else { s.bg(rgb(0x2563eb)) })
                                .text_xs()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(rgb(0xffffff))
                                .cursor_pointer()
                                .on_click(cx.listener(|win, _, _, cx| {
                                    win.pick_lightroom_catalog_file(cx);
                                }))
                                .child(if busy {
                                    tr!("Working…")
                                } else {
                                    tr!("Choose .lrcat Catalog…")
                                }),
                        ),
                )
                .when(!self.lr_status_detail.is_empty(), |col| {
                    col.child(
                        div()
                            .px_2p5()
                            .py_1p5()
                            .rounded_md()
                            .bg(rgb(ACCENT_BLUE_DIM))
                            .border_1()
                            .border_color(rgb(ACCENT_BLUE))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(0xdbeafe))
                                    .child(self.lr_status_detail.clone()),
                            )
                            .when(busy, |row| {
                                row.child(
                                    div()
                                        .id("btn-cancel-lrcat")
                                        .px_2()
                                        .py(px(2.0))
                                        .rounded_sm()
                                        .bg(rgb(ACCENT_RED))
                                        .text_size(px(10.5))
                                        .text_color(rgb(0xffffff))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|win, _, _, cx| {
                                            win.cancel_lightroom_import(cx);
                                        }))
                                        .child(tr!("Cancel")),
                                )
                            }),
                    )
                })
                .when_some(self.lr_preview.clone(), |col, preview| {
                    let target_count = if opts.scope_to_current_folder {
                        preview.in_current_folder
                    } else {
                        preview.matched_on_disk
                    };
                    let can_import = !busy
                        && (target_count > 0
                            || (opts.import_keywords_tree && preview.keyword_tree_nodes > 0)
                            || (opts.add_roots_to_favorites && preview.existing_roots > 0));
                    let scope_sub: &'static str = if cur_dir_label.is_some() {
                        tr!("Only write XMP/IPTC for photos inside the currently open folder instead of the entire catalog.")
                    } else {
                        tr!("Open a photo folder first to limit catalog writes to a single folder.")
                    };

                    col.child(Self::hairline())
                        // Catalog header + primary action buttons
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
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .child(preview.catalog_name.clone()),
                                        )
                                        .child(pill(
                                            0x1f3b2c,
                                            0x86efac,
                                            tr!("%lld on disk", preview.matched_on_disk),
                                        ))
                                        .when(preview.missing_on_disk > 0, |r| {
                                            r.child(pill(
                                                0x3b2d16,
                                                0xfcd34d,
                                                tr!("%lld missing", preview.missing_on_disk),
                                            ))
                                        })
                                        .when(preview.is_locked, |r| {
                                            r.child(pill(
                                                0x451a1a,
                                                0xfca5a5,
                                                tr!("Catalog Open in LR").to_string(),
                                            ))
                                        }),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .id("btn-clear-lrcat")
                                                .px_2p5()
                                                .py_1()
                                                .rounded_md()
                                                .bg(rgb(BG_CARD))
                                                .border_1()
                                                .border_color(rgb(BORDER_HAIRLINE))
                                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                .text_xs()
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|win, _, _, cx| {
                                                    if !win.lr_busy {
                                                        win.lr_catalog = None;
                                                        win.lr_preview = None;
                                                        win.lr_last_report = None;
                                                        cx.notify();
                                                    }
                                                }))
                                                .child(tr!("Clear")),
                                        )
                                        .child(
                                            div()
                                                .id("btn-apply-lrcat")
                                                .px_3()
                                                .py_1()
                                                .rounded_md()
                                                .bg(if can_import {
                                                    rgb(ACCENT_GREEN)
                                                } else {
                                                    rgb(BG_CARD)
                                                })
                                                .text_xs()
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(rgb(0xffffff))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |win, _, _, cx| {
                                                    if can_import {
                                                        win.apply_lightroom_catalog_import(cx);
                                                    }
                                                }))
                                                .child(tr!("Import Catalog (%lld)", target_count)),
                                        ),
                                ),
                        )
                        // Compact breakdown pills
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap_1()
                                .when(cur_dir_label.is_some(), |r| {
                                    r.child(pill(
                                        ACCENT_BLUE_DIM,
                                        0x93c5fd,
                                        tr!("%lld in open folder", preview.in_current_folder),
                                    ))
                                })
                                .when(preview.rated_count > 0, |r| {
                                    r.child(pill(BG_CARD, TEXT_SECONDARY, tr!("%lld rated", preview.rated_count)))
                                })
                                .when(preview.rejected_count > 0, |r| {
                                    r.child(pill(BG_CARD, TEXT_SECONDARY, tr!("%lld rejected", preview.rejected_count)))
                                })
                                .when(preview.labeled_count > 0, |r| {
                                    r.child(pill(BG_CARD, TEXT_SECONDARY, tr!("%lld labeled", preview.labeled_count)))
                                })
                                .when(preview.with_iptc_text > 0, |r| {
                                    r.child(pill(BG_CARD, TEXT_SECONDARY, tr!("%lld captioned", preview.with_iptc_text)))
                                })
                                .when(preview.with_keywords > 0, |r| {
                                    r.child(pill(BG_CARD, TEXT_SECONDARY, tr!("%lld keyworded", preview.with_keywords)))
                                })
                                .when(preview.with_people > 0, |r| {
                                    r.child(pill(BG_CARD, TEXT_SECONDARY, tr!("%lld with people", preview.with_people)))
                                })
                                .when(preview.with_gps > 0, |r| {
                                    r.child(pill(BG_CARD, TEXT_SECONDARY, tr!("%lld GPS", preview.with_gps)))
                                })
                                .when(preview.with_develop_edits > 0, |r| {
                                    r.child(pill(BG_CARD, TEXT_SECONDARY, tr!("%lld edited", preview.with_develop_edits)))
                                })
                                .when(preview.virtual_copies > 0, |r| {
                                    r.child(pill(BG_CARD, TEXT_SECONDARY, tr!("%lld virtual copies", preview.virtual_copies)))
                                })
                                .when(preview.keyword_tree_nodes > 0, |r| {
                                    r.child(pill(BG_CARD, TEXT_SECONDARY, tr!("%lld keyword terms", preview.keyword_tree_nodes)))
                                })
                                .when(preview.person_keyword_nodes > 0, |r| {
                                    r.child(pill(BG_CARD, TEXT_SECONDARY, tr!("%lld person keywords", preview.person_keyword_nodes)))
                                }),
                        )
                        // Merge mode selector
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .children(MetadataImportMergeMode::ALL.into_iter().map(|m| {
                                            let active = opts.merge_mode == m;
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "lr-mode-{m:?}"
                                                ))))
                                                .px_2p5()
                                                .py_1()
                                                .rounded_md()
                                                .bg(if active { rgb(ACCENT_BLUE_DIM) } else { rgb(BG_CARD) })
                                                .border_1()
                                                .border_color(if active { rgb(ACCENT_BLUE) } else { rgb(BORDER_HAIRLINE) })
                                                .text_xs()
                                                .text_color(if active { rgb(0xdbeafe) } else { rgb(TEXT_SECONDARY) })
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |win, _, _, cx| {
                                                    win.lr_options.merge_mode = m;
                                                    cx.notify();
                                                }))
                                                .child(tr(m.label()))
                                        })),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(rgb(TEXT_MUTED))
                                        .child(tr(opts.merge_mode.description())),
                                ),
                        )
                        // Import option toggles
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "lr-opt-kw-tree",
                            tr!("Import Hierarchical Keyword Tree"),
                            tr!("Adds Lightroom's keyword hierarchy, non-exportable categories, and synonyms to Structured Keywords."),
                            opts.import_keywords_tree,
                            |win, _| win.lr_options.import_keywords_tree = !win.lr_options.import_keywords_tree,
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "lr-opt-person-kw",
                            tr!("Map Person Keywords to Person Shown"),
                            tr!("Copies Lightroom Person-type keywords directly into IPTC Person Shown (Iptc4xmpExt:PersonInImage)."),
                            opts.map_person_keywords_to_persons_shown,
                            |win, _| {
                                win.lr_options.map_person_keywords_to_persons_shown =
                                    !win.lr_options.map_person_keywords_to_persons_shown
                            },
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "lr-opt-parent-kw",
                            tr!("Include Exportable Parent Keywords"),
                            tr!("Follows Lightroom's Include Containing Keywords flag when writing dc:subject tags."),
                            opts.include_parent_keywords,
                            |win, _| win.lr_options.include_parent_keywords = !win.lr_options.include_parent_keywords,
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "lr-opt-syn-kw",
                            tr!("Include Keyword Synonyms"),
                            tr!("Also writes Lightroom keyword synonyms into each photo's IPTC Keywords."),
                            opts.include_keyword_synonyms,
                            |win, _| win.lr_options.include_keyword_synonyms = !win.lr_options.include_keyword_synonyms,
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "lr-opt-develop",
                            tr!("Import Develop Edits & Virtual Copies"),
                            tr!("Translates Lightroom exposure, tone, WB, HSL, curves, crop & rotation into XMP edits, and saves Virtual Copies as named Versions."),
                            opts.import_develop_edits,
                            |win, _| win.lr_options.import_develop_edits = !win.lr_options.import_develop_edits,
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "lr-opt-favs",
                            tr!("Add Existing Root Folders to Favorites"),
                            tr!("Pins found catalog root folders to the left sidebar Favorites list for quick browsing."),
                            opts.add_roots_to_favorites,
                            |win, _| win.lr_options.add_roots_to_favorites = !win.lr_options.add_roots_to_favorites,
                            cx,
                        ))
                        .child(Self::hairline())
                        .child(self.render_toggle_row(
                            "lr-opt-scope",
                            tr!("Limit to Currently Open Folder Only"),
                            scope_sub,
                            opts.scope_to_current_folder,
                            |win, _| win.lr_options.scope_to_current_folder = !win.lr_options.scope_to_current_folder,
                            cx,
                        ))
                        // Root folders summary
                        .when(!preview.root_entries.is_empty(), |c| {
                            c.child(Self::hairline()).child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(tr!(
                                                "Catalog Root Folders (%lld/%lld found on disk)",
                                                preview.existing_roots, preview.total_roots
                                            )),
                                    )
                                    .child(
                                        div()
                                            .id("lr-roots-list")
                                            .max_h(px(110.0))
                                            .overflow_y_scroll()
                                            .flex()
                                            .flex_col()
                                            .gap(px(3.0))
                                            .children(preview.root_entries.iter().map(|(path, exists)| {
                                                div()
                                                    .px_2()
                                                    .py_1()
                                                    .rounded_sm()
                                                    .bg(rgb(BG_INPUT))
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap_2()
                                                    .text_size(px(11.0))
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .overflow_hidden()
                                                            .whitespace_nowrap()
                                                            .text_color(if *exists {
                                                                rgb(TEXT_PRIMARY)
                                                            } else {
                                                                rgb(TEXT_MUTED)
                                                            })
                                                            .child(path.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(10.0))
                                                            .text_color(if *exists {
                                                                rgb(0x86efac)
                                                            } else {
                                                                rgb(0xfcd34d)
                                                            })
                                                            .child(if *exists {
                                                                tr!("Found")
                                                            } else {
                                                                tr!("Offline / Missing")
                                                            }),
                                                    )
                                            })),
                                    ),
                            )
                        })
                        // Warnings
                        .when(!preview.warnings.is_empty(), |c| {
                            c.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .children(preview.warnings.iter().map(|w| {
                                        div()
                                            .px_2p5()
                                            .py_1()
                                            .rounded_sm()
                                            .bg(rgb(0x3b2d16))
                                            .text_size(px(11.0))
                                            .text_color(rgb(0xfcd34d))
                                            .child(w.clone())
                                    })),
                            )
                        })
                })
                // Post-apply report
                .when_some(self.lr_last_report.clone(), |col, report| {
                    col.child(Self::hairline()).child(
                        div()
                            .px_2p5()
                            .py_2()
                            .rounded_md()
                            .bg(rgb(BG_INPUT))
                            .border_1()
                            .border_color(if report.photos_failed > 0 {
                                rgb(0x7f1d1d)
                            } else {
                                rgb(0x1f3b2c)
                            })
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(if report.photos_failed > 0 {
                                        rgb(0xfca5a5)
                                    } else {
                                        rgb(0x86efac)
                                    })
                                    .child(tr!(
                                        "Last Import: %lld updated • %lld unchanged • %lld missing • %lld failed",
                                        report.photos_updated,
                                        report.photos_skipped_unchanged,
                                        report.photos_missing,
                                        report.photos_failed
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .child(tr!(
                                        "Develop edits applied: %lld • Virtual copies saved as Versions: %lld • Keyword terms imported: %lld • Favorites added: %lld",
                                        report.develop_edits_applied,
                                        report.virtual_copies_saved_as_versions,
                                        report.keyword_nodes_imported,
                                        report.favorites_added
                                    )),
                            )
                            .when(!report.errors.is_empty(), |box_col| {
                                box_col.children(report.errors.iter().take(5).map(|e| {
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(rgb(0xfca5a5))
                                        .child(format!("• {e}"))
                                }))
                            }),
                    )
                }),
        )
    }

    pub(super) fn render_structured_import_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let folder_count = self.app.read(cx).photos.len();

        div()
            .flex()
            .flex_col()
            .gap_4()
            // Lightroom Classic Catalog (.lrcat) Import
            .child(self.render_lightroom_import_card(cx))
            // Structured Photo Metadata Batch Import
            .child(
                self.render_group_card(tr!("Structured Metadata Import (CSV / TSV / JSON)")).child(
                    Self::card_body()
                        .gap_2p5()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .child(
                                    div()
                                        .flex_1()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .child(tr!("Import Structured IPTC/XMP Metadata into Current Folder")),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(rgb(TEXT_MUTED))
                                                .child(tr!(
                                                    "Auto-maps Filename/Stem, Headline, Description, Keywords, Person Shown, Creator, Copyright, Location, Rating & Label across %lld photo(s).",
                                                    folder_count
                                                )),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("btn-pick-struct-meta")
                                        .px_3()
                                        .py_1p5()
                                        .rounded_md()
                                        .bg(rgb(ACCENT_BLUE))
                                        .hover(|s| s.bg(rgb(0x2563eb)))
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(rgb(0xffffff))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|win, _, _, cx| {
                                            win.pick_structured_metadata_file(cx);
                                        }))
                                        .child(tr!("Choose CSV / TSV / JSON…")),
                                ),
                        )
                        // Merge mode segmented selector
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .children(MetadataImportMergeMode::ALL.into_iter().map(|m| {
                                            let active = self.import_merge_mode == m;
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "imp-mode-{m:?}"
                                                ))))
                                                .px_2p5()
                                                .py_1()
                                                .rounded_md()
                                                .bg(if active { rgb(ACCENT_BLUE_DIM) } else { rgb(BG_CARD) })
                                                .border_1()
                                                .border_color(if active { rgb(ACCENT_BLUE) } else { rgb(BORDER_HAIRLINE) })
                                                .text_xs()
                                                .text_color(if active { rgb(0xdbeafe) } else { rgb(TEXT_SECONDARY) })
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |win, _, _, cx| {
                                                    win.import_merge_mode = m;
                                                    cx.notify();
                                                }))
                                                .child(tr(m.label()))
                                        })),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(rgb(TEXT_MUTED))
                                        .child(tr(self.import_merge_mode.description())),
                                ),
                        )
                        // Loaded batch preview
                        .when_some(self.import_batch.clone(), |col, batch| {
                            let matched_n = self.import_preview.matched.len();
                            let unmatched_n = self.import_preview.unmatched_filenames.len();
                            col.child(Self::hairline())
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
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .child(format!("{} ({})", batch.source_name, batch.format_label)),
                                                )
                                                .child(
                                                    div()
                                                        .px_2()
                                                        .py(px(1.5))
                                                        .rounded_full()
                                                        .bg(rgb(0x1f3b2c))
                                                        .text_size(px(10.5))
                                                        .text_color(rgb(0x86efac))
                                                        .child(tr!("%lld matched", matched_n)),
                                                )
                                                .when(unmatched_n > 0, |r| {
                                                    r.child(
                                                        div()
                                                            .px_2()
                                                            .py(px(1.5))
                                                            .rounded_full()
                                                            .bg(rgb(0x3b2d16))
                                                            .text_size(px(10.5))
                                                            .text_color(rgb(0xfcd34d))
                                                            .child(tr!("%lld unmatched", unmatched_n)),
                                                    )
                                                }),
                                        )
                                        .child(
                                            div()
                                                .id("btn-apply-struct-import")
                                                .px_3()
                                                .py_1()
                                                .rounded_md()
                                                .bg(if matched_n > 0 { rgb(ACCENT_GREEN) } else { rgb(BG_CARD) })
                                                .text_xs()
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(rgb(0xffffff))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|win, _, _, cx| {
                                                    win.apply_structured_metadata_import(cx);
                                                }))
                                                .child(tr!("Import & Save (%lld)", matched_n)),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .gap_1()
                                        .children(batch.detected_columns.iter().take(16).map(|c| {
                                            div()
                                                .px_1p5()
                                                .py(px(1.0))
                                                .rounded_sm()
                                                .bg(rgb(BG_CARD))
                                                .text_size(px(10.0))
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .child(c.clone())
                                        })),
                                )
                                .when(!self.import_preview.matched.is_empty(), |c| {
                                    c.child(
                                        div()
                                            .id("struct-import-preview-list")
                                            .max_h(px(170.0))
                                            .overflow_y_scroll()
                                            .flex()
                                            .flex_col()
                                            .gap(px(3.0))
                                            .children(self.import_preview.matched.iter().take(60).map(|m| {
                                                div()
                                                    .px_2()
                                                    .py_1()
                                                    .rounded_sm()
                                                    .bg(rgb(BG_INPUT))
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap_2()
                                                    .text_size(px(11.0))
                                                    .child(
                                                        div()
                                                            .font_weight(gpui::FontWeight::MEDIUM)
                                                            .text_color(rgb(0x93c5fd))
                                                            .child(m.photo_name.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .overflow_hidden()
                                                            .whitespace_nowrap()
                                                            .text_color(rgb(TEXT_SECONDARY))
                                                            .child(m.summary.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(10.0))
                                                            .text_color(rgb(TEXT_MUTED))
                                                            .child(tr!("%lld fields", m.field_count)),
                                                    )
                                            })),
                                    )
                                })
                        }),
                ),
            )
            // Photo Mechanic Code Replacements
            .child(
                self.render_group_card(tr!("Photo Mechanic Code Replacements")).child(
                    Self::card_body().child(
                        div()
                            .py_1p5()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child(tr!("Import Tab-Delimited Code Replacement (.txt)")),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(tr!("Loads code\\tvalue pairs directly into Custom {Variables} for rapid caption expansion.")),
                                    ),
                            )
                            .child(
                                div()
                                    .id("btn-import-pm-codes")
                                    .px_3()
                                    .py_1p5()
                                    .rounded_md()
                                    .bg(rgb(BG_CARD))
                                    .border_1()
                                    .border_color(rgb(BORDER_HAIRLINE))
                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                    .text_xs()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|win, _, _, cx| {
                                        win.pick_pm_code_replacements_file(cx);
                                    }))
                                    .child(tr!("Import Code File…")),
                            ),
                    ),
                ),
            )
            // Complete Library Backup & Restore
            .child(
                self.render_group_card(tr!("Complete Library Backup & Sync Archive")).child(
                    Self::card_body().child(
                        div()
                            .py_1p5()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child(tr!("Portable Settings, Templates, Keywords, Rosters & Known People")),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(tr!("Export or restore a single .apabackup.json file to move your setup between machines.")),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .id("btn-backup-export")
                                            .px_2p5()
                                            .py_1p5()
                                            .rounded_md()
                                            .bg(rgb(BG_CARD))
                                            .border_1()
                                            .border_color(rgb(BORDER_HAIRLINE))
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .text_xs()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|win, _, _, cx| {
                                                win.export_full_backup(cx);
                                            }))
                                            .child(tr!("Export Backup…")),
                                    )
                                    .child(
                                        div()
                                            .id("btn-backup-import")
                                            .px_2p5()
                                            .py_1p5()
                                            .rounded_md()
                                            .bg(rgb(BG_CARD))
                                            .border_1()
                                            .border_color(rgb(BORDER_HAIRLINE))
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .text_xs()
                                            .text_color(rgb(0x93c5fd))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|win, _, _, cx| {
                                                win.import_full_backup(cx);
                                            }))
                                            .child(tr!("Restore Backup…")),
                                    ),
                            ),
                    ),
                ),
            )
    }

    // -----------------------------------------------------------------------
    // Tab 7: Keyboard Shortcuts

}
