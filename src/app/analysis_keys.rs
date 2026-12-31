//! Analysis workspace keys, after SwiftUI's `AnalysisSourcePreviewCanvas` key monitor,
//! `AnalysisColorShortcutView`, `UndoShortcutView` and `AnalysisWorkspaceView.handleEscapeKey`:
//!
//! - V C H L A D R E P T pick a markup tool and Z toggles the loupe, while the pointer is over
//!   the canvas (`AnalysisAnnotationTool.photoTool(forShortcut:)`).
//! - Bare 1–9 pick the palette colour (never a star rating on the hidden selection).
//! - ⌘Z / ⇧⌘Z undo and redo annotation changes; ⌘0 fits the photo.
//! - Esc cancels the narrowest state first: polygon draft, markup tool, annotation selection,
//!   scope region; then the usual chain closes the workspace.
//! - ⌫ / ⌦ delete the selected annotations and never trash the photo.
//! - Space is held for panning, so it never reaches the photo shortcuts.
//!
//! The annotation list's context menu (`AnalysisInspectorComponents`) lives here too.

use super::commands::{ContextKeyLayer, KeyOutcome, KeyPress};
use super::context_menu::CtxItem;
use super::*;
use crate::analysis::{AnalysisAnnotationTool, AnalysisAnnotationsStore};
use crate::keyboard::KeyMods;

/// Undo steps kept for annotation changes.
const UNDO_LIMIT: usize = 100;

pub(super) const ANALYSIS_LAYER: ContextKeyLayer = ContextKeyLayer {
    name: "analysis",
    is_active: |app| app.mode == ViewMode::Analysis,
    handle: handle_analysis_key,
};

/// SwiftUI `AnalysisAnnotationPaletteColor.allCases`, in shortcut order, with its sRGB values.
pub(crate) const PALETTE: [(&str, u32); 9] = [
    ("Yellow", 0xffd414),
    ("Red", 0xff332e),
    ("Green", 0x33d661),
    ("Cyan", 0x2ee0ff),
    ("Blue", 0x33adff),
    ("Orange", 0xff6e1f),
    ("Purple", 0xbd7aff),
    ("White", 0xffffff),
    ("Black", 0x000000),
];

/// What a canvas tool key selects. SwiftUI's Hand and Line tools have no Rust counterpart yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToolKey {
    Tool(AnalysisAnnotationTool),
    Unavailable(&'static str),
}

/// SwiftUI `AnalysisAnnotationTool.photoTool(forShortcut:)`, mapped onto Rust's tools.
pub(crate) fn tool_for_key(key: &str) -> Option<ToolKey> {
    use AnalysisAnnotationTool as T;
    Some(match key {
        "v" => ToolKey::Tool(T::Select),
        "c" => ToolKey::Tool(T::Pin),
        "h" => ToolKey::Unavailable("Hand"),
        "l" => ToolKey::Unavailable("Line"),
        "a" => ToolKey::Tool(T::Arrow),
        "d" => ToolKey::Tool(T::Measure),
        "r" => ToolKey::Tool(T::Box),
        "e" => ToolKey::Tool(T::Ellipse),
        "p" => ToolKey::Tool(T::Polygon),
        "t" => ToolKey::Tool(T::Text),
        _ => return None,
    })
}

/// The canvas key for a Rust tool, for tooltips.
pub(crate) fn key_for_tool(tool: AnalysisAnnotationTool) -> Option<char> {
    "vchladrept"
        .chars()
        .find(|c| tool_for_key(&c.to_string()) == Some(ToolKey::Tool(tool)))
        .map(|c| c.to_ascii_uppercase())
}

/// Analysis-only UI state.
#[derive(Default)]
pub(crate) struct AnalysisKeyState {
    /// The pointer is over the analysis canvas (tool keys only work there).
    pub(crate) canvas_hovered: bool,
    /// The palette colour picked with 1–9, used for new annotations.
    pub(crate) palette_color: Option<u32>,
    /// The annotations as last saved; `None` until the first save (the file holds them).
    committed: Option<AnalysisAnnotationsStore>,
    undo: Vec<AnalysisAnnotationsStore>,
    redo: Vec<AnalysisAnnotationsStore>,
}

