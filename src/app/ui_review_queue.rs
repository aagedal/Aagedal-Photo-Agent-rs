//! The review queue sidebar: a shell shared by the face review queue and the jersey review
//! queue (SwiftUI `FaceReviewSidebar` 13-396 and its pieces 1142-1225), and the face queue's
//! rows (`FaceReviewRow`).
//!
//! # Using the shell for another queue
//!
//! Keep a [`ReviewQueueShellState`] (loaded with the queue's own width key, e.g.
//! `ReviewQueueShellState::load("sportsReviewSidebarWidth", None)`; the expanded width and
//! flag are shared through `reviewQueueExpandedWidth` / `reviewQueueExpanded`), describe the
//! queue with a static [`ReviewQueueSpec`], and call [`PhotoApp::render_review_queue_shell`]
//! each frame with a [`ReviewQueueFrame`], [`ReviewQueueHooks`] and one element per row (the
//! shell scrolls the active row into view by index: call `state.keep_row_in_view(i)` when the
//! focus moves and `state.settle_active_row()` from a tick). Keys belong in the queue's own
//! `ContextKeyLayer`; `state.toggle_expanded()` is the X key. The clean feed follows a queue
//! through `set_review_preview(path, owner)` / `clear_review_preview(owner)`.

use super::face_workspace::{FaceKeyboardArea, QueuePreview, ReviewQueueShellState};
use super::*;
use crate::face_id::FaceId;
use crate::face_review::{FaceReviewItem, FaceReviewNaming};
use crate::face_review_jersey::JerseyHint;
use crate::face_review_text as text;
use crate::l10n::tr;
use super::jersey_workspace::{CropKind, shirt_crop_id};
use gpui::{AnyElement, anchored, deferred};

/// `color` at `alpha`.
pub(super) fn tint(color: u32, alpha: f32) -> gpui::Rgba {
    let mut c = rgb(color);
    c.a = alpha;
    c
}

const YELLOW: u32 = 0xfacc15;
const GREEN: u32 = 0x22c55e;

/// `clock.arrow.circlepath`: "Decide later".
pub(super) const ICON_DECIDE_LATER: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M3.5 12a8.5 8.5 0 1 0 2.5-6"/><polyline points="3 3.5 6 6 8.8 3.6"/><polyline points="12 7.5 12 12 15 13.8"/></svg>"##;
/// `tshirt`: an answer that comes from a shirt number.
/// SwiftUI's `.orange`, for the shirt numbers boxed in a review card's photo.
const ORANGE: u32 = 0xff9f0a;

pub(super) const ICON_TSHIRT: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M9 3.5c.6 1.3 1.7 2 3 2s2.4-.7 3-2l5.5 2.6-1.8 4.4-2.2-.9V20.5h-9V9.6l-2.2.9-1.8-4.4z"/></svg>"##;
/// `return`: the ⏎ key, drawn as a shape so it is never clipped.
const ICON_RETURN: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round"><path d="M19 5v7a2 2 0 0 1-2 2H6"/><polyline points="10 9.5 5.5 14 10 18.5"/></svg>"##;

/// A key hint (`KeyCap`): 9 pt, 13 pt in the large layout, faded while the keyboard is
/// elsewhere. ⏎ is drawn as the return symbol, whole.
pub(super) fn key_cap(label: &str, size: f32, dimmed: bool) -> gpui::Div {
    key_cap_on(label, size, dimmed, false)
}

/// A key hint inside a button; `prominent` for an accent-filled one. There it uses a plain
/// white fill and fades by colour, never by opacity, which on a prominent button blended with
/// its label and erased parts of the glyph (SwiftUI efa5c5c0, 52074102).
pub(super) fn key_cap_on(label: &str, size: f32, dimmed: bool, prominent: bool) -> gpui::Div {
    let (fill, stroke, text) = if prominent {
        (
            tint(0xffffff, if dimmed { 0.1 } else { 0.2 }),
            tint(0xffffff, if dimmed { 0.25 } else { 0.45 }),
            tint(0xffffff, if dimmed { 0.55 } else { 1.0 }),
        )
    } else {
        (tint(0xffffff, 0.08), tint(TEXT_SECONDARY, 0.4), rgb(TEXT_SECONDARY))
    };
    let glyph: AnyElement = if label == "⏎" {
        icons::icon(ICON_RETURN, size, TEXT_SECONDARY).text_color(text).into_any_element()
    } else {
        div().child(label.to_string()).into_any_element()
    };
    div()
        .flex_none()
        .flex()
        .items_center()
        .px(px((size * 0.45).max(4.0)))
        .py(px((size * 0.12).max(1.0)))
        .rounded(px((size / 3.0).max(3.0)))
        .border(px(0.5))
        .border_color(stroke)
        .bg(fill)
        .text_size(px(size))
        .line_height(px(size + 3.0))
        .font_weight(gpui::FontWeight::BOLD)
        .text_color(text)
        .when(dimmed && !prominent, |d| d.opacity(0.4))
        .child(glyph)
}

/// What a review queue says about itself; static per queue.
pub(crate) struct ReviewQueueSpec {
    pub id: &'static str,
    pub icon: &'static [u8],
    /// "Face review" / "Review queue". Title, subtitle and legend labels are catalog keys,
    /// translated when drawn.
    pub title: &'static str,
    /// "names and groups to check" / "Write Names puts confirmed names on photos".
    pub subtitle: &'static str,
    /// Key hints under the list.
    pub legend: &'static [(&'static str, &'static str)],
    /// "Show the face review queue (N to check)", for the collapsed strip.
    pub show_help: fn(usize) -> String,
    pub hide_help: fn() -> &'static str,
}

