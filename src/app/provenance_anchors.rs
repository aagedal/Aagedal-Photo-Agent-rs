//! Empty variable anchors: which side of them typing lands on, stepping across them with ←/→,
//! drawing them inside the field text, and moving them from the provenance panel (SwiftUI
//! `ProvenanceDrawingNSTextView.caretAnchorSlot` and `draw(_:)`, the coordinator's arrow-key
//! stepping, `MetadataViewModel.moveProvenanceSpan`, and the hover card's ←, → and "Move to
//! Caret").

use super::*;
use gpui::{AnyElement, HighlightStyle, Hsla, StyledText, UnderlineStyle};

/// Where the next insertion goes among co-located empty anchors. Set by a deletion that leaves
/// anchors at the caret (so retyping lands on the same side of them) and by ←/→ stepping.
/// Without one the caret sits before every anchor at its offset (SwiftUI's slot 0).
struct CaretAnchorSlot {
    field_key: &'static str,
    /// The field text right after that deletion; any other edit or text invalidates the slot.
    text: String,
    /// Byte offset of the caret.
    location: usize,
    /// How many anchors at `location` are left of the caret.
    index: usize,
}

#[derive(Default)]
pub(crate) struct ProvenanceAnchorState {
    caret_slot: Option<CaretAnchorSlot>,
    /// Ids of stale spans for the photo the inspector last drew, so every field can colour its
    /// inline anchors without re-resolving variables.
    stale_span_ids: std::cell::RefCell<HashSet<String>>,
}

impl ProvenanceAnchorState {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// The `(offset, index)` slot for an edit of `field_key` that starts from `old_text`.
    fn insertion_slot(&self, field_key: &str, old_text: &str) -> Option<(usize, usize)> {
        self.caret_slot
            .as_ref()
            .filter(|slot| slot.field_key == field_key && slot.text == old_text)
            .map(|slot| (slot.location, slot.index))
    }

    /// The caret's slot among the `count` anchors at `location` (SwiftUI `caretAnchorSlot ?? 0`).
    fn slot_at(&self, field_key: &str, text: &str, location: usize, count: usize) -> usize {
        self.insertion_slot(field_key, text)
            .filter(|(at, _)| *at == location)
            .map_or(0, |(_, index)| index.min(count))
    }

    fn set_slot(&mut self, field_key: &'static str, text: &str, location: usize, index: usize) {
        self.caret_slot = (index > 0).then(|| CaretAnchorSlot {
            field_key,
            text: text.to_string(),
            location,
            index,
        });
    }

    pub(crate) fn remember_stale_spans(&self, ids: impl IntoIterator<Item = String>) {
        let mut stale = self.stale_span_ids.borrow_mut();
        stale.clear();
        stale.extend(ids);
    }

    fn note_edit(&mut self, field_key: &'static str, new_text: &str, post_delete: Option<(usize, usize)>) {
        self.caret_slot = post_delete.map(|(location, index)| CaretAnchorSlot {
            field_key,
            text: new_text.to_string(),
            location,
            index,
        });
    }
}

/// Help under an empty anchor in the provenance panel. SwiftUI's hover-card text, with its
/// "Drag the anchor dot" (not available here) replaced by the panel's buttons.
pub(crate) const EMPTY_ANCHOR_HELP: &str = "Will expand here automatically when re-processed with data. \
    Use ←/→ arrow keys to type before or after it, or the ← and → buttons and Move to Caret to move it.";

/// SwiftUI's arrow-key stepping (PTV:507): with the caret at `count` co-located empty anchors,
/// → first steps past one more anchor and ← back before one; `None` once there is no anchor left
/// on that side and the caret itself moves.
pub(crate) fn step_anchor_slot(current: usize, count: usize, direction: i32) -> Option<usize> {
    let current = current.min(count);
    match direction.signum() {
        1 if current < count => Some(current + 1),
        -1 if current > 0 => Some(current - 1),
        _ => None,
    }
}

/// Marker drawn for an empty anchor inside the field text (SwiftUI draws a dot and a tick).
pub(crate) const ANCHOR_MARKER: &str = "•";
const CARET_MARKER: &str = "▏";

