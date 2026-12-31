//! Rendering of the browser's tab bar and split panes.

use super::*;

impl PhotoApp {
    /// The tab bar over the pane area: the active pane's `body`, plus the second pane when split.
    pub(super) fn render_browser_panes(
        &self,
        body: gpui::AnyElement,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let split_body: gpui::AnyElement = match self.browser_split_mode {
            BrowserSplitMode::Single => body,
            BrowserSplitMode::SideBySide => div()
                .flex_1()
                .w_full()
                .min_h_0()
                .flex()
                .flex_row()
                .overflow_hidden()
                .child(body)
                .child(self.render_secondary_browser_pane(cx))
                .into_any_element(),
            BrowserSplitMode::Stacked => div()
                .flex_1()
                .w_full()
                .min_h_0()
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(body)
                .child(self.render_secondary_browser_pane(cx))
                .into_any_element(),
        };
        div()
            .flex_1()
            .w_full()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(self.render_browser_tab_bar(cx))
            .child(split_body)
    }

    pub(super) fn render_secondary_browser_pane(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let dir_label = self
            .secondary_pane
            .dir
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .unwrap_or("Pick Folder…")
            .to_string();
        let total = self.secondary_pane.photos.len();
        let sec_sel_count = self.secondary_pane.selected_indices.len();
        let pri_sel_count = self.selected_indices.len();
        let card_w = (self.thumb_card_width * 0.88).clamp(116.0, 260.0);
        let thumb_h = (card_w * 0.72).round();
        let thumb_fill = self.thumb_fill;
        let is_stacked = self.browser_split_mode == BrowserSplitMode::Stacked;

        div()
            .id("secondary-browser-pane")
            .flex_1()
            .min_w(px(260.0))
            .min_h(px(180.0))
            .h_full()
            .w_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(rgb(0x141417))
            .when(!is_stacked, |d| d.border_l_1().border_color(rgb(0x2e2e36)))
            .when(is_stacked, |d| d.border_t_1().border_color(rgb(0x2e2e36)))
            // Secondary Pane Header Bar: Folder name | Open | Swap | Copy/Move between panes | Close
            .child(
                div()
                    .h(px(32.0))
                    .w_full()
                    .flex_shrink_0()
                    .px_2p5()
                    .bg(rgb(0x1c1c21))
                    .border_b_1()
                    .border_color(rgb(0x2a2a32))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .text_xs()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .overflow_hidden()
                            .child(
                                div()
                                    .px_1p5()
                                    .py(px(1.0))
                                    .rounded_sm()
                                    .bg(rgb(0x253858))
                                    .text_size(px(9.5))
                                    .text_color(rgb(0x93c5fd))
                                    .child("PANE 2"),
                            )
                            .child(
                                div()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .whitespace_nowrap()
                                    .overflow_hidden()
                                    .child(format!("{dir_label} ({total})")),
                            )
                            .child(
                                div()
                                    .id("btn-sec-open-dir")
                                    .px_1p5()
                                    .py(px(1.5))
                                    .rounded_sm()
                                    .bg(rgb(BG_CARD))
                                    .border_1()
                                    .border_color(rgb(BORDER_SUBTLE))
                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                    .text_size(px(10.0))
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.pick_secondary_pane_folder(window, cx);
                                    }))
                                    .child("Open…"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .flex_shrink_0()
                            .when(pri_sel_count > 0, |row| {
                                row.child(
                                    div()
                                        .id("btn-sec-copy-from-pri")
                                        .px_1p5()
                                        .py(px(1.5))
                                        .rounded_sm()
                                        .bg(rgb(0x1f3652))
                                        .border_1()
                                        .border_color(rgb(ACCENT_BLUE))
                                        .text_size(px(10.0))
                                        .text_color(rgb(0xbfdbfe))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|app, _, window, cx| {
                                            app.transfer_between_browser_panes(
                                                true, false, window, cx,
                                            );
                                        }))
                                        .child(format!("Copy {pri_sel_count} →")),
                                )
                                .child(
                                    div()
                                        .id("btn-sec-move-from-pri")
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
                                        .on_click(cx.listener(|app, _, window, cx| {
                                            app.transfer_between_browser_panes(
                                                true, true, window, cx,
                                            );
                                        }))
                                        .child("Move →"),
                                )
                            })
                            .when(sec_sel_count > 0, |row| {
                                row.child(
                                    div()
                                        .id("btn-sec-copy-to-pri")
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
                                        .on_click(cx.listener(|app, _, window, cx| {
                                            app.transfer_between_browser_panes(
                                                false, false, window, cx,
                                            );
                                        }))
                                        .child(format!("← Copy {sec_sel_count}")),
                                )
                            })
                            .child(
                                div()
                                    .id("btn-sec-swap")
                                    .px_1p5()
                                    .py(px(1.5))
                                    .rounded_sm()
                                    .bg(rgb(BG_CARD))
                                    .border_1()
                                    .border_color(rgb(BORDER_SUBTLE))
                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                    .text_size(px(10.0))
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.swap_browser_panes(window, cx);
                                    }))
                                    .child("⇄ Swap"),
                            )
                            .child(
                                div()
                                    .id("btn-sec-close")
                                    .px_1p5()
                                    .py(px(1.5))
                                    .rounded_sm()
                                    .bg(rgb(BG_CARD))
                                    .hover(|s| s.bg(rgb(0x4c1d24)))
                                    .text_size(px(10.0))
                                    .text_color(rgb(TEXT_MUTED))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.set_browser_split_mode(
                                            BrowserSplitMode::Single,
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child("×"),
                            ),
                    ),
            )
            // Secondary Pane Thumbnail Grid
            .child(
                div()
                    .id("secondary-grid-scroll")
                    .track_scroll(&self.secondary_pane.scroll_handle)
                    .flex_1()
                    .w_full()
                    .overflow_y_scroll()
                    .p_3()
                    .when(self.secondary_pane.photos.is_empty(), |d| {
                        d.flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .child("No photos in Pane 2 — click Open… to pick another folder")
                    })
                    .when(!self.secondary_pane.photos.is_empty(), |d| {
                        d.child(
                            div()
                                .w_full()
                                .flex()
                                .flex_wrap()
                                .gap(px(10.0))
                                .children(self.secondary_pane.photos.iter().enumerate().map(
                                    |(idx, entry)| {
                                        let is_sel =
                                            self.secondary_pane.selected_indices.contains(&idx);
                                        let is_pri = self.secondary_pane.primary_index == Some(idx);
                                        let thumb = self.secondary_pane.thumbnails.get(&entry.path);
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "sec-card-{idx}"
                                            ))))
                                            .w(px(card_w))
                                            .flex()
                                            .flex_col()
                                            .gap(px(4.0))
                                            .p(px(4.0))
                                            .rounded_md()
                                            .bg(if is_sel {
                                                rgb(0x232d3f)
                                            } else {
                                                rgb(0x1b1b1d)
                                            })
                                            .hover(|s| {
                                                s.bg(if is_sel {
                                                    rgb(0x283449)
                                                } else {
                                                    rgb(0x232327)
                                                })
                                            })
                                            .cursor_pointer()
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                                                    let cmd = ev.modifiers.platform
                                                        || ev.modifiers.control;
                                                    let shift = ev.modifiers.shift;
                                                    if ev.click_count >= 2 && !cmd && !shift {
                                                        app.swap_browser_panes(window, cx);
                                                    } else {
                                                        app.select_secondary_photo(
                                                            idx, cmd, shift, cx,
                                                        );
                                                    }
                                                }),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .h(px(thumb_h))
                                                    .rounded_sm()
                                                    .overflow_hidden()
                                                    .bg(rgb(0x111113))
                                                    .border_2()
                                                    .border_color(if is_pri {
                                                        rgb(ACCENT_BLUE)
                                                    } else if is_sel {
                                                        rgb(0x60a5fa)
                                                    } else {
                                                        rgb(0x28282f)
                                                    })
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .child(match thumb {
                                                        Some(t) => img(t.image.clone())
                                                            .size_full()
                                                            .object_fit(if thumb_fill {
                                                                ObjectFit::Cover
                                                            } else {
                                                                ObjectFit::Contain
                                                            })
                                                            .into_any_element(),
                                                        None => div()
                                                            .text_xs()
                                                            .text_color(rgb(TEXT_MUTED))
                                                            .child("…")
                                                            .into_any_element(),
                                                    }),
                                            )
                                            .when(self.show_filename, |card| {
                                                card.child(
                                                    div()
                                                        .w_full()
                                                        .flex()
                                                        .justify_center()
                                                        .text_xs()
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .overflow_hidden()
                                                        .whitespace_nowrap()
                                                        .child(entry.file_name.clone()),
                                                )
                                            })
                                    },
                                )),
                        )
                    }),
            )
    }

    pub(super) fn render_browser_tab_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tabs: Vec<(usize, String, bool)> = if !self.browser_tabs.is_empty() {
            self.browser_tabs
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    let label = p
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("Folder")
                        .to_string();
                    (i, label, i == self.active_tab_index)
                })
                .collect()
        } else {
            let label = self
                .current_dir
                .as_ref()
                .and_then(|p| p.file_name().and_then(|s| s.to_str()))
                .unwrap_or("No Folder")
                .to_string();
            vec![(0, label, true)]
        };
        let can_close_tabs = !self.browser_tabs.is_empty();
        let is_split = self.browser_split_mode != BrowserSplitMode::Single;

        div()
            .id("browser-always-tab-bar")
            .h(px(28.0))
            .w_full()
            .flex_shrink_0()
            .bg(rgb(0x1d1d21))
            .border_b_1()
            .border_color(rgb(0x2d2d33))
            .flex()
            .items_center()
            .justify_between()
            .overflow_hidden()
            // Left: Folder Tabs + New Tab (+)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .children(tabs.into_iter().map(|(ti, label, active)| {
                        div()
                            .id(ElementId::Name(SharedString::from(format!(
                                "browser-tab-{ti}"
                            ))))
                            .h_full()
                            .min_w(px(76.0))
                            .max_w(px(196.0))
                            .px(px(10.0))
                            .relative()
                            .bg(if active {
                                rgb(0x222c3d)
                            } else {
                                rgb(0x1d1d21)
                            })
                            .hover(|s| {
                                s.bg(if active {
                                    rgb(0x263348)
                                } else {
                                    rgb(0x25252b)
                                })
                            })
                            .border_r_1()
                            .border_color(rgb(0x2d2d33))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .on_click(cx.listener(move |app, _, window, cx| {
                                app.tab_context_menu = None;
                                if ti < app.browser_tabs.len() {
                                    app.switch_browser_tab(ti, window, cx);
                                }
                            }))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |app, ev: &MouseDownEvent, _, cx| {
                                    app.toolbar_popover = ToolbarPopover::None;
                                    app.context_menu = None;
                                    if ti < app.browser_tabs.len() {
                                        app.tab_context_menu = Some((ti, ev.position));
                                        cx.notify();
                                    }
                                }),
                            )
                            .child(icons::icon(
                                icons::FOLDER,
                                11.5,
                                if active { ACCENT_BLUE } else { TEXT_SECONDARY },
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_xs()
                                    .font_weight(if active {
                                        gpui::FontWeight::MEDIUM
                                    } else {
                                        gpui::FontWeight::NORMAL
                                    })
                                    .text_color(if active {
                                        rgb(TEXT_PRIMARY)
                                    } else {
                                        rgb(TEXT_SECONDARY)
                                    })
                                    .child(label),
                            )
                            .when(can_close_tabs, |tab| {
                                tab.child(
                                    div()
                                        .id(ElementId::Name(SharedString::from(format!(
                                            "browser-tab-close-{ti}"
                                        ))))
                                        .flex_shrink_0()
                                        .px(px(2.0))
                                        .text_xs()
                                        .text_color(rgb(TEXT_MUTED))
                                        .hover(|s| s.text_color(rgb(0xfca5a5)))
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation()
                                        })
                                        .on_click(cx.listener(move |app, _, window, cx| {
                                            app.close_browser_tab(ti, window, cx);
                                        }))
                                        .child("×"),
                                )
                            })
                            // Active tab accent bottom indicator bar (SwiftUI BrowserPaneTab)
                            .when(active, |tab| {
                                tab.child(
                                    div()
                                        .absolute()
                                        .left_0()
                                        .right_0()
                                        .bottom_0()
                                        .h(px(2.0))
                                        .bg(rgb(ACCENT_BLUE)),
                                )
                            })
                    }))
                    .child(
                        div()
                            .id("browser-tab-new")
                            .mx(px(4.0))
                            .size(px(22.0))
                            .rounded_sm()
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .cursor_pointer()
                            .tooltip(make_tooltip("New Browser Tab"))
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.open_new_browser_tab(window, cx);
                            }))
                            .child("+"),
                    ),
            )
            // Right: Split Right / Split Down / Merge All Splits buttons (SwiftUI BrowserPaneTabBar)
            .child(
                div()
                    .flex_shrink_0()
                    .px(px(6.0))
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .child(
                        div()
                            .id("tabbar-split-right")
                            .size(px(22.0))
                            .rounded_sm()
                            .bg(if self.browser_split_mode == BrowserSplitMode::SideBySide {
                                rgb(0x253858)
                            } else {
                                rgb(0x1d1d21)
                            })
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .tooltip(make_tooltip("Split Right (Side-by-Side)"))
                            .on_click(cx.listener(|app, _, window, cx| {
                                let target = if app.browser_split_mode == BrowserSplitMode::SideBySide
                                {
                                    BrowserSplitMode::Single
                                } else {
                                    BrowserSplitMode::SideBySide
                                };
                                app.set_browser_split_mode(target, window, cx);
                            }))
                            .child(icons::icon(
                                icons::SPLIT_RIGHT,
                                12.5,
                                if self.browser_split_mode == BrowserSplitMode::SideBySide {
                                    0x93c5fd
                                } else {
                                    TEXT_SECONDARY
                                },
                            )),
                    )
                    .child(
                        div()
                            .id("tabbar-split-down")
                            .size(px(22.0))
                            .rounded_sm()
                            .bg(if self.browser_split_mode == BrowserSplitMode::Stacked {
                                rgb(0x253858)
                            } else {
                                rgb(0x1d1d21)
                            })
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .tooltip(make_tooltip("Split Down (Stacked)"))
                            .on_click(cx.listener(|app, _, window, cx| {
                                let target = if app.browser_split_mode == BrowserSplitMode::Stacked {
                                    BrowserSplitMode::Single
                                } else {
                                    BrowserSplitMode::Stacked
                                };
                                app.set_browser_split_mode(target, window, cx);
                            }))
                            .child(icons::icon(
                                icons::SPLIT_DOWN,
                                12.5,
                                if self.browser_split_mode == BrowserSplitMode::Stacked {
                                    0x93c5fd
                                } else {
                                    TEXT_SECONDARY
                                },
                            )),
                    )
                    .when(is_split, |row| {
                        row.child(
                            div()
                                .id("tabbar-merge-splits")
                                .size(px(22.0))
                                .rounded_sm()
                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .tooltip(make_tooltip("Merge Splits into Single Pane"))
                                .on_click(cx.listener(|app, _, window, cx| {
                                    app.set_browser_split_mode(BrowserSplitMode::Single, window, cx);
                                }))
                                .child(icons::icon(icons::MERGE_TABS, 12.5, TEXT_SECONDARY)),
                        )
                    }),
            )
    }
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
}
