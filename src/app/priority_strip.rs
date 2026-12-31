//! The Person Shown priority strip: every folder priority slot as a toggle chip, expanded and
//! highlighted while a person `@` query is being typed (SwiftUI `MetadataPanel`
//! `personShownEditor`, MP:467-760).

use super::*;
use crate::inline_mentions::MentionSlot;

const COMPACT_LIMIT: usize = 12;
const EXPANDED_LIMIT: usize = 24;

/// `color` at `alpha`.
fn tint(color: u32, alpha: f32) -> gpui::Rgba {
    let mut c = rgb(color);
    c.a = alpha;
    c
}

/// How one chip relates to the typed `@` query.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SlotHighlight {
    None,
    /// The query is exactly one of the slot's codes.
    ExactCode,
    /// The query prefixes a code or appears in the name.
    Partial,
    /// A non-empty query that this slot does not match.
    Dimmed,
}

pub(crate) fn slot_highlight(slot: &MentionSlot, query: Option<&str>) -> SlotHighlight {
    let Some(query) = query else {
        return SlotHighlight::None;
    };
    if slot.matches_code_exactly(query) {
        SlotHighlight::ExactCode
    } else if query.trim().trim_start_matches('@').is_empty() {
        SlotHighlight::None
    } else if slot.matches_query(query) {
        SlotHighlight::Partial
    } else {
        SlotHighlight::Dimmed
    }
}

/// SwiftUI's chip help: `"Name · @1, @vg7 · Click to add to Person Shown"`.
pub(crate) fn slot_tooltip(label: &str, slot: &MentionSlot, present: bool) -> String {
    let codes = slot
        .shortcut_codes
        .iter()
        .map(|c| format!("@{c}"))
        .collect::<Vec<_>>()
        .join(", ");
    let action = if present {
        tr!("Click to remove from Person Shown")
    } else {
        tr!("Click to add to Person Shown")
    };
    format!("{label} · {codes} · {action}")
}

impl PhotoApp {
    /// Removes `name` from Person Shown if present (compared case-insensitively, like the other
    /// Person Shown edits), otherwise adds it with its Person Names activation.
    pub(super) fn toggle_priority_person(&mut self, name: &str) {
        let key = normalize_person_key(name);
        let present: Vec<String> = self
            .form
            .person_shown
            .iter()
            .filter(|p| normalize_person_key(p) == key)
            .cloned()
            .collect();
        if present.is_empty() {
            self.add_person_with_activation(name);
        } else {
            for p in present {
                self.form.remove_person_in_form(&p);
            }
        }
    }

