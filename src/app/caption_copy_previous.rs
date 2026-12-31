//! The Caption Workspace's "Copy Previous" menu (SwiftUI `CaptionWorkspaceView` action bar,
//! CWV:955, and `CaptionCopyPreviousService`): Replace or Append the previous photo's caption,
//! headline, people and keywords, or copy only its people. Capture-specific metadata (dates,
//! location, GPS, rating, label, develop settings) is never copied.

use super::*;
use crate::metadata::PhotoMetadata;
use gpui::{AnyElement, anchored, deferred};

pub(crate) const COPY_PREVIOUS_HELP: &str =
    "Copy caption, headline, people, and keywords from the previous photo. Capture-specific metadata is always protected.";
pub(crate) const NO_DIFFERENT_FIELDS: &str = "The previous photo has no different caption fields to copy.";

/// SwiftUI `CaptionCopyPreviousMergeMode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CopyPreviousMode {
    Replace,
    Append,
}

/// SwiftUI `copyScalar`: a blank source is skipped; Append joins with a newline unless the
/// text is already the same.
fn merge_scalar(source: &str, destination: &str, mode: CopyPreviousMode) -> Option<String> {
    let source = source.trim();
    if source.is_empty() {
        return None;
    }
    let existing = destination.trim();
    let proposed = match mode {
        CopyPreviousMode::Append if !existing.is_empty() && existing != source => format!("{existing}\n{source}"),
        CopyPreviousMode::Append if !existing.is_empty() => existing.to_string(),
        _ => source.to_string(),
    };
    (proposed != destination).then_some(proposed)
}

fn ordered_unique(values: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = HashSet::new();
    values.into_iter().filter(|v| seen.insert(v.clone())).collect()
}

/// SwiftUI `copyList`.
fn merge_list(source: &[String], destination: &[String], mode: CopyPreviousMode) -> Option<Vec<String>> {
    let source = ordered_unique(source.iter().cloned());
    if source.is_empty() {
        return None;
    }
    let proposed = match mode {
        CopyPreviousMode::Replace => source,
        CopyPreviousMode::Append => ordered_unique(destination.iter().cloned().chain(source)),
    };
    (proposed != destination).then_some(proposed)
}

/// The four fast-caption fields SwiftUI copies by default
/// (`CaptionCopyPreviousField.defaultSelection`).
#[derive(Debug, Default, PartialEq)]
pub(crate) struct CaptionFieldCopy {
    pub headline: Option<String>,
    pub description: Option<String>,
    pub person_shown: Option<Vec<String>>,
    pub keywords: Option<Vec<String>>,
}

impl CaptionFieldCopy {
    pub(crate) fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// What copying `previous` onto `current` changes (SwiftUI `CaptionCopyPreviousService.copy`).
pub(crate) fn caption_field_copy(previous: &PhotoMetadata, current: &PhotoMetadata, mode: CopyPreviousMode) -> CaptionFieldCopy {
    CaptionFieldCopy {
        headline: merge_scalar(&previous.headline, &current.headline, mode),
        description: merge_scalar(&previous.description, &current.description, mode),
        person_shown: merge_list(&previous.person_shown, &current.person_shown, mode),
        keywords: merge_list(&previous.keywords, &current.keywords, mode),
    }
}

impl PhotoApp {
    /// The photo before the selected one in the visible order, with a single selection.
    fn previous_photo_metadata(&self) -> Option<PhotoMetadata> {
        if self.selected_indices.len() > 1 {
            return None;
        }
        let primary = self.primary_index?;
        let visible = self.visible_indices();
        let pos = visible.iter().position(|&v| v == primary)?;
        let entry = self.photos.get(*visible.get(pos.checked_sub(1)?)?)?;
        Some(self.metadata_map.get(&entry.path).cloned().unwrap_or_default())
    }

    /// Replace / Append Caption Fields from the previous photo.
    pub(super) fn copy_previous_caption_fields(&mut self, mode: CopyPreviousMode, cx: &mut Context<Self>) {
        self.caption_copy_previous_menu_open = false;
        let Some(previous) = self.previous_photo_metadata() else {
            self.status_message = previous_people::NO_PREVIOUS_PHOTO.to_string();
            cx.notify();
            return;
        };
        let current = self.form.to_snapshot_metadata();
        let copy = caption_field_copy(&previous, &current, mode);
        if copy.is_empty() {
            self.status_message = NO_DIFFERENT_FIELDS.to_string();
            cx.notify();
            return;
        }
        for (field, value) in [
            (InputFieldId::Headline, copy.headline),
            (InputFieldId::Description, copy.description),
        ] {
            let Some(value) = value else { continue };
            let Some(buf) = self.input_buffer_mut(field) else { continue };
            let old_text = buf.value.clone();
            buf.set_value(value);
            let new_text = buf.value.clone();
            self.form.mark_touched(field);
            self.track_provenance_for_form_edit(field, &old_text, &new_text);
        }
        if let Some(people) = copy.person_shown {
            for gone in current.person_shown.iter().filter(|p| !people.contains(p)) {
                self.form.remove_person_in_form(gone);
            }
            for name in &people {
                self.form.add_person_in_form(name);
            }
            self.form.person_shown = people;
        }
        if let Some(keywords) = copy.keywords {
            for gone in current.keywords.iter().filter(|k| !keywords.contains(k)) {
                self.form.remove_keyword_in_form(gone);
            }
            for kw in &keywords {
                self.form.add_keyword_in_form(kw);
            }
            self.form.keywords = keywords;
        }
        self.form.dirty = true;
        self.status_message = match mode {
            CopyPreviousMode::Replace => "Replaced caption fields from the previous photo.",
            CopyPreviousMode::Append => "Appended caption fields from the previous photo.",
        }
        .to_string();
        cx.notify();
    }

