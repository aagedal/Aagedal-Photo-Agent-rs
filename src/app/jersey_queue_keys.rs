//! Keys of the Sports lens, as built-in [`ContextKeyLayer`]s:
//!
//! - the jersey review queue (SwiftUI `SportsReviewSidebar.handleKey`): ↑/k ↓/j move, Return
//!   confirms (or opens the number field for a number nobody on the team sheet wears), ⌫/⌦/n
//!   reject (⇧ rejects every unlisted reading of that number), y confirms, h/a pick the side,
//!   t switches team, p names a player the team sheet is missing, e/c open the number field, a
//!   digit opens it with that digit, Space/o open the photo, x widens;
//! - the number field (`NumberCorrectionButton`): digits, ⌫, Return sets, Escape cancels;
//! - the jersey dialogs (Assign Number, Correct Number, Name from Team Sheet);
//! - ⌘Z for the queue's last decision (`UndoShortcutView` on the sports sidebar);
//! - Tab into the queue and Space on a number tile from the grid.

use super::commands::{ContextKeyLayer, KeyOutcome, KeyPress};
use super::face_workspace::FaceKeyboardArea;
use super::jersey_workspace::{JerseyPrompt, QueueAction};
use super::*;
use crate::jersey_review::ReviewReason;
use crate::keyboard::KeyMods;
use crate::match_roster::TeamSide;

/// What a key does in the queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QueueKey {
    Move(isize),
    Decide(QueueAction),
    /// Open the number field, optionally with a typed digit.
    OpenField(Option<char>),
    /// P: name the player the team sheet is missing.
    NamePlayer,
    OpenPhoto,
    ToggleExpanded,
    /// Hand the keyboard back to the grid.
    Leave,
    /// Taken, nothing to do (e.g. Return on a card that can't be confirmed).
    Swallow,
    Ignore,
}

/// `handleKey`, as a pure function of the key and the focused card.
pub(crate) fn queue_key(key: &str, ch: &str, mods: KeyMods, reason: ReviewReason, can_confirm: bool) -> QueueKey {
    if mods != KeyMods::NONE && mods != KeyMods::SHIFT {
        return QueueKey::Ignore;
    }
    let shift = mods == KeyMods::SHIFT;
    let reject = if shift && reason == ReviewReason::NotOnTeamSheet {
        QueueKey::Decide(QueueAction::RejectSameNumber)
    } else {
        QueueKey::Decide(QueueAction::Reject)
    };
    match key {
        "up" => return QueueKey::Move(-1),
        "down" => return QueueKey::Move(1),
        "return" => {
            return if can_confirm {
                QueueKey::Decide(QueueAction::Confirm)
            } else if reason == ReviewReason::NotOnTeamSheet {
                QueueKey::OpenField(None)
            } else {
                QueueKey::Swallow
            };
        }
        "delete" | "forwarddelete" => return reject,
        "space" => return QueueKey::OpenPhoto,
        "escape" | "tab" => return QueueKey::Leave,
        _ => {}
    }
    match ch {
        "k" => QueueKey::Move(-1),
        "j" => QueueKey::Move(1),
        "y" if can_confirm => QueueKey::Decide(QueueAction::Confirm),
        "n" => reject,
        "h" if reason == ReviewReason::AmbiguousSide => QueueKey::Decide(QueueAction::Side(TeamSide::Home)),
        "a" if reason == ReviewReason::AmbiguousSide => QueueKey::Decide(QueueAction::Side(TeamSide::Away)),
        "y" | "h" | "a" => QueueKey::Swallow,
        "t" => QueueKey::Decide(QueueAction::SwitchTeam),
        "p" if reason == ReviewReason::NotOnTeamSheet => QueueKey::NamePlayer,
        "p" => QueueKey::Swallow,
        "e" | "c" => QueueKey::OpenField(None),
        "o" => QueueKey::OpenPhoto,
        "x" => QueueKey::ToggleExpanded,
        _ => match ch.chars().next() {
            Some(c) if !shift && ch.chars().count() == 1 && c.is_ascii_digit() => QueueKey::OpenField(Some(c)),
            _ => QueueKey::Ignore,
        },
    }
}

/// What a key does in a 0–99 field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FieldKey {
    Type(char),
    Backspace,
    Commit,
    Cancel,
    /// ↑↓ through the team sheet's matches.
    Step(isize),
    Swallow,
    Ignore,
}

