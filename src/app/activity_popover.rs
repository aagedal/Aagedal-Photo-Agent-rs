//! The Activity popover (SwiftUI `ActivityHistoryButton` + `ActivityHistoryView`): the sidebar
//! footer's Activity button opens a popover above it instead of an inline panel. It shows:
//!
//! - the running background tasks and this session's log (the old inline panel);
//! - SwiftUI's recent imported folders;
//! - SwiftUI's persisted history (imports, uploads, face scans, transcriptions, Auto Draft),
//!   filtered by kind, each row expanding into its per-file results.
//!
//! Esc closes it, as it closes the context menus and the name prompt (the overlay key layer).

use super::commands::{ContextKeyLayer, KeyOutcome, KeyPress};
use super::*;
use crate::activity_history::{self, ActivityEntry, ActivityFilter, ActivityVerification};
use crate::keyboard::KeyMods;
use gpui::{AnyElement, PromptLevel};

const POPOVER_WIDTH: f32 = 430.0;

#[derive(Default)]
pub(crate) struct ActivityPopoverState {
    filter: ActivityFilter,
    expanded: HashSet<String>,
    /// SwiftUI's history, read when the popover opens.
    entries: Vec<ActivityEntry>,
}

/// Esc closes the topmost overlay: a context menu, the name prompt, or the Activity popover.
pub(super) const OVERLAY_LAYER: ContextKeyLayer = ContextKeyLayer {
    name: "overlays",
    is_active: |app| {
        app.context_menu.is_some() || app.structure.name_prompt.is_some() || app.show_sidebar_activity
    },
    handle: |app, press: &KeyPress, _window, cx| {
        if press.chord.key != "escape" || press.chord.modifiers != KeyMods::NONE {
            return KeyOutcome::Ignored;
        }
        if app.context_menu.take().is_none() {
            if app.structure.name_prompt.is_some() {
                app.cancel_name_prompt(cx);
            } else {
                app.show_sidebar_activity = false;
            }
        }
        cx.notify();
        KeyOutcome::Handled
    },
};

impl PhotoApp {
    pub(crate) fn toggle_activity_popover(&mut self, cx: &mut Context<Self>) {
        self.show_sidebar_activity = !self.show_sidebar_activity;
        if self.show_sidebar_activity {
            self.structure.activity.entries = activity_history::load();
        }
        cx.notify();
    }

    fn confirm_clear_activity_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let answer = window.prompt(
            PromptLevel::Warning,
            tr!("Clear activity history?"),
            Some(
                "This removes the list of past imports, uploads, face scans and transcriptions. \
                 Your photos and uploaded files are not changed.",
            ),
            &[tr!("Cancel"), tr!("Clear History")],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if answer.await.ok() != Some(1) {
                return;
            }
            let _ = this.update(cx, |app, cx| {
                let had_swift = !app.structure.activity.entries.is_empty();
                app.activity_log.clear();
                app.structure.activity.entries.clear();
                app.structure.activity.expanded.clear();
                if had_swift && let Err(e) = activity_history::clear() {
                    app.status_message = tr!("Could not clear the activity history: %@", e);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn render_activity_popover(&self, window: &Window, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if !self.show_sidebar_activity {
            return None;
        }
        let state = &self.structure.activity;
        let filter = state.filter;
        let entries: Vec<&ActivityEntry> = state.entries.iter().filter(|e| filter.matches(e.kind)).collect();
        let has_any = !state.entries.is_empty() || !self.activity_log.is_empty();
        let recent_folders: Vec<PathBuf> = if matches!(filter, ActivityFilter::All | ActivityFilter::Imports) {
            let mut seen = Vec::new();
            for folder in state.entries.iter().flat_map(|e| e.imported_folders()) {
                if folder.is_dir() && !seen.contains(&folder) {
                    seen.push(folder);
                }
                if seen.len() >= 8 {
                    break;
                }
            }
            seen
        } else {
            Vec::new()
        };
        let max_h = (f32::from(window.viewport_size().height) - 90.0).clamp(240.0, 620.0);

        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_sm()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(TEXT_PRIMARY))
                    .child(tr!("Activity History")),
            )
            .child(
                div()
                    .id("activity-clear-history")
                    .px_2()
                    .py(px(2.0))
                    .rounded_sm()
                    .text_xs()
                    .bg(rgb(0x2a2a31))
                    .text_color(if has_any { rgb(TEXT_PRIMARY) } else { rgb(TEXT_MUTED) })
                    .when(has_any, |b| {
                        b.cursor_pointer()
                            .hover(|s| s.bg(rgb(0x34343c)))
                            .on_click(cx.listener(|app, _, window, cx| app.confirm_clear_activity_history(window, cx)))
                    })
                    .tooltip(make_tooltip(tr!("Remove all import, upload, face scan and transcription records")))
                    .child(tr!("Clear History…")),
            );

        let segments = div()
            .flex()
            .rounded_md()
            .bg(rgb(0x1d1d22))
            .border_1()
            .border_color(rgb(0x34343c))
            .p(px(2.0))
            .gap(px(2.0))
            .children(ActivityFilter::ALL.into_iter().map(|f| {
                let active = f == filter;
                div()
                    .id(ElementId::Name(SharedString::from(format!("activity-filter-{}", f.label()))))
                    .flex_1()
                    .py(px(3.0))
                    .rounded_sm()
                    .flex()
                    .justify_center()
                    .text_size(px(10.5))
                    .bg(if active { rgb(0x3a3a44) } else { rgb(0x1d1d22) })
                    .text_color(if active { rgb(TEXT_PRIMARY) } else { rgb(TEXT_SECONDARY) })
                    .cursor_pointer()
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.structure.activity.filter = f;
                        cx.notify();
                    }))
                    .child(crate::l10n::tr(f.label()))
            }));