fn handle_analysis_key(
    app: &mut PhotoApp,
    press: &KeyPress,
    window: &mut Window,
    cx: &mut Context<PhotoApp>,
) -> KeyOutcome {
    let m = press.chord.modifiers;
    let key = press.chord.key.as_str();
    let held = KeyMods::COMMAND | KeyMods::OPTION | KeyMods::CONTROL;
    match key {
        "z" if m == KeyMods::COMMAND => {
            app.undo_analysis_annotations(cx);
            return KeyOutcome::Handled;
        }
        "z" if m == KeyMods::COMMAND | KeyMods::SHIFT => {
            app.redo_analysis_annotations(cx);
            return KeyOutcome::Handled;
        }
        "0" if m == KeyMods::COMMAND => {
            app.reset_zoom_pan();
            app.status_message = tr!("Zoom: Fit").to_string();
            cx.notify();
            return KeyOutcome::Handled;
        }
        "escape" if m == KeyMods::NONE => {
            return if app.analysis_escape(window, cx) { KeyOutcome::Handled } else { KeyOutcome::Ignored };
        }
        "delete" | "forwarddelete" if m == KeyMods::NONE => {
            if !press.is_repeat {
                app.delete_selected_analysis_annotations(cx);
            }
            return KeyOutcome::Handled;
        }
        "space" if !intersects(m, held) => return KeyOutcome::Handled,
        _ => {}
    }
    if m == KeyMods::NONE
        && let Ok(n) = key.parse::<usize>()
        && (1..=PALETTE.len()).contains(&n)
    {
        if !press.is_repeat {
            app.set_analysis_palette_color(n - 1, cx);
        }
        return KeyOutcome::Handled;
    }
    if !app.structure.analysis.canvas_hovered || intersects(m, held) {
        return KeyOutcome::Ignored;
    }
    if key == "z" {
        if !press.is_repeat {
            app.analysis_loupe = !app.analysis_loupe;
            cx.notify();
        }
        return KeyOutcome::Handled;
    }
    let Some(tool) = tool_for_key(key) else {
        return KeyOutcome::Ignored;
    };
    if !press.is_repeat {
        match tool {
            ToolKey::Tool(tool) => {
                if tool != AnalysisAnnotationTool::Polygon {
                    app.analysis_polygon_draft.clear();
                }
                app.analysis_ann_tool = tool;
                app.status_message = tr!("%@ tool", tool.label());
            }
            ToolKey::Unavailable(name) => {
                app.status_message = tr!("The %@ tool is not available in this version", crate::l10n::tr(name));
            }
        }
        cx.notify();
    }
    KeyOutcome::Handled
}

fn intersects(a: KeyMods, b: KeyMods) -> bool {
    a.bits() & b.bits() != 0
}

impl PhotoApp {
    fn analysis_photo_key(&self) -> Option<String> {
        let idx = self.primary_index?;
        Some(self.photos.get(idx)?.path.to_string_lossy().to_string())
    }

    /// Saves the annotations as one undo step (replaces bare `save_analysis_annotations`).
    pub(crate) fn commit_analysis_annotations(&mut self) {
        let state = &mut self.structure.analysis;
        let previous = state.committed.take().unwrap_or_else(crate::analysis::load_analysis_annotations);
        if previous.by_path != self.analysis_annotations.by_path {
            state.undo.push(previous);
            if state.undo.len() > UNDO_LIMIT {
                state.undo.remove(0);
            }
            state.redo.clear();
        }
        state.committed = Some(self.analysis_annotations.clone());
        save_analysis_annotations(&self.analysis_annotations);
    }