/// This frame's numbers.
pub(crate) struct ReviewQueueFrame {
    pub count: usize,
    /// The browser's filters limit the queue (shows the filter badge).
    pub scope_active: bool,
    pub hidden_by_filter: usize,
    /// The last decision's summary, while it can be undone.
    pub last_step: Option<String>,
    pub has_keyboard: bool,
    pub empty_text: String,
    /// Under the empty text: the face names' write status and Write Names (SwiftUI PR #187).
    pub empty_footer: Option<AnyElement>,
}

/// How the shell reaches the queue's state and answers.
#[derive(Clone, Copy)]
pub(crate) struct ReviewQueueHooks {
    pub state: fn(&mut PhotoApp) -> &mut ReviewQueueShellState,
    pub on_undo: fn(&mut PhotoApp, &mut Window, &mut Context<PhotoApp>),
    /// A click in the queue: it takes the keyboard.
    pub on_activate: fn(&mut PhotoApp, &mut Window, &mut Context<PhotoApp>),
}

pub(crate) const FACE_QUEUE_SPEC: ReviewQueueSpec = ReviewQueueSpec {
    id: "face-review-queue",
    icon: icons::FACE_SCAN,
    title: "Face review",
    subtitle: "names and groups to check",
    legend: &[
        ("↑↓", "move"),
        ("⏎", "yes"),
        ("⌫", "no / new person"),
        ("2–4", "others"),
        ("E", "name"),
        ("U", "unmatched"),
        ("L", "later"),
        ("X", "expand"),
    ],
    show_help: |count| tr!("Show the face review queue (%lld to check)", count),
    hide_help: || tr!("Hide the face review queue"),
};

