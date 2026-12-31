//! Batch Rename drawer: SwiftUI's `BatchRenameSheet` (recipe editor, preset menu, preview,
//! conflict choice) in the drawer column. State and actions live in `app::rename_editor`.

use super::super::rename_editor::{
    ComponentKind, NamePrompt, RenameMenu, RnField, fallback_name, metadata_field_name,
};
use super::super::*;
use crate::rename::{RenameItemStatus, plan_can_execute};
use crate::rename_recipe_store::CollisionChoice;
use crate::swift_rename_recipe::{CaptureFallback, MetadataField};
use gpui::{Div, Stateful};

fn element_id(name: impl Into<String>) -> ElementId {
    ElementId::Name(SharedString::from(name.into()))
}

/// A small bordered button; `active` highlights it, `enabled == false` dims it.
fn pill(
    id: impl Into<String>,
    label: impl Into<SharedString>,
    active: bool,
    enabled: bool,
) -> Stateful<Div> {
    div()
        .id(element_id(id))
        .px_2()
        .py(px(2.0))
        .rounded_sm()
        .text_xs()
        .when(enabled, |d| d.cursor_pointer())
        .bg(if active { rgb(0x23385c) } else { rgb(BG_CARD) })
        .border_1()
        .border_color(if active {
            rgb(ACCENT_BLUE)
        } else {
            rgb(BORDER_SUBTLE)
        })
        .text_color(if enabled {
            rgb(TEXT_PRIMARY)
        } else {
            rgb(TEXT_MUTED)
        })
        .child(label.into())
}

fn caption(text: impl Into<SharedString>) -> Div {
    div()
        .text_xs()
        .text_color(rgb(TEXT_SECONDARY))
        .child(text.into())
}

fn section_title(text: &'static str) -> Div {
    div()
        .text_xs()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(rgb(TEXT_SECONDARY))
        .child(text)
}

/// A vertical list of menu rows shown inline under its button.
fn menu_box() -> Div {
    div()
        .flex()
        .flex_col()
        .p_1()
        .gap(px(1.0))
        .rounded_sm()
        .bg(rgb(BG_CARD))
        .border_1()
        .border_color(rgb(BORDER_SUBTLE))
}

fn menu_row(id: impl Into<String>, label: impl Into<SharedString>, enabled: bool) -> Stateful<Div> {
    div()
        .id(element_id(id))
        .px_2()
        .py(px(3.0))
        .rounded_sm()
        .text_xs()
        .text_color(if enabled {
            rgb(TEXT_PRIMARY)
        } else {
            rgb(TEXT_MUTED)
        })
        .when(enabled, |d| {
            d.cursor_pointer().hover(|s| s.bg(rgb(0x23385c)))
        })
        .child(label.into())
}

