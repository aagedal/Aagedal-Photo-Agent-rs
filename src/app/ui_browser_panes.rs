//! Rendering of the browser's panes: tab groups arranged in nested splits, as SwiftUI's
//! `BrowserPaneContainer` (Views/Browser/BrowserPaneContainer.swift). Each group is a tab bar
//! over its front pane. The active pane shows the full browser grid; the other on-screen panes
//! draw their listing as a virtualised grid from the shared thumbnail cache.

use super::browser_panes::{DIVIDER_THICKNESS, PaneDividerDrag, dragged_fractions, resolve_drop_target};
use super::*;
use crate::browser_pane_tree::{DropEdge, PaneAxis, PaneGroup, PaneNode, PaneSplit};
use gpui::{DragMoveEvent, anchored, deferred, uniform_list};
use std::ops::Range;

/// Separator lines between tabs, bars and panes.
const PANE_SEPARATOR: u32 = 0x2d2d33;

/// A tab being dragged to another tab bar or a pane edge.
#[derive(Clone)]
pub(super) struct PaneTabDrag {
    pane: String,
    title: SharedString,
}

/// The label following the cursor while a tab is dragged.
pub(super) struct PaneTabDragPreview {
    title: SharedString,
    offset: Point<Pixels>,
}

impl Render for PaneTabDragPreview {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .relative()
            .left(self.offset.x + px(12.0))
            .top(self.offset.y + px(8.0))
            .px(px(10.0))
            .py(px(4.0))
            .rounded_full()
            .bg(rgb(0x2a2a31))
            .border_1()
            .border_color(rgb(0x3a3a44))
            .shadow_md()
            .flex()
            .items_center()
            .gap(px(5.0))
            .whitespace_nowrap()
            .text_xs()
            .text_color(rgb(TEXT_PRIMARY))
            .child(icons::icon(icons::FOLDER, 11.0, TEXT_SECONDARY))
            .child(self.title.clone())
    }
}

fn accent_alpha(alpha: u8) -> gpui::Rgba {
    rgba((ACCENT_BLUE << 8) | u32::from(alpha))
}

/// Records an element's window bounds while painting.
fn frame_probe(record: impl Fn(Bounds<Pixels>) + 'static) -> impl IntoElement {
    canvas(move |bounds, _, _| record(bounds), |_, _, _, _| {}).absolute().inset_0()
}

