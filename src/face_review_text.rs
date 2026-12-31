//! The face review queue's words, from SwiftUI `FaceReviewRow` and `FaceReviewSidebar`:
//! each question's title and explanation, the answer buttons and their help, the name field's
//! prompts, and the queue's header and empty texts. UI-free, so the wording is tested. Every
//! string is SwiftUI's localization key (`String(localized:)`), translated through `tr!`.

use crate::face_doubt::FaceMatchDoubt;
use crate::face_id::GroupId;
use crate::face_review::{AlternativeTarget, FaceReviewItem, FaceReviewKind, FaceReviewNaming, ReviewAlternative};
use crate::face_review_jersey::{JerseyHint, JerseyHintSource};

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
        [rest @ .., last] => tr!("%@ or %@", rest.join(", "), last),
    }
}

/// `ReviewQueueFilterBadge.questionsAboutOtherPhotos`: "1 question is about other photos.",
/// "3 questions are about other photos."
pub fn questions_about_other_photos(count: usize) -> String {
    if count == 1 {
        tr!("1 question is about other photos.").to_string()
    } else {
        tr!("%lld questions are about other photos.", count)
    }
}

/// The filter badge's help, with what the filters hide.
pub fn filter_badge_help(hidden_by_filter: usize) -> String {
    let mut help = tr!("Only photos the browser's filters show are reviewed.").to_string();
    if hidden_by_filter > 0 {
        help.push(' ');
        help.push_str(&questions_about_other_photos(hidden_by_filter));
    }
    help
}

/// The empty queue's text.
pub fn empty_text(hidden_by_filter: usize) -> String {
    if hidden_by_filter > 0 {
        tr!(
            "Nothing to review in the photos the browser's filters show. %@",
            questions_about_other_photos(hidden_by_filter)
        )
    } else {
        tr!("Nothing left to review.").to_string()
    }
}

/// A group's name for a question, or "this unnamed group".
fn group_name(name_of: &dyn Fn(GroupId) -> Option<String>, group: GroupId) -> String {
    name_of(group).unwrap_or_else(|| tr!("this unnamed group").to_string())
}

/// The question (`FaceReviewRow.title`).
pub fn title(item: &FaceReviewItem, name_of: &dyn Fn(GroupId) -> Option<String>) -> String {
    match &item.kind {
        FaceReviewKind::AutoNamed { name, .. } => tr!("Is this %@?", name),
        FaceReviewKind::KnownPerson(s) => tr!("Is this %@?", s.person_name),
        FaceReviewKind::PossibleMerge { other_group_id, .. } => match name_of(*other_group_id) {
            Some(name) => tr!("Is this also %@?", name),
            None => tr!("Same person?").to_string(),
        },
        FaceReviewKind::UncertainFace { group_id, doubt, .. } => match doubt {
            FaceMatchDoubt::WeakResemblance => tr!("Does this face belong in %@?", group_name(name_of, *group_id)),
            FaceMatchDoubt::CloserTo { name, .. } => {
                tr!("%@ or %@?", capitalized_first(&group_name(name_of, *group_id)), name)
            }
            FaceMatchDoubt::CouldBe(c) => match c.as_slice() {
                [a, b, ..] => tr!("%@ or %@?", a.name, b.name),
                [a] => tr!("Is this %@?", a.name),
                [] => tr!("Is this someone you know?").to_string(),
            },
        },
    }
}

