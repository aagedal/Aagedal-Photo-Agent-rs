//! Keys of the face workspace, as built-in [`ContextKeyLayer`]s:
//!
//! - the grid (SwiftUI `FaceGroupCollectionView.keyDown`): arrows move (⇧ extends), Space opens
//!   the photo, Return names the focused group, ⌫ / ⌦ ask to delete the selected faces, ⌘G
//!   makes a new group, ⇧⌘G a new group to name, bare 1–9 names the focused unnamed group from
//!   the folder's priority slots and moves on;
//! - the review queue (`FaceReviewSidebar.handleKey`): ↑/k ↓/j move, Return/y/1 yes, ⌫/n no,
//!   Space/o open, u unmatched, 2/3 the other answers, e name, x widen;
//! - ⌘Z undoes the queue's last decision while it may (`UndoShortcutView`);
//! - the name fields (group card and queue): ↑↓ through the suggestions, Return picks,
//!   Escape hides the list, then cancels.
//!
//! Which side gets the keys follows [`FaceKeyboardArea`]: a click in the grid or the queue
//! moves it, as focus does in SwiftUI.

use super::commands::{ContextKeyLayer, KeyOutcome, KeyPress};
use super::face_workspace::FaceKeyboardArea;
use super::*;
use crate::face_grid::NavDirection;
use crate::keyboard::KeyMods;
use crate::shortcuts::ShortcutModifiers;

fn in_face_grid(app: &PhotoApp) -> bool {
    app.mode == ViewMode::Faces && app.expanded_face_cluster.is_none()
}

fn queue_has_keys(app: &PhotoApp) -> bool {
    in_face_grid(app)
        && app.face_ws.keyboard_area == FaceKeyboardArea::Queue
        && app.face_ws.queue_naming.is_none()
        && !app.face_ws.items.is_empty()
        && !app.sports_lens_active()
}

/// The group grid, and ⌫ in a single group's view. Also takes the keys while the queue has
/// nothing left to answer, so digits and arrows never fall through to the browser.
pub(super) const FACE_GRID_LAYER: ContextKeyLayer = ContextKeyLayer {
    name: "face-grid",
    is_active: |app| app.mode == ViewMode::Faces && !queue_has_keys(app) && !app.jersey_queue_has_keys(),
    handle: handle_grid_key,
};

/// The face review queue, while it has the keyboard and no name is typed.
pub(super) const FACE_QUEUE_LAYER: ContextKeyLayer = ContextKeyLayer {
    name: "face-review-queue",
    is_active: queue_has_keys,
    handle: handle_queue_key,
};

/// ⌘Z for the queue's last decision, from anywhere in the face workspace.
pub(super) const FACE_REVIEW_UNDO_LAYER: ContextKeyLayer = ContextKeyLayer {
    name: "face-review-undo",
    is_active: |app| in_face_grid(app) && app.face_ws.queue_naming.is_none(),
    handle: |app, press, _window, cx| {
        if press.chord.key == "z" && press.chord.modifiers == KeyMods::COMMAND && app.face_review_can_undo() {
            app.undo_face_review(cx);
            KeyOutcome::Handled
        } else {
            KeyOutcome::Ignored
        }
    },
};

pub(super) fn face_key_layers() -> [ContextKeyLayer; 3] {
    [FACE_GRID_LAYER, FACE_QUEUE_LAYER, FACE_REVIEW_UNDO_LAYER]
}

