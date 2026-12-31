//! Settings › General › Language (SwiftUI `AppLanguageSection`).

use super::*;
use crate::l10n::{self, LanguageChoice};

impl SettingsWindow {
    pub(super) fn render_language_card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let selection = l10n::saved_choice();
        let needs_restart = selection != l10n::launch_choice();
        self.render_group_card(tr!("Language")).child(
            Self::card_body()
                .child(
                    div()
                        .py_2()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(rgb(TEXT_PRIMARY))
                                .child(tr!("App Language")),
                        )
                        .child(
                            div().flex().flex_wrap().items_center().gap_1().children(
                                LanguageChoice::all().into_iter().map(|choice| {
                                    let active = choice == selection;
                                    let id = match choice {
                                        LanguageChoice::System => "system",
                                        LanguageChoice::Fixed(l) => l.code(),
                                    };
                                    div()
                                        .id(ElementId::Name(SharedString::from(format!(
                                            "set-lang-{id}"
                                        ))))
                                        .px_2()
                                        .py(px(3.0))
                                        .rounded_sm()
                                        .bg(if active { rgb(ACCENT_BLUE) } else { rgb(BG_CARD) })
                                        .hover(|s| {
                                            s.bg(if active {
                                                rgb(ACCENT_BLUE)
                                            } else {
                                                rgb(BG_CARD_HOVER)
                                            })
                                        })
                                        .text_size(px(11.0))
                                        .text_color(if active {
                                            rgb(0xffffff)
                                        } else {
                                            rgb(TEXT_SECONDARY)
                                        })
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |win, _, _, cx| {
                                            if let Err(e) = l10n::save_choice(choice) {
                                                win.set_banner(
                                                    false,
                                                    tr!("Could not save the language: %@", e),
                                                );
                                            }
                                            cx.notify();
                                        }))
                                        .child(choice.display_name())
                                }),
                            ),
                        ),
                )
                .child(Self::hairline())
                .child(if needs_restart {
                    div()
                        .py_2()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(rgb(TEXT_MUTED))
                                .child(tr!(
                                    "The new language is used after Aagedal Photo Agent restarts."
                                )),
                        )
                        .child(
                            div()
                                .id("set-lang-restart")
                                .px_2()
                                .py(px(3.0))
                                .rounded_sm()
                                .bg(rgb(BG_CARD))
                                .border_1()
                                .border_color(rgb(BORDER_HAIRLINE))
                                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                .text_size(px(11.0))
                                .text_color(rgb(TEXT_PRIMARY))
                                .cursor_pointer()
                                .on_click(cx.listener(|win, _, _, cx| {
                                    match l10n::spawn_relaunch_after_exit() {
                                        Ok(()) => cx.dispatch_action(&crate::menu_actions::Quit),
                                        Err(e) => {
                                            win.set_banner(
                                                false,
                                                tr!("Could not restart: %@", e),
                                            );
                                            cx.notify();
                                        }
                                    }
                                }))
                                .child(tr!("Restart Now")),
                        )
                } else {
                    div().py_2().text_size(px(11.0)).text_color(rgb(TEXT_MUTED)).child(tr!(
                        "Metadata written to photos is not translated; only the app’s interface changes."
                    ))
                }),
        )
    }
}