/// Why the question is asked (`FaceReviewRow.whyAsked`).
pub fn why_asked(item: &FaceReviewItem) -> String {
    match &item.kind {
        FaceReviewKind::AutoNamed { .. } => {
            tr!("Named automatically from Known People. Confirm it, or say no and the name is removed.").to_string()
        }
        FaceReviewKind::KnownPerson(s) => {
            let mut text = if s.target_group_id.is_none() {
                tr!(
                    "Looks like this person in Known People (%lld of %lld faces agree).",
                    s.matched_face_count,
                    s.sampled_face_count
                )
            } else {
                tr!("Looks like this person in Known People, who already has a group here. Yes merges the groups.")
                    .to_string()
            };
            if !s.alternatives.is_empty() {
                let names: Vec<String> = s.alternatives.iter().map(|a| a.person_name.clone()).collect();
                text.push(' ');
                text.push_str(&tr!("Could also be %@.", list(&names)));
            }
            text
        }
        FaceReviewKind::PossibleMerge { .. } => {
            tr!("These groups look alike, but not enough to group them automatically.").to_string()
        }
        FaceReviewKind::UncertainFace { doubt, .. } => match doubt {
            FaceMatchDoubt::WeakResemblance => tr!("This face only loosely resembles the others in the group."),
            FaceMatchDoubt::CloserTo { .. } => {
                tr!("This face looks more like another named person than the group it is in.")
            }
            FaceMatchDoubt::CouldBe(_) => tr!("This face was left unmatched, but it looks like a named person."),
        }
        .to_string(),
    }
}

/// The line under the question (`FaceReviewRow.explanation`) without what the shirt numbers say.
pub fn explanation(item: &FaceReviewItem) -> String {
    why_asked(item)
}

/// For a group with several faces: how many of them the shirt is under, and of how many
/// (`shirtUnderFaces`); `None` when the shirt is simply "under the face".
pub fn shirt_under_faces(item: &FaceReviewItem, hint: &JerseyHint, group_face_count: usize) -> Option<(usize, usize)> {
    (!item.is_about_one_face() && group_face_count > 1).then_some((hint.face_count, group_face_count))
}

/// "Shirt #7 under the face is Kari on the team sheet.", one sentence per placement
/// (`teamSheetSentence`).
pub fn team_sheet_sentence(item: &FaceReviewItem, hint: &JerseyHint, player: &str, group_face_count: usize) -> String {
    match hint.source {
        JerseyHintSource::Subject => match shirt_under_faces(item, hint, group_face_count) {
            Some((count, total)) => tr!(
                "Shirt #%lld under %lld of its %lld faces is %@ on the team sheet.",
                hint.number,
                count,
                total,
                player
            ),
            None => tr!("Shirt #%lld under the face is %@ on the team sheet.", hint.number, player),
        },
        JerseyHintSource::Photo => tr!("#%lld, in the photo under no face, is %@ on the team sheet.", hint.number, player),
        JerseyHintSource::OtherFace => {
            tr!("#%lld, in the photo under another face, is %@ on the team sheet.", hint.number, player)
        }
    }
}

/// What the shirt numbers say: that one agrees with the name asked about, or whose number is
/// under the face (`jerseyNote`).
pub fn jersey_note(item: &FaceReviewItem, group_face_count: usize) -> Option<String> {
    if let Some(agreement) = &item.jersey_agreement {
        if agreement.source != JerseyHintSource::Subject {
            return Some(tr!("#%lld is in the photo too.", agreement.number));
        }
        return Some(match shirt_under_faces(item, agreement, group_face_count) {
            Some((count, total)) => {
                tr!("Shirt #%lld under %lld of its %lld faces agrees.", agreement.number, count, total)
            }
            None => tr!("Shirt #%lld under the face agrees.", agreement.number),
        });
    }
    let hint = item.jersey_hints.iter().find(|h| h.source == JerseyHintSource::Subject)?;
    Some(team_sheet_sentence(item, hint, &hint.player_name, group_face_count))
}

/// The explanation with the shirt numbers' note (`[whyAsked, jerseyNote].joined(" ")`).
pub fn explanation_with_jerseys(item: &FaceReviewItem, group_face_count: usize) -> String {
    match jersey_note(item, group_face_count) {
        Some(note) => format!("{} {note}", why_asked(item)),
        None => why_asked(item),
    }
}

/// The shirt number under the face to show on the card: the one that agrees with the name
/// asked about, or else the one most often under the faces (`shownShirt`).
pub fn shown_shirt(item: &FaceReviewItem) -> Option<&JerseyHint> {
    if let Some(agreement) = item.jersey_agreement.as_ref().filter(|a| a.source == JerseyHintSource::Subject) {
        return Some(agreement);
    }
    item.jersey_hints.iter().find(|h| h.source == JerseyHintSource::Subject)
}

