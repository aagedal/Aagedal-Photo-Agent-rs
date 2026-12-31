//! Settings panes ported from SwiftUI's `SettingsView` (@ 8fce56c6): Library & Metadata ›
//! Quick Lists and Watermarks; Export & Publishing › Locations, Format, FTP and Web Downloads;
//! Application › Updates. One file per pane; this file holds their shared state, text inputs
//! and form controls.
//!
//! They read and write SwiftUI's own data: export preferences under SwiftUI's keys, quick lists
//! in `Lists/quick/`, the Watermarks library in `Watermarks/items/`, FTP servers through the
//! Upload store (`ftpConnections` + keychain), and Sparkle's update keys.

use super::*;
use gpui::{AnyElement, Div};

mod format;
mod ftp;
mod locations;
mod quick_lists;
mod updates;
mod watermarks;
mod web_downloads;

/// The text fields of these panes (`SettingsInputId::SummaryPane`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum PaneInput {
    QuickListEntry,
    ExportSubfolderName,
    WatermarkName,
}

/// State of these panes, kept in `SettingsWindow::summary_panes`.
#[derive(Default)]
pub(super) struct SummaryPanesState {
    quick_list_entry: TextFieldBuffer,
    export_subfolder: TextFieldBuffer,
    watermark_name: TextFieldBuffer,
    quick_list: Option<quick_lists::QuickListEdit>,
    quick_list_message: Option<(bool, String)>,
    selected_watermark: Option<uuid::Uuid>,
    watermark_message: Option<(bool, String)>,
}

impl SettingsWindow {
    /// `SettingsWindow::buffer_mut` for [`PaneInput`].
    pub(super) fn summary_pane_buffer(&mut self, input: PaneInput) -> &mut TextFieldBuffer {
        let s = &mut self.summary_panes;
        match input {
            PaneInput::QuickListEntry => &mut s.quick_list_entry,
            PaneInput::ExportSubfolderName => &mut s.export_subfolder,
            PaneInput::WatermarkName => &mut s.watermark_name,
        }
    }

    /// A field changed (typed or pasted).
    pub(super) fn summary_pane_input_changed(&mut self, input: PaneInput, cx: &mut Context<Self>) {
        if input == PaneInput::ExportSubfolderName {
            self.commit_export_subfolder_name(cx);
        }
    }

    /// Return in a field.
    pub(super) fn summary_pane_input_submitted(&mut self, input: PaneInput, cx: &mut Context<Self>) {
        match input {
            PaneInput::QuickListEntry => self.add_quick_list_entry(),
            PaneInput::ExportSubfolderName => {
                self.commit_export_subfolder_name(cx);
                self.active_input = None;
            }
            PaneInput::WatermarkName => {
                self.commit_watermark_name();
                self.active_input = None;
            }
        }
    }

    /// Refreshes the fields of a pane as it comes into view.
    pub(super) fn summary_pane_shown(&mut self, tab: SettingsTab) {
        match tab {
            SettingsTab::Locations => self.load_export_subfolder_name(),
            SettingsTab::QuickLists => self.reload_quick_list(),
            SettingsTab::Watermarks => self.sync_watermark_name(),
            _ => {}
        }
    }

    fn render_pane_input(
        &self,
        input: PaneInput,
        placeholder: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let buf = match input {
            PaneInput::QuickListEntry => &self.summary_panes.quick_list_entry,
            PaneInput::ExportSubfolderName => &self.summary_panes.export_subfolder,
            PaneInput::WatermarkName => &self.summary_panes.watermark_name,
        };
        self.render_input(SettingsInputId::SummaryPane(input), buf, placeholder, false, cx)
    }

    // -----------------------------------------------------------------------
    // Form controls
    // -----------------------------------------------------------------------

    /// A form row: label on the left, control on the right (SwiftUI `LabeledContent`).
    fn form_row(label: impl Into<SharedString>, control: impl IntoElement) -> Div {
        div()
            .py_1p5()
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .child(
                div()
                    .flex_shrink_0()
                    .text_xs()
                    .text_color(rgb(TEXT_PRIMARY))
                    .child(label.into()),
            )
            .child(div().min_w_0().flex().justify_end().child(control))
    }