    fn restore_analysis_annotations(&mut self, store: AnalysisAnnotationsStore, cx: &mut Context<Self>) {
        self.analysis_annotations = store;
        self.structure.analysis.committed = Some(self.analysis_annotations.clone());
        save_analysis_annotations(&self.analysis_annotations);
        let live: BTreeSet<u64> = self
            .analysis_photo_key()
            .and_then(|k| self.analysis_annotations.by_path.get(&k))
            .map(|list| list.iter().map(|a| a.id).collect())
            .unwrap_or_default();
        self.analysis_selected_ann_ids.retain(|id| live.contains(id));
        cx.notify();
    }

    pub(crate) fn undo_analysis_annotations(&mut self, cx: &mut Context<Self>) {
        let Some(previous) = self.structure.analysis.undo.pop() else {
            self.status_message = tr!("Nothing to undo").to_string();
            cx.notify();
            return;
        };
        self.structure.analysis.redo.push(self.analysis_annotations.clone());
        self.restore_analysis_annotations(previous, cx);
        self.status_message = tr!("Undid annotation change").to_string();
    }

    pub(crate) fn redo_analysis_annotations(&mut self, cx: &mut Context<Self>) {
        let Some(next) = self.structure.analysis.redo.pop() else {
            self.status_message = tr!("Nothing to redo").to_string();
            cx.notify();
            return;
        };
        self.structure.analysis.undo.push(self.analysis_annotations.clone());
        self.restore_analysis_annotations(next, cx);
        self.status_message = tr!("Redid annotation change").to_string();
    }

    /// The colour for a new annotation: the palette pick, else the tool's default.
    pub(crate) fn analysis_annotation_color(&self, default: u32) -> u32 {
        self.structure.analysis.palette_color.unwrap_or(default)
    }

    /// 1–9: picks the palette colour and recolours the selected annotations.
    fn set_analysis_palette_color(&mut self, index: usize, cx: &mut Context<Self>) {
        let (name, hex) = PALETTE[index];
        self.structure.analysis.palette_color = Some(hex);
        if let Some(key) = self.analysis_photo_key()
            && !self.analysis_selected_ann_ids.is_empty()
            && let Some(list) = self.analysis_annotations.by_path.get_mut(&key)
        {
            for ann in list.iter_mut().filter(|a| self.analysis_selected_ann_ids.contains(&a.id)) {
                ann.color_hex = hex;
            }
            self.commit_analysis_annotations();
        }
        self.status_message = tr!("Markup colour: %@", crate::l10n::tr(name));
        cx.notify();
    }

