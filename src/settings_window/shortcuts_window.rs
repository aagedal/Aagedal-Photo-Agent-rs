//! The Keyboard Shortcuts window, after SwiftUI's `Window("Keyboard Shortcuts")` hosting
//! `KeyboardShortcutEditorView` (⌥⌘K, 1060 × 840): the shortcut editor in its own window rather
//! than a Settings section. It is a `SettingsWindow` showing only the editor, so the editor's
//! presets, `.apkeys` import and export, conflict prompts and key recording behave exactly as
//! they do in Settings. Settings keeps a pointer to it.

use super::*;

impl SettingsWindow {
    /// Shows only the shortcut editor (the Keyboard Shortcuts window).
    pub fn as_shortcuts_window(mut self) -> Self {
        self.standalone_shortcuts = true;
        self.active_tab = SettingsTab::Shortcuts;
        self
    }

    pub(super) fn render_shortcuts_window(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(target_os = "macos")]
        let top_inset = 36.0_f32;
        #[cfg(not(target_os = "macos"))]
        let top_inset = 14.0_f32;
        let start_drag = |ev: &MouseDownEvent, window: &mut Window, _: &mut App| {
            if ev.click_count >= 2 {
                window.titlebar_double_click();
            } else {
                window.start_window_move();
            }
        };

        div()
            .id("keyboard-shortcuts-window-root")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(rgb(BG_WINDOW))
            .text_color(rgb(TEXT_PRIMARY))
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_key_down(cx.listener(Self::handle_key_down))
            .child(
                div()
                    .h(px(top_inset + 22.0))
                    .w_full()
                    .flex_shrink_0()
                    .pl(px(if cfg!(target_os = "macos") { 84.0 } else { 24.0 }))
                    .pr_6()
                    .pt(px(if cfg!(target_os = "macos") { 6.0 } else { 0.0 }))
                    .border_b_1()
                    .border_color(rgb(BORDER_HAIRLINE))
                    .bg(rgb(0x1b1b1f))
                    .flex()
                    .items_center()
                    .window_control_area(WindowControlArea::Drag)
                    .on_mouse_down(MouseButton::Left, start_drag)
                    .child(
                        div()
                            .text_sm()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(tr!("Keyboard Shortcuts")),
                    ),
            )
            .when_some(self.banner_message.clone(), |col, (ok, msg)| {
                col.child(
                    div()
                        .mx_6()
                        .mt_3()
                        .px_3()
                        .py_1p5()
                        .rounded_md()
                        .bg(if ok { rgb(0x183024) } else { rgb(0x3a1c22) })
                        .border_1()
                        .border_color(if ok { rgb(ACCENT_GREEN) } else { rgb(ACCENT_RED) })
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .text_color(if ok { rgb(0x86efac) } else { rgb(0xfca5a5) })
                                .child(msg),
                        )
                        .child(
                            div()
                                .id("btn-dismiss-kb-banner")
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
                                .cursor_pointer()
                                .on_click(cx.listener(|win, _, _, cx| {
                                    win.banner_message = None;
                                    cx.notify();
                                }))
                                .child("✕"),
                        ),
                )
            })
            .child(
                div()
                    .id("keyboard-shortcuts-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_6()
                    .py_5()
                    .child(self.render_shortcuts_tab(cx)),
            )
    }

    /// Settings › Shortcuts: where the editor went.
    pub(super) fn render_shortcuts_pointer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let chord = if cfg!(target_os = "macos") { "⌥⌘K" } else { "Ctrl+Alt+K" };
        div()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .rounded_md()
            .bg(rgb(BG_CARD))
            .border_1()
            .border_color(rgb(BORDER_HAIRLINE))
            .child(div().text_sm().font_weight(gpui::FontWeight::SEMIBOLD).child(tr!("Keyboard Shortcuts")))
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(tr!(
                        "Shortcut presets, import and export, and every command’s keys are edited in the Keyboard Shortcuts window (%@).",
                        chord
                    )),
            )
            .child(
                div()
                    .id("btn-open-keyboard-shortcuts")
                    .self_start()
                    .px_3()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(ACCENT_BLUE))
                    .text_xs()
                    .text_color(rgb(0xffffff))
                    .cursor_pointer()
                    .on_click(cx.listener(|win, _, _, cx| {
                        win.app.update(cx, |app, cx| app.open_keyboard_shortcuts_window(cx));
                    }))
                    .child(tr!("Open Keyboard Shortcuts…")),
            )
    }
}