impl PhotoApp {
    pub(super) fn render_drawer_rename(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let ed = &self.rename_editor;
        let plan = &self.cached_rename_plan;
        let count = plan.len();
        let can_execute = plan_can_execute(plan);
        let has_preset = ed.selected_preset().is_some();

        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_sm()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(TEXT_PRIMARY))
                    .child(if count == 1 {
                        tr!("Rename File")
                    } else {
                        tr!("Batch Rename")
                    }),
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
                    .child(tr!("Close ✕")),
            );

        // Preset picker ("Ad Hoc" + saved presets) and the manage menu.
        let preset_label = ed
            .selected_preset()
            .map(|p| p.name().to_string())
            .unwrap_or_else(|| tr!("Ad Hoc").to_string());
        let preset_row = div()
            .flex()
            .items_center()
            .gap_1()
            .child(caption(tr!("Preset")))
            .child(
                pill(
                    "ren-preset",
                    format!("{preset_label} ▾"),
                    ed.menu == Some(RenameMenu::Preset),
                    true,
                )
                .flex_1()
                .on_click(
                    cx.listener(|app, _, _, cx| app.rename_toggle_menu(RenameMenu::Preset, cx)),
                ),
            )
            .child(
                pill("ren-manage", "⋯", ed.menu == Some(RenameMenu::Manage), true).on_click(
                    cx.listener(|app, _, _, cx| app.rename_toggle_menu(RenameMenu::Manage, cx)),
                ),
            );
        let preset_menu = (ed.menu == Some(RenameMenu::Preset)).then(|| {
            menu_box()
                .child(
                    menu_row("ren-preset-adhoc", tr!("Ad Hoc"), true)
                        .on_click(cx.listener(|app, _, _, cx| app.rename_select_preset(None, cx))),
                )
                .children(ed.library.presets.iter().enumerate().map(|(i, preset)| {
                    let id = preset.id.clone();
                    let mark = if ed.selected_preset_id.as_deref() == Some(&preset.id) {
                        "✓ "
                    } else {
                        ""
                    };
                    menu_row(
                        format!("ren-preset-{i}"),
                        format!("{mark}{}", preset.name()),
                        true,
                    )
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.rename_select_preset(Some(id.clone()), cx)
                    }))
                }))
        });
        let manage_menu = (ed.menu == Some(RenameMenu::Manage)).then(|| {
            menu_box()
                .child(menu_row("ren-m-save", tr!("Save as New…"), true).on_click(
                    cx.listener(|app, _, _, cx| app.rename_open_name_prompt(NamePrompt::Save, cx)),
                ))
                .child(
                    menu_row("ren-m-update", tr!("Update Saved Recipe"), has_preset).when(
                        has_preset,
                        |r| {
                            r.on_click(cx.listener(|app, _, _, cx| {
                                app.rename_editor.menu = None;
                                app.rename_editor.update_selected();
                                app.rename_editor_changed(cx);
                            }))
                        },
                    ),
                )
                .child(
                    menu_row("ren-m-dup", tr!("Duplicate…"), has_preset).when(has_preset, |r| {
                        r.on_click(cx.listener(|app, _, _, cx| {
                            app.rename_open_name_prompt(NamePrompt::Duplicate, cx)
                        }))
                    }),
                )
                .child(
                    menu_row("ren-m-rename", tr!("Rename…"), has_preset).when(has_preset, |r| {
                        r.on_click(cx.listener(|app, _, _, cx| {
                            app.rename_open_name_prompt(NamePrompt::Rename, cx)
                        }))
                    }),
                )
                .child(menu_row("ren-m-import", tr!("Import…"), true).on_click(
                    cx.listener(|app, _, window, cx| app.rename_import_recipe(window, cx)),
                ))
                .child(
                    menu_row("ren-m-export", tr!("Export…"), has_preset).when(has_preset, |r| {
                        r.on_click(
                            cx.listener(|app, _, window, cx| app.rename_export_recipe(window, cx)),
                        )
                    }),
                )
                .child(
                    menu_row("ren-m-delete", tr!("Delete…"), has_preset).when(has_preset, |r| {
                        r.on_click(cx.listener(|app, _, _, cx| {
                            app.rename_editor.menu = None;
                            app.rename_editor.confirm_delete = true;
                            cx.notify();
                        }))
                    }),
                )
        });

        let name_prompt = ed.name_prompt.map(|prompt| {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .p_2()
                .rounded_sm()
                .bg(rgb(BG_CARD))
                .border_1()
                .border_color(rgb(ACCENT_BLUE))
                .child(
                    div()
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(TEXT_PRIMARY))
                        .child(prompt.title()),
                )
                .child(self.render_text_box(
                    InputFieldId::RenameRecipe(RnField::PresetName),
                    &ed.name_buf,
                    tr!("Recipe name"),
                    false,
                    cx,
                ))
                .child(caption(
                    tr!("Recipe names are unique. Presets contain filename rules only."),
                ))
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap_1()
                        .child(pill("ren-prompt-cancel", tr!("Cancel"), false, true).on_click(
                            cx.listener(|app, _, _, cx| app.rename_cancel_name_prompt(cx)),
                        ))
                        .child(pill("ren-prompt-ok", prompt.action(), true, true).on_click(
                            cx.listener(|app, _, _, cx| app.rename_submit_name_prompt(cx)),
                        )),
                )
        });

        let delete_confirm = (ed.confirm_delete && has_preset).then(|| {
            let name = ed.selected_preset().map(|p| p.name().to_string()).unwrap_or_default();
            div()
                .flex()
                .flex_col()
                .gap_1()
                .p_2()
                .rounded_sm()
                .bg(rgb(BG_CARD))
                .border_1()
                .border_color(rgb(0xe5484d))
                .child(
                    div()
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(TEXT_PRIMARY))
                        .child(tr!("Delete %@?", name)),
                )
                .child(caption(
                    tr!("The saved preset is removed. Your current editor values remain available as an ad-hoc recipe."),
                ))
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap_1()
                        .child(pill("ren-del-cancel", tr!("Cancel"), false, true).on_click(cx.listener(
                            |app, _, _, cx| {
                                app.rename_editor.confirm_delete = false;
                                cx.notify();
                            },
                        )))
                        .child(
                            pill("ren-del-ok", tr!("Delete Recipe"), false, true)
                                .text_color(rgb(0xe5484d))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.rename_editor.delete_selected();
                                    app.rename_editor_changed(cx);
                                })),
                        ),
                )
        });

        let error = ed.error.clone().map(|message| {
            div()
                .id("ren-error")
                .flex()
                .justify_between()
                .gap_1()
                .p_1()
                .rounded_sm()
                .bg(rgb(0x3b1d1f))
                .text_xs()
                .text_color(rgb(0xfca5a5))
                .cursor_pointer()
                .on_click(cx.listener(|app, _, _, cx| {
                    app.rename_editor.error = None;
                    cx.notify();
                }))
                .child(tr!("Rename Recipe Error: %@", message))
                .child(tr!("OK"))
        });

        let components = div().flex().flex_col().gap_1().children(
            ed.editor
                .components
                .iter()
                .enumerate()
                .map(|(i, _)| self.render_rename_component(i, cx)),
        );

        let add_menu = (ed.menu == Some(RenameMenu::AddComponent)).then(|| {
            menu_box().children(ComponentKind::ALL.into_iter().map(|kind| {
                menu_row(format!("ren-add-{kind:?}"), kind.display_name(), true)
                    .on_click(cx.listener(move |app, _, _, cx| app.rename_add_component(kind, cx)))
            }))
        });

        let sample = plan
            .first()
            .and_then(|item| item.requested.clone())
            .unwrap_or_else(|| "—".to_string());

        let conflicts = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child(caption(tr!("Name conflicts")))
            .children(CollisionChoice::ALL.into_iter().map(|choice| {
                pill(
                    format!("ren-col-{choice:?}"),
                    choice.display_name(),
                    ed.editor.collision == choice,
                    true,
                )
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.rename_editor.editor.collision = choice;
                    app.rename_editor_changed(cx);
                }))
            }));

        let pairs = pill(
            "btn-ren-pairs",
            if ed.include_linked_pairs {
                tr!("Sync Pairs: ON")
            } else {
                tr!("Sync Pairs: OFF")
            },
            ed.include_linked_pairs,
            true,
        )
        .on_click(cx.listener(|app, _, _, cx| {
            app.rename_editor.include_linked_pairs = !app.rename_editor.include_linked_pairs;
            app.rename_editor_changed(cx);
        }));

        let issues = plan.iter().flat_map(|item| &item.issues);
        let blockers = issues.clone().filter(|i| i.blocking).count();
        let warnings = issues.clone().filter(|i| !i.blocking).count();
        let conflicts_count = issues
            .clone()
            .filter(|i| {
                i.text.starts_with("Duplicates row")
                    || i.text.starts_with("Already exists")
                    || i.text.starts_with("Conflict resolved")
                    || i.text.starts_with("Could not find a free suffix")
            })
            .count();
        let missing = issues
            .clone()
            .filter(|i| i.text.starts_with("Missing "))
            .count();
        let invalid = issues
            .clone()
            .filter(|i| i.text.starts_with("Filename") || i.text.starts_with("Invalid regular"))
            .count();
        let case_only = issues.filter(|i| i.text == "Case-only rename").count();
        let badge = |text: String, color: u32| div().text_xs().text_color(rgb(color)).child(text);
        let summary = div()
            .flex()
            .flex_wrap()
            .gap_2()
            .child(badge(
                format!("{blockers} blockers"),
                if blockers > 0 { 0xe5484d } else { TEXT_MUTED },
            ))
            .child(badge(
                format!("{warnings} warnings"),
                if warnings > 0 {
                    ACCENT_ORANGE
                } else {
                    TEXT_MUTED
                },
            ))
            .child(badge(format!("{conflicts_count} conflicts"), TEXT_MUTED))
            .child(badge(format!("{missing} missing"), TEXT_MUTED))
            .child(badge(format!("{invalid} invalid"), TEXT_MUTED))
            .child(badge(format!("{case_only} case-only"), TEXT_MUTED));

        let rows = div()
            .flex()
            .flex_col()
            .gap_1()
            .children(plan.iter().take(40).enumerate().map(|(i, item)| {
                let blocking = item.issues.iter().filter(|x| x.blocking).count();
                let warning = item.issues.iter().filter(|x| !x.blocking).count();
                let status = if blocking > 0 {
                    tr!("Blocked (%lld)", blocking)
                } else if warning > 0 {
                    tr!("Warning (%lld)", warning)
                } else {
                    match item.status {
                        RenameItemStatus::Rename => tr!("Rename"),
                        RenameItemStatus::Unchanged => tr!("Unchanged"),
                        RenameItemStatus::Skipped => tr!("Skipped"),
                        RenameItemStatus::Blocked => tr!("Blocked"),
                    }
                    .to_string()
                };
                let status_color = if blocking > 0 {
                    0xe5484d
                } else if warning > 0 {
                    ACCENT_ORANGE
                } else {
                    TEXT_SECONDARY
                };
                let planned = match item.status {
                    RenameItemStatus::Rename | RenameItemStatus::Unchanged => {
                        path_file_name(&item.target)
                    }
                    _ => "—".to_string(),
                };
                let requested = item.requested.clone().unwrap_or_else(|| "—".to_string());
                let issue_text = item
                    .issues
                    .iter()
                    .map(|x| x.text.as_str())
                    .collect::<Vec<_>>()
                    .join("; ");
                div()
                    .id(element_id(format!("ren-row-{i}")))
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
                            .gap_1()
                            .child(
                                div()
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(path_file_name(&item.original)),
                            )
                            .child(div().text_color(rgb(status_color)).child(status)),
                    )
                    .child(
                        div()
                            .text_color(if item.changed {
                                rgb(0x86efac)
                            } else {
                                rgb(TEXT_SECONDARY)
                            })
                            .child(format!("→ {planned}")),
                    )
                    .when(requested != planned, |row| {
                        row.child(
                            div()
                                .text_color(rgb(TEXT_MUTED))
                                .child(tr!("Recipe result: %@", requested)),
                        )
                    })
                    .when(!item.linked.is_empty(), |row| {
                        row.child(
                            div()
                                .text_color(rgb(ACCENT_ORANGE))
                                .child(tr!("+%lld linked", item.linked.len())),
                        )
                    })
                    .when(!issue_text.is_empty(), |row| {
                        row.child(
                            div()
                                .text_color(if blocking > 0 {
                                    rgb(0xe5484d)
                                } else {
                                    rgb(TEXT_SECONDARY)
                                })
                                .child(issue_text),
                        )
                    })
            }));

        let footer_note = if plan.iter().any(|p| p.issues.iter().any(|x| x.blocking)) {
            Some(tr!("Resolve blocking preview issues before renaming"))
        } else if !can_execute {
            Some(tr!("Change the recipe to produce at least one new filename"))
        } else {
            None
        };
        let change_count = plan.iter().filter(|p| p.changed).count();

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
            .child(header)
            .child(caption(if count == 1 {
                tr!("1 selected file · recipe order follows the visible browser sort").to_string()
            } else {
                tr!("%lld selected files · recipe order follows the visible browser sort", count)
            }))
            .child(section_title(tr!("Filename Recipe")))
            .child(preset_row)
            .children(preset_menu)
            .children(manage_menu)
            .when(ed.has_unsaved_preset_changes(), |d| d.child(caption(tr!("✎ This preset has unsaved edits"))))
            .children(name_prompt)
            .children(delete_confirm)
            .children(error)
            .child(components)
            .child(
                pill("ren-add", tr!("+ Add Component"), ed.menu == Some(RenameMenu::AddComponent), true)
                    .on_click(cx.listener(|app, _, _, cx| app.rename_toggle_menu(RenameMenu::AddComponent, cx))),
            )
            .children(add_menu)
            .child(section_title(tr!("Live sample")))
            .child(div().text_xs().text_color(rgb(TEXT_PRIMARY)).child(sample))
            .child(conflicts)
            .child(caption(
                tr!("To preserve the file extension, include a Text component containing a dot (.) followed by Extension."),
            ))
            .child(div().flex().child(pairs))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .child(section_title(tr!("Preview")))
                    .child(caption(format!("{count} rows"))),
            )
            .child(rows)
            .when(plan.len() > 40, |col| {
                col.child(caption(tr!("…and %lld more selected photo(s)", plan.len() - 40)))
            })
            .child(summary)
            .children(footer_note.map(caption))
            .child(
                div()
                    .id("btn-exec-rename")
                    .mt_1()
                    .py_1p5()
                    .rounded_sm()
                    .bg(if can_execute { rgb(ACCENT_BLUE) } else { rgb(BG_CARD) })
                    .text_xs()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(if can_execute { rgb(0xffffff) } else { rgb(TEXT_MUTED) })
                    .flex()
                    .justify_center()
                    .when(can_execute, |d| d.cursor_pointer())
                    .on_click(cx.listener(|app, _, window, cx| {
                        app.execute_batch_rename(window, cx);
                    }))
                    .child(tr!("Rename (%lld)", change_count)),
            )
            .into_any_element()
    }

    fn render_rename_component(&self, i: usize, cx: &mut Context<Self>) -> Div {
        let ed = &self.rename_editor;
        let component = &ed.editor.components[i];
        let text_box = |field: RnField,
                        buf: &TextFieldBuffer,
                        placeholder: &'static str,
                        cx: &mut Context<Self>| {
            self.render_text_box(
                InputFieldId::RenameRecipe(field),
                buf,
                placeholder,
                false,
                cx,
            )
            .into_any_element()
        };
        let kind_menu = (ed.menu == Some(RenameMenu::Kind(i))).then(|| {
            menu_box().children(ComponentKind::ALL.into_iter().map(|kind| {
                menu_row(format!("ren-kind-{i}-{kind:?}"), kind.display_name(), true)
                    .on_click(cx.listener(move |app, _, _, cx| app.rename_set_kind(i, kind, cx)))
            }))
        });
        let head =
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    pill(
                        format!("ren-kind-{i}"),
                        format!("{} ▾", component.kind.display_name()),
                        false,
                        true,
                    )
                    .flex_1()
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.rename_toggle_menu(RenameMenu::Kind(i), cx)
                    })),
                )
                .child(pill(format!("ren-up-{i}"), "↑", false, i > 0).on_click(
                    cx.listener(move |app, _, _, cx| app.rename_move_component(i, true, cx)),
                ))
                .child(
                    pill(
                        format!("ren-down-{i}"),
                        "↓",
                        false,
                        i + 1 < ed.editor.components.len(),
                    )
                    .on_click(
                        cx.listener(move |app, _, _, cx| app.rename_move_component(i, false, cx)),
                    ),
                )
                .child(pill(format!("ren-rm-{i}"), "−", false, true).on_click(
                    cx.listener(move |app, _, _, cx| app.rename_remove_component(i, cx)),
                ));

        let body: Option<Div> = match component.kind {
            ComponentKind::Literal => Some(div().child(text_box(RnField::Literal(i), &component.literal, tr!("Text"), cx))),
            ComponentKind::Sequence => Some(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .child(div().flex_1().child(caption(tr!("Start"))).child(text_box(
                                RnField::SeqStart(i),
                                &component.seq_start,
                                "1",
                                cx,
                            )))
                            .child(div().flex_1().child(caption(tr!("Step"))).child(text_box(
                                RnField::SeqStep(i),
                                &component.seq_step,
                                "1",
                                cx,
                            )))
                            .child(div().flex_1().child(caption(tr!("Minimum digits"))).child(text_box(
                                RnField::SeqPadding(i),
                                &component.seq_padding,
                                "3",
                                cx,
                            ))),
                    )
                    .child(caption(
                        tr!("Start is the first number; Step is added for each file. Minimum digits adds leading zeros: 3 makes 7 → 007. Values 0 and 1 both leave 7 as 7; longer numbers are never shortened."),
                    )),
            ),
            ComponentKind::CaptureDate => {
                let fallback_menu = (ed.menu == Some(RenameMenu::Fallback(i))).then(|| {
                    menu_box().children(
                        [CaptureFallback::None, CaptureFallback::FileCreation, CaptureFallback::FileModification]
                            .into_iter()
                            .map(|fallback| {
                                menu_row(format!("ren-fb-{i}-{fallback:?}"), fallback_name(fallback), true).on_click(
                                    cx.listener(move |app, _, _, cx| {
                                        if let Some(c) = app.rename_editor.editor.components.get_mut(i) {
                                            c.capture_fallback = fallback;
                                        }
                                        app.rename_editor.menu = None;
                                        app.rename_editor_changed(cx);
                                    }),
                                )
                            }),
                    )
                });
                Some(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(text_box(RnField::DateFormat(i), &component.date_format, tr!("Date format"), cx))
                        .child(
                            div().flex().items_center().gap_1().child(caption(tr!("Fallback"))).child(
                                pill(
                                    format!("ren-fb-{i}"),
                                    format!("{} ▾", fallback_name(component.capture_fallback)),
                                    false,
                                    true,
                                )
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    app.rename_toggle_menu(RenameMenu::Fallback(i), cx)
                                })),
                            ),
                        )
                        .children(fallback_menu),
                )
            }
            ComponentKind::FileCreationDate | ComponentKind::FileModificationDate => Some(
                div().child(text_box(RnField::DateFormat(i), &component.date_format, tr!("Date format"), cx)),
            ),
            ComponentKind::Metadata => {
                let field_menu = (ed.menu == Some(RenameMenu::MetadataField(i))).then(|| {
                    menu_box().children(MetadataField::ALL.into_iter().map(|field| {
                        menu_row(format!("ren-mf-{i}-{field:?}"), metadata_field_name(field), true).on_click(
                            cx.listener(move |app, _, _, cx| {
                                if let Some(c) = app.rename_editor.editor.components.get_mut(i) {
                                    c.metadata_field = field;
                                }
                                app.rename_editor.menu = None;
                                app.rename_editor_changed(cx);
                            }),
                        )
                    }))
                });
                Some(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div().flex().items_center().gap_1().child(caption(tr!("Field"))).child(
                                pill(
                                    format!("ren-mf-{i}"),
                                    format!("{} ▾", metadata_field_name(component.metadata_field)),
                                    false,
                                    true,
                                )
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    app.rename_toggle_menu(RenameMenu::MetadataField(i), cx)
                                })),
                            ),
                        )
                        .children(field_menu),
                )
            }
            ComponentKind::OriginalExtension => Some(div().child(caption(
                tr!("Outputs the extension without its dot, for example jpg. Place a Text component containing . immediately before this component."),
            ))),
            ComponentKind::OriginalFilename
            | ComponentKind::OriginalStem
            | ComponentKind::JobTitle
            | ComponentKind::ImportTitle => None,
        };

        div()
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .rounded_md()
            .bg(rgb(0x1b1f27))
            .child(head)
            .children(kind_menu)
            .children(body)
    }
}