/// Keys of the number field and the dialogs: digits (and, for the team sheet, any text).
pub(crate) fn field_key(key: &str, key_char: Option<&str>, mods: KeyMods, any_text: bool) -> FieldKey {
    if mods.contains(KeyMods::COMMAND) || mods.contains(KeyMods::CONTROL) {
        return FieldKey::Ignore;
    }
    match key {
        "return" => return FieldKey::Commit,
        "escape" => return FieldKey::Cancel,
        "delete" | "forwarddelete" => return FieldKey::Backspace,
        "up" if any_text => return FieldKey::Step(-1),
        "down" if any_text => return FieldKey::Step(1),
        _ => {}
    }
    let typed = match key {
        "space" => Some(' '),
        _ => key_char.and_then(|s| {
            let mut chars = s.chars();
            let c = chars.next()?;
            chars.next().is_none().then_some(c)
        }),
    };
    match typed {
        Some(c) if c.is_ascii_digit() => FieldKey::Type(c),
        Some(c) if any_text && !c.is_control() => FieldKey::Type(c),
        _ => FieldKey::Swallow,
    }
}

fn sports_grid(app: &PhotoApp) -> bool {
    app.mode == ViewMode::Faces && app.expanded_face_cluster.is_none() && app.sports_lens_active()
}

/// The jersey dialogs take every key while open.
pub(super) const JERSEY_PROMPT_LAYER: ContextKeyLayer = ContextKeyLayer {
    name: "jersey-prompt",
    is_active: |app| app.mode == ViewMode::Faces && app.sports.ui.prompt.is_some(),
    handle: handle_prompt_key,
};

/// The queue (and its number field) while it has the keyboard.
pub(super) const JERSEY_QUEUE_LAYER: ContextKeyLayer = ContextKeyLayer {
    name: "jersey-review-queue",
    is_active: |app| app.jersey_queue_has_keys() && app.sports.ui.prompt.is_none(),
    handle: handle_queue_key,
};

/// ⌘Z for the last queue decision; Tab and Space on a number tile from the grid.
pub(super) const JERSEY_GRID_LAYER: ContextKeyLayer = ContextKeyLayer {
    name: "jersey-grid",
    is_active: |app| sports_grid(app) && app.sports.ui.prompt.is_none() && !app.jersey_queue_has_keys(),
    handle: handle_grid_key,
};

pub(super) fn jersey_key_layers() -> [ContextKeyLayer; 3] {
    [JERSEY_GRID_LAYER, JERSEY_QUEUE_LAYER, JERSEY_PROMPT_LAYER]
}

fn handle_prompt_key(app: &mut PhotoApp, press: &KeyPress, _window: &mut Window, cx: &mut Context<PhotoApp>) -> KeyOutcome {
    let Some(prompt) = app.sports.ui.prompt.as_mut() else { return KeyOutcome::Ignored };
    let team_sheet = matches!(prompt, JerseyPrompt::TeamSheet { .. });
    match field_key(&press.chord.key, press.key_char.as_deref(), press.chord.modifiers, team_sheet) {
        FieldKey::Type(c) => {
            prompt.field_mut().type_char(c, if team_sheet { 40 } else { 2 });
            if let JerseyPrompt::TeamSheet { index, .. } = prompt {
                *index = 0;
            }
        }
        FieldKey::Backspace => {
            prompt.field_mut().backspace();
            if let JerseyPrompt::TeamSheet { index, .. } = prompt {
                *index = 0;
            }
        }
        FieldKey::Step(delta) => {
            let text = prompt.field().text.clone();
            let count = app.jersey_team_sheet().map(|s| s.matches(&text).len()).unwrap_or(0);
            if let Some(JerseyPrompt::TeamSheet { index, .. }) = app.sports.ui.prompt.as_mut()
                && count > 0
            {
                *index = (*index as isize + delta).clamp(0, count as isize - 1) as usize;
            }
        }
        FieldKey::Commit => app.commit_jersey_prompt(cx),
        FieldKey::Cancel => app.sports.ui.prompt = None,
        FieldKey::Swallow => {}
        FieldKey::Ignore => return KeyOutcome::Ignored,
    }
    cx.notify();
    KeyOutcome::Handled
}

