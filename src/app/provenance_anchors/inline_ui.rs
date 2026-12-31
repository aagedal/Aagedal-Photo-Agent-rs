//! The provenance overlay drawn inside a field (SwiftUI `ProvenanceDrawingNSTextView`): accent
//! underlines and anchor dots, the hover card (`VariableProvenanceHoverCard`) with Update,
//! ← / →, "Move to Caret" and Detach, clicking either half of an anchor dot to type before or
//! after it, and dragging the dot to a new offset with a drop line and token pill.

use super::*;
use crate::variable_provenance::VariableProvenanceSpan;
use gpui::{
    AnyElement, DispatchPhase, HighlightStyle, Hsla, StyledText, TextLayout, UnderlineStyle,
    anchored, deferred,
};
use std::time::Duration;

/// SwiftUI waits this long before showing a card, so sweeping the pointer doesn't flash one.
const HOVER_OPEN_DELAY: Duration = Duration::from_millis(180);
/// …and switches this fast once a card is already open.
const HOVER_SWITCH_DELAY: Duration = Duration::from_millis(40);
/// Grace period to move the pointer from the text into the card.
const HOVER_CLOSE_DELAY: Duration = Duration::from_millis(220);
/// An anchor drag starts after the pointer moved this far (SwiftUI `mouseDragged`).
const DRAG_THRESHOLD: f32 = 4.0;
/// Extra hit slop around a narrow anchor dot (SwiftUI insets its hit rect by 2 pt).
const ANCHOR_SLOP: f32 = 2.0;

/// The hover card shown for a tracked span.
#[derive(Clone, Debug)]
struct HoverCard {
    field_key: &'static str,
    span_id: String,
    /// Window position just below the span's first character.
    at: Point<Pixels>,
    /// The focused field's caret when the card opened (SwiftUI captures it the same way).
    caret: Option<usize>,
}

/// An anchor dot under a pressed mouse button: a click until it moves 4 px, then a drag.
#[derive(Clone, Debug)]
struct AnchorDrag {
    field_id: InputFieldId,
    field_key: &'static str,
    span_id: String,
    token: String,
    location: usize,
    stack_index: usize,
    /// Whether the press landed on the dot's right half (type after it on click).
    after_half: bool,
    start: Point<Pixels>,
    dragging: bool,
    /// Source offset under the pointer, with the drop line's top-left relative to the text.
    drop: Option<(usize, Point<Pixels>)>,
}

#[derive(Default)]
pub(crate) struct AnchorUiState {
    /// `(field_key, span_id)` under the pointer.
    hovered: Option<(&'static str, String)>,
    card: Option<HoverCard>,
    pointer_in_card: bool,
    /// Bumped to cancel pending open / close timers.
    generation: u64,
    drag: Option<AnchorDrag>,
}

/// One frame of a field's drawn text, kept by the mouse handlers registered for that frame.
/// Those handlers only run after the frame painted, so `layout` is always measured by then.
struct InlineFrame {
    field_id: InputFieldId,
    field_key: &'static str,
    source: String,
    spans: Vec<VariableProvenanceSpan>,
    drawn: InlineProvenance,
    layout: TextLayout,
}

/// What the pointer is over.
struct Hit {
    span: usize,
    display: std::ops::Range<usize>,
    /// For an empty anchor: its order among anchors at the same offset.
    stack_index: Option<usize>,
}

impl InlineFrame {
    fn glyph_at(&self, pos: Point<Pixels>) -> Option<usize> {
        self.layout.index_for_position(pos).ok()
    }

