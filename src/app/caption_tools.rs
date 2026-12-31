//! Metadata-panel speed tools ported from SwiftUI 3d72cbcf / c143b45c / e6e0d308: the `@`
//! person sources (faces, `@lr`, everyone, folder slots), adding people with their Person
//! Names activation, and the shared state for later caption tools.

use super::*;
use crate::caption_names::CaptionNameListStyle;
use crate::caption_people::{self, CaptionConfirmedPerson, DisplayCorrection};
use crate::face_id::GroupId;
use crate::jersey_data::{
    FolderJerseyData, JerseyFace, JerseyGroup, NumberDetection, VisionRect, file_name_key, file_name_of_url,
};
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
    pub(super) fn active_person_mention_query(&self) -> Option<String> {
        self.active_inline_mention_query_for_input()
            .filter(|(_, q)| q.kind == InlineMentionTriggerKind::Person)
            .map(|(_, q)| q.query)
    }

    /// Confirmed people in the selected photo, left to right (SwiftUI
    /// `CaptionConfirmedPersonOrdering`): named faces and confirmed jersey numbers. Empty with
    /// more than one photo selected (ContentView:6457 passes them for a single selection only).
    pub(super) fn confirmed_caption_people(&self) -> Vec<CaptionConfirmedPerson> {
        if self.selected_indices.len() > 1 {
            return Vec::new();
        }
        let Some(entry) = self.primary_index.and_then(|i| self.photos.get(i)) else {
            return Vec::new();
        };
        let Some(dir) = self.current_dir.as_deref() else {
            return Vec::new();
        };
        let key = file_name_key(&entry.path);
        let nfc = |name: &str| crate::swift_url::normalize(name, crate::swift_url::Form::Nfc);
        let mut data = FolderJerseyData::empty(dir);
        let mut group_ids: HashSet<GroupId> = HashSet::new();
        for det in self.face_db.detections.iter().filter(|d| nfc(&d.photo_name) == key) {
            let b = det.bbox;
            let has_group = !det.cluster_id.is_nil();
            if has_group {
                group_ids.insert(det.cluster_id);
            }
            data.faces.push(JerseyFace {
                id: det.id.to_string(),
                file_name: key.clone(),
                face_rect: VisionRect::from_top_left(b.x as f64, b.y as f64, b.w as f64, b.h as f64),
                group_id: has_group.then(|| det.cluster_id.to_string()),
                jersey: Default::default(),
                decisions: Default::default(),
            });
        }
        data.groups = self
            .face_db
            .clusters
            .iter()
            .filter(|c| group_ids.contains(&c.id))
            .map(|c| JerseyGroup {
                id: c.id.to_string(),
                name: c.name.clone(),
                excluded_from_person_shown: c.ignored,
                ..Default::default()
            })
            .collect();
        let on_photo = |url: &str| file_name_of_url(url) == key;
        data.number_detections = match self.jersey_review_session() {
            Some(session) => session
                .data
                .number_detections
                .iter()
                .filter(|d| on_photo(&d.image_url))
                .cloned()
                .collect(),
            None => self
                .face_db
                .swift
                .number_detections
                .iter()
                .flatten()
                .filter(|v| v.get("imageURL").and_then(|u| u.as_str()).is_some_and(on_photo))
                .filter_map(|v| serde_json::from_value::<NumberDetection>(v.clone()).ok())
                .collect(),
        };
        // Face overlays are drawn in the detection frame today, so ordering uses it too.
        caption_people::confirmed_people(&data, &key, DisplayCorrection::Up)
    }

    /// Confirmed people in the selected photo, left to right, for `@f1…`, `@lr` and `@all`.
    pub(super) fn confirmed_people_for_mentions(&self) -> Vec<ConfirmedMentionPerson> {
        self.confirmed_caption_people()
            .into_iter()
            .map(|p| ConfirmedMentionPerson { name: p.name, located_by_number: p.located_by_number })
            .collect()
    }

    /// The folder priority list as numbered slots with roster codes and staff rows (SwiftUI
    /// `FolderPrioritizedSlot`).
    pub(super) fn prioritized_folder_slots(&self) -> Vec<MentionSlot> {
        self.folder_slot_entries().into_iter().map(|entry| entry.slot).collect()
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
