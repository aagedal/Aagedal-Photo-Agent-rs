//! What's New, as SwiftUI shows it: a sheet over the main window at the first launch after an
//! upgrade, and the "What's New" window (560×600) from the Help menu. Both show SwiftUI's
//! `WhatsNewContent` with Feature Guide, Known Limitations and Continue.

use super::*;
use crate::l10n::tr;
use crate::whats_new;
use gpui::{App, Div, FocusHandle, Focusable, KeyDownEvent, Render, WindowHandle};

/// The release notes body, shared by the sheet and the window.
fn whats_new_content() -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(18.0))
        .child(
            div()
                .text_xl()
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(rgb(TEXT_PRIMARY))
                .child(tr(whats_new::TITLE)),
        )
        .child(div().flex().flex_col().gap(px(14.0)).children(whats_new::ITEMS.iter().map(|(title, detail)| {
            div()
                .flex()
                .items_start()
                .gap(px(12.0))
                .child(div().w(px(30.0)).pt(px(2.0)).flex().justify_center().child(icons::icon(
                    icons::EDIT_SPARK,
                    18.0,
                    ACCENT_BLUE,
                )))
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(TEXT_PRIMARY))
                                .child(tr(title)),
                        )
                        .child(div().text_sm().text_color(rgb(TEXT_SECONDARY)).child(tr(detail))),
                )
        })))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .text_sm()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(TEXT_PRIMARY))
                        .child(tr!("Changes from 2.x")),
                )
                .children(whats_new::CHANGES.iter().map(|change| {
                    div()
                        .flex()
                        .items_start()
                        .gap(px(8.0))
                        .child(div().text_color(rgb(TEXT_MUTED)).child("→"))
                        .child(div().flex_1().text_sm().text_color(rgb(TEXT_SECONDARY)).child(tr(change)))
                })),
        )
}

fn footer_button(id: &'static str, label: &'static str, primary: bool) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .px_3()
        .py(px(4.0))
        .rounded_md()
        .text_sm()
        .cursor_pointer()
        .bg(if primary { rgb(ACCENT_BLUE) } else { rgb(0x34343c) })
        .text_color(rgb(0xffffff))
        .hover(|s| s.opacity(0.9))
        .child(label)
}

/// The scrolling content plus SwiftUI's footer; `on_continue` closes whatever hosts it.
fn whats_new_panel(on_continue: impl Fn(&mut Window, &mut App) + 'static) -> Div {
    div()
        .size_full()
        .flex()
        .flex_col()
        .bg(rgb(BG_SURFACE))
        .child(
            div()
                .id("whats-new-scroll")
                .flex_1()
                .overflow_y_scroll()
                .p(px(24.0))
                .child(whats_new_content()),
        )
        .child(div().h(px(1.0)).bg(rgb(0x2d2d33)))
        .child(
            div()
                .p(px(16.0))
                .flex()
                .items_center()
                .gap_2()
                .child(
                    footer_button("whats-new-feature-guide", tr!("Feature Guide"), false)
                        .on_click(|_, _, cx| cx.open_url(whats_new::FEATURE_GUIDE_URL)),
                )
                .child(
                    footer_button("whats-new-limitations", tr!("Known Limitations"), false)
                        .on_click(|_, _, cx| cx.open_url(whats_new::LIMITATIONS_URL)),
                )
                .child(div().flex_1())
                .child(footer_button("whats-new-continue", tr!("Continue"), true).on_click(move |_, window, cx| on_continue(window, cx))),
        )
}

impl PhotoApp {
    /// At launch (before folder history is written): SwiftUI's upgrade check.
    pub(crate) fn decide_whats_new_at_launch(&mut self) {
        if whats_new::decide_at_launch(crate::swift_defaults::shared()) {
            self.show_whats_new_modal = true;
            whats_new::mark_seen(crate::swift_defaults::shared());
        }
    }

    pub(crate) fn dismiss_whats_new_sheet(&mut self, cx: &mut Context<Self>) {
        self.show_whats_new_modal = false;
        self.whats_new_seen_version = env!("CARGO_PKG_VERSION").to_string();
        self.save_workspace_settings();
        cx.notify();
    }

    /// The launch sheet (SwiftUI shows `WhatsNewView` as a sheet on the first window).
    pub(super) fn render_whats_new_sheet(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if !self.show_whats_new_modal {
            return None;
        }
        let entity = cx.entity();
        Some(
            div()
                .id("whats-new-backdrop")
                .absolute()
                .inset_0()
                .bg(rgba(0x000000b8))
                .flex()
                .items_center()
                .justify_center()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .id("whats-new-card")
                        .w(px(560.0))
                        .h(px(600.0))
                        .rounded_lg()
                        .overflow_hidden()
                        .border_1()
                        .border_color(rgb(0x3a3a44))
                        .shadow_lg()
                        .child(whats_new_panel(move |_, cx| {
                            entity.update(cx, |app, cx| app.dismiss_whats_new_sheet(cx));
                        })),
                ),
        )
    }
}

/// The Help menu's "What's New" window.
pub(crate) struct WhatsNewWindow {
    focus: FocusHandle,
}

impl Focusable for WhatsNewWindow {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for WhatsNewWindow {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("whats-new-window")
            .track_focus(&self.focus)
            .size_full()
            .pt(px(28.0))
            .bg(rgb(BG_SURFACE))
            .text_color(rgb(TEXT_PRIMARY))
            // Return (SwiftUI's default action) and Esc continue.
            .on_key_down(|ev: &KeyDownEvent, window, _| {
                if matches!(ev.keystroke.key.as_str(), "enter" | "escape") {
                    window.remove_window();
                }
            })
            .child(whats_new_panel(|window, _| window.remove_window()))
    }
}

/// Opens (or brings forward) the What's New window.
pub(crate) fn open_whats_new_window(cx: &mut App) {
    for handle in cx.windows() {
        if let Some(existing) = handle.downcast::<WhatsNewWindow>()
            && existing.update(cx, |_, window, _| window.activate_window()).is_ok()
        {
            return;
        }
    }
    let bounds = Bounds::centered(None, size(px(560.0), px(600.0)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(tr!("What's New").into()),
            appears_transparent: true,
            traffic_light_position: Some(point(px(14.0), px(14.0))),
        }),
        ..Default::default()
    };
    let opened = cx.open_window(options, |window, cx| {
        window.set_window_title(tr!("What's New"));
        cx.new(|cx| {
            let focus = cx.focus_handle();
            focus.focus(window, cx);
            WhatsNewWindow { focus }
        })
    });
    cx.spawn(async move |_| {
        let result: anyhow::Result<WindowHandle<WhatsNewWindow>> = opened.await;
        if let Err(e) = result {
            eprintln!("[whats-new] could not open the window: {e:#}");
        }
    })
    .detach();
}
