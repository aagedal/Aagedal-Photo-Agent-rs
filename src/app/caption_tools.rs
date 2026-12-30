//! Metadata-panel speed tools ported from SwiftUI 3d72cbcf / c143b45c / e6e0d308: the `@`
//! person sources (faces, `@lr`, everyone, folder slots), adding people with their Person
//! Names activation, and the shared state for later caption tools.

use super::*;
use crate::caption_names::CaptionNameListStyle;
use crate::inline_mentions::{
    ConfirmedMentionPerson, InlineMentionCandidate, MentionSlot, PersonMentionSources,
    person_mention_candidates,
};

impl PhotoApp {
    /// Fields with inline `@person` / `#keyword` suggestions (Headline since 3d72cbcf).
    pub(super) fn is_inline_mention_field(field_id: InputFieldId) -> bool {
        matches!(
            field_id,
            InputFieldId::Headline | InputFieldId::Description | InputFieldId::ExtendedDescription
        )
    }

    /// The person `@` query being typed in a mention field, published for the Person Shown
    /// priority strip (SwiftUI `activePersonMentionQuery`, MP:190). `Some("")` on a bare `@`.
    #[allow(dead_code)] // Read by the priority strip.
    pub(super) fn active_person_mention_query(&self) -> Option<String> {
        self.active_inline_mention_query_for_input()
            .filter(|(_, q)| q.kind == InlineMentionTriggerKind::Person)
            .map(|(_, q)| q.query)
    }

    /// Confirmed people in the selected photo, left to right, for `@f1…`, `@lr` and `@all`.
    ///
    /// Extension point for work item M4: fill this from named faces and confirmed jersey
    /// numbers (orientation-aware, single selection only, ContentView:6457). Until then the
    /// everyone row is built from Person Shown alone.
    pub(super) fn confirmed_people_for_mentions(&self) -> Vec<ConfirmedMentionPerson> {
        Vec::new()
    }

    /// The folder priority list as numbered slots: Mission people, then roster players
    /// (`@1`, `@2`, …). Extension point for work item M7, which adds roster tag codes
    /// (`vg7`, `h7`), staff rows and the `N · tag` badge.
    pub(super) fn prioritized_folder_slots(&self) -> Vec<MentionSlot> {
        self.prioritized_folder_people()
            .into_iter()
            .enumerate()
            .map(|(i, (person, source))| MentionSlot::numbered(i + 1, person.name, source))
            .collect()
    }

    /// Every `@` person candidate for the selected photo, in SwiftUI's source order.
    pub(super) fn person_mention_candidates(&self) -> Vec<InlineMentionCandidate> {
        let titles = self.person_titles_map();
        let confirmed = self.confirmed_people_for_mentions();
        let slots = self.prioritized_folder_slots();
        let person_names = self
            .structured_person_shown
            .flatten()
            .into_iter()
            .filter(|entry| !entry.non_exportable)
            .map(|entry| {
                let mut c =
                    InlineMentionCandidate::person(entry.name.clone(), entry.title.clone(), 3, "Person Names", 0);
                c.synonyms = entry.synonyms.clone();
                c.related_keywords = entry.related_keywords.clone();
                if !entry.path.is_empty() {
                    c.context_path = Some(entry.path.join(" › "));
                    c.category_keywords = entry.path.clone();
                }
                c
            })
            .collect();
        let known: Vec<String> = self
            .known_people
            .people
            .iter()
            .map(|k| k.name.clone())
            .collect();
        let (_, folder_people) = self.folder_autocomplete_lists();
        let style = CaptionNameListStyle::current();
        person_mention_candidates(PersonMentionSources {
            confirmed_people: &confirmed,
            person_shown: &self.form.person_shown,
            folder_slots: &slots,
            person_names,
            quick_list: &[],
            known_people: &known,
            folder_people: &folder_people,
            titles: &titles,
            style: &style,
        })
    }

    /// Adds `name` to Person Shown, expanding its Person Names activation (synonym values,
    /// related keywords, and category keywords when that option is on). Returns whether
    /// anything was added.
    pub(super) fn add_person_with_activation(&mut self, name: &str) -> bool {
        let Some(act) = self.structured_person_shown.activation_for_name(name) else {
            return self.form.add_person_in_form(name);
        };
        let mut added = false;
        for v in &act.values {
            added |= self.form.add_person_in_form(v);
        }
        for rk in &act.related_keywords {
            self.form.add_keyword_in_form(rk);
        }
        if self.structured_person_shown_categories_as_keywords {
            for ck in &act.category_keywords {
                self.form.add_keyword_in_form(ck);
            }
        }
        added
    }
}
