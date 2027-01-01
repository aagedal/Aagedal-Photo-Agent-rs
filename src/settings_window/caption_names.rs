//! Settings > Metadata > Variables > Left-to-Right Names (SwiftUI c143b45c,
//! `Views/Settings/SettingsView.swift:2162-2177`).

use super::*;
use gpui::AnyElement;
use crate::caption_names::{CaptionLanguage, CaptionNameListStyle};

/// Shown under a setting whose SwiftUI preference is iCloud-synced while this app holds its
/// own value for it (`SwiftDefaults::is_sync_shadowed`).
/// A catalog key: show it through `tr`.
pub(super) const SYNC_SHADOW_NOTE: &str =
    "Synced from Photo Agent on Mac; this change stays in this app while iCloud preference sync is on.";

/// The sync note for a card, when any of its `keys` is shadowed.
pub(super) fn sync_shadow_note(keys: &[&str]) -> Option<gpui::Div> {
    let defaults = crate::swift_defaults::shared();
    keys.iter().any(|key| defaults.is_sync_shadowed(key)).then(|| {
        div()
            .flex()
            .items_start()
            .gap_1p5()
            .text_size(px(11.0))
            .text_color(rgb(crate::ui::theme::ACCENT_ORANGE))
            .child(icons::icon(icons::INFO_CIRCLE, 12.0, crate::ui::theme::ACCENT_ORANGE).mt(px(1.0)))
            .child(tr(SYNC_SHADOW_NOTE))
    })
}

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

        // The Description Assistant, where the caption language is otherwise chosen, is hidden
        // until 3.1, so it's chosen here (SwiftUI 3.0.0).
        let language_picker = (!crate::ai_assist::DESCRIPTION_ASSISTANT_AVAILABLE).then(|| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().text_size(px(10.5)).text_color(rgb(TEXT_SECONDARY)).child(tr!("Language")))
                .children(CaptionLanguage::ALL.into_iter().map(|choice| {
                    let active = choice == language;
                    div()
                        .id(ElementId::Name(SharedString::from(format!("set-caption-language-{choice:?}"))))
                        .px_2()
                        .py(px(3.0))
                        .rounded_sm()
                        .bg(if active { rgb(ACCENT_BLUE) } else { rgb(BG_CARD) })
                        .hover(move |s| s.bg(if active { rgb(ACCENT_BLUE) } else { rgb(BG_CARD_HOVER) }))
                        .cursor_pointer()
                        .text_size(px(10.5))
                        .text_color(if active { rgb(0xffffff) } else { rgb(TEXT_SECONDARY) })
                        .child(tr(choice.label()))
                        .on_click(cx.listener(move |_, _, _, cx| {
                            let _ = choice.save();
                            cx.notify();
                        }))
                }))
        });
        let note = if crate::ai_assist::DESCRIPTION_ASSISTANT_AVAILABLE {
            tr!(
                "Used when you type @lr in a caption and by the Description \
                 Assistant. Leave the fields empty to follow the assistant's caption \
                 language, now %@.",
                tr(language.label())
            )
        } else {
            tr!("Used when you type @lr in a caption. Leave the fields empty to use the usual words in the language above.")
                .to_string()
        };

        self.render_group_card(tr!("Left-to-Right Names")).child(
            Self::card_body()
                .gap_2p5()
                .children(language_picker)
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(field(
                            tr!("Phrase"),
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
                            tr!("Before last name"),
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
                        .child(div().text_color(rgb(TEXT_SECONDARY)).child(tr!("Example")))
                        .child(div().text_color(rgb(TEXT_PRIMARY)).child(example)),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(TEXT_MUTED))
                        .child(note),
                )
                .children(sync_shadow_note(&[
                    crate::caption_names::DIRECTION_PHRASE_KEY,
                    crate::caption_names::CONJUNCTION_KEY,
                    crate::caption_names::DESCRIPTION_ASSISTANT_LANGUAGE_KEY,
                ])),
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
                Some(SettingsTab::Metadata)
            );
            assert_eq!(
                SettingsTab::recommended_metadata_subtab(query),
                MetadataSettingsSubtab::Variables
            );
        }
    }
}
