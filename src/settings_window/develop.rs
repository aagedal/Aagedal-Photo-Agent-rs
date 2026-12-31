//! Settings → "Develop" tab (SwiftUI PRs #166–#168), with segmented subtabs:
//! - **Sliders**: reorder the Global Develop inspector sections and hide optional controls.
//!   Rows drag from the handle, the title or open row space into one continuous drop
//!   container whose slots are centered on the dividers between rows; up/down buttons,
//!   Show All and Reset Order complete the editor.
//! - **Masking Models**: on-demand AI mask model downloads (BiRefNet Lite, SkySeg,
//!   SAM 2.1 Large), moved here from Transcription & AI.

use super::*;
use crate::ai_masking::{AI_MASK_MODEL_SPECS, AiMaskModelKind, AiMaskModelStatus};
use crate::develop_controls::{
    DevelopControlsLayout, DevelopPanelSection, DevelopSlider, RowFrame,
    develop_section_drop_insertion_index,
};
use gpui::{AnyElement, AppContext, Bounds, DragMoveEvent, Pixels};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DevelopSettingsSubtab {
    #[default]
    Sliders,
    MaskingModels,
}

impl DevelopSettingsSubtab {
    pub const ALL: [Self; 2] = [Self::Sliders, Self::MaskingModels];

    pub fn title(self) -> &'static str {
        match self {
            Self::Sliders => tr!("Sliders"),
            Self::MaskingModels => tr!("Masking Models"),
        }
    }
}

/// Transient Settings → Develop state: subtab, expanded rows and drag-to-reorder.
#[derive(Default)]
pub(super) struct DevelopSettingsState {
    subtab: DevelopSettingsSubtab,
    expanded: HashSet<DevelopPanelSection>,
    dragging: Option<DevelopPanelSection>,
    drop_insertion_index: Option<usize>,
    /// Window-space bounds of each reorder row, captured at prepaint.
    row_bounds: Rc<RefCell<HashMap<DevelopPanelSection, Bounds<Pixels>>>>,
}

/// Drag payload for reordering Global Develop sections.
struct DraggedDevelopSection {
    section: DevelopPanelSection,
}

/// Lifted copy of the row that follows the cursor while dragging.
struct DevelopSectionDragPreview {
    title: &'static str,
    width: Pixels,
}

impl Render for DevelopSectionDragPreview {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(self.width)
            .h(px(36.0))
            .px_2()
            .rounded_md()
            .bg(rgb(BG_CARD))
            .border_1()
            .border_color(rgb(ACCENT_BLUE))
            .shadow_lg()
            .opacity(0.92)
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .size(px(24.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icons::icon(icons::DRAG_HANDLE, 14.0, TEXT_PRIMARY)),
            )
            .child(
                div()
                    .text_xs()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(rgb(TEXT_PRIMARY))
                    .child(self.title),
            )
    }
}

/// SF Symbols-style `lock.fill` marking controls that are always shown.
const LOCK_ICON: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect x="5" y="11" width="14" height="10" rx="2" fill="#ffffff"/><path d="M8 11V7.5a4 4 0 0 1 8 0V11"/></svg>"##;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CheckState {
    On,
    Mixed,
    Off,
}

fn develop_checkbox(state: CheckState) -> gpui::Div {
    let on = state != CheckState::Off;
    div()
        .size(px(14.0))
        .flex_shrink_0()
        .rounded(px(3.0))
        .border_1()
        .border_color(if on {
            rgb(ACCENT_BLUE)
        } else {
            rgb(BORDER_STRONG)
        })
        .bg(if on { rgb(ACCENT_BLUE) } else { rgb(BG_INPUT) })
        .flex()
        .items_center()
        .justify_center()
        .when(state == CheckState::On, |d| {
            d.child(icons::icon(icons::CHECK, 10.0, 0xffffff))
        })
        .when(state == CheckState::Mixed, |d| {
            d.child(icons::icon(icons::MINUS_SMALL, 10.0, 0xffffff))
        })
}

