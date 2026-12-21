use super::*;

impl SettingsWindow {
    // -----------------------------------------------------------------------

    pub(super) fn render_shortcuts_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let q = self.shortcut_search_buf.value.trim().to_ascii_lowercase();
        let (active_preset, active_profile_name, profile_snapshot, assigned_templates): (
            ShortcutPresetKind,
            String,
            ShortcutProfile,
            Vec<(u8, String)>,
        ) = {
            let a = self.app.read(cx);
            let mut v: Vec<(u8, String)> = a
                .templates
                .iter()
                .filter_map(|t| t.shortcut_slot.map(|s| (s, t.name.clone())))
                .collect();
            v.sort_by_key(|(s, _)| *s);
            (
                a.shortcut_profile.preset,
                a.shortcut_profile.name.clone(),
                a.shortcut_profile.clone(),
                v,
            )
        };

        let kb_rows = keyboard_rows(self.kb_layout);
        let kb_ctx = self.kb_context;
        let kb_mods = self.kb_mods;
        let sel_key_bindings: Vec<(String, &'static str, ShortcutCategory)> = self
            .kb_selected_key
            .as_deref()
            .map(|k| profile_snapshot.all_bindings_for_key(k, kb_ctx))
            .unwrap_or_default();

        let mod_pill = |id: &'static str,
                        label: &'static str,
                        active: bool,
                        on_toggle: Box<dyn Fn(&mut SettingsWindow) + 'static>,
                        cx: &mut Context<Self>| {
            div()
                .id(id)
                .px_2()
                .py(px(2.0))
                .rounded_sm()
                .text_size(px(10.5))
                .cursor_pointer()
                .bg(if active { rgb(ACCENT_BLUE_DIM) } else { rgb(BG_CARD) })
                .border_1()
                .border_color(if active {
                    rgb(ACCENT_BLUE)
                } else {
                    rgb(BORDER_HAIRLINE)
                })
                .text_color(if active {
                    rgb(0x93c5fd)
                } else {
                    rgb(TEXT_SECONDARY)
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    on_toggle(this);
                    cx.notify();
                }))
                .child(label)
        };