    fn hit(&self, pos: Point<Pixels>) -> Option<Hit> {
        let probes = [
            pos,
            point(pos.x - px(ANCHOR_SLOP), pos.y),
            point(pos.x + px(ANCHOR_SLOP), pos.y),
        ];
        for probe in probes {
            let Some(ix) = self.glyph_at(probe) else { continue };
            for (k, (range, _)) in self.drawn.anchors.iter().enumerate() {
                if range.contains(&ix) {
                    let span = self.drawn.anchor_spans[k];
                    let location = self.spans[span].location;
                    let stack_index = self.drawn.anchor_spans[..k]
                        .iter()
                        .filter(|&&other| self.spans[other].location == location)
                        .count();
                    return Some(Hit { span, display: range.clone(), stack_index: Some(stack_index) });
                }
            }
        }
        let ix = self.glyph_at(pos)?;
        self.drawn
            .spans
            .iter()
            .zip(&self.drawn.span_spans)
            .find(|((range, _), _)| range.contains(&ix))
            .map(|((range, _), &span)| Hit { span, display: range.clone(), stack_index: None })
    }

    /// Window position of a display offset (top of its line).
    fn position(&self, display: usize) -> Option<Point<Pixels>> {
        self.layout.position_for_index(display)
    }

    /// Below the start of a hit, for the hover card.
    fn card_point(&self, hit: &Hit) -> Option<Point<Pixels>> {
        let top = self.position(hit.display.start)?;
        Some(point(top.x, top.y + self.layout.line_height()))
    }

    fn after_half(&self, hit: &Hit, pos: Point<Pixels>) -> bool {
        match (self.position(hit.display.start), self.position(hit.display.end)) {
            (Some(a), Some(b)) if a.y == b.y => pos.x >= (a.x + b.x) / 2.0,
            _ => false,
        }
    }