/// Accent dot + line marking the insertion slot (drawn over a divider, never shifting rows).
fn develop_insertion_indicator() -> gpui::Div {
    div()
        .h(px(6.0))
        .flex()
        .items_center()
        .child(div().size(px(6.0)).rounded_full().bg(rgb(ACCENT_BLUE)))
        .child(div().flex_1().h(px(2.0)).bg(rgb(ACCENT_BLUE)))
}

fn develop_row_divider(show_indicator: bool) -> gpui::Div {
    div()
        .relative()
        .w_full()
        .h(px(1.0))
        .bg(rgb(BORDER_HAIRLINE))
        .when(show_indicator, |d| {
            d.child(
                develop_insertion_indicator()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(-2.5)),
            )
        })
}

/// Port-specific controls that travel with a section in this port's Global inspector.
fn develop_section_port_note(section: DevelopPanelSection) -> Option<&'static str> {
    match section {
        DevelopPanelSection::Exposure => {
            Some(tr!("Highlight Recovery and the RAW Decode Profile also stay visible."))
        }
        DevelopPanelSection::Detail => {
            Some(tr!("Luminance and Color Noise Reduction follow this section."))
        }
        DevelopPanelSection::FilmEmulation => {
            Some(tr!("Vignette includes Midpoint and Feather; Film Looks follow this section."))
        }
        DevelopPanelSection::Anonymizer => Some(tr!("No Global anonymizer controls in this port yet")),
        DevelopPanelSection::Color | DevelopPanelSection::ToneCurve | DevelopPanelSection::Hsl => {
            None
        }
    }
}

/// Swallows the mouse-down so row controls never start a row drag.
fn stop_row_drag(_: &MouseDownEvent, _: &mut Window, cx: &mut App) {
    cx.stop_propagation();
}

impl SettingsWindow {
    pub fn select_develop_subtab(&mut self, subtab: DevelopSettingsSubtab, cx: &mut Context<Self>) {
        self.active_tab = SettingsTab::Develop;
        self.develop.subtab = subtab;
        self.active_input = None;
        cx.notify();
    }

    /// Opens a new Settings window directly on a Develop subtab.
    pub fn with_develop_subtab(mut self, subtab: Option<DevelopSettingsSubtab>) -> Self {
        if let Some(subtab) = subtab {
            self.active_tab = SettingsTab::Develop;
            self.develop.subtab = subtab;
        }
        self
    }

    pub(super) fn set_develop_subtab_for_search(&mut self, query: &str) {
        self.develop.subtab = SettingsTab::recommended_develop_subtab(query);
    }

    fn update_develop_layout(
        &mut self,
        cx: &mut Context<Self>,
        update: impl FnOnce(&mut DevelopControlsLayout),
    ) {
        self.app.update(cx, |app, cx| {
            update(&mut app.develop_controls);
            app.save_workspace_settings();
            cx.notify();
        });
        cx.notify();
    }

    fn clear_develop_drag(&mut self) {
        self.develop.dragging = None;
        self.develop.drop_insertion_index = None;
    }

    fn develop_drop_slot(
        &self,
        y: Pixels,
        dragging: DevelopPanelSection,
        cx: &App,
    ) -> Option<usize> {
        let frames: HashMap<DevelopPanelSection, RowFrame> = self
            .develop
            .row_bounds
            .borrow()
            .iter()
            .map(|(section, bounds)| {
                (
                    *section,
                    RowFrame {
                        min_y: bounds.origin.y.into(),
                        height: bounds.size.height.into(),
                    },
                )
            })
            .collect();
        develop_section_drop_insertion_index(
            y.into(),
            &frames,
            &self.app.read(cx).develop_controls.section_order,
            Some(dragging),
        )
    }

    fn handle_develop_drag_move(
        &mut self,
        event: &DragMoveEvent<DraggedDevelopSection>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let section = event.drag(cx).section;
        let position = event.event.position;
        // Only slots the drop container would accept are highlighted.
        let slot = if event.bounds.contains(&position) {
            self.develop_drop_slot(position.y, section, cx)
        } else {
            None
        };
        if self.develop.dragging != Some(section) || self.develop.drop_insertion_index != slot {
            self.develop.dragging = Some(section);
            self.develop.drop_insertion_index = slot;
            cx.notify();
        }
    }

