use super::super::*;

impl PhotoApp {
    pub(super) fn render_drawer_variables(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
                div()
                    .id("drawer-vars")
                    .w(px(340.0))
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
                                    .child("Metadata Variables { }"),
                            )
                            .child(
                                div()
                                    .id("btn-close-drawer")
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
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .child(format!(
                                "Target: {}. Supports {{var|fallback}} syntax & inline '{{' autocomplete while typing.",
                                self.variable_target_field.display_label()
                            )),
                    )
                    // Custom user variables
                    .child(
                        div()
                            .mt_1()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_SECONDARY))
                            .child("Custom Variables"),
                    )
                    .children(self.custom_vars.iter().map(|(k, v)| {
                        let token = format!("{{{k}}}");
                        let token_ins = token.clone();
                        let key_rm = k.clone();
                        div()
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .bg(rgb(BG_CARD))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .id(ElementId::Name(SharedString::from(format!("cvar-{k}"))))
                                    .flex_1()
                                    .text_xs()
                                    .cursor_pointer()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        app.insert_variable_token(&token_ins, cx);
                                    }))
                                    .child(format!("{token}  =  {v}")),
                            )
                            .child(
                                div()
                                    .id(ElementId::Name(SharedString::from(format!("cvar-rm-{k}"))))
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .hover(|s| s.text_color(rgb(0xe5484d)))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        app.custom_vars.remove(&key_rm);
                                        save_custom_variables(&app.custom_vars);
                                        cx.notify();
                                    }))
                                    .child("×"),
                            )
                    }))
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .child(div().w(px(108.0)).child(self.render_text_box(
                                InputFieldId::NewVarKey,
                                &self.new_var_key,
                                "key (e.g. event)",
                                false,
                                cx,
                            )))
                            .child(div().flex_1().child(self.render_text_box(
                                InputFieldId::NewVarValue,
                                &self.new_var_value,
                                "value (Enter to add)",
                                false,
                                cx,
                            ))),
                    )
                    // Built-in variables catalog with LIVE resolved preview for primary photo
                    .child(
                        div()
                            .mt_2()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_SECONDARY))
                            .child("Built-in Variables (Live Preview)"),
                    )
                    .children(VARIABLE_CATALOG.iter().enumerate().map(|(i, doc)| {
                        let tok = doc.token;
                        let live_val = self.resolve_preview_for_primary(tok);
                        let preview_str = if !live_val.is_empty() && live_val != tok {
                            format!("{} → {}", doc.label, live_val)
                        } else {
                            format!("{} — e.g. {}", doc.label, doc.example)
                        };
                        div()
                            .id(ElementId::Name(SharedString::from(format!("bvar-{i}"))))
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .bg(rgb(BG_CARD))
                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                            .cursor_pointer()
                            .flex()
                            .flex_col()
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.insert_variable_token(tok, cx);
                            }))
                            .child(
                                div()
                                    .flex()
                                    .justify_between()
                                    .text_xs()
                                    .child(div().text_color(rgb(0x93c5fd)).child(doc.token))
                                    .child(div().text_color(rgb(TEXT_MUTED)).child(doc.category)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(preview_str),
                            )
                    }))
                    .into_any_element()
    }
}
