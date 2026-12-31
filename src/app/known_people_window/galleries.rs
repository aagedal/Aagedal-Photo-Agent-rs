//! The selected person's face samples and "not this person" faces (SwiftUI
//! `EmbeddingGridView` and `NegativeExamplesGridView` in the Known People window): outlier
//! warnings, sample details, Set as Key Face, Delete, and forgetting marked faces.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use super::ExpandedKnownPeopleWindow;
use crate::app::types::make_tooltip;
use crate::face_id::FaceId;
use crate::known_people::{KnownPerson, NegativeExample};
use crate::known_people_match as kpm;
use crate::ui::icons;
use crate::ui::theme::{
    ACCENT_BLUE, SETTINGS_BG_CARD as BG_CARD, SETTINGS_BG_CARD_HOVER as BG_CARD_HOVER,
    SETTINGS_BORDER_HAIRLINE as BORDER_HAIRLINE, SETTINGS_TEXT_MUTED as TEXT_MUTED,
    SETTINGS_TEXT_PRIMARY as TEXT_PRIMARY,
};
use gpui::prelude::FluentBuilder;
use gpui::{
    Context, ElementId, InteractiveElement, IntoElement, ObjectFit, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, StyledImage, div, img, px, rgb, rgba,
};

impl ExpandedKnownPeopleWindow {

