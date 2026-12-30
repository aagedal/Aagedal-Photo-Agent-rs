//! Subtle, temporary caret-anchored hint shown when the user types `@` or `#` in Headline,
//! Description or Extended Description while no matching list source exists (PR #169). Typing is never
//! blocked: the hint only reacts to Esc (early dismiss) and auto-dismisses after 5 seconds,
//! pausing while hovered.

use super::*;
use std::time::Duration;

/// Auto-dismiss delay after the hint first appears for an anchor.
const HINT_AUTO_DISMISS_DELAY: Duration = Duration::from_secs(5);
/// Dismiss delay after the pointer leaves the hovered hint.
const HINT_HOVER_EXIT_DISMISS_DELAY: Duration = Duration::from_millis(1500);

/// The `(field, trigger byte, trigger kind)` anchor a hint (or its dismissal) belongs to.
pub(crate) type InlineMentionHintAnchor = (InputFieldId, usize, InlineMentionTriggerKind);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct InlineMentionHintState {
    pub(crate) field_id: InputFieldId,
    pub(crate) start_byte: usize,
    pub(crate) trigger: InlineMentionTriggerKind,
    pub(crate) missing: InlineMentionMissingListKind,
    pub(crate) hovered: bool,
}

impl InlineMentionHintState {
    fn anchor(&self) -> InlineMentionHintAnchor {
        (self.field_id, self.start_byte, self.trigger)
    }
}

impl PhotoApp {
    /// Re-evaluate the missing-list hint after an edit or caret move in a mention field.
    /// Keeps the running timer while the caret stays on the same `@` / `#` anchor.
    pub(super) fn sync_inline_mention_hint(&mut self, cx: &mut Context<Self>) {
        let Some((field_id, query, result)) = self.inline_mention_lookup_state() else {
            self.inline_mention_hint_dismissed = None;
            self.clear_inline_mention_hint();
            return;
        };
        let anchor = (field_id, query.start_byte, query.kind);
        if self.inline_mention_hint_dismissed == Some(anchor) {
            self.clear_inline_mention_hint();
            return;
        }
        self.inline_mention_hint_dismissed = None;

        match result {
            InlineMentionLookupResult::MissingList(missing) => {
                if self
                    .inline_mention_hint
                    .is_some_and(|h| h.anchor() == anchor && h.missing == missing)
                {
                    return;
                }
                self.inline_mention_hint = Some(InlineMentionHintState {
                    field_id,
                    start_byte: query.start_byte,
                    trigger: query.kind,
                    missing,
                    hovered: false,
                });
                self.schedule_inline_mention_hint_dismiss(HINT_AUTO_DISMISS_DELAY, cx);
                cx.notify();
            }
            InlineMentionLookupResult::Matches(_) | InlineMentionLookupResult::NoMatches => {
                self.clear_inline_mention_hint();
            }
        }
    }

    /// The hint to render: only while the caret is still on the hint's `@` / `#` anchor.
    pub(super) fn visible_inline_mention_hint(&self) -> Option<InlineMentionHintState> {
        let hint = self.inline_mention_hint?;
        let (field_id, query) = self.active_inline_mention_query_for_input()?;
        (hint.field_id == field_id
            && hint.start_byte == query.start_byte
            && hint.trigger == query.kind)
            .then_some(hint)
    }

    /// Esc while the hint is visible dismisses it early (without unfocusing the field).
    /// Returns `true` when the key was consumed.
    pub(super) fn dismiss_visible_inline_mention_hint(
        &mut self,
        field_id: InputFieldId,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(hint) = self.visible_inline_mention_hint() else {
            return false;
        };
        if hint.field_id != field_id {
            return false;
        }
        self.inline_mention_hint_dismissed = Some(hint.anchor());
        self.clear_inline_mention_hint();
        cx.notify();
        true
    }

    fn clear_inline_mention_hint(&mut self) {
        if self.inline_mention_hint.take().is_some() {
            // Invalidate any pending auto-dismiss timer.
            self.inline_mention_hint_generation =
                self.inline_mention_hint_generation.wrapping_add(1);
        }
    }