    fn handle_develop_drop(
        &mut self,
        dragged: &DraggedDevelopSection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let section = dragged.section;
        if let Some(slot) = self.develop_drop_slot(window.mouse_position().y, section, cx) {
            self.update_develop_layout(cx, |layout| {
                layout.move_section_to_insertion_index(section, slot);
            });
        }
        self.clear_develop_drag();
        cx.notify();
    }

    pub(super) fn render_develop_tab(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        // GPUI cancels a drag released outside the drop container and refreshes the window;
        // drop the transient state then so the faded row and indicator never linger.
        if self.develop.dragging.is_some() && !cx.has_active_drag() {
            self.clear_develop_drag();
        }
        let active_subtab = self.develop.subtab;
        div()
            .flex()
            .flex_col()
            .gap_4()
            // Segmented subtab bar: Sliders | Masking Models
            .child(
                div().flex().justify_center().child(
                    div()
                        .flex()
                        .items_center()
                        .p(px(2.0))
                        .rounded_md()
                        .bg(rgb(BG_GROUP))
                        .border_1()
                        .border_color(rgb(BORDER_HAIRLINE))
                        .gap(px(2.0))
                        .children(DevelopSettingsSubtab::ALL.into_iter().map(|st| {
                            let active = active_subtab == st;
                            div()
                                .id(ElementId::Name(SharedString::from(format!(
                                    "develop-subtab-{st:?}"
                                ))))
                                .px_4()
                                .py_1()
                                .rounded_sm()
                                .bg(if active {
                                    rgb(ACCENT_BLUE)
                                } else {
                                    rgb(BG_GROUP)
                                })
                                .hover(|s| {
                                    s.bg(if active {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BG_CARD_HOVER)
                                    })
                                })
                                .text_xs()
                                .font_weight(if active {
                                    gpui::FontWeight::SEMIBOLD
                                } else {
                                    gpui::FontWeight::MEDIUM
                                })
                                .text_color(if active {
                                    rgb(0xffffff)
                                } else {
                                    rgb(TEXT_SECONDARY)
                                })
                                .cursor_pointer()
                                .on_click(cx.listener(move |win, _, _, cx| {
                                    win.develop.subtab = st;
                                    win.clear_develop_drag();
                                    cx.notify();
                                }))
                                .child(st.title())
                        })),
                ),
            )
            .child(match active_subtab {
                DevelopSettingsSubtab::Sliders => {
                    self.render_develop_sliders_subtab(cx).into_any_element()
                }
                DevelopSettingsSubtab::MaskingModels => self
                    .render_develop_masking_models_subtab(cx)
                    .into_any_element(),
            })
    }

    fn render_develop_sliders_subtab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let layout = self.app.read(cx).develop_controls.clone();
        let order = layout.section_order.clone();
        let count = order.len();
        let drop_slot = self.develop.drop_insertion_index;

        // One continuous list: row, divider, row, … — the prepaint listener keeps the rows.
        let row_bounds = self.develop.row_bounds.clone();
        let measured_order = order.clone();
        let mut rows =
            div()
                .flex()
                .flex_col()
                .on_children_prepainted(move |bounds, _window, _cx| {
                    let mut frames = row_bounds.borrow_mut();
                    frames.clear();
                    for (section, row) in measured_order.iter().zip(bounds.iter().step_by(2)) {
                        frames.insert(*section, *row);
                    }
                });
        for (index, section) in order.iter().copied().enumerate() {
            rows = rows.child(self.render_develop_section_row(section, index, count, &layout, cx));
            if index + 1 < count {
                rows = rows.child(develop_row_divider(drop_slot == Some(index + 1)));
            }
        }

        let show_all_enabled = !layout.hidden_sliders.is_empty();
        let reset_order_enabled = !layout.is_default_order();

        self.render_synced_group_card(
            tr!("Develop Controls"),
            &[crate::swift_settings::keys::HIDDEN_DEVELOP_SLIDERS, crate::swift_settings::keys::DEVELOP_SECTION_ORDER],
        ).child(
            Self::card_body()
                .gap_2()
                .child(
                    div()
                        .pt_1()
                        .text_size(px(11.0))
                        .text_color(rgb(TEXT_MUTED))
                        .child(
                            tr!("Arrange the Global Develop sections and choose which optional controls they contain. Drag rows or use the move buttons to reorder, and expand a section to edit individual controls. Exposure, white balance, and Crop always remain available; Split Toning and Watermarks stay below the ordered sections."),
                        ),
                )
                .child(
                    div()
                        .id("develop-sections-reorder")
                        .relative()
                        .on_drag_move(cx.listener(Self::handle_develop_drag_move))
                        .on_drop(cx.listener(Self::handle_develop_drop))
                        .child(rows)
                        .when(drop_slot == Some(0), |c| {
                            c.child(
                                develop_insertion_indicator()
                                    .absolute()
                                    .left_0()
                                    .right_0()
                                    .top(px(-3.0)),
                            )
                        })
                        .when(drop_slot == Some(count), |c| {
                            c.child(
                                develop_insertion_indicator()
                                    .absolute()
                                    .left_0()
                                    .right_0()
                                    .bottom(px(-3.0)),
                            )
                        }),
                )
                .child(Self::hairline())
                .child(
                    div()
                        .pb_1()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .child(self.render_develop_text_button(
                            "develop-show-all",
                            tr!("Show All"),
                            show_all_enabled,
                            DevelopControlsLayout::show_all,
                            cx,
                        ))
                        .child(self.render_develop_text_button(
                            "develop-reset-order",
                            tr!("Reset Order"),
                            reset_order_enabled,
                            DevelopControlsLayout::reset_order,
                            cx,
                        )),
                ),
        )
    }

    fn render_develop_text_button(
        &self,
        id: &'static str,
        label: &'static str,
        enabled: bool,
        action: fn(&mut DevelopControlsLayout),
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id(id)
            .px_2()
            .py(px(3.0))
            .rounded_sm()
            .bg(rgb(BG_CARD))
            .border_1()
            .border_color(rgb(BORDER_HAIRLINE))
            .text_size(px(10.5))
            .text_color(if enabled {
                rgb(TEXT_SECONDARY)
            } else {
                rgb(TEXT_MUTED)
            })
            .when(enabled, |d| {
                d.cursor_pointer()
                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                    .on_click(cx.listener(move |win, _, _, cx| {
                        win.update_develop_layout(cx, action);
                    }))
            })
            .child(label)
    }

    fn render_develop_move_button(
        &self,
        section: DevelopPanelSection,
        offset: isize,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (icon, direction) = if offset < 0 {
            (icons::CHEVRON_UP, "up")
        } else {
            (icons::CHEVRON_DOWN, "down")
        };
        div()
            .id(ElementId::Name(SharedString::from(format!(
                "develop-sec-move-{direction}-{section:?}"
            ))))
            .size(px(20.0))
            .flex_shrink_0()
            .rounded_sm()
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(MouseButton::Left, stop_row_drag)
            .when(enabled, |d| {
                d.cursor_pointer()
                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                    .on_click(cx.listener(move |win, _, _, cx| {
                        win.update_develop_layout(cx, |layout| {
                            layout.move_section_by(section, offset);
                        });
                    }))
            })
            .child(icons::icon(
                icon,
                11.0,
                if enabled {
                    TEXT_SECONDARY
                } else {
                    BORDER_STRONG
                },
            ))
    }

    fn render_develop_section_row(
        &self,
        section: DevelopPanelSection,
        index: usize,
        count: usize,
        layout: &DevelopControlsLayout,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let expandable = section.is_expandable();
        let expanded = expandable && self.develop.expanded.contains(&section);
        let is_dragging = self.develop.dragging == Some(section);
        let always_visible = section.always_visible_control_names();
        let port_note = develop_section_port_note(section);
        let top_padding = if index == 0 { 6.0 } else { 8.0 };
        let bottom_padding = if index + 1 == count { 6.0 } else { 8.0 };
        let row_bounds = self.develop.row_bounds.clone();

        let checkbox_state = {
            let visible = section
                .optional_sliders()
                .iter()
                .filter(|slider| layout.is_slider_visible(**slider))
                .count();
            if visible == 0 {
                CheckState::Off
            } else if visible == section.optional_sliders().len() {
                CheckState::On
            } else {
                CheckState::Mixed
            }
        };

        // Drag starts from the handle, the title or open row space (controls swallow their
        // own mouse-down), like the SwiftUI direct drag gesture from PR #168.
        let header = div()
            .id(ElementId::Name(SharedString::from(format!(
                "develop-sec-row-{section:?}"
            ))))
            .flex()
            .items_center()
            .gap_2()
            .pt(px(top_padding))
            .pb(px(if expanded { 6.0 } else { bottom_padding }))
            .cursor_grab()
            .on_drag(
                DraggedDevelopSection { section },
                move |dragged: &DraggedDevelopSection, _offset, _window, cx| {
                    let width = row_bounds
                        .borrow()
                        .get(&dragged.section)
                        .map(|bounds| bounds.size.width)
                        .unwrap_or(px(360.0));
                    let title = tr(dragged.section.title());
                    cx.new(|_| DevelopSectionDragPreview { title, width })
                },
            )
            .child(
                div()
                    .size(px(24.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icons::icon(
                        icons::DRAG_HANDLE,
                        14.0,
                        if is_dragging {
                            TEXT_PRIMARY
                        } else {
                            TEXT_MUTED
                        },
                    )),
            )
            .child(if expandable {
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "develop-sec-expand-{section:?}"
                    ))))
                    .size(px(16.0))
                    .flex_shrink_0()
                    .rounded_sm()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                    .on_mouse_down(MouseButton::Left, stop_row_drag)
                    .on_click(cx.listener(move |win, _, _, cx| {
                        if !win.develop.expanded.remove(&section) {
                            win.develop.expanded.insert(section);
                        }
                        cx.notify();
                    }))
                    .child(icons::icon(
                        if expanded {
                            icons::CHEVRON_DOWN
                        } else {
                            icons::CHEVRON_RIGHT
                        },
                        10.0,
                        TEXT_SECONDARY,
                    ))
                    .into_any_element()
            } else {
                div().size(px(16.0)).flex_shrink_0().into_any_element()
            })
            // The visibility checkbox is its own control, separate from the title text.
            .when(always_visible.is_empty(), |row| {
                row.child(
                    div()
                        .id(ElementId::Name(SharedString::from(format!(
                            "develop-sec-visible-{section:?}"
                        ))))
                        .p(px(2.0))
                        .flex_shrink_0()
                        .cursor_pointer()
                        .on_mouse_down(MouseButton::Left, stop_row_drag)
                        .on_click(cx.listener(move |win, _, _, cx| {
                            win.update_develop_layout(cx, |layout| {
                                let visible = layout.is_section_visible(section);
                                layout.set_section_visible(section, !visible);
                            });
                        }))
                        .child(develop_checkbox(checkbox_state)),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .min_h(px(24.0))
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .when(!always_visible.is_empty(), |title| {
                        title.child(icons::icon(LOCK_ICON, 11.0, TEXT_MUTED))
                    })
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_xs()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(rgb(TEXT_PRIMARY))
                            .child(tr(section.title())),
                    )
                    .when_some(port_note.filter(|_| !expandable), |title, note| {
                        title.child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(10.5))
                                .text_color(rgb(TEXT_MUTED))
                                .child(note),
                        )
                    }),
            )
            .child(self.render_develop_move_button(section, -1, index > 0, cx))
            .child(self.render_develop_move_button(section, 1, index + 1 < count, cx));

        div()
            .flex()
            .flex_col()
            .opacity(if is_dragging { 0.4 } else { 1.0 })
            .child(header)
            .when(expanded, |row| {
                row.child(
                    div()
                        .pl(px(44.0))
                        .pt(px(2.0))
                        .pb(px(bottom_padding))
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .when(!always_visible.is_empty(), |list| {
                            list.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .text_size(px(11.0))
                                    .child(icons::icon(LOCK_ICON, 11.0, TEXT_MUTED))
                                    .child(
                                        div()
                                            .flex_1()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child(
                                                always_visible
                                                    .iter()
                                                    .map(|name| tr(name))
                                                    .collect::<Vec<_>>()
                                                    .join(", "),
                                            ),
                                    )
                                    .child(div().text_color(rgb(TEXT_MUTED)).child(tr!("Always shown"))),
                            )
                        })
                        .children(section.optional_sliders().iter().copied().map(|slider| {
                            let visible = layout.is_slider_visible(slider);
                            div()
                                .id(ElementId::Name(SharedString::from(format!(
                                    "develop-slider-visible-{slider:?}"
                                ))))
                                .flex()
                                .items_center()
                                .gap_2()
                                .cursor_pointer()
                                .on_click(cx.listener(move |win, _, _, cx| {
                                    win.update_develop_layout(cx, |layout| {
                                        layout.set_slider_visible(slider, !visible);
                                    });
                                }))
                                .child(develop_checkbox(if visible {
                                    CheckState::On
                                } else {
                                    CheckState::Off
                                }))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .child(tr(slider.display_name())),
                                )
                        }))
                        .when_some(port_note, |list, note| {
                            list.child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(note),
                            )
                        }),
                )
            })
            .into_any_element()
    }

    fn render_develop_masking_models_subtab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let ai_models = AiMaskModelStatus::probe();
        let (downloading_ai_models, ai_dl_status, pending_labels) = {
            let a = self.app.read(cx);
            let pending: std::collections::HashMap<AiMaskModelKind, String> = AiMaskModelKind::ALL
                .into_iter()
                .filter_map(|k| a.ai_mask_downloads.pending_label(k).map(|l| (k, l)))
                .collect();
            (
                a.is_downloading_ai_mask_models,
                a.ai_mask_model_download_status.clone(),
                pending,
            )
        };

        div()
            .p_4()
            .rounded_lg()
            .bg(rgb(BG_GROUP))
            .border_1()
            .border_color(rgb(BORDER_HAIRLINE))
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child(tr!("AI Masking Models (ONNX Runtime · SHA-256 Verified)")),
                            )
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(
                                        tr!("Optional open-license models (MIT / Apache-2.0) downloaded on demand for Develop AI masks. Runs 100% locally via ONNX Runtime."),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .when(downloading_ai_models, |row| {
                                row.child(
                                    div()
                                        .id("ai-mask-models-cancel")
                                        .px_2p5()
                                        .py(px(4.0))
                                        .rounded_sm()
                                        .bg(rgb(0x4a2026))
                                        .text_size(px(11.0))
                                        .text_color(rgb(0xfca5a5))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|win, _, _, cx| {
                                            win.app.update(cx, |a, cx| {
                                                a.cancel_ai_mask_model_download(cx);
                                            });
                                            cx.notify();
                                        }))
                                        .child(tr!("Cancel")),
                                )
                            })
                            .when(!downloading_ai_models && !ai_models.all_installed(), |row| {
                                let missing_mb = ai_models.missing_approx_mb();
                                row.child(
                                    div()
                                        .id("ai-mask-models-download-all")
                                        .px_2p5()
                                        .py(px(4.0))
                                        .rounded_sm()
                                        .bg(rgb(ACCENT_BLUE))
                                        .text_size(px(11.0))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(rgb(0xffffff))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|win, _, window, cx| {
                                            win.app.update(cx, |a, cx| {
                                                a.download_ai_mask_models(None, window, cx);
                                            });
                                            cx.notify();
                                        }))
                                        .child(tr!("Download All (~%lld MB)", missing_mb)),
                                )
                            })
                            .when(!downloading_ai_models && ai_models.any_installed(), |row| {
                                row.child(
                                    div()
                                        .id("ai-mask-models-remove-all")
                                        .px_2()
                                        .py(px(4.0))
                                        .rounded_sm()
                                        .bg(rgb(BG_CARD))
                                        .hover(|s| s.bg(rgb(0x452227)))
                                        .text_size(px(10.5))
                                        .text_color(rgb(TEXT_SECONDARY))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|win, _, _, cx| {
                                            win.app.update(cx, |a, cx| {
                                                a.remove_ai_mask_model_ui(None, cx);
                                            });
                                            cx.notify();
                                        }))
                                        .child(tr!("Remove All")),
                                )
                            }),
                    ),
            )
            .when_some(ai_dl_status, |card, msg| {
                card.child(
                    div()
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .bg(rgb(BG_INPUT))
                        .text_size(px(11.0))
                        .text_color(rgb(0x93c5fd))
                        .child(msg),
                )
            })
            .children(AI_MASK_MODEL_SPECS.iter().map(|spec| {
                let kind = spec.kind;
                let installed = ai_models.is_installed(kind);
                let pending_label = pending_labels.get(&kind).cloned();
                let id_prefix = match kind {
                    AiMaskModelKind::Subject => "aimask-subject",
                    AiMaskModelKind::Sky => "aimask-sky",
                    AiMaskModelKind::Object => "aimask-object",
                };
                div()
                    .pt_2()
                    .border_t_1()
                    .border_color(rgb(BORDER_HAIRLINE))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .flex_wrap()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child(format!(
                                                "{} — {}",
                                                tr(spec.title),
                                                spec.model_title
                                            )),
                                    )
                                    .child(
                                        div()
                                            .px_1p5()
                                            .py(px(1.0))
                                            .rounded_sm()
                                            .bg(rgb(BG_CARD))
                                            .text_size(px(9.5))
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .child(format!(
                                                "{} · ~{} MB · {}",
                                                spec.license_name,
                                                spec.approx_mb(),
                                                spec.repository
                                            )),
                                    )
                                    .child(
                                        div()
                                            .px_1p5()
                                            .py(px(1.0))
                                            .rounded_sm()
                                            .bg(if installed {
                                                rgb(0x163826)
                                            } else {
                                                rgb(0x3a2a16)
                                            })
                                            .text_size(px(10.0))
                                            .text_color(if installed {
                                                rgb(0x86efac)
                                            } else {
                                                rgb(0xfcd34d)
                                            })
                                            .child(if installed {
                                                tr!("Installed ✓")
                                            } else {
                                                tr!("Not Installed")
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(tr(spec.detail)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .when_some(pending_label.clone(), |row, label| {
                                row.child(
                                    div()
                                        .px_2()
                                        .py(px(4.0))
                                        .rounded_sm()
                                        .bg(rgb(BG_INPUT))
                                        .text_size(px(10.5))
                                        .text_color(rgb(0x93c5fd))
                                        .child(label),
                                )
                            })
                            .when(!installed && pending_label.is_none(), |row| {
                                row.child(
                                    div()
                                        .id(ElementId::Name(SharedString::from(format!(
                                            "{id_prefix}-dl"
                                        ))))
                                        .px_2p5()
                                        .py(px(4.0))
                                        .rounded_sm()
                                        .bg(if downloading_ai_models {
                                            rgb(BG_CARD)
                                        } else {
                                            rgb(ACCENT_BLUE)
                                        })
                                        .text_size(px(11.0))
                                        .text_color(rgb(0xffffff))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |win, _, window, cx| {
                                            win.app.update(cx, |a, cx| {
                                                a.download_ai_mask_models(
                                                    Some(kind),
                                                    window,
                                                    cx,
                                                );
                                            });
                                            cx.notify();
                                        }))
                                        .child(tr!("Download")),
                                )
                            })
                            .when(installed, |row| {
                                row.child(
                                    div()
                                        .id(ElementId::Name(SharedString::from(format!(
                                            "{id_prefix}-rm"
                                        ))))
                                        .px_2()
                                        .py(px(4.0))
                                        .rounded_sm()
                                        .bg(rgb(BG_CARD))
                                        .hover(|s| s.bg(rgb(0x452227)))
                                        .text_size(px(10.5))
                                        .text_color(rgb(TEXT_SECONDARY))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |win, _, _, cx| {
                                            win.app.update(cx, |a, cx| {
                                                a.remove_ai_mask_model_ui(Some(kind), cx);
                                            });
                                            cx.notify();
                                        }))
                                        .child(tr!("Remove")),
                                )
                            }),
                    )
            }))
            .child(
                div()
                    .text_size(px(10.0))
                    .text_color(rgb(TEXT_MUTED))
                    .child(tr!(
                        "Models folder: %@ · Built-in Oklab-refined fallbacks stay active automatically when optional AI mask models are not installed.",
                        models_dir().display()
                    )),
            )
    }
}

