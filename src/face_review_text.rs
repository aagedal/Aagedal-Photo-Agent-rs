//! The face review queue's words, from SwiftUI `FaceReviewRow` and `FaceReviewSidebar`:
//! each question's title and explanation, the answer buttons and their help, the name field's
//! prompts, and the queue's header and empty texts. UI-free, so the wording is tested.

use crate::face_doubt::FaceMatchDoubt;
use crate::face_id::GroupId;
use crate::face_review::{AlternativeTarget, FaceReviewItem, FaceReviewKind, FaceReviewNaming, ReviewAlternative};

/// `String.capitalizedFirst`.
pub fn capitalized_first(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// "Kari", "Kari or Per", "Kari, Per or Ola".
pub fn list(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} or {last}", rest.join(", ")),
    }
}

/// `ReviewQueueFilterBadge.questions`: "1 question is", "3 questions are".
pub fn questions(count: usize) -> String {
    if count == 1 {
        "1 question is".to_string()
    } else {
        format!("{count} questions are")
    }
}

/// The filter badge's help, with what the filters hide.
pub fn filter_badge_help(hidden_by_filter: usize) -> String {
    let mut help = "Only photos the browser's filters show are reviewed.".to_string();
    if hidden_by_filter > 0 {
        help.push_str(&format!(" {} about other photos.", questions(hidden_by_filter)));
    }
    help
}

/// The empty queue's text.
pub fn empty_text(hidden_by_filter: usize) -> String {
    if hidden_by_filter > 0 {
        format!(
            "Nothing to review in the photos the browser's filters show. {} about other photos.",
            questions(hidden_by_filter)
        )
    } else {
        "Nothing left to review.".to_string()
    }
}

/// A group's name for a question, or "this unnamed group".
fn group_name(name_of: &dyn Fn(GroupId) -> Option<String>, group: GroupId) -> String {
    name_of(group).unwrap_or_else(|| "this unnamed group".to_string())
}

/// The question (`FaceReviewRow.title`).
pub fn title(item: &FaceReviewItem, name_of: &dyn Fn(GroupId) -> Option<String>) -> String {
    match &item.kind {
        FaceReviewKind::AutoNamed { name, .. } => format!("Is this {name}?"),
        FaceReviewKind::KnownPerson(s) => format!("Is this {}?", s.person_name),
        FaceReviewKind::PossibleMerge { other_group_id, .. } => match name_of(*other_group_id) {
            Some(name) => format!("Is this also {name}?"),
            None => "Same person?".to_string(),
        },
        FaceReviewKind::UncertainFace { group_id, doubt, .. } => match doubt {
            FaceMatchDoubt::WeakResemblance => {
                format!("Does this face belong in {}?", group_name(name_of, *group_id))
            }
            FaceMatchDoubt::CloserTo { name, .. } => {
                format!("{} or {name}?", capitalized_first(&group_name(name_of, *group_id)))
            }
            FaceMatchDoubt::CouldBe(c) => match c.as_slice() {
                [a, b, ..] => format!("{} or {}?", a.name, b.name),
                [a] => format!("Is this {}?", a.name),
                [] => "Is this someone you know?".to_string(),
            },
        },
    }
}

/// The line under the question (`FaceReviewRow.explanation`).
pub fn explanation(item: &FaceReviewItem) -> String {
    match &item.kind {
        FaceReviewKind::AutoNamed { .. } => {
            "Named automatically from Known People. Confirm it, or say no and the name is removed.".to_string()
        }
        FaceReviewKind::KnownPerson(s) => {
            let mut text = if s.target_group_id.is_none() {
                format!(
                    "Looks like this person in Known People ({} of {} faces agree).",
                    s.matched_face_count, s.sampled_face_count
                )
            } else {
                "Looks like this person in Known People, who already has a group here. Yes merges the groups."
                    .to_string()
            };
            if !s.alternatives.is_empty() {
                let names: Vec<String> = s.alternatives.iter().map(|a| a.person_name.clone()).collect();
                text.push_str(&format!(" Could also be {}.", list(&names)));
            }
            text
        }
        FaceReviewKind::PossibleMerge { .. } => {
            "These groups look alike, but not enough to group them automatically.".to_string()
        }
        FaceReviewKind::UncertainFace { doubt, .. } => match doubt {
            FaceMatchDoubt::WeakResemblance => "This face only loosely resembles the others in the group.",
            FaceMatchDoubt::CloserTo { .. } => {
                "This face looks more like another named person than the group it is in."
            }
            FaceMatchDoubt::CouldBe(_) => "This face was left unmatched, but it looks like a named person.",
        }
        .to_string(),
    }
}