        let folders = (!recent_folders.is_empty()).then(|| {
            div()
                .flex()
                .flex_col()
                .gap(px(5.0))
                .child(
                    div()
                        .text_size(px(10.0))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(tr!("RECENT IMPORTED FOLDERS")),
                )
                .child(div().flex().flex_wrap().gap_1p5().children(recent_folders.into_iter().enumerate().map(
                    |(i, folder)| {
                        let name = crate::rename::path_file_name(&folder);
                        let tip = tr!("Open in tab: %@", folder.display());
                        div()
                            .id(ElementId::NamedInteger("activity-recent-folder".into(), i as u64))
                            .flex()
                            .items_center()
                            .gap_1()
                            .px_2()
                            .py(px(3.0))
                            .rounded_md()
                            .bg(rgb(0x1b2b44))
                            .border_1()
                            .border_color(rgb(0x2c4a75))
                            .text_size(px(10.5))
                            .text_color(rgb(0x93c5fd))
                            .cursor_pointer()
                            .tooltip(make_tooltip(tip))
                            .on_click(cx.listener(move |app, _, window, cx| {
                                app.show_sidebar_activity = false;
                                app.open_folder_in_new_tab_or_focus(folder.clone(), window, cx);
                            }))
                            .child(icons::icon(icons::FOLDER, 10.0, ACCENT_BLUE))
                            .child(name)
                    },
                )))
        });

        let rows: Vec<AnyElement> = entries.iter().map(|e| self.render_activity_entry(e, cx)).collect();
        let list = div()
            .id("activity-history-list")
            .flex()
            .flex_col()
            .gap(px(4.0))
            .when(rows.is_empty(), |l| {
                l.child(
                    div()
                        .py_4()
                        .flex()
                        .justify_center()
                        .text_xs()
                        .text_color(rgb(TEXT_MUTED))
                        .child(if self.activity_text != "Idle" { tr!("No completed activity.") } else { tr!("No recent activity.") }),
                )
            })
            .children(rows);