    /// The source offset to drop an anchor at for a pointer position: the nearest character
    /// boundary, snapped to a grapheme (SwiftUI `utf16OffsetForDrop`), with where to draw the
    /// drop line relative to the text's origin.
    fn drop_target(&self, pos: Point<Pixels>) -> Option<(usize, Point<Pixels>)> {
        let display = closest_index(&self.layout, pos);
        let source = snap_to_grapheme(&self.source, self.drawn.source_offset(display));
        let at = self.position(self.drawn.display_offset(source, false))?;
        Some((source, at - self.layout.bounds().origin))
    }
}

/// The character boundary in `layout` closest to `pos` (gpui's `index_for_position` returns the
/// glyph under the pointer instead).
fn closest_index(layout: &TextLayout, pos: Point<Pixels>) -> usize {
    let bounds = layout.bounds();
    let line_height = layout.line_height();
    if pos.y < bounds.top() {
        return 0;
    }
    let lines = layout.line_layouts();
    let mut origin = bounds.origin;
    let mut start = 0;
    for (i, line) in lines.iter().enumerate() {
        let height = line.size(line_height).height;
        let bottom = origin.y + height;
        if pos.y > bottom && i + 1 < lines.len() {
            origin.y = bottom;
            start += line.len() + 1;
            continue;
        }
        let mut within = pos - origin;
        // Below the last line counts as on it.
        within.y = within.y.min(height - px(1.0)).max(px(0.0));
        let ix = line
            .closest_index_for_position(within, line_height)
            .unwrap_or_else(|ix| ix);
        return start + ix.min(line.len());
    }
    start
}

/// The grapheme boundary of `text` nearest to byte offset `at`.
pub(crate) fn snap_to_grapheme(text: &str, at: usize) -> usize {
    use unicode_segmentation::UnicodeSegmentation;
    let at = at.min(text.len());
    for (start, g) in text.grapheme_indices(true) {
        let end = start + g.len();
        if at <= start {
            return start;
        }
        if at < end {
            return if at - start <= end - at { start } else { end };
        }
    }
    text.len()
}

impl PhotoApp {
    /// The field's text with its tracked variables drawn in (SwiftUI's overlay): accent
    /// underlines for live spans and markers for empty anchors, orange when stale, with the hover
    /// card and anchor clicks and drags. `None` when the overlay is off or the field has nothing
    /// tracked; a selection keeps the plain view.
    pub(in crate::app) fn render_inline_provenance(
        &self,
        field_id: InputFieldId,
        buf: &TextFieldBuffer,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.show_variable_provenance_overlay || (focused && buf.selected_range().is_some()) {
            return None;
        }
        let field_key = Self::provenance_field_key(field_id)?;
        let spans = self.aligned_provenance_spans(field_key, &buf.value);
        if spans.is_empty() {
            return None;
        }
        let state = &self.provenance_anchors;
        let ui = &state.ui;
        let staleness = state.staleness.borrow();
        let tagged: Vec<_> = spans
            .iter()
            .map(|s| (s, staleness.get(&s.id).is_some_and(|st| st.is_stale())))
            .collect();
        let caret = focused.then(|| {
            let at = buf.cursor_byte();
            let count = spans.iter().filter(|s| s.is_empty_anchor() && s.location == at).count();
            (at, state.slot_at(field_key, &buf.value, at, count))
        });
        let drawn = inline_provenance(&buf.value, &tagged, caret);
        let tint = |stale: bool| -> Hsla {
            if stale { rgb(ACCENT_ORANGE).into() } else { rgb(ACCENT_BLUE).into() }
        };
        let hovered_id = ui
            .hovered
            .as_ref()
            .filter(|(key, _)| *key == field_key)
            .map(|(_, id)| id.clone());
        let hover_fill = |stale: bool| -> Hsla {
            let mut c = tint(stale);
            c.a = if stale { 0.16 } else { 0.12 };
            c
        };
        let mut highlights: Vec<(std::ops::Range<usize>, HighlightStyle)> = Vec::new();
        for ((range, stale), &index) in drawn.spans.iter().zip(&drawn.span_spans) {
            let hovered = hovered_id.as_deref() == Some(spans[index].id.as_str());
            highlights.push((
                range.clone(),
                HighlightStyle {
                    underline: Some(UnderlineStyle {
                        thickness: px(if hovered { 2.0 } else { 1.5 }),
                        color: Some(tint(*stale)),
                        wavy: false,
                    }),
                    background_color: hovered.then(|| hover_fill(*stale)),
                    ..Default::default()
                },
            ));
        }
        for ((range, stale), &index) in drawn.anchors.iter().zip(&drawn.anchor_spans) {
            let hovered = hovered_id.as_deref() == Some(spans[index].id.as_str());
            highlights.push((
                range.clone(),
                HighlightStyle {
                    color: Some(tint(*stale)),
                    background_color: hovered.then(|| hover_fill(*stale)),
                    ..Default::default()
                },
            ));
        }
        highlights.sort_by_key(|(range, _)| range.start);
        let styled = StyledText::new(drawn.text.clone()).with_highlights(highlights);
        let frame = Rc::new(InlineFrame {
            field_id,
            field_key,
            source: buf.value.clone(),
            spans: spans.clone(),
            drawn,
            layout: styled.layout().clone(),
        });

        let drag = ui.drag.as_ref().filter(|d| d.field_key == field_key).cloned();
        let card = ui
            .card
            .as_ref()
            .filter(|c| c.field_key == field_key)
            .and_then(|c| spans.iter().find(|s| s.id == c.span_id).map(|s| (c.clone(), s.clone())));

        let entity = cx.entity();
        let move_frame = frame.clone();
        let down_frame = frame.clone();
        let up_frame = frame.clone();
        let mut root = div()
            .id(ElementId::Name(SharedString::from(format!("inline-provenance-{field_id:?}"))))
            .relative()
            .w_full()
            .child(styled)
            .on_mouse_move(cx.listener(move |app, ev: &MouseMoveEvent, _, cx| {
                if app.provenance_anchors.ui.drag.is_some() {
                    return;
                }
                let hit = move_frame.hit(ev.position);
                app.hover_provenance_span(&move_frame, hit, cx);
            }))
            .on_hover(cx.listener(move |app, hovered: &bool, _, cx| {
                if !*hovered && app.provenance_anchors.ui.drag.is_none() {
                    app.hover_provenance_exited(cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |app, ev: &MouseUpEvent, _, cx| {
                    // A quick click can end before the frame that tracks the drag is drawn.
                    app.finish_provenance_anchor_drag(&up_frame, ev.position, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |app, ev: &MouseDownEvent, _, cx| {
                    let Some(hit) = down_frame.hit(ev.position) else { return };
                    let Some(stack_index) = hit.stack_index else { return };
                    let span = &down_frame.spans[hit.span];
                    app.provenance_anchors.ui.drag = Some(AnchorDrag {
                        field_id: down_frame.field_id,
                        field_key: down_frame.field_key,
                        span_id: span.id.clone(),
                        token: span.variable_token.clone(),
                        location: span.location,
                        stack_index,
                        after_half: down_frame.after_half(&hit, ev.position),
                        start: ev.position,
                        dragging: false,
                        drop: None,
                    });
                    // Like SwiftUI, pressing a dot neither focuses the field nor moves the caret
                    // until the button comes up.
                    cx.stop_propagation();
                    cx.notify();
                }),
            );

        if let Some(drag) = drag {
            // Track the pointer anywhere in the window until the button comes up.
            let line_height = frame.layout.line_height();
            let frame = frame.clone();
            root = root.child(
                canvas(
                    |_, _, _| {},
                    move |_, _, window, _| {
                        let move_entity = entity.clone();
                        let move_frame = frame.clone();
                        window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                            if phase != DispatchPhase::Bubble {
                                return;
                            }
                            move_entity.update(cx, |app, cx| {
                                if ev.pressed_button == Some(MouseButton::Left) {
                                    app.drag_provenance_anchor(&move_frame, ev.position, cx);
                                } else {
                                    // The button came up where no handler saw it.
                                    app.finish_provenance_anchor_drag(&move_frame, ev.position, cx);
                                }
                            });
                        });
                        let up_entity = entity.clone();
                        let up_frame = frame.clone();
                        window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                            if phase != DispatchPhase::Bubble || ev.button != MouseButton::Left {
                                return;
                            }
                            up_entity.update(cx, |app, cx| {
                                app.finish_provenance_anchor_drag(&up_frame, ev.position, cx);
                            });
                        });
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size(px(0.0)),
            );
            if let (true, Some((_, at))) = (drag.dragging, drag.drop) {
                let height = line_height.max(px(14.0));
                root = root
                    .child(
                        div()
                            .absolute()
                            .left(at.x - px(1.25))
                            .top(at.y)
                            .w(px(2.5))
                            .h(height)
                            .rounded(px(1.25))
                            .bg(rgb(ACCENT_BLUE)),
                    )
                    .child(
                        div()
                            .absolute()
                            .left((at.x - px(4.0)).max(px(0.0)))
                            .top(at.y - px(16.0))
                            .px(px(4.0))
                            .py(px(1.0))
                            .rounded(px(4.0))
                            .bg(rgb(ACCENT_BLUE))
                            .text_size(px(10.0))
                            .font_family("Menlo")
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(0xffffff))
                            .whitespace_nowrap()
                            .child(drag.token.clone()),
                    );
            }
        }

        if let Some((card, span)) = card {
            let stale = staleness.get(&span.id).cloned().unwrap_or(VariableSpanStaleness::Fresh);
            root = root.child(
                deferred(
                    anchored()
                        .position(card.at)
                        .snap_to_window_with_margin(px(8.0))
                        .child(self.render_provenance_hover_card(&card, &span, &stale, cx)),
                )
                .with_priority(3),
            );
        }
        Some(root.into_any_element())
    }

    /// SwiftUI `handleHoverSpan`: show the card after a short delay (faster when one is already
    /// open); leaving every span closes it after a grace period.
    fn hover_provenance_span(&mut self, frame: &InlineFrame, hit: Option<Hit>, cx: &mut Context<Self>) {
        let new = hit.as_ref().map(|h| (frame.field_key, frame.spans[h.span].id.clone()));
        let ui = &mut self.provenance_anchors.ui;
        if new == ui.hovered {
            return;
        }
        ui.hovered = new.clone();
        ui.generation = ui.generation.wrapping_add(1);
        cx.notify();
        let (Some(hit), Some((field_key, span_id))) = (hit, new) else {
            self.schedule_provenance_card_close(cx);
            return;
        };
        let Some(at) = frame.card_point(&hit) else { return };
        let delay = if ui.card.is_some() { HOVER_SWITCH_DELAY } else { HOVER_OPEN_DELAY };
        let generation = ui.generation;
        let caret = self.provenance_caret_location(field_key);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |app, cx| {
                let ui = &mut app.provenance_anchors.ui;
                if ui.generation != generation || ui.drag.is_some() || !app.show_variable_provenance_overlay {
                    return;
                }
                ui.card = Some(HoverCard { field_key, span_id, at, caret });
                cx.notify();
            });
        })
        .detach();
    }