/// The prominent Yes button.
pub fn accept_label(item: &FaceReviewItem) -> String {
    match &item.kind {
        FaceReviewKind::AutoNamed { .. } => "Yes".to_string(),
        FaceReviewKind::KnownPerson(s) => if s.target_group_id.is_none() {
            "Yes, name it"
        } else {
            "Yes, merge"
        }
        .to_string(),
        FaceReviewKind::PossibleMerge { .. } => "Yes, merge".to_string(),
        FaceReviewKind::UncertainFace { doubt, .. } => match doubt {
            FaceMatchDoubt::CouldBe(c) => c.first().map(|c| c.name.clone()).unwrap_or_else(|| "Yes".to_string()),
            FaceMatchDoubt::CloserTo { .. } => "Keep here".to_string(),
            FaceMatchDoubt::WeakResemblance => "Belongs here".to_string(),
        },
    }
}

/// The ⌫ answer's button.
pub fn decline_label(item: &FaceReviewItem) -> &'static str {
    match &item.kind {
        FaceReviewKind::PossibleMerge { .. } => "Different people",
        FaceReviewKind::UncertainFace { .. } => "New person",
        FaceReviewKind::AutoNamed { .. } | FaceReviewKind::KnownPerson(_) => "Someone else",
    }
}

fn is_could_be(item: &FaceReviewItem) -> bool {
    matches!(
        item.kind,
        FaceReviewKind::UncertainFace {
            doubt: FaceMatchDoubt::CouldBe(_),
            ..
        }
    )
}

/// The U answer's button (faces only).
pub fn unmatched_label(item: &FaceReviewItem) -> &'static str {
    if is_could_be(item) {
        "Leave unmatched"
    } else {
        "Unmatched"
    }
}

pub fn decline_help(item: &FaceReviewItem) -> &'static str {
    match &item.kind {
        FaceReviewKind::UncertainFace { .. } => {
            "Put the face in a new group of its own, to name later. It won't be offered to these people again."
        }
        FaceReviewKind::AutoNamed { .. } => "Remove the name. This person won't be matched to this group again.",
        FaceReviewKind::KnownPerson(_) => "Keep the group unnamed. This person won't be suggested for it again.",
        FaceReviewKind::PossibleMerge { .. } => "Keep the groups apart. They won't be suggested together again.",
    }
}

pub fn unmatched_help(item: &FaceReviewItem) -> &'static str {
    if is_could_be(item) {
        "Leave the face unmatched. It won't be suggested for these people again."
    } else {
        "Move the face to Unmatched. It won't be put back in this group."
    }
}

/// Keys 2 and 3: "Move to Kari" for a face closer to someone else, else the name.
pub fn alternative_label(item: &FaceReviewItem, alternative: &ReviewAlternative) -> String {
    if matches!(
        item.kind,
        FaceReviewKind::UncertainFace {
            doubt: FaceMatchDoubt::CloserTo { .. },
            ..
        }
    ) {
        format!("Move to {}", alternative.name)
    } else {
        alternative.name.clone()
    }
}

pub fn alternative_help(alternative: &ReviewAlternative) -> String {
    match &alternative.target {
        AlternativeTarget::Group(_) => format!("Move the face to {}.", alternative.name),
        AlternativeTarget::KnownPerson(other) if other.target_group_id.is_none() => {
            format!("Name the group {}.", alternative.name)
        }
        AlternativeTarget::KnownPerson(_) => {
            format!("{} already has a group here. This merges the groups.", alternative.name)
        }
    }
}

pub fn naming_prompt(naming: FaceReviewNaming) -> &'static str {
    match naming {
        FaceReviewNaming::NameGroup => "Keep the face here and name the group:",
        FaceReviewNaming::MergeAndName => "Merge the groups and name the person:",
        FaceReviewNaming::NameFace => "Who is this?",
        FaceReviewNaming::OtherName => "Who is this instead?",
    }
}