impl PhotoApp {
    /// The pane area: the layout tree, with the active pane's `body` in its group, plus the
    /// drop preview while a tab is dragged and the resize layer while a divider is dragged.
    pub(super) fn render_browser_panes(
        &self,
        body: gpui::AnyElement,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut body = Some(body);
        let root = self.render_pane_node(self.panes.tree.root(), &mut body, cx);
        let frames = self.panes.frames.clone();
        let mut container = div()
            .id("browser-panes")
            .relative()
            .flex_1()
            .w_full()
            .min_h_0()
            .flex()
            .overflow_hidden()
            .child(frame_probe(move |b| frames.borrow_mut().container = Some(b)))
            .child(root)
            .on_drag_move(cx.listener(|app, ev: &DragMoveEvent<PaneTabDrag>, _, cx| {
                let pane = ev.drag(cx).pane.clone();
                let target = {
                    let frames = app.panes.frames.borrow();
                    resolve_drop_target(&app.panes.tree, &frames, &pane, ev.event.position)
                };
                if target != app.panes.drop_target {
                    app.panes.drop_target = target;
                    cx.notify();
                }
            }))
            .on_drop(cx.listener(|app, drag: &PaneTabDrag, window, cx| {
                if let Some(target) = app.panes.drop_target.take() {
                    app.move_pane(&drag.pane, &target.group_id, target.edge, target.tab_index, window, cx);
                }
                cx.notify();
            }));

        if cx.has_active_drag()
            && let Some(target) = self.panes.drop_target.as_ref()
        {
            let frames = self.panes.frames.borrow();
            if let Some(origin) = frames.container.map(|c| c.origin) {
                let hl = target.highlight;
                container = container.child(
                    div()
                        .absolute()
                        .left(hl.origin.x - origin.x + px(4.0))
                        .top(hl.origin.y - origin.y + px(4.0))
                        .w((hl.size.width - px(8.0)).max(px(0.0)))
                        .h((hl.size.height - px(8.0)).max(px(0.0)))
                        .rounded(px(6.0))
                        .bg(accent_alpha(0x2e))
                        .border_2()
                        .border_color(rgb(ACCENT_BLUE)),
                );
                if let (Some(x), Some(bar)) = (target.insertion_x, frames.tab_bars.get(&target.group_id)) {
                    container = container.child(
                        div()
                            .absolute()
                            .left(x - origin.x - px(1.0))
                            .top(bar.origin.y - origin.y + px(3.0))
                            .w(px(2.0))
                            .h((bar.size.height - px(6.0)).max(px(0.0)))
                            .bg(rgb(ACCENT_BLUE)),
                    );
                }
            }
        }

        if let Some(drag) = self.panes.divider_drag.as_ref() {
            let cursor = if drag.horizontal {
                gpui::CursorStyle::ResizeLeftRight
            } else {
                gpui::CursorStyle::ResizeUpDown
            };
            container = container.child(
                deferred(
                    anchored().position(point(px(0.0), px(0.0))).child(
                        div()
                            .id("pane-divider-resize-layer")
                            .occlude()
                            .w(px(10000.0))
                            .h(px(10000.0))
                            .cursor(cursor)
                            .on_mouse_move(cx.listener(|app, e: &MouseMoveEvent, _, cx| {
                                app.drag_pane_divider(e.position, cx);
                            }))
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|app, _, _, cx| {
                                    app.panes.divider_drag = None;
                                    app.save_workspace_settings();
                                    cx.notify();
                                }),
                            ),
                    ),
                )
                .with_priority(3),
            );
        }
        container
    }

    fn render_pane_node(
        &self,
        node: &PaneNode,
        body: &mut Option<gpui::AnyElement>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        match node {
            PaneNode::Group(group) => self.render_pane_group(group, body, cx),
            PaneNode::Split(split) => self.render_pane_split(split, body, cx),
        }
    }

    /// Children along one axis with draggable dividers (SwiftUI `BrowserPaneSplitView`).
    fn render_pane_split(
        &self,
        split: &PaneSplit,
        body: &mut Option<gpui::AnyElement>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let horizontal = split.axis == PaneAxis::Horizontal;
        let frames = self.panes.frames.clone();
        let split_id = split.id.clone();
        let mut el = div()
            .relative()
            .size_full()
            .min_w_0()
            .min_h_0()
            .flex()
            .overflow_hidden()
            .when(horizontal, |d| d.flex_row())
            .when(!horizontal, |d| d.flex_col())
            .child(frame_probe(move |b| {
                frames.borrow_mut().splits.insert(split_id.clone(), b);
            }));
        for (index, child) in split.children.iter().enumerate() {
            if index > 0 {
                el = el.child(self.render_pane_divider(&split.id, index - 1, horizontal, cx));
            }
            let fraction = split.fractions.get(index).copied().unwrap_or(1.0) as f32;
            el = el.child(
                div()
                    .flex_grow(fraction.max(0.0001))
                    .flex_shrink(1.0)
                    .flex_basis(px(0.0))
                    .min_w_0()
                    .min_h_0()
                    .when(horizontal, |d| d.h_full())
                    .when(!horizontal, |d| d.w_full())
                    .flex()
                    .overflow_hidden()
                    .child(self.render_pane_node(child, body, cx)),
            );
        }
        el.into_any_element()
    }

    fn render_pane_divider(
        &self,
        split_id: &str,
        index: usize,
        horizontal: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let id = split_id.to_string();
        div()
            .id(ElementId::Name(SharedString::from(format!("pane-divider-{split_id}-{index}"))))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .when(horizontal, |d| {
                d.w(px(DIVIDER_THICKNESS)).h_full().cursor(gpui::CursorStyle::ResizeLeftRight)
            })
            .when(!horizontal, |d| {
                d.h(px(DIVIDER_THICKNESS)).w_full().cursor(gpui::CursorStyle::ResizeUpDown)
            })
            .child(
                div()
                    .bg(rgb(PANE_SEPARATOR))
                    .when(horizontal, |d| d.w(px(1.0)).h_full())
                    .when(!horizontal, |d| d.h(px(1.0)).w_full()),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |app, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    app.begin_pane_divider_drag(&id, index, horizontal, ev.position, cx);
                }),
            )
    }

    /// One rectangle of the layout: a tab bar over the front pane (SwiftUI
    /// `BrowserPaneGroupView`).
    fn render_pane_group(
        &self,
        group: &PaneGroup,
        body: &mut Option<gpui::AnyElement>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let active = &self.panes.active;
        let group_is_active = group.pane_ids.iter().any(|p| p == active);
        let front = group.selected.clone();
        let front_is_active = front == *active;
        // With several rectangles on screen, mark the focused one.
        let shows_active_chrome = self.panes.tree.group_count() > 1 && front_is_active;
        let content = if front_is_active {
            body.take().unwrap_or_else(|| div().into_any_element())
        } else {
            self.render_inactive_pane(&front, cx)
        };
        let frames = self.panes.frames.clone();
        let group_id = group.id.clone();
        div()
            .size_full()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(self.render_pane_tab_bar(group, group_is_active, cx))
            .child(div().h(px(1.0)).w_full().flex_shrink_0().bg(rgb(PANE_SEPARATOR)))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(frame_probe(move |b| {
                        frames.borrow_mut().contents.insert(group_id.clone(), b);
                    }))
                    .child(content)
                    .when(shows_active_chrome, |d| {
                        d.child(div().absolute().inset_0().border_2().border_color(accent_alpha(0xd9)))
                    }),
            )
            .into_any_element()
    }

    /// A group's tabs plus New Tab, Split Right, Split Down and Merge All Splits into Tabs
    /// (SwiftUI `BrowserPaneTabBar`).
    fn render_pane_tab_bar(&self, group: &PaneGroup, group_is_active: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let frames = self.panes.frames.clone();
        let group_id = group.id.clone();
        let can_add = self.panes.can_add();
        let tabs: Vec<gpui::AnyElement> = group
            .pane_ids
            .iter()
            .filter_map(|id| self.render_pane_tab(id, *id == group.selected, cx))
            .collect();
        let button = |id: String, icon: &'static [u8], tip: &'static str, enabled: bool| {
            div()
                .id(ElementId::Name(SharedString::from(id)))
                .size(px(22.0))
                .rounded_sm()
                .flex()
                .items_center()
                .justify_center()
                .when(enabled, |d| d.cursor_pointer().hover(|s| s.bg(rgb(BG_CARD_HOVER))))
                .when(!enabled, |d| d.opacity(0.4))
                .tooltip(make_tooltip(tip))
                .child(icons::icon(icon, 12.5, TEXT_SECONDARY))
        };
        let (g1, g2, g3) = (group.id.clone(), group.id.clone(), group.id.clone());
        div()
            .id(ElementId::Name(SharedString::from(format!("pane-tab-bar-{}", group.id))))
            .relative()
            .h(px(28.0))
            .w_full()
            .flex_shrink_0()
            .flex()
            .items_center()
            .overflow_hidden()
            .bg(if group_is_active { rgb(0x24242a) } else { rgb(0x1b1b1f) })
            .child(frame_probe(move |b| {
                frames.borrow_mut().tab_bars.insert(group_id.clone(), b);
            }))
            .child(
                div()
                    .id(ElementId::Name(SharedString::from(format!("pane-tabs-{}", group.id))))
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .overflow_x_scroll()
                    .children(tabs),
            )
            .child(div().w(px(1.0)).h_full().flex_shrink_0().bg(rgb(PANE_SEPARATOR)))
            .child(
                div()
                    .flex_shrink_0()
                    .px(px(6.0))
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .child(
                        button(format!("pane-new-tab-{g1}"), icons::PLUS_SMALL, tr!("New Tab"), can_add).when(
                            can_add,
                            |d| {
                                d.on_click(cx.listener(move |app, _, window, cx| {
                                    app.add_browser_tab(Some(g1.clone()), window, cx);
                                }))
                            },
                        ),
                    )
                    .child(
                        button(format!("pane-split-right-{g2}"), icons::SPLIT_RIGHT, tr!("Split Right"), can_add)
                            .when(can_add, |d| {
                                d.on_click(cx.listener(move |app, _, window, cx| {
                                    app.split_browser_group(&g2, DropEdge::Trailing, window, cx);
                                }))
                            }),
                    )
                    .child(
                        button(format!("pane-split-down-{g3}"), icons::SPLIT_DOWN, tr!("Split Down"), can_add)
                            .when(can_add, |d| {
                                d.on_click(cx.listener(move |app, _, window, cx| {
                                    app.split_browser_group(&g3, DropEdge::Bottom, window, cx);
                                }))
                            }),
                    )
                    .when(self.panes.tree.group_count() > 1, |row| {
                        row.child(
                            button(
                                format!("pane-merge-{}", group.id),
                                icons::MERGE_TABS,
                                tr!("Merge All Splits into Tabs"),
                                true,
                            )
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.merge_all_panes_into_tabs(window, cx);
                            })),
                        )
                    }),
            )
    }

    /// One tab: click to focus, drag to another tab bar or a pane edge, right-click for its
    /// menu (SwiftUI `BrowserPaneTab`).
    fn render_pane_tab(&self, id: &str, is_front: bool, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let record = self.panes.record(id)?;
        let title: SharedString = record.title().into();
        let is_active = id == self.panes.active;
        let tooltip = record
            .dir
            .as_ref()
            .map(|d| d.display().to_string())
            .unwrap_or_else(|| tr!("Empty tab — click a folder in the sidebar to open it here").to_string());
        let hover_group = SharedString::from(format!("pane-tab-hover-{id}"));
        let frames = self.panes.frames.clone();
        let (probe_id, click_id, menu_id, close_id) = (id.to_string(), id.to_string(), id.to_string(), id.to_string());
        let drag = PaneTabDrag { pane: id.to_string(), title: title.clone() };
        Some(
            div()
                .id(ElementId::Name(SharedString::from(format!("pane-tab-{id}"))))
                .group(hover_group.clone())
                .relative()
                .flex_shrink_0()
                .w(px(150.0))
                .h_full()
                .pl(px(10.0))
                .pr(px(4.0))
                .flex()
                .items_center()
                .gap(px(4.0))
                .when(is_front, |d| d.bg(if is_active { accent_alpha(0x2e) } else { rgba(0xffffff0f) }))
                .border_r_1()
                .border_color(rgb(PANE_SEPARATOR))
                .cursor_pointer()
                .child(frame_probe(move |b| {
                    frames.borrow_mut().tabs.insert(probe_id.clone(), b);
                }))
                .child(icons::icon(icons::FOLDER, 11.0, if is_active { ACCENT_BLUE } else { TEXT_SECONDARY }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_xs()
                        .text_color(if is_front { rgb(TEXT_PRIMARY) } else { rgb(TEXT_SECONDARY) })
                        .child(title.clone()),
                )
                .child(
                    div()
                        .id(ElementId::Name(SharedString::from(format!("pane-tab-close-{id}"))))
                        .flex_shrink_0()
                        .size(px(16.0))
                        .rounded_sm()
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(!is_active, |d| d.opacity(0.0).group_hover(hover_group, |s| s.opacity(1.0)))
                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                        .tooltip(make_tooltip(tr!("Close Tab")))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |app, _, window, cx| {
                            app.close_pane(&close_id, window, cx);
                        }))
                        .child(icons::icon(icons::CLOSE_X, 9.0, TEXT_SECONDARY)),
                )
                .when(is_active, |tab| {
                    tab.child(div().absolute().left_0().right_0().bottom_0().h(px(2.0)).bg(rgb(ACCENT_BLUE)))
                })
                .tooltip(make_tooltip(tooltip))
                .on_click(cx.listener(move |app, _, window, cx| {
                    app.activate_pane(&click_id, window, cx);
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |app, ev: &MouseDownEvent, _, cx| {
                        app.toolbar_popover = ToolbarPopover::None;
                        app.context_menu = None;
                        app.panes.context_menu = Some((menu_id.clone(), ev.position));
                        cx.notify();
                    }),
                )
                .on_drag(drag, |drag, offset, _, cx| {
                    let title = drag.title.clone();
                    cx.new(|_| PaneTabDragPreview { title, offset })
                })
                .into_any_element(),
        )
    }

    /// A pane that is on screen but not focused: its listing as a virtualised grid. Any click
    /// focuses it (SwiftUI `BrowserPaneSlot`).
    fn render_inactive_pane(&self, id: &str, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Some(record) = self.panes.record(id) else {
            return div().into_any_element();
        };
        let pane = id.to_string();
        let base = div()
            .id(ElementId::Name(SharedString::from(format!("pane-body-{id}"))))
            .flex_1()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(rgb(0x1b1b1d))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |app, _, window, cx| {
                    app.click_in_inactive_pane(&pane, None, false, false, false, window, cx);
                }),
            );
        let message = |title: String, detail: &'static str| {
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_1p5()
                .child(icons::icon(icons::FOLDER, 28.0, TEXT_MUTED))
                .child(
                    div()
                        .text_sm()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(title),
                )
                .child(div().text_xs().text_color(rgb(TEXT_MUTED)).child(detail))
        };
        let Some(dir) = record.dir.as_ref() else {
            return base
                .child(message(tr!("Empty Tab").to_string(), tr!("Click a folder in the sidebar to open it here")))
                .into_any_element();
        };
        if !dir.is_dir() {
            return base
                .child(message(tr!("%@ is unavailable", record.title()), tr!("The folder may be on a disconnected drive")))
                .into_any_element();
        }
        if record.view.photos.is_empty() {
            return base
                .child(message(tr!("No Images in %@", record.title()), tr!("Click to focus this tab")))
                .into_any_element();
        }

        let (card_w, _, _) = self.pane_card_metrics();
        let measured = record.view.width.get();
        let width = if measured > 0.0 {
            measured
        } else {
            self.panes
                .tree
                .group_containing(id)
                .and_then(|g| self.panes.frames.borrow().contents.get(&g.id).map(|b| f32::from(b.size.width)))
                .unwrap_or(4.0 * (card_w + 14.0))
        };
        let cols = (((width - 28.0 + 14.0) / (card_w + 14.0)).floor() as usize).max(1);
        let rows = record.view.photos.len().div_ceil(cols);
        let width_cell = record.view.width.clone();
        let pane = id.to_string();
        base.child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                .flex()
                .flex_col()
                .child(frame_probe(move |b| width_cell.set(f32::from(b.size.width))))
                .child(
                    uniform_list(
                        ElementId::Name(SharedString::from(format!("pane-grid-{id}"))),
                        rows,
                        cx.processor(move |app, range: Range<usize>, _window, cx| {
                            app.render_pane_grid_rows(&pane, range, cols, cx)
                        }),
                    )
                    .track_scroll(&record.view.list_scroll)
                    .flex_1()
                    .w_full()
                    .pt_3p5()
                    .px_3p5(),
                ),
        )
        .into_any_element()
    }

    /// Rows `range` of an inactive pane's grid.
    fn render_pane_grid_rows(
        &mut self,
        pane: &str,
        range: Range<usize>,
        cols: usize,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let Some(record) = self.panes.record(pane) else {
            return Vec::new();
        };
        let view = &record.view;
        let photos = view.photos.clone();
        let (card_w, thumb_h, row_h) = self.pane_card_metrics();
        let card_h = row_h - 14.0;
        let thumb_fill = self.thumb_fill;
        range
            .map(|row| {
                let start = row * cols;
                let end = (start + cols).min(photos.len());
                let cards = (start..end).map(|i| {
                    let entry = &photos[i];
                    let card = view.cards.get(&entry.path).copied();
                    let rating = card.map_or(0, |c| c.rating);
                    let label = card.map_or(ColorLabel::None, |c| c.label);
                    let rejected = card.is_some_and(|c| c.rejected);
                    let selected = view.selected.contains(&entry.path);
                    let primary = view.primary.as_ref() == Some(&entry.path);
                    let label_border = (self.thumb_color_border && label != ColorLabel::None && !selected)
                        .then(|| label.rgb_hex());
                    let (left_pane, right_pane) = (pane.to_string(), pane.to_string());
                    let (left_path, right_path) = (entry.path.clone(), entry.path.clone());
                    div()
                        .id(ElementId::Name(SharedString::from(format!("pane-card-{pane}-{i}"))))
                        .w(px(card_w))
                        .h(px(card_h))
                        .flex_shrink_0()
                        .flex()
                        .flex_col()
                        .gap(px(5.0))
                        .p(px(4.0))
                        .rounded_md()
                        .bg(if selected { rgb(0x232d3f) } else { rgb(0x1b1b1d) })
                        .hover(|s| s.bg(if selected { rgb(0x283449) } else { rgb(0x232327) }))
                        .when(rejected, |d| d.opacity(0.55))
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                let cmd = ev.modifiers.platform || ev.modifiers.control;
                                app.click_in_inactive_pane(
                                    &left_pane,
                                    Some(left_path.clone()),
                                    cmd,
                                    ev.modifiers.shift,
                                    ev.click_count >= 2,
                                    window,
                                    cx,
                                );
                            }),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                app.click_in_inactive_pane(&right_pane, Some(right_path.clone()), false, false, false, window, cx);
                                if let Some(idx) = app.photos.iter().position(|p| p.path == right_path) {
                                    app.open_photo_context_menu(idx, ev.position, window, cx);
                                }
                            }),
                        )
                        .child(
                            div()
                                .w_full()
                                .h(px(thumb_h))
                                .flex_shrink_0()
                                .rounded_sm()
                                .overflow_hidden()
                                .bg(rgb(0x111113))
                                .border_2()
                                .border_color(if primary {
                                    rgb(ACCENT_BLUE)
                                } else if selected {
                                    rgb(0x60a5fa)
                                } else if let Some(hex) = label_border {
                                    rgb(hex)
                                } else {
                                    rgb(0x1b1b1d)
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(match self.thumbnails.get(&entry.path) {
                                    Some(t) => img(t.image.clone())
                                        .size_full()
                                        .object_fit(if thumb_fill { ObjectFit::Cover } else { ObjectFit::Contain })
                                        .into_any_element(),
                                    None => div()
                                        .text_xs()
                                        .text_color(rgb(TEXT_MUTED))
                                        .child(tr!("Loading..."))
                                        .into_any_element(),
                                }),
                        )
                        .child(
                            div()
                                .px_1()
                                .flex()
                                .flex_col()
                                .gap(px(3.0))
                                .when(self.show_filename, |col| {
                                    col.child(
                                        div()
                                            .h(px(16.0))
                                            .w_full()
                                            .flex()
                                            .justify_center()
                                            .text_xs()
                                            .line_height(px(16.0))
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .child(entry.file_name.clone()),
                                    )
                                })
                                .child(
                                    div()
                                        .h(px(14.0))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(1.0))
                                                .children((1u8..=rating.min(5)).map(|_| {
                                                    icons::icon(icons::STAR_FILLED, 11.0, ACCENT_STAR)
                                                })),
                                        )
                                        .when(label != ColorLabel::None, |row| {
                                            row.child(
                                                div()
                                                    .w(px((card_w * 0.22).clamp(24.0, 64.0)))
                                                    .h(px(9.0))
                                                    .rounded_sm()
                                                    .bg(rgb(label.rgb_hex())),
                                            )
                                        }),
                                ),
                        )
                });
                div()
                    .w_full()
                    .h(px(row_h))
                    .flex()
                    .gap(px(14.0))
                    .children(cards)
                    .into_any_element()
            })
            .collect()
    }

    /// A tab's right-click menu: Show in Sidebar, Reveal in Finder, Close Tab (SwiftUI
    /// `BrowserPaneTab.contextMenu`), plus copying or moving the selection into another tab.
    pub(super) fn render_tab_context_menu(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let (id, pos) = self.panes.context_menu.clone()?;
        let record = self.panes.record(&id)?;
        let dir = record.dir.clone();
        let can_transfer = dir.is_some() && id != self.panes.active && !self.selected_indices.is_empty();
        let item = |key: &str, label: &'static str, danger: bool| {
            div()
                .id(ElementId::Name(SharedString::from(format!("tab-ctx-{key}"))))
                .px_2()
                .py_1()
                .rounded_sm()
                .text_xs()
                .text_color(if danger { rgb(0xfca5a5) } else { rgb(TEXT_PRIMARY) })
                .hover(|s| s.bg(if danger { rgb(0x4c1d24) } else { rgb(ACCENT_BLUE) }))
                .cursor_pointer()
                .child(label)
        };
        let separator = || div().h(px(1.0)).my(px(2.0)).bg(rgb(0x35353f));
        let (sidebar_id, copy_id, move_id, close_id) = (id.clone(), id.clone(), id.clone(), id.clone());
        let mut panel = div()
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
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        if let Some(dir) = dir {
            panel = panel
                .child(item("show-sidebar", tr!("Show in Sidebar"), false).on_click(cx.listener(
                    move |app, _, _, cx| {
                        app.show_pane_in_sidebar(&sidebar_id, cx);
                    },
                )))
                .child(item("reveal-finder", tr!("Reveal in Finder"), false).on_click(cx.listener(
                    move |app, _, _, cx| {
                        app.reveal_folder_in_finder(&dir, cx);
                    },
                )));
            if can_transfer {
                panel = panel
                    .child(separator())
                    .child(item("copy-here", tr!("Copy Selected Photos Here"), false).on_click(cx.listener(
                        move |app, _, window, cx| {
                            app.transfer_selection_to_pane(&copy_id, false, window, cx);
                        },
                    )))
                    .child(item("move-here", tr!("Move Selected Photos Here"), false).on_click(cx.listener(
                        move |app, _, window, cx| {
                            app.transfer_selection_to_pane(&move_id, true, window, cx);
                        },
                    )));
            }
            panel = panel.child(separator());
        }
        panel = panel.child(item("close", tr!("Close Tab"), true).on_click(cx.listener(move |app, _, window, cx| {
            app.close_pane(&close_id, window, cx);
        })));

        Some(
            div()
                .id("tab-context-menu-backdrop")
                .absolute()
                .inset_0()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|app, _, _, cx| {
                        app.panes.context_menu = None;
                        cx.notify();
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|app, _, _, cx| {
                        app.panes.context_menu = None;
                        cx.notify();
                    }),
                )
                .child(panel),
        )
    }

    /// Divider mouse-down: remember the split's fractions and usable extent.
    fn begin_pane_divider_drag(
        &mut self,
        split_id: &str,
        index: usize,
        horizontal: bool,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(split) = self.panes.tree.split_with_id(split_id) else {
            return;
        };
        let Some(bounds) = self.panes.frames.borrow().splits.get(split_id).copied() else {
            return;
        };
        let total = f32::from(if horizontal { bounds.size.width } else { bounds.size.height });
        let dividers = (split.children.len().saturating_sub(1)) as f32 * DIVIDER_THICKNESS;
        self.panes.divider_drag = Some(PaneDividerDrag {
            split_id: split_id.to_string(),
            index,
            horizontal,
            start: f32::from(if horizontal { position.x } else { position.y }),
            start_fractions: split.fractions.clone(),
            usable: (total - dividers).max(1.0),
        });
        cx.notify();
    }

    fn drag_pane_divider(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(drag) = self.panes.divider_drag.clone() else {
            return;
        };
        let now = f32::from(if drag.horizontal { position.x } else { position.y });
        if let Some(fractions) = dragged_fractions(&drag.start_fractions, drag.index, now - drag.start, drag.usable) {
            self.set_pane_fractions(&drag.split_id, &fractions, cx);
        }
    }
}
