use super::super::*;

impl PhotoApp {
    pub(super) fn render_drawer_rename(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
                let preview_plan = &self.cached_rename_plan;
                let change_count = preview_plan.iter().filter(|p| p.changed).count();
                let linked_count: usize = preview_plan.iter().map(|p| p.linked.len()).sum();
                let recipe_count = self.rename_recipes.len();

                div()
                    .id("drawer-rename")
                    .w(px(370.0))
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
                                    .child("Batch Rename"),
                            )
                            .child(
                                div()
                                    .id("btn-close-ren")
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
                    // Saved recipes pills
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_SECONDARY))
                            .child("Recipes"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .children(self.rename_recipes.iter().enumerate().map(|(i, rec)| {
                                let rec_clone = rec.clone();
                                let active = self.rename_recipe.pattern == rec.pattern
                                    && self.rename_recipe.case_mode == rec.case_mode;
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
                                                "rrec-{i}"
                                            ))))
                                            .px_2()
                                            .py(px(2.0))
                                            .text_xs()
                                            .cursor_pointer()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                app.load_rename_recipe_into_inputs(
                                                    rec_clone.clone(),
                                                );
                                                app.rename_plan_dirty = true;
                                                cx.notify();
                                            }))
                                            .child(rec.name.clone()),
                                    )
                                    .when(recipe_count > 1, |r| {
                                        r.child(
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "rrec-rm-{i}"
                                                ))))
                                                .pr_1()
                                                .text_size(px(10.0))
                                                .text_color(rgb(TEXT_MUTED))
                                                .hover(|s| s.text_color(rgb(0xe5484d)))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |app, _, _, cx| {
                                                    if i < app.rename_recipes.len()
                                                        && app.rename_recipes.len() > 1
                                                    {
                                                        app.rename_recipes.remove(i);
                                                        save_rename_recipes(&app.rename_recipes);
                                                        cx.notify();
                                                    }
                                                }))
                                                .child("×"),
                                        )
                                    })
                            })),
                    )
                    // Pattern input
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .child("Pattern (supports {dateCaptured:YYYYMMDD}, {city}, {event}, {seq:3}, {filenameNoExt})"),
                    )
                    .child(self.render_text_box(
                        InputFieldId::RenamePattern,
                        &self.rename_pattern_buf,
                        "{dateCaptured:YYYYMMDD}_{event}_{seq:3}",
                        false,
                        cx,
                    ))
                    // Find & Replace + Start Seq
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .child(div().flex_1().child(self.render_text_box(
                                InputFieldId::RenameFind,
                                &self.rename_find_buf,
                                "Find text...",
                                false,
                                cx,
                            )))
                            .child(div().flex_1().child(self.render_text_box(
                                InputFieldId::RenameReplace,
                                &self.rename_replace_buf,
                                "Replace with...",
                                false,
                                cx,
                            )))
                            .child(div().w(px(64.0)).child(self.render_text_box(
                                InputFieldId::RenameStartSeq,
                                &self.rename_start_seq_buf,
                                "Seq",
                                false,
                                cx,
                            ))),
                    )
                    // Case mode + Linked files toggle
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_1()
                            .child(
                                div()
                                    .flex()
                                    .gap_1()
                                    .children(RenameCase::ALL.into_iter().map(|cm| {
                                        let active = self.rename_recipe.case_mode == cm;
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "rcase-{cm:?}"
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
                                                app.rename_recipe.case_mode = cm;
                                                app.rename_plan_dirty = true;
                                                cx.notify();
                                            }))
                                            .child(cm.label())
                                    })),
                            )
                            .child(
                                div()
                                    .id("btn-ren-pairs")
                                    .px_2()
                                    .py(px(2.0))
                                    .rounded_sm()
                                    .text_xs()
                                    .cursor_pointer()
                                    .bg(if self.rename_recipe.include_linked_pairs {
                                        rgb(0x1f3b2c)
                                    } else {
                                        rgb(BG_CARD)
                                    })
                                    .border_1()
                                    .border_color(if self.rename_recipe.include_linked_pairs {
                                        rgb(ACCENT_GREEN)
                                    } else {
                                        rgb(BORDER_SUBTLE)
                                    })
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.rename_recipe.include_linked_pairs =
                                            !app.rename_recipe.include_linked_pairs;
                                        app.rename_plan_dirty = true;
                                        cx.notify();
                                    }))
                                    .child(if self.rename_recipe.include_linked_pairs {
                                        "Sync Pairs: ON"
                                    } else {
                                        "Sync Pairs: OFF"
                                    }),
                            ),
                    )
                    // Save recipe row
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .child(div().flex_1().child(self.render_text_box(
                                InputFieldId::RenameRecipeName,
                                &self.rename_recipe_name_buf,
                                "Save as recipe name (Enter)...",
                                false,
                                cx,
                            )))
                            .child(
                                div()
                                    .id("btn-save-rrec")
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
                                            InputFieldId::RenameRecipeName,
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child("Save"),
                            ),
                    )
                    // Live Before -> After Preview
                    .child(
                        div()
                            .mt_1()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(format!(
                                "Live Preview ({change_count}/{} changing, +{linked_count} linked XMP/pairs)",
                                preview_plan.len()
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .children(preview_plan.iter().take(12).map(|item| {
                                let old_n = path_file_name(&item.original);
                                let new_n = path_file_name(&item.target);
                                let extra = item.linked.len();
                                div()
                                    .px_2()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(rgb(BG_CARD))
                                    .flex()
                                    .flex_col()
                                    .text_xs()
                                    .child(
                                        div()
                                            .flex()
                                            .justify_between()
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(old_n)
                                            .when(extra > 0, |row| {
                                                row.child(
                                                    div()
                                                        .text_color(rgb(ACCENT_ORANGE))
                                                        .child(format!("+{extra} linked")),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_color(if item.changed {
                                                rgb(0x86efac)
                                            } else {
                                                rgb(TEXT_SECONDARY)
                                            })
                                            .child(format!("→ {new_n}")),
                                    )
                            })),
                    )
                    .when(preview_plan.len() > 12, |col| {
                        col.child(
                            div()
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
                                .child(format!("...and {} more selected photo(s)", preview_plan.len() - 12)),
                        )
                    })
                    .child(
                        div()
                            .id("btn-exec-rename")
                            .mt_1()
                            .py_1p5()
                            .rounded_sm()
                            .bg(if change_count > 0 {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(BG_CARD)
                            })
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(0xffffff))
                            .flex()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.execute_batch_rename(window, cx);
                            }))
                            .child(format!("Rename {change_count} Selected Photo(s)")),
                    )
                    .into_any_element()
    }
}
