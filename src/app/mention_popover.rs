//! The inline `@person` / `#keyword` suggestion list under Headline, Description and Extended
//! Description, laid out like SwiftUI's `InlineMentionPopoverView` (3d72cbcf): slot badge
//! capsule or kind icon, value (macro rows wrap to two lines), title capsule, source label,
//! tree path, and a footer naming what each key does for the highlighted row.

use super::*;

/// Accent used for the highlighted row, badge and title capsules.
const MENTION_ACCENT: u32 = 0x3b82f6;

#[cfg(target_os = "macos")]
pub(super) const MONOSPACED_FONT: &str = "Menlo";
#[cfg(not(target_os = "macos"))]
pub(super) const MONOSPACED_FONT: &str = "DejaVu Sans Mono";

const ICON_PERSON_FILL: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="#ffffff"><circle cx="12" cy="7.5" r="4.2"/><path d="M4 20.5c.6-4.4 3.8-7 8-7s7.4 2.6 8 7z"/></svg>"##;
const ICON_NUMBER: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2" stroke-linecap="round"><line x1="9.5" y1="4" x2="7.5" y2="20"/><line x1="16.5" y1="4" x2="14.5" y2="20"/><line x1="4.5" y1="9" x2="20" y2="9"/><line x1="4" y1="15" x2="19.5" y2="15"/></svg>"##;

/// The footer for the highlighted row (`InlineMentionPopoverView.footerHint`).
pub(super) fn inline_mention_footer_hint(
    kind: InlineMentionTriggerKind,
    highlighted: Option<&InlineMentionMatch>,
) -> &'static str {
    match kind {
        InlineMentionTriggerKind::Person => match highlighted {
            Some(m) if m.is_macro() => tr!("Space text · ↵ text+tag all · → keep @"),
            Some(m) if m.title.is_some() => tr!("Space name · ↵ title+tag · ⇥ title · → keep @"),
            _ => tr!("Space name · ↵ name+tag · → keep @"),
        },
        InlineMentionTriggerKind::Keyword => tr!("Space text · ↵ text+tag · → keep #"),
    }
}