/// The shirt numbers the card mentions, boxed in the photo with the player they point to
/// (`jerseyMarks`).
pub fn jersey_marks(item: &FaceReviewItem) -> Vec<&JerseyHint> {
    item.jersey_hints.iter().chain(item.jersey_agreement.iter()).collect()
}

/// The prominent Yes button.
pub fn accept_label(item: &FaceReviewItem) -> String {
    match &item.kind {
        FaceReviewKind::AutoNamed { .. } => tr!("Yes").to_string(),
        FaceReviewKind::KnownPerson(s) => if s.target_group_id.is_none() {
            tr!("Yes, name it")
        } else {
            tr!("Yes, merge")
        }
        .to_string(),
        FaceReviewKind::PossibleMerge { .. } => tr!("Yes, merge").to_string(),
        FaceReviewKind::UncertainFace { doubt, .. } => match doubt {
            FaceMatchDoubt::CouldBe(c) => c.first().map(|c| c.name.clone()).unwrap_or_else(|| tr!("Yes").to_string()),
            FaceMatchDoubt::CloserTo { .. } => tr!("Keep here").to_string(),
            FaceMatchDoubt::WeakResemblance => tr!("Belongs here").to_string(),
        },
    }
}

/// The ⌫ answer's button.
pub fn decline_label(item: &FaceReviewItem) -> &'static str {
    match &item.kind {
        FaceReviewKind::PossibleMerge { .. } => tr!("Different people"),
        FaceReviewKind::UncertainFace { .. } => tr!("New person"),
        FaceReviewKind::AutoNamed { .. } | FaceReviewKind::KnownPerson(_) => tr!("Someone else"),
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
        tr!("Leave unmatched")
    } else {
        tr!("Unmatched")
    }
}

pub fn decline_help(item: &FaceReviewItem) -> &'static str {
    match &item.kind {
        FaceReviewKind::UncertainFace { .. } => {
            tr!("Put the face in a new group of its own, to name later. It won't be offered to these people again.")
        }
        FaceReviewKind::AutoNamed { .. } => tr!("Remove the name. This person won't be matched to this group again."),
        FaceReviewKind::KnownPerson(_) => tr!("Keep the group unnamed. This person won't be suggested for it again."),
        FaceReviewKind::PossibleMerge { .. } => tr!("Keep the groups apart. They won't be suggested together again."),
    }
}

pub fn unmatched_help(item: &FaceReviewItem) -> &'static str {
    if is_could_be(item) {
        tr!("Leave the face unmatched. It won't be suggested for these people again.")
    } else {
        tr!("Move the face to Unmatched. It won't be put back in this group.")
    }
}

/// Keys 2 to 4: "Move to Kari" for a face closer to someone else, else the name; "#7 Kari"
/// when a shirt number points to them.
pub fn alternative_label(item: &FaceReviewItem, alternative: &ReviewAlternative) -> String {
    let name = match &alternative.jersey {
        Some(j) => format!("#{} {}", j.number, alternative.name),
        None => alternative.name.clone(),
    };
    if matches!(
        item.kind,
        FaceReviewKind::UncertainFace {
            doubt: FaceMatchDoubt::CloserTo { .. },
            ..
        }
    ) {
        tr!("Move to %@", name)
    } else {
        name
    }
}

/// What answering with a player's name does, as typing it would (`playerEffect`).
/// `existing_group`: the group in this folder that already has the name, if any.
pub fn player_effect(
    item: &FaceReviewItem,
    name: &str,
    naming: Option<FaceReviewNaming>,
    existing_group: Option<GroupId>,
) -> String {
    if let Some(existing) = existing_group
        && existing != item.group_id()
    {
        return if item.is_about_one_face() && naming != Some(FaceReviewNaming::NameGroup) {
            tr!("Move the face to %@.", name)
        } else {
            tr!("%@ already has a group here. This merges the groups.", name)
        };
    }
    if naming == Some(FaceReviewNaming::NameFace) {
        tr!("Give the face a group of its own named %@.", name)
    } else {
        tr!("Name the group %@.", name)
    }
}