impl PhotoApp {
    /// The queue sidebar: the collapsed strip, or the resize handle, last-decision bar, header,
    /// list and legend.
    pub(crate) fn render_review_queue_shell(
        &self,
        spec: &'static ReviewQueueSpec,
        frame: ReviewQueueFrame,
        state: &ReviewQueueShellState,
        hooks: ReviewQueueHooks,
        rows: Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = spec.id;
        if state.collapsed && frame.count > 0 {
            let count = frame.count;
            return div()
                .id(SharedString::from(format!("{id}-collapsed")))
                .flex_none()
                .w(px(30.0))
                .h_full()
                .border_l_1()
                .border_color(rgb(BORDER_SUBTLE))
                .bg(rgb(BG_SIDEBAR))
                .pt(px(10.0))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(6.0))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(BG_CARD)))
                .tooltip(make_tooltip(&(spec.show_help)(count)))
                .on_click(cx.listener(move |app, _, _, cx| {
                    (hooks.state)(app).set_collapsed(false);
                    cx.notify();
                }))
                .child(icons::icon(spec.icon, 13.0, TEXT_SECONDARY))
                .child(count_capsule(count))
                .into_any_element();
        }
        let width = state.current_width();
        let dragging = state.drag.is_some();
        let expanded = state.expanded;
        let has_keyboard = frame.has_keyboard;

        let handle = div()
            .id(SharedString::from(format!("{id}-resize")))
            .flex_none()
            .w(px(7.0))
            .h_full()
            .flex()
            .justify_center()
            .cursor(gpui::CursorStyle::ResizeLeftRight)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |app, e: &MouseDownEvent, _, cx| {
                    let s = (hooks.state)(app);
                    s.drag = Some((f32::from(e.position.x), s.current_width()));
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .child(div().h_full().w(px(if dragging { 2.0 } else { 1.0 })).bg(if dragging {
                rgb(ACCENT_BLUE)
            } else {
                rgb(BORDER_SUBTLE)
            }));

        let last_bar = frame.last_step.clone().map(|summary| {
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(8.0))
                .px(px(10.0))
                .py(px(6.0))
                .border_b_1()
                .border_color(rgb(BORDER_SUBTLE))
                .child(icons::icon(icons::CHECK, 11.0, GREEN))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(11.0))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child(summary),
                )
                .child(
                    small_button(SharedString::from(format!("{id}-undo")), tr!("Undo"), false)
                        .tooltip(make_tooltip(undo_decision_help()))
                        .on_click(cx.listener(move |app, _, window, cx| (hooks.on_undo)(app, window, cx))),
                )
        });

        let header = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.0))
            .px(px(10.0))
            .py(px(8.0))
            .bg(rgb(BG_SIDEBAR))
            .border_b_1()
            .border_color(rgb(BORDER_SUBTLE))
            .child(icons::icon(spec.icon, 10.0, TEXT_SECONDARY))
            .child(
                div()
                    .text_size(px(11.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(tr(spec.title)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(10.0))
                    .text_color(rgb(TEXT_MUTED))
                    .child(tr(spec.subtitle)),
            )
            .when(frame.scope_active, |h| {
                h.child(
                    div()
                        .id(SharedString::from(format!("{id}-filter-badge")))
                        .tooltip(make_tooltip(&text::filter_badge_help(frame.hidden_by_filter)))
                        .child(icons::icon(icons::META_FILTER_CIRCLE, 12.0, ACCENT_BLUE)),
                )
            })
            .when(frame.count > 0, |h| h.child(count_capsule(frame.count)))
            .child(
                icon_button(SharedString::from(format!("{id}-expand")), icons::EXPAND, expanded)
                    .tooltip(make_tooltip(if expanded {
                        tr!("Narrow the queue (X)")
                    } else {
                        tr!("Widen the queue to show the zoomed crop next to the whole photo (X)")
                    }))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        (hooks.state)(app).toggle_expanded();
                        cx.notify();
                    })),
            )
            .child(
                icon_button(SharedString::from(format!("{id}-hide")), icons::INSPECTOR_RIGHT, false)
                    .tooltip(make_tooltip((spec.hide_help)()))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        (hooks.state)(app).set_collapsed(true);
                        cx.notify();
                    })),
            );

        let has_footer = frame.count == 0 && frame.empty_footer.is_some();
        let empty = (frame.count == 0 && !frame.empty_text.is_empty()).then(|| {
            div()
                .flex_none()
                .px(px(20.0))
                .pt(px(20.0))
                .pb(px(if has_footer { 8.0 } else { 20.0 }))
                .w_full()
                .flex()
                .justify_center()
                .text_size(px(11.0))
                .text_color(rgb(TEXT_SECONDARY))
                .child(div().text_center().child(frame.empty_text.clone()))
        });

        let list = div()
            .id(SharedString::from(format!("{id}-list")))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&state.scroll)
            .on_scroll(cx.listener(|app, _, _, cx| {
                // Scrolling closes a card's hover preview.
                if app.dismiss_queue_preview() {
                    cx.notify();
                }
            }))
            .p(px(8.0))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .children(rows);

        let legend = (frame.count > 0).then(|| {
            div()
                .flex_none()
                .border_t_1()
                .border_color(rgb(BORDER_SUBTLE))
                .px(px(10.0))
                .py(px(6.0))
                .flex()
                .flex_wrap()
                .gap(px(8.0))
                .when(!has_keyboard, |d| d.opacity(0.45))
                .children(spec.legend.iter().map(|(k, label)| {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(3.0))
                        .child(key_cap(k, 9.0, false))
                        .child(div().text_size(px(10.0)).text_color(rgb(TEXT_SECONDARY)).child(tr(label)))
                }))
        });

        let panel = div()
            .id(SharedString::from(format!("{id}-panel")))
            .w(px(width))
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb(BG_CANVAS))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |app, _, window, cx| (hooks.on_activate)(app, window, cx)),
            )
            .children(last_bar)
            .child(header)
            .children(empty)
            .children(if frame.count == 0 { frame.empty_footer } else { None })
            .child(list)
            .children(legend);

        let mut root = div().flex_none().h_full().flex().child(handle).child(panel);
        if dragging {
            // While resizing, a window-wide layer follows the pointer.
            root = root.child(
                deferred(
                    anchored().position(point(px(0.0), px(0.0))).child(
                        div()
                            .id(SharedString::from(format!("{id}-resize-layer")))
                            .occlude()
                            .w(px(10000.0))
                            .h(px(10000.0))
                            .cursor(gpui::CursorStyle::ResizeLeftRight)
                            .on_mouse_move(cx.listener(move |app, e: &MouseMoveEvent, _, cx| {
                                (hooks.state)(app).drag_to(f32::from(e.position.x));
                                cx.notify();
                            }))
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(move |app, _, _, cx| {
                                    (hooks.state)(app).end_drag();
                                    cx.notify();
                                }),
                            ),
                    ),
                )
                .with_priority(3),
            );
        }
        root.into_any_element()
    }

    // ── The face queue ──────────────────────────────────────────────────────────────────────

    /// The face review queue, when it has something to show.
    pub(super) fn render_face_review_queue(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ws = &self.face_ws;
        let scanning = self.is_scanning_faces && self.face_scan_dir == self.current_dir;
        let last_step = self
            .faces_core
            .review
            .last_step(&self.face_db, scanning)
            .map(|s| s.summary.clone());
        if !ws.queue_has_content(last_step.is_some()) {
            return None;
        }
        let has_keyboard = ws.keyboard_area == FaceKeyboardArea::Queue;
        let hidden = ws.hidden_by_filter();
        let frame = ReviewQueueFrame {
            count: ws.items.len(),
            scope_active: ws.scope_active,
            hidden_by_filter: hidden,
            last_step,
            has_keyboard,
            empty_text: text::empty_text(hidden),
            empty_footer: if ws.items.is_empty() { self.render_face_queue_write_status(cx) } else { None },
        };
        let rows: Vec<AnyElement> = ws
            .items
            .iter()
            .enumerate()
            .map(|(i, item)| self.render_face_review_row(i, item, has_keyboard, cx))
            .collect();
        let hooks = ReviewQueueHooks {
            state: |app| &mut app.face_ws.queue,
            on_undo: |app, _, cx| app.undo_face_review(cx),
            on_activate: |app, _, cx| {
                if app.face_ws.keyboard_area != FaceKeyboardArea::Queue {
                    app.face_ws.keyboard_area = FaceKeyboardArea::Queue;
                    app.reveal_focused_review_group();
                    cx.notify();
                }
            },
        };
        Some(self.render_review_queue_shell(&FACE_QUEUE_SPEC, frame, &ws.queue, hooks, rows, cx))
    }

    fn render_face_review_row(
        &self,
        index: usize,
        item: &FaceReviewItem,
        has_keyboard: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ws = &self.face_ws;
        let item_id = item.id();
        let is_active = ws.queue_focus.as_deref() == Some(item_id.as_str());
        let large = is_active && ws.queue.expanded;
        let name_of = |g| self.face_db.cluster(g).and_then(|c| c.name.clone());
        let title = text::title(item, &name_of);
        let explanation = text::explanation_with_jerseys(item, self.review_group_face_count(item));
        let marks = text::jersey_marks(item);
        let subject = self.review_subject_faces(item);
        let row_id = SharedString::from(format!("face-review-row-{index}"));
        let activate_id = item_id.clone();

        let body: AnyElement = if !is_active {
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(8.0))
                        .child(match subject.first().copied() {
                            Some(face) => self
                                .with_queue_preview(
                                    div()
                                        .id(SharedString::from(format!("rq-face-{index}")))
                                        .child(self.review_thumb(Some(face), 48.0)),
                                    QueuePreview::FaceContext(face),
                                    cx,
                                )
                                .into_any_element(),
                            None => self.review_thumb(None, 48.0).into_any_element(),
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(12.0))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.0))
                                        .text_color(rgb(TEXT_SECONDARY))
                                        .line_clamp(2)
                                        .child(explanation),
                                ),
                        ),
                )
                .child(self.render_review_actions(item, false, false, has_keyboard, cx))
                .into_any_element()
        } else {
            let text_block = div()
                .flex()
                .flex_col()
                .gap(px(if large { 6.0 } else { 2.0 }))
                .child(
                    div()
                        .text_size(px(if large { 17.0 } else { 12.0 }))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(title),
                )
                .child(
                    div()
                        .text_size(px(if large { 12.0 } else { 11.0 }))
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(explanation),
                );
            let faces = self.render_review_zoomed_faces(item, &subject, if large { 150.0 } else { 96.0 }, large, cx);
            let actions = self.render_review_actions(item, true, large, has_keyboard, cx);
            if large {
                let focus_face = self.faces_core.review.focus_face_id(&self.face_db, item);
                div()
                    .flex()
                    .items_start()
                    .gap(px(12.0))
                    .child(
                        div()
                            .w(px(300.0))
                            .flex_none()
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .child(faces)
                            .child(text_block)
                            .child(actions),
                    )
                    .children(focus_face.map(|face| {
                        let open_face = face;
                        div()
                            .id(SharedString::from(format!("face-review-photo-{index}")))
                            .flex_1()
                            .min_w_0()
                            .tooltip(make_tooltip(tr!("Double-click to open the photo")))
                            .on_click(cx.listener(move |app, e: &gpui::ClickEvent, window, cx| {
                                if e.click_count() >= 2 {
                                    app.open_face_photo(open_face, window, cx);
                                }
                            }))
                            .child(self.render_face_photo_context(face, None, 420.0, &marks))
                    }))
                    .into_any_element()
            } else {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(faces)
                    .child(text_block)
                    .child(actions)
                    .into_any_element()
            }
        };

        div()
            .id(row_id)
            .w_full()
            .p(px(8.0))
            .rounded(px(8.0))
            .when(is_active, |d| {
                d.bg(tint(ACCENT_BLUE, if has_keyboard { 0.15 } else { 0.05 }))
                    .border(px(1.5))
                    .border_color(tint(ACCENT_BLUE, if has_keyboard { 1.0 } else { 0.35 }))
            })
            .when(!is_active, |d| d.bg(tint(0xffffff, 0.04)))
            .on_click(cx.listener(move |app, _, _, cx| {
                app.face_ws.keyboard_area = FaceKeyboardArea::Queue;
                app.set_face_queue_focus(Some(activate_id.clone()));
                cx.notify();
            }))
            .child(body)
            .into_any_element()
    }

    /// A face crop for the queue: the stored thumbnail, or a placeholder.
    pub(super) fn review_thumb(&self, face: Option<FaceId>, size: f32) -> gpui::Div {
        let radius = (size * 0.08).max(3.0);
        let image = face.and_then(|f| self.face_thumb(f));
        div()
            .flex_none()
            .size(px(size))
            .rounded(px(radius))
            .overflow_hidden()
            .bg(tint(0xffffff, 0.06))
            .flex()
            .items_center()
            .justify_center()
            .child(match image {
                Some(image) => img(image)
                    .size(px(size))
                    .object_fit(ObjectFit::Cover)
                    .into_any_element(),
                None => icons::icon(icons::PERSON_PLUS, (size * 0.35).max(8.0), TEXT_MUTED).into_any_element(),
            })
    }

    fn person_thumb(&self, person: FaceId, size: f32) -> gpui::Div {
        let radius = (size * 0.08).max(3.0);
        div()
            .flex_none()
            .size(px(size))
            .rounded(px(radius))
            .overflow_hidden()
            .bg(tint(0xffffff, 0.06))
            .flex()
            .items_center()
            .justify_center()
            .child(match self.face_ws.person_thumbs.get(&person).cloned() {
                Some(image) => img(image)
                    .size(px(size))
                    .object_fit(ObjectFit::Cover)
                    .into_any_element(),
                None => icons::icon(icons::FACE_SCAN, (size * 0.4).max(8.0), TEXT_MUTED).into_any_element(),
            })
    }

    /// Shows a preview beside `el` while the pointer rests on it (`hoverPreview`). It sits in a
    /// deferred overlay, so it never takes the keyboard from the queue.
    fn with_queue_preview(
        &self,
        el: gpui::Stateful<gpui::Div>,
        target: QueuePreview,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let el = el.on_hover(cx.listener(move |app, hovered: &bool, _, cx| {
            app.queue_preview_hovered(target, *hovered, cx)
        }));
        if self.open_queue_preview() != Some(target) {
            return el;
        }
        let content: Option<AnyElement> = match target {
            QueuePreview::FaceContext(face) => self.render_face_context_preview(face),
            QueuePreview::Photo(face) => {
                let marks = self.face_ws.focused_item().map(text::jersey_marks).unwrap_or_default();
                Some(
                    div()
                        .w(px(464.0))
                        .child(self.render_face_photo_context(face, Some(464.0), 380.0, &marks))
                        .into_any_element(),
                )
            }
            QueuePreview::KnownPerson(person) => Some(self.person_thumb(person, 220.0).into_any_element()),
        };
        let Some(content) = content else { return el };
        el.child(
            deferred(
                anchored()
                    .anchor(gpui::Anchor::TopRight)
                    .offset(point(px(-12.0), px(0.0)))
                    .snap_to_window_with_margin(px(8.0))
                    .child(
                        div()
                            .p(px(if matches!(target, QueuePreview::Photo(_)) { 8.0 } else { 6.0 }))
                            .rounded(px(8.0))
                            .bg(rgb(0x232328))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .shadow_lg()
                            .child(content),
                    ),
            )
            .with_priority(2),
        )
    }

    /// The face in question with some room around it, to judge the hairline, ears and shirt
    /// too; the tight face crop stands in until the wider one is ready (`FaceFrameThumbnail`).
    fn face_frame_thumb(&self, face: Option<FaceId>, size: f32) -> gpui::Div {
        let Some(frame) = face.and_then(|f| self.sports.ui.crop(CropKind::FaceFrame, &f.to_string())) else {
            return self.review_thumb(face, size);
        };
        div()
            .flex_none()
            .size(px(size))
            .rounded(px((size * 0.08).max(3.0)))
            .overflow_hidden()
            .child(img(frame).size(px(size)).object_fit(ObjectFit::Cover))
    }

    /// The shirt number as read from the photo, so a misread ("6" for "8") is easy to spot
    /// (`JerseyNumberReviewThumbnail`).
    fn shirt_thumb(&self, hint: &JerseyHint, size: f32) -> gpui::Div {
        let base = div()
            .flex_none()
            .size(px(size))
            .rounded(px((size * 0.08).max(3.0)))
            .overflow_hidden();
        match self.sports.ui.crop(CropKind::Shirt, &shirt_crop_id(hint)) {
            Some(image) => base.child(img(image).size(px(size)).object_fit(ObjectFit::Cover)),
            None => base
                .bg(tint(0xffffff, 0.06))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px((size * 0.3).max(10.0)))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(format!("#{}", hint.number)),
        }
    }

    /// How many faces the question's group has, for "under 3 of its 5 faces".
    pub(super) fn review_group_face_count(&self, item: &FaceReviewItem) -> usize {
        let group = item.group_id();
        self.face_db.detections.iter().filter(|d| d.cluster_id == group).count()
    }

    /// The zoomed face with the faces it is compared with (`zoomedFaces`).
    fn render_review_zoomed_faces(
        &self,
        item: &FaceReviewItem,
        subject: &[FaceId],
        size: f32,
        large: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let focus = self.faces_core.review.focus_face_id(&self.face_db, item);
        let subject_el = {
            let open = focus;
            let el = div()
                .id("face-review-subject")
                .cursor_pointer()
                .tooltip(make_tooltip(tr!("Double-click to open the photo (Space)")))
                // A click makes the card active (the row's own click); the second click of a
                // double-click opens the photo (SwiftUI PR #191 `reviewCardClick`).
                .on_click(cx.listener(move |app, e: &gpui::ClickEvent, window, cx| {
                    if e.click_count() >= 2
                        && let Some(face) = open
                    {
                        app.open_face_photo(face, window, cx);
                    }
                }))
                .child(self.face_frame_thumb(subject.first().copied(), size));
            // The narrow queue has no room for the photo, so resting the pointer on the face
            // shows it; the wide queue shows the photo beside the card already.
            match focus {
                Some(face) if !large => self.with_queue_preview(el, QueuePreview::Photo(face), cx),
                _ => el,
            }
        };
        let people = self.review_item_people(item);
        let shirt = text::shown_shirt(item);
        let kp_pictures = (!people.is_empty() || shirt.is_some()).then(|| {
            let mut col = div().flex().flex_col().gap(px(6.0));
            if let Some(shirt) = shirt {
                col = col.child(
                    div()
                        .id("face-review-shirt")
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .tooltip(make_tooltip(&tr!(
                            "%@ wears #%lld on the team sheet.",
                            shirt.player_name.as_str(),
                            shirt.number
                        )))
                        .child(
                            div()
                                .truncate()
                                .text_size(px(10.0))
                                .text_color(rgb(TEXT_SECONDARY))
                                .child(tr!("Shirt #%lld", shirt.number)),
                        )
                        .child(self.shirt_thumb(shirt, size * 0.45)),
                );
            }
            if let crate::face_review::FaceReviewKind::AutoNamed { .. }
            | crate::face_review::FaceReviewKind::KnownPerson(_) = item.kind
                && let Some(first) = people.first()
            {
                col = col.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(10.0))
                                .text_color(rgb(TEXT_SECONDARY))
                                .child(tr!("Known People")),
                        )
                        .child(self.with_queue_preview(
                            div().id("rq-kp-first").child(self.person_thumb(*first, size * 0.45)),
                            QueuePreview::KnownPerson(*first),
                            cx,
                        )),
                );
            }
            if let crate::face_review::FaceReviewKind::KnownPerson(s) = &item.kind {
                for alt in s.alternatives.iter().take(2) {
                    col = col.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(10.0))
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .child(tr!("Or %@", alt.person_name.as_str())),
                            )
                            .child(self.with_queue_preview(
                                div()
                                    .id(SharedString::from(format!("rq-kp-{}", alt.person_id)))
                                    .child(self.person_thumb(alt.person_id, size * 0.32)),
                                QueuePreview::KnownPerson(alt.person_id),
                                cx,
                            )),
                    );
                }
            }
            col
        });
        let comparisons = self.review_comparisons(item);
        let strips = (subject.len() > 1 || !comparisons.is_empty()).then(|| {
            let strip = |label: String, faces: &[FaceId], cx: &mut Context<Self>| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(10.0))
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(label),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(3.0))
                            .children(faces.iter().map(|f| {
                                // Resting the pointer on a small face shows it larger with its
                                // surroundings, as in the group grid.
                                self.with_queue_preview(
                                    div()
                                        .id(SharedString::from(format!("rq-strip-{f}")))
                                        .child(self.review_thumb(Some(*f), size * 0.32)),
                                    QueuePreview::FaceContext(*f),
                                    cx,
                                )
                            })),
                    )
            };
            let mut col = div().flex().flex_col().gap(px(6.0));
            if subject.len() > 1 {
                col = col.child(strip(tr!("More from this group").to_string(), &subject[1..], cx));
            }
            for (label, faces) in &comparisons {
                col = col.child(strip(label.clone(), faces, cx));
            }
            col
        });
        if large {
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(10.0))
                        .child(subject_el)
                        .children(kp_pictures),
                )
                .children(strips)
                .into_any_element()
        } else {
            div()
                .flex()
                .items_start()
                .gap(px(10.0))
                .child(subject_el)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .children(kp_pictures)
                        .children(strips),
                )
                .into_any_element()
        }
    }

    /// The answer buttons, or the name field while naming.
    fn render_review_actions(
        &self,
        item: &FaceReviewItem,
        is_active: bool,
        large: bool,
        has_keyboard: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let naming = self.faces_core.review.naming(&self.face_db, item);
        let item_id = item.id();
        if is_active
            && self.face_ws.queue_naming.as_deref() == Some(item_id.as_str())
            && let Some(naming) = naming
        {
            return self.render_review_name_field(naming, large, has_keyboard, cx);
        }
        let key_size = if large { 13.0 } else { 9.0 };
        let button = |id: String, label: String, icon: &'static [u8], key: &str, prominent: bool| {
            let mut b = div()
                .id(SharedString::from(id))
                .flex()
                .items_center()
                .gap(px(if large { 6.0 } else { 4.0 }))
                .px(px(if large { 10.0 } else { 7.0 }))
                .py(px(if large { 5.0 } else { 2.5 }))
                .rounded(px(5.0))
                .cursor_pointer()
                .text_size(px(if large { 13.0 } else { 11.0 }))
                .child(icons::icon(
                    icon,
                    if large { 13.0 } else { 10.0 },
                    if prominent { 0xffffff } else { TEXT_PRIMARY },
                ))
                .child(div().truncate().child(label));
            b = if prominent {
                b.bg(rgb(ACCENT_BLUE))
                    .text_color(rgb(0xffffff))
                    .hover(|s| s.bg(rgb(0x2563eb)))
            } else {
                b.bg(rgb(BG_CARD))
                    .border_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
            };
            if is_active {
                b = b.child(key_cap_on(key, key_size, !has_keyboard, prominent));
            }
            b
        };
        let row_key = item_id.replace([':', '-'], "_");
        let mut buttons: Vec<AnyElement> = Vec::new();
        {
            let item = item.clone();
            buttons.push(
                button(
                    format!("rq-yes-{row_key}"),
                    text::accept_label(&item),
                    icons::CHECK,
                    "⏎",
                    true,
                )
                .on_click(cx.listener(move |app, _, _, cx| app.decide_face_review(&item, cx, |r, i| r.accept(i))))
                .into_any_element(),
            );
        }
        let group_face_count = self.review_group_face_count(item);
        for (n, alt) in item.alternatives().into_iter().take(3).enumerate() {
            let item = item.clone();
            let existing = crate::face_review::group_named(&self.face_db, &alt.name);
            let help = text::alternative_help_in(&item, &alt, naming, existing, group_face_count);
            let label = text::alternative_label(&item, &alt);
            buttons.push(
                button(
                    format!("rq-alt{n}-{row_key}"),
                    label,
                    if alt.jersey.is_some() { ICON_TSHIRT } else { icons::ARROW_RIGHT },
                    &(n + 2).to_string(),
                    false,
                )
                .tooltip(make_tooltip(&help))
                .on_click(cx.listener(move |app, _, _, cx| {
                    let alt = alt.clone();
                    app.decide_face_review(&item, cx, move |r, i| r.choose_alternative(&alt, i))
                }))
                .into_any_element(),
            );
        }
        if let Some(naming) = naming {
            let item = item.clone();
            buttons.push(
                button(
                    format!("rq-name-{row_key}"),
                    text::naming_label(naming).to_string(),
                    icons::PEN_LINE,
                    "E",
                    false,
                )
                .tooltip(make_tooltip(text::naming_help(naming)))
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.face_ws.keyboard_area = FaceKeyboardArea::Queue;
                    app.start_face_queue_naming(&item);
                    cx.notify();
                }))
                .into_any_element(),
            );
        }
        {
            let item = item.clone();
            let icon = if item.is_about_one_face() {
                icons::PERSON_PLUS
            } else {
                icons::CLOSE_X
            };
            buttons.push(
                button(
                    format!("rq-no-{row_key}"),
                    text::decline_label(&item).to_string(),
                    icon,
                    "⌫",
                    false,
                )
                .tooltip(make_tooltip(text::decline_help(&item)))
                .on_click(cx.listener(move |app, _, _, cx| app.decline_review_item(&item, cx)))
                .into_any_element(),
            );
        }
        if item.is_about_one_face() {
            let item = item.clone();
            buttons.push(
                button(
                    format!("rq-unm-{row_key}"),
                    text::unmatched_label(&item).to_string(),
                    icons::FACE_MORE,
                    "U",
                    false,
                )
                .tooltip(make_tooltip(text::unmatched_help(&item)))
                .on_click(cx.listener(move |app, _, _, cx| app.decide_face_review(&item, cx, |r, i| r.reject(i))))
                .into_any_element(),
            );
        }
        if is_active {
            let item = item.clone();
            buttons.push(
                button(
                    format!("rq-later-{row_key}"),
                    tr!("Decide later").to_string(),
                    ICON_DECIDE_LATER,
                    "L",
                    false,
                )
                .tooltip(make_tooltip(tr!("Not sure yet: move this question to the end of the queue (L)")))
                .on_click(cx.listener(move |app, _, _, cx| app.decide_face_review_later(&item, cx)))
                .into_any_element(),
            );
        }
        div()
            .w_full()
            .flex()
            .flex_wrap()
            .gap(px(6.0))
            .children(buttons)
            .into_any_element()
    }

    /// Typing the name in place of the buttons (`nameField`).
    fn render_review_name_field(
        &self,
        naming: FaceReviewNaming,
        large: bool,
        has_keyboard: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key_size = if large { 13.0 } else { 9.0 };
        let focused = self.active_input == Some(InputFieldId::FaceReviewName);
        let buf = &self.face_ws.queue_name_buf;
        let field = div()
            .id("face-review-name-field")
            .h(px(if large { 28.0 } else { 22.0 }))
            .px(px(6.0))
            .flex()
            .items_center()
            .rounded(px(4.0))
            .bg(rgb(BG_INPUT))
            .border_1()
            .border_color(if focused { rgb(ACCENT_BLUE) } else { rgb(BORDER_SUBTLE) })
            .text_size(px(if large { 14.0 } else { 11.0 }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|app, _, _, cx| {
                    app.active_input = Some(InputFieldId::FaceReviewName);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .child(if buf.value.is_empty() && !focused {
                div().text_color(rgb(TEXT_MUTED)).child(tr!("Name")).into_any_element()
            } else if buf.value.is_empty() {
                div()
                    .flex()
                    .child(buf.display_with_caret(true))
                    .child(div().text_color(rgb(TEXT_MUTED)).child(tr!("Name")))
                    .into_any_element()
            } else {
                div().child(buf.display_with_caret(focused)).into_any_element()
            });
        let excluding = (naming == FaceReviewNaming::NameGroup)
            .then(|| self.face_ws.focused_item().map(|i| i.group_id()))
            .flatten();
        let suggestions = focused
            .then(|| self.render_name_suggestions(InputFieldId::FaceReviewName, &buf.value, excluding, cx))
            .flatten();
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .text_size(px(if large { 12.0 } else { 10.5 }))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(text::naming_prompt(naming)),
            )
            .child(field)
            .children(suggestions)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(key_cap("⏎", key_size, !has_keyboard && !focused))
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(text::naming_commit_hint(naming)),
                    )
                    .child(key_cap("esc", key_size, !has_keyboard && !focused))
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(rgb(TEXT_SECONDARY))
                            .child("cancel"),
                    ),
            )
            .into_any_element()
    }

    /// The suggestion panel under a name field, anchored below it.
    pub(super) fn render_name_suggestions(
        &self,
        field: InputFieldId,
        value: &str,
        excluding: Option<crate::face_id::GroupId>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.name_suggestions_visible(value) {
            return None;
        }
        let (rows, highlight) = self.face_name_suggestions(value, excluding);
        if rows.is_empty() {
            return None;
        }
        let list = div()
            .id("face-name-suggestions")
            .occlude()
            .min_w(px(200.0))
            .max_w(px(320.0))
            .py(px(4.0))
            .rounded(px(6.0))
            .bg(rgb(0x232328))
            .border_1()
            .border_color(rgb(BORDER_SUBTLE))
            .shadow_lg()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .children(rows.into_iter().enumerate().map(|(i, row)| {
                let name = row.canonical.clone();
                div()
                    .id(SharedString::from(format!("face-name-sugg-{i}")))
                    .px(px(8.0))
                    .py(px(3.0))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .text_size(px(11.5))
                    .cursor_pointer()
                    .when(highlight == Some(i), |d| d.bg(tint(ACCENT_BLUE, 0.6)))
                    .hover(|s| s.bg(tint(ACCENT_BLUE, 0.35)))
                    .when_some(row.badge.clone(), |d, badge| {
                        d.child(
                            div()
                                .px(px(4.0))
                                .rounded(px(3.0))
                                .bg(tint(0xffffff, 0.1))
                                .text_size(px(9.5))
                                .font_family("Menlo")
                                .text_color(rgb(TEXT_SECONDARY))
                                .child(badge),
                        )
                    })
                    .child(
                        div()
                            .truncate()
                            .text_color(if row.dimmed { rgb(TEXT_MUTED) } else { rgb(TEXT_PRIMARY) })
                            .child(row.canonical),
                    )
                    .on_click(cx.listener(move |app, _, window, cx| {
                        app.commit_face_name_field(field, &name, window, cx);
                        cx.notify();
                    }))
            }));
        Some(
            deferred(
                anchored()
                    .snap_to_window_with_margin(px(8.0))
                    .child(div().pt(px(2.0)).child(list)),
            )
            .with_priority(3)
            .into_any_element(),
        )
    }

    /// The whole photo with the face boxed in yellow and the other faces outlined
    /// (`FacePhotoContext`). `width` fixes the width; otherwise it fills its container.
    pub(super) fn render_face_photo_context(
        &self,
        face: FaceId,
        width: Option<f32>,
        max_height: f32,
        jersey_marks: &[&JerseyHint],
    ) -> AnyElement {
        let Some(preview) = self.face_photo_preview(face) else {
            return div()
                .h(px(160.0))
                .w_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(10.0))
                .text_color(rgb(TEXT_MUTED))
                .child(tr!("Loading photo…"))
                .into_any_element();
        };
        let aspect = preview.width as f32 / preview.height.max(1) as f32;
        let w = width.unwrap_or_else(|| {
            let queue_w = self.face_ws.queue.current_width();
            (queue_w - 300.0 - 12.0 - 40.0).max(200.0)
        });
        let (mut w, mut h) = (w, w / aspect);
        if h > max_height {
            h = max_height;
            w = h * aspect;
        }
        let Some(subject) = self.face_db.detection(face) else {
            return div().into_any_element();
        };
        let photo = subject.photo_name.clone();
        let others: Vec<(crate::faces::FaceBox, Option<String>)> = self
            .face_db
            .detections
            .iter()
            .filter(|d| d.photo_name == photo && d.id != face)
            .map(|d| (d.bbox, self.face_db.cluster(d.cluster_id).and_then(|c| c.name.clone())))
            .collect();
        let rect_at = |b: crate::faces::FaceBox, min: f32| {
            let bw = (b.w * w).max(min);
            let bh = (b.h * h).max(min);
            let cx_ = (b.x + b.w / 2.0) * w;
            let cy_ = (b.y + b.h / 2.0) * h;
            (cx_ - bw / 2.0, cy_ - bh / 2.0, bw, bh)
        };
        let mut layer = div()
            .relative()
            .w(px(w))
            .h(px(h))
            .rounded(px(8.0))
            .overflow_hidden()
            .child(img(preview.image.clone()).absolute().top_0().left_0().w(px(w)).h(px(h)));
        for (b, name) in others {
            let (x, y, bw, bh) = rect_at(b, 8.0);
            layer = layer.child(
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(bw))
                    .h(px(bh))
                    .border(px(1.5))
                    .border_dashed()
                    .border_color(tint(0xffffff, 0.7)),
            );
            if let Some(name) = name {
                layer = layer.child(
                    div()
                        .absolute()
                        .left(px(x))
                        .top(px((y - 16.0).max(0.0)))
                        .px(px(4.0))
                        .rounded_full()
                        .bg(tint(0x000000, 0.65))
                        .text_size(px(9.0))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(0xffffff))
                        .child(name),
                );
            }
        }
        let (x, y, bw, bh) = rect_at(subject.bbox, 10.0);
        layer = layer.child(
            div()
                .absolute()
                .left(px(x - 1.0))
                .top(px(y - 1.0))
                .w(px(bw + 2.0))
                .h(px(bh + 2.0))
                .border(px(4.0))
                .border_color(tint(0x000000, 0.7))
                .child(div().size_full().border(px(2.0)).border_color(rgb(YELLOW))),
        );
        // The shirt numbers the card mentions, boxed with the player they point to.
        for mark in jersey_marks.iter().filter(|m| m.photo == photo) {
            let b = mark.number_box;
            let bw = (b.w as f32 * w).max(8.0);
            let bh = (b.h as f32 * h).max(8.0);
            let mx = (b.x + b.w / 2.0) as f32 * w;
            let my = (1.0 - (b.y + b.h / 2.0) as f32) * h;
            let (x, y) = (mx - bw / 2.0, my - bh / 2.0);
            layer = layer
                .child(
                    div()
                        .absolute()
                        .left(px(x))
                        .top(px(y))
                        .w(px(bw))
                        .h(px(bh))
                        .border(px(3.0))
                        .border_color(tint(0x000000, 0.6))
                        .child(div().size_full().border(px(1.5)).border_color(rgb(ORANGE))),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(mx - 60.0))
                        .top(px(y + bh + 2.0))
                        .w(px(120.0))
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .px(px(4.0))
                                .py(px(1.0))
                                .rounded_full()
                                .bg(tint(ORANGE, 0.9))
                                .text_size(px(9.0))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(0x000000))
                                .whitespace_nowrap()
                                .child(format!("#{} {}", mark.number, mark.player_name)),
                        ),
                );
        }
        layer.into_any_element()
    }
}