    /// The "Copy Previous" menu button and its open menu.
    pub(super) fn render_caption_copy_previous_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let enabled = self.previous_photo_metadata().is_some();
        let can_copy_people = self.previous_photo_people().is_some_and(|p| !p.is_empty());
        let open = enabled && self.caption_copy_previous_menu_open;
        let people_label = cx
            .global::<crate::keyboard::Keymap>()
            .label_for(crate::keyboard::Command::CopyPreviousPeopleOnly)
            .map(|l| format!("Copy People Only ({l})"))
            .unwrap_or_else(|| "Copy People Only".to_string());

        let item = |id: &'static str, label: String, enabled: bool| {
            div()
                .id(id)
                .px_2p5()
                .py(px(4.0))
                .rounded_sm()
                .text_xs()
                .whitespace_nowrap()
                .text_color(rgb(if enabled { TEXT_PRIMARY } else { TEXT_MUTED }))
                .when(enabled, |d| d.cursor_pointer().hover(|s| s.bg(rgb(ACCENT_BLUE)).text_color(rgb(0xffffff))))
                .child(label)
        };
        let menu = div()
            .p_1()
            .min_w(px(220.0))
            .rounded_md()
            .bg(rgb(0x232328))
            .border_1()
            .border_color(rgb(BORDER_SUBTLE))
            .shadow_lg()
            .flex()
            .flex_col()
            .on_mouse_down_out(cx.listener(|app, _, _, cx| {
                app.caption_copy_previous_menu_open = false;
                cx.notify();
            }))
            .child(item("cap-copy-prev-replace", "Replace Caption Fields".into(), true).on_click(cx.listener(
                |app, _, _, cx| app.copy_previous_caption_fields(CopyPreviousMode::Replace, cx),
            )))
            .child(item("cap-copy-prev-append", "Append Caption Fields".into(), true).on_click(cx.listener(
                |app, _, _, cx| app.copy_previous_caption_fields(CopyPreviousMode::Append, cx),
            )))
            .child(div().my_1().h(px(1.0)).bg(rgb(BORDER_SUBTLE)))
            .child(item("cap-copy-prev-people", people_label, can_copy_people).when(can_copy_people, |d| {
                d.on_click(cx.listener(|app, _, _, cx| {
                    app.caption_copy_previous_menu_open = false;
                    app.copy_previous_people_only(cx);
                }))
            }));

        div()
            .relative()
            .child(
                div()
                    .id("cap-copy-prev")
                    .h(px(28.0))
                    .px_2p5()
                    .rounded_sm()
                    .bg(rgb(if open { BG_CARD_HOVER } else { BG_CARD }))
                    .border_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_xs()
                    .text_color(rgb(if enabled { TEXT_PRIMARY } else { TEXT_MUTED }))
                    .tooltip(make_tooltip(COPY_PREVIOUS_HELP))
                    .when(enabled, |d| {
                        d.hover(|s| s.bg(rgb(BG_CARD_HOVER))).cursor_pointer().on_click(cx.listener(|app, _, _, cx| {
                            app.caption_copy_previous_menu_open = !app.caption_copy_previous_menu_open;
                            cx.notify();
                        }))
                    })
                    .child(icons::icon(icons::COPY, 12.0, if enabled { TEXT_SECONDARY } else { TEXT_MUTED }))
                    .child("Copy Previous")
                    .child(icons::icon(icons::CHEVRON_DOWN, 9.0, TEXT_MUTED)),
            )
            .when(open, |d| {
                d.child(
                    // Opens above the button: the action bar sits at the bottom of the window.
                    deferred(
                        anchored()
                            .anchor(gpui::Anchor::BottomLeft)
                            .offset(point(px(0.0), px(-32.0)))
                            .snap_to_window_with_margin(px(8.0))
                            .child(menu),
                    )
                        .with_priority(2),
                )
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(headline: &str, description: &str, people: &[&str], keywords: &[&str]) -> PhotoMetadata {
        PhotoMetadata {
            headline: headline.into(),
            description: description.into(),
            person_shown: people.iter().map(|s| s.to_string()).collect(),
            keywords: keywords.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn replace_and_append_follow_caption_copy_previous_service() {
        let mut previous = meta("Kamp", "Mål i første omgang", &["Kari", "Per"], &["fotball"]);
        previous.location_created.city = "Oslo".into();
        previous.rating = 5;
        let current = meta("", "Tidlig", &["Per", "Ola"], &["fotball", "sport"]);

        let replace = caption_field_copy(&previous, &current, CopyPreviousMode::Replace);
        assert_eq!(replace.headline.as_deref(), Some("Kamp"));
        assert_eq!(replace.description.as_deref(), Some("Mål i første omgang"));
        assert_eq!(replace.person_shown, Some(vec!["Kari".to_string(), "Per".into()]));
        assert_eq!(replace.keywords, Some(vec!["fotball".to_string()]));

        let append = caption_field_copy(&previous, &current, CopyPreviousMode::Append);
        assert_eq!(append.headline.as_deref(), Some("Kamp"));
        assert_eq!(append.description.as_deref(), Some("Tidlig\nMål i første omgang"));
        assert_eq!(append.person_shown, Some(vec!["Per".to_string(), "Ola".into(), "Kari".into()]));
        assert_eq!(append.keywords, None, "already contains every previous keyword");
    }

    #[test]
    fn blank_sources_and_identical_values_change_nothing() {
        let previous = meta("  ", "Same", &[], &[]);
        let current = meta("Keep", "Same", &["Ola"], &["kw"]);
        assert!(caption_field_copy(&previous, &current, CopyPreviousMode::Replace).is_empty());
        assert!(caption_field_copy(&previous, &current, CopyPreviousMode::Append).is_empty());
    }
}