/// An answer's help: where its shirt number is, then what it does.
pub fn alternative_help_in(
    item: &FaceReviewItem,
    alternative: &ReviewAlternative,
    naming: Option<FaceReviewNaming>,
    existing_group: Option<GroupId>,
    group_face_count: usize,
) -> String {
    let effect = match &alternative.target {
        AlternativeTarget::Player => player_effect(item, &alternative.name, naming, existing_group),
        _ => alternative_help(alternative),
    };
    match &alternative.jersey {
        Some(jersey) => format!(
            "{} {effect}",
            team_sheet_sentence(item, jersey, &alternative.name, group_face_count)
        ),
        None => effect,
    }
}

/// What a look-alike answer does (`alternativeHelp` without the shirt number).
pub fn alternative_help(alternative: &ReviewAlternative) -> String {
    match &alternative.target {
        AlternativeTarget::Group(_) => tr!("Move the face to %@.", alternative.name),
        AlternativeTarget::KnownPerson(other) if other.target_group_id.is_none() => {
            tr!("Name the group %@.", alternative.name)
        }
        AlternativeTarget::KnownPerson(_) | AlternativeTarget::Player => {
            tr!("%@ already has a group here. This merges the groups.", alternative.name)
        }
    }
}

pub fn naming_prompt(naming: FaceReviewNaming) -> &'static str {
    match naming {
        FaceReviewNaming::NameGroup => tr!("Keep the face here and name the group:"),
        FaceReviewNaming::MergeAndName => tr!("Merge the groups and name the person:"),
        FaceReviewNaming::NameFace => tr!("Who is this?"),
        FaceReviewNaming::OtherName => tr!("Who is this instead?"),
    }
}

pub fn naming_label(naming: FaceReviewNaming) -> &'static str {
    match naming {
        FaceReviewNaming::NameGroup => tr!("Name it…"),
        FaceReviewNaming::MergeAndName => tr!("Merge and name…"),
        FaceReviewNaming::NameFace => tr!("Name…"),
        FaceReviewNaming::OtherName => tr!("Other name…"),
    }
}

pub fn naming_help(naming: FaceReviewNaming) -> &'static str {
    match naming {
        FaceReviewNaming::NameGroup => tr!("Keep the face in this group and type the group's name."),
        FaceReviewNaming::MergeAndName => tr!("Merge the groups and type the person's name."),
        FaceReviewNaming::NameFace => {
            tr!("Type who this is. A name another group has moves the face there; a new name gets a group of its own.")
        }
        FaceReviewNaming::OtherName => {
            tr!("Type who this is instead. A name another group has merges this group into it.")
        }
    }
}

/// The name field's Return hint.
pub fn naming_commit_hint(naming: FaceReviewNaming) -> &'static str {
    if naming == FaceReviewNaming::MergeAndName {
        tr!("merge and name")
    } else {
        tr!("name")
    }
}

/// What a Yes does to the group the question points at, shown on its card in the grid
/// (`FaceReviewSidebar.reviewTarget(for:)`).
pub fn target_note(item: &FaceReviewItem) -> String {
    match &item.kind {
        FaceReviewKind::UncertainFace {
            doubt: FaceMatchDoubt::CouldBe(_),
            ..
        } => tr!("+ this face").to_string(),
        FaceReviewKind::UncertainFace { .. } => tr!("keeps this face").to_string(),
        FaceReviewKind::AutoNamed { name, .. } => format!("✓ {name}"),
        FaceReviewKind::KnownPerson(s) if s.target_group_id.is_none() => format!("→ {}", s.person_name),
        FaceReviewKind::KnownPerson(_) | FaceReviewKind::PossibleMerge { .. } => tr!("+ merges a group").to_string(),
    }
}

/// The comparison strip's label for the group a Yes merges into.
pub fn in_this_folder(name: &str) -> String {
    tr!("%@ in this folder", capitalized_first(name))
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
        assert_eq!(questions_about_other_photos(1), "1 question is about other photos.");
        assert_eq!(questions_about_other_photos(3), "3 questions are about other photos.");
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