    fn hover_provenance_exited(&mut self, cx: &mut Context<Self>) {
        let ui = &mut self.provenance_anchors.ui;
        if ui.hovered.take().is_some() {
            cx.notify();
        }
        ui.generation = ui.generation.wrapping_add(1);
        self.schedule_provenance_card_close(cx);
    }

    fn schedule_provenance_card_close(&mut self, cx: &mut Context<Self>) {
        let ui = &mut self.provenance_anchors.ui;
        if ui.card.is_none() {
            return;
        }
        let generation = ui.generation;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(HOVER_CLOSE_DELAY).await;
            let _ = this.update(cx, |app, cx| {
                let ui = &mut app.provenance_anchors.ui;
                if ui.generation != generation || ui.pointer_in_card || ui.hovered.is_some() {
                    return;
                }
                ui.card = None;
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::app) fn close_provenance_card(&mut self) {
        let ui = &mut self.provenance_anchors.ui;
        ui.card = None;
        ui.pointer_in_card = false;
        ui.generation = ui.generation.wrapping_add(1);
    }

    fn drag_provenance_anchor(&mut self, frame: &InlineFrame, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(drag) = self.provenance_anchors.ui.drag.as_mut() else { return };
        if !drag.dragging {
            let d = pos - drag.start;
            let distance = (f32::from(d.x).powi(2) + f32::from(d.y).powi(2)).sqrt();
            if distance < DRAG_THRESHOLD {
                return;
            }
            drag.dragging = true;
        }
        drag.drop = frame.drop_target(pos);
        self.close_provenance_card();
        self.provenance_anchors.ui.hovered = None;
        cx.notify();
    }

    fn finish_provenance_anchor_drag(&mut self, frame: &InlineFrame, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(drag) = self.provenance_anchors.ui.drag.take() else { return };
        cx.notify();
        if drag.dragging {
            if let Some((target, _)) = frame.drop_target(pos).or(drag.drop) {
                self.move_provenance_span(drag.field_key, &drag.span_id, AnchorMove::To(target), cx);
            }
            return;
        }
        // A click on a dot: put the caret right before (left half) or after (right half) it.
        let Some(buffer) = self.input_buffer_mut(drag.field_id) else { return };
        let text = buffer.value.clone();
        if drag.location > text.len() || !text.is_char_boundary(drag.location) {
            return;
        }
        buffer.cursor = text[..drag.location].chars().count();
        buffer.anchor = None;
        self.active_input = Some(drag.field_id);
        if drag.field_id.supports_variables() {
            self.variable_target_field = drag.field_id;
        }
        let slot = if drag.after_half { drag.stack_index + 1 } else { drag.stack_index };
        self.provenance_anchors.set_slot(drag.field_key, &text, drag.location, slot);
    }

    /// SwiftUI `VariableProvenanceHoverCard`.
    fn render_provenance_hover_card(
        &self,
        card: &HoverCard,
        span: &VariableProvenanceSpan,
        staleness: &VariableSpanStaleness,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_stale = staleness.is_stale();
        let is_anchor = span.is_empty_anchor();
        let accent = if is_stale { ACCENT_ORANGE } else { ACCENT_BLUE };
        let can_move_to_caret = is_anchor && card.caret.is_some_and(|c| c != span.location);
        let field_key = card.field_key;
        let button = |id: &str, label: &'static str, tip: &'static str, prominent: bool| {
            div()
                .id(ElementId::Name(SharedString::from(format!("prov-card-{id}"))))
                .px_1p5()
                .py(px(2.0))
                .rounded_sm()
                .when(prominent, |d| d.bg(rgb(ACCENT_BLUE)).text_color(rgb(0xffffff)))
                .when(!prominent, |d| {
                    d.bg(rgb(BG_CARD)).hover(|s| s.bg(rgb(BG_CARD_HOVER))).text_color(rgb(TEXT_PRIMARY))
                })
                .text_size(px(10.5))
                .cursor_pointer()
                .when(!tip.is_empty(), |d| d.tooltip(make_tooltip(tip)))
                .child(label)
        };
        let mut chips = div().flex().items_center().gap(px(6.0));
        if is_stale {
            let sid = span.id.clone();
            chips = chips.child(button("update", tr!("Update"), "", true).on_click(cx.listener(
                move |app, _, _, cx| {
                    app.close_provenance_card();
                    app.reprocess_single_provenance_span(field_key, &sid, cx);
                },
            )));
        }
        if is_anchor {
            for (id, label, tip, dir) in [
                ("left", "←", tr!("Move anchor left (or swap order with previous anchor)"), -1),
                ("right", "→", tr!("Move anchor right (or swap order with next anchor)"), 1),
            ] {
                let sid = span.id.clone();
                chips = chips.child(button(id, label, tip, false).on_click(cx.listener(
                    move |app, _, _, cx| {
                        app.close_provenance_card();
                        app.move_provenance_span(field_key, &sid, AnchorMove::Nudge(dir), cx);
                    },
                )));
            }
        }
        if let (true, Some(caret)) = (can_move_to_caret, card.caret) {
            let sid = span.id.clone();
            chips = chips.child(
                button("caret", tr!("Move to Caret"), tr!("Move this empty anchor to the current text cursor position"), false)
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.close_provenance_card();
                        app.move_provenance_span(field_key, &sid, AnchorMove::To(caret), cx);
                    })),
            );
        }
        {
            let sid = span.id.clone();
            chips = chips.child(
                button(
                    "detach",
                    if is_anchor { tr!("Remove Anchor") } else { tr!("Detach") },
                    if is_anchor {
                        tr!("Remove this empty variable anchor")
                    } else {
                        tr!("Keep the text as manual text and stop tracking this variable")
                    },
                    false,
                )
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.close_provenance_card();
                    app.detach_single_provenance_span(field_key, &sid, cx);
                })),
            );
        }

        let status: (&str, u32) = if is_stale {
            (tr!("Stale"), ACCENT_ORANGE)
        } else if is_anchor {
            (tr!("Empty anchor"), TEXT_MUTED)
        } else {
            (tr!("Up to date"), TEXT_MUTED)
        };
        let mut col = div()
            .id("provenance-hover-card")
            .occlude()
            .mt(px(4.0))
            .min_w(px(210.0))
            .max_w(px(300.0))
            .p(px(10.0))
            .rounded_md()
            .bg(rgb(0x1d1f27))
            .border_1()
            .border_color(rgb(0x343a4a))
            .shadow_lg()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .on_hover(cx.listener(|app, inside: &bool, _, cx| {
                let ui = &mut app.provenance_anchors.ui;
                ui.pointer_in_card = *inside;
                if *inside {
                    ui.generation = ui.generation.wrapping_add(1);
                } else if ui.hovered.is_none() {
                    app.schedule_provenance_card_close(cx);
                }
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .px(px(5.0))
                            .py(px(2.0))
                            .rounded(px(4.0))
                            .bg({
                                let mut c: Hsla = rgb(accent).into();
                                c.a = 0.14;
                                c
                            })
                            .text_size(px(10.5))
                            .font_family("Menlo")
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_PRIMARY))
                            .child(span.variable_token.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(9.5))
                            .when(is_stale, |d| d.font_weight(gpui::FontWeight::SEMIBOLD))
                            .text_color(rgb(status.1))
                            .child(status.0),
                    ),
            );
        if let Some(name) = span.template_name.as_ref().filter(|n| !n.is_empty()) {
            col = col.child(
                div()
                    .text_size(px(9.5))
                    .text_color(rgb(TEXT_MUTED))
                    .child(tr!("From template “%@”", name)),
            );
        }
        if !span.prefix.is_empty() || !span.suffix.is_empty() {
            let mut parts = Vec::new();
            if !span.prefix.is_empty() {
                parts.push(tr!("Prefix: “%@”", span.prefix));
            }
            if !span.suffix.is_empty() {
                parts.push(tr!("Suffix: “%@”", span.suffix));
            }
            col = col.child(div().text_size(px(9.5)).text_color(rgb(TEXT_MUTED)).child(parts.join(" ")));
        }
        col = match staleness {
            VariableSpanStaleness::Fresh if is_anchor => col.child(
                div().text_size(px(10.5)).text_color(rgb(TEXT_SECONDARY)).child(crate::l10n::tr(HOVER_CARD_ANCHOR_HELP)),
            ),
            VariableSpanStaleness::Fresh => col,
            VariableSpanStaleness::Stale { new_rendered_text, .. } => col.child(
                div()
                    .p(px(6.0))
                    .rounded(px(5.0))
                    .bg({
                        let mut c: Hsla = rgb(ACCENT_ORANGE).into();
                        c.a = 0.08;
                        c
                    })
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .when(!span.rendered_text.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(10.5))
                                .text_color(rgb(TEXT_MUTED))
                                .line_through()
                                .child(span.rendered_text.clone()),
                        )
                    })
                    .child(
                        div()
                            .text_size(px(10.5))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(rgb(TEXT_PRIMARY))
                            .child(if new_rendered_text.is_empty() {
                                tr!("(will clear)").to_string()
                            } else {
                                new_rendered_text.clone()
                            }),
                    ),
            ),
            VariableSpanStaleness::StaleNeedsAsyncLookup => col.child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(tr!("GPS coordinates changed — update to reverse-geocode the new location.")),
            ),
        };
        col.child(chips)
    }
}