/// A field's text as drawn with the overlay on: a marker for each empty anchor, the caret among
/// co-located anchors at its slot, and where the live spans landed. Ranges are byte ranges of
/// `text`; the `bool` says whether the span is stale.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct InlineProvenance {
    pub text: String,
    pub anchors: Vec<(std::ops::Range<usize>, bool)>,
    pub spans: Vec<(std::ops::Range<usize>, bool)>,
    pub caret: Option<std::ops::Range<usize>>,
}

/// Builds [`InlineProvenance`] for `text`. `spans` are aligned to `text` (byte offsets) in their
/// stored order; `caret` is `(byte offset, slot)`.
pub(crate) fn inline_provenance(
    text: &str,
    spans: &[(&crate::variable_provenance::VariableProvenanceSpan, bool)],
    caret: Option<(usize, usize)>,
) -> InlineProvenance {
    let on_boundary = |at: usize| at <= text.len() && text.is_char_boundary(at);
    // What is inserted before the character at each offset, in drawing order.
    let mut inserts: BTreeMap<usize, Vec<Option<bool>>> = BTreeMap::new();
    for (span, stale) in spans {
        if span.is_empty_anchor() && on_boundary(span.location) {
            inserts.entry(span.location).or_default().push(Some(*stale));
        }
    }
    if let Some((at, slot)) = caret.filter(|(at, _)| on_boundary(*at)) {
        let here = inserts.entry(at).or_default();
        here.insert(slot.min(here.len()), None);
    }
    let mut out = InlineProvenance::default();
    // Display offset of `at` before (`false`) or after (`true`) the inserts at `at`.
    let mut offsets: Vec<(usize, usize, usize)> = Vec::new();
    let mut copied = 0;
    for (&at, items) in &inserts {
        out.text.push_str(&text[copied..at]);
        copied = at;
        let before = out.text.len();
        for item in items {
            let start = out.text.len();
            match item {
                Some(stale) => {
                    out.text.push_str(ANCHOR_MARKER);
                    out.anchors.push((start..out.text.len(), *stale));
                }
                None => {
                    out.text.push_str(CARET_MARKER);
                    out.caret = Some(start..out.text.len());
                }
            }
        }
        offsets.push((at, before, out.text.len()));
    }
    out.text.push_str(&text[copied..]);
    let display = |at: usize, after_inserts: bool| {
        let shift: usize = offsets
            .iter()
            .filter(|(o, _, _)| *o < at || (after_inserts && *o == at))
            .map(|(_, b, e)| e - b)
            .sum();
        at + shift
    };
    for (span, stale) in spans {
        let end = span.location + span.length;
        if span.length > 0 && on_boundary(span.location) && on_boundary(end) {
            out.spans.push((display(span.location, true)..display(end, false), *stale));
        }
    }
    out
}

/// How the panel moves an empty anchor.
#[derive(Clone, Copy, Debug)]
pub(crate) enum AnchorMove {
    /// One grapheme left or right, or past a co-located anchor.
    Nudge(i32),
    /// To the caret of the focused field.
    ToCaret,
}

impl PhotoApp {
    /// Applies an in-app edit to a field's live spans, honouring the caret's anchor slot.
    pub(super) fn apply_provenance_edit(
        &mut self,
        field_key: &'static str,
        field: &mut crate::variable_provenance::FieldVariableProvenance,
        old_text: &str,
        new_text: &str,
    ) {
        let slot = self.provenance_anchors.insertion_slot(field_key, old_text);
        let post_delete = field.apply_text_change_with_slot(old_text, new_text, slot);
        self.provenance_anchors.note_edit(field_key, new_text, post_delete);
    }

    /// `field_key`'s spans aligned to `text`, for the primary photo of a single selection.
    pub(super) fn aligned_provenance_spans(
        &self,
        field_key: &str,
        text: &str,
    ) -> Vec<crate::variable_provenance::VariableProvenanceSpan> {
        if self.selected_indices.len() > 1 {
            return Vec::new();
        }
        self.primary_photo_path()
            .and_then(|path| self.variable_provenance_map.get(&path))
            .and_then(|prov| prov.fields.get(field_key))
            .and_then(|field| field.normalized_for_authoritative_text(text))
            .map(|field| field.spans)
            .unwrap_or_default()
    }