    /// SwiftUI `EmbeddingGridView` + `NegativeExamplesGridView` for one person.
    pub(super) fn render_person_galleries(
        &self,
        person: &KnownPerson,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let pid = person.id;
        let name = person.name.clone();
        let outliers = kpm::outlier_embedding_ids(person, kpm::defaults::GALLERY_OUTLIER_DISTANCE);
        let thumbs: HashMap<FaceId, PathBuf> = {
            let app = self.app.read(cx);
            person
                .embeddings
                .iter()
                .filter_map(|e| {
                    let path = app.known_people.embedding_thumbnail_path(e.id)?;
                    path.exists().then_some((e.id, path))
                })
                .collect()
        };
        let selected = self
            .selected_sample
            .and_then(|id| person.embeddings.iter().find(|e| e.id == id));
        let mut negatives: Vec<&NegativeExample> = person.negatives().iter().collect();
        negatives.sort_by(|a, b| b.added_at.total_cmp(&a.added_at));
        let sample_count = person.embeddings.len();

        let samples = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(rgb(TEXT_PRIMARY))
                            .child(tr!("Face Samples")),
                    )
                    .child(div().text_xs().text_color(rgb(TEXT_MUTED)).child(sample_count.to_string())),
            )
            .when(!outliers.is_empty(), |col| {
                col.child(
                    div()
                        .id("kp-outlier-note")
                        .text_xs()
                        .text_color(rgb(0xf59e0b))
                        .tooltip(make_tooltip(tr!(
                            "These samples don't look like the rest of this person's samples. A wrong sample makes strangers more likely to be matched to this person, so delete it if it's someone else."
                        )))
                        .child(if outliers.len() == 1 {
                            format!("⚠ {}", tr!("1 sample may be someone else. Check the marked face."))
                        } else {
                            format!("⚠ {}", tr!("%lld samples may be someone else. Check the marked faces.", outliers.len()))
                        }),
                )
            })
            .child(div().flex().flex_wrap().gap(px(6.0)).children(person.embeddings.iter().map(|e| {
                let eid = e.id;
                let is_sel = self.selected_sample == Some(eid);
                let is_rep = person.representative_thumbnail_id == Some(eid);
                let is_outlier = outliers.contains(&eid);
                let thumb = thumbs.get(&eid).cloned();
                div()
                    .id(ElementId::Name(SharedString::from(format!("kp-sample-{eid}"))))
                    .size(px(56.0))
                    .relative()
                    .rounded(px(6.0))
                    .overflow_hidden()
                    .bg(rgb(BG_CARD))
                    .border_2()
                    .border_color(if is_sel { rgb(ACCENT_BLUE) } else { rgba(0x00000000) })
                    .cursor_pointer()
                    .tooltip(make_tooltip(tr!("Show details for this face sample")))
                    .on_click(cx.listener(move |win, _, _, cx| {
                        win.selected_sample = if win.selected_sample == Some(eid) { None } else { Some(eid) };
                        cx.notify();
                    }))
                    .child(match thumb {
                        Some(path) => img(path).size_full().object_fit(ObjectFit::Cover).into_any_element(),
                        None => div()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icons::icon(icons::TEAM_USERS, 18.0, TEXT_MUTED))
                            .into_any_element(),
                    })
                    .when(is_rep, |el| {
                        el.child(
                            div()
                                .absolute()
                                .top(px(1.0))
                                .right(px(1.0))
                                .size(px(14.0))
                                .rounded_full()
                                .bg(rgb(ACCENT_BLUE))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(8.0))
                                .text_color(rgb(0xffffff))
                                .child("★"),
                        )
                    })
                    .when(is_outlier, |el| {
                        el.child(
                            div()
                                .absolute()
                                .bottom(px(1.0))
                                .left(px(2.0))
                                .text_size(px(10.0))
                                .text_color(rgb(0xf59e0b))
                                .child("⚠"),
                        )
                    })
            })))
            .when_some(selected, |col, e| {
                let eid = e.id;
                let is_outlier = outliers.contains(&eid);
                let is_rep = person.representative_thumbnail_id == Some(eid);
                let source = e.source_description.clone();
                let added = crate::swift_codec::apple_to_chrono_local(e.added_at)
                    .naive_local();
                let added = crate::locale_format::format_date_time(added, crate::locale_format::TimeStyle::Shortened);
                let mode = match e.recognition_mode.as_deref() {
                    Some("vision") | None => "Vision",
                    Some(_) => "Face + Clothing",
                };
                let delete_message = match &source {
                    Some(s) => tr!("This will remove the face sample from %@. This cannot be undone.", s),
                    None => tr!("This will remove this face sample. This cannot be undone.").to_string(),
                };
                let row = |label: &'static str, value: String| {
                    div()
                        .flex()
                        .justify_between()
                        .text_xs()
                        .child(div().text_color(rgb(TEXT_MUTED)).child(label))
                        .child(div().text_color(rgb(TEXT_PRIMARY)).child(value))
                };
                col.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .pt_1()
                        .border_t_1()
                        .border_color(rgb(BORDER_HAIRLINE))
                        .when(is_outlier, |c| {
                            c.child(div().text_xs().text_color(rgb(0xf59e0b)).child(tr!(
                                "This sample doesn't look like the rest. If it's someone else, delete it, so strangers aren't matched to %@.",
                                name
                            )))
                        })
                        .when_some(source, |c, s| c.child(row(tr!("Source"), s)))
                        .child(row(tr!("Added"), added))
                        .child(row(tr!("Scan mode"), mode.to_string()))
                        .child(row(tr!("Stored data"), tr!("Face only").to_string()))
                        .child(
                            div()
                                .flex()
                                .justify_between()
                                .pt_1()
                                .child(
                                    div()
                                        .id("kp-sample-key")
                                        .px_2()
                                        .py(px(2.0))
                                        .rounded_sm()
                                        .bg(rgb(BG_CARD))
                                        .text_xs()
                                        .text_color(if is_rep { rgb(TEXT_MUTED) } else { rgb(TEXT_PRIMARY) })
                                        .when(!is_rep, |b| {
                                            b.cursor_pointer().hover(|s| s.bg(rgb(BG_CARD_HOVER))).on_click(cx.listener(
                                                move |win, _, _, cx| {
                                                    win.app.update(cx, |app, cx| {
                                                        if app.known_people.set_representative(pid, eid) {
                                                            app.save_known_people_logged();
                                                        }
                                                        cx.notify();
                                                    });
                                                },
                                            ))
                                        })
                                        .child(format!("☆ {}", tr!("Set as Key Face"))),
                                )
                                .child(
                                    div()
                                        .id("kp-sample-delete")
                                        .px_2()
                                        .py(px(2.0))
                                        .rounded_sm()
                                        .bg(rgb(0x3a1d24))
                                        .text_xs()
                                        .text_color(if sample_count <= 1 { rgb(TEXT_MUTED) } else { rgb(0xfca5a5) })
                                        .tooltip(make_tooltip(if sample_count <= 1 {
                                            tr!("Cannot delete the last sample")
                                        } else {
                                            tr!("Delete this face sample")
                                        }))
                                        .when(sample_count > 1, |b| {
                                            b.cursor_pointer().on_click(cx.listener(move |_, _, window, cx| {
                                                let answer = window.prompt(
                                                    gpui::PromptLevel::Warning,
                                                    tr!("Delete Face Sample?"),
                                                    Some(&delete_message),
                                                    &[gpui::PromptButton::new(tr!("Delete")), gpui::PromptButton::cancel(tr!("Cancel"))],
                                                    cx,
                                                );
                                                cx.spawn(async move |this, cx| {
                                                    if answer.await.ok() == Some(0) {
                                                        let _ = this.update(cx, |win, cx| {
                                                            win.app.update(cx, |app, cx| {
                                                                if app.known_people.remove_embedding(pid, eid) {
                                                                    app.save_known_people_logged();
                                                                }
                                                                cx.notify();
                                                            });
                                                            win.selected_sample = None;
                                                            cx.notify();
                                                        });
                                                    }
                                                })
                                                .detach();
                                            }))
                                        })
                                        .child(tr!("Delete")),
                                ),
                        ),
                )
            });

        let negatives_section = (!negatives.is_empty()).then(|| {
            let count = negatives.len();
            let all_ids: HashSet<FaceId> = negatives.iter().map(|n| n.id).collect();
            let name_for_prompt = name.clone();
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(rgb(TEXT_PRIMARY))
                                .child(tr!("Not %@", name)),
                        )
                        .child(
                            div()
                                .id("kp-neg-remove-all")
                                .text_xs()
                                .text_color(rgb(0x93c5fd))
                                .cursor_pointer()
                                .tooltip(make_tooltip(tr!("Forget every face listed here")))
                                .on_click(cx.listener(move |_, _, window, cx| {
                                    let ids = all_ids.clone();
                                    let answer = window.prompt(
                                        gpui::PromptLevel::Warning,
                                        &tr!("Forget all %lld faces marked as not %@?", count, name_for_prompt),
                                        Some(&tr!("Look-alikes may then be named %@ automatically again.", name_for_prompt)),
                                        &[gpui::PromptButton::new(tr!("Remove All")), gpui::PromptButton::cancel(tr!("Cancel"))],
                                        cx,
                                    );
                                    cx.spawn(async move |this, cx| {
                                        if answer.await.ok() == Some(0) {
                                            let _ = this.update(cx, |win, cx| {
                                                win.app.update(cx, |app, cx| {
                                                    if app.known_people.remove_negative_examples(pid, &ids) {
                                                        app.save_known_people_logged();
                                                    }
                                                    cx.notify();
                                                });
                                            });
                                        }
                                    })
                                    .detach();
                                }))
                                .child(tr!("Remove All")),
                        ),
                )
                .child(div().text_xs().text_color(rgb(TEXT_MUTED)).child(tr!(
                    "Faces you said are someone else. Faces that look more like these than like %@'s samples aren't named %@ automatically.",
                    name,
                    name
                )))
                .child(div().flex().flex_wrap().gap(px(6.0)).children(negatives.into_iter().map(|n| {
                    let nid = n.id;
                    let added = crate::swift_codec::apple_to_chrono_local(n.added_at)
                        .naive_local();
                    let added = crate::locale_format::format_date_time(added, crate::locale_format::TimeStyle::Shortened);
                    let help = match &n.source_description {
                        Some(s) => tr!("%@, marked %@", s, added),
                        None => tr!("Marked %@", added),
                    };
                    let thumb = n
                        .thumbnail_data
                        .clone()
                        .map(|b| std::sync::Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Jpeg, b)));
                    div()
                        .id(ElementId::Name(SharedString::from(format!("kp-neg-{nid}"))))
                        .size(px(44.0))
                        .relative()
                        .rounded(px(6.0))
                        .overflow_hidden()
                        .bg(rgb(BG_CARD))
                        .tooltip(make_tooltip(help))
                        .child(match thumb {
                            Some(t) => img(t).size_full().object_fit(ObjectFit::Cover).into_any_element(),
                            None => div()
                                .size_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icons::icon(icons::TEAM_USERS, 16.0, TEXT_MUTED))
                                .into_any_element(),
                        })
                        .child(
                            div()
                                .id(ElementId::Name(SharedString::from(format!("kp-neg-x-{nid}"))))
                                .absolute()
                                .top(px(1.0))
                                .right(px(1.0))
                                .size(px(14.0))
                                .rounded_full()
                                .bg(rgba(0x000000a0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(9.0))
                                .text_color(rgb(0xffffff))
                                .cursor_pointer()
                                .tooltip(make_tooltip(tr!("Forget this face")))
                                .on_click(cx.listener(move |win, _, _, cx| {
                                    cx.stop_propagation();
                                    win.app.update(cx, |app, cx| {
                                        if app.known_people.remove_negative_examples(pid, &HashSet::from([nid])) {
                                            app.save_known_people_logged();
                                        }
                                        cx.notify();
                                    });
                                }))
                                .child("×"),
                        )
                })))
        });

        div()
            .flex()
            .flex_col()
            .gap_4()
            .when(sample_count > 0, |c| c.child(samples))
            .children(negatives_section)
    }
}
