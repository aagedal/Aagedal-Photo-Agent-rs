//! App glue for the faces core (SwiftUI `FaceRecognitionViewModel` parity): Known People
//! naming after scans, merge suggestions, "?" match doubts, the face review queue, and
//! "Add to Known People" enrollment.
//!
//! Every background result is dropped unless the folder, the face-data revision and the
//! user-edit revision are still the ones it was computed from.

use super::*;
use crate::face_clustering;
use crate::face_doubt::{self, FaceMatchDoubt};
use crate::face_id::{FaceId, GroupId, PersonId};
use crate::face_review::{FaceReview, FaceReviewState, KnownPeopleWrite};
use crate::known_people::{NegativeExample, PersonEmbedding, addition_thumbnail};
use crate::known_people_match::{self as kpm, CuratorCandidate, MatchPerson, MatchPolicy};

/// Delay before re-evaluating match doubts after a face-data change (`updateMatchDoubts`).
const DOUBT_DEBOUNCE: std::time::Duration = std::time::Duration::from_millis(250);

/// Faces-core state for the displayed folder.
#[derive(Default)]
pub(crate) struct FacesCoreState {
    /// Review queue model: doubts, suggestions, undo (see [`crate::face_review`]).
    pub(crate) review: FaceReviewState,
    /// Folder the state belongs to.
    folder: Option<PathBuf>,
    /// Face-data revision the doubts were (or are being) evaluated for.
    doubts_revision: u64,
    doubts_generation: u64,
    kp_generation: u64,
    merge_generation: u64,
    /// A Known People match is running.
    pub(crate) matching_known_people: bool,
    /// The face sample selected in the Known People detail (`EmbeddingGridView`).
    kp_selected_sample: Option<FaceId>,
}

/// Snapshot guard for background work.
#[derive(Clone, PartialEq)]
struct Stamp {
    folder: PathBuf,
    data_revision: u64,
    user_edit_revision: u64,
}

impl PhotoApp {
    fn faces_core_stamp(&self) -> Option<Stamp> {
        Some(Stamp {
            folder: self.current_dir.clone()?,
            data_revision: self.face_db.data_revision,
            user_edit_revision: self.face_db.user_edit_revision,
        })
    }

