//! Caption workspace tools for the people confirmed in the photo (SwiftUI
//! `CaptionWorkspaceView`): numbered face chips and the L→R button in the preview toolbar
//! (CWV:780-835), ⌃⌥1–9 / ⌥1–9 quick insert (CWV:1680-1700), `insertConfirmedFace` /
//! `insertAllConfirmedFacesLeftToRight` (CWV:1347-1372) and the numbered yellow overlays of
//! `CaptionEditedPreview.faceOverlays`.

use super::*;
use crate::caption_names::CaptionNameListStyle;
use crate::caption_people::{CaptionConfirmedPerson, unique_names};
use gpui::AnyElement;

/// SwiftUI `Color.yellow` (dark appearance).
const OVERLAY_YELLOW: u32 = 0xffd60a;

/// The caption editors a confirmed name is typed into (SwiftUI `activeEditorField`).
fn is_caption_text_editor(field: Option<InputFieldId>) -> bool {
    matches!(
        field,
        Some(InputFieldId::Headline | InputFieldId::Description | InputFieldId::ExtendedDescription)
    )
}

/// Whether a key press quick-inserts confirmed person `digit` (1–9): ⌃⌥ works everywhere,
/// ⌥ alone only when no text field owns input. Repeats never insert.
pub(super) fn face_digit_for_key(
    key: &str,
    mods: ShortcutModifiers,
    is_repeat: bool,
    text_field_owns_input: bool,
) -> Option<usize> {
    if is_repeat || mods.primary || mods.shift || !mods.alt {
        return None;
    }
    let digit = key.parse::<usize>().ok().filter(|d| (1..=9).contains(d))?;
    (mods.control || !text_field_owns_input).then_some(digit)
}

impl PhotoApp {
    /// Types `text` at the caret of the focused Headline / Description / Extended Description.
    fn insert_text_at_active_caption_editor(&mut self, text: &str) -> bool {
        let Some(field) = self.active_input.filter(|f| is_caption_text_editor(Some(*f))) else {
            return false;
        };
        let text = if field == InputFieldId::Headline { text.replace(['\r', '\n'], " ") } else { text.to_string() };
        let Some(buf) = self.input_buffer_mut(field) else {
            return false;
        };
        let old_text = buf.value.clone();
        buf.insert_str(&text);
        let new_text = buf.value.clone();
        self.form.mark_touched(field);
        self.track_provenance_for_form_edit(field, &old_text, &new_text);
        true
    }

    /// SwiftUI `insertConfirmedFace(atOneBasedIndex:)`: types the name into the focused caption
    /// editor and tags the person with their Person Names activation.
    pub(super) fn insert_confirmed_face(&mut self, one_based: usize, cx: &mut Context<Self>) -> bool {
        let names = unique_names(&self.confirmed_caption_people());
        let Some(name) = one_based.checked_sub(1).and_then(|i| names.get(i)).cloned() else {
            return false;
        };
        self.insert_text_at_active_caption_editor(&name);
        self.add_person_with_activation(&name);
        cx.notify();
        true
    }

    /// SwiftUI `insertAllConfirmedFacesLeftToRight`: types "From left: A, B and C" into the
    /// focused caption editor and tags everyone.
    pub(super) fn insert_all_confirmed_faces_left_to_right(&mut self, cx: &mut Context<Self>) {
        let people = self.confirmed_caption_people();
        let names = unique_names(&people);
        if names.is_empty() {
            return;
        }
        if is_caption_text_editor(self.active_input)
            && let Some(text) = crate::caption_names::format(&names, &CaptionNameListStyle::current(), true)
        {
            self.insert_text_at_active_caption_editor(&text);
        }
        for name in &names {
            self.add_person_with_activation(name);
        }
        cx.notify();
    }