        Some(
            div()
                .id("activity-popover-backdrop")
                .absolute()
                .inset_0()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|app, _, _, cx| {
                        app.show_sidebar_activity = false;
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .id("activity-popover")
                        .absolute()
                        .left(px(8.0))
                        .bottom(px(38.0))
                        .w(px(POPOVER_WIDTH))
                        .max_h(px(max_h))
                        .overflow_y_scroll()
                        .p_3()
                        .rounded_lg()
                        .bg(rgb(0x1c1c21))
                        .border_1()
                        .border_color(rgb(0x3a3a44))
                        .shadow_lg()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(header)
                        .child(segments)
                        .child(self.render_activity_live_panel(cx))
                        .children(folders)
                        .child(list),
                ),
        )
    }

    fn render_activity_entry(&self, entry: &ActivityEntry, cx: &mut Context<Self>) -> AnyElement {
        let id = entry.id.clone();
        let expanded = self.structure.activity.expanded.contains(&id);
        let has_files = !entry.files.is_empty();
        let mut sub: Vec<String> = Vec::new();
        if let Some(title) = entry.title.as_ref().filter(|t| !t.is_empty()) {
            sub.push(title.clone());
        }
        if let Some(date) = entry.local_date() {
            sub.push(crate::locale_format::format_date_time(date.naive_local(), crate::locale_format::TimeStyle::Shortened));
        }
        let security = entry.delivery_transport_security.as_ref();
        if let Some(sec) = security {
            sub.push(sec.badge_title());
        }
        let insecure = security.is_some_and(|s| s.is_insecure());
        let clean = entry.is_clean();
        let toggle_id = id.clone();
        let row = div()
            .id(ElementId::Name(SharedString::from(format!("activity-entry-{id}"))))
            .flex()
            .items_start()
            .gap_2()
            .px_1p5()
            .py_1()
            .rounded_sm()
            .hover(|s| s.bg(rgb(0x26262d)))
            .when(has_files, |r| {
                r.cursor_pointer().on_click(cx.listener(move |app, _, _, cx| {
                    let set = &mut app.structure.activity.expanded;
                    if !set.remove(&toggle_id) {
                        set.insert(toggle_id.clone());
                    }
                    cx.notify();
                }))
            })
            .child(div().w(px(10.0)).pt(px(2.0)).when(has_files, |d| {
                d.child(icons::icon(
                    if expanded { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT },
                    9.0,
                    TEXT_MUTED,
                ))
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .child(div().text_xs().text_color(rgb(TEXT_PRIMARY)).child(entry.summary()))
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(if insecure { rgb(ACCENT_ORANGE) } else { rgb(TEXT_MUTED) })
                            .child(sub.join(" · ")),
                    ),
            )
            .child(icons::icon(
                if clean { icons::CHECK } else { icons::ALERT_TRIANGLE },
                11.0,
                if clean { ACCENT_GREEN } else { ACCENT_ORANGE },
            ));

        let files = expanded.then(|| {
            let omitted = entry.omitted_successful_file_count.unwrap_or(0);
            div()
                .pl(px(26.0))
                .flex()
                .flex_col()
                .gap(px(2.0))
                .children(entry.files.iter().map(|f| {
                    let (mark, color) = if !f.succeeded {
                        ("✗", 0xfca5a5)
                    } else if f.verification == ActivityVerification::Failed {
                        ("!", ACCENT_ORANGE)
                    } else {
                        ("✓", ACCENT_GREEN)
                    };
                    let verification = match f.verification {
                        ActivityVerification::Verified => tr!("verified"),
                        ActivityVerification::Failed => tr!("verification failed"),
                        ActivityVerification::NotApplicable => "—",
                    };
                    let mut detail = vec![verification.to_string()];
                    if !f.destination.is_empty() {
                        detail.push(f.destination.clone());
                    }
                    if let Some(s) = f.status_detail.as_ref().filter(|s| !s.is_empty()) {
                        detail.push(s.clone());
                    }
                    div()
                        .flex()
                        .gap_1p5()
                        .text_size(px(10.0))
                        .child(div().w(px(10.0)).text_color(rgb(color)).child(mark))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(div().text_color(rgb(TEXT_SECONDARY)).child(f.file_name.clone()))
                                .child(div().text_color(rgb(TEXT_MUTED)).child(detail.join(" · "))),
                        )
                }))
                .when(omitted > 0, |d| {
                    d.child(
                        div()
                            .text_size(px(10.0))
                            .text_color(rgb(TEXT_MUTED))
                            .child(if omitted == 1 {
                                tr!("…and 1 more successful file").to_string()
                            } else {
                                tr!("…and %lld more successful files", omitted)
                            }),
                    )
                })
        });

        div().flex().flex_col().child(row).children(files).into_any_element()
    }
}