fn handle_queue_key(app: &mut PhotoApp, press: &KeyPress, window: &mut Window, cx: &mut Context<PhotoApp>) -> KeyOutcome {
    let key = press.chord.key.as_str();
    let mods = press.chord.modifiers;
    if let Some(naming) = app.sports.ui.player_naming.as_mut() {
        match field_key(key, press.key_char.as_deref(), mods, true) {
            FieldKey::Type(c) => naming.field.type_char(c, super::jersey_workspace::MAX_PLAYER_NAME),
            FieldKey::Backspace => naming.field.backspace(),
            FieldKey::Commit => app.commit_player_naming(cx),
            FieldKey::Cancel => app.sports.ui.player_naming = None,
            // ↑↓ pick the other team.
            FieldKey::Step(_) => {
                let side = naming.side.opposite();
                app.set_player_naming_side(side);
            }
            FieldKey::Swallow => {}
            FieldKey::Ignore => return KeyOutcome::Ignored,
        }
        cx.notify();
        return KeyOutcome::Handled;
    }
    if let Some(field) = app.sports.ui.number_field.as_mut() {
        match field_key(key, press.key_char.as_deref(), mods, false) {
            FieldKey::Type(c) => field.type_char(c, 2),
            FieldKey::Backspace => field.backspace(),
            FieldKey::Commit => app.commit_jersey_number_field(cx),
            FieldKey::Cancel => app.sports.ui.number_field = None,
            FieldKey::Step(_) | FieldKey::Swallow => {}
            FieldKey::Ignore => return KeyOutcome::Ignored,
        }
        cx.notify();
        return KeyOutcome::Handled;
    }
    if key == "z" && mods == KeyMods::COMMAND && app.jersey_can_undo_with_keyboard() {
        app.jersey_undo(cx);
        return KeyOutcome::Handled;
    }
    let ids = app.sports.ui.item_ids();
    let Some(current) = app.sports.ui.focused_item().or_else(|| app.sports.ui.items().next()).cloned() else {
        return KeyOutcome::Ignored;
    };
    let ch = press.key_char.as_deref().map(str::to_lowercase).unwrap_or_else(|| key.to_string());
    let id = current.detection.id.clone();
    match queue_key(key, &ch, mods, current.reason, current.can_confirm()) {
        QueueKey::Move(delta) => {
            let next = crate::face_grid::step_focus(&ids, Some(id.as_str()), delta);
            app.sports.ui.follows_top = false;
            app.set_jersey_focus(next);
        }
        QueueKey::Decide(action) => app.jersey_decide(&id, action, cx),
        QueueKey::OpenField(typed) => app.open_jersey_number_field(&id, typed),
        QueueKey::NamePlayer => app.open_player_naming(&id),
        QueueKey::OpenPhoto => app.open_number_photo(&id, window, cx),
        QueueKey::ToggleExpanded => app.sports.ui.queue.toggle_expanded(),
        QueueKey::Leave => app.face_ws.keyboard_area = FaceKeyboardArea::Faces,
        QueueKey::Swallow => {}
        QueueKey::Ignore => return KeyOutcome::Ignored,
    }
    cx.notify();
    KeyOutcome::Handled
}