    /// A SwiftUI `Picker` as a row of chips.
    /// Option labels are English catalog keys, translated here (see `option_labels_are_translated`).
    fn choice_chips<T: Copy + PartialEq + 'static>(
        id: &'static str,
        options: &[(T, &'static str)],
        current: T,
        on_pick: impl Fn(&mut Self, T, &mut Context<Self>) + Copy + 'static,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .flex()
            .flex_wrap()
            .justify_end()
            .gap_1()
            .children(options.iter().enumerate().map(|(i, &(value, label))| {
                let active = value == current;
                div()
                    .id(ElementId::Name(SharedString::from(format!("{id}-{i}"))))
                    .px_2()
                    .py(px(3.0))
                    .rounded_sm()
                    .bg(if active { rgb(ACCENT_BLUE) } else { rgb(BG_CARD) })
                    .border_1()
                    .border_color(if active { rgb(ACCENT_BLUE) } else { rgb(BORDER_HAIRLINE) })
                    .text_size(px(11.0))
                    .text_color(if active { rgb(0xffffff) } else { rgb(TEXT_SECONDARY) })
                    .cursor_pointer()
                    .on_click(cx.listener(move |win, _, _, cx| {
                        on_pick(win, value, cx);
                        cx.notify();
                    }))
                    .child(tr(label))
            }))
    }

    /// A vertical picker for long option names (SwiftUI's menu picker), with a check mark.
    /// Option labels are English catalog keys, translated here.
    fn choice_list<T: Copy + PartialEq + 'static>(
        id: &'static str,
        options: &[(T, &'static str)],
        current: T,
        on_pick: impl Fn(&mut Self, T, &mut Context<Self>) + Copy + 'static,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .children(options.iter().enumerate().map(|(i, &(value, label))| {
                let active = value == current;
                div()
                    .id(ElementId::Name(SharedString::from(format!("{id}-{i}"))))
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(active, |d| d.bg(rgb(ACCENT_BLUE_DIM)))
                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                    .cursor_pointer()
                    .on_click(cx.listener(move |win, _, _, cx| {
                        on_pick(win, value, cx);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .w(px(12.0))
                            .text_xs()
                            .text_color(rgb(ACCENT_BLUE))
                            .child(if active { "✓" } else { "" }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(if active { rgb(TEXT_PRIMARY) } else { rgb(TEXT_SECONDARY) })
                            .child(tr(label)),
                    )
            }))
    }

    /// A stepper with coarse and fine steps (`«` `−` value `+` `»`).
    #[allow(clippy::too_many_arguments)]
    fn stepper(
        id: &'static str,
        value_label: String,
        value: f64,
        range: (f64, f64),
        fine: f64,
        coarse: f64,
        on_set: impl Fn(&mut Self, f64, &mut Context<Self>) + Copy + 'static,
        cx: &mut Context<Self>,
    ) -> Div {
        let button = |suffix: &'static str, label: &'static str, delta: f64, cx: &mut Context<Self>| {
            let next = (value + delta).clamp(range.0, range.1);
            let enabled = (next - value).abs() > 1e-9;
            div()
                .id(ElementId::Name(SharedString::from(format!("{id}-{suffix}"))))
                .w(px(22.0))
                .h(px(20.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded_sm()
                .bg(rgb(BG_CARD))
                .border_1()
                .border_color(rgb(BORDER_HAIRLINE))
                .text_xs()
                .text_color(if enabled { rgb(TEXT_PRIMARY) } else { rgb(TEXT_MUTED) })
                .when(enabled, |d| {
                    d.cursor_pointer()
                        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                        .on_click(cx.listener(move |win, _, _, cx| {
                            on_set(win, next, cx);
                            cx.notify();
                        }))
                })
                .child(label)
        };
        div()
            .flex()
            .items_center()
            .gap_1()
            .child(button("down10", "«", -coarse, cx))
            .child(button("down", "−", -fine, cx))
            .child(
                div()
                    .min_w(px(52.0))
                    .text_center()
                    .text_xs()
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(value_label),
            )
            .child(button("up", "+", fine, cx))
            .child(button("up10", "»", coarse, cx))
    }

    fn pane_caption(text: impl Into<SharedString>) -> Div {
        div()
            .py_1()
            .text_size(px(11.0))
            .text_color(rgb(TEXT_MUTED))
            .child(text.into())
    }

    fn pane_warning(text: impl Into<SharedString>) -> Div {
        div()
            .py_1()
            .text_size(px(11.0))
            .text_color(rgb(0xf5a524))
            .child(text.into())
    }

    fn pane_message(message: &Option<(bool, String)>) -> Option<Div> {
        message.as_ref().map(|(ok, text)| {
            div()
                .py_1()
                .text_size(px(11.0))
                .text_color(if *ok { rgb(ACCENT_GREEN) } else { rgb(ACCENT_RED) })
                .child(text.clone())
        })
    }

    fn pane_stack() -> Div {
        div().flex().flex_col().gap_4()
    }

    /// Writes one SwiftUI preference; failures go to the banner.
    fn write_swift_pref(&mut self, key: &str, value: crate::swift_defaults::DefaultsValue) {
        if let Err(err) = crate::swift_defaults::shared().set(key, Some(value)) {
            self.set_banner(false, tr!("Couldn’t save the setting: %@", format!("{err:#}")));
        }
    }

    /// After an export preference changes, the "Photo Agent defaults" export preset follows.
    fn export_prefs_changed(&mut self, cx: &mut Context<Self>) {
        self.app.update(cx, |a, cx| a.refresh_swift_export_defaults(cx));
    }
}

/// Option labels (`choice_chips`/`choice_list` translate them at runtime) must have
/// translations, except names that read the same in every language (`allow`).
#[cfg(test)]
pub(super) fn assert_labels_translated<'a>(
    labels: impl IntoIterator<Item = &'a str>,
    allow: &[&str],
) {
    let missing = crate::settings_window::untranslated_keys(
        labels.into_iter().filter(|label| !allow.contains(label)),
    );
    assert!(missing.is_empty(), "untranslated option labels:\n{}", missing.join("\n"));
}

#[cfg(test)]
mod tests {
    #[test]
    fn option_labels_are_translated() {
        super::assert_labels_translated(
            crate::updater::CHECK_INTERVALS
                .iter()
                .map(|(_, l)| *l)
                .chain(super::quick_lists::QUICK_LISTS.iter().map(|(_, l)| *l)),
            &[],
        );
    }
}