    fn schedule_inline_mention_hint_dismiss(&mut self, delay: Duration, cx: &mut Context<Self>) {
        self.inline_mention_hint_generation = self.inline_mention_hint_generation.wrapping_add(1);
        let generation = self.inline_mention_hint_generation;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |app, cx| {
                if app.inline_mention_hint_generation != generation {
                    return;
                }
                let Some(hint) = app.inline_mention_hint else {
                    return;
                };
                if hint.hovered {
                    return;
                }
                // Only remember the dismissal while the caret is still on the hint's anchor;
                // after a focus change the stale hint simply goes away.
                if app.visible_inline_mention_hint().is_some() {
                    app.inline_mention_hint_dismissed = Some(hint.anchor());
                }
                app.clear_inline_mention_hint();
                cx.notify();
            });
        })
        .detach();
    }

    /// Pauses auto-dismiss while hovered; leaving the hint schedules a short dismiss.
    fn set_inline_mention_hint_hovered(&mut self, hovered: bool, cx: &mut Context<Self>) {
        let Some(hint) = self.inline_mention_hint.as_mut() else {
            return;
        };
        if hint.hovered == hovered {
            return;
        }
        hint.hovered = hovered;
        if hovered {
            self.inline_mention_hint_generation =
                self.inline_mention_hint_generation.wrapping_add(1);
        } else {
            self.schedule_inline_mention_hint_dismiss(HINT_HOVER_EXIT_DISMISS_DELAY, cx);
        }
        cx.notify();
    }

    /// Opens the Settings pane that owns the missing list (Person Names, Keywords, or the
    /// Approved Keywords subtab when strict mode is on).
    pub(super) fn open_settings_for_missing_mention_list(
        &mut self,
        missing: InlineMentionMissingListKind,
        cx: &mut Context<Self>,
    ) {
        self.inline_mention_hint_dismissed = None;
        self.clear_inline_mention_hint();
        match missing {
            InlineMentionMissingListKind::PersonNames => {
                self.request_structured_list(
                    StructuredListKind::PersonNames,
                    StructuredListRequestKind::Show,
                    cx,
                );
            }
            InlineMentionMissingListKind::Keywords => {
                self.open_settings_keywords_subtab(KeywordsSettingsSubtab::Structured, cx);
            }
            InlineMentionMissingListKind::ApprovedKeywords => {
                self.open_settings_keywords_subtab(KeywordsSettingsSubtab::Approved, cx);
            }
        }
        cx.notify();
    }

    /// Open (or focus) Settings on a specific Keywords subtab.
    pub(crate) fn open_settings_keywords_subtab(
        &mut self,
        subtab: KeywordsSettingsSubtab,
        cx: &mut Context<Self>,
    ) {
        if let Some(handle) = self.settings_window {
            let ok = handle
                .update(cx, |win_view, window, cx| {
                    win_view.select_keywords_subtab(subtab, cx);
                    window.activate_window();
                })
                .is_ok();
            if ok {
                return;
            }
            self.settings_window = None;
        }
        // Applied once the newly opened window registers its handle.
        self.pending_settings_keywords_subtab = Some(subtab);
        self.open_settings_window(SettingsTab::Keywords, cx);
    }

    /// Caret-anchored missing-list hint rendered beneath Headline, Description or Extended
    /// Description.
    pub(super) fn render_inline_mention_missing_list_hint(
        &self,
        hint: InlineMentionHintState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let missing = hint.missing;
        let icon_data = match missing {
            InlineMentionMissingListKind::PersonNames => icons::TEAM_USERS,
            InlineMentionMissingListKind::Keywords
            | InlineMentionMissingListKind::ApprovedKeywords => icons::TAG_LIST,
        };
        div()
            .id(ElementId::Name(SharedString::from(format!(
                "inline-mention-missing-list-hint-{:?}",
                hint.field_id
            ))))
            .mt(px(2.0))
            .max_w(px(268.0))
            .px(px(10.0))
            .py(px(8.0))
            .rounded_md()
            .bg(rgb(0x161922))
            .border_1()
            .border_color(rgb(0x2d3446))
            .flex()
            .items_start()
            .gap(px(8.0))
            .on_hover(cx.listener(|app, hovered: &bool, _, cx| {
                app.set_inline_mention_hint_hovered(*hovered, cx);
            }))
            .child(
                div()
                    .pt(px(1.0))
                    .flex_shrink_0()
                    .child(icons::icon(icon_data, 12.0, TEXT_MUTED)),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(rgb(TEXT_PRIMARY))
                            .child(missing.title()),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(rgb(TEXT_MUTED))
                            .child(missing.message()),
                    )
                    .child(
                        div()
                            .id(ElementId::Name(SharedString::from(format!(
                                "inline-mention-missing-list-open-settings-{:?}",
                                hint.field_id
                            ))))
                            .pt(px(2.0))
                            .text_size(px(10.5))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(rgb(0x60a5fa))
                            .cursor_pointer()
                            .hover(|s| s.text_color(rgb(0x93c5fd)))
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.open_settings_for_missing_mention_list(missing, cx);
                            }))
                            .child(missing.settings_link_title()),
                    ),
            )
    }
}