    /// ←/→ in a field with the overlay on (SwiftUI PTV:507): step the caret across co-located
    /// empty anchors before moving it. Plain arrows only, with no selection and no mention
    /// popover or hint showing. Returns whether the key was used.
    pub(super) fn provenance_anchor_arrow_key(
        &mut self,
        field_id: InputFieldId,
        event: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let direction = match event.keystroke.key.as_str() {
            "left" => -1,
            "right" => 1,
            _ => return false,
        };
        let mods = crate::keyboard::canonical_modifiers(&event.keystroke.modifiers);
        if mods.command() || mods.control() || mods.option() || mods.shift() {
            return false;
        }
        if !self.show_variable_provenance_overlay
            || self.active_inline_mention_state().is_some()
            || self.visible_inline_mention_hint().is_some()
        {
            return false;
        }
        let Some(field_key) = Self::provenance_field_key(field_id) else {
            return false;
        };
        let Some(location) = self.provenance_caret_location(field_key) else {
            return false;
        };
        let Some((text, cursor)) = self.form_buffer(field_id).map(|b| (b.value.clone(), b.cursor)) else {
            return false;
        };
        let spans = self.aligned_provenance_spans(field_key, &text);
        let anchors_at = |at: usize| spans.iter().filter(|s| s.is_empty_anchor() && s.location == at).count();
        let count = anchors_at(location);
        let current = self.provenance_anchors.slot_at(field_key, &text, location, count);
        if let Some(slot) = step_anchor_slot(current, count, direction) {
            self.provenance_anchors.set_slot(field_key, &text, location, slot);
            cx.notify();
            return true;
        }
        // The caret moves one character: it lands before the anchors on its right and after
        // the anchors on its left (SwiftUI `pendingAnchorSlotSide`).
        let landing = if direction < 0 && cursor > 0 {
            text.char_indices().nth(cursor - 1).map(|(at, _)| at)
        } else {
            None
        };
        match landing {
            Some(at) => {
                let behind = anchors_at(at);
                self.provenance_anchors.set_slot(field_key, &text, at, behind);
            }
            None => self.provenance_anchors.caret_slot = None,
        }
        false
    }

    /// The field's text with its tracked variables drawn in (SwiftUI's overlay): accent
    /// underlines for live spans and markers for empty anchors, orange when stale. `None` when
    /// the overlay is off or the field has nothing tracked; a selection keeps the plain view.
    pub(super) fn render_inline_provenance(
        &self,
        field_id: InputFieldId,
        buf: &TextFieldBuffer,
        focused: bool,
    ) -> Option<AnyElement> {
        if !self.show_variable_provenance_overlay || (focused && buf.selected_range().is_some()) {
            return None;
        }
        let field_key = Self::provenance_field_key(field_id)?;
        let spans = self.aligned_provenance_spans(field_key, &buf.value);
        if spans.is_empty() {
            return None;
        }
        let stale_ids = self.provenance_anchors.stale_span_ids.borrow();
        let tagged: Vec<_> = spans.iter().map(|s| (s, stale_ids.contains(&s.id))).collect();
        let caret = focused.then(|| {
            let at = buf.cursor_byte();
            let count = spans.iter().filter(|s| s.is_empty_anchor() && s.location == at).count();
            (at, self.provenance_anchors.slot_at(field_key, &buf.value, at, count))
        });
        let drawn = inline_provenance(&buf.value, &tagged, caret);
        let tint = |stale: bool| -> Hsla {
            if stale { rgb(ACCENT_ORANGE).into() } else { rgb(ACCENT_BLUE).into() }
        };
        let mut highlights: Vec<(std::ops::Range<usize>, HighlightStyle)> = Vec::new();
        for (range, stale) in &drawn.spans {
            highlights.push((
                range.clone(),
                HighlightStyle {
                    underline: Some(UnderlineStyle {
                        thickness: px(1.5),
                        color: Some(tint(*stale)),
                        wavy: false,
                    }),
                    ..Default::default()
                },
            ));
        }
        for (range, stale) in &drawn.anchors {
            highlights.push((
                range.clone(),
                HighlightStyle { color: Some(tint(*stale)), ..Default::default() },
            ));
        }
        highlights.sort_by_key(|(range, _)| range.start);
        Some(
            div()
                .w_full()
                .child(StyledText::new(drawn.text).with_highlights(highlights))
                .into_any_element(),
        )
    }