impl PhotoApp {
    pub(super) fn render_inline_mention_popover(
        &self,
        field_id: InputFieldId,
        query: InlineMentionQuery,
        matches: Vec<InlineMentionMatch>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let selected_idx = self
            .inline_mention_cursor
            .min(matches.len().saturating_sub(1));
        let footer_hint = inline_mention_footer_hint(query.kind, matches.get(selected_idx));
        let accent_14 = rgba((MENTION_ACCENT << 8) | 0x24);
        let accent_12 = rgba((MENTION_ACCENT << 8) | 0x1f);
        let accent_18 = rgba((MENTION_ACCENT << 8) | 0x2e);
        let secondary_14 = rgba(0x9ca3af24);

        div()
            .mt(px(2.0))
            .w_full()
            .max_w(px(330.0))
            .rounded_md()
            .bg(rgb(0x161922))
            .border_1()
            .border_color(rgb(0x2b3245))
            .flex()
            .flex_col()
            .child(
                div()
                    .p(px(4.0))
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .children(matches.into_iter().enumerate().map(|(i, m)| {
                        let is_sel = i == selected_idx;
                        let q_click = query.clone();
                        let m_click = m.clone();
                        let lead_color = if is_sel { MENTION_ACCENT } else { TEXT_MUTED };
                        let lead = match m.slot_badge.clone().filter(|b| !b.is_empty()) {
                            Some(badge) => div()
                                .flex_shrink_0()
                                .px(px(4.0))
                                .py(px(1.0))
                                .rounded(px(3.0))
                                .bg(if is_sel { accent_14 } else { secondary_14 })
                                .font_family(MONOSPACED_FONT)
                                .text_size(px(10.0))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(lead_color))
                                .whitespace_nowrap()
                                .child(badge)
                                .into_any_element(),
                            None => div()
                                .flex_shrink_0()
                                .w(px(12.0))
                                .flex()
                                .justify_center()
                                .child(icons::icon(
                                    if m.kind == InlineMentionTriggerKind::Person {
                                        ICON_PERSON_FILL
                                    } else {
                                        ICON_NUMBER
                                    },
                                    10.0,
                                    lead_color,
                                ))
                                .into_any_element(),
                        };
                        let value = div()
                            .min_w_0()
                            .text_size(px(12.0))
                            .text_color(rgb(TEXT_PRIMARY))
                            .child(m.canonical_value.clone());
                        // Macro rows (`@lr`, `@all`) may wrap to two lines.
                        let value = if m.is_macro() {
                            value.line_clamp(2)
                        } else {
                            value.overflow_hidden().whitespace_nowrap().text_ellipsis()
                        };
                        div()
                            .id(ElementId::Name(SharedString::from(format!(
                                "inline-mention-{field_id:?}-{i}"
                            ))))
                            .px(px(6.0))
                            .py(px(4.0))
                            .rounded(px(4.0))
                            .when(is_sel, |d| d.bg(accent_18))
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .cursor_pointer()
                            .on_hover(cx.listener(move |app, hovered: &bool, _, cx| {
                                if *hovered && app.inline_mention_cursor != i {
                                    app.inline_mention_cursor = i;
                                    cx.notify();
                                }
                            }))
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.apply_inline_mention(
                                    field_id,
                                    &q_click,
                                    &m_click,
                                    InlineMentionConfirmAction::Enter,
                                    cx,
                                );
                            }))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(lead)
                                    .child(value)
                                    .when_some(m.title.clone().filter(|t| !t.is_empty()), |r, t| {
                                        r.child(
                                            div()
                                                .flex_shrink_0()
                                                .px(px(5.0))
                                                .py(px(1.0))
                                                .rounded_full()
                                                .bg(accent_12)
                                                .text_size(px(10.0))
                                                .text_color(rgb(MENTION_ACCENT))
                                                .whitespace_nowrap()
                                                .child(t),
                                        )
                                    })
                                    .child(div().flex_1().min_w(px(4.0)))
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_size(px(10.0))
                                            .text_color(rgb(0x6b7280))
                                            .whitespace_nowrap()
                                            .child(crate::l10n::tr(&m.source_label).to_string()),
                                    ),
                            )
                            .when_some(
                                m.context_path.clone().filter(|p| !p.is_empty()),
                                |c, path| {
                                    c.child(
                                        div()
                                            .pl(px(18.0))
                                            .text_size(px(10.0))
                                            .text_color(rgb(TEXT_MUTED))
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_ellipsis()
                                            .child(path),
                                    )
                                },
                            )
                    })),
            )
            .child(
                div()
                    .px(px(8.0))
                    .py(px(5.0))
                    .border_t_1()
                    .border_color(rgb(0x272d3d))
                    .text_size(px(10.0))
                    .text_color(rgb(TEXT_MUTED))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(footer_hint),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matched(title: Option<&str>, names: Option<Vec<String>>) -> InlineMentionMatch {
        InlineMentionMatch {
            id: "person:x".into(),
            kind: InlineMentionTriggerKind::Person,
            canonical_value: "Kari".into(),
            title: title.map(str::to_string),
            context_path: None,
            expansion_values: None,
            related_keywords: Vec::new(),
            category_keywords: Vec::new(),
            slot_badge: None,
            shortcut_codes: Vec::new(),
            metadata_person_names: names,
            source_label: "In photo".into(),
            matched_by_title: false,
            matched_by_code: false,
        }
    }

    #[test]
    fn footer_names_the_keys_for_the_highlighted_row() {
        let person = InlineMentionTriggerKind::Person;
        assert_eq!(
            inline_mention_footer_hint(person, Some(&matched(None, Some(vec!["Kari".into()])))),
            "Space text · ↵ text+tag all · → keep @"
        );
        assert_eq!(
            inline_mention_footer_hint(person, Some(&matched(Some("ordfører"), None))),
            "Space name · ↵ title+tag · ⇥ title · → keep @"
        );
        assert_eq!(
            inline_mention_footer_hint(person, Some(&matched(None, None))),
            "Space name · ↵ name+tag · → keep @"
        );
        assert_eq!(
            inline_mention_footer_hint(InlineMentionTriggerKind::Keyword, None),
            "Space text · ↵ text+tag · → keep #"
        );
    }
}
