//! Empty variable anchors: which side of them typing lands on, and moving them from the
//! provenance panel (SwiftUI `ProvenanceDrawingNSTextView.caretAnchorSlot`,
//! `MetadataViewModel.moveProvenanceSpan`, and the hover card's ←, → and "Move to Caret").

use super::*;

/// Where the next insertion goes among co-located empty anchors. Only kept across a deletion
/// that leaves anchors at the caret, so retyping lands on the same side of them.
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

    fn note_edit(&mut self, field_key: &'static str, new_text: &str, post_delete: Option<(usize, usize)>) {
        self.caret_slot = post_delete.map(|(location, index)| CaretAnchorSlot {
            field_key,
            text: new_text.to_string(),
            location,
            index,
        });
    }
}

/// Help under an empty anchor in the provenance panel. The first sentence is SwiftUI's
/// hover-card text; its second sentence describes dragging and in-text arrow stepping, which
/// this app does not have, so it names the panel buttons instead.
pub(crate) const EMPTY_ANCHOR_HELP: &str = "Will expand here automatically when re-processed with data. \
    Use ← and → to move it, or Move to Caret to place it at the text cursor.";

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