    /// Byte offset of the caret in `field_key`'s input, when that input is focused with no
    /// selection.
    pub(super) fn provenance_caret_location(&self, field_key: &str) -> Option<usize> {
        let field_id = self.active_input?;
        if Self::provenance_field_key(field_id) != Some(field_key) {
            return None;
        }
        let buffer = self.form_buffer(field_id)?;
        if buffer.anchor.is_some_and(|a| a != buffer.cursor) {
            return None;
        }
        Some(
            buffer
                .value
                .char_indices()
                .nth(buffer.cursor)
                .map_or(buffer.value.len(), |(i, _)| i),
        )
    }

    /// Moves an empty anchor without changing the text, then saves the sidecar
    /// (SwiftUI `moveProvenanceSpan`).
    pub(super) fn move_provenance_span(
        &mut self,
        field_key: &str,
        span_id: &str,
        how: AnchorMove,
        cx: &mut Context<Self>,
    ) {
        if self.selected_indices.len() != 1 {
            return;
        }
        let Some(path) = self.primary_photo_path() else {
            return;
        };
        let caret = match how {
            AnchorMove::ToCaret => match self.provenance_caret_location(field_key) {
                Some(caret) => Some(caret),
                None => return,
            },
            AnchorMove::Nudge(_) => None,
        };
        let Some(field_id) = Self::input_field_for_provenance_key(field_key) else {
            return;
        };
        let Some(text) = self.form_buffer(field_id).map(|b| b.value.clone()) else {
            return;
        };
        let Some(prov) = self.variable_provenance_map.get_mut(&path) else {
            return;
        };
        let Some(field) = prov.fields.get_mut(field_key) else {
            return;
        };
        let moved = match (how, caret) {
            (AnchorMove::Nudge(direction), _) => field.nudge_empty_anchor(span_id, direction, &text),
            (AnchorMove::ToCaret, Some(caret)) => field.move_empty_anchor(span_id, caret, &text),
            (AnchorMove::ToCaret, None) => false,
        };
        if !moved {
            return;
        }
        // A remembered caret slot no longer matches the anchors.
        self.provenance_anchors.caret_slot = None;
        let normalized = prov.normalized_for_persistence();
        save_photo_provenance(&path, normalized.as_ref());
        cx.notify();
    }

    /// The form buffer of a field that can hold tracked variables.
    fn form_buffer(&self, field_id: InputFieldId) -> Option<&TextFieldBuffer> {
        let form = &self.form;
        Some(match field_id {
            InputFieldId::Headline => &form.headline,
            InputFieldId::Description => &form.description,
            InputFieldId::ExtendedDescription => &form.extended_description,
            InputFieldId::CreatorJobTitle => &form.creator_job_title,
            InputFieldId::CaptionWriter => &form.caption_writer,
            InputFieldId::Credit => &form.credit,
            InputFieldId::Copyright => &form.copyright,
            InputFieldId::RightsUsageTerms => &form.rights_usage_terms,
            InputFieldId::JobId => &form.job_id,
            InputFieldId::DateCreated => &form.date_created,
            InputFieldId::LocCreatedCity => &form.loc_created_city,
            InputFieldId::LocCreatedSublocation => &form.loc_created_sublocation,
            InputFieldId::LocCreatedState => &form.loc_created_state,
            InputFieldId::LocCreatedCountry => &form.loc_created_country,
            InputFieldId::Event => &form.event,
            InputFieldId::Instructions => &form.instructions,
            InputFieldId::Source => &form.source,
            _ => return None,
        })
    }

