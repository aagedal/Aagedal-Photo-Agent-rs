use super::super::*;

impl PhotoApp {
    pub(super) fn render_drawer_trash(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
                let items = self.folder_trash_items.clone();
                let total_bytes: u64 = items.iter().map(|i| i.file_size_bytes).sum();
                let size_summary = if total_bytes >= 1024 * 1024 {
                    format!("{:.1} MB", total_bytes as f64 / (1024.0 * 1024.0))
                } else {
                    format!("{} KB", total_bytes / 1024)
                };

                div()
                    .id("drawer-trash")
                    .w(px(336.0))
                    .h_full()
                    .flex_shrink_0()
                    .bg(rgb(BG_SIDEBAR))
                    .border_l_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .overflow_y_scroll()
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_2p5()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(icons::icon(icons::TRASH, 14.0, 0xf87171))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child(if crate::trash::uses_system_trash() {
                                                format!("Legacy Trash ({})", items.len())
                                            } else {
                                                format!("Folder Trash ({})", items.len())
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .id("btn-close-trash")
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.confirm_empty_trash = false;
                                        app.active_drawer = ActiveDrawer::None;
                                        cx.notify();
                                    }))
                                    .child("Close"),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .child(if crate::trash::uses_system_trash() {
                                // New deletions go to the system Trash, as in the SwiftUI app.
                                format!(
                                    "{} item(s) · {size_summary} left in .apa_trash/ by an older version. \
                                     Restore them, or empty this folder trash. New deletions go to the Trash.",
                                    items.len()
                                )
                            } else if items.is_empty() {
                                "No trashed photos in this folder's .apa_trash/ directory."
                                    .to_string()
                            } else {
                                format!(
                                    "{} item(s) · {size_summary} in .apa_trash/ (sidecars restored automatically)",
                                    items.len()
                                )
                            }),
                    )
                    .when(!items.is_empty(), |col| {
                        col.child(
                            div()
                                .flex()
                                .gap_1p5()
                                .child(
                                    div()
                                        .id("btn-trash-restore-all")
                                        .flex_1()
                                        .py_1p5()
                                        .rounded_sm()
                                        .bg(rgb(0x1f3254))
                                        .border_1()
                                        .border_color(rgb(ACCENT_BLUE))
                                        .text_xs()
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .flex()
                                        .justify_center()
                                        .cursor_pointer()
                                        .on_click(cx.listener(|app, _, window, cx| {
                                            app.restore_all_folder_trash(window, cx);
                                        }))
                                        .child("Restore All"),
                                )
                                .child(
                                    div()
                                        .id("btn-trash-empty")
                                        .flex_1()
                                        .py_1p5()
                                        .rounded_sm()
                                        .bg(if self.confirm_empty_trash {
                                            rgb(0x991b1b)
                                        } else {
                                            rgb(0x3f1d24)
                                        })
                                        .border_1()
                                        .border_color(rgb(0xe5484d))
                                        .text_xs()
                                        .font_weight(if self.confirm_empty_trash {
                                            gpui::FontWeight::SEMIBOLD
                                        } else {
                                            gpui::FontWeight::NORMAL
                                        })
                                        .text_color(rgb(0xfecaca))
                                        .flex()
                                        .justify_center()
                                        .cursor_pointer()
                                        .on_click(cx.listener(|app, _, _, cx| {
                                            if app.confirm_empty_trash {
                                                app.empty_current_folder_trash(cx);
                                            } else {
                                                app.confirm_empty_trash = true;
                                                cx.notify();
                                            }
                                        }))
                                        .child(if self.confirm_empty_trash {
                                            "Click Again to Delete All"
                                        } else {
                                            "Empty Trash"
                                        }),
                                ),
                        )
                    })
                    .children(items.into_iter().enumerate().map(|(i, item)| {
                        let sz = if item.file_size_bytes >= 1024 * 1024 {
                            format!("{:.1} MB", item.file_size_bytes as f64 / (1024.0 * 1024.0))
                        } else {
                            format!("{} KB", item.file_size_bytes / 1024)
                        };
                        let sc_badge = if item.sidecars.is_empty() {
                            String::new()
                        } else {
                            format!(" · +{} sidecar", item.sidecars.len())
                        };
                        div()
                            .p_2()
                            .rounded_sm()
                            .bg(rgb(BG_SURFACE))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .overflow_hidden()
                                    .flex()
                                    .flex_col()
                                    .gap(px(1.0))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .child(item.original_name),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(format!("{sz}{sc_badge}")),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "trash-res-{i}"
                                            ))))
                                            .px_2()
                                            .py(px(2.0))
                                            .rounded_sm()
                                            .bg(rgb(BG_CARD))
                                            .border_1()
                                            .border_color(rgb(BORDER_SUBTLE))
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .text_xs()
                                            .text_color(rgb(0x93c5fd))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |app, _, window, cx| {
                                                app.restore_folder_trash_item(i, window, cx);
                                            }))
                                            .child("Restore"),
                                    )
                                    .child(
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "trash-del-{i}"
                                            ))))
                                            .px_1p5()
                                            .py(px(2.0))
                                            .rounded_sm()
                                            .bg(rgb(BG_CARD))
                                            .border_1()
                                            .border_color(rgb(BORDER_SUBTLE))
                                            .hover(|s| s.bg(rgb(0x4c1d24)))
                                            .text_xs()
                                            .text_color(rgb(0xfca5a5))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                app.delete_folder_trash_item(i, cx);
                                            }))
                                            .child("×"),
                                    ),
                            )
                    }))
                    .into_any_element()
    }
}