fn handle_grid_key(app: &mut PhotoApp, press: &KeyPress, window: &mut Window, cx: &mut Context<PhotoApp>) -> KeyOutcome {
    let key = press.chord.key.as_str();
    let mods = press.chord.modifiers;
    if key == "z" && mods == KeyMods::COMMAND && app.jersey_can_undo_with_keyboard() {
        app.jersey_undo(cx);
        return KeyOutcome::Handled;
    }
    if mods != KeyMods::NONE {
        return KeyOutcome::Ignored;
    }
    match key {
        "tab" if app.sports.ui.visible && app.sports.ui.items().next().is_some() && !app.sports.ui.queue.collapsed => {
            app.face_ws.keyboard_area = FaceKeyboardArea::Queue;
            app.reveal_jersey_target();
        }
        "space" if app.sports.ui.selected_number.is_some() && app.selected_face_detections.is_empty() => {
            let id = app.sports.ui.selected_number.clone().unwrap_or_default();
            app.open_number_photo(&id, window, cx);
        }
        "escape" if app.sports.ui.selected_number.is_some() => app.sports.ui.selected_number = None,
        _ => return KeyOutcome::Ignored,
    }
    cx.notify();
    KeyOutcome::Handled
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: KeyMods = KeyMods::NONE;

    #[test]
    fn return_confirms_or_opens_the_field_for_unlisted_numbers() {
        assert_eq!(
            queue_key("return", "\r", NONE, ReviewReason::UnconfirmedFace, true),
            QueueKey::Decide(QueueAction::Confirm)
        );
        assert_eq!(queue_key("return", "\r", NONE, ReviewReason::NotOnTeamSheet, false), QueueKey::OpenField(None));
        assert_eq!(queue_key("return", "\r", NONE, ReviewReason::AmbiguousSide, false), QueueKey::Swallow);
    }

    #[test]
    fn shift_backspace_rejects_every_unlisted_reading() {
        let shift = KeyMods::SHIFT;
        assert_eq!(
            queue_key("delete", "", shift, ReviewReason::NotOnTeamSheet, false),
            QueueKey::Decide(QueueAction::RejectSameNumber)
        );
        assert_eq!(
            queue_key("n", "n", shift, ReviewReason::NotOnTeamSheet, false),
            QueueKey::Decide(QueueAction::RejectSameNumber)
        );
        // Elsewhere ⇧ makes no difference.
        assert_eq!(queue_key("delete", "", shift, ReviewReason::UnconfirmedFace, true), QueueKey::Decide(QueueAction::Reject));
        assert_eq!(queue_key("forwarddelete", "", NONE, ReviewReason::UnconfirmedFace, true), QueueKey::Decide(QueueAction::Reject));
    }

    #[test]
    fn letters_follow_swiftui() {
        let r = ReviewReason::AmbiguousSide;
        assert_eq!(queue_key("h", "h", NONE, r, false), QueueKey::Decide(QueueAction::Side(TeamSide::Home)));
        assert_eq!(queue_key("a", "a", NONE, r, false), QueueKey::Decide(QueueAction::Side(TeamSide::Away)));
        assert_eq!(queue_key("h", "h", NONE, ReviewReason::UnconfirmedFace, true), QueueKey::Swallow);
        assert_eq!(queue_key("y", "y", NONE, r, false), QueueKey::Swallow);
        assert_eq!(queue_key("k", "k", NONE, r, false), QueueKey::Move(-1));
        assert_eq!(queue_key("j", "j", NONE, r, false), QueueKey::Move(1));
        assert_eq!(queue_key("t", "t", NONE, r, false), QueueKey::Decide(QueueAction::SwitchTeam));
        assert_eq!(queue_key("p", "p", NONE, ReviewReason::NotOnTeamSheet, false), QueueKey::NamePlayer);
        assert_eq!(queue_key("p", "p", NONE, r, false), QueueKey::Swallow);
        assert_eq!(queue_key("e", "e", NONE, r, false), QueueKey::OpenField(None));
        assert_eq!(queue_key("c", "c", NONE, r, false), QueueKey::OpenField(None));
        assert_eq!(queue_key("x", "x", NONE, r, false), QueueKey::ToggleExpanded);
        assert_eq!(queue_key("space", " ", NONE, r, false), QueueKey::OpenPhoto);
        assert_eq!(queue_key("o", "o", NONE, r, false), QueueKey::OpenPhoto);
        assert_eq!(queue_key("z", "z", NONE, r, false), QueueKey::Ignore);
        assert_eq!(queue_key("x", "x", KeyMods::COMMAND, r, false), QueueKey::Ignore);
    }

    #[test]
    fn a_digit_opens_the_field_with_it() {
        assert_eq!(queue_key("7", "7", NONE, ReviewReason::UnconfirmedFace, true), QueueKey::OpenField(Some('7')));
        assert_eq!(queue_key("7", "/", KeyMods::SHIFT, ReviewReason::UnconfirmedFace, true), QueueKey::Ignore);
    }

    #[test]
    fn number_fields_take_digits_and_team_sheets_take_text() {
        assert_eq!(field_key("4", Some("4"), NONE, false), FieldKey::Type('4'));
        assert_eq!(field_key("b", Some("b"), NONE, false), FieldKey::Swallow);
        assert_eq!(field_key("b", Some("b"), NONE, true), FieldKey::Type('b'));
        assert_eq!(field_key("space", Some(" "), NONE, true), FieldKey::Type(' '));
        assert_eq!(field_key("up", None, NONE, true), FieldKey::Step(-1));
        assert_eq!(field_key("up", None, NONE, false), FieldKey::Swallow);
        assert_eq!(field_key("return", None, NONE, false), FieldKey::Commit);
        assert_eq!(field_key("escape", None, NONE, false), FieldKey::Cancel);
        assert_eq!(field_key("delete", None, NONE, false), FieldKey::Backspace);
        assert_eq!(field_key("z", Some("z"), KeyMods::COMMAND, true), FieldKey::Ignore);
    }
}