    /// One step of SwiftUI's Analysis Escape chain; `false` when nothing was left to cancel.
    fn analysis_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.analysis_polygon_draft.is_empty() {
            self.analysis_polygon_draft.clear();
            self.status_message = tr!("Polygon cancelled").to_string();
        } else if self.analysis_ann_drag_start.is_some() {
            self.analysis_ann_drag_start = None;
            self.analysis_ann_drag_curr = None;
        } else if self.analysis_ann_tool != AnalysisAnnotationTool::Select {
            self.analysis_ann_tool = AnalysisAnnotationTool::Select;
        } else if !self.analysis_selected_ann_ids.is_empty() {
            self.analysis_selected_ann_ids.clear();
        } else if self.analysis_region.is_some() {
            self.clear_analysis_region(window, cx);
        } else {
            return false;
        }
        cx.notify();
        true
    }

    pub(crate) fn delete_selected_analysis_annotations(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.analysis_photo_key() else { return };
        if self.analysis_selected_ann_ids.is_empty() {
            return;
        }
        let ids = std::mem::take(&mut self.analysis_selected_ann_ids);
        let removed = self.analysis_annotations.batch_remove(&key, &ids);
        self.commit_analysis_annotations();
        self.status_message = if removed == 1 { tr!("Deleted 1 annotation").to_string() } else { tr!("Deleted %lld annotations", removed) };
        cx.notify();
    }

    /// The annotation list's context menu (SwiftUI `AnalysisInspectorComponents`).
    pub(crate) fn open_analysis_annotation_menu(
        &mut self,
        id: u64,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(key) = self.analysis_photo_key() else { return };
        if !self.analysis_selected_ann_ids.contains(&id) {
            self.analysis_selected_ann_ids.clear();
            self.analysis_selected_ann_ids.insert(id);
        }
        let list = self.analysis_annotations.by_path.get(&key).cloned().unwrap_or_default();
        let selected = self.analysis_selected_ann_ids.clone();
        let items = if selected.len() > 1 {
            let n = selected.len();
            let any_visible = list.iter().any(|a| selected.contains(&a.id) && a.visible);
            let (k1, ids1) = (key.clone(), selected.clone());
            vec![
                CtxItem::action(
                    if any_visible { tr!("Hide %lld Selected Layers", n) } else { tr!("Show %lld Selected Layers", n) },
                    move |app, _, cx| {
                        app.analysis_annotations.batch_set_visible(&k1, &ids1, !any_visible);
                        app.commit_analysis_annotations();
                        cx.notify();
                    },
                ),
                CtxItem::Separator,
                CtxItem::action(tr!("Delete %lld Selected Layers", n), |app, _, cx| {
                    app.delete_selected_analysis_annotations(cx)
                })
                .destructive(),
            ]
        } else {
            let Some(ann) = list.iter().find(|a| a.id == id).cloned() else { return };
            let (k1, k2) = (key.clone(), key.clone());
            vec![
                CtxItem::action(tr!("Rename / Add Note…"), move |app, _, cx| {
                    let key = k1.clone();
                    app.open_name_prompt(tr!("Rename Annotation"), "", &ann.label, tr!("Save"), move |app, name, _, cx| {
                        if let Some(a) = app.analysis_annotations.by_path.get_mut(&key).and_then(|l| {
                            l.iter_mut().find(|a| a.id == id)
                        }) {
                            a.label = name;
                        }
                        app.commit_analysis_annotations();
                        cx.notify();
                    }, cx);
                }),
                CtxItem::action(if ann.visible { tr!("Hide Layer") } else { tr!("Show Layer") }, move |app, _, cx| {
                    app.analysis_annotations.toggle_visible(&k2, id);
                    app.commit_analysis_annotations();
                    cx.notify();
                }),
                CtxItem::Separator,
                CtxItem::action(tr!("Delete Photo Annotation"), |app, _, cx| app.delete_selected_analysis_annotations(cx))
                    .destructive(),
            ]
        };
        self.open_context_menu(position, items, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_keys_follow_swiftui() {
        use AnalysisAnnotationTool as T;
        let keys: Vec<(char, Option<ToolKey>)> = "vchladrept".chars().map(|c| (c, tool_for_key(&c.to_string()))).collect();
        assert_eq!(keys[0].1, Some(ToolKey::Tool(T::Select)));
        assert_eq!(keys[1].1, Some(ToolKey::Tool(T::Pin)));
        assert_eq!(keys[2].1, Some(ToolKey::Unavailable("Hand")));
        assert_eq!(keys[3].1, Some(ToolKey::Unavailable("Line")));
        assert_eq!(keys[4].1, Some(ToolKey::Tool(T::Arrow)));
        assert_eq!(keys[5].1, Some(ToolKey::Tool(T::Measure)));
        assert_eq!(keys[6].1, Some(ToolKey::Tool(T::Box)));
        assert_eq!(keys[7].1, Some(ToolKey::Tool(T::Ellipse)));
        assert_eq!(keys[8].1, Some(ToolKey::Tool(T::Polygon)));
        assert_eq!(keys[9].1, Some(ToolKey::Tool(T::Text)));
        assert_eq!(tool_for_key("x"), None);
        assert_eq!(key_for_tool(T::Measure), Some('D'));
        assert_eq!(PALETTE.len(), 9);
    }
}