impl SettingsTab {
    const DEVELOP_MASKING_MODELS_SUBTAB_TERMS: &'static [&'static str] = &[
        "Masking Models",
        "AI Mask Models",
        "AI Mask",
        "AI Mask Engine",
        "SAM 2.1",
        "SAM 2.1 Large",
        "SAM2",
        "Segment Anything",
        "BiRefNet",
        "BiRefNet Lite",
        "SkySeg",
        "Subject & Background",
        "Sky",
        "Object Selection",
        "Download All",
        "Remove All",
        "Guided Filter",
    ];

    fn develop_sliders_subtab_terms() -> Vec<&'static str> {
        let mut terms = vec![
            "Sliders",
            "Develop Controls",
            "Develop Sliders",
            "Exposure",
            "White balance",
            "Crop",
            "Show All",
            "Reset Order",
        ];
        terms.extend(DevelopPanelSection::DEFAULT_ORDER.map(DevelopPanelSection::title));
        terms.extend(DevelopSlider::ALL.map(DevelopSlider::display_name));
        terms
    }

    pub(super) fn develop_search_terms() -> Vec<&'static str> {
        let mut terms = vec!["Develop"];
        terms.extend(Self::develop_sliders_subtab_terms());
        terms.extend_from_slice(Self::DEVELOP_MASKING_MODELS_SUBTAB_TERMS);
        terms
    }

    /// SwiftUI `recommendedDevelopSubtab`: search opens the subtab that shows the control.
    pub fn recommended_develop_subtab(query: &str) -> DevelopSettingsSubtab {
        let tokens = Self::normalized_query_tokens(query, &["develop"]);
        if tokens.is_empty() {
            return DevelopSettingsSubtab::Sliders;
        }
        let score = |terms: &[&str]| -> usize {
            tokens
                .iter()
                .filter(|tok| Self::any_term_contains(terms, tok))
                .count()
        };
        let masking_score = score(Self::DEVELOP_MASKING_MODELS_SUBTAB_TERMS);
        let sliders_score = score(&Self::develop_sliders_subtab_terms());
        if masking_score > sliders_score {
            DevelopSettingsSubtab::MaskingModels
        } else {
            DevelopSettingsSubtab::Sliders
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Section titles, slider names and AI mask model titles are shown through `tr`.
    #[test]
    fn develop_labels_are_translated() {
        let keys = DevelopPanelSection::DEFAULT_ORDER
            .map(DevelopPanelSection::title)
            .into_iter()
            .chain(DevelopSlider::ALL.map(DevelopSlider::display_name))
            .chain(DevelopPanelSection::DEFAULT_ORDER.into_iter().flat_map(|s| s.always_visible_control_names().iter().copied()))
            .chain(AI_MASK_MODEL_SPECS.iter().flat_map(|s| [s.title, s.detail]));
        let missing = super::super::untranslated_keys(keys);
        assert!(missing.is_empty(), "untranslated Develop labels:\n{}", missing.join("\n"));
    }
}