pub fn naming_label(naming: FaceReviewNaming) -> &'static str {
    match naming {
        FaceReviewNaming::NameGroup => "Name it…",
        FaceReviewNaming::MergeAndName => "Merge and name…",
        FaceReviewNaming::NameFace => "Name…",
        FaceReviewNaming::OtherName => "Other name…",
    }
}

pub fn naming_help(naming: FaceReviewNaming) -> &'static str {
    match naming {
        FaceReviewNaming::NameGroup => "Keep the face in this group and type the group's name.",
        FaceReviewNaming::MergeAndName => "Merge the groups and type the person's name.",
        FaceReviewNaming::NameFace => {
            "Type who this is. A name another group has moves the face there; a new name gets a group of its own."
        }
        FaceReviewNaming::OtherName => "Type who this is instead. A name another group has merges this group into it.",
    }
}

/// The name field's Return hint.
pub fn naming_commit_hint(naming: FaceReviewNaming) -> &'static str {
    if naming == FaceReviewNaming::MergeAndName {
        "merge and name"
    } else {
        "name"
    }
}

/// What a Yes does to the group the question points at, shown on its card in the grid
/// (`FaceReviewSidebar.reviewTarget(for:)`).
pub fn target_note(item: &FaceReviewItem) -> String {
    match &item.kind {
        FaceReviewKind::UncertainFace {
            doubt: FaceMatchDoubt::CouldBe(_),
            ..
        } => "+ this face".to_string(),
        FaceReviewKind::UncertainFace { .. } => "keeps this face".to_string(),
        FaceReviewKind::AutoNamed { name, .. } => format!("✓ {name}"),
        FaceReviewKind::KnownPerson(s) if s.target_group_id.is_none() => format!("→ {}", s.person_name),
        FaceReviewKind::KnownPerson(_) | FaceReviewKind::PossibleMerge { .. } => "+ merges a group".to_string(),
    }
}

/// The comparison strip's label for the group a Yes merges into.
pub fn in_this_folder(name: &str) -> String {
    format!("{} in this folder", capitalized_first(name))
}