    /// The strip, when the folder has priority people.
    pub(super) fn render_priority_people_strip(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let entries = self.folder_slot_entries();
        if entries.is_empty() {
            return None;
        }
        let query = self.active_person_mention_query();
        let expanded = query.is_some();
        let labels: HashMap<String, String> = entries
            .iter()
            .map(|entry| (normalize_person_key(&entry.person.name), entry.person.display_label()))
            .collect();
        let slots: Vec<MentionSlot> = entries.into_iter().map(|entry| entry.slot).collect();
        let present: HashSet<String> =
            self.form.person_shown.iter().map(|p| normalize_person_key(p)).collect();
        let title = self
            .active_folder_mission_context
            .as_ref()
            .map(|c| c.mission_title.clone())
            .filter(|t| !t.trim().is_empty())
            .map(|t| tr!("Mission priority · %@", t))
            .unwrap_or_else(|| tr!("Match roster priority").to_string());
        let visible = MentionSlot::visible(&slots, if expanded { EXPANDED_LIMIT } else { COMPACT_LIMIT });

        let chips = visible.into_iter().map(|slot| {
            let key = normalize_person_key(&slot.name);
            let is_present = present.contains(&key);
            let highlight = slot_highlight(&slot, query.as_deref());
            let exact = highlight == SlotHighlight::ExactCode;
            let label = labels.get(&key).cloned().unwrap_or_else(|| slot.name.clone());
            let tooltip = slot_tooltip(&label, &slot, is_present);
            let name = slot.name.clone();
            let badge_fg = if exact {
                0xffffff
            } else if is_present {
                TEXT_SECONDARY
            } else {
                ACCENT_BLUE
            };
            let badge_bg = if exact {
                rgb(ACCENT_BLUE)
            } else if is_present {
                tint(TEXT_SECONDARY, 0.14)
            } else {
                tint(ACCENT_BLUE, 0.18)
            };
            let chip_bg = match highlight {
                SlotHighlight::ExactCode => tint(ACCENT_BLUE, 0.24),
                SlotHighlight::Partial => tint(ACCENT_BLUE, 0.18),
                _ if is_present => tint(TEXT_SECONDARY, 0.08),
                _ => tint(ACCENT_BLUE, 0.10),
            };
            let chip_border = if exact {
                rgb(ACCENT_BLUE)
            } else if is_present {
                tint(TEXT_SECONDARY, 0.22)
            } else {
                tint(ACCENT_BLUE, 0.30)
            };
            div()
                .id(ElementId::Name(SharedString::from(format!("prio-slot-{}", slot.slot_number))))
                .flex()
                .items_center()
                .gap(px(if expanded { 5.0 } else { 4.0 }))
                .px(px(if expanded { 7.0 } else { 5.0 }))
                .py(px(if expanded { 4.0 } else { 2.0 }))
                .rounded(px(if expanded { 6.0 } else { 4.0 }))
                .bg(chip_bg)
                .border(px(if exact { 1.5 } else { 1.0 }))
                .border_color(chip_border)
                .when(highlight == SlotHighlight::Dimmed, |d| d.opacity(0.35))
                .cursor_pointer()
                .tooltip(make_tooltip(tooltip))
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.toggle_priority_person(&name);
                    cx.notify();
                }))
                .child(
                    div()
                        .px(px(if expanded { 5.0 } else { 4.0 }))
                        .py(px(1.0))
                        .rounded(px(3.0))
                        .bg(badge_bg)
                        .font_family(super::mention_popover::MONOSPACED_FONT)
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_size(px(if expanded { 11.0 } else { 9.5 }))
                        .text_color(rgb(badge_fg))
                        .child(slot.slot_number.to_string()),
                )
                .child(
                    div()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_size(px(if expanded { 13.0 } else { 10.5 }))
                        .text_color(rgb(if is_present { TEXT_SECONDARY } else { TEXT_PRIMARY }))
                        .whitespace_nowrap()
                        .child(slot.name.clone()),
                )
                .when_some(slot.roster_tag.clone().filter(|t| !t.trim().is_empty()), |d, tag| {
                    d.child(
                        div()
                            .font_family(super::mention_popover::MONOSPACED_FONT)
                            .text_size(px(9.5))
                            .text_color(if is_present {
                                tint(TEXT_SECONDARY, 0.8)
                            } else {
                                tint(ACCENT_BLUE, 0.85)
                            })
                            .child(format!("@{tag}")),
                    )
                })
                .when(is_present, |d| d.child(icons::icon(icons::CHECK, 8.0, TEXT_SECONDARY)))
        });

        Some(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(if expanded { 6.0 } else { 4.0 }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .text_size(px(if expanded { 11.0 } else { 9.5 }))
                                .font_weight(if expanded {
                                    gpui::FontWeight::SEMIBOLD
                                } else {
                                    gpui::FontWeight::MEDIUM
                                })
                                .text_color(rgb(if expanded { ACCENT_BLUE } else { TEXT_SECONDARY }))
                                .whitespace_nowrap()
                                .child(title),
                        )
                        .when(expanded, |row| {
                            row.child(
                                div()
                                    .text_size(px(9.5))
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .child(tr!("Type @# or name")),
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(if expanded { 6.0 } else { 4.0 }))
                        .when(expanded, |d| {
                            d.p(px(6.0))
                                .rounded(px(7.0))
                                .bg(tint(ACCENT_BLUE, 0.06))
                                .border_1()
                                .border_color(tint(ACCENT_BLUE, 0.28))
                        })
                        .children(chips),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot() -> MentionSlot {
        let mut s = MentionSlot::numbered(7, "Kari Hansen", "Roster");
        s.shortcut_codes.push("vg7".to_string());
        s
    }

    #[test]
    fn highlight_follows_the_typed_query() {
        let s = slot();
        assert_eq!(slot_highlight(&s, None), SlotHighlight::None);
        assert_eq!(slot_highlight(&s, Some("")), SlotHighlight::None);
        assert_eq!(slot_highlight(&s, Some("7")), SlotHighlight::ExactCode);
        assert_eq!(slot_highlight(&s, Some("@vg7")), SlotHighlight::ExactCode);
        assert_eq!(slot_highlight(&s, Some("vg")), SlotHighlight::Partial);
        assert_eq!(slot_highlight(&s, Some("hans")), SlotHighlight::Partial);
        assert_eq!(slot_highlight(&s, Some("per")), SlotHighlight::Dimmed);
    }

    #[test]
    fn tooltip_lists_every_code() {
        assert_eq!(
            slot_tooltip("Kari Hansen — Keeper", &slot(), false),
            "Kari Hansen — Keeper · @7, @vg7 · Click to add to Person Shown"
        );
        assert!(slot_tooltip("Kari", &slot(), true).ends_with("Click to remove from Person Shown"));
    }
}