    /// ⌃⌥1–9 (anywhere) and ⌥1–9 (outside text fields) in the Caption Workspace.
    pub(super) fn caption_face_digit_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        if self.mode != ViewMode::Caption || self.show_quick_template_modal {
            return false;
        }
        let mods = ShortcutModifiers::from_gpui(&event.keystroke.modifiers);
        let Some(digit) =
            face_digit_for_key(&event.keystroke.key, mods, event.is_held, self.active_input.is_some())
        else {
            return false;
        };
        if digit > unique_names(&self.confirmed_caption_people()).len() {
            return false;
        }
        self.insert_confirmed_face(digit, cx)
    }

    /// The numbered face chips and the L→R button (preview toolbar, right side).
    pub(super) fn render_caption_face_chips(
        &self,
        people: &[CaptionConfirmedPerson],
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if people.is_empty() {
            return None;
        }
        let chips = people.iter().enumerate().map(|(i, person)| {
            let n = i + 1;
            div()
                .id(ElementId::Name(SharedString::from(format!("cap-face-chip-{i}"))))
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(3.0))
                .px(px(5.0))
                .py(px(2.0))
                .rounded_full()
                .bg(rgba(0x8e8e9a1a))
                .hover(|s| s.bg(rgba(0x8e8e9a33)))
                .cursor_pointer()
                .tooltip(make_tooltip(tr!("Insert %@ (⌃⌥%lld or @f%lld)", person.name, n, n)))
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.insert_confirmed_face(n, cx);
                }))
                .child(
                    div()
                        .text_size(px(10.0))
                        .font_family(super::mention_popover::MONOSPACED_FONT)
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(rgb(ACCENT_BLUE))
                        .child(n.to_string()),
                )
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(rgb(TEXT_SECONDARY))
                        .whitespace_nowrap()
                        .child(person.name.clone()),
                )
        });
        let names: Vec<&str> = people.iter().map(|p| p.name.as_str()).collect();
        Some(
            div()
                .flex()
                .items_center()
                .gap_1()
                .min_w_0()
                .child(
                    div()
                        .id("cap-face-chips")
                        .max_w(px(340.0))
                        .overflow_x_scroll()
                        .flex()
                        .items_center()
                        .gap_1()
                        .children(chips),
                )
                .child(
                    div()
                        .id("cap-face-lr")
                        .flex_shrink_0()
                        .px(px(5.0))
                        .py(px(2.0))
                        .rounded_full()
                        .bg(rgba(0x0a84ff24))
                        .hover(|s| s.bg(rgba(0x0a84ff3d)))
                        .text_size(px(10.0))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(ACCENT_BLUE))
                        .cursor_pointer()
                        .tooltip(make_tooltip(format!(
                            "{}\n{}",
                            tr!("Insert everyone recognized by face or jersey number, left to right (or type @lr)"),
                            names.join(", ")
                        )))
                        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.insert_all_confirmed_faces_left_to_right(cx);
                        }))
                        .child("L→R"),
                )
                .into_any_element(),
        )
    }

    /// The numbered yellow boxes over the fitted preview (`CaptionEditedPreview.faceOverlays`);
    /// the number is the person's position in the left-to-right list.
    pub(super) fn render_caption_face_overlays(people: &[CaptionConfirmedPerson]) -> Vec<AnyElement> {
        people
            .iter()
            .enumerate()
            .map(|(i, person)| {
                let r = person.rect;
                let (x, y, w, h) = (r.x as f32, (1.0 - r.y - r.h) as f32, r.w as f32, r.h as f32);
                div()
                    .absolute()
                    .left(relative(x))
                    .top(relative(y))
                    .w(relative(w))
                    .h(relative(h))
                    .border_2()
                    .border_color(rgb(OVERLAY_YELLOW))
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .flex()
                            .items_center()
                            .gap_1()
                            .px_1()
                            .py(px(2.0))
                            .bg(rgb(OVERLAY_YELLOW))
                            .child(
                                div()
                                    .px_1()
                                    .py(px(1.0))
                                    .rounded(px(2.0))
                                    .bg(rgba(0x000000d9))
                                    .text_size(px(10.0))
                                    .font_family(super::mention_popover::MONOSPACED_FONT)
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(rgb(OVERLAY_YELLOW))
                                    .child((i + 1).to_string()),
                            )
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(0x000000))
                                    .whitespace_nowrap()
                                    .child(person.name.clone()),
                            ),
                    )
                    .into_any_element()
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mods(control: bool, alt: bool, shift: bool) -> ShortcutModifiers {
        ShortcutModifiers { control, alt, shift, ..Default::default() }
    }

    #[test]
    fn face_digits_follow_swiftui_modifier_rules() {
        // ⌃⌥ works inside text fields (⌥2 types `@` on Nordic layouts).
        assert_eq!(face_digit_for_key("3", mods(true, true, false), false, true), Some(3));
        // ⌥ alone only outside text fields.
        assert_eq!(face_digit_for_key("3", mods(false, true, false), false, false), Some(3));
        assert_eq!(face_digit_for_key("3", mods(false, true, false), false, true), None);
        // No repeats, no 0, no Shift, no bare digits.
        assert_eq!(face_digit_for_key("3", mods(true, true, false), true, false), None);
        assert_eq!(face_digit_for_key("0", mods(true, true, false), false, false), None);
        assert_eq!(face_digit_for_key("3", mods(true, true, true), false, false), None);
        assert_eq!(face_digit_for_key("3", mods(false, false, false), false, false), None);
        assert_eq!(face_digit_for_key("a", mods(true, true, false), false, false), None);
    }
}