/// "Undo this decision (⌘Z)", or Ctrl+Z off the Mac.
fn undo_decision_help() -> &'static str {
    if cfg!(target_os = "macos") {
        tr!("Undo this decision (⌘Z)")
    } else {
        tr!("Undo this decision (Ctrl+Z)")
    }
}

fn count_capsule(count: usize) -> gpui::Div {
    div()
        .px(px(6.0))
        .py(px(1.0))
        .rounded_full()
        .bg(rgb(ACCENT_BLUE))
        .text_size(px(10.0))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(rgb(0xffffff))
        .child(count.to_string())
}

pub(super) fn small_button(id: SharedString, label: &str, prominent: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .px(px(8.0))
        .py(px(2.0))
        .rounded(px(4.0))
        .cursor_pointer()
        .text_size(px(11.0))
        .when(prominent, |d| {
            d.bg(rgb(ACCENT_BLUE))
                .text_color(rgb(0xffffff))
                .hover(|s| s.bg(rgb(0x2563eb)))
        })
        .when(!prominent, |d| {
            d.bg(rgb(BG_CARD))
                .border_1()
                .border_color(rgb(BORDER_SUBTLE))
                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
        })
        .child(label.to_string())
}

pub(super) fn icon_button(id: SharedString, icon: &'static [u8], active: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_none()
        .p(px(3.0))
        .rounded(px(4.0))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
        .when(active, |d| d.bg(rgb(BG_CARD)))
        .child(icons::icon(icon, 12.0, TEXT_SECONDARY))
}