    /// Called every frame: resets the state on folder change and re-evaluates match doubts
    /// (debounced) when the face data changed.
    pub(super) fn faces_core_tick(&mut self, cx: &mut Context<Self>) {
        self.faces_core.review.display_quality_threshold = self.face_min_quality;
        if self.faces_core.folder != self.current_dir {
            let threshold = self.faces_core.review.display_quality_threshold;
            self.faces_core.review.reset();
            self.faces_core.review.display_quality_threshold = threshold;
            self.faces_core.folder = self.current_dir.clone();
            self.faces_core.doubts_revision = 0;
            self.faces_core.matching_known_people = false;
            self.faces_core.kp_generation += 1;
            self.faces_core.merge_generation += 1;
        }
        if self.current_dir.is_none() || self.faces_core.doubts_revision == self.face_db.data_revision {
            return;
        }
        self.faces_core.doubts_revision = self.face_db.data_revision;
        self.faces_core.review.prune(&self.face_db);
        self.faces_core.doubts_generation += 1;
        let generation = self.faces_core.doubts_generation;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DOUBT_DEBOUNCE).await;
            let Some(Ok((stamp, groups, faces))) = this
                .update(cx, |app, _| {
                    if app.faces_core.doubts_generation != generation {
                        return Err(());
                    }
                    let stamp = app.faces_core_stamp().ok_or(())?;
                    Ok((stamp, app.face_db.clusters.clone(), app.face_db.detections.clone()))
                })
                .ok()
            else {
                return;
            };
            let doubts = cx
                .background_executor()
                .spawn(async move {
                    let refs: Vec<&crate::faces::FaceDetection> = faces.iter().collect();
                    face_doubt::evaluate(&groups, &refs)
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.faces_core.doubts_generation != generation
                    || app.faces_core_stamp().is_none_or(|s| s.folder != stamp.folder || s.data_revision != stamp.data_revision)
                {
                    return;
                }
                if app.faces_core.review.doubts != doubts {
                    app.faces_core.review.doubts = doubts;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// End of a completed scan: refresh merge suggestions and, when enabled, let Known People
    /// name groups (`applyKnownPeopleMatches` + `updateMergeSuggestions`).
    pub(super) fn faces_core_after_scan(&mut self, _total_added: usize, auto_match: bool, cx: &mut Context<Self>) {
        self.update_merge_suggestions(cx);
        if auto_match && !self.known_people.people.is_empty() {
            self.match_folder_against_known_people(cx);
        }
    }

    /// The live sharpness filter (`displayQualityThreshold`), persisted to `faceMinQuality`.
    pub(crate) fn set_face_min_quality(&mut self, value: f32) {
        let value = value.clamp(0.0, face_clustering::defaults::MIN_FACE_QUALITY_MAX);
        if (self.face_min_quality - value).abs() < f32::EPSILON {
            return;
        }
        self.face_min_quality = value;
        self.faces_core.review.display_quality_threshold = value;
        let _ = crate::swift_defaults::shared().set_float(crate::faces::FACE_MIN_QUALITY_KEY, value as f64);
    }

    /// The match doubt for a face (the "?" marker), if any.
    pub(crate) fn face_match_doubt(&self, face_id: FaceId) -> Option<&FaceMatchDoubt> {
        self.faces_core.review.doubts.get(&face_id)
    }

    /// Recompute the merge suggestions off the main thread (`updateMergeSuggestions`).
    pub(crate) fn update_merge_suggestions(&mut self, cx: &mut Context<Self>) {
        let Some(stamp) = self.faces_core_stamp() else {
            return;
        };
        self.faces_core.merge_generation += 1;
        let generation = self.faces_core.merge_generation;
        let threshold = crate::faces::clustering_distance_threshold(self.face_similarity_threshold);
        let snapshot = self.face_db.clone();
        cx.spawn(async move |this, cx| {
            let suggestions = cx
                .background_executor()
                .spawn(async move { face_clustering::compute_merge_suggestions(&snapshot, threshold) })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.faces_core.merge_generation != generation
                    || app.faces_core_stamp().is_none_or(|s| s.folder != stamp.folder || s.data_revision != stamp.data_revision)
                {
                    return;
                }
                app.faces_core.review.merge_suggestions = suggestions;
                app.faces_core.review.prune(&app.face_db);
                cx.notify();
            });
        })
        .detach();
    }

    /// Match unnamed groups against Known People in the background. Known People only labels
    /// groups: the best confident group per person is named, other matches become review
    /// suggestions, nothing is merged. Returns the number of groups being matched.
    pub(crate) fn match_folder_against_known_people(&mut self, cx: &mut Context<Self>) -> usize {
        let Some(stamp) = self.faces_core_stamp() else {
            return 0;
        };
        let inputs = self.faces_core.review.match_inputs(&self.face_db);
        if inputs.is_empty() {
            self.faces_core.review.kp_suggestions.clear();
            return 0;
        }
        let count = inputs.len();
        let people = self.known_people.people.clone();
        let policy = MatchPolicy::current();
        self.faces_core.kp_generation += 1;
        self.faces_core.matching_known_people = true;
        let generation = self.faces_core.kp_generation;
        cx.spawn(async move |this, cx| {
            let matches = cx
                .background_executor()
                .spawn(async move {
                    let people: Vec<MatchPerson> = people.iter().map(MatchPerson::from_known).collect();
                    kpm::best_matches(&inputs, &people, policy)
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.faces_core.kp_generation != generation {
                    return;
                }
                app.faces_core.matching_known_people = false;
                if app.faces_core_stamp().as_ref() != Some(&stamp) {
                    return;
                }
                let mut review = FaceReview::new(&mut app.face_db, &mut app.faces_core.review, &app.known_people);
                let named = review.apply_match_results(&matches);
                let suggested = app.faces_core.review.kp_suggestions.len();
                if named > 0 {
                    app.save_face_db_logged();
                }
                app.status_message = match (named, suggested) {
                    (0, 0) => "No new matches found in Known People".to_string(),
                    (n, 0) => format!("Named {n} face group(s) from Known People"),
                    (0, s) => format!("{s} possible Known People match(es) to review"),
                    (n, s) => format!("Named {n} face group(s) from Known People; {s} more to review"),
                };
                app.log_activity(app.status_message.clone(), false);
                cx.notify();
            });
        })
        .detach();
        count
    }

    /// Save the displayed folder's face data, reporting a refused or failed write (SwiftUI's
    /// Busy or "changed on disk" message) in the status bar and activity log.
    pub(crate) fn save_face_db_logged(&mut self) -> bool {
        self.settle_background_face_save();
        let Some(dir) = self.current_dir.clone() else {
            return false;
        };
        match self.face_db.save(&dir) {
            Ok(()) => true,
            Err(e) => {
                self.status_message = format!("Failed to save face data: {e}");
                self.log_activity(self.status_message.clone(), true);
                false
            }
        }
    }

    /// Merge one batch of scan results into the displayed folder and save. When another app
    /// changed `face_data.json` since it was read, reload it and merge the batch into that
    /// instead, so the scan neither overwrites the other change nor loses its own results.
    pub(crate) fn store_scan_results(
        &mut self,
        dir: &Path,
        results: Vec<crate::faces::ScanPhotoResult>,
        similarity_threshold: f32,
    ) -> usize {
        self.settle_background_face_save();
        let retry = results.clone();
        let added = self.face_db.apply_scan_results(results, similarity_threshold);
        match self.face_db.save(dir) {
            Ok(()) => added,
            Err(e) if crate::face_data_store::is_changed_on_disk(&e) => {
                match crate::faces::persist_scan_results_on_disk(dir, retry, similarity_threshold) {
                    Ok((db, added)) => {
                        self.face_db = db;
                        self.log_activity("Face data changed on disk during the scan; reloaded it", false);
                        added
                    }
                    Err(e) => {
                        self.status_message = format!("Failed to save face data: {e}");
                        self.log_activity(self.status_message.clone(), true);
                        added
                    }
                }
            }
            Err(e) => {
                self.status_message = format!("Failed to save face data: {e}");
                self.log_activity(self.status_message.clone(), true);
                added
            }
        }
    }

    /// Run review actions on the displayed folder, then store "not this person" faces in
    /// Known People and save. Use for every queue answer and Known People face action.
    pub(crate) fn with_face_review<R>(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut FaceReview) -> R) -> R {
        let revision = self.face_db.user_edit_revision;
        let mut review = FaceReview::new(&mut self.face_db, &mut self.faces_core.review, &self.known_people);
        let result = f(&mut review);
        self.apply_known_people_writes();
        if self.face_db.user_edit_revision != revision {
            self.save_face_db_logged();
        }
        cx.notify();
        result
    }

