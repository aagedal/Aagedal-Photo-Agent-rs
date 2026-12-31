//! People from the previous photo: the inspector's "Previous photo" strip and People-Only Copy
//! Previous (SwiftUI `MetadataPanel` previous-photo strip, MP:768-800, and
//! `CaptionWorkspaceView.copyPreviousPeopleOnly`, CWV:1246).

use super::*;

pub(crate) const NO_PREVIOUS_PHOTO: &str = "There is no previous photo in the current order.";
pub(crate) const NO_ADDITIONAL_PEOPLE: &str = "The previous photo has no additional people to copy.";
pub(crate) const COPY_ALL_TOOLTIP: &str =
    "Add all people from the previous photo to Person Shown without changing other fields";

/// `previous` people not already in `current`, compared like SwiftUI's
/// `ApprovedListService.normalize` (trimmed, composed, case-insensitive).
pub(crate) fn missing_people(previous: &[String], current: &[String]) -> Vec<String> {
    let key = crate::structured_import::canonical_keyword_key;
    let present: HashSet<String> = current.iter().map(|p| key(p)).collect();
    let mut seen = HashSet::new();
    previous
        .iter()
        .filter(|p| {
            let k = key(p);
            !k.is_empty() && !present.contains(&k) && seen.insert(k)
        })
        .cloned()
        .collect()
}

impl PhotoApp {
    /// Person Shown of the photo before the selected one in the visible order. `None` without a
    /// single selection or a previous photo.
    pub(super) fn previous_photo_people(&self) -> Option<Vec<String>> {
        if self.selected_indices.len() != 1 {
            return None;
        }
        let primary = self.primary_index?;
        let visible = self.visible_indices();
        let pos = visible.iter().position(|&v| v == primary)?;
        let previous = *visible.get(pos.checked_sub(1)?)?;
        let entry = self.photos.get(previous)?;
        Some(
            self.metadata_map
                .get(&entry.path)
                .map(|m| m.person_shown.clone())
                .unwrap_or_default(),
        )
    }

    /// Appends the previous photo's people to Person Shown, expanding Person Names
    /// activations, and leaves every other field alone.
    pub(super) fn copy_previous_people_only(&mut self, cx: &mut Context<Self>) {
        if self.selected_indices.len() > 1 {
            return;
        }
        let Some(previous) = self.previous_photo_people() else {
            self.status_message = NO_PREVIOUS_PHOTO.to_string();
            cx.notify();
            return;
        };
        let missing = missing_people(&previous, &self.form.person_shown);
        let mut added = false;
        for name in &missing {
            added |= self.add_person_with_activation(name);
        }
        self.status_message = if added {
            let count = missing.len();
            format!(
                "Copied {count} {} from the previous photo.",
                if count == 1 { "person" } else { "people" }
            )
        } else {
            NO_ADDITIONAL_PEOPLE.to_string()
        };
        cx.notify();
    }

    /// The "Previous photo" strip under Person Shown, when the previous photo has people.
    pub(super) fn render_previous_photo_people_strip(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let previous = self.previous_photo_people().filter(|p| !p.is_empty())?;
        let missing = missing_people(&previous, &self.form.person_shown);
        // SwiftUI shows "Copy all (⌃⇧P)"; the key follows the user's binding here.
        let copy_all_label = cx
            .global::<crate::keyboard::Keymap>()
            .label_for(crate::keyboard::Command::CopyPreviousPeopleOnly)
            .map(|l| format!("Copy all ({l})"))
            .unwrap_or_else(|| "Copy all".to_string());
        let key = crate::structured_import::canonical_keyword_key;
        let chips = previous.into_iter().enumerate().map(|(i, name)| {
            let present = !missing.iter().any(|m| key(m) == key(&name));
            let add = name.clone();
            div()
                .id(ElementId::Name(SharedString::from(format!("prev-person-{i}"))))
                .px_1p5()
                .py(px(1.0))
                .rounded_full()
                .border_1()
                .flex()
                .items_center()
                .gap_1()
                .text_size(px(10.5))
                .when(present, |chip| {
                    chip.bg(rgb(BG_CARD))
                        .border_color(rgb(BORDER_SUBTLE))
                        .text_color(rgb(TEXT_MUTED))
                        .tooltip(make_tooltip("Already in Person Shown"))
                })
                .when(!present, |chip| {
                    chip.bg(rgb(0x1b2940))
                        .border_color(rgb(0x36507a))
                        .text_color(rgb(0xbfdbfe))
                        .hover(|s| s.bg(rgb(0x283a56)))
                        .cursor_pointer()
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.add_person_with_activation(&add);
                            cx.notify();
                        }))
                })
                .child(icons::icon(
                    if present { icons::CHECK } else { icons::PLUS_SMALL },
                    9.0,
                    if present { TEXT_MUTED } else { 0xbfdbfe },
                ))
                .child(name)
        });
        Some(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(3.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(icons::icon(icons::UNDO_ARROW, 10.0, TEXT_MUTED))
                        .child(
                            div()
                                .text_size(px(9.5))
                                .text_color(rgb(TEXT_MUTED))
                                .child("Previous photo"),
                        )
                        .child(div().flex_1())
                        .when(!missing.is_empty(), |row| {
                            row.child(
                                div()
                                    .id("prev-people-copy-all")
                                    .text_size(px(9.5))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .hover(|s| s.text_color(rgb(TEXT_PRIMARY)))
                                    .cursor_pointer()
                                    .tooltip(make_tooltip(COPY_ALL_TOOLTIP))
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.copy_previous_people_only(cx);
                                    }))
                                    .child(copy_all_label.clone()),
                            )
                        }),
                )
                .child(div().flex().flex_wrap().gap_1().children(chips))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_people_missing_from_the_current_photo_are_copied() {
        let previous = vec![
            "Jonas Gahr Støre".to_string(),
            "Kari Hansen".to_string(),
            "kari hansen ".to_string(),
            " ".to_string(),
        ];
        let current = vec!["jonas gahr støre".to_string()];
        assert_eq!(missing_people(&previous, &current), vec!["Kari Hansen".to_string()]);
        assert!(missing_people(&previous[..1], &current).is_empty());
    }
}
