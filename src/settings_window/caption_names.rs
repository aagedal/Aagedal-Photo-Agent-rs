//! Settings > Metadata > Variables > Left-to-Right Names (SwiftUI c143b45c,
//! `Views/Settings/SettingsView.swift:2162-2177`).

use super::*;
use gpui::AnyElement;
use crate::caption_names::{CaptionLanguage, CaptionNameListStyle};

impl SettingsWindow {
    pub(super) fn render_caption_name_list_card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let language = CaptionLanguage::caption_default();
        let style = CaptionNameListStyle::new(
            language,
            Some(&self.caption_name_phrase_buf.value),
            Some(&self.caption_name_conjunction_buf.value),
        );
        let example = format!(
            "{} Kari Hansen, Per Olsen {} Anders Bakke",
            style.direction_phrase, style.conjunction
        );
        let field = |label: &'static str, input: AnyElement| {
            div()
                .flex_1()
                .flex()
                .flex_col()
                .gap(px(3.0))
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(label),
                )
                .child(input)
        };

        self.render_group_card("Left-to-Right Names").child(
            Self::card_body()
                .gap_2p5()
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(field(
                            "Phrase",
                            self.render_input(
                                SettingsInputId::CaptionNamePhrase,
                                &self.caption_name_phrase_buf,
                                language.direction_phrase(),
                                false,
                                cx,
                            )
                            .into_any_element(),
                        ))
                        .child(field(
                            "Before last name",
                            self.render_input(
                                SettingsInputId::CaptionNameConjunction,
                                &self.caption_name_conjunction_buf,
                                language.conjunction(),
                                false,
                                cx,
                            )
                            .into_any_element(),
                        )),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .text_size(px(11.0))
                        .child(div().text_color(rgb(TEXT_SECONDARY)).child("Example"))
                        .child(div().text_color(rgb(TEXT_PRIMARY)).child(example)),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(TEXT_MUTED))
                        .child(format!(
                            "Used when you type @lr in a caption and by {{personsLeftToRight}}. \
                             Leave the fields empty to follow the caption language, now {} \
                             (from the system language).",
                            language.label()
                        )),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn left_to_right_names_search_routes_to_metadata_variables() {
        for query in ["Left-to-Right Names", "Fra venstre", "From left"] {
            assert_eq!(
                SettingsTab::search_selection(SettingsTab::General, query),
                SettingsTab::Metadata
            );
            assert_eq!(
                SettingsTab::recommended_metadata_subtab(query),
                MetadataSettingsSubtab::Variables
            );
        }
    }
}