    /// Undo the latest review step (⌘Z while the queue is active). Returns its summary.
    #[allow(dead_code)] // review sidebar (not built yet)
    pub(crate) fn undo_face_review_step(&mut self, cx: &mut Context<Self>) -> Option<String> {
        let scanning = self.is_scanning_faces && self.face_scan_dir == self.current_dir;
        let summary = self.with_face_review(cx, |r| r.undo(scanning))?;
        self.status_message = format!("Undid: {summary}");
        Some(summary)
    }

    /// Backspace/Delete (or the Delete button) with faces selected: "Delete N Face(s)?", then
    /// remove the detections from this folder's face data. Photos are not touched.
    pub(crate) fn confirm_delete_selected_faces(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<FaceId> = self.selected_face_detections.iter().copied().collect();
        if ids.is_empty() {
            return;
        }
        let n = ids.len();
        let title = format!("Delete {n} Face{}?", if n == 1 { "" } else { "s" });
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            &title,
            Some("This permanently removes the selected face detections from this folder's face data. Photos are not deleted."),
            &[gpui::PromptButton::new("Delete"), gpui::PromptButton::cancel("Cancel")],
            cx,
        );
        let folder = self.current_dir.clone();
        cx.spawn_in(window, async move |this, cx| {
            if answer.await.ok() != Some(0) {
                return;
            }
            let _ = this.update_in(cx, |app, window, cx| {
                if app.current_dir != folder {
                    return;
                }
                let deleted = app.face_db.delete_detections(&ids);
                app.selected_face_detections.retain(|f| !ids.contains(f));
                if let Some(cid) = app.expanded_face_cluster {
                    if app.face_db.cluster(cid).is_some() {
                        app.refresh_cluster_avatar(cid, window, cx);
                    } else {
                        app.expanded_face_cluster = None;
                    }
                }
                app.save_face_db_logged();
                app.status_message = format!("Deleted {deleted} face detection(s)");
                cx.notify();
            });
        })
        .detach();
    }

    /// "This Match Is Right" / "These N Matches Are Right".
    pub(crate) fn confirm_face_matches(&mut self, face_ids: &[FaceId], cx: &mut Context<Self>) {
        self.with_face_review(cx, |r| {
            r.db.confirm_matches(face_ids);
        });
    }

    /// "Not <name>" / "These N Are Not <name>" (`rejectFaces`).
    pub(crate) fn reject_faces_from_group(&mut self, face_ids: &[FaceId], group_id: GroupId, cx: &mut Context<Self>) {
        let ids: HashSet<FaceId> = face_ids.iter().copied().collect();
        self.with_face_review(cx, |r| r.reject_faces(&ids, group_id));
    }

    /// Store queued "not this person" faces in (or remove them from) Known People.
    fn apply_known_people_writes(&mut self) {
        let writes = self.faces_core.review.take_known_people_writes();
        if writes.is_empty() {
            return;
        }
        let dir = self.current_dir.clone();
        let mut changed = false;
        for write in writes {
            match write {
                KnownPeopleWrite::RecordNegatives { person_id, examples } => {
                    let negatives: Vec<NegativeExample> = examples
                        .iter()
                        .filter_map(|(example_id, face_id)| {
                            let face = self.face_db.detection(*face_id)?;
                            let thumb = dir
                                .as_deref()
                                .and_then(|d| crate::face_data_store::load_thumbnail(d, *face_id))
                                .and_then(|data| addition_thumbnail(&data, Some(80), 70));
                            NegativeExample::from_face(face, *example_id, thumb)
                        })
                        .collect();
                    changed |= self.known_people.record_negative_examples(person_id, negatives);
                }
                KnownPeopleWrite::ForgetNegatives { person_id, example_ids } => {
                    changed |= self.known_people.remove_negative_examples(person_id, &example_ids);
                }
            }
        }
        if changed {
            self.save_known_people_logged();
        }
    }

    pub(crate) fn save_known_people_logged(&mut self) -> bool {
        if let Some(reason) = self.known_people.read_only_reason() {
            self.status_message = reason.to_string();
            self.log_activity(self.status_message.clone(), true);
            return false;
        }
        match self.known_people.save() {
            Ok(()) => true,
            Err(e) => {
                self.status_message = format!("Failed to save Known People: {e}");
                self.log_activity(self.status_message.clone(), true);
                false
            }
        }
    }

    /// The faces of a group worth adding to a Known People gallery: no doubtful matches or
    /// outliers (unless confirmed), at most a dozen, chosen to differ from the gallery and
    /// from each other (`enrollmentFaces`).
    fn enrollment_faces(&self, group: &crate::faces::FaceCluster, name: &str) -> Vec<FaceId> {
        let review = &self.faces_core.review;
        let faces: Vec<&crate::faces::FaceDetection> = group
            .face_ids
            .iter()
            .filter_map(|id| self.face_db.detection(*id))
            .filter(|f| review.is_visible(f))
            .collect();
        let existing_person = self.known_people.person_by_name(name).or_else(|| {
            review
                .kp_match_by_group
                .get(&group.id)
                .and_then(|(pid, _)| self.known_people.person(*pid))
                .filter(|p| crate::face_review::names_match(&p.name, name))
        });
        let existing = existing_person.map(|p| p.comparable_vectors()).unwrap_or_default();
        let candidates: Vec<CuratorCandidate> = faces
            .iter()
            .filter(|f| !f.embedding.is_empty())
            .map(|f| CuratorCandidate {
                id: f.id,
                vector: f.embedding.clone(),
                quality: f.quality_score,
                is_confirmed: f.confirmed_cluster_id == Some(group.id),
                is_doubtful: review.doubts.contains_key(&f.id),
            })
            .collect();
        let chosen = kpm::select_for_enrollment(
            &candidates,
            &existing,
            kpm::defaults::MAX_NEW_EXAMPLES_PER_ADD,
            kpm::defaults::GALLERY_OUTLIER_DISTANCE,
        );
        if chosen.is_empty() {
            faces.iter().map(|f| f.id).collect()
        } else {
            chosen
        }
    }

    /// `addGroupToKnownPeople`: add the group's chosen faces (with 80 px thumbnails) to the
    /// person with this name, or a new person. Returns `(person, added to existing, samples)`.
    fn enroll_group_in_known_people(&mut self, group_id: GroupId, name: &str) -> Option<(PersonId, bool, usize)> {
        let dir = self.current_dir.clone()?;
        let group = self.face_db.cluster(group_id)?.clone();
        let chosen = self.enrollment_faces(&group, name);
        let mut embeddings = Vec::new();
        let mut thumbnails = HashMap::new();
        for face_id in chosen {
            let Some(face) = self.face_db.detection(face_id) else {
                continue;
            };
            let Some(embedding) = PersonEmbedding::from_face(face) else {
                continue;
            };
            if let Some(jpeg) = crate::face_data_store::load_thumbnail(&dir, face_id)
                .and_then(|data| addition_thumbnail(&data, Some(80), 70))
            {
                thumbnails.insert(embedding.id, jpeg);
            }
            embeddings.push(embedding);
        }
        if embeddings.is_empty() {
            return None;
        }
        let count = embeddings.len();
        let representative = group
            .representative_face_id
            .and_then(|id| crate::face_data_store::load_thumbnail(&dir, id))
            .and_then(|data| addition_thumbnail(&data, None, 85));
        let (person_id, existing) =
            self.known_people
                .add_or_merge_person(name, embeddings, thumbnails, representative)?;
        Some((person_id, existing, count))
    }

    /// "Add to Known People" for one named group.
    pub(crate) fn save_cluster_to_known_people(&mut self, cluster_id: GroupId, cx: &mut Context<Self>) -> bool {
        if let Some(reason) = self.known_people.read_only_reason() {
            self.status_message = reason.to_string();
            cx.notify();
            return false;
        }
        let Some(name) = self
            .face_db
            .cluster(cluster_id)
            .and_then(|c| c.name.as_deref())
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(str::to_string)
        else {
            return false;
        };
        let Some((_, existing, count)) = self.enroll_group_in_known_people(cluster_id, &name) else {
            self.status_message = format!("No usable faces to add for '{name}' (scan with AuraFace first)");
            cx.notify();
            return false;
        };
        if !self.save_known_people_logged() {
            cx.notify();
            return false;
        }
        self.status_message = if existing {
            format!("Added {count} face(s) to '{name}' in Known People")
        } else {
            format!("Saved '{name}' to Known People ({count} face(s))")
        };
        cx.notify();
        true
    }

    /// "Add to Known People" for every named, shown group in the folder.
    pub(crate) fn save_all_named_clusters_to_known_people(&mut self, cx: &mut Context<Self>) -> usize {
        if let Some(reason) = self.known_people.read_only_reason() {
            self.status_message = reason.to_string();
            cx.notify();
            return 0;
        }
        let named: Vec<(GroupId, String)> = self
            .face_db
            .clusters
            .iter()
            .filter(|c| !c.ignored)
            .filter_map(|c| {
                let n = c.name.as_deref()?.trim();
                (!n.is_empty()).then(|| (c.id, n.to_string()))
            })
            .collect();
        let mut saved = 0usize;
        for (gid, name) in named {
            if self.enroll_group_in_known_people(gid, &name).is_some() {
                saved += 1;
            }
        }
        if saved > 0 && self.save_known_people_logged() {
            self.status_message = format!("Saved {saved} named person(s) to Known People");
        }
        cx.notify();
        saved
    }

    // ── Known People detail: face samples and "not this person" faces ──────────────────────

    /// SwiftUI `EmbeddingGridView` + `NegativeExamplesGridView` for one person.
    pub(super) fn render_known_person_galleries(
        &self,
        person: &crate::known_people::KnownPerson,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let pid = person.id;
        let name = person.name.clone();
        let outliers = kpm::outlier_embedding_ids(person, kpm::defaults::GALLERY_OUTLIER_DISTANCE);
        let selected = self
            .faces_core
            .kp_selected_sample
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
                            .child("Face Samples"),
                    )
                    .child(div().text_xs().text_color(rgb(TEXT_MUTED)).child(sample_count.to_string())),
            )
            .when(!outliers.is_empty(), |col| {
                col.child(
                    div()
                        .id("kp-outlier-note")
                        .text_xs()
                        .text_color(rgb(0xf59e0b))
                        .tooltip(make_tooltip(
                            "These samples don't look like the rest of this person's samples. A wrong sample makes strangers more likely to be matched to this person, so delete it if it's someone else.",
                        ))
                        .child(if outliers.len() == 1 {
                            "⚠ 1 sample may be someone else. Check the marked face.".to_string()
                        } else {
                            format!("⚠ {} samples may be someone else. Check the marked faces.", outliers.len())
                        }),
                )
            })
            .child(div().flex().flex_wrap().gap(px(6.0)).children(person.embeddings.iter().map(|e| {
                let eid = e.id;
                let is_sel = self.faces_core.kp_selected_sample == Some(eid);
                let is_rep = person.representative_thumbnail_id == Some(eid);
                let is_outlier = outliers.contains(&eid);
                let thumb = self.known_people.embedding_thumbnail_path(eid).filter(|p| p.exists());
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
                    .tooltip(make_tooltip("Show details for this face sample"))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.faces_core.kp_selected_sample =
                            if app.faces_core.kp_selected_sample == Some(eid) { None } else { Some(eid) };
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
                    .format("%e %b %Y %H:%M")
                    .to_string();
                let mode = match e.recognition_mode.as_deref() {
                    Some("vision") | None => "Vision",
                    Some(_) => "Face + Clothing",
                };
                let delete_message = match &source {
                    Some(s) => format!("This will remove the face sample from {s}. This cannot be undone."),
                    None => "This will remove this face sample. This cannot be undone.".to_string(),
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
                        .border_color(rgb(BORDER_SUBTLE))
                        .when(is_outlier, |c| {
                            c.child(div().text_xs().text_color(rgb(0xf59e0b)).child(format!(
                                "This sample doesn't look like the rest. If it's someone else, delete it, so strangers aren't matched to {name}."
                            )))
                        })
                        .when_some(source, |c, s| c.child(row("Source", s)))
                        .child(row("Added", added))
                        .child(row("Scan mode", mode.to_string()))
                        .child(row("Stored data", "Face only".to_string()))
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
                                                move |app, _, _, cx| {
                                                    if app.known_people.set_representative(pid, eid) {
                                                        app.save_known_people_logged();
                                                    }
                                                    cx.notify();
                                                },
                                            ))
                                        })
                                        .child("☆ Set as Key Face"),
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
                                            "Cannot delete the last sample"
                                        } else {
                                            "Delete this face sample"
                                        }))
                                        .when(sample_count > 1, |b| {
                                            b.cursor_pointer().on_click(cx.listener(move |_, _, window, cx| {
                                                let answer = window.prompt(
                                                    gpui::PromptLevel::Warning,
                                                    "Delete Face Sample?",
                                                    Some(&delete_message),
                                                    &[gpui::PromptButton::new("Delete"), gpui::PromptButton::cancel("Cancel")],
                                                    cx,
                                                );
                                                cx.spawn(async move |this, cx| {
                                                    if answer.await.ok() == Some(0) {
                                                        let _ = this.update(cx, |app, cx| {
                                                            if app.known_people.remove_embedding(pid, eid) {
                                                                app.save_known_people_logged();
                                                            }
                                                            app.faces_core.kp_selected_sample = None;
                                                            cx.notify();
                                                        });
                                                    }
                                                })
                                                .detach();
                                            }))
                                        })
                                        .child("Delete"),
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
                                .child(format!("Not {name}")),
                        )
                        .child(
                            div()
                                .id("kp-neg-remove-all")
                                .text_xs()
                                .text_color(rgb(0x93c5fd))
                                .cursor_pointer()
                                .tooltip(make_tooltip("Forget every face listed here"))
                                .on_click(cx.listener(move |_, _, window, cx| {
                                    let ids = all_ids.clone();
                                    let answer = window.prompt(
                                        gpui::PromptLevel::Warning,
                                        &format!("Forget all {count} faces marked as not {name_for_prompt}?"),
                                        Some(&format!(
                                            "Look-alikes may then be named {name_for_prompt} automatically again."
                                        )),
                                        &[gpui::PromptButton::new("Remove All"), gpui::PromptButton::cancel("Cancel")],
                                        cx,
                                    );
                                    cx.spawn(async move |this, cx| {
                                        if answer.await.ok() == Some(0) {
                                            let _ = this.update(cx, |app, cx| {
                                                if app.known_people.remove_negative_examples(pid, &ids) {
                                                    app.save_known_people_logged();
                                                }
                                                cx.notify();
                                            });
                                        }
                                    })
                                    .detach();
                                }))
                                .child("Remove All"),
                        ),
                )
                .child(div().text_xs().text_color(rgb(TEXT_MUTED)).child(format!(
                    "Faces you said are someone else. Faces that look more like these than like {name}'s samples aren't named {name} automatically."
                )))
                .child(div().flex().flex_wrap().gap(px(6.0)).children(negatives.into_iter().map(|n| {
                    let nid = n.id;
                    let added = crate::swift_codec::apple_to_chrono_local(n.added_at)
                        .format("%e %b %Y %H:%M")
                        .to_string();
                    let help = match &n.source_description {
                        Some(s) => format!("{s}, marked {added}"),
                        None => format!("Marked {added}"),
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
                                .tooltip(make_tooltip("Forget this face"))
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    cx.stop_propagation();
                                    if app.known_people.remove_negative_examples(pid, &HashSet::from([nid])) {
                                        app.save_known_people_logged();
                                    }
                                    cx.notify();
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