/// The group name for a strip label: the name, or "This unnamed group".
pub fn strip_label(name_of: &dyn Fn(GroupId) -> Option<String>, group: GroupId) -> String {
    capitalized_first(&group_name(name_of, group))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::face_doubt::DoubtCandidate;
    use crate::face_id::FaceId;
    use crate::known_people_match::{KnownPersonSuggestion, SuggestionAlternative};

    fn gid(n: u128) -> GroupId {
        FaceId(uuid::Uuid::from_u128(n))
    }

    fn names(g: GroupId) -> Option<String> {
        (g == gid(1)).then(|| "Kari".to_string())
    }

    fn suggestion(target: Option<GroupId>, alternatives: &[&str]) -> KnownPersonSuggestion {
        KnownPersonSuggestion {
            group_id: gid(2),
            person_id: gid(10),
            person_name: "Ola".to_string(),
            confidence: 0.9,
            sampled_face_count: 5,
            matched_face_count: 4,
            target_group_id: target,
            alternatives: alternatives
                .iter()
                .enumerate()
                .map(|(i, n)| SuggestionAlternative {
                    person_id: gid(20 + i as u128),
                    person_name: n.to_string(),
                    confidence: 0.5,
                    target_group_id: None,
                })
                .collect(),
        }
    }

    #[test]
    fn target_notes_say_what_a_yes_does() {
        let face = |doubt| {
            FaceReviewItem::new(FaceReviewKind::UncertainFace {
                face_id: gid(5),
                group_id: gid(2),
                doubt,
            })
        };
        assert_eq!(target_note(&face(FaceMatchDoubt::WeakResemblance)), "keeps this face");
        assert_eq!(
            target_note(&face(FaceMatchDoubt::CouldBe(vec![DoubtCandidate {
                name: "Kari".into(),
                group_id: gid(1)
            }]))),
            "+ this face"
        );
        let named = FaceReviewItem::new(FaceReviewKind::AutoNamed {
            group_id: gid(2),
            name: "Ola".into(),
        });
        assert_eq!(target_note(&named), "✓ Ola");
        assert_eq!(
            target_note(&FaceReviewItem::new(FaceReviewKind::KnownPerson(suggestion(None, &[])))),
            "→ Ola"
        );
        assert_eq!(
            target_note(&FaceReviewItem::new(FaceReviewKind::KnownPerson(suggestion(
                Some(gid(1)),
                &[]
            )))),
            "+ merges a group"
        );
        let merge = FaceReviewItem::new(FaceReviewKind::PossibleMerge {
            group_id: gid(2),
            other_group_id: gid(1),
            similarity: 0.8,
        });
        assert_eq!(target_note(&merge), "+ merges a group");
    }

    #[test]
    fn titles_follow_the_question() {
        let weak = FaceReviewItem::new(FaceReviewKind::UncertainFace {
            face_id: gid(5),
            group_id: gid(2),
            doubt: FaceMatchDoubt::WeakResemblance,
        });
        assert_eq!(title(&weak, &names), "Does this face belong in this unnamed group?");
        let closer = FaceReviewItem::new(FaceReviewKind::UncertainFace {
            face_id: gid(5),
            group_id: gid(2),
            doubt: FaceMatchDoubt::CloserTo {
                name: "Per".into(),
                group_id: gid(3),
            },
        });
        assert_eq!(title(&closer, &names), "This unnamed group or Per?");
        assert_eq!(accept_label(&closer), "Keep here");
        let alt = &closer.alternatives()[0];
        assert_eq!(alternative_label(&closer, alt), "Move to Per");
        assert_eq!(alternative_help(alt), "Move the face to Per.");
        let could = FaceReviewItem::new(FaceReviewKind::UncertainFace {
            face_id: gid(5),
            group_id: gid(2),
            doubt: FaceMatchDoubt::CouldBe(vec![
                DoubtCandidate {
                    name: "Kari".into(),
                    group_id: gid(1),
                },
                DoubtCandidate {
                    name: "Per".into(),
                    group_id: gid(3),
                },
            ]),
        });
        assert_eq!(title(&could, &names), "Kari or Per?");
        assert_eq!(accept_label(&could), "Kari");
        assert_eq!(unmatched_label(&could), "Leave unmatched");
        assert_eq!(decline_label(&could), "New person");
        let merge = FaceReviewItem::new(FaceReviewKind::PossibleMerge {
            group_id: gid(2),
            other_group_id: gid(1),
            similarity: 0.7,
        });
        assert_eq!(title(&merge, &names), "Is this also Kari?");
        assert_eq!(decline_label(&merge), "Different people");
    }

    #[test]
    fn known_person_explanations_count_faces_and_list_others() {
        let item = FaceReviewItem::new(FaceReviewKind::KnownPerson(suggestion(None, &["Kari", "Per", "Ola B"])));
        assert_eq!(title(&item, &names), "Is this Ola?");
        assert_eq!(
            explanation(&item),
            "Looks like this person in Known People (4 of 5 faces agree). Could also be Kari, Per or Ola B."
        );
        assert_eq!(accept_label(&item), "Yes, name it");
        assert_eq!(alternative_help(&item.alternatives()[0]), "Name the group Kari.");
        let merging = FaceReviewItem::new(FaceReviewKind::KnownPerson(suggestion(Some(gid(1)), &[])));
        assert_eq!(
            explanation(&merging),
            "Looks like this person in Known People, who already has a group here. Yes merges the groups."
        );
        assert_eq!(accept_label(&merging), "Yes, merge");
    }

    #[test]
    fn queue_texts() {
        assert_eq!(questions(1), "1 question is");
        assert_eq!(questions(3), "3 questions are");
        assert_eq!(empty_text(0), "Nothing left to review.");
        assert_eq!(
            empty_text(2),
            "Nothing to review in the photos the browser's filters show. 2 questions are about other photos."
        );
        assert_eq!(
            filter_badge_help(1),
            "Only photos the browser's filters show are reviewed. 1 question is about other photos."
        );
        assert_eq!(capitalized_first("this unnamed group"), "This unnamed group");
        assert_eq!(in_this_folder("kari"), "Kari in this folder");
    }
}
