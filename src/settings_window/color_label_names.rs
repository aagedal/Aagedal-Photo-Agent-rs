//! Settings › Metadata › General › Color Labels: the text written to `xmp:Label` for each
//! colour, with Photo Mechanic and Adobe Bridge presets (SwiftUI PR #188,
//! `Views/Settings/ColorLabelNamesSection.swift`).

use super::*;
use crate::metadata::label_names::{self, ColorLabelNamePreset, ColorLabelNames, NAMED_LABELS};

/// The card's text fields, one per [`NAMED_LABELS`] entry.
pub(super) struct ColorLabelNamesState {
    bufs: [TextFieldBuffer; 8],
}

impl ColorLabelNamesState {
    pub(super) fn new() -> Self {
        // Like SwiftUI's `onAppear`, pick up names SwiftUI's Settings may have changed.
        label_names::reload();
        let mut state = Self { bufs: std::array::from_fn(|_| TextFieldBuffer::single_line("")) };
        state.show(&label_names::current());
        state
    }

    fn show(&mut self, names: &ColorLabelNames) {
        for (buf, label) in self.bufs.iter_mut().zip(NAMED_LABELS) {
            buf.set_value(names.get(label).unwrap_or_default());
        }
    }

    /// The names as typed, which may not be valid yet.
    fn names(&self) -> ColorLabelNames {
        let mut names = ColorLabelNames::default();
        for (buf, label) in self.bufs.iter().zip(NAMED_LABELS) {
            names.set(label, buf.value.clone());
        }
        names
    }

    pub(super) fn buffer_mut(&mut self, index: usize) -> Option<&mut TextFieldBuffer> {
        self.bufs.get_mut(index)
    }

    /// Only a complete, unambiguous set is stored; until then the last valid names keep being
    /// written.
    pub(super) fn commit(&self) {
        label_names::save(&self.names());
    }

    fn apply_preset(&mut self, preset: ColorLabelNamePreset) {
        let names = preset.names();
        self.show(&names);
        label_names::save(&names);
    }
}

impl SettingsWindow {
    pub(super) fn render_color_label_names_card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let names = self.color_label_names.names();
        let problem = names.validation_problem();
        let selected = names.matching_preset();

        let chip = |id: String, title: &'static str, active: bool| {
            div()
                .id(ElementId::Name(SharedString::from(id)))
                .px_2()
                .py(px(3.0))
                .rounded_sm()
                .bg(if active { rgb(ACCENT_BLUE) } else { rgb(BG_CARD) })
                .text_size(px(10.5))
                .text_color(if active { rgb(0xffffff) } else { rgb(TEXT_SECONDARY) })
                .child(title)
        };
        let presets = ColorLabelNamePreset::ALL.into_iter().map(|preset| {
            let active = selected == Some(preset);
            chip(format!("set-color-label-preset-{preset:?}"), preset.display_name(), active)
                .hover(move |s| s.bg(if active { rgb(ACCENT_BLUE) } else { rgb(BG_CARD_HOVER) }))
                .cursor_pointer()
                .on_click(cx.listener(move |win, _, _, cx| {
                    win.color_label_names.apply_preset(preset);
                    win.app.update(cx, |_, cx| cx.notify());
                    cx.notify();
                }))
        }).collect::<Vec<_>>();
        // "Custom" only appears, selected, while the names match no preset.
        let custom = selected
            .is_none()
            .then(|| chip("set-color-label-preset-custom".into(), tr!("Custom"), true));

        let rows = NAMED_LABELS.into_iter().enumerate().map(|(index, label)| {
            div()
                .py_1()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .size(px(14.0))
                        .flex_shrink_0()
                        .rounded(px(3.0))
                        .bg(rgb(label.rgb_hex())),
                )
                .child(
                    div()
                        .w(px(128.0))
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(label.localized_name()),
                )
                .child(div().flex_1().child(self.render_input(
                    SettingsInputId::ColorLabelName(index),
                    &self.color_label_names.bufs[index],
                    ColorLabelNamePreset::DEFAULT.name(label).unwrap_or_default(),
                    false,
                    cx,
                )))
        }).collect::<Vec<_>>();

        self.render_group_card(tr!("Color Labels")).child(
            Self::card_body()
                .gap_1()
                .child(
                    div()
                        .py_1()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .w(px(150.0))
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(rgb(TEXT_SECONDARY))
                                .child(tr!("Label names")),
                        )
                        .child(
                            div()
                                .id("settings.colorLabelNames.preset")
                                .flex_1()
                                .flex()
                                .flex_wrap()
                                .gap_1()
                                .children(presets)
                                .children(custom),
                        ),
                )
                .child(Self::hairline())
                .children(rows)
                .children(problem.map(|problem| {
                    div()
                        .flex()
                        .items_start()
                        .gap_1p5()
                        .text_size(px(11.0))
                        .text_color(rgb(crate::ui::theme::ACCENT_ORANGE))
                        .child(
                            icons::icon(icons::INFO_CIRCLE, 12.0, crate::ui::theme::ACCENT_ORANGE)
                                .mt(px(1.0)),
                        )
                        .child(problem.message())
                }))
                .child(
                    div()
                        .pt_1()
                        .flex()
                        .items_start()
                        .gap_1p5()
                        .text_size(px(11.0))
                        .text_color(rgb(TEXT_MUTED))
                        .child(icons::icon(icons::INFO_CIRCLE, 12.0, TEXT_MUTED).mt(px(1.0)))
                        .child(tr!("Adobe Bridge has only five color labels. It shows Cyan, Brown and Trash, and any name it doesn't recognize, as a white label.")),
                )
                .child(
                    div()
                        .pb_1()
                        .text_size(px(11.0))
                        .text_color(rgb(TEXT_MUTED))
                        .child(tr!("The text written to the XMP Label field. Photo Mechanic writes color names, and Adobe Bridge writes Select, Second, Approved, Review and To Do for the first five. Labels written by either app are always recognized when reading.")),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_labels_search_routes_to_metadata_general() {
        for query in ["Color Labels", "Label names", "Photo Mechanic", "Adobe Bridge"] {
            assert_eq!(
                SettingsTab::search_selection(SettingsTab::General, query),
                Some(SettingsTab::Metadata),
                "{query}"
            );
            assert_eq!(
                SettingsTab::recommended_metadata_subtab(query),
                MetadataSettingsSubtab::General,
                "{query}"
            );
        }
    }
}