/// SwiftUI's hover-card help for a fresh empty anchor.
pub(crate) const HOVER_CARD_ANCHOR_HELP: &str = "Will expand here automatically when re-processed with data. \
    Drag the anchor dot or use ←/→ arrow keys to type before or after it.";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drops_snap_to_grapheme_boundaries() {
        let text = "ae\u{301}b"; // a, e + combining acute, b
        assert_eq!(snap_to_grapheme(text, 0), 0);
        assert_eq!(snap_to_grapheme(text, 1), 1);
        assert_eq!(snap_to_grapheme(text, 2), 1, "inside é snaps to its nearer edge");
        assert_eq!(snap_to_grapheme(text, 3), 4);
        assert_eq!(snap_to_grapheme(text, 4), 4);
        assert_eq!(snap_to_grapheme(text, 99), text.len());
    }

    #[test]
    fn display_offsets_map_back_to_the_source() {
        let text = "Kari, Oslo";
        let anchor = |at: usize| VariableProvenanceSpan { location: at, ..Default::default() };
        let (a, b) = (anchor(4), anchor(4));
        let spans = [(&a, false), (&b, false)];
        let drawn = inline_provenance(text, &spans, Some((4, 1)));
        // "Kari" + "•▏•" + ", Oslo"
        let markers = drawn.inserts[0].1.clone();
        assert_eq!(drawn.inserts[0].0, 4);
        assert_eq!(drawn.source_offset(3), 3);
        assert_eq!(drawn.source_offset(markers.start), 4);
        assert_eq!(drawn.source_offset(markers.start + 1), 4);
        assert_eq!(drawn.source_offset(markers.end), 4);
        assert_eq!(drawn.source_offset(markers.end + 2), 6);
        assert_eq!(drawn.display_offset(4, false), 4);
        assert_eq!(drawn.display_offset(4, true), markers.end);
        assert_eq!(drawn.display_offset(6, false), markers.end + 2);
        assert_eq!(drawn.anchor_spans, vec![0, 1]);
    }
}