fn handle_grid_key(
    app: &mut PhotoApp,
    press: &KeyPress,
    window: &mut Window,
    cx: &mut Context<PhotoApp>,
) -> KeyOutcome {
    // Keys close a review card's hover preview.
    if app.dismiss_queue_preview() {
        cx.notify();
    }
    let key = press.chord.key.as_str();
    let mods = press.chord.modifiers;
    // ⌫ / ⌦ in both views: "Delete N Face(s)?" (photos are never deleted by a bare key).
    if matches!(key, "delete" | "forwarddelete") && mods == KeyMods::NONE {
        if !press.is_repeat && !app.selected_face_detections.is_empty() {
            app.confirm_delete_face_selection(window, cx);
            return KeyOutcome::Handled;
        }
        return KeyOutcome::Ignored;
    }
    if !in_face_grid(app) {
        return KeyOutcome::Ignored;
    }
    if key == "escape" && mods == KeyMods::NONE && (app.face_ws.menu.is_some() || app.face_ws.hover.is_some()) {
        app.face_ws.menu = None;
        app.face_ws.hover = None;
        cx.notify();
        return KeyOutcome::Handled;
    }
    let direction = match key {
        "left" => Some(NavDirection::Left),
        "right" => Some(NavDirection::Right),
        "up" => Some(NavDirection::Up),
        "down" => Some(NavDirection::Down),
        _ => None,
    };
    if let Some(direction) = direction
        && (mods == KeyMods::NONE || mods == KeyMods::SHIFT)
    {
        app.face_ws.menu = None;
        app.face_ws.hover = None;
        app.navigate_face_grid(direction, mods == KeyMods::SHIFT);
        cx.notify();
        return KeyOutcome::Handled;
    }
    if key == "g" && (mods == KeyMods::COMMAND || mods == KeyMods::COMMAND | KeyMods::SHIFT) {
        let faces: Vec<_> = app.selected_face_detections.iter().copied().collect();
        app.new_face_group_from(faces, mods.shift(), cx);
        return KeyOutcome::Handled;
    }
    if mods != KeyMods::NONE {
        return KeyOutcome::Ignored;
    }
    match key {
        "space" => {
            if let Some(face) = app.face_preview_target() {
                app.open_face_photo(face, window, cx);
            }
            KeyOutcome::Handled
        }
        "return" => {
            if let Some(group) = app.face_preview_target().and_then(|f| app.face_card_group(f)) {
                app.begin_face_group_rename(group);
                cx.notify();
            }
            KeyOutcome::Handled
        }
        "tab" if !app.face_ws.items.is_empty() && !app.face_ws.queue.collapsed => {
            app.face_ws.keyboard_area = FaceKeyboardArea::Queue;
            app.reveal_focused_review_group();
            cx.notify();
            KeyOutcome::Handled
        }
        k if k.len() == 1 && matches!(k.as_bytes()[0], b'1'..=b'9') => {
            if !press.is_repeat {
                app.assign_priority_slot((k.as_bytes()[0] - b'0') as usize, true, cx);
            }
            // Digits never fall through to star ratings here.
            KeyOutcome::Handled
        }
        _ => KeyOutcome::Ignored,
    }
}

fn handle_queue_key(
    app: &mut PhotoApp,
    press: &KeyPress,
    window: &mut Window,
    cx: &mut Context<PhotoApp>,
) -> KeyOutcome {
    if app.dismiss_queue_preview() {
        cx.notify();
    }
    let key = press.chord.key.as_str();
    if press.chord.modifiers != KeyMods::NONE && press.chord.modifiers != KeyMods::SHIFT {
        return KeyOutcome::Ignored;
    }
    let ids: Vec<String> = app.face_ws.items.iter().map(|i| i.id()).collect();
    let Some(current) = app
        .face_ws
        .focused_item()
        .cloned()
        .or_else(|| app.face_ws.items.first().cloned())
    else {
        return KeyOutcome::Ignored;
    };
    let step = |app: &mut PhotoApp, delta: isize| {
        let next = crate::face_grid::step_focus(&ids, app.face_ws.queue_focus.as_deref(), delta);
        app.set_face_queue_focus(next);
    };
    let ch = press
        .key_char
        .as_deref()
        .map(str::to_lowercase)
        .unwrap_or_else(|| key.to_string());
    match key {
        "up" => step(app, -1),
        "down" => step(app, 1),
        "return" => app.decide_face_review(&current, cx, |r, i| r.accept(i)),
        "delete" | "forwarddelete" => app.decline_review_item(&current, cx),
        "space" => open_review_photo(app, &current, window, cx),
        "escape" | "tab" => {
            app.face_ws.keyboard_area = FaceKeyboardArea::Faces;
        }
        _ => match ch.as_str() {
            "k" => step(app, -1),
            "j" => step(app, 1),
            "y" | "1" => app.decide_face_review(&current, cx, |r, i| r.accept(i)),
            "n" => app.decline_review_item(&current, cx),
            "u" => {
                if current.is_about_one_face() {
                    app.decide_face_review(&current, cx, |r, i| r.reject(i));
                }
            }
            "2" | "3" | "4" => {
                let index = usize::from(ch.as_bytes()[0] - b'2');
                if let Some(alt) = current.alternatives().get(index).cloned() {
                    app.decide_face_review(&current, cx, move |r, i| r.choose_alternative(&alt, i));
                }
            }
            "e" => app.start_face_queue_naming(&current),
            "l" => app.decide_face_review_later(&current, cx),
            "o" => open_review_photo(app, &current, window, cx),
            "x" => app.face_ws.queue.toggle_expanded(),
            _ => return KeyOutcome::Ignored,
        },
    }
    cx.notify();
    KeyOutcome::Handled
}