    fn input_field_for_provenance_key(field_key: &str) -> Option<InputFieldId> {
        [
            InputFieldId::Headline,
            InputFieldId::Description,
            InputFieldId::ExtendedDescription,
            InputFieldId::CreatorJobTitle,
            InputFieldId::CaptionWriter,
            InputFieldId::Credit,
            InputFieldId::Copyright,
            InputFieldId::RightsUsageTerms,
            InputFieldId::JobId,
            InputFieldId::DateCreated,
            InputFieldId::LocCreatedCity,
            InputFieldId::LocCreatedSublocation,
            InputFieldId::LocCreatedState,
            InputFieldId::LocCreatedCountry,
            InputFieldId::Event,
            InputFieldId::Instructions,
            InputFieldId::Source,
        ]
        .into_iter()
        .find(|id| Self::provenance_field_key(*id) == Some(field_key))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_caret_slot_only_survives_until_the_text_changes() {
        let mut state = ProvenanceAnchorState::new();
        state.note_edit("description", "ab", Some((1, 2)));
        assert_eq!(state.insertion_slot("description", "ab"), Some((1, 2)));
        assert_eq!(state.insertion_slot("headline", "ab"), None);
        assert_eq!(state.insertion_slot("description", "abc"), None);
        state.note_edit("description", "aXb", None);
        assert_eq!(state.insertion_slot("description", "aXb"), None);
    }

    #[test]
    fn arrows_step_across_co_located_anchors_before_moving_the_caret() {
        // Two anchors at the caret: → steps past each, then lets the caret move.
        assert_eq!(step_anchor_slot(0, 2, 1), Some(1));
        assert_eq!(step_anchor_slot(1, 2, 1), Some(2));
        assert_eq!(step_anchor_slot(2, 2, 1), None);
        assert_eq!(step_anchor_slot(2, 2, -1), Some(1));
        assert_eq!(step_anchor_slot(1, 2, -1), Some(0));
        assert_eq!(step_anchor_slot(0, 2, -1), None);
        assert_eq!(step_anchor_slot(0, 0, 1), None);
        assert_eq!(step_anchor_slot(7, 2, -1), Some(1), "a stale slot is clamped first");

        let mut state = ProvenanceAnchorState::new();
        assert_eq!(state.slot_at("description", "ab", 1, 2), 0, "no slot means before them");
        state.set_slot("description", "ab", 1, 2);
        assert_eq!(state.slot_at("description", "ab", 1, 2), 2);
        assert_eq!(state.slot_at("description", "ab", 1, 1), 1);
        assert_eq!(state.slot_at("description", "ab", 2, 2), 0);
        // The stepped slot is the one the next insertion uses.
        assert_eq!(state.insertion_slot("description", "ab"), Some((1, 2)));
        state.set_slot("description", "ab", 1, 0);
        assert_eq!(state.insertion_slot("description", "ab"), None);
    }

    #[test]
    fn anchors_and_the_caret_are_drawn_in_slot_order() {
        use crate::variable_provenance::VariableProvenanceSpan;
        let text = "Kari, Oslo";
        let anchor = |at: usize| VariableProvenanceSpan { location: at, ..Default::default() };
        let live = VariableProvenanceSpan { location: 6, length: 4, rendered_text: "Oslo".into(), ..Default::default() };
        let (a, b) = (anchor(4), anchor(4));
        let spans = [(&a, false), (&b, true), (&live, false)];

        let drawn = inline_provenance(text, &spans, Some((4, 1)));
        assert_eq!(drawn.text, "Kari•▏•, Oslo");
        assert_eq!(drawn.anchors.len(), 2);
        assert_eq!(&drawn.text[drawn.anchors[0].0.clone()], "•");
        assert!(!drawn.anchors[0].1 && drawn.anchors[1].1);
        assert_eq!(&drawn.text[drawn.caret.clone().unwrap()], "▏");
        assert_eq!(&drawn.text[drawn.spans[0].0.clone()], "Oslo");

        // Unfocused: no caret. A live span right after an anchor excludes the marker.
        let c = anchor(6);
        let drawn = inline_provenance(text, &[(&c, false), (&live, false)], None);
        assert_eq!(drawn.text, "Kari, •Oslo");
        assert_eq!(&drawn.text[drawn.spans[0].0.clone()], "Oslo");
        assert_eq!(drawn.caret, None);

        // Spans outside the text or off a character boundary are skipped, never panicking.
        let far = anchor(99);
        let drawn = inline_provenance("blå", &[(&far, false), (&anchor(3), false)], Some((3, 0)));
        assert_eq!(drawn.text, "blå", "offset 3 is inside å");
        assert_eq!(drawn.caret, None);
        let drawn = inline_provenance("blå", &[(&anchor(2), false)], Some((4, 0)));
        assert_eq!(drawn.text, "bl•å▏");
    }

    #[test]
    fn every_tracked_field_has_an_input() {
        for key in [
            "headline", "description", "extended_description", "creator_job_title",
            "caption_writer", "credit", "copyright", "rights_usage_terms", "job_id",
            "date_created", "city", "sublocation", "state", "country", "event",
            "instructions", "source",
        ] {
            assert!(PhotoApp::input_field_for_provenance_key(key).is_some(), "{key}");
        }
    }
}
