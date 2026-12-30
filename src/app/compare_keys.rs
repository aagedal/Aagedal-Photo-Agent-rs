//! Compare (Select / Candidate) keys, after SwiftUI's `ComparisonWorkspaceView`:
//! Tab moves focus to the other pane, ← / → replace the focused pane's photo (skipping the one
//! in the other pane), and a bare ⌫ asks to move the focused photo to the Trash. Culling keys
//! already act on the focused photo, which is the selection.
//!
//! This is a built-in [`ContextKeyLayer`], so it runs before the workspace gestures and the
//! shortcut profile. The Faces delete key lives here too, as the other built-in layer.

use super::commands::{ContextKeyLayer, KeyOutcome, KeyPress};
use super::*;
use crate::keyboard::KeyMods;

pub(super) const COMPARE_LAYER: ContextKeyLayer = ContextKeyLayer {
    name: "compare",
    is_active: |app| app.mode == ViewMode::Compare && app.compare_sub_mode == CompareSubMode::SelectCandidate,
    handle: handle_compare_key,
};

/// Faces: a bare ⌫ / ⌦ asks to delete the selected faces from the face data (not the photos),
/// as SwiftUI's face views do. Elsewhere a bare ⌫ never trashes photos.
pub(super) const FACES_DELETE_LAYER: ContextKeyLayer = ContextKeyLayer {
    name: "faces-delete",
    is_active: |app| app.mode == ViewMode::Faces && !app.selected_face_detections.is_empty(),
    handle: |app, press, window, cx| {
        let is_delete = matches!(press.chord.key.as_str(), "delete" | "forwarddelete");
        if is_delete && press.chord.modifiers == KeyMods::NONE && !press.is_repeat {
            app.confirm_delete_selected_faces(window, cx);
            KeyOutcome::Handled
        } else {
            KeyOutcome::Ignored
        }
    },
};

/// The layers every main window starts with.
pub(super) fn builtin_context_key_layers() -> Vec<ContextKeyLayer> {
    vec![
        COMPARE_LAYER,
        FACES_DELETE_LAYER,
        super::analysis_keys::ANALYSIS_LAYER,
        super::develop_keys::DEVELOP_CONTROL_LAYER,
        super::video_keys::VIDEO_PLAYER_LAYER,
        super::activity_popover::OVERLAY_LAYER,
        super::metadata_review::METADATA_REVIEW_LAYER,
    ]
}

fn handle_compare_key(
    app: &mut PhotoApp,
    press: &KeyPress,
    window: &mut Window,
    cx: &mut Context<PhotoApp>,
) -> KeyOutcome {
    if press.chord.modifiers != KeyMods::NONE {
        return KeyOutcome::Ignored;
    }
    match press.chord.key.as_str() {
        "tab" => app.focus_other_compare_pane(window, cx),
        "left" => app.replace_focused_compare_photo(-1, window, cx),
        "right" => app.replace_focused_compare_photo(1, window, cx),
        "delete" if !press.is_repeat => app.confirm_trash_focused_compare_photo(window, cx),
        _ => return KeyOutcome::Ignored,
    }
    KeyOutcome::Handled
}

/// Which compare pane has keyboard focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ComparePane {
    Select,
    Candidate,
}

/// The photo `delta` steps from `current` in `visible`, skipping `excluded` (SwiftUI
/// `ComparisonNavigationResolver.replacement`). `None` at either end.
fn replacement(visible: &[usize], current: usize, excluded: Option<usize>, delta: isize) -> Option<usize> {
    let mut pos = visible.iter().position(|&i| i == current)? as isize;
    loop {
        pos += delta.signum();
        let idx = *visible.get(usize::try_from(pos).ok()?)?;
        if Some(idx) != excluded {
            return Some(idx);
        }
    }
}

impl PhotoApp {
    /// The photos in the Select and Candidate panes, with the same fallbacks the panes render.
    fn compare_panes(&self) -> (Option<usize>, Option<usize>) {
        let visible = self.visible_indices();
        let select = self.compare_select_index.or_else(|| visible.first().copied());
        let candidate = self
            .compare_candidate_index
            .or_else(|| visible.get(1).copied())
            .or(select);
        (select, candidate)
    }

    fn focused_compare_pane(&self) -> ComparePane {
        let (select, candidate) = self.compare_panes();
        if self.primary_index == select && select != candidate {
            ComparePane::Select
        } else {
            ComparePane::Candidate
        }
    }

    fn focus_compare_photo(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.primary_index = Some(idx);
        self.selected_indices.clear();
        self.selected_indices.insert(idx);
        self.sync_form_from_selection();
        self.refresh_scope_from_selection(window);
        cx.notify();
    }

    pub(super) fn focus_other_compare_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (select, candidate) = self.compare_panes();
        let target = match self.focused_compare_pane() {
            ComparePane::Select => candidate,
            ComparePane::Candidate => select,
        };
        if let Some(idx) = target {
            self.focus_compare_photo(idx, window, cx);
        }
    }

    pub(super) fn replace_focused_compare_photo(
        &mut self,
        delta: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (select, candidate) = self.compare_panes();
        let pane = self.focused_compare_pane();
        let (current, other) = match pane {
            ComparePane::Select => (select, candidate),
            ComparePane::Candidate => (candidate, select),
        };
        let Some(current) = current else {
            return;
        };
        let visible = self.visible_indices();
        let Some(next) = replacement(&visible, current, other.filter(|&o| o != current), delta) else {
            return;
        };
        self.maybe_auto_save_dirty_form(cx);
        match pane {
            ComparePane::Select => {
                self.compare_select_index = Some(next);
                self.compare_candidate_index = candidate;
            }
            ComparePane::Candidate => {
                self.compare_select_index = select;
                self.compare_candidate_index = Some(next);
            }
        }
        self.focus_compare_photo(next, window, cx);
        self.ensure_loupe_and_neighbors_loaded(next, window, cx);
        if let Some(other) = other {
            self.ensure_preview_loaded(other, false, window, cx);
        }
    }

    pub(super) fn confirm_trash_focused_compare_photo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.compare_delete_prompt_open {
            return;
        }
        let (select, candidate) = self.compare_panes();
        let focused = match self.focused_compare_pane() {
            ComparePane::Select => select,
            ComparePane::Candidate => candidate,
        };
        let Some(entry) = focused.and_then(|i| self.photos.get(i)) else {
            return;
        };
        let idx = focused.unwrap_or_default();
        let place = if crate::trash::uses_system_trash() { "the Trash" } else { "this folder's .apa_trash" };
        let message = format!("Move “{}” to {place}?", entry.file_name);
        let undo = if cfg!(target_os = "macos") { "⌘Z" } else { "Ctrl+Z" };
        let detail = format!("You can undo this with {undo}.");
        self.compare_delete_prompt_open = true;
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            &message,
            Some(&detail),
            &["Move to Trash", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let choice = answer.await;
            let _ = this.update_in(cx, |app, window, cx| {
                app.compare_delete_prompt_open = false;
                if let Ok(0) = choice
                    && idx < app.photos.len()
                {
                    app.focus_compare_photo(idx, window, cx);
                    app.trash_selection(window, cx);
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::replacement;

    #[test]
    fn replacement_skips_the_other_pane_and_stops_at_the_ends() {
        let visible = [3, 5, 8, 13];
        assert_eq!(replacement(&visible, 5, Some(8), 1), Some(13));
        assert_eq!(replacement(&visible, 5, Some(3), -1), None);
        assert_eq!(replacement(&visible, 13, None, 1), None);
        assert_eq!(replacement(&visible, 8, None, -1), Some(5));
    }
}