        div()
            .flex()
            .flex_col()
            .gap_3p5()
            // Interactive ANSI/ISO Visual Keyboard Map (matches SwiftUI ⌥⌘K keyboard view!)
            .child(
                self.render_group_card("Interactive Keyboard Map (ANSI / ISO)")
                    .child(
                        Self::card_body()
                            // Controls Row: Layout (ANSI/ISO) | Context | Modifier Layer Toggles
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .py_1()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .children(KeyboardLayoutKind::ALL.into_iter().map(|lay| {
                                                let active = self.kb_layout == lay;
                                                div()
                                                    .id(ElementId::Name(SharedString::from(format!(
                                                        "kb-lay-{lay:?}"
                                                    ))))
                                                    .px_2()
                                                    .py(px(2.0))
                                                    .rounded_sm()
                                                    .text_size(px(10.5))
                                                    .cursor_pointer()
                                                    .bg(if active {
                                                        rgb(ACCENT_BLUE_DIM)
                                                    } else {
                                                        rgb(BG_CARD)
                                                    })
                                                    .border_1()
                                                    .border_color(if active {
                                                        rgb(ACCENT_BLUE)
                                                    } else {
                                                        rgb(BORDER_HAIRLINE)
                                                    })
                                                    .text_color(rgb(TEXT_PRIMARY))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.kb_layout = lay;
                                                        cx.notify();
                                                    }))
                                                    .child(lay.label())
                                            })),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .children([
                                                ("Browser", ShortcutContext::Browser),
                                                ("Loupe", ShortcutContext::Loupe),
                                                ("Edit", ShortcutContext::Edit),
                                                ("Compare", ShortcutContext::Compare),
                                            ].into_iter().map(|(lbl, ctx_kind)| {
                                                let active = self.kb_context == ctx_kind;
                                                div()
                                                    .id(ElementId::Name(SharedString::from(format!(
                                                        "kb-ctx-{lbl}"
                                                    ))))
                                                    .px_1p5()
                                                    .py(px(2.0))
                                                    .rounded_sm()
                                                    .text_size(px(10.0))
                                                    .cursor_pointer()
                                                    .bg(if active {
                                                        rgb(0x28364e)
                                                    } else {
                                                        rgb(BG_CARD)
                                                    })
                                                    .border_1()
                                                    .border_color(if active {
                                                        rgb(ACCENT_BLUE)
                                                    } else {
                                                        rgb(BORDER_HAIRLINE)
                                                    })
                                                    .text_color(if active {
                                                        rgb(0xbfdbfe)
                                                    } else {
                                                        rgb(TEXT_SECONDARY)
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.kb_context = ctx_kind;
                                                        cx.notify();
                                                    }))
                                                    .child(lbl)
                                            })),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .child(mod_pill(
                                                "kb-mod-base",
                                                "Base",
                                                !kb_mods.primary
                                                    && !kb_mods.shift
                                                    && !kb_mods.alt
                                                    && !kb_mods.control,
                                                Box::new(|w| w.kb_mods = ShortcutModifiers::default()),
                                                cx,
                                            ))
                                            .child(mod_pill(
                                                "kb-mod-pri",
                                                "⌘/Ctrl",
                                                kb_mods.primary,
                                                Box::new(|w| w.kb_mods.primary = !w.kb_mods.primary),
                                                cx,
                                            ))
                                            .child(mod_pill(
                                                "kb-mod-shift",
                                                "⇧ Shift",
                                                kb_mods.shift,
                                                Box::new(|w| w.kb_mods.shift = !w.kb_mods.shift),
                                                cx,
                                            ))
                                            .child(mod_pill(
                                                "kb-mod-alt",
                                                "⌥ Alt",
                                                kb_mods.alt,
                                                Box::new(|w| w.kb_mods.alt = !w.kb_mods.alt),
                                                cx,
                                            ))
                                            .child(mod_pill(
                                                "kb-mod-ctrl",
                                                "⌃ Ctrl",
                                                kb_mods.control,
                                                Box::new(|w| w.kb_mods.control = !w.kb_mods.control),
                                                cx,
                                            )),
                                    ),
                            )
                            // Color Legend
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_3()
                                    .pb_1()
                                    .children(ShortcutCategory::ALL.into_iter().map(|cat| {
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .size(px(8.0))
                                                    .rounded_sm()
                                                    .bg(rgb(cat.border_hex())),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(10.0))
                                                    .text_color(rgb(TEXT_MUTED))
                                                    .child(cat.label()),
                                            )
                                    })),
                            )
                            // Visual 5-Row Proportional Keyboard Chassis
                            .child(
                                div()
                                    .p_2()
                                    .rounded_lg()
                                    .bg(rgb(0x141417))
                                    .border_1()
                                    .border_color(rgb(0x2a2a32))
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.0))
                                    .children(kb_rows.into_iter().enumerate().map(|(ri, row)| {
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "kb-row-{ri}"
                                            ))))
                                            .w_full()
                                            .flex()
                                            .items_center()
                                            .gap(px(3.5))
                                            .children(row.into_iter().map(|kc| {
                                                let bound = profile_snapshot
                                                    .inspect_key_for_mods(kc.code, kb_mods, kb_ctx);
                                                let is_sel = self
                                                    .kb_selected_key
                                                    .as_deref()
                                                    .is_some_and(|s| s.eq_ignore_ascii_case(kc.code));
                                                let (bg_hex, border_hex, hint_txt) = match bound {
                                                    Some((short_lbl, _desc, cat)) => (
                                                        cat.fill_hex(),
                                                        cat.border_hex(),
                                                        Some(short_lbl),
                                                    ),
                                                    None => (0x222227, 0x303038, None),
                                                };
                                                let code_owned = kc.code.to_string();
                                                let key_w = (kc.width_u * 40.0).round();
                                                div()
                                                    .id(ElementId::Name(SharedString::from(format!(
                                                        "kb-cap-{ri}-{}",
                                                        kc.code
                                                    ))))
                                                    .w(px(key_w))
                                                    .h(px(38.0))
                                                    .flex_grow(kc.width_u)
                                                    .px_1()
                                                    .py(px(2.0))
                                                    .rounded_md()
                                                    .bg(rgb(bg_hex))
                                                    .border_1()
                                                    .border_color(if is_sel {
                                                        rgb(0xffffff)
                                                    } else {
                                                        rgb(border_hex)
                                                    })
                                                    .hover(|s| s.border_color(rgb(0xffffff)))
                                                    .cursor_pointer()
                                                    .flex()
                                                    .flex_col()
                                                    .justify_between()
                                                    .overflow_hidden()
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.kb_selected_key =
                                                            Some(code_owned.clone());
                                                        cx.notify();
                                                    }))
                                                    .child(
                                                        div()
                                                            .text_size(px(10.0))
                                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                                            .text_color(if bound.is_some() {
                                                                rgb(0xffffff)
                                                            } else {
                                                                rgb(TEXT_MUTED)
                                                            })
                                                            .whitespace_nowrap()
                                                            .child(kc.label),
                                                    )
                                                    .when_some(hint_txt, |cap, hint| {
                                                        cap.child(
                                                            div()
                                                                .text_size(px(8.5))
                                                                .text_color(rgb(0xe4e4e7))
                                                                .whitespace_nowrap()
                                                                .overflow_hidden()
                                                                .child(hint),
                                                        )
                                                    })
                                            }))
                                    })),
                            )
                            // Selected Keycap Inspector Strip
                            .when_some(self.kb_selected_key.clone(), |body, sel_k| {
                                body.child(
                                    div()
                                        .mt_1()
                                        .p_2()
                                        .rounded_md()
                                        .bg(rgb(0x1b1b20))
                                        .border_1()
                                        .border_color(rgb(BORDER_HAIRLINE))
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_size(px(10.5))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .child(format!(
                                                    "Key [{}] in {:?} mode",
                                                    sel_k.to_ascii_uppercase(),
                                                    kb_ctx
                                                )),
                                        )
                                        .when(sel_key_bindings.is_empty(), |box_el| {
                                            box_el.child(
                                                div()
                                                    .text_size(px(10.5))
                                                    .text_color(rgb(TEXT_MUTED))
                                                    .child("No bindings on this key in the selected view mode."),
                                            )
                                        })
                                        .when(!sel_key_bindings.is_empty(), |box_el| {
                                            box_el.child(
                                                div()
                                                    .flex()
                                                    .flex_wrap()
                                                    .gap_1p5()
                                                    .children(sel_key_bindings.into_iter().map(
                                                        |(chord_lbl, desc, cat)| {
                                                            div()
                                                                .px_2()
                                                                .py(px(2.0))
                                                                .rounded_sm()
                                                                .bg(rgb(cat.fill_hex()))
                                                                .border_1()
                                                                .border_color(rgb(cat.border_hex()))
                                                                .flex()
                                                                .items_center()
                                                                .gap_1p5()
                                                                .text_size(px(10.5))
                                                                .child(
                                                                    div()
                                                                        .font_weight(
                                                                            gpui::FontWeight::SEMIBOLD,
                                                                        )
                                                                        .text_color(rgb(0xffffff))
                                                                        .child(chord_lbl),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .text_color(rgb(0xe4e4e7))
                                                                        .child(desc),
                                                                )
                                                        },
                                                    )),
                                            )
                                        }),
                                )
                            }),
                    ),
            )
            // Customizable Command Bindings (Live Click-to-Record Rebinding!)
            .child(
                self.render_group_card("Custom Command Bindings (Click Record & Press Any Key Chord)")
                    .child(Self::card_body().children(
                        CUSTOMIZABLE_COMMANDS
                            .iter()
                            .filter(|cmd| {
                                q.is_empty()
                                    || cmd.label.to_ascii_lowercase().contains(&q)
                                    || cmd.id.to_ascii_lowercase().contains(&q)
                            })
                            .enumerate()
                            .map(|(i, cmd)| {
                                let is_recording =
                                    self.kb_recording_cmd.as_deref() == Some(cmd.id);
                                let custom_chord = profile_snapshot
                                    .bindings
                                    .get(cmd.id)
                                    .and_then(|b| b.primary.as_ref())
                                    .map(|c| c.display_label());
                                let cmd_id_rec = cmd.id.to_string();
                                let cmd_id_rst = cmd.id.to_string();
                                div()
                                    .flex()
                                    .flex_col()
                                    .when(i > 0, |d| d.child(Self::hairline()))
                                    .child(
                                        div()
                                            .py_1()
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
                                                            .size(px(7.0))
                                                            .rounded_full()
                                                            .bg(rgb(cmd.category.border_hex())),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(rgb(TEXT_PRIMARY))
                                                            .child(cmd.label),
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
                                                                    "sc-rec-{}",
                                                                    cmd.id
                                                                )),
                                                            ))
                                                            .px_2()
                                                            .py(px(2.0))
                                                            .rounded_sm()
                                                            .cursor_pointer()
                                                            .bg(if is_recording {
                                                                rgb(0x4c1d24)
                                                            } else if custom_chord.is_some() {
                                                                rgb(ACCENT_BLUE_DIM)
                                                            } else {
                                                                rgb(BG_CARD)
                                                            })
                                                            .border_1()
                                                            .border_color(if is_recording {
                                                                rgb(ACCENT_RED)
                                                            } else if custom_chord.is_some() {
                                                                rgb(ACCENT_BLUE)
                                                            } else {
                                                                rgb(BORDER_HAIRLINE)
                                                            })
                                                            .text_size(px(10.5))
                                                            .text_color(rgb(TEXT_PRIMARY))
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    this.active_input = None;
                                                                    this.focus_handle
                                                                        .focus(window, cx);
                                                                    this.kb_recording_cmd =
                                                                        if this
                                                                            .kb_recording_cmd
                                                                            .as_deref()
                                                                            == Some(
                                                                                cmd_id_rec.as_str(),
                                                                            )
                                                                        {
                                                                            None
                                                                        } else {
                                                                            Some(cmd_id_rec.clone())
                                                                        };
                                                                    cx.notify();
                                                                },
                                                            ))
                                                            .child(if is_recording {
                                                                "Press key chord… (Esc)".to_string()
                                                            } else {
                                                                custom_chord.clone().unwrap_or_else(
                                                                    || "Default · Rebind".to_string(),
                                                                )
                                                            }),
                                                    )
                                                    .when(custom_chord.is_some(), |r| {
                                                        r.child(
                                                            div()
                                                                .id(ElementId::Name(
                                                                    SharedString::from(format!(
                                                                        "sc-rst-{}",
                                                                        cmd.id
                                                                    )),
                                                                ))
                                                                .px_1p5()
                                                                .py(px(2.0))
                                                                .rounded_sm()
                                                                .bg(rgb(BG_CARD))
                                                                .hover(|s| {
                                                                    s.bg(rgb(BG_CARD_HOVER))
                                                                })
                                                                .text_size(px(10.0))
                                                                .text_color(rgb(TEXT_MUTED))
                                                                .cursor_pointer()
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        let mut prof = this
                                                                            .app
                                                                            .read(cx)
                                                                            .shortcut_profile
                                                                            .clone();
                                                                        prof.clear_command_binding(
                                                                            &cmd_id_rst,
                                                                        );
                                                                        save_shortcut_profile(
                                                                            &prof,
                                                                        );
                                                                        this.app.update(
                                                                            cx,
                                                                            |a, cx| {
                                                                                a.shortcut_profile =
                                                                                    prof;
                                                                                cx.notify();
                                                                            },
                                                                        );
                                                                        cx.notify();
                                                                    },
                                                                ))
                                                                .child("Reset"),
                                                        )
                                                    }),
                                            ),
                                    )
                            }),
                    )),
            )
            .child(
                self.render_group_card("Shortcut Preset & .apkeys Profile")
                    .child(
                        Self::card_body()
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_2()
                                    .py_1()
                                    .children(ShortcutPresetKind::BUILTINS.into_iter().map(
                                        |preset| {
                                            let is_active = active_preset == preset;
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "sc-preset-{preset:?}"
                                                ))))
                                                .px_2p5()
                                                .py_1()
                                                .rounded_md()
                                                .bg(if is_active {
                                                    rgb(ACCENT_BLUE_DIM)
                                                } else {
                                                    rgb(BG_CARD)
                                                })
                                                .border_1()
                                                .border_color(if is_active {
                                                    rgb(ACCENT_BLUE)
                                                } else {
                                                    rgb(BORDER_HAIRLINE)
                                                })
                                                .text_xs()
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let prof = ShortcutProfile::from_preset(preset);
                                                    save_shortcut_profile(&prof);
                                                    this.app.update(cx, |a, cx| {
                                                        a.shortcut_profile = prof;
                                                        cx.notify();
                                                    });
                                                    this.banner_message = Some((
                                                        false,
                                                        format!(
                                                            "Switched shortcuts to {}",
                                                            preset.label()
                                                        ),
                                                    ));
                                                    cx.notify();
                                                }))
                                                .child(preset.label())
                                        },
                                    )),
                            )
                            .child(Self::hairline())
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .py_1()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .child(format!("Active profile: {active_profile_name}")),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .id("sc-export-apkeys")
                                                    .px_2()
                                                    .py_1()
                                                    .rounded_sm()
                                                    .bg(rgb(BG_CARD))
                                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                    .text_xs()
                                                    .text_color(rgb(TEXT_PRIMARY))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        let out = app_config_dir()
                                                            .join("exported_shortcuts.apkeys");
                                                        let prof = this
                                                            .app
                                                            .read(cx)
                                                            .shortcut_profile
                                                            .clone();
                                                        match export_shortcut_profile_to_path(
                                                            &prof, &out,
                                                        ) {
                                                            Ok(()) => {
                                                                this.banner_message = Some((
                                                                    false,
                                                                    format!(
                                                                        "Exported .apkeys to {}",
                                                                        out.display()
                                                                    ),
                                                                ));
                                                            }
                                                            Err(e) => {
                                                                this.banner_message = Some((
                                                                    true,
                                                                    format!("Export failed: {e}"),
                                                                ));
                                                            }
                                                        }
                                                        cx.notify();
                                                    }))
                                                    .child("Export .apkeys"),
                                            )
                                            .child(
                                                div()
                                                    .id("sc-import-apkeys")
                                                    .px_2()
                                                    .py_1()
                                                    .rounded_sm()
                                                    .bg(rgb(BG_CARD))
                                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                                    .text_xs()
                                                    .text_color(rgb(TEXT_PRIMARY))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(
                                                        |_this, _, window, cx| {
                                                            let rx = cx.prompt_for_paths(
                                                                PathPromptOptions {
                                                                    files: true,
                                                                    directories: false,
                                                                    multiple: false,
                                                                    prompt: Some(
                                                                        "Import .apkeys Shortcut Profile"
                                                                            .into(),
                                                                    ),
                                                                },
                                                            );
                                                            cx.spawn_in(window, async move |this, cx| {
                                                                if let Ok(Ok(Some(paths))) = rx.await
                                                                    && let Some(p) =
                                                                        paths.into_iter().next()
                                                                {
                                                                    let _ = this.update_in(
                                                                        cx,
                                                                        |win, _, cx| {
                                                                            match import_shortcut_profile_from_path(&p) {
                                                                                Ok((prof, dropped)) => {
                                                                                    save_shortcut_profile(&prof);
                                                                                    let name = prof.name.clone();
                                                                                    win.app.update(cx, |a, cx| {
                                                                                        a.shortcut_profile = prof;
                                                                                        cx.notify();
                                                                                    });
                                                                                    win.banner_message = Some((
                                                                                        false,
                                                                                        if dropped > 0 {
                                                                                            format!("Imported '{name}' ({dropped} reserved/duplicate chord(s) skipped)")
                                                                                        } else {
                                                                                            format!("Imported shortcut profile '{name}'")
                                                                                        },
                                                                                    ));
                                                                                }
                                                                                Err(e) => {
                                                                                    win.banner_message = Some((
                                                                                        true,
                                                                                        format!("Import failed: {e}"),
                                                                                    ));
                                                                                }
                                                                            }
                                                                            cx.notify();
                                                                        },
                                                                    );
                                                                }
                                                            })
                                                            .detach();
                                                        },
                                                    ))
                                                    .child("Import .apkeys…"),
                                            ),
                                    ),
                            ),
                    ),
            )
            .child(self.render_input(
                SettingsInputId::ShortcutSearch,
                &self.shortcut_search_buf,
                "Search keyboard shortcuts by action or key…",
                false,
                cx,
            ))
            .when(!assigned_templates.is_empty(), |col| {
                col.child(
                    self.render_group_card("Assigned Control + 1–9 Template Shortcuts")
                        .child(
                            Self::card_body().child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_2()
                                    .py_1()
                                    .children(assigned_templates.into_iter().map(|(s, name)| {
                                        div()
                                            .px_2()
                                            .py_1()
                                            .rounded_md()
                                            .bg(rgb(BG_CARD))
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .child(
                                                div()
                                                    .px_1p5()
                                                    .py(px(1.0))
                                                    .rounded_sm()
                                                    .bg(rgb(ACCENT_BLUE_DIM))
                                                    .text_size(px(10.5))
                                                    .text_color(rgb(0x93c5fd))
                                                    .child(format!("⌃{s}")),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(rgb(TEXT_PRIMARY))
                                                    .child(name),
                                            )
                                    })),
                            ),
                        ),
                )
            })
            .children(SHORTCUT_GROUPS.iter().filter_map(|group| {
                let items: Vec<_> = group
                    .items
                    .iter()
                    .filter(|doc| {
                        q.is_empty()
                            || doc.description.to_ascii_lowercase().contains(&q)
                            || doc.keys.to_ascii_lowercase().contains(&q)
                            || group.title.to_ascii_lowercase().contains(&q)
                    })
                    .collect();
                if items.is_empty() {
                    return None;
                }
                Some(
                    self.render_group_card(group.title).child(
                        Self::card_body().children(items.into_iter().enumerate().map(|(i, doc)| {
                            div()
                                .flex()
                                .flex_col()
                                .when(i > 0, |d| d.child(Self::hairline()))
                                .child(
                                    div()
                                        .py_1p5()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_3()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .child(doc.description),
                                        )
                                        .child(
                                            div()
                                                .px_2()
                                                .py(px(2.0))
                                                .rounded_sm()
                                                .bg(rgb(BG_CARD))
                                                .border_1()
                                                .border_color(rgb(BORDER_HAIRLINE))
                                                .text_size(px(11.0))
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .whitespace_nowrap()
                                                .child(doc.keys),
                                        ),
                                )
                        })),
                    ),
                )
            }))
    }

}