fn open_review_photo(
    app: &mut PhotoApp,
    item: &crate::face_review::FaceReviewItem,
    window: &mut Window,
    cx: &mut Context<PhotoApp>,
) {
    if let Some(face) = app.faces_core.review.focus_face_id(&app.face_db, item) {
        app.open_face_photo(face, window, cx);
    }
}

impl PhotoApp {
    /// Whether ⌘Z undoes a queue decision now (`lastFaceReviewStep != nil`).
    pub(super) fn face_review_can_undo(&self) -> bool {
        let scanning = self.is_scanning_faces && self.face_scan_dir == self.current_dir;
        self.faces_core.review.last_step(&self.face_db, scanning).is_some()
    }

    /// Keys of the face name fields with a suggestion list, before the text field sees them.
    pub(super) fn face_name_field_key(
        &mut self,
        field_id: InputFieldId,
        key: &str,
        mods: ShortcutModifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let (text, excluding) = match field_id {
            InputFieldId::RenameFaceCluster(group) if in_face_grid(self) => {
                (self.face_rename_buf.value.clone(), Some(group))
            }
            InputFieldId::FaceReviewName => {
                let excluding = self.face_ws.queue_naming.as_ref().and_then(|id| {
                    let item = self.face_ws.items.iter().find(|i| &i.id() == id)?;
                    (self.faces_core.review.naming(&self.face_db, item)
                        == Some(crate::face_review::FaceReviewNaming::NameGroup))
                    .then(|| item.group_id())
                });
                (self.face_ws.queue_name_buf.value.clone(), excluding)
            }
            _ => return false,
        };
        if mods.primary || mods.alt || mods.control {
            return false;
        }
        let visible = self.name_suggestions_visible(&text);
        let (rows, highlight) = if visible {
            self.face_name_suggestions(&text, excluding)
        } else {
            (Vec::new(), None)
        };
        match key {
            "up" | "down" => {
                if !visible {
                    self.face_ws.name_field.dismissed_for = None;
                }
                let (rows, highlight) = self.face_name_suggestions(&text, excluding);
                if !rows.is_empty() {
                    let next = match highlight {
                        Some(h) if key == "down" => (h + 1 < rows.len()).then_some(h + 1).or(Some(0)),
                        Some(h) => h.checked_sub(1),
                        None if key == "down" => Some(0),
                        None => Some(rows.len() - 1),
                    };
                    self.face_ws.name_field.highlight = Some((text, next));
                }
                cx.notify();
                true
            }
            "enter" | "return" => {
                let name = highlight
                    .and_then(|h| rows.get(h))
                    .map(|r| r.canonical.clone())
                    .unwrap_or(text);
                self.commit_face_name_field(field_id, &name, window, cx);
                true
            }
            "escape" => {
                if visible && !rows.is_empty() {
                    self.face_ws.name_field.dismissed_for = Some(text);
                } else {
                    self.cancel_face_name_field(field_id);
                }
                cx.notify();
                true
            }
            _ => false,
        }
    }

    pub(super) fn commit_face_name_field(
        &mut self,
        field_id: InputFieldId,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match field_id {
            InputFieldId::RenameFaceCluster(group) => self.commit_face_group_name(group, name, window, cx),
            InputFieldId::FaceReviewName => self.commit_face_queue_name(name, cx),
            _ => {}
        }
    }

    pub(super) fn cancel_face_name_field(&mut self, field_id: InputFieldId) {
        self.name_field_reset();
        match field_id {
            InputFieldId::FaceReviewName => {
                self.cancel_face_queue_naming();
                self.face_ws.keyboard_area = FaceKeyboardArea::Queue;
            }
            _ => {
                if self.active_input == Some(field_id) {
                    self.active_input = None;
                }
            }
        }
    }
}
