//! The face groups' sort menu and sharpness filter in the main window toolbar while face
//! management is open (SwiftUI `FaceGroupSortMenu` and `FaceSharpnessToolbarControl`,
//! Views/Faces/FaceManagementToolbarControls.swift, PR #189), so the expanded view's own
//! toolbar row stays uncrowded.

use super::face_workspace::{FaceMenu, FaceMenuAction, FaceMenuEntry};
use super::*;
use crate::face_grid::GroupSortMode;
use gpui::AnyElement;

// The top bar's pill colours (`render_top_bar`).
const TB_PILL_BG: u32 = 0x2b2b30;
const TB_PILL_HOVER: u32 = 0x36363c;
const TB_PILL_BORDER: u32 = 0x3d3d45;

impl PhotoApp {
    /// Sharpness slider with its value ("Off" at 0); hides too-blurry faces from the groups
    /// without rescanning.
    pub(super) fn render_face_sharpness_toolbar_control(&self, cx: &mut Context<Self>) -> AnyElement {
        let q = self.face_min_quality;
        let value = if q <= 0.0 { tr!("Off").to_string() } else { format!("{q:.2}") };
        div()
            .id("tb-face-sharpness")
            .h(px(32.0))
            .px(px(10.0))
            .rounded_full()
            .bg(rgb(TB_PILL_BG))
            .border_1()
            .border_color(rgb(TB_PILL_BORDER))
            .flex()
            .items_center()
            .gap(px(6.0))
            .flex_shrink_0()
            .tooltip(make_tooltip(tr!("Sharpness filter: hide blurry faces from the groups without rescanning")))
            .child(div().text_size(px(12.0)).text_color(rgb(TEXT_SECONDARY)).child("◐"))
            .child(self.render_sharpness_slider(cx))
            .child(
                div()
                    .w(px(30.0))
                    .text_size(px(11.0))
                    .font_family("Menlo")
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(value),
            )
            .into_any_element()
    }

    /// "Sort Groups" menu: Insertion Order / Largest First.
    pub(super) fn render_face_group_sort_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("tb-face-sort")
            .h(px(32.0))
            .px(px(10.0))
            .rounded_full()
            .bg(rgb(TB_PILL_BG))
            .border_1()
            .border_color(rgb(TB_PILL_BORDER))
            .flex()
            .items_center()
            .gap(px(5.0))
            .flex_shrink_0()
            .cursor_pointer()
            .hover(|s| s.bg(rgb(TB_PILL_HOVER)))
            .tooltip(make_tooltip(&tr!("Sort groups (%@)", self.face_ws.sort_mode.label())))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|app, e: &MouseDownEvent, _, cx| {
                    let mode = app.face_ws.sort_mode;
                    app.face_ws.menu = Some(FaceMenu {
                        position: e.position,
                        entries: GroupSortMode::ALL
                            .iter()
                            .map(|m| FaceMenuEntry::item(m.label(), FaceMenuAction::Sort(*m)).checked(*m == mode))
                            .collect(),
                    });
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .child(div().text_size(px(12.0)).text_color(rgb(TEXT_PRIMARY)).child("↑↓"))
            .child(div().text_size(px(11.0)).text_color(rgb(TEXT_PRIMARY)).child(tr!("Sort Groups")))
            .into_any_element()
    }
}
